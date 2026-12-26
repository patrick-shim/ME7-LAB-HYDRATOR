//! Undoing one recorded change: a setting put back as it was, an object
//! deleted (Azure until it answers 404, the recycle bin purged), and an
//! object an interrupted run may have made, found by its name.

use super::journal::Change;
use super::juice::Home;
use super::juice_waf::FrontDoor;
use super::{ledger, licenses, pim, sweep, targets};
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

/// A change only a newer version of the app knows how to undo.
pub(super) const NEWER_CHANGE: &str = "A newer version of the app made this change, and this version does not know how to undo it. Update the app (App settings > Check for updates), then choose Dehydrate lab again.";

fn target_ids(value: &serde_json::Value) -> Vec<String> {
    value
        .get("includeTargets")
        .and_then(serde_json::Value::as_array)
        .map(|t| t.iter().filter_map(|x| x.get("id").and_then(serde_json::Value::as_str).map(str::to_owned)).collect())
        .unwrap_or_default()
}

/// Restores tenant-wide policies without wiping what an admin added later:
/// TAP loses only the lab's target (and is turned off only if nothing else
/// remains); MDM scope goes back to "none" only if no other group is in it;
/// a traffic profile's assignment loses only the lab group.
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
    if applied.get("assignmentRules").is_some() {
        let lab_group = applied.get("labGroupId").and_then(serde_json::Value::as_str).unwrap_or_default();
        if super::gsa::reach_by_rules(current, lab_group).is_none() {
            return Err(another_form("assignmentRules"));
        }
        if let Some(rules) = super::gsa::rules_without_lab(current, prior, lab_group) {
            api.call(Method::Patch, url, Some(rules)).await?;
        }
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
    error.contains("/devices/") && error.contains(" returned 403")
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
pub(super) fn is_deleting(body: &Value) -> bool {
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
    let mut released = 0;
    for assignment in api.list(&list).await.map_err(|e| e.to_string())? {
        let role = assignment.get("roleDefinitionId").and_then(Value::as_str).unwrap_or_default();
        let scope = assignment.get("directoryScopeId").and_then(Value::as_str).unwrap_or("/");
        let body = serde_json::json!({
            "action": "adminRemove", "principalId": user_id, "roleDefinitionId": role, "directoryScopeId": scope,
            "justification": "ME7 lab dehydration",
        });
        let requests = format!("{graph}/v1.0/roleManagement/directory/roleAssignmentScheduleRequests");
        let refused = match api.call(Method::Post, &requests, Some(body)).await {
            Ok(answer) => {
                pim::check(&answer, pim::Asked::Remove)?;
                false
            }
            // Without an answer nothing is known: the next Dehydrate asks again.
            Err(e) if !e.definitely_refused() => return Err(e.to_string()),
            Err(_) => true,
        };
        if refused {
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

/// What the labs of a subscription share by name (the two Juice Shops, and
/// Front Door before the second one; the home they run in, with its DNS
/// zone) belongs to the lab a Juice Shop's tag
/// names. The subscription and the addresses that Juice Shop can have (the
/// second one runs in either home), or None for anything else.
fn shared_shop(url: &str) -> Option<(&str, Vec<String>)> {
    let sub = url.split("/subscriptions/").nth(1)?.split('/').next()?;
    let homes = Home::all(sub);
    if homes.iter().any(|home| url == home.app_url() || url == home.waf_app_url()) {
        Some((sub, vec![url.to_owned()]))
    } else if let Some(home) = homes.iter().find(|home| url == home.environment_url() || targets::is_zone_in(home, url)) {
        // The home both Juice Shops run in, and the DNS zone of DVWA and
        // WebGoat in it, which need the first Juice Shop.
        Some((sub, vec![home.app_url(), home.waf_app_url()]))
    } else if FrontDoor::all(sub).iter().any(|door| url == door.group_url()) {
        Some((sub, homes.iter().map(Home::waf_app_url).collect()))
    } else {
        None
    }
}

/// Whether another lab uses `url` by now, as [`shared_shop`] says. A lab
/// whose resource group is gone uses nothing: left for it, the Juice Shop
/// would bill for nobody (`juice::owner_of` takes it over then).
async fn another_labs(api: &dyn Api, owner: &str, url: &str) -> Result<bool, String> {
    let Some((sub, shops)) = shared_shop(url) else { return Ok(false) };
    for shop in &shops {
        let app = super::get_opt_registered(api, shop).await?;
        let tagged = app.as_ref().map(super::naming::lab_of).filter(|lab| super::is_lab_id(lab) && *lab != owner);
        if let Some(lab) = tagged {
            if super::juice::lab_group_there(api, sub, lab).await? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Undoes one recorded change. `at_end`: a slow Azure delete may come back
/// as [`UndoOutcome::Deleting`], for the caller to check again at the end,
/// instead of waiting 15 minutes.
pub(super) async fn undo(api: &dyn Api, owner: Option<&str>, change: &Change, at_end: bool) -> Result<UndoOutcome, String> {
    match change {
        Change::Created { delete_url, purge_url, .. } => delete_created(api, owner, delete_url, purge_url.as_deref(), at_end).await,
        Change::Patched { url, prior, .. } if licenses::is_borrow(change) => licenses::give_back(api, url, prior, true).await,
        Change::Patched { url, restore_method, prior, applied, compare_keys, .. } => put_back(api, url, restore_method, prior, applied, compare_keys).await,
        Change::RoleAssigned { principal_id, role_definition_id, .. } => take_role_back(api, owner, principal_id, role_definition_id).await,
        Change::Manual { undo_hint, portal_url, .. } => Ok(UndoOutcome::Manual(undo_hint.clone(), portal_url.clone())),
        // Kept on the record, and the lab is not called clean.
        Change::Unknown { .. } => Err(NEWER_CHANGE.into()),
        Change::Pending { label, find_url, name_field, name, delete_url, purge_url } => {
            let named = name_field.as_deref().zip(name.as_deref());
            delete_interrupted(api, owner, label, find_url, named, delete_url, purge_url.as_deref()).await
        }
    }
}

/// Deletes an object the lab made, until it is gone and its copy in the
/// recycle bin is purged.
async fn delete_created(api: &dyn Api, owner: Option<&str>, delete_url: &str, purge_url: Option<&str>, at_end: bool) -> Result<UndoOutcome, String> {
    if let Some(owner) = owner {
        if another_labs(api, owner, delete_url).await? {
            return Ok(UndoOutcome::Drifted("Left as is: another lab uses it now.".into()));
        }
    }
    let refused = match api.send(Method::Delete, delete_url, None).await {
        Ok(r) if r.not_there() && crate::api::foundry_not_reached(delete_url, &r.body.to_string()) => return delete_foundry_agent_again(api, delete_url, r).await,
        // Already deleted (by the other computer, the leftover search or an
        // earlier run). Then only a copy still in the recycle bin needs
        // purging, and its absence there is final.
        Ok(r) if r.not_there() => match purge_url {
            Some(purge) if api.get_opt(purge).await?.is_none() => return Ok(UndoOutcome::Removed),
            _ => None,
        },
        Ok(r) if r.ok() => None,
        Ok(r) => crate::api::classify(Method::Delete, delete_url, r).err(),
        Err(e) => Some(e),
    };
    if let Some(refused) = refused {
        if after_refused_delete(api, owner, delete_url, refused).await? == Refused::GoneAlready {
            return Ok(UndoOutcome::Removed);
        }
    }
    if is_arm_resource(delete_url) {
        // ARM accepts the delete (202) and removes it in the background; only
        // a 404 proves it is gone. 15 minutes, or a minute and then on with
        // the rest when it can wait.
        if at_end && purge_url.is_none() && can_wait_at_end(delete_url) {
            match wait_until_gone(api, delete_url, 6, POLL).await {
                Ok(()) => {}
                Err(e) if e.starts_with(STILL_DELETING) => return Ok(UndoOutcome::Deleting(delete_url.to_owned())),
                Err(_) => wait_until_gone(api, delete_url, 84, POLL).await?,
            }
        } else {
            wait_until_gone(api, delete_url, 90, POLL).await?;
        }
    }
    if let Some(purge) = purge_url {
        purge_from_bin(api, purge).await?;
    }
    Ok(UndoOutcome::Removed)
}

/// What a refused delete turned out to be, when it was no failure.
#[derive(PartialEq)]
enum Refused {
    /// The object was gone already.
    GoneAlready,
    /// It is deleted now, or Azure is deleting it: waited for and purged as usual.
    Deleted,
}

/// A delete that was refused or got no answer: the object may be gone all
/// the same, or go once what holds it is taken away. An error when it is
/// still there.
async fn after_refused_delete(api: &dyn Api, owner: Option<&str>, delete_url: &str, refused: ApiError) -> Result<Refused, String> {
    match refused {
        ApiError::NotFound(_) => Ok(Refused::GoneAlready),
        // The agent's endpoint refuses (403), gives no token or no longer answers. That means
        // the agent is gone only if its Foundry account is gone too (deleted
        // with its resource group, say), which Azure itself has to say:
        // otherwise it is a real refusal and the agent stays on the list.
        ApiError::Permission(_) | ApiError::SignedOut(_) if is_foundry_data_plane(delete_url) => {
            if foundry_account_gone(api, delete_url).await { Ok(Refused::GoneAlready) } else { Err(refused.to_string()) }
        }
        ApiError::Failed(m) if is_foundry_data_plane(delete_url) && m.contains("could not be reached (") => {
            if foundry_account_gone(api, delete_url).await { Ok(Refused::GoneAlready) } else { Err(m.to_string()) }
        }
        ApiError::Permission(m) if graph_user_id(delete_url).is_some() => {
            let user = graph_user_id(delete_url).expect("matched above");
            delete_persona_with_roles(api, owner, delete_url, user, m.to_string()).await?;
            Ok(Refused::Deleted)
        }
        // A reference ($ref) cannot be read back.
        e if delete_url.ends_with("/$ref") => Err(e.to_string()),
        // The object may already be gone (an Entra device goes with its Intune
        // record): only call it left over if a read of the object itself says
        // it is still there.
        e => match api.get_opt(delete_url).await {
            Ok(None) => Ok(Refused::GoneAlready),
            // Refused because Azure is deleting it already.
            Ok(Some(found)) if e.status() == Some(409) && is_arm_resource(delete_url) && is_deleting(&found) => Ok(Refused::Deleted),
            _ => Err(e.to_string()),
        },
    }
}

/// Deletes a persona that still holds an admin role (made active on another
/// computer, so not on this one's record). Only a token with more rights can
/// delete such a user: its roles are taken off first. `refused`: what
/// Microsoft said to the first delete.
async fn delete_persona_with_roles(api: &dyn Api, owner: Option<&str>, delete_url: &str, user: &str, refused: String) -> Result<(), String> {
    // This lab's own record names this user. A persona made before 0.3.24
    // carries no marker; one that carries another lab's marker is never
    // stripped of its roles. In each error the app's own sentence comes
    // first: after Microsoft's answer it would read as the end of that
    // answer, and be cut with it where it is summarised.
    if let Some(lab_id) = owner {
        if let Some(other) = persona_marker(api, user).await?.filter(|m| !m.is_empty() && *m != sweep::user_marker(lab_id)) {
            return Err(format!("{} {}", format_args!("The user carries another lab's marker ({other}), so its admin roles were left as they are."), ApiError::Permission(refused.into())));
        }
    }
    let released = release_directory_roles(api, user)
        .await
        .map_err(|e| format!("{} {}", format_args!("Taking the persona's admin roles off first failed too ({}).", crate::api::clip(super::readable_message(&e).trim_end_matches('.'), 200)), ApiError::Permission(refused.clone().into())))?;
    if released == 0 {
        return Err(ApiError::Permission(refused.into()).to_string());
    }
    let mut last = refused;
    for _ in 0..5 {
        tokio::time::sleep(PURGE_WAIT).await;
        match api.delete(delete_url).await {
            Ok(()) | Err(ApiError::NotFound(_)) => return Ok(()),
            Err(e) => last = e.to_string(),
        }
    }
    Err(format!("{} {last}", format_args!("Its {released} admin role(s) were taken off; choose Dehydrate lab again in a few minutes.")))
}

/// Purges a deleted object's copy from the recycle bin. The bin can lag
/// behind the delete: a 404 means "not listed yet", so only a 2xx proves
/// the purge.
async fn purge_from_bin(api: &dyn Api, purge: &str) -> Result<(), String> {
    for attempt in 0..20 {
        let last = attempt == 19;
        match api.send(Method::Delete, purge, None).await {
            Ok(r) if r.ok() => return Ok(()),
            Ok(r) if r.not_there() => {}
            // A 429 comes back only after the client's own waits (a few
            // minutes): tried twice more, not 19 times.
            Ok(r) if (r.status == 429 && attempt < 2) || (r.status >= 500 && !last) => {}
            Ok(r) => return Err(format!("{} {PURGE_AGAIN}", format_args!("Deleted, but could not purge it (HTTP {}).", r.status))),
            Err(_) if !last => {}
            Err(e) => return Err(format!("Deleted, but could not purge from the recycle bin: {e}")),
        }
        if !last {
            tokio::time::sleep(PURGE_WAIT).await;
        }
    }
    // Two minutes of 404s: nothing left to purge (already purged by an
    // earlier run, or Azure purged it itself), unless it is still listed.
    if api.get_opt(purge).await?.is_some() {
        return Err(format!("{} {PURGE_AGAIN}", "Deleted, but it is still in the recycle bin."));
    }
    Ok(())
}

/// Said when Microsoft's answer holds a setting the lab changed no longer, or
/// in a form this version does not know. The record stays.
fn another_form(setting: &str) -> String {
    format!("Microsoft's answer no longer holds the setting '{setting}', so the app cannot tell whether someone changed it since, and left it as it is. The app keeps it on its list. On App settings, choose Check for updates, then choose Dehydrate lab again.")
}

/// Puts a setting back as it was before the lab, unless someone changed it since.
async fn put_back(api: &dyn Api, url: &str, restore_method: &str, prior: &Value, applied: &Value, compare_keys: &[String]) -> Result<UndoOutcome, String> {
    let Some(current) = api.get_opt(url).await? else {
        return Ok(UndoOutcome::Drifted("Left as is: this setting no longer exists in the tenant, so there is nothing to put back.".into()));
    };
    // A key that starts with / is a JSON pointer into the setting.
    let at = |value: &'_ serde_json::Value, key: &str| if key.starts_with('/') { value.pointer(key).cloned() } else { value.get(key).cloned() };
    // Microsoft always gives these fields: without one, its answer has another
    // form, which says nothing about who changed what. The record stays.
    if let Some(missing) = compare_keys.iter().find(|k| at(&current, k).is_none() && at(applied, k).is_some_and(|v| !v.is_null())) {
        return Err(another_form(missing.rsplit('/').next().unwrap_or(missing)));
    }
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

/// Takes an admin role back that the lab gave.
async fn take_role_back(api: &dyn Api, owner: Option<&str>, principal_id: &str, role_definition_id: &str) -> Result<UndoOutcome, String> {
    // The lab's assignment may have ended and someone else given the
    // same role since: that one is not the lab's to remove. Only a
    // clear answer keeps it; when Microsoft cannot say, it is removed.
    if let Some(lab_id) = owner {
        if let Ok(notes) = ledger::given_by(api, principal_id, role_definition_id).await {
            let lab_note = super::naming::named(lab_id, format!("ME7 lab {lab_id} "));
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
        "justification": "ME7 lab dehydration"
    });
    match api
        .call(Method::Post, &format!("{}/v1.0/roleManagement/directory/roleAssignmentScheduleRequests", crate::api::GRAPH), Some(body))
        .await
    {
        Ok(answer) => {
            if pim::check(&answer, pim::Asked::Remove)? != pim::State::Finished {
                role_is_gone(api, principal_id, role_definition_id).await?;
            }
            Ok(UndoOutcome::Removed)
        }
        // Already gone, e.g. the user was deleted first or the grant expired.
        Err(ApiError::NotFound(_)) => Ok(UndoOutcome::Removed),
        Err(ApiError::Failed(m)) if ["RoleAssignmentDoesNotExist", "RoleAssignmentScheduleDoesNotExist", "\"code\":\"NotFound\"", "ResourceNotFound"].iter().any(|code| m.contains(code)) => Ok(UndoOutcome::Removed),
        Err(e) => Err(e.to_string()),
    }
}

/// PIM took the request to remove a role without saying that it is done:
/// reads until the role is no longer active.
async fn role_is_gone(api: &dyn Api, principal: &str, role: &str) -> Result<(), String> {
    for attempt in 0..5 {
        if attempt > 0 {
            tokio::time::sleep(PURGE_WAIT).await;
        }
        if ledger::given_by(api, principal, role).await?.is_empty() {
            return Ok(());
        }
    }
    Err("Entra PIM took the request to remove this role, but the role is still active. Choose Dehydrate lab again in a few minutes.".into())
}

/// Finds what an interrupted create may have made, by its name (field and
/// value), and deletes it.
async fn delete_interrupted(api: &dyn Api, owner: Option<&str>, label: &str, find_url: &str, named: Option<(&str, &str)>, delete_url: &str, purge_url: Option<&str>) -> Result<UndoOutcome, String> {
    let Some(found) = api.get_opt(find_url).await? else { return Ok(UndoOutcome::Removed) };
    let items: Vec<Value> = match found.get("value").and_then(Value::as_array) {
        Some(page) => {
            // A name is looked for in the whole list, not only its first page.
            let more = ["@odata.nextLink", "nextLink"].iter().any(|link| found.get(*link).is_some_and(|l| !l.is_null()));
            let all = if more { api.list(find_url).await? } else { page.clone() };
            all.into_iter().filter(|item| named.is_none_or(|(field, name)| item.get(field).and_then(Value::as_str) == Some(name))).collect()
        }
        None => vec![found],
    };
    for item in items {
        let id = item.get("id").and_then(Value::as_str).unwrap_or_default();
        if id.is_empty() {
            return Err(format!("{label}: found it, but without an id. Remove it in the portal."));
        }
        let created = Change::Created { label: label.to_owned(), delete_url: delete_url.replace("{id}", id), purge_url: purge_url.map(|p| p.replace("{id}", id)) };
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
