//! Dehydrate: what it undoes, the tenant-wide changes, the run itself, the
//! check that nothing billable is left, and removing the tenant setup.

use super::runs::{lab_context, mark_run, refuse_if_billing};
use super::save_cost::{once_off, turn_threat_articles_off};
use super::session::{cancel_sign_in, ensure_write_access, lab_app_gaps, signed_in, Purpose};
use crate::{activitylog, bootstrap, cli, engine, portal};
use crate::api::{Api, PAGE_PATIENCE};
use crate::engine::{DehydrateReport, LabContext};
use crate::engine::journal::{Entry, Journal};
use crate::profiles::LabProfile;
use super::labs::give_back;
use crate::lablock::Work;
use crate::state::{engine_api, ensure_idle, take_busy, AppState};
use tauri::{Emitter, State};
use tokio_util::sync::CancellationToken;

/// The command line's way to remove what the lab left behind.
const SWEEP_REMOVE: &str = "sweep --remove --yes";

/// Dehydrate in order: the lab's recorded changes, then what carries its
/// marker but is not on this computer's record (made while another computer
/// ran the lab, or left by an interrupted run, removed the way Find
/// leftovers removes it), then your own admin roles and subscription Owner,
/// which the deletes before may need. What only the portal can remove is
/// left to Find leftovers and the billing check. `unread`: what could not be
/// read before it started. It may still hold something of the lab, so your
/// roles wait for it too.
pub(crate) async fn dehydrate_everything<F: FnMut(String) + Send + Copy>(lab: &LabContext, api: &dyn Api, journal: &Journal, keep: &[String], unread: Vec<engine::Residual>, progress: F) -> Result<DehydrateReport, String> {
    let mut notify = progress;
    let mut teardown = engine::Teardown::start(journal, &lab.lab_id)?;
    teardown.undo(lab, api, journal, keep, &mut notify, engine::Pass::Lab).await?;
    if teardown.halted.is_none() {
        remove_unrecorded(lab, api, journal, &mut teardown.report, progress).await;
    }
    teardown.report.residuals.extend(unread);
    teardown.undo(lab, api, journal, keep, &mut notify, engine::Pass::Operator).await?;
    teardown.finish(lab, api, journal).await
}

pub(crate) async fn remove_unrecorded<F: FnMut(String) + Send>(lab: &LabContext, api: &dyn Api, journal: &Journal, report: &mut DehydrateReport, mut notify: F) {
    // A place that could not be searched may hold lab objects: the result is
    // then not Clean, and the lab's record is kept for the next Dehydrate.
    let unsearched = |source: &str, why: &str| engine::Residual {
        label: format!("{}{source}", engine::UNCHECKED),
        reason: format!("Not searched ({why}), so objects of this lab made on another computer or by an interrupted run may still be there. Dehydrate lab again."),
        portal_url: None,
    };
    let findings = match engine::sweep::find(lab, api, journal).await {
        Ok(findings) => findings,
        Err(e) => {
            notify(format!("Could not look for lab objects made on another computer: {e}"));
            report.residuals.push(unsearched("lab objects made on another computer", &engine::readable_message(&e)));
            return;
        }
    };
    for unread in &findings.unchecked {
        let (source, why) = unread.split_once(": ").unwrap_or((unread.as_str(), "no answer"));
        report.residuals.push(unsearched(source, why));
    }
    // Still on the record (its undo or its purge failed): Dehydrate has
    // reported it already, and the next Dehydrate retries it.
    let recorded: std::collections::HashSet<String> = match journal.open_entries(&lab.lab_id) {
        Ok(entries) => entries
            .into_iter()
            .flat_map(|e| match e.change {
                engine::journal::Change::Created { delete_url, purge_url, .. } | engine::journal::Change::Pending { delete_url, purge_url, .. } => {
                    std::iter::once(delete_url).chain(purge_url).map(|u| engine::sweep::key(&u)).collect::<Vec<_>>()
                }
                _ => vec![],
            })
            .collect(),
        Err(_) => Default::default(),
    };
    // Look-alikes (the lab's name without its marker, say): never deleted
    // unasked, but named so a Clean result does not hide them. What costs
    // money is named by the billing check that follows.
    for item in findings.leftovers.iter().filter(|l| l.delete_url.is_none() && !l.billable && !l.being_deleted()) {
        report.residuals.push(engine::Residual {
            label: format!("Check in the portal: {}", item.name),
            reason: format!("Left as is: {} It carries the lab's name, but the app cannot tell it is the lab's, so it is not deleted. Delete it in the portal if it is.", item.kind),
            portal_url: None,
        });
    }
    let removable: Vec<_> = findings.leftovers.into_iter().filter(|l| l.delete_url.as_deref().is_some_and(|u| !recorded.contains(&engine::sweep::key(u)))).collect();
    if removable.is_empty() {
        return;
    }
    notify(format!("Removing {} object(s) of this lab that are not on this computer's record (made on another computer or by an interrupted run)…", removable.len()));
    let swept = engine::sweep::remove(api, &lab.lab_id, &removable, "Dehydrate lab again", &mut notify).await;
    report.removed.extend(swept.removed);
    // Azure still deleting one counts as that (Almost clean), not as a failure.
    for (label, reason) in swept.left.into_iter().chain(swept.deleting) {
        report.residuals.push(engine::Residual { label, reason, portal_url: None });
    }
}

