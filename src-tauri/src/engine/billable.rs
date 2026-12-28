//! Save cost: the lab's resources that bill every month are removed, and the
//! lab's licenses given back, while the tenant configuration stays.

use super::errors::cleanup_reason;
use super::journal::{Change, Entry, Journal, StepState};
use super::plan::{built_steps, has_built};
use super::removal::{Cleanup, Removal};
use super::report::{DehydrateReport, Residual};
use super::teardown::{check_agent_identity_gone, dehydrate_preview, identity_gone};
use super::tenant_wide::still_used_by;
use super::undo::UndoOutcome;
use super::{easm, exposure_graph, identity, juice, juice_waf, ledger, licenses, scenarios, secops, LabContext, Step, StepInfo};
use crate::api::{Api, Method};
use serde::Serialize;

/// Steps whose resources cost money every month. Save cost undoes just these
/// and keeps everything else (identities, groups, policies, Defender and
/// Intune configuration), so the lab can be rebuilt later by hydrating again. The weather server and its AI gateway live in
/// the resource group: they are listed so Save cost names them and the next
/// Hydrate rebuilds them, instead of showing them as done.
pub const BILLABLE_STEPS: &[&str] = &[
    "session-host", "intune-enrollment", "sentinel", "entra-diagnostics", "log-analytics", "budget",
    "mcp-agent-tool", "mcp-gateway", "mcp-server", "juice-domain", "juice-shop", "juice-waf-home", "juice-waf",
    "foundry-agent", "foundry-access", "foundry-model", "foundry-project", "foundry-account", "resource-group",
    "scenario-cloud", "scenario-defender", "identity-servers", "easm-workspace",
    "dvwa", "webgoat", "targets-network",
];

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BillableItem {
    pub label: String,
    pub step_id: String,
    /// Estimated monthly saving of the step this item belongs to (beside the resource it made).
    pub monthly_usd: u32,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BillablePreview {
    pub items: Vec<BillableItem>,
    /// Personas that hold a license the lab assigned.
    pub licensed_personas: usize,
    pub monthly_usd: u32,
}

/// The line a step's price stands beside: the first resource it made, not a
/// role it gave afterwards. `entries` are newest first.
fn priced_entry(entries: &[Entry], step_id: &str) -> i64 {
    let mut of_step = entries.iter().filter(|entry| entry.step_id == step_id);
    let made = |entry: &&Entry| matches!(&entry.change, Change::Created { delete_url, .. } if !delete_url.to_ascii_lowercase().contains("/roleassignments/"));
    of_step.clone().rev().find(made).or_else(|| of_step.next()).map_or(0, |entry| entry.id)
}

pub fn billable_preview(journal: &Journal, lab_id: &str, catalog: &[Box<dyn Step>], licensed_personas: usize) -> Result<BillablePreview, String> {
    let mut items = vec![];
    let mut counted: Vec<String> = vec![];
    // The Perception scenario's price follows the server size it was built as.
    let scenario_size = journal.output(lab_id, scenarios::SIZE_KEY)?;
    // The Active Directory servers' price follows the sizes they were built as.
    let identity_usd = identity::recorded_usd(journal, lab_id)?;
    let estimate = |info: StepInfo| match (&scenario_size, info.id) {
        (Some(size), scenarios::CLOUD_STEP) => scenarios::monthly_usd(size),
        (_, identity::SERVERS_STEP) => identity_usd,
        // Front Door is counted on its own line (the WAF home's).
        (_, juice_waf::STEP) => juice::MONTHLY_USD,
        _ => info.est_monthly_usd,
    };
    let front_door = juice_waf::front_door_usd(&journal.output(lab_id, juice_waf::TIER_KEY)?.unwrap_or_default());
    let mut entries = dehydrate_preview(journal, lab_id)?;
    entries.retain(|entry| BILLABLE_STEPS.contains(&entry.step_id.as_str()));
    let priced: Vec<i64> = entries.iter().map(|entry| priced_entry(&entries, &entry.step_id)).collect();
    for (entry, priced) in entries.into_iter().zip(priced) {
        let cost = match entry.id == priced {
            false => 0,
            true if entry.step_id == juice_waf::HOME_STEP => front_door,
            true => catalog.iter().find(|s| s.info().id == entry.step_id).map_or(0, |s| estimate(s.info())),
        };
        counted.push(entry.step_id.clone());
        items.push(BillableItem { label: entry.change.label().to_owned(), step_id: entry.step_id, monthly_usd: cost });
    }
    // Resources deployed inside the resource group (the VM, its disk and
    // network) have no entry of their own; they go with the group, so they
    // count only while the group is on record. A step done because it was
    // not chosen built nothing, and the Defender plans are a subscription
    // setting, never deleted with a group.
    if counted.iter().any(|c| c == "resource-group") {
        for step in catalog.iter().map(|s| s.info()).filter(|i| BILLABLE_STEPS.contains(&i.id) && !counted.iter().any(|c| c == i.id) && i.id != scenarios::PLANS_STEP) {
            // Built, also when its option is off now; or cut off or failed
            // after Azure took the deployment, which goes on by itself.
            let there = has_built(journal, lab_id, step.id)?
                || (step.id == "session-host" && matches!(journal.step_state(lab_id, step.id)?, StepState::Failed | StepState::Running) && journal.output(lab_id, "vmSize")?.is_some());
            if there && step.est_monthly_usd > 0 {
                items.push(BillableItem { label: format!("{} (deleted with the resource group)", step.title), step_id: step.id.into(), monthly_usd: estimate(step.clone()) });
            }
        }
    }
    let monthly_usd = items.iter().map(|i| i.monthly_usd).sum();
    Ok(BillablePreview { items, licensed_personas, monthly_usd })
}

/// Whether another lab in the tenant recorded the same persona users: they
/// are shared by name across labs, and so are their licenses.
fn personas_shared(lab: &LabContext, journal: &Journal, persona_user_ids: &[String]) -> Result<bool, String> {
    for other in &lab.other_labs {
        if journal.outputs(&other.lab_id)?.iter().any(|(key, value)| key.starts_with("user:") && persona_user_ids.contains(value)) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Takes the lab's licenses back from its personas, then gives the ones
/// borrowed from sample users back to them. `halted`: Save cost stopped
/// early, so nothing more is tried.
#[allow(clippy::too_many_arguments)]
async fn return_licenses<F>(lab: &LabContext, api: &dyn Api, journal: &Journal, persona_user_ids: &[String], halted: bool, report: &mut DehydrateReport, put_back: &mut Vec<String>, notify: &mut F) -> Result<(), String>
where
    F: FnMut(String) + Send,
{
    if persona_user_ids.is_empty() {
        return Ok(());
    }
    if personas_shared(lab, journal, persona_user_ids)? {
        report.residuals.push(Residual { label: "Persona licenses".into(), reason: "Kept: another lab in this tenant still uses these personas.".into(), portal_url: None });
        return Ok(());
    }
    if halted {
        return Ok(());
    }
    let (mut returned_all, mut returned_any) = (true, false);
    for id in persona_user_ids {
        match return_license(lab, api, journal, id, report, notify).await? {
            Some(true) => returned_any = true,
            Some(false) => returned_all = false,
            None => {}
        }
    }
    // The seats are free again: the licenses borrowed from sample users go
    // back to them now, before their mailboxes are at risk.
    if returned_all {
        give_back_borrowed(lab, api, journal, report, put_back, notify).await?;
    }
    if returned_any && returned_all {
        journal.set_step(&lab.lab_id, "licenses", StepState::Pending, "Licenses returned to save cost. Continue hydrating gives them back.")?;
    }
    Ok(())
}

/// Takes back the licenses the lab gave one persona (also under an earlier
/// license option) and the one its options name now. True when Microsoft took
/// them, false when it refused, None when the persona holds none of them: a
/// second Save cost, or one that never got a license, has nothing to return.
async fn return_license<F>(lab: &LabContext, api: &dyn Api, journal: &Journal, id: &str, report: &mut DehydrateReport, notify: &mut F) -> Result<Option<bool>, String>
where
    F: FnMut(String) + Send,
{
    let skus = licenses::to_take_back(journal, &lab.lab_id, id, &lab.options.license_sku_id)?;
    if skus.is_empty() {
        return Ok(None);
    }
    // A persona that cannot be read is asked for all of them.
    let user = match api.get_opt(&format!("https://graph.microsoft.com/v1.0/users/{id}?$select=userPrincipalName,assignedLicenses,licenseAssignmentStates")).await {
        Ok(Some(user)) => Some(user),
        Ok(None) => return Ok(None),
        Err(_) => None,
    };
    let name = user.as_ref().and_then(|u| u.get("userPrincipalName")).and_then(serde_json::Value::as_str).unwrap_or(id).to_owned();
    let held = skus.iter().filter(|sku| user.as_ref().is_none_or(|u| licenses::holds(u, sku)));
    // A license a group gives the persona is not the lab's, and Microsoft
    // refuses to take it from the user: said, never tried.
    let (inherited, held): (Vec<&String>, Vec<&String>) = held.partition(|sku| user.as_ref().is_some_and(|u| licenses::only_from_group(u, sku)));
    if !inherited.is_empty() {
        report.residuals.push(Residual { label: format!("License of {name}"), reason: licenses::FROM_GROUP.into(), portal_url: None });
    }
    if held.is_empty() {
        journal.delete_output(&lab.lab_id, &licenses::assigned_key(id))?;
        return Ok(None);
    }
    notify(format!("Returning the license of {name} to the pool…"));
    let taken = api.call(Method::Post, &format!("https://graph.microsoft.com/v1.0/users/{id}/assignLicense"), Some(serde_json::json!({ "addLicenses": [], "removeLicenses": held }))).await;
    if let Err(e) = taken {
        crate::activitylog::write(&lab.lab_id, "error", "licenses", &format!("Save cost: could not return the license of {name}: {e}"));
        report.residuals.push(Residual { label: format!("License of {name}"), reason: cleanup_reason(&e.to_string(), "Save cost again"), portal_url: None });
        return Ok(Some(false));
    }
    journal.delete_output(&lab.lab_id, &licenses::assigned_key(id))?;
    report.removed.push(format!("License of {name}"));
    Ok(Some(true))
}

/// Gives the licenses borrowed from sample users back to them.
async fn give_back_borrowed<F>(lab: &LabContext, api: &dyn Api, journal: &Journal, report: &mut DehydrateReport, put_back: &mut Vec<String>, notify: &mut F) -> Result<(), String>
where
    F: FnMut(String) + Send,
{
    for entry in dehydrate_preview(journal, &lab.lab_id)?.into_iter().filter(|e| licenses::is_borrow(&e.change)) {
        let Change::Patched { url, prior, label, .. } = &entry.change else { continue };
        notify(format!("Giving back {label}…"));
        match licenses::give_back(api, url, prior, true).await {
            Ok(UndoOutcome::Removed) => {
                journal.mark_undone(entry.id)?;
                put_back.extend(ledger::key_of(&entry));
                report.removed.push(label.clone());
            }
            Ok(UndoOutcome::Drifted(reason)) | Ok(UndoOutcome::Manual(reason, _)) => {
                journal.mark_undone(entry.id)?;
                report.residuals.push(Residual { label: label.clone(), reason, portal_url: None });
            }
            Ok(UndoOutcome::Deleting(_)) => {}
            Err(e) => report.residuals.push(Residual { label: label.clone(), reason: format!("Not given back: {e} Choose Save cost again; Microsoft deletes a mailbox about 30 days after its license is removed."), portal_url: None }),
        }
    }
    Ok(())
}

/// The steps whose resources Save cost removed start over, so the next
/// Hydrate builds them again. `recorded`: the steps something was recorded
/// for when Save cost started. `handed_over`: the steps whose setting stays
/// for another lab, with that lab.
fn start_over_what_went(lab: &LabContext, journal: &Journal, recorded: &[String], handed_over: &[(String, String)]) -> Result<(), String> {
    // A step is shown as removed only when nothing it recorded is still open.
    let still_open: Vec<String> = dehydrate_preview(journal, &lab.lab_id)?.into_iter().map(|e| e.step_id).collect();
    // What was learned about the old workspace does not hold for a new one.
    if !still_open.iter().any(|s| s == "resource-group") {
        for key in [secops::VERIFIED_KEY, "defenderPortalWorkspace"] {
            journal.delete_output(&lab.lab_id, key)?;
        }
    }
    if recorded.iter().any(|r| r == easm::WORKSPACE_STEP) && !still_open.iter().any(|s| s == easm::WORKSPACE_STEP) {
        exposure_graph::forget(journal, &lab.lab_id)?;
        if has_built(journal, &lab.lab_id, exposure_graph::STEP)? {
            journal.set_step(&lab.lab_id, exposure_graph::STEP, StepState::Pending, "The Defender EASM workspace was removed to save cost. Continue hydrating builds it again.")?;
        }
    }
    // A step left out by the lab's options built nothing: it stays as it is.
    // One that failed on what is now removed (a reset that did not finish, a
    // build cut off) no longer has anything to fail on: it starts over too.
    let built = built_steps(journal, &lab.lab_id)?;
    for step in BILLABLE_STEPS.iter().chain(["defender-portal"].iter()) {
        let failed_on_it = recorded.iter().any(|r| r == step) && journal.step_state(&lab.lab_id, step)? == StepState::Failed;
        if (built.iter().any(|b| b == step) || failed_on_it) && !still_open.iter().any(|s| s == step) {
            let kept_for = handed_over.iter().find(|(id, _)| id == step && !recorded.contains(id)).map(|(_, other)| other);
            let said = kept_for.map_or_else(|| "Removed to save cost. Continue hydrating builds it again.".to_owned(), |other| format!("Not removed: lab {other} still uses it. Continue hydrating looks at it again for this lab."));
            journal.set_step(&lab.lab_id, step, StepState::Pending, &said)?;
        } else if has_built(journal, &lab.lab_id, step)? && !still_open.iter().any(|s| s == step) {
            // Its option is off, and what an earlier run left of it is gone.
            journal.set_step(&lab.lab_id, step, StepState::Done, "Not chosen in Lab options.")?;
        }
    }
    // Front Door is gone: its host name is validated and connected anew by
    // the next one (a new _dnsauth value), so those steps are to do again.
    // Decided from the record, not from the state of the step that built
    // it: Front Door was on record when this Save cost started and is not
    // now, also when an earlier Save cost began the delete and this one saw
    // it through, or the second Juice Shop's step was not Done.
    if recorded.iter().any(|r| r == juice_waf::HOME_STEP) && !still_open.iter().any(|s| s == juice_waf::HOME_STEP) {
        juice_waf::host_steps_start_over(
            journal,
            &lab.lab_id,
            "Front Door was removed to save cost. Continue hydrating builds a new one and shows the _dnsauth record to replace at your DNS provider.",
            "Removed to save cost. Continue hydrating builds it again.",
        )?;
    }
    Ok(())
}

/// Undo only the billable resources (newest first) and optionally take the
/// lab's licenses back from the personas. Tenant configuration stays.
/// Affected steps go back to Pending so the next hydrate rebuilds them.
pub async fn remove_billable<F>(lab: &LabContext, api: &dyn Api, journal: &Journal, persona_user_ids: &[String], mut notify: F) -> Result<DehydrateReport, String>
where
    F: FnMut(String) + Send,
{
    let mut report = DehydrateReport { removed: vec![], residuals: vec![] };
    // Settings put back here leave the lab's list in the tenant, which stays
    // with the lab group for the next Hydrate.
    let mut put_back: Vec<String> = vec![];
    // The steps with something of the lab's own on record when Save cost
    // started, and those whose setting another lab still uses, with that lab.
    let mut recorded: Vec<String> = vec![];
    let mut handed_over: Vec<(String, String)> = vec![];
    let mut removal = Removal::new(Cleanup::SaveCost, &lab.lab_id, api, journal);
    for entry in dehydrate_preview(journal, &lab.lab_id)?.into_iter().filter(|e| BILLABLE_STEPS.contains(&e.step_id.as_str())) {
        if let Some(other) = still_used_by(lab, journal, &entry)? {
            // On the other lab's record from here on: it may have found the
            // setting made and recorded nothing, and it is the one to undo it.
            journal.transfer(entry.id, &other)?;
            handed_over.push((entry.step_id.clone(), other.clone()));
            report.residuals.push(Residual { label: entry.change.label().to_owned(), reason: format!("Kept: lab {other} still uses it. Save cost or Dehydrate of lab {other} turns it off."), portal_url: None });
            continue;
        }
        recorded.push(entry.step_id.clone());
        if !removal.goes_on() {
            break;
        }
        if removal.remove(&entry, &mut report, &mut notify).await? {
            put_back.extend(ledger::key_of(&entry));
        }
    }
    let halted = removal.finish(&mut report, &mut notify).await?.halted;
    // The workspace goes with the resource group: the portal reminders that
    // belong to it (disconnect it from the Defender portal) are shown now, and
    // closed only once nothing billable of the lab is left open.
    let billable_left = dehydrate_preview(journal, &lab.lab_id)?.iter().any(|e| BILLABLE_STEPS.contains(&e.step_id.as_str()));
    for entry in dehydrate_preview(journal, &lab.lab_id)?.into_iter().filter(|e| e.step_id == "defender-portal") {
        if let Change::Manual { label, portal_url, .. } = &entry.change {
            if !billable_left {
                journal.mark_undone(entry.id)?;
            }
            report.residuals.push(Residual { label: label.clone(), reason: secops::DEFENDER_PORTAL_UNDO.into(), portal_url: Some(portal_url.clone()) });
        }
    }
    return_licenses(lab, api, journal, persona_user_ids, halted.is_some(), &mut report, &mut put_back, &mut notify).await?;
    if let Err(e) = ledger::forget(&lab.lab_id, api, journal, &put_back).await {
        crate::activitylog::write(&lab.lab_id, "error", "", &e);
    }
    start_over_what_went(lab, journal, &recorded, &handed_over)?;
    // Defender for Servers, turned on for the whole subscription because
    // the lab's servers needed it, bills the other servers there: said with
    // the lab's servers gone, while the plan is on. The reminder stays on
    // the record for Dehydrate.
    if let Some((line, _)) = identity::plan_left_on(api, journal, &lab.lab_id, &lab.subscription_id).await? {
        report.residuals.push(line);
    }
    scenarios::forget_signals(journal, &lab.lab_id)?;
    scenarios::forget_resets(journal, &lab.lab_id)?;
    identity::forget(journal, &lab.lab_id)?;
    // Perception may have billed the lab subscription: read it again on the
    // next hydrate instead of trusting an earlier confirmation.
    journal.delete_output(&lab.lab_id, &secops::attested_key("perception"))?;
    if journal.step_state(&lab.lab_id, "perception")? == StepState::Done {
        journal.set_step(&lab.lab_id, "perception", StepState::Pending, "Check Perception billing again after saving cost.")?;
    }
    if halted.is_none() {
        check_agent_identity_gone(lab, api, journal, &mut report, "Choose Save cost again.").await?;
    }
    identity_gone(lab, api, journal, &mut report, "Choose Save cost again.").await?;
    Ok(report)
}

/// Remove Active Directory: only the lab's domain controller and member
/// server (their resource group, with their disks and network) and Defender
/// for Identity's record of the sensor are deleted; the rest of the lab
/// stays as it is. The Active Directory steps start over, so turning the
/// option on again and hydrating builds a new domain.
pub async fn remove_identity<F>(lab: &LabContext, api: &dyn Api, journal: &Journal, mut notify: F) -> Result<DehydrateReport, String>
where
    F: FnMut(String) + Send,
{
    let mut report = DehydrateReport { removed: vec![], residuals: vec![] };
    let id = &lab.lab_id;
    // Built from another computer: this one has no record of the group. It
    // is the lab's when its name and its tag both say so.
    if !identity::on_record(journal, id)? && !lab.subscription_id.is_empty() {
        let url = identity::group_url(&lab.subscription_id, id);
        let label = identity::group_label(id);
        match api.get_opt(&url).await {
            Ok(Some(group)) if super::naming::lab_of(&group) == id => {
                journal.record(id, identity::SERVERS_STEP, &Change::Created { label, delete_url: url, purge_url: None })?;
            }
            Ok(Some(_)) => report.residuals.push(Residual {
                label,
                reason: format!("Left as is: it was not made by lab {id} (its tags say otherwise). Delete it in the Azure portal if it is yours to delete."),
                portal_url: None,
            }),
            Ok(None) => {}
            Err(e) => {
                crate::activitylog::write(id, "error", identity::SERVERS_STEP, &format!("Remove Active Directory: could not read {label}: {e}"));
                report.residuals.push(Residual { label, reason: cleanup_reason(&e.to_string(), "Remove Active Directory again"), portal_url: None });
            }
        }
    }
    // The reminder about Defender for Servers is said at the end and stays
    // on the record: the Dehydrate that ends the lab says it again.
    let mut removal = Removal::new(Cleanup::RemoveIdentity, id, api, journal);
    for entry in dehydrate_preview(journal, id)?.into_iter().filter(|e| identity::STEPS.contains(&e.step_id.as_str()) && !identity::is_plan_reminder(e)) {
        if !removal.goes_on() {
            break;
        }
        removal.remove(&entry, &mut report, &mut notify).await?;
    }
    removal.finish(&mut report, &mut notify).await?;
    // The servers are gone: the sensor's record goes too, and the domain,
    // the sensor and the signals are done again on the next build.
    if !identity::on_record(journal, id)? {
        identity::start_over(journal, id)?;
    }
    identity_gone(lab, api, journal, &mut report, "Choose Remove Active Directory again.").await?;
    if let Some((line, _)) = identity::plan_left_on(api, journal, id, &lab.subscription_id).await? {
        report.residuals.push(line);
    }
    Ok(report)
}
