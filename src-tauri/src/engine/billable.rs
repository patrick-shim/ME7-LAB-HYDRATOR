//! Save cost: the lab's resources that bill every month are removed, and the
//! lab's licenses given back, while the tenant configuration stays.

use super::errors::cleanup_reason;
use super::journal::{Change, Journal, StepState};
use super::plan::built_steps;
use super::teardown::{check_agent_identity_gone, dehydrate_preview, identity_gone, halt_reason, not_tried, DehydrateReport, Residual};
use super::tenant_wide::still_used_by;
use super::undo::{device_delete_refused, Again, note_undo, settle_deletes, undo, PendingDelete, UndoOutcome, DEVICE_DELETE_REFUSED, ENTRA_DEVICES};
use super::{identity, juice, juice_waf, ledger, licenses, scenarios, secops, LabContext, Step, StepInfo};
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
];

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BillableItem {
    pub label: String,
    pub step_id: String,
    /// Estimated monthly saving of the step this item belongs to (first item only).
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
    for entry in dehydrate_preview(journal, lab_id)? {
        if !BILLABLE_STEPS.contains(&entry.step_id.as_str()) {
            continue;
        }
        let first = !counted.contains(&entry.step_id);
        let cost = match first {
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
        let built = built_steps(journal, lab_id)?;
        for step in catalog.iter().map(|s| s.info()).filter(|i| BILLABLE_STEPS.contains(&i.id) && !counted.iter().any(|c| c == i.id) && i.id != scenarios::PLANS_STEP) {
            if built.iter().any(|b| b == step.id) && step.est_monthly_usd > 0 {
                items.push(BillableItem { label: format!("{} (deleted with the resource group)", step.title), step_id: step.id.into(), monthly_usd: estimate(step.clone()) });
            }
        }
    }
    let monthly_usd = items.iter().map(|i| i.monthly_usd).sum();
    Ok(BillablePreview { items, licensed_personas, monthly_usd })
}

/// Undo only the billable resources (newest first) and optionally take the
/// lab's licenses back from the personas. Tenant configuration stays.
/// Affected steps go back to Pending so the next hydrate rebuilds them.
pub async fn remove_billable<F>(lab: &LabContext, api: &dyn Api, journal: &Journal, persona_user_ids: &[String], mut notify: F) -> Result<DehydrateReport, String>
where
    F: FnMut(String) + Send,
{
    let mut report = DehydrateReport { removed: vec![], residuals: vec![] };
    let mut halted = None;
    // The pass stopped because a delete lost the network or the sign-in.
    let mut lost = false;
    let mut pending = vec![];
    // Settings put back here leave the lab's list in the tenant, which stays
    // with the lab group for the next Hydrate.
    let mut put_back: Vec<String> = vec![];
    // The steps something was recorded for when Save cost started.
    let mut recorded: Vec<String> = vec![];
    for entry in dehydrate_preview(journal, &lab.lab_id)?.into_iter().filter(|e| BILLABLE_STEPS.contains(&e.step_id.as_str())) {
        recorded.push(entry.step_id.clone());
        if let Some(other) = still_used_by(lab, journal, &entry)? {
            report.residuals.push(Residual { label: entry.change.label().to_owned(), reason: format!("Kept: lab {other} still uses it. Save cost or Dehydrate of lab {other} turns it off."), portal_url: None });
            continue;
        }
        if let Some(why) = halt_reason(&lab.lab_id, None) {
            halted = Some(why);
            break;
        }
        let label = entry.change.label().to_owned();
        notify(format!("Removing {label}…"));
        let outcome = undo(api, Some(&lab.lab_id), &entry.change, true).await;
        note_undo(journal, &lab.lab_id, entry.id, outcome.is_err())?;
        match outcome {
            Ok(UndoOutcome::Removed) => {
                journal.mark_undone(entry.id)?;
                put_back.extend(ledger::key_of(&entry));
                report.removed.push(label);
            }
            Ok(UndoOutcome::Deleting(url)) => {
                notify(format!("Azure is deleting {label}; the app checks it again at the end."));
                pending.push(PendingDelete { entry_id: entry.id, step_id: entry.step_id.clone(), label, url });
            }
            Ok(UndoOutcome::Drifted(reason)) => {
                journal.mark_undone(entry.id)?;
                report.residuals.push(Residual { label, reason, portal_url: None });
            }
            Ok(UndoOutcome::Manual(hint, portal)) => {
                journal.mark_undone(entry.id)?;
                report.residuals.push(Residual { label, reason: hint, portal_url: Some(portal) });
            }
            // A stale Entra device record costs nothing. Deleting it needs the
            // lab app's Directory.AccessAsUser.All permission (added in 1.0.8)
            // and a device admin role. Kept open: the next run retries.
            Err(e) if device_delete_refused(&e) => {
                report.residuals.push(Residual { label, reason: DEVICE_DELETE_REFUSED.into(), portal_url: Some(ENTRA_DEVICES.into()) });
            }
            Err(e) => {
                crate::activitylog::write(&lab.lab_id, "error", &entry.step_id, &format!("Save cost: could not remove {label}: {e}"));
                report.residuals.push(Residual { label, reason: cleanup_reason(&e, "Save cost again"), portal_url: None });
                if let Some(why) = halt_reason(&lab.lab_id, Some(&e)) {
                    halted = Some(why);
                    lost = super::access_lost(&e);
                    break;
                }
            }
        }
    }
    // Slow Azure deletes ran on meanwhile: wait for them together, unless
    // access was lost (then they are said as taken and not read).
    settle_deletes(&lab.lab_id, api, journal, pending, &mut report, &mut notify, Again { later: "Choose Save cost again in 15 minutes to confirm it is gone.", stopped: "Look at it in the Azure portal (its activity log says why the delete failed), then choose Save cost again.", button: "Save cost again" }, lost).await?;
    if let Err(e) = ledger::forget(&lab.lab_id, api, journal, &put_back).await {
        crate::activitylog::write(&lab.lab_id, "error", "", &e);
    }
    if let Some(why) = &halted {
        crate::activitylog::note(&lab.lab_id, "", &format!("Save cost stopped: {why}."));
        report.residuals.push(not_tried(why, "Choose Save cost again"));
    }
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
    let sku = &lab.options.license_sku_id;
    // Personas are shared by name across labs in a tenant: keep their licenses
    // while another lab still has them assigned.
    // Licenses are shared only if another lab recorded the same persona users.
    let mut licenses_shared = false;
    for other in &lab.other_labs {
        let theirs = journal.outputs(&other.lab_id)?;
        if theirs.iter().any(|(key, value)| key.starts_with("user:") && persona_user_ids.iter().any(|id| id == value)) {
            licenses_shared = true;
        }
    }
    if licenses_shared && !persona_user_ids.is_empty() {
        report.residuals.push(Residual { label: "Persona licenses".into(), reason: "Kept: another lab in this tenant still uses these personas.".into(), portal_url: None });
    }
    if !licenses_shared && halted.is_none() {
        let mut returned_all = true;
        let mut returned_any = false;
        for id in persona_user_ids {
            // The licenses the lab gave this persona (also under an earlier
            // license option) and the one its options name now.
            let skus = licenses::to_take_back(journal, &lab.lab_id, id, sku)?;
            if skus.is_empty() {
                continue;
            }
            // Only a persona that holds one gives it back: a second Save
            // cost, or a persona that never got one, has nothing to return.
            let user = match api.get_opt(&format!("https://graph.microsoft.com/v1.0/users/{id}?$select=userPrincipalName,assignedLicenses,licenseAssignmentStates")).await {
                Ok(Some(user)) => user,
                Ok(None) => continue,
                Err(e) => serde_json::json!({ "userPrincipalName": id, "readError": e.to_string() }),
            };
            let name = user.get("userPrincipalName").and_then(serde_json::Value::as_str).unwrap_or(id).to_owned();
            let held: Vec<&String> = if user.get("readError").is_some() { skus.iter().collect() } else { skus.iter().filter(|s| licenses::holds(&user, s)).collect() };
            // A license a group gives the persona is not the lab's, and
            // Microsoft refuses to take it from the user: said, never tried.
            let (inherited, held): (Vec<&String>, Vec<&String>) = held.into_iter().partition(|sku| licenses::only_from_group(&user, sku));
            if !inherited.is_empty() {
                report.residuals.push(Residual { label: format!("License of {name}"), reason: licenses::FROM_GROUP.into(), portal_url: None });
            }
            if held.is_empty() {
                journal.delete_output(&lab.lab_id, &licenses::assigned_key(id))?;
                continue;
            }
            notify(format!("Returning the license of {name} to the pool…"));
            match api
                .call(Method::Post, &format!("https://graph.microsoft.com/v1.0/users/{id}/assignLicense"), Some(serde_json::json!({ "addLicenses": [], "removeLicenses": held })))
                .await
            {
                Ok(_) => {
                    journal.delete_output(&lab.lab_id, &licenses::assigned_key(id))?;
                    returned_any = true;
                    report.removed.push(format!("License of {name}"));
                }
                Err(e) => {
                    returned_all = false;
                    crate::activitylog::write(&lab.lab_id, "error", "licenses", &format!("Save cost: could not return the license of {name}: {e}"));
                    report.residuals.push(Residual { label: format!("License of {name}"), reason: cleanup_reason(&e.to_string(), "Save cost again"), portal_url: None });
                }
            }
        }
        // The seats are free again: the licenses borrowed from sample users
        // go back to them now, before their mailboxes are at risk.
        if returned_all && !persona_user_ids.is_empty() {
            for entry in dehydrate_preview(journal, &lab.lab_id)?.into_iter().filter(|e| licenses::is_borrow(&e.change)) {
                let Change::Patched { url, prior, label, .. } = &entry.change else { continue };
                notify(format!("Giving back {label}…"));
                match licenses::give_back(api, url, prior, true).await {
                    Ok(UndoOutcome::Removed) => {
                        journal.mark_undone(entry.id)?;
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
        }
        if returned_any && returned_all {
            journal.set_step(&lab.lab_id, "licenses", StepState::Pending, "Licenses returned to save cost. Continue hydrating gives them back.")?;
        }
    }
    // A step is shown as removed only when nothing it recorded is still open.
    let still_open: Vec<String> = dehydrate_preview(journal, &lab.lab_id)?.into_iter().map(|e| e.step_id).collect();
    // What was learned about the old workspace does not hold for a new one.
    if !still_open.iter().any(|s| s == "resource-group") {
        for key in [secops::VERIFIED_KEY, "defenderPortalWorkspace"] {
            journal.delete_output(&lab.lab_id, key)?;
        }
    }
    // A step left out by the lab's options built nothing: it stays as it is.
    // One that failed on what is now removed (a reset that did not finish, a
    // build cut off) no longer has anything to fail on: it starts over too.
    let built = built_steps(journal, &lab.lab_id)?;
    for step in BILLABLE_STEPS.iter().chain(["defender-portal"].iter()) {
        let failed_on_it = recorded.iter().any(|r| r == step) && journal.step_state(&lab.lab_id, step)? == StepState::Failed;
        if (built.iter().any(|b| b == step) || failed_on_it) && !still_open.iter().any(|s| s == step) {
            journal.set_step(&lab.lab_id, step, StepState::Pending, "Removed to save cost. Continue hydrating builds it again.")?;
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
        check_agent_identity_gone(lab, api, journal, &mut report).await;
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
            Ok(Some(group)) if group.pointer("/tags/e7lab").and_then(serde_json::Value::as_str) == Some(id.as_str()) => {
                journal.record(id, identity::SERVERS_STEP, &Change::Created { label, delete_url: url, purge_url: None })?;
            }
            Ok(Some(_)) => report.residuals.push(Residual {
                label,
                reason: format!("Left as is: it was not made by lab {id} (its e7lab tag says otherwise). Delete it in the Azure portal if it is yours to delete."),
                portal_url: None,
            }),
            Ok(None) => {}
            Err(e) => {
                crate::activitylog::write(id, "error", identity::SERVERS_STEP, &format!("Remove Active Directory: could not read {label}: {e}"));
                report.residuals.push(Residual { label, reason: cleanup_reason(&e.to_string(), "Remove Active Directory again"), portal_url: None });
            }
        }
    }
    let mut halted = None;
    // The pass stopped because a delete lost the network or the sign-in.
    let mut lost = false;
    let mut pending = vec![];
    // The reminder about Defender for Servers is said at the end and stays
    // on the record: the Dehydrate that ends the lab says it again.
    for entry in dehydrate_preview(journal, id)?.into_iter().filter(|e| identity::STEPS.contains(&e.step_id.as_str()) && !identity::is_plan_reminder(e)) {
        if let Some(why) = halt_reason(id, None) {
            halted = Some(why);
            break;
        }
        let label = entry.change.label().to_owned();
        notify(format!("Removing {label}…"));
        let outcome = undo(api, Some(id), &entry.change, true).await;
        note_undo(journal, id, entry.id, outcome.is_err())?;
        match outcome {
            Ok(UndoOutcome::Removed) => {
                journal.mark_undone(entry.id)?;
                report.removed.push(label);
            }
            Ok(UndoOutcome::Deleting(url)) => {
                notify(format!("Azure is deleting {label}; the app checks it again at the end."));
                pending.push(PendingDelete { entry_id: entry.id, step_id: entry.step_id.clone(), label, url });
            }
            Ok(UndoOutcome::Drifted(reason)) => {
                journal.mark_undone(entry.id)?;
                report.residuals.push(Residual { label, reason, portal_url: None });
            }
            Ok(UndoOutcome::Manual(hint, portal)) => {
                journal.mark_undone(entry.id)?;
                report.residuals.push(Residual { label, reason: hint, portal_url: Some(portal) });
            }
            Err(e) => {
                crate::activitylog::write(id, "error", &entry.step_id, &format!("Remove Active Directory: could not remove {label}: {e}"));
                report.residuals.push(Residual { label, reason: cleanup_reason(&e, "Remove Active Directory again"), portal_url: None });
                if let Some(why) = halt_reason(id, Some(&e)) {
                    halted = Some(why);
                    lost = super::access_lost(&e);
                    break;
                }
            }
        }
    }
    // As in Save cost: no wait for Azure once access was lost.
    settle_deletes(id, api, journal, pending, &mut report, &mut notify, Again { later: "Choose Remove Active Directory again in 15 minutes to confirm it is gone.", stopped: "Look at it in the Azure portal (its activity log says why the delete failed), then choose Remove Active Directory again.", button: "Remove Active Directory again" }, lost).await?;
    if let Some(why) = &halted {
        crate::activitylog::note(id, "", &format!("Remove Active Directory stopped: {why}."));
        report.residuals.push(not_tried(why, "Choose Remove Active Directory again"));
    }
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