#[tauri::command]
pub(crate) fn dehydrate_preview(lab_id: String, state: State<'_, AppState>) -> Result<Vec<Entry>, String> {
    engine::dehydrate_preview(&state.journal, &lab_id)
}

/// You checked in Entra the grants Dehydrate could not check: it stops asking.
#[tauri::command]
pub(crate) fn grants_checked(lab_id: String, state: State<'_, AppState>) -> Result<(), String> {
    ensure_idle(&state)?;
    state.journal.delete_output(&lab_id, engine::journal::GRANTS_TO_CHECK)?;
    activitylog::write(&lab_id, "undo", "", "You checked the grants Dehydrate could not check: it no longer asks about them.");
    Ok(())
}

/// Why the tenant setup cannot be removed yet; nothing when it can.
#[tauri::command]
pub(crate) fn setup_removal_blocker(lab_id: String, state: State<'_, AppState>) -> Result<Option<String>, String> {
    engine::setup_removal_blocker(&state.journal, &lab_id)
}

#[tauri::command]
pub(crate) async fn dehydrate_lab(lab_id: String, undo: Option<Vec<String>>, shown: Option<Vec<String>>, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<DehydrateReport, String> {
    let _busy = take_busy(&state, &app, &lab_id, Work::Dehydrate, format!("Dehydrating lab {lab_id}")).await?;
    let lab = lab_context(&state, &lab_id).await?;
    ensure_write_access(&state, &app, &lab_id, Purpose::Dehydrate).await?;
    let api = engine_api(&state, &lab_id, true);
    // Roles this lab gave on another computer: recorded here first. The
    // preview records them too; one that appears only now was never offered,
    // so Dehydrate stops and asks again instead of keeping it unasked.
    let offered = engine::tenant_wide_entries(&state.journal, &lab_id)?;
    let adopted = engine::adopt_lab_grants(&lab, &api, &state.journal).await;
    for warning in adopted.warnings("Dehydrate lab again") {
        activitylog::write(&lab_id, "undo", "", &warning);
    }
    let items = engine::tenant_wide_items(&state.journal, &lab_id, &engine::steps::catalog())?;
    let unasked = engine::unasked(&state.journal, &lab_id, &offered)?;
    if !unasked.is_empty() {
        return Err(format!("Dehydrate found tenant-wide changes this lab made on another computer: {}. Nothing was removed. Choose Undo or Leave as is for them, then Dehydrate again.", unasked.join("; ")));
    }
    // Recorded since the page listed them (a run ended while it was open):
    // not offered either, so not kept by a choice nobody made.
    if let Some(shown) = &shown {
        let missed = engine::not_shown(&items, shown);
        if !missed.is_empty() {
            return Err(format!("This lab recorded tenant-wide changes after this page listed them: {}. Nothing was removed. They are listed now: choose Undo or Leave as is for them, then Dehydrate again.", missed.join("; ")));
        }
    }
    let keep = engine::kept_steps(&items, undo.as_deref());
    activitylog::write(&lab_id, "undo", "", &format!("Tenant-wide changes kept by choice: {}", if keep.is_empty() { "none".into() } else { keep.join(", ") }));
    let mark = mark_run(&state, &lab_id, "Dehydrate").await?;
    let mark = once_off(Some(&app), mark, turn_threat_articles_off(&state, &lab_id)).await?;
    let progress = |message: String| {
        activitylog::write(&lab_id, "undo", "", &message);
        let _ = app.emit("dehydrate-progress", message);
    };
    // Unread permissions hold nothing back: a removal that lacks one says so itself.
    for gap in lab_app_gaps(&state, Some("dehydrate")).await.unwrap_or_default() {
        progress(gap);
    }
    let report = dehydrate_everything(&lab, &api, &state.journal, &keep, unread_before(&adopted), progress).await;
    mark.end().await;
    let report = report.inspect_err(|e| activitylog::write(&lab_id, engine::stop::log_kind(e), "", &format!("Stopped: {e}")))?;
    let report = after_dehydrate(&lab, &api, &state.journal, report).await?;
    let _ = portal::forget(&app, &lab_id);
    Ok(report)
}

/// Grants only you can check in Entra, and lab resource groups that could
/// not be read (places not searched: the result is not Clean).
pub(crate) fn unread_before(adopted: &engine::Adoption) -> Vec<engine::Residual> {
    adopted.residuals(engine::unchecked_grants, "Choose Dehydrate lab again.")
}

/// After a Dehydrate, in the window and on the command line alike: what
/// still costs money, and what it could not remove, kept for Remove the
/// tenant setup.
pub(crate) async fn after_dehydrate(lab: &LabContext, api: &dyn Api, journal: &Journal, mut report: DehydrateReport) -> Result<DehydrateReport, String> {
    nothing_billable_left(lab, api, journal, &mut report, false).await;
    engine::record_not_removed(journal, &lab.lab_id, &report)?;
    Ok(report)
}

/// Refuses while the last Dehydrate left items it could not remove: the next
/// one needs the app's access.
pub(crate) fn refuse_if_not_clean(journal: &Journal, lab_id: &str) -> Result<(), String> {
    engine::not_clean(journal, lab_id)?.map_or(Ok(()), Err)
}

/// The billing check's line for the lab's Front Door that is still there.
pub(crate) const FRONT_DOOR_BILLS: &str = "Still costs money: Front Door bills its base fee while it stays. Choose Save cost, or Dehydrate lab with Front Door set to Remove: both delete it. Remove leftovers does not list it.";

/// The last word of a Dehydrate: checked against Azure and Entra, not assumed.
/// `licenses_kept`: Save cost left the persona licenses by choice, so a
/// licensed persona user is what you asked for, not a leftover.
pub(crate) async fn nothing_billable_left(lab: &engine::LabContext, api: &dyn Api, journal: &Journal, report: &mut DehydrateReport, licenses_kept: bool) {
    // A check that found only what the result already lists has nothing to add.
    for line in billing_check(lab, api, journal, report, licenses_kept).await {
        activitylog::write(&lab.lab_id, "undo", "", &line);
    }
}

/// The check itself: what still costs money goes on the report, and the
/// lines for the lab's activity log come back, one for each thing it says:
/// the window has a text for each, and none for several joined into one.
pub(crate) async fn billing_check(lab: &engine::LabContext, api: &dyn Api, journal: &Journal, report: &mut DehydrateReport, licenses_kept: bool) -> Vec<String> {
    let mut lines = vec![];
    // A setting you turned on for the lab that costs money while it is on
    // (Defender for Servers): the result has its reminder already. The log
    // says it too, and never that nothing is left that costs money.
    let left_on: Vec<String> = report.residuals.iter().filter(|r| r.kind() == engine::ResidualKind::LeftOn).map(|r| r.reason.clone()).collect();
    match engine::sweep::still_billing(lab, api, journal).await {
        Ok(found) => {
            for item in &found.leftovers {
                let label = item.label();
                // Perception's own line carries the label of the reminder the
                // lab recorded, not the place it bills. The access its agents
                // were given is on other lines, which also name Perception:
                // those are never taken for it.
                let perception = item.kind.contains("Perception");
                let same = |r: &engine::Residual| if perception { r.label == engine::secops::PERCEPTION_LABEL } else { r.label == item.name };
                // Already listed by Dehydrate (Perception kept open while it bills).
                if report.residuals.iter().any(|r| r.reason.starts_with("Still costs money") && (r.label == label || same(r))) {
                    continue;
                }
                // Kept by choice, or for another lab: already said, with why. Kept
                // by choice and still billing (a Defender plan left as is): said
                // too, so the verdict never reads "nothing billable is left". A
                // line kept for another lab stays as written: nobody chose it,
                // and what it names bills for that lab.
                if let Some(kept) = report.residuals.iter_mut().find(|r| same(r) && r.reason.starts_with("Kept")) {
                    if engine::kept_by_choice(&kept.reason) && kept.kind() == engine::ResidualKind::Kept {
                        kept.reason = engine::kept_and_billing(&kept.reason);
                    }
                    continue;
                }
                // A persona on the lab's record whose license a group gives: the
                // lab neither gave it nor can take it back, so nothing of the
                // lab's still bills there. Said once, as Save cost says it.
                let recorded_persona = item.delete_url.as_deref().is_some_and(|url| {
                    engine::steps::PERSONAS.iter().any(|p| journal.output(&lab.lab_id, &format!("user:{}", p.alias)).ok().flatten().is_some_and(|uid| url.ends_with(&format!("/users/{uid}"))))
                });
                if recorded_persona && item.kind == engine::sweep::LICENSED_BY_GROUP {
                    let said = format!("License of {}", item.name);
                    if !report.residuals.iter().any(|r| r.label.eq_ignore_ascii_case(&said) && r.reason == engine::licenses::FROM_GROUP) {
                        report.residuals.push(engine::Residual { label: said, reason: engine::licenses::FROM_GROUP.into(), portal_url: None });
                    }
                    continue;
                }
                if licenses_kept && item.kind.contains("holds a license") {
                    report.residuals.push(engine::Residual {
                        label,
                        reason: "Kept: you chose to keep the persona licenses, and they still cost money. To return them, run Save cost again with Also take the license back ticked (command line: save-cost without --keep-licenses).".into(),
                        portal_url: None,
                    });
                    continue;
                }
                // A persona on the lab's record is not a leftover (Leftovers skips
                // it): only its license costs money, and Save cost takes it back.
                let persona = item.kind.contains("holds a license") && recorded_persona;
                let reason = if persona {
                    "Still costs money: it still holds the lab's license. Choose Save cost with Also take the license back ticked (command line: save-cost without --keep-licenses), or remove the license in the Microsoft 365 admin center.".to_owned()
                } else if item.kind == "Defender for Cloud plan" {
                    "Still costs money for every resource it covers in the subscription. Choose Save cost or Dehydrate again: they put back the plan the subscription had before the lab.".to_owned()
                } else if item.kind == engine::sweep::FRONT_DOOR {
                    // On the lab's record, outside the lab's resource group: the
                    // leftover search does not list it and the portal is not
                    // the way (its record would stay open).
                    FRONT_DOOR_BILLS.to_owned()
                } else if item.delete_url.is_some() {
                    // The command is a value: the sentence around it is a text the window knows.
                    format!("Still costs money. Delete it with Remove leftovers under Leftovers below (command line: {}), or Dehydrate again.", SWEEP_REMOVE)
                } else {
                    "Still costs money. Turn it off or delete it in the portal.".to_owned()
                };
                report.residuals.push(engine::Residual { label: label.clone(), reason, portal_url: None });
                lines.push(format!("Still costs money: {label}"));
            }
            for (label, reason) in &found.notes {
                if !report.residuals.iter().any(|r| &r.label == label) {
                    report.residuals.push(engine::Residual { label: label.clone(), reason: reason.clone(), portal_url: None });
                }
            }
            for why in &found.unchecked {
                report.residuals.push(engine::Residual { label: format!("Billing check: could not check ({why})"), reason: "Could not check: the answer is incomplete. Fix the access and check again.".into(), portal_url: None });
                lines.push(format!("Could not check: {why}"));
            }
            if found.leftovers.is_empty() && found.unchecked.is_empty() && left_on.is_empty() && !report.residuals.iter().any(|r| r.reason.starts_with("Still costs money")) {
                lines.push("Checked: nothing of this lab is left that costs money (deletions still in progress aside).".into());
            }
        }
        Err(e) => {
            report.residuals.push(engine::Residual { label: format!("Billing check: could not check ({e})"), reason: "Could not check: the answer is incomplete. Check again.".into(), portal_url: None });
            lines.push(format!("Could not check for anything still costing money: {e}"));
        }
    }
    lines.extend(left_on);
    lines
}

/// The tenant-wide changes Dehydrate asks about (undo or leave each). When
/// signed in, the roles this lab gave on another computer are recorded
/// first, so they are offered too.
#[tauri::command]
pub(crate) async fn tenant_wide_preview(lab_id: String, state: State<'_, AppState>) -> Result<Vec<engine::TenantWideItem>, String> {
    if signed_in(&state, &lab_id).await.is_ok() {
        if let Ok(lab) = lab_context(&state, &lab_id).await {
            // The write token (refreshed silently, never a browser) also
            // reads Perception's agents, as Dehydrate does, so what the
            // preview offers is what Dehydrate finds.
            let api = engine_api(&state, &lab_id, true).for_a_page(PAGE_PATIENCE);
            for warning in engine::adopt_lab_grants(&lab, &api, &state.journal).await.warnings("Dehydrate lab again") {
                activitylog::write(&lab_id, "undo", "", &warning);
            }
        }
    }
    engine::tenant_wide_items(&state.journal, &lab_id, &engine::steps::catalog())
}

/// Last step of a full teardown: delete the tenant's lab app registration.
/// Returns why the app registration was left in place, or nothing when it was deleted.
#[tauri::command]
pub(crate) async fn remove_tenant_setup(lab_id: String, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<String, String> {
    // An operation like the others: a run, a tenant setup and an update wait
    // for it, so nothing cuts it off after the registration is gone.
    let _busy = take_busy(&state, &app, &lab_id, Work::Sweep, format!("Removing the tenant setup of lab {lab_id}")).await?;
    if let Some(why) = engine::setup_removal_blocker(&state.journal, &lab_id)? {
        return Err(why);
    }
    refuse_if_not_clean(&state.journal, &lab_id)?;
    let profile = state.profiles.get(&lab_id)?;
    // Cancel (cancel_setup) ends the wait for the browser sign-in, as in Set up
    // this tenant; pressed before that opens, it ends the removal there.
    let cancel = CancellationToken::new();
    state.setup_cancel.lock().await.replace(cancel.clone());
    let billing = refuse_if_billing(&state, &lab_id).await;
    if billing.is_err() || profile.client_id.is_empty() {
        give_back(state.setup_cancel.lock().await, &cancel);
    }
    billing?;
    let mut kept = String::new();
    if !profile.client_id.is_empty() {
        let keep = state.profiles.client_ids_of_other_labs(&lab_id)?;
        let removed = bootstrap::run(&profile.tenant, &[], Some(&profile.client_id), None, &keep, &cancel, |step| {
            if step == bootstrap::SIGNED_IN {
                if let Ok(slot) = state.setup_cancel.try_lock() {
                    give_back(slot, &cancel);
                }
            }
            activitylog::note(&lab_id, "", &format!("Removing the tenant setup: {step}"));
            let _ = app.emit("setup-progress", step);
        })
        .await;
        give_back(state.setup_cancel.lock().await, &cancel);
        kept = removed
        // The setup's own words name setup buttons; this is the removal.
        .map_err(|e| bootstrap::removal_message(&e, None))
        // The log's "ended" line alone reads like a removal that worked.
        .inspect_err(|why| activitylog::note(&lab_id, "", &format!("Removing the tenant setup failed: {why}")))?
        .kept;
    }
    cancel_sign_in(state.clone()).await?;
    // Its app is deleted: a sign-in the credential store would not remove opens nothing.
    let _ = cli::forget_refresh(&lab_id);
    let _ = portal::forget(&app, &lab_id);
    drop_after_setup_removal(&state, &lab_id)?;
    Ok(kept)
}

/// The lab leaves this computer with its tenant setup. Tenant-wide changes
/// you kept stay on its record: the lab id is remembered as forgotten (its
/// app registration, now deleted, cleared), so setting the tenant up again
/// brings the lab, and those changes, back to Dehydrate's list.
pub(crate) fn drop_after_setup_removal(state: &AppState, lab_id: &str) -> Result<(), String> {
    if !state.journal.open_entries(lab_id)?.is_empty() {
        let profile = state.profiles.get(lab_id)?;
        state.profiles.keep_forgotten(&LabProfile { client_id: String::new(), ..profile })?;
    }
    state.profiles.remove(lab_id)
}
