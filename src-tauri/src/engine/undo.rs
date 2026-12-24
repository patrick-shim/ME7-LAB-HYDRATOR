//! Undoing one recorded change: a setting put back as it was, an object
//! deleted (Azure until it answers 404, the recycle bin purged), and an
//! object an interrupted run may have made, found by its name.

use super::journal::{Change, Journal};
use super::teardown::{halt_reason, DehydrateReport, Residual};
use super::{ledger, licenses, sweep};
use crate::api::{Api, ApiError, Method};
use serde_json::Value;
use std::time::Duration;

#[derive(Debug)]
pub(super) enum UndoOutcome {
    Removed,
    Drifted(String),
    Manual(String, String),
    /// Azure accepted the delete and is still at it: checked again at the end.
    Deleting(String),
}

fn target_ids(value: &serde_json::Value) -> Vec<String> {
    value
        .get("includeTargets")
        .and_then(serde_json::Value::as_array)
        .map(|t| t.iter().filter_map(|x| x.get("id").and_then(serde_json::Value::as_str).map(str::to_owned)).collect())
        .unwrap_or_default()
}

/// Restores tenant-wide policies without wiping what an admin added later:
/// TAP loses only the lab's target (and is turned off only if nothing else
/// remains); MDM scope goes back to "none" only if no other group is in it.
async fn surgical_restore(api: &dyn Api, url: &str, prior: &serde_json::Value, applied: &serde_json::Value, current: &serde_json::Value) -> Result<Option<UndoOutcome>, String> {
    if applied.get("includeTargets").is_some() {
        let prior_ids = target_ids(prior);
        let added: Vec<String> = target_ids(applied).into_iter().filter(|id| !prior_ids.contains(id)).collect();
        let mut kept: Vec<String> = target_ids(applied).into_iter().filter(|id| !added.contains(id)).collect();
        kept.sort();
        let remaining: Vec<serde_json::Value> = current
            .get("includeTargets")
            .and_then(serde_json::Value::as_array)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|t| !added.iter().any(|id| t.get("id").and_then(serde_json::Value::as_str) == Some(id.as_str())))
            .collect();
        let mut remaining_ids = target_ids(&serde_json::json!({ "includeTargets": remaining.clone() }));
        remaining_ids.sort();
        // Unchanged since the lab set it: put the prior state and targets back.
        // Otherwise an admin changed the targets: keep their targets and the
        // state, and take out only the lab's own.
        let body = if remaining.is_empty() || remaining_ids == kept {
            prior.clone()
        } else {
            serde_json::json!({ "@odata.type": applied.get("@odata.type").cloned().unwrap_or_default(), "includeTargets": remaining })
        };
        api.call(Method::Patch, url, Some(body)).await?;
        return Ok(Some(UndoOutcome::Removed));
    }
    if url.contains("mobileDeviceManagementPolicies") && prior.get("appliesTo").and_then(serde_json::Value::as_str) == Some("none") {
        // GET .../includedGroups answers 404; $expand is the readable form.
        let policy = api.get(&format!("{url}?$expand=includedGroups($select=id)")).await?;
        let groups: Vec<String> = policy
            .get("includedGroups")
            .and_then(serde_json::Value::as_array)
            .map(|g| g.iter().filter_map(|x| x.get("id").and_then(serde_json::Value::as_str).map(str::to_owned)).collect())
            .unwrap_or_default();
        let others = match applied.get("labGroupId").and_then(serde_json::Value::as_str) {
            Some(lab_group) => groups.iter().filter(|g| g.as_str() != lab_group).count(),
            // Entries from before 0.3.17 do not name the lab group.
            None => groups.len().saturating_sub(1),
        };
        if others > 0 {
            return Ok(Some(UndoOutcome::Drifted("Left as is: other groups are in the Intune enrollment scope; only the lab group is removed.".into())));
        }
    }
    Ok(None)
}

/// How the line of a device record Microsoft refused to delete starts. With
/// it the line stays a removal that failed, though it carries a portal link,
/// whatever its advice reads after it (the window's buttons, or the commands
/// that do the same). The window tells the line by the same start
/// (src/cleanup.ts). A mark, so a raw string: the whole line is the text the
/// window knows.
pub const DEVICE_KEPT_ON_LIST: &str = r"Costs nothing, but kept on the list";

/// Why Microsoft refused to delete the lab desktop's Entra device, and the fix.
pub const DEVICE_DELETE_REFUSED: &str = "Costs nothing, but kept on the list: Microsoft refused to delete the device record. Deleting a device needs the lab app's Directory.AccessAsUser.All permission, added in 1.0.8, and a device admin role (Global Administrator, Intune Administrator, Cloud Device Administrator or Windows 365 Administrator). On Connect, choose Set up this tenant again and sign in as a Global Administrator, then Dehydrate again. Or delete it yourself in Entra > Devices.";

/// The way on after a delete that left a copy in the recycle bin. A text of
/// its own, worded like Dehydrate's other retries ("Choose Dehydrate lab
/// again …"), so every cleanup shows it with its own button.
const PURGE_AGAIN: &str = "Choose Dehydrate lab again to purge it.";

