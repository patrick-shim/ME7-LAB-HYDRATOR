//! Save cost: what still bills, and removing it (with the persona licenses
//! when asked). Remove Active Directory: the lab's Active Directory alone.

use super::dehydrate::nothing_billable_left;
use super::runs::{lab_context, mark_run};
use super::session::{ensure_write_access, signed_in, Purpose};
use crate::{activitylog, engine};
use crate::api::{Api, GRAPH};
use crate::engine::{DehydrateReport, LabOptions};
use crate::profiles::LabProfile;
use crate::lablock::Work;
use crate::state::{engine_api, page_api, take_busy, AppState};
use crate::tenantlab::RunMark;
use tauri::{Emitter, State};

fn persona_user_ids(state: &AppState, lab_id: &str) -> Result<Vec<String>, String> {
    Ok(state.journal.outputs(lab_id)?.into_iter().filter(|(k, _)| k.starts_with("user:")).map(|(_, v)| v).collect())
}

/// What Save cost would delete, with the monthly saving.
#[tauri::command]
pub(crate) async fn billable_preview(lab_id: String, state: State<'_, AppState>) -> Result<engine::BillablePreview, String> {
    let licensed = license_holders(&state, &lab_id).await?.len();
    engine::billable_preview(&state.journal, &lab_id, &engine::steps::catalog(), licensed)
}

/// The lab's personas that hold the lab's license now. One that cannot be
/// read (not signed in, say) is counted: Save cost checks it again.
pub(crate) async fn license_holders(state: &AppState, lab_id: &str) -> Result<Vec<String>, String> {
    let sku = state.profiles.get(lab_id)?.options.map(|o| o.license_sku_id).unwrap_or_default();
    // Each persona with a license to give back: the ones the lab gave it
    // (also under an earlier license option) and the one chosen now.
    let mut ids: Vec<(String, Vec<String>)> = vec![];
    for id in persona_user_ids(state, lab_id)? {
        let skus = engine::licenses::to_take_back(&state.journal, lab_id, &id, &sku)?;
        if !skus.is_empty() {
            ids.push((id, skus));
        }
    }
    if ids.is_empty() {
        return Ok(vec![]);
    }
    if signed_in(state, lab_id).await.is_err() {
        return Ok(ids.into_iter().map(|(id, _)| id).collect());
    }
    let api = page_api(state, lab_id);
    let mut held = Vec::new();
    for (id, skus) in ids {
        match api.get_opt(&format!("{GRAPH}/v1.0/users/{id}?$select=assignedLicenses")).await {
            Ok(Some(user)) => {
                if skus.iter().any(|s| engine::licenses::holds(&user, s)) {
                    held.push(id);
                }
            }
            Ok(None) => {}
            Err(_) => held.push(id),
        }
    }
    Ok(held)
}

