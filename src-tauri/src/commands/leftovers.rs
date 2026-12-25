//! Find leftovers and Other labs: what carries a lab's marker but is not on
//! this computer's record of it.

use super::dehydrate::dehydrate_everything;
use super::runs::{lab_context, mark_run};
use super::session::{ensure_write_access, Purpose};
use crate::{activitylog, engine, tenantlab};
use crate::api::Api;
use crate::engine::{DehydrateReport, LabContext};
use crate::engine::journal::Journal;
use crate::lablock::Work;
use crate::state::{engine_api, page_api, take_busy, AppState};
use serde_json::{json, Value};
use std::sync::Arc;
use tauri::{Emitter, State};

/// Leftovers: what carries this lab's name or tag but is not in its record.
/// Lists them; removes them only when `remove` is true.
#[tauri::command]
pub(crate) async fn sweep_lab(lab_id: String, remove: bool, confirmed: Option<bool>, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<Value, String> {
    // Deleting is never implied: the window asks first, the command line needs --yes.
    if remove && confirmed != Some(true) {
        return Err("Removing leftovers deletes them. Confirm first.".into());
    }
    let label = if remove { format!("Removing leftovers of lab {lab_id}") } else { format!("Looking for leftovers of lab {lab_id}") };
    let _busy = take_busy(&state, &app, &lab_id, Work::Sweep, label).await?;
    let lab = lab_context(&state, &lab_id).await?;
    if remove {
        ensure_write_access(&state, &app, &lab_id, Purpose::Leftovers).await?;
    }
    let api = engine_api(&state, &lab_id, true);
    // Removing is refused while another computer runs this lab: what it is
    // building is not on this computer's record and would look left over.
    let mark = if remove { Some(mark_run(&state, &lab_id, "Remove leftovers").await?) } else { None };
    let mut findings = match engine::sweep::find(&lab, &api, &state.journal).await {
        Ok(findings) => findings,
        Err(e) => {
            if let Some(mark) = mark {
                mark.end().await;
            }
            return Err(e);
        }
    };
    hold_live_lab(&state, &lab_id, &mut findings)?;
    let found = &findings.leftovers;
    activitylog::write(&lab_id, "sweep", "", &format!("Found {} leftover(s): {}", found.len(), found.iter().map(|l| l.label()).collect::<Vec<_>>().join("; ")));
    for why in &findings.unchecked {
        activitylog::write(&lab_id, "sweep", "", &format!("Could not check {why}"));
    }
    if !remove {
        return Ok(json!({ "leftovers": found, "unchecked": findings.unchecked }));
    }
    let report = engine::sweep::remove(&api, &lab_id, found, "Remove leftovers again", |message| {
        activitylog::write(&lab_id, "sweep", "", &message);
        let _ = app.emit("dehydrate-progress", message);
    })
    .await;
    if let Some(mark) = mark {
        mark.end().await;
    }
    activitylog::write(&lab_id, "sweep", "", &format!("Removed {}; left {}; still being deleted by Azure {}", report.removed.len(), report.left.len(), report.deleting.len()));
    Ok(json!({ "leftovers": found, "unchecked": findings.unchecked, "report": report }))
}

/// A lab another computer built that this one continues but has not built
/// on yet: its live objects are not on this computer's record, so they look
/// left over. They are listed but never deleted here: Hydrate takes them
/// over, and Dehydrate removes the whole lab (tenant-wide changes first).
pub(crate) fn hold_live_lab(state: &AppState, lab_id: &str, findings: &mut engine::sweep::Findings) -> Result<(), String> {
    let recorded_group = state.journal.open_entries(lab_id)?.iter().any(|e| e.step_id == "lab-group");
    let continued = state.profiles.get(lab_id)?.continued_from.is_some();
    let live_group = findings.leftovers.iter().any(|l| l.kind == "Entra group");
    if recorded_group || !(continued || live_group) {
        return Ok(());
    }
    for item in findings.leftovers.iter_mut().filter(|l| l.delete_url.is_some()) {
        item.delete_url = None;
        item.purge_url = None;
        item.held = true;
        item.kind = format!("{} (made for this lab on another computer: Hydrate here to take it over, or Dehydrate to remove the whole lab)", item.kind);
    }
    Ok(())
}

/// Other labs of this app in the tenant (left by another computer or an
/// earlier lab), with what was seen of each. Read only.
#[tauri::command]
pub(crate) async fn find_other_labs(lab_id: String, state: State<'_, AppState>) -> Result<tenantlab::OtherLabs, String> {
    let lab = lab_context(&state, &lab_id).await?;
    other_labs(&lab, &page_api(&state, &lab_id), &state.journal).await
}

/// The other labs found in the tenant, and those whose removal this computer
/// started and did not finish: nothing in the tenant may show those any more.
pub(crate) async fn other_labs(lab: &LabContext, api: &dyn Api, journal: &Journal) -> Result<tenantlab::OtherLabs, String> {
    let mut found = tenantlab::others(api, &lab.lab_id, &lab.default_domain).await;
    for (id, tenant) in journal.labs_with_output(REMOVING_IN)? {
        if tenant.eq_ignore_ascii_case(&lab.tenant_id) && !id.eq_ignore_ascii_case(&lab.lab_id) {
            found.add(&id, "its removal from this computer did not finish".into(), "");
        }
    }
    Ok(found)
}

/// Removes another lab the way its own Dehydrate would, apart from its
/// tenant-wide settings that cost nothing. Never implied: the window asks, the command line needs --yes.
#[tauri::command]
pub(crate) async fn remove_other_lab(lab_id: String, other_lab_id: String, confirmed: Option<bool>, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<DehydrateReport, String> {
    if confirmed != Some(true) {
        return Err("Removing another lab's objects deletes them. Confirm first.".into());
    }
    let _busy = take_busy(&state, &app, &lab_id, Work::Sweep, format!("Removing the objects of lab {other_lab_id}")).await?;
    let lab = lab_context(&state, &lab_id).await?;
    ensure_write_access(&state, &app, &lab_id, Purpose::OtherLab).await?;
    let api: Arc<dyn Api> = Arc::new(engine_api(&state, &lab_id, true));
    let saved: Vec<String> = state.profiles.load()?.into_iter().map(|p| p.lab_id).collect();
    let forgotten = state.profiles.forgotten_lab(&other_lab_id)?.map(|p| p.tenant_id);
    let report = remove_other(&lab, api, &state.journal, &saved, forgotten.as_deref(), &other_lab_id, |message| {
        activitylog::write(&lab_id, "sweep", "", &message);
        let _ = app.emit("dehydrate-progress", message);
    })
    .await?;
    if engine::not_removed(&report) == 0 && state.journal.open_entries(&other_lab_id.to_ascii_lowercase())?.is_empty() {
        state.profiles.drop_forgotten(&other_lab_id)?;
    }
    Ok(report)
}

/// `saved` lists the labs saved on this computer: those are never removed
/// here, because Dehydrate also undoes their tenant-wide changes. A lab
/// forgotten here whose record this computer kept is removed from that
/// record, as Dehydrate would, keeping its tenant-wide settings: only when
/// it is this tenant's (`forgotten_tenant`, the tenant id saved with it), or
/// its objects are found here. Another tenant's record would read as "already
/// gone" here, and its objects would drop off the record while they stay.
pub(crate) async fn remove_other<F: FnMut(String) + Send + Copy>(lab: &LabContext, api: Arc<dyn Api>, journal: &Journal, saved: &[String], forgotten_tenant: Option<&str>, other: &str, mut notify: F) -> Result<DehydrateReport, String> {
    let other = other.trim().to_ascii_lowercase();
    let other = other.as_str();
    if other.eq_ignore_ascii_case(&lab.lab_id) {
        return Err("That is this lab: use Dehydrate.".into());
    }
    if saved.iter().any(|s| s.eq_ignore_ascii_case(other)) {
        return Err(format!("Lab {other} is saved on this computer. Open it under Labs and use Dehydrate: that also undoes its tenant-wide changes."));
    }
    // An earlier try that did not get everything counts too: what is left may
    // be a change it could not read, with nothing of the lab found any more.
    let unfinished = journal.output(other, REMOVING_IN)?;
    let recorded = !journal.open_entries(other)?.is_empty() || unfinished.is_some();
    let found = tenantlab::others(api.as_ref(), &lab.lab_id, &lab.default_domain).await;
    let target = found.labs.iter().find(|l| l.lab_id.eq_ignore_ascii_case(other));
    if target.is_none() && !recorded {
        return Err(format!("No lab {other} was found in this tenant."));
    }
    // The tenant the lab was in: saved with it, or noted by an earlier try to
    // remove it that did not get everything.
    let was_in = forgotten_tenant.map(str::to_owned).or(unfinished);
    if target.is_none() && !was_in.is_some_and(|t| !t.is_empty() && t.eq_ignore_ascii_case(&lab.tenant_id)) {
        return Err(format!(
            "Lab {other} was forgotten on this computer, but it is not in this tenant: its record belongs to another tenant (or one this computer cannot tell). Nothing was removed. Add that tenant again under Labs: it brings lab {other} back, and its Dehydrate removes it there."
        ));
    }
    if let Some(busy) = target.and_then(|t| t.running.as_ref()) {
        return Err(format!("Lab {other} is in use, so nothing was removed. {busy}"));
    }
    let subscription_id = target.map(|t| t.subscription_id.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| lab.subscription_id.clone());
    // The labs saved here keep what they share with it.
    let other_labs = std::iter::once(engine::OtherLab { lab_id: lab.lab_id.clone(), subscription_id: lab.subscription_id.clone() }).chain(lab.other_labs.iter().cloned()).collect();
    // The options are this lab's: they must not claim a Front Door that is
    // this lab's for the other one, nor name this lab's host names.
    let options = engine::LabOptions { juice_shop: false, juice_waf: false, dvwa: false, webgoat: false, juice_domain: String::new(), ..lab.options.clone() };
    let ctx = LabContext { lab_id: other.to_owned(), subscription_id, other_labs, options, ..lab.clone() };
    // Marked as running for the whole removal, so that no computer starts
    // that lab while its objects are being deleted.
    let mark = tenantlab::begin_removal(api.clone(), &ctx.lab_id).await.map_err(|why| format!("Nothing of lab {other} was removed. {why}"))?;
    let report = remove_as_dehydrate(&ctx, api.as_ref(), journal, recorded && forgotten_tenant.is_some(), notify).await;
    mark.end().await;
    let report = report?;
    for r in &report.residuals {
        notify(format!("Not removed: {}: {}", r.label, r.reason));
    }
    notify(format!("Lab {}: removed {}, left {}.", ctx.lab_id, report.removed.len(), report.residuals.len()));
    Ok(report)
}

/// Where the tenant a lab is being removed from is noted, until all of it is
/// gone: with the lab's group deleted, only this says that there is more.
const REMOVING_IN: &str = "removingInTenant";

/// Removes lab `ctx` as a Dehydrate where nobody chooses: what it recorded
/// here (`kept_record`) or left on its list in the tenant, then what carries
/// its marker. Its tenant-wide changes that cost money (Defender plans on
/// the subscription, Front Door) are undone, its tenant-wide settings that
/// cost nothing stay.
async fn remove_as_dehydrate<F: FnMut(String) + Send + Copy>(ctx: &LabContext, api: &dyn Api, journal: &Journal, kept_record: bool, mut notify: F) -> Result<DehydrateReport, String> {
    let other = ctx.lab_id.as_str();
    // This action's own retry: this lab has no Dehydrate here.
    let again = format!("Remove lab {other}'s objects again");
    if kept_record {
        notify(format!("Lab {other} was forgotten on this computer, which kept its record: removing what that record lists, as Dehydrate does. Its tenant-wide changes that cost money are undone too; its tenant-wide settings that cost nothing stay as they are."));
    }
    journal.set_output(other, REMOVING_IN, &ctx.tenant_id)?;
    let adopted = engine::adopt_lab_grants(ctx, api, journal).await;
    let keep = engine::kept_steps(&engine::tenant_wide_items(journal, other, &engine::steps::catalog())?, None);
    let unread = adopted.residuals(engine::unchecked_billing, "Choose Save cost again.");
    let mut report = dehydrate_everything(ctx, api, journal, &keep, unread, notify).await?;
    engine::record_not_removed(journal, other, &report)?;
    // A Dehydrate clears the lab's outputs, this note too, also when a place
    // could not be searched: the lab can be chosen again until nothing is left.
    if engine::not_removed(&report) == 0 {
        journal.delete_output(other, REMOVING_IN)?;
    } else {
        journal.set_output(other, REMOVING_IN, &ctx.tenant_id)?;
    }
    // Dehydrate's words, said for this action: nothing was chosen here.
    let later = if kept_record { format!(" To undo it, add this tenant again under Labs (lab {other} comes back with it) and Dehydrate it.") } else { String::new() };
    for residual in &mut report.residuals {
        residual.reason = residual
            .reason
            .replace("Kept: you chose to leave it.", "Kept: tenant-wide settings stay when a lab is removed from Other labs.")
            .replace(" You can undo it later from Dehydrate.", &later)
            .replace("Dehydrate lab again", &again)
            .replace("Dehydrate again", &again)
            .replace("Save cost again", &again);
    }
    // A lab this computer never had does not come back here: what stays by
    // that rule has been said, and is nobody's to undo from its record.
    if !kept_record {
        for entry in journal.open_entries(other)?.iter().filter(|e| keep.contains(&e.step_id)) {
            // One that was tried and failed is not one that stays by that rule.
            if journal.output(other, &engine::sweep::undo_failed_key(entry.id))?.is_none() {
                journal.mark_undone(entry.id)?;
            }
        }
    }
    Ok(report)
}