pub const ENTRA_DEVICES: &str = "https://entra.microsoft.com/#view/Microsoft_AAD_Devices/DevicesMenuBlade/~/Devices";

pub(super) fn device_delete_refused(error: &str) -> bool {
    error.contains("/devices/") && error.contains("403")
}

/// ARM resources (resource groups, VMs, Foundry accounts, workspaces) are
/// deleted asynchronously: the 202 only means "accepted".
fn is_arm_resource(url: &str) -> bool {
    let path = url.split('?').next().unwrap_or_default();
    path.starts_with(crate::api::ARM)
        && (is_resource_group(url)
            || ["/Microsoft.Compute/", "/Microsoft.CognitiveServices/", "/Microsoft.OperationalInsights/workspaces/", "/Microsoft.DesktopVirtualization/", "/Microsoft.Network/", "/Microsoft.App/", "/Microsoft.ApiManagement/", "/Microsoft.Easm/"]
                .iter()
                .any(|p| path.to_ascii_lowercase().contains(&p.to_ascii_lowercase()))
            // the resource itself, not an extension resource under it
            && path.matches("/providers/").count() == 1)
}

fn is_resource_group(url: &str) -> bool {
    let path = url.split('?').next().unwrap_or_default();
    path.starts_with(crate::api::ARM) && !path.contains("/providers/") && path.split('/').rev().nth(1).is_some_and(|s| s.eq_ignore_ascii_case("resourceGroups"))
}

/// A Foundry data-plane object (agent) lives inside its account: once the
/// account is gone, so is the object.
fn is_foundry_data_plane(url: &str) -> bool {
    crate::api::is_foundry_url(url)
}

/// Whether Azure no longer lists the Foundry account behind an agent URL
/// (https://<account>.services.ai.azure.com/...). A failed read is "not
/// known to be gone".
async fn foundry_account_gone(api: &dyn Api, agent_url: &str) -> bool {
    let Some(account) = agent_url.strip_prefix("https://").and_then(|r| r.split('.').next()) else { return false };
    let query = serde_json::json!({
        "query": format!("resources | where type =~ 'microsoft.cognitiveservices/accounts' and name =~ '{account}' | project id")
    });
    match api.call(crate::api::Method::Post, &format!("{}/providers/Microsoft.ResourceGraph/resources?api-version=2022-10-01", crate::api::ARM), Some(query)).await {
        Ok(result) => result.get("data").and_then(serde_json::Value::as_array).is_some_and(|rows| rows.is_empty()),
        Err(_) => false,
    }
}

/// How many more times a Foundry agent's delete is tried after such a 404.
const FOUNDRY_TRIES: u32 = 6;

/// Tries a Foundry agent's delete again while Foundry does not find the
/// account or project. Gone with its account counts as removed, as for an
/// address that does not answer.
async fn delete_foundry_agent_again(api: &dyn Api, url: &str, mut last: crate::api::ApiResponse) -> Result<UndoOutcome, String> {
    for _ in 0..FOUNDRY_TRIES {
        if foundry_account_gone(api, url).await {
            return Ok(UndoOutcome::Removed);
        }
        tokio::time::sleep(POLL).await;
        match api.send(Method::Delete, url, None).await {
            Ok(r) if r.ok() => return Ok(UndoOutcome::Removed),
            Ok(r) if r.not_there() && !crate::api::foundry_not_reached(url, &r.body.to_string()) => return Ok(UndoOutcome::Removed),
            Ok(r) => last = r,
            Err(e) => return Err(e.to_string()),
        }
    }
    let answer = crate::api::classify(Method::Delete, url, last).err().map(|e| e.to_string()).unwrap_or_default();
    Err(format!("Foundry did not find the agent's project, though Azure still lists the Foundry resource. Choose Dehydrate lab again in a few minutes. {answer}"))
}

/// Poll the resource until it answers 404. Each poll waits `step`.
async fn wait_until_gone(api: &dyn Api, url: &str, polls: u32, step: Duration) -> Result<(), String> {
    let mut deleting = false;
    for _ in 0..polls {
        match api.get_opt(url).await? {
            None => return Ok(()),
            Some(body) => deleting = is_deleting(&body),
        }
        tokio::time::sleep(step).await;
    }
    let name = url.split('?').next().unwrap_or_default().rsplit('/').next().unwrap_or("the resource");
    if deleting {
        // Not a failure: Azure is still at it, and costs stop as it goes.
        // Each sentence its own text, so the window can show it in any language.
        let why = format!("Azure is still deleting {name}; large resource groups can take half an hour.");
        return Err(format!("{STILL_DELETING} {why} {}", "Choose Dehydrate lab again in 15 minutes to confirm it is gone."));
    }
    Err(format!("Azure accepted the delete but {name} still exists. Check it in the Azure portal, then choose Dehydrate lab again."))
}

/// Starts the reason of an item Azure is still deleting.
pub const STILL_DELETING: &str = "Still being deleted:";

