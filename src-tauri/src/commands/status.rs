//! The lab's status: its steps and personas, access passes and the lab VM.

use super::runs::lab_context;
use super::session::signed_in;
use crate::{api, engine, lablock};
use crate::api::{Api, Method};
use crate::engine::journal::StepRecord;
use crate::state::{engine_api, ensure_idle, page_api, AppState};
use serde::Serialize;
use tauri::State;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PersonaStatus {
    alias: String,
    upn: String,
    display_name: String,
    purpose: String,
    created: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LabStatus {
    steps: Vec<StepRecord>,
    personas: Vec<PersonaStatus>,
    resource_group: String,
    vm_name: String,
    /// The lab's Foundry agent (see `engine::foundry::lab_agent_name`).
    agent_name: String,
    open_changes: usize,
}

#[tauri::command]
pub(crate) fn lab_status(lab_id: String, state: State<'_, AppState>) -> Result<LabStatus, String> {
    let profile = state.profiles.get(&lab_id)?;
    let outputs = state.journal.outputs(&lab_id)?;
    let kept = outputs.iter().find(|(k, _)| k == engine::steps::PERSONA_DOMAIN).map(|(_, v)| v.clone());
    let domain = engine::steps::persona_domain(kept, &profile.default_domain);
    let personas = engine::steps::PERSONAS
        .iter()
        .filter(|p| profile.options.as_ref().is_none_or(|o| o.personas.iter().any(|a| a == p.alias)))
        .map(|p| PersonaStatus {
            alias: p.alias.into(),
            upn: format!("{}@{domain}", p.alias),
            display_name: p.display_name.into(),
            purpose: p.purpose.into(),
            created: outputs.iter().any(|(k, _)| k == &format!("user:{}", p.alias)),
        })
        .collect();
    let id = &profile.lab_id;
    Ok(LabStatus {
        steps: state.journal.steps(id)?,
        personas,
        resource_group: crate::engine::naming::named(id, format!("rg-me7lab-{id}")),
        vm_name: state.journal.output(id, "vmName")?.unwrap_or_else(|| crate::engine::default_vm_name(id)),
        agent_name: engine::foundry::lab_agent_name(&state.journal, id)?,
        open_changes: state.journal.open_entries(id)?.len(),
    })
}

/// Issues a Temporary Access Pass for a persona and returns it once. Never stored.
#[tauri::command]
pub(crate) async fn issue_access_pass(lab_id: String, alias: String, state: State<'_, AppState>) -> Result<String, String> {
    issue_access_pass_for(&state, &lab_id, &alias).await
}

pub(crate) async fn issue_access_pass_for(state: &AppState, lab_id: &str, alias: &str) -> Result<String, String> {
    signed_in(state, lab_id).await?;
    let user_id = state.journal.output(lab_id, &format!("user:{alias}"))?.ok_or("That persona has not been created yet.")?;
    let api = engine_api(state, lab_id, true);
    engine::steps::issue_access_pass(&api, &user_id).await
}

#[tauri::command]
pub(crate) async fn vm_power(lab_id: String, action: String, state: State<'_, AppState>) -> Result<String, String> {
    ensure_idle(&state)?;
    vm_power_for(&state, &lab_id, &action).await
}

/// Starts or deallocates the lab's VM; what it says when Azure has taken it on.
pub(crate) async fn vm_power_for(state: &AppState, lab_id: &str, action: &str) -> Result<String, String> {
    let said = match action {
        "start" => "Starting the VM. It takes a few minutes.",
        "deallocate" => "Deallocating the VM. Compute charges stop once it shows Stopped (deallocated).",
        _ => return Err("The action must be start or deallocate.".into()),
    };
    crate::state::end_automatic_check(state).await;
    let _lock = lablock::acquire(lab_id, lablock::Work::Other, &format!("Changing the power of lab {lab_id}'s VM"))?;
    let lab = lab_context(state, lab_id).await?;
    let api = engine_api(state, lab_id, false);
    let vm_name = engine::steps::lab_vm_name(&api, &lab, &state.journal).await?;
    let url = format!("{}/providers/Microsoft.Compute/virtualMachines/{vm_name}/{action}?api-version=2024-03-01", lab.rg_url());
    api.call(Method::Post, &url, None).await.map_err(|e| vm_power_error(e, &vm_name))?;
    Ok(said.into())
}

#[tauri::command]
pub(crate) async fn vm_access(lab_id: String, state: State<'_, AppState>) -> Result<engine::steps::DesktopAccess, String> {
    let lab = lab_context(&state, &lab_id).await?;
    let api = page_api(&state, &lab_id);
    let vm_name = engine::steps::lab_vm_name(&api, &lab, &state.journal).await?;
    engine::steps::desktop_access(&api, &lab, &vm_name).await.map_err(|e| engine::readable_message(&e))
}

/// Start or Stop the VM refused: a VM that is not there says what to do.
pub(super) fn vm_power_error(e: api::ApiError, vm_name: &str) -> String {
    match e {
        api::ApiError::NotFound(_) => format!("The lab VM {vm_name} is not built: Save cost or Dehydrate removed it, or Hydrate has not built it yet. Open Hydrate and choose Continue hydrating."),
        other => engine::readable_message(&other.to_string()),
    }
}