/// Deletes the lab's billable Azure resources (and, if asked, its persona
/// licenses) and keeps the tenant configuration for a later rebuild.
#[tauri::command]
pub(crate) async fn remove_billable(lab_id: String, remove_licenses: bool, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<DehydrateReport, String> {
    let _busy = take_busy(&state, &app, &lab_id, Work::RemoveBillable, format!("Removing billable resources of lab {lab_id}")).await?;
    let lab = lab_context(&state, &lab_id).await?;
    ensure_write_access(&state, &app, &lab_id, Purpose::SaveCost).await?;
    let api = engine_api(&state, &lab_id, true);
    let users = if remove_licenses { persona_user_ids(&state, &lab_id)? } else { vec![] };
    let mark = mark_run(&state, &lab_id, "Save cost").await?;
    let mark = once_off(Some(&app), mark, turn_threat_articles_off(&state, &lab_id)).await?;
    // What this lab turned on from another computer (a subscription's
    // Defender plans): recorded here first, so Save cost turns it off too.
    let adopted = engine::adopt_lab_grants(&lab, &api, &state.journal).await;
    for warning in adopted.warnings("Save cost again") {
        activitylog::write(&lab_id, "undo", "", &warning);
    }
    let report = engine::remove_billable(&lab, &api, &state.journal, &users, |message| {
        activitylog::write(&lab_id, "undo", "", &message);
        let _ = app.emit("dehydrate-progress", message);
    })
    .await;
    mark.end().await;
    let mut report = report.inspect_err(|e| activitylog::write(&lab_id, engine::stop::log_kind(e), "", &format!("Stopped: {e}")))?;
    report.residuals.extend(adopted.residuals(engine::unchecked_billing, "Choose Save cost again."));
    nothing_billable_left(&lab, &api, &state.journal, &mut report, !remove_licenses).await;
    Ok(report)
}

/// What Remove Active Directory would delete; None when nothing of the
/// lab's Active Directory was built from this computer.
#[tauri::command]
pub(crate) fn identity_removal(lab_id: String, state: State<'_, AppState>) -> Result<Option<engine::identity::IdentityRemoval>, String> {
    engine::identity::removal(&state.journal, &lab_id)
}

/// Turns a lab option off and says so in the activity log.
/// Returns the lab as saved now when it changed, for the window to take.
fn turn_off(state: &AppState, lab_id: &str, option: fn(&mut LabOptions) -> &mut bool, said: &str) -> Result<Option<LabProfile>, String> {
    if !state.profiles.get(lab_id)?.options.is_some_and(|mut options| *option(&mut options)) {
        return Ok(None);
    }
    let profile = state.profiles.update(lab_id, |profile| {
        if let Some(options) = profile.options.as_mut() {
            *option(options) = false;
        }
    })?;
    activitylog::write(lab_id, "decision", "", said);
    Ok(Some(profile))
}

/// Remove Active Directory turns the option off, so no later Hydrate builds
/// the domain again unasked.
pub(crate) fn turn_identity_off(state: &AppState, lab_id: &str) -> Result<Option<LabProfile>, String> {
    turn_off(state, lab_id, |options| &mut options.identity, "Remove Active Directory turned off Active Directory and Defender for Identity in Lab options.")
}

/// Dehydrate and Save cost turn the option off: it would go on starting
/// billed Perception runs for a lab you are done with, or pause.
pub(crate) fn turn_threat_articles_off(state: &AppState, lab_id: &str) -> Result<Option<LabProfile>, String> {
    turn_off(state, lab_id, |options| &mut options.threat_articles, "Dehydrate or Save cost turned off New threat articles in Lab options, so the app starts no more billed Perception runs.")
}

/// Goes on with a marked run once the option it turned off is saved. The
/// window takes the lab as saved now: its own copy would turn the option back
/// on with the next thing it saves.
pub(crate) async fn once_off(app: Option<&tauri::AppHandle>, mark: RunMark, saved: Result<Option<LabProfile>, String>) -> Result<RunMark, String> {
    match saved {
        Ok(changed) => {
            if let (Some(app), Some(profile)) = (app, changed) {
                let _ = app.emit("lab-saved", &profile);
            }
            Ok(mark)
        }
        Err(e) => {
            mark.end().await;
            Err(e)
        }
    }
}

/// Dehydrate > Remove Active Directory: deletes the lab's domain controller
/// and member server (their resource group) and Defender for Identity's
/// record of the sensor, and turns the option off. The rest of the lab stays.
#[tauri::command]
pub(crate) async fn remove_identity(lab_id: String, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<DehydrateReport, String> {
    let _busy = take_busy(&state, &app, &lab_id, Work::IdentityRemove, format!("Removing the Active Directory of lab {lab_id}")).await?;
    let lab = lab_context(&state, &lab_id).await?;
    ensure_write_access(&state, &app, &lab_id, Purpose::RemoveIdentity).await?;
    let api = engine_api(&state, &lab_id, true);
    // Refused while another computer works on the lab: the option stays as it is.
    let mark = mark_run(&state, &lab_id, "Remove Active Directory").await?;
    let mark = once_off(Some(&app), mark, turn_identity_off(&state, &lab_id)).await?;
    let report = engine::remove_identity(&lab, &api, &state.journal, |message| {
        activitylog::write(&lab_id, "undo", "", &message);
        let _ = app.emit("dehydrate-progress", message);
    })
    .await;
    mark.end().await;
    report.inspect_err(|e| activitylog::write(&lab_id, engine::stop::log_kind(e), "", &format!("Stopped: {e}")))
}