/// Azure is removing it: "Deleting", or "ScheduledForDelete" as a Container
/// Apps environment says for its first minutes.
fn is_deleting(body: &Value) -> bool {
    body.pointer("/properties/provisioningState").and_then(Value::as_str).is_some_and(|s| s.eq_ignore_ascii_case("Deleting") || s.eq_ignore_ascii_case("ScheduledForDelete"))
}

/// Resources no later delete waits on, and that take long to go: a resource
/// group, a Container Apps environment (seen taking over 15 minutes) and an
/// API Management service. Their delete runs on while the rest goes, and all
/// of them are checked together at the end, instead of 15 minutes each.
fn can_wait_at_end(url: &str) -> bool {
    let path = url.split('?').next().unwrap_or_default().to_ascii_lowercase();
    is_resource_group(url) || (path.matches("/providers/").count() == 1 && (path.contains("/microsoft.app/managedenvironments/") || path.contains("/microsoft.apimanagement/service/")))
}

/// An Azure delete still running, checked again at the end of the pass.
pub(super) struct PendingDelete {
    pub(super) entry_id: i64,
    pub(super) step_id: String,
    pub(super) label: String,
    pub(super) url: String,
}

/// What a cleanup tells you to do about a delete Azure has not finished:
/// each a whole sentence that names the cleanup's own button.
pub(super) struct Again<'a> {
    /// Azure is still deleting it.
    pub(super) later: &'a str,
    /// Azure stopped deleting it.
    pub(super) stopped: &'a str,
    /// The cleanup's own retry as it reads after "choose" ("Save cost
    /// again"), for a delete Azure took and that could then not be read.
    pub(super) button: &'a str,
}

/// Up to 25 minutes, for all the deletes still running together.
const PENDING_POLLS: u32 = 150;
/// Read back this many times in a row without Azure deleting it: the delete
/// stopped (Azure puts a resource whose delete failed back as it was).
const STOPPED_AFTER: u32 = 3;

/// Waits for the Azure deletes still running, all together. Each one gone is
/// removed; each one still there stays on the record, reported as still being
/// deleted (not a failure: costs stop as Azure goes). One Azure stopped
/// deleting is a failure: it still exists and still bills. One that could
/// not be read (for a minute, or at all once the network or the sign-in is
/// lost) is a failure too: nothing says whether it is gone, so it stays on
/// the record and is said as not read. `say` holds what to do in each case.
/// `lost`: the pass before this wait stopped because the network or the
/// sign-in was lost, so nothing is read and nothing is waited for.
/// Returns the ones gone.
#[allow(clippy::too_many_arguments)]
pub(super) async fn settle_deletes<F>(
    lab_id: &str,
    api: &dyn Api,
    journal: &Journal,
    mut pending: Vec<PendingDelete>,
    report: &mut DehydrateReport,
    notify: &mut F,
    say: Again<'_>,
    mut lost: bool,
) -> Result<Vec<PendingDelete>, String>
where
    F: FnMut(String) + Send,
{
    let mut gone = vec![];
    let mut stopped = vec![];
    // Each with what Microsoft answered, or nothing when the network or the sign-in was lost.
    let mut unread: Vec<(PendingDelete, Option<String>)> = vec![];
    let mut idle: std::collections::HashMap<i64, u32> = std::collections::HashMap::new();
    let mut failed: std::collections::HashMap<i64, u32> = std::collections::HashMap::new();
    // The pass lost access: there is nothing to wait for, as for the
    // leftovers. A read would not end the wait at once either: it asks
    // Azure, and Azure's address not answering is not taken as access lost,
    // so each item would be read for a minute, the first time after the
    // client's own waits.
    if lost {
        unread.extend(pending.drain(..).map(|item| (item, None)));
    }
    for poll in 0..PENDING_POLLS {
        if pending.is_empty() || halt_reason(lab_id, None).is_some() {
            break;
        }
        let mut still = vec![];
        for item in pending {
            // A read just said that the network or the sign-in is gone: every further read fails the same way.
            if lost {
                still.push(item);
                continue;
            }
            let read = api.get_opt(&item.url).await;
            if read.is_ok() {
                failed.remove(&item.entry_id);
            }
            match read {
                Ok(None) => {
                    journal.mark_undone(item.entry_id)?;
                    report.removed.push(item.label.clone());
                    gone.push(item);
                }
                Ok(Some(body)) if is_deleting(&body) => {
                    idle.remove(&item.entry_id);
                    still.push(item);
                }
                // There, and Azure is not deleting it (any more).
                Ok(Some(_)) => {
                    let seen = idle.entry(item.entry_id).or_default();
                    *seen += 1;
                    if *seen >= STOPPED_AFTER { stopped.push(item) } else { still.push(item) }
                }
                // A read that failed is asked again next time, for a minute. Then,
                // or at once when access is lost, the wait for it ends, as for a
                // leftover: 25 minutes of failing reads would only end in "still
                // being deleted", which no read confirmed.
                Err(e) => {
                    let e = e.to_string();
                    if super::access_lost(&e) {
                        lost = true;
                        still.push(item);
                        continue;
                    }
                    let seen = failed.entry(item.entry_id).or_default();
                    *seen += 1;
                    if *seen >= UNREAD_AFTER { unread.push((item, Some(e))) } else { still.push(item) }
                }
            }
        }
        pending = still;
        if lost {
            unread.extend(pending.drain(..).map(|item| (item, None)));
        }
        if pending.is_empty() {
            break;
        }
        if poll % 6 == 0 {
            let names: Vec<&str> = pending.iter().map(|p| p.label.as_str()).collect();
            notify(format!("Waiting for Azure to finish deleting {} (this can take up to 25 minutes)…", names.join(", ")));
        }
        tokio::time::sleep(POLL).await;
    }
    for item in stopped {
        crate::activitylog::write(lab_id, "error", &item.step_id, &format!("Azure stopped deleting {}: it still exists.", item.label));
        note_undo(journal, lab_id, item.entry_id, true)?;
        report.residuals.push(Residual {
            label: item.label,
            reason: format!("{} {}", "Azure stopped deleting it, so it still exists and still costs what it cost before.", say.stopped),
            portal_url: None,
        });
    }
    // Not known to be gone: it stays on the record, the same cleanup looks
    // again, and until then the leftover search looks for it instead of
    // trusting the record.
    for (item, why) in unread {
        crate::activitylog::write(lab_id, "error", &item.step_id, &format!("Azure took the delete of {}, but the app could not read whether it is gone.", item.label));
        note_undo(journal, lab_id, item.entry_id, true)?;
        report.residuals.push(Residual { label: item.label, reason: leftover_unread(why.as_deref(), say.button), portal_url: None });
    }
    for item in pending {
        crate::activitylog::write(lab_id, "warn", &item.step_id, &format!("{} is still being deleted by Azure.", item.label));
        report.residuals.push(Residual {
            label: item.label,
            reason: format!("{STILL_DELETING} {} {}", "Azure is still deleting it; this can take half an hour, and costs stop as it goes.", say.later),
            portal_url: None,
        });
    }
    Ok(gone)
}

