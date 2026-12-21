//! Find leftovers and Other labs: what carries a lab's marker but is not on
//! this computer's record of it.

use super::dehydrate::dehydrate_everything;
use super::runs::{lab_context, mark_run};
use super::session::{ensure_write_access, Purpose};
use crate::{activitylog, engine, tenantlab};
use crate::api::Api;
use crate::engine::{DehydrateReport, LabContext};
use crate::engine::journal::Journal;
use crate::state::{engine_api, take_busy, AppState};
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
    let _busy = take_busy(&state, &app, &lab_id, "sweep", label)?;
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
    activitylog::write(&lab_id, "sweep", "", &format!("Found {} leftover(s): {}", found.len(), found.iter().map(|l| format!("{} {}", l.kind, l.name)).collect::<Vec<_>>().join("; ")));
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
    let api = engine_api(&state, &lab_id, false);
    Ok(tenantlab::others(&api, &lab_id, &lab.default_domain).await)
}

/// Removes what carries another lab's marker, the way Find leftovers does
/// for this lab. Never implied: the window asks, the command line needs --yes.
#[tauri::command]
pub(crate) async fn remove_other_lab(lab_id: String, other_lab_id: String, confirmed: Option<bool>, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<DehydrateReport, String> {
    if confirmed != Some(true) {
        return Err("Removing another lab's objects deletes them. Confirm first.".into());
    }
    let _busy = take_busy(&state, &app, &lab_id, "sweep", format!("Removing the objects of lab {other_lab_id}"))?;
    let lab = lab_context(&state, &lab_id).await?;
    ensure_write_access(&state, &app, &lab_id, Purpose::OtherLab).await?;
    let api: Arc<dyn Api> = Arc::new(engine_api(&state, &lab_id, true));
    let saved: Vec<String> = state.profiles.load()?.into_iter().map(|p| p.lab_id).collect();
    let forgotten = state.profiles.forgotten_lab(&other_lab_id).map(|p| p.tenant_id);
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
    let recorded = !journal.open_entries(other)?.is_empty();
    let found = tenantlab::others(api.as_ref(), &lab.lab_id, &lab.default_domain).await;
    let target = found.labs.iter().find(|l| l.lab_id.eq_ignore_ascii_case(other));
    if target.is_none() && !recorded {
        return Err(format!("No lab {other} was found in this tenant."));
    }
    if target.is_none() && !forgotten_tenant.is_some_and(|t| !t.is_empty() && t.eq_ignore_ascii_case(&lab.tenant_id)) {
        return Err(format!(
            "Lab {other} was forgotten on this computer, but it is not in this tenant: its record belongs to another tenant (or one this computer cannot tell). Nothing was removed. Add that tenant again under Labs: it brings lab {other} back, and its Dehydrate removes it there."
        ));
    }
    if let Some(busy) = target.and_then(|t| t.running.as_ref()) {
        return Err(format!("Lab {other} is in use, so nothing was removed. {busy}"));
    }
    let subscription_id = target.map(|t| t.subscription_id.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| lab.subscription_id.clone());
    let ctx = LabContext { lab_id: other.to_owned(), subscription_id, other_labs: vec![], ..lab.clone() };
    // Marked as running for the whole removal, so that no computer starts
    // that lab while its objects are being deleted.
    let mark = tenantlab::begin_removal(api.clone(), &ctx.lab_id).await.map_err(|busy| format!("Lab {other} is in use, so nothing was removed. {busy}"))?;
    if recorded {
        // Forgotten on this computer, its record kept: what the record lists
        // goes as in Dehydrate (with what the record misses), and as a
        // Dehydrate where nobody chooses: its tenant-wide changes that cost
        // money (Defender plans on the subscription, Front Door) are undone,
        // its tenant-wide settings that cost nothing stay. The labs saved
        // here keep what they share.
        notify(format!("Lab {other} was forgotten on this computer, which kept its record: removing what that record lists, as Dehydrate does. Its tenant-wide changes that cost money are undone too; its tenant-wide settings that cost nothing stay as they are."));
        let keep = engine::kept_steps(&engine::tenant_wide_items(journal, other, &engine::steps::catalog())?, None);
        let others: Vec<engine::OtherLab> = std::iter::once(engine::OtherLab { lab_id: lab.lab_id.clone(), subscription_id: lab.subscription_id.clone() }).chain(lab.other_labs.iter().cloned()).collect();
        let ctx = LabContext { other_labs: others, ..ctx };
        let report = dehydrate_everything(&ctx, api.as_ref(), journal, &keep, notify).await;
        mark.end().await;
        let mut report = report?;
        // Dehydrate's words, said for this action: nothing was chosen here,
        // and its retry is this button, not a Dehydrate this lab has no more.
        let again = format!("Remove lab {other}'s objects again");
        for residual in &mut report.residuals {
            residual.reason = residual
                .reason
                .replace("Kept: you chose to leave it.", "Kept: tenant-wide settings stay when a lab is removed from Other labs.")
                .replace("You can undo it later from Dehydrate.", &format!("To undo it, add this tenant again under Labs (lab {other} comes back with it) and Dehydrate it."))
                .replace("Dehydrate lab again", &again)
                .replace("Dehydrate again", &again);
        }
        notify(format!("Lab {}: removed {}, left {}.", ctx.lab_id, report.removed.len(), report.residuals.len()));
        return Ok(report);
    }
    let findings = match engine::sweep::find(&ctx, api.as_ref(), journal).await {
        Ok(findings) => findings,
        Err(e) => {
            mark.end().await;
            return Err(e);
        }
    };
    notify(format!("Removing {} object(s) of lab {}…", findings.leftovers.len(), ctx.lab_id));
    let swept = engine::sweep::remove(api.as_ref(), &ctx.lab_id, &findings.leftovers, &format!("Remove lab {}'s objects again", ctx.lab_id), &mut notify).await;
    mark.end().await;
    let mut report = DehydrateReport { removed: swept.removed, residuals: vec![] };
    for (label, reason) in swept.left.into_iter().chain(swept.deleting) {
        report.residuals.push(engine::Residual { label, reason, portal_url: None });
    }
    // A place the search could not read: that lab's objects may still be there.
    for why in findings.unchecked {
        let (source, error) = why.split_once(": ").unwrap_or((why.as_str(), "no answer"));
        report.residuals.push(engine::Residual {
            label: format!("{}{source}", engine::UNCHECKED),
            reason: format!("Not searched ({error}), so objects of lab {other} may still be there. Choose Remove lab {other}'s objects again."),
            portal_url: None,
        });
    }
    for r in &report.residuals {
        notify(format!("Not removed: {}: {}", r.label, r.reason));
    }
    notify(format!("Lab {}: removed {}, left {}.", ctx.lab_id, report.removed.len(), report.residuals.len()));
    Ok(report)
}