#[cfg(test)]
pub(super) const POLL: Duration = Duration::from_millis(1);

#[cfg(not(test))]
pub(super) const POLL: Duration = Duration::from_secs(10);

#[cfg(test)]
const PURGE_WAIT: Duration = Duration::from_millis(1);

#[cfg(not(test))]
const PURGE_WAIT: Duration = Duration::from_secs(6);

/// The user id in a Microsoft Graph user delete address, such as
/// https://graph.microsoft.com/v1.0/users/{id}.
fn graph_user_id(delete_url: &str) -> Option<&str> {
    let id = delete_url.strip_prefix(crate::api::GRAPH)?.strip_prefix("/v1.0/users/").or_else(|| delete_url.strip_prefix(crate::api::GRAPH)?.strip_prefix("/beta/users/"))?;
    (!id.is_empty() && !id.contains('/') && !id.contains('?')).then_some(id)
}

/// A user's persona marker (`employeeType`), if the user exists.
async fn persona_marker(api: &dyn Api, user_id: &str) -> Result<Option<String>, String> {
    match api.get_opt(&format!("{}/v1.0/users/{user_id}?$select=employeeType", crate::api::GRAPH)).await {
        Ok(Some(user)) => Ok(Some(user.get("employeeType").and_then(Value::as_str).unwrap_or_default().to_owned())),
        Ok(None) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// Whether a user carries this lab's persona marker.
async fn persona_is_labs(api: &dyn Api, user_id: &str, lab_id: &str) -> Result<bool, String> {
    Ok(persona_marker(api, user_id).await?.is_some_and(|m| m == sweep::user_marker(lab_id)))
}

/// Takes every directory role off a lab persona (PIM active or direct), so
/// that the persona itself can be deleted. Returns how many were removed.
async fn release_directory_roles(api: &dyn Api, user_id: &str) -> Result<usize, String> {
    let graph = crate::api::GRAPH;
    let list = format!("{graph}/v1.0/roleManagement/directory/roleAssignments?$filter=principalId%20eq%20'{user_id}'");
    let found = api.get(&list).await.map_err(|e| e.to_string())?;
    let mut released = 0;
    for assignment in found.get("value").and_then(Value::as_array).cloned().unwrap_or_default() {
        let role = assignment.get("roleDefinitionId").and_then(Value::as_str).unwrap_or_default();
        let scope = assignment.get("directoryScopeId").and_then(Value::as_str).unwrap_or("/");
        let body = serde_json::json!({
            "action": "adminRemove", "principalId": user_id, "roleDefinitionId": role, "directoryScopeId": scope,
            "justification": "E7 lab dehydration",
        });
        let requests = format!("{graph}/v1.0/roleManagement/directory/roleAssignmentScheduleRequests");
        if api.call(Method::Post, &requests, Some(body)).await.is_err() {
            // Not a PIM assignment: remove it directly.
            let id = assignment.get("id").and_then(Value::as_str).ok_or("Microsoft listed a role assignment without an id.")?;
            match api.delete(&format!("{graph}/v1.0/roleManagement/directory/roleAssignments/{id}")).await {
                Ok(()) | Err(ApiError::NotFound(_)) => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        released += 1;
    }
    Ok(released)
}

/// Deletes one object the way Dehydrate does (Azure: until it answers 404;
/// recycle bin: purge retried until it takes). Used by the leftover sweep.
/// A long Azure delete (a resource group, say) gets a minute and is then
/// answered with its address: the sweep goes on with the rest and waits for
/// all of them together (`wait_for_leftovers`), not 15 minutes each.
pub(crate) async fn remove_object(api: &dyn Api, delete_url: &str, purge_url: Option<&str>) -> Result<Option<String>, String> {
    let change = Change::Created { label: String::new(), delete_url: delete_url.to_owned(), purge_url: purge_url.map(str::to_owned) };
    // The leftover search lists only objects that carry the lab's marker.
    Ok(match undo(api, None, &change, true).await? {
        UndoOutcome::Deleting(url) => Some(url),
        _ => None,
    })
}

/// Why a leftover Azure is still deleting stays on the list, naming the
/// button (or command) that looks again.
pub(crate) fn leftover_still_deleting(again: &str) -> String {
    format!("{STILL_DELETING} {} {}", "Azure is still deleting it; this can take half an hour, and costs stop as it goes.", named("Choose Dehydrate lab again in 15 minutes to confirm it is gone.", again))
}

/// One of Dehydrate's sentences with the button (or command) of another
/// cleanup in it. The window knows the sentence in Dehydrate's wording and
/// puts that button's name in, so it reads right in every language.
fn named(sentence: &str, again: &str) -> String {
    sentence.replace("Dehydrate lab again", again)
}

/// What became of the leftovers Azure was still deleting.
#[derive(Default)]
pub(crate) struct Settled {
    pub(crate) gone: Vec<String>,
    /// Label and why: Azure is still at it.
    pub(crate) deleting: Vec<(String, String)>,
    /// Label and why: Azure stopped, so it still exists.
    pub(crate) stopped: Vec<(String, String)>,
    /// Label and why: Azure took the delete, and then could not be read, so
    /// nothing says whether it is gone.
    pub(crate) unread: Vec<(String, String)>,
}

/// Failed reads in a row (a minute) after which a delete Azure took is no
/// longer waited for: it is said as not read, never as still being deleted.
pub(super) const UNREAD_AFTER: u32 = 6;

/// Said of a leftover, or of a change on the lab's record, whose delete
/// Azure took, when Azure could then not be read: not "still being
/// deleted", which no read confirmed. `why`: what Microsoft said, or nothing
/// when the network or the sign-in was lost (the item that lost it says
/// what happened). Each sentence is its own text, with what Microsoft said
/// closed as a sentence between them.
pub(crate) fn leftover_unread(why: Option<&str>, again: &str) -> String {
    let look = named("Choose Dehydrate lab again once Azure can be read: it looks again.", again);
    match why {
        None => format!("{} {look}", "Azure took the delete, but the network or your sign-in was lost before the app could read whether it is gone."),
        // Advice that comes with Microsoft's answer names this cleanup's retry too, not Hydrate's.
        Some(why) => format!("{} {} {look}", "Azure took the delete, but the app could not read whether it is gone.", super::closed(&crate::api::clip(&super::cleanup_reason(why, again), 300))),
    }
}

/// Waits for the leftovers Azure is still deleting (label and address), all
/// together, and says each minute what it waits for.
pub(crate) async fn wait_for_leftovers<F: FnMut(String) + Send>(api: &dyn Api, lab_id: &str, mut pending: Vec<(String, String)>, again: &str, notify: &mut F) -> Settled {
    let mut settled = Settled::default();
    let mut idle: std::collections::HashMap<String, u32> = std::collections::HashMap::new();
    let mut unread: std::collections::HashMap<String, u32> = std::collections::HashMap::new();
    for poll in 0..PENDING_POLLS {
        if pending.is_empty() || halt_reason(lab_id, None).is_some() {
            break;
        }
        let mut still = vec![];
        // The network or the sign-in is gone: every further read fails the same way.
        let mut lost = false;
        for (label, url) in pending {
            if lost {
                still.push((label, url));
                continue;
            }
            let read = api.get_opt(&url).await;
            if read.is_ok() {
                unread.remove(&url);
            }
            match read {
                Ok(None) => settled.gone.push(label),
                Ok(Some(body)) if is_deleting(&body) => {
                    idle.remove(&url);
                    still.push((label, url));
                }
                // There, and Azure is not deleting it (any more).
                Ok(Some(_)) => {
                    let seen = idle.entry(url.clone()).or_default();
                    *seen += 1;
                    if *seen >= STOPPED_AFTER {
                        let why = format!("{} {}", "Azure stopped deleting it, so it still exists and still costs what it cost before.", named("Look at it in the Azure portal (its activity log says why the delete failed), then choose Dehydrate lab again.", again));
                        settled.stopped.push((label, why));
                    } else {
                        still.push((label, url));
                    }
                }
                // A read that failed is asked again next time, for a minute. Then,
                // or at once when access is lost, the wait for it ends: 25
                // minutes of failing reads would only end in "still being
                // deleted", which no read confirmed.
                Err(e) => {
                    let e = e.to_string();
                    if super::access_lost(&e) {
                        lost = true;
                        still.push((label, url));
                        continue;
                    }
                    let seen = unread.entry(url.clone()).or_default();
                    *seen += 1;
                    if *seen >= UNREAD_AFTER {
                        settled.unread.push((label, leftover_unread(Some(&e), again)));
                    } else {
                        still.push((label, url));
                    }
                }
            }
        }
        pending = still;
        if lost {
            settled.unread.extend(pending.drain(..).map(|(label, _)| (label, leftover_unread(None, again))));
        }
        if pending.is_empty() {
            break;
        }
        if poll % 6 == 0 {
            let names: Vec<&str> = pending.iter().map(|(label, _)| label.as_str()).collect();
            notify(format!("Waiting for Azure to finish deleting {} (this can take up to 25 minutes)…", names.join(", ")));
        }
        tokio::time::sleep(POLL).await;
    }
    settled.deleting = pending.into_iter().map(|(label, _)| (label, leftover_still_deleting(again))).collect();
    settled
}

/// Remembers which undos failed, so the leftover search and the billing
/// check look for those objects instead of trusting the record.
pub(super) fn note_undo(journal: &Journal, lab_id: &str, entry_id: i64, failed: bool) -> Result<(), String> {
    let key = sweep::undo_failed_key(entry_id);
    if failed {
        journal.set_output(lab_id, &key, &chrono::Utc::now().to_rfc3339())
    } else {
        journal.delete_output(lab_id, &key)
    }
}

/// What the labs of a subscription share by name (the two Juice Shops, and
/// Front Door before the second one) belongs to the lab a Juice Shop's tag
/// names. The address of that Juice Shop, or None for anything else.
fn shared_shop(url: &str) -> Option<String> {
    use super::{juice, juice_waf};
    let sub = url.split("/subscriptions/").nth(1)?.split('/').next()?;
    if url == juice::shop_url(sub) {
        Some(juice::shop_url(sub))
    } else if url == juice_waf::home_app_url(sub) || url == juice_waf::home_group_url(sub) {
        Some(juice_waf::home_app_url(sub))
    } else {
        None
    }
}

/// Whether another lab uses `url` by now, as [`shared_shop`] says.
async fn another_labs(api: &dyn Api, owner: &str, url: &str) -> Result<bool, String> {
    let Some(shop) = shared_shop(url) else { return Ok(false) };
    let app = super::get_opt_registered(api, &shop).await?;
    Ok(app.as_ref().and_then(|a| a.pointer("/tags/e7lab")).and_then(Value::as_str).is_some_and(|lab| super::is_lab_id(lab) && lab != owner))
}

/// `at_end`: a slow Azure delete may come back as [`UndoOutcome::Deleting`],
/// for the caller to check again at the end, instead of waiting 15 minutes.
pub(super) async fn undo(api: &dyn Api, owner: Option<&str>, change: &Change, at_end: bool) -> Result<UndoOutcome, String> {
    match change {
        Change::Created { delete_url, purge_url, .. } => {
            if let Some(owner) = owner {
                if another_labs(api, owner, delete_url).await? {
                    return Ok(UndoOutcome::Drifted("Left as is: another lab uses it now.".into()));
                }
            }
            // 404: already deleted (by the other computer, the leftover search
            // or an earlier run). Then only a copy still in the recycle bin
            // needs purging, and its absence there is final.
            let mut gone_already = false;
            let deleted = match api.send(Method::Delete, delete_url, None).await {
                Ok(r) if r.not_there() && crate::api::foundry_not_reached(delete_url, &r.body.to_string()) => return delete_foundry_agent_again(api, delete_url, r).await,
                Ok(r) if r.not_there() => {
                    gone_already = true;
                    Ok(())
                }
                Ok(r) if r.ok() => Ok(()),
                Ok(r) => crate::api::classify(Method::Delete, delete_url, r).map(|_| ()),
                Err(e) => Err(e),
            };
            if gone_already {
                if let Some(purge) = purge_url {
                    if api.get_opt(purge).await?.is_none() {
                        return Ok(UndoOutcome::Removed);
                    }
                }
            }
            match deleted {
                Ok(()) => {}
                // The account that held this agent is already gone (for
                // example its resource group was deleted): so is the agent.
                Err(ApiError::NotFound(_)) => return Ok(UndoOutcome::Removed),
                // The agent's endpoint refuses (403) or no longer answers. That
                // means the agent is gone only if its Foundry account is gone
                // too, which Azure itself has to say: otherwise it is a real
                // refusal and the agent stays on the list.
                Err(ApiError::Permission(m)) if is_foundry_data_plane(delete_url) => {
                    return if foundry_account_gone(api, delete_url).await { Ok(UndoOutcome::Removed) } else { Err(ApiError::Permission(m).to_string()) };
                }
                Err(ApiError::Failed(m)) if is_foundry_data_plane(delete_url) && m.contains("could not be reached (") => {
                    return if foundry_account_gone(api, delete_url).await { Ok(UndoOutcome::Removed) } else { Err(m) };
                }
                // A persona that still holds an admin role (made active on
                // another computer, so not on this one's record) can only be
                // deleted by a token with more rights: take its roles off,
                // then delete it again.
                Err(ApiError::Permission(m)) if graph_user_id(delete_url).is_some() => {
                    let user = graph_user_id(delete_url).expect("matched above");
                    // This lab's own record names this user. A persona made
                    // before 0.3.24 carries no marker; one that carries another
                    // lab's marker is never stripped of its roles.
                    if let Some(lab_id) = owner {
                        if let Some(other) = persona_marker(api, user).await?.filter(|m| !m.is_empty() && *m != sweep::user_marker(lab_id)) {
                            // The app's own sentence first, as below: after Microsoft's
                            // answer it would be cut with it where that is summarised.
                            return Err(format!("{} {}", format_args!("The user carries another lab's marker ({other}), so its admin roles were left as they are."), ApiError::Permission(m)));
                        }
                    }
                    let released = release_directory_roles(api, user)
                        .await
                        .map_err(|e| format!("{} {}", format_args!("Taking the persona's admin roles off first failed too ({}).", crate::api::clip(super::readable_message(&e).trim_end_matches('.'), 200)), ApiError::Permission(m.clone())))?;
                    if released == 0 {
                        return Err(ApiError::Permission(m).to_string());
                    }
                    let mut last = m;
                    let mut deleted = false;
                    for _ in 0..5 {
                        tokio::time::sleep(PURGE_WAIT).await;
                        match api.delete(delete_url).await {
                            Ok(()) | Err(ApiError::NotFound(_)) => {
                                deleted = true;
                                break;
                            }
                            Err(e) => last = e.to_string(),
                        }
                    }
                    if !deleted {
                        // What the app did and the way on come before Microsoft's
                        // answer: after it they would read as the end of that
                        // answer, and be cut with it where it is summarised.
                        return Err(format!("{} {last}", format_args!("Its {released} admin role(s) were taken off; choose Dehydrate lab again in a few minutes.")));
                    }
                }
                // The delete failed, but the object may already be gone (an
                // Entra device goes with its Intune record): only call it left
                // over if a read of the object itself says it is still there.
                // A reference ($ref) cannot be read back that way.
                Err(e) => {
                    if !delete_url.ends_with("/$ref") && matches!(api.get_opt(delete_url).await, Ok(None)) {
                        return Ok(UndoOutcome::Removed);
                    }
                    return Err(e.to_string());
                }
            }
            if is_arm_resource(delete_url) {
                // ARM accepts the delete (202) and removes it in the
                // background; only a 404 proves it is gone. 15 minutes, or
                // a minute and then on with the rest when it can wait.
                if at_end && purge_url.is_none() && can_wait_at_end(delete_url) {
                    match wait_until_gone(api, delete_url, 6, POLL).await {
                        Ok(()) => {}
                        Err(e) if e.starts_with(STILL_DELETING) => return Ok(UndoOutcome::Deleting(delete_url.clone())),
                        Err(_) => wait_until_gone(api, delete_url, 84, POLL).await?,
                    }
                } else {
                    wait_until_gone(api, delete_url, 90, POLL).await?;
                }
            }
            if let Some(purge) = purge_url {
                // The recycle bin can lag a few seconds behind the delete.
                // The recycle bin can lag behind the delete: a 404 means "not
                // listed yet", so only a 2xx proves the purge.
                let mut purged = false;
                for attempt in 0..20 {
                    match api.send(crate::api::Method::Delete, purge, None).await {
                        Ok(r) if r.ok() => {
                            purged = true;
                            break;
                        }
                        // Not listed yet: the soft delete is still settling.
                        Ok(r) if r.not_there() && attempt < 19 => tokio::time::sleep(PURGE_WAIT).await,
                        Ok(r) if r.not_there() => {}
                        // A 429 comes back only after the client's own waits
                        // (a few minutes): try it twice more, not 19 times.
                        Ok(r) if r.status == 429 && attempt < 2 => tokio::time::sleep(PURGE_WAIT).await,
                        Ok(r) if r.status >= 500 && attempt < 19 => tokio::time::sleep(PURGE_WAIT).await,
                        Ok(r) => return Err(format!("{} {PURGE_AGAIN}", format_args!("Deleted, but could not purge it (HTTP {}).", r.status))),
                        Err(_) if attempt < 19 => tokio::time::sleep(PURGE_WAIT).await,
                        Err(e) => return Err(format!("Deleted, but could not purge from the recycle bin: {e}")),
                    }
                }
                // Two minutes of 404s: nothing left to purge (already purged
                // by an earlier run, or Azure purged it itself).
                if !purged && api.get_opt(purge).await?.is_some() {
                    return Err(format!("{} {PURGE_AGAIN}", "Deleted, but it is still in the recycle bin."));
                }
            }
            Ok(UndoOutcome::Removed)
        }
        Change::Patched { url, prior, .. } if licenses::is_borrow(change) => licenses::give_back(api, url, prior, true).await,
        Change::Patched { url, restore_method, prior, applied, compare_keys, .. } => {
            let Some(current) = api.get_opt(url).await? else {
                return Ok(UndoOutcome::Drifted("Left as is: this setting no longer exists in the tenant, so there is nothing to put back.".into()));
            };
            // A key that starts with / is a JSON pointer into the setting.
            let at = |value: &'_ serde_json::Value, key: &str| if key.starts_with('/') { value.pointer(key).cloned() } else { value.get(key).cloned() };
            let drifted = compare_keys.iter().any(|k| at(&current, k) != at(applied, k));
            // Already back at the value from before the lab: an earlier run
            // restored it, or the change was recorded but never made.
            if drifted && compare_keys.iter().all(|k| at(&current, k) == at(prior, k)) {
                return Ok(UndoOutcome::Removed);
            }
            if drifted {
                return Ok(UndoOutcome::Drifted(format!(
                    "Left as is: someone changed this setting after the lab did ({}).",
                    compare_keys.join(", ")
                )));
            }
            let method = if restore_method == "PUT" { Method::Put } else { Method::Patch };
            if let Some(restore) = surgical_restore(api, url, prior, applied, &current).await? {
                return Ok(restore);
            }
            api.call(method, url, Some(prior.clone())).await?;
            Ok(UndoOutcome::Removed)
        }
        Change::RoleAssigned { principal_id, role_definition_id, .. } => {
            // The lab's assignment may have ended and someone else given the
            // same role since: that one is not the lab's to remove. Only a
            // clear answer keeps it; when Microsoft cannot say, it is removed.
            if let Some(lab_id) = owner {
                if let Ok(notes) = ledger::given_by(api, principal_id, role_definition_id).await {
                    let lab_note = format!("E7 lab {lab_id} ");
                    if !notes.is_empty() && notes.iter().all(|n| n.as_deref().is_some_and(|n| !n.starts_with(&lab_note))) {
                        return Ok(UndoOutcome::Drifted("Left as is: the lab's assignment has ended and someone else gave this role since.".into()));
                    }
                }
            }
            let body = serde_json::json!({
                "action": "adminRemove",
                "principalId": principal_id,
                "roleDefinitionId": role_definition_id,
                "directoryScopeId": "/",
                "justification": "E7 lab dehydration"
            });
            match api
                .call(Method::Post, &format!("{}/v1.0/roleManagement/directory/roleAssignmentScheduleRequests", crate::api::GRAPH), Some(body))
                .await
            {
                Ok(_) => Ok(UndoOutcome::Removed),
                // Already gone, e.g. the user was deleted first or the grant expired.
                Err(ApiError::NotFound(_)) => Ok(UndoOutcome::Removed),
                Err(ApiError::Failed(m)) if ["RoleAssignmentDoesNotExist", "RoleAssignmentScheduleDoesNotExist", "\"code\":\"NotFound\"", "ResourceNotFound"].iter().any(|code| m.contains(code)) => Ok(UndoOutcome::Removed),
                Err(e) => Err(e.to_string()),
            }
        }
        Change::Manual { undo_hint, portal_url, .. } => Ok(UndoOutcome::Manual(undo_hint.clone(), portal_url.clone())),
        Change::Pending { label, find_url, name_field, name, delete_url, purge_url } => {
            // Find what the interrupted create may have made, by its name.
            let Some(found) = api.get_opt(find_url).await? else { return Ok(UndoOutcome::Removed) };
            let items: Vec<Value> = match found.get("value").and_then(Value::as_array) {
                Some(list) => list.iter().filter(|item| match (name_field, name) {
                    (Some(field), Some(name)) => item.get(field).and_then(Value::as_str) == Some(name.as_str()),
                    _ => true,
                }).cloned().collect(),
                None => vec![found],
            };
            for item in items {
                let id = item.get("id").and_then(Value::as_str).unwrap_or_default();
                if id.is_empty() {
                    return Err(format!("{label}: found it, but without an id. Remove it in the portal."));
                }
                let created = Change::Created { label: label.clone(), delete_url: delete_url.replace("{id}", id), purge_url: purge_url.as_ref().map(|p| p.replace("{id}", id)) };
                // A user found by name only: never another lab's or anyone else's.
                if let (Some(lab_id), Some(user)) = (owner, graph_user_id(&delete_url.replace("{id}", id))) {
                    if !persona_is_labs(api, user, lab_id).await? {
                        return Ok(UndoOutcome::Drifted(format!("Left as is: a user named like {label} exists, but it does not carry this lab's marker, so it is not the lab's.")));
                    }
                }
                Box::pin(undo(api, owner, &created, false)).await?;
            }
            Ok(UndoOutcome::Removed)
        }
    }
}
