//! Hydrate > Connect your web apps to your domain: Perception's codes, the
//! DNS records and Verify, as one task (engine/web_addresses.rs).

use super::options::validate_options;
use super::runs::lab_context;
use crate::engine::{self, web_addresses::{Answer, Names}, LabContext, LabOptions, StepCtx};
use crate::lablock::Work;
use crate::profiles::LabProfile;
use crate::state::{running_operation, AppState};
use crate::{activitylog, engine_api};
use tauri::State;

/// The task as it stands now. Reads only, also beside a run.
#[tauri::command]
pub(crate) async fn web_addresses(lab_id: String, state: State<'_, AppState>) -> Result<engine::web_addresses::WebAddresses, String> {
    web_addresses_for(&state, &lab_id).await
}

pub(crate) async fn web_addresses_for(state: &AppState, lab_id: &str) -> Result<engine::web_addresses::WebAddresses, String> {
    let lab = lab_context(state, lab_id).await?;
    let api = engine_api(state, lab_id, true);
    engine::web_addresses::read(&StepCtx { lab: &lab, api: &api, journal: &state.journal, step_id: engine::web_addresses::STEPS[0] }).await
}

/// Your answers go in beside a Hydrate of this lab: it is what asks for
/// them. Anything else that runs may be removing what they are about.
pub(super) fn beside_hydrate(state: &AppState, lab_id: &str) -> Result<(), String> {
    match running_operation(state) {
        Some(running) if running.kind != Work::Hydrate || running.lab_id != lab_id => Err(format!("{} is still running. Wait for it to finish, then try again.", running.label)),
        _ => Ok(()),
    }
}

/// Keeps your domain and the names under it, or (`domain` empty) your word
/// that the lab goes on without one. A Hydrate that is going takes it within
/// a minute and builds the steps that waited.
#[tauri::command]
pub(crate) fn save_web_address_domain(lab_id: String, domain: String, juice: Option<String>, waf: Option<String>, targets: Option<String>, state: State<'_, AppState>) -> Result<LabProfile, String> {
    save_web_address_domain_for(&state, &lab_id, &domain, &Names { juice, waf, targets })
}

pub(crate) fn save_web_address_domain_for(state: &AppState, lab_id: &str, domain: &str, names: &Names) -> Result<LabProfile, String> {
    beside_hydrate(state, lab_id)?;
    let before = state.profiles.get(lab_id)?.options.ok_or("Choose the lab options first.")?;
    let options = engine::web_addresses::with_domain(&before, domain, names)?;
    validate_options(&options)?;
    if options == before {
        return state.profiles.get(lab_id);
    }
    // The run may be connecting the names it has: those change between runs.
    if !before.juice_domain.trim().is_empty() && (running_operation(state).is_some() || crate::lablock::holder(lab_id).is_some()) {
        return Err(format!("The lab is being built with {} now. Change the domain when the run has ended.", before.juice_domain.trim()));
    }
    // The step that asked is to do again: a run then asks for the records.
    if state.journal.step_state(lab_id, engine::juice::DNS_STEP)? == engine::journal::StepState::WaitingForUser {
        state.journal.set_step(lab_id, engine::juice::DNS_STEP, engine::journal::StepState::Pending, "")?;
    }
    let profile = state.profiles.update(lab_id, |profile| {
        if let Some(Ok(options)) = profile.options.as_ref().map(|options| engine::web_addresses::with_domain(options, domain, names)) {
            profile.options = Some(options);
        }
    })?;
    // The codes can be fetched at once: Perception needs only the names.
    if !options.no_domain {
        engine::web_addresses::ask(&state.journal, lab_id)?;
    }
    activitylog::write(lab_id, "decision", "", &if options.no_domain { "Went on without a domain for the web apps.".to_owned() } else { format!("Saved the domain {} for the web apps.", options.juice_domain) });
    Ok(profile)
}

/// Keeps the code Perception shows for one of the lab's hosts and, for DVWA
/// and WebGoat, writes it into the lab's own DNS zone.
#[tauri::command]
pub(crate) async fn save_web_address_code(lab_id: String, host: String, code: String, state: State<'_, AppState>) -> Result<LabProfile, String> {
    save_web_address_code_for(&state, &lab_id, &host, &code).await
}

pub(crate) async fn save_web_address_code_for(state: &AppState, lab_id: &str, host: &str, code: &str) -> Result<LabProfile, String> {
    beside_hydrate(state, lab_id)?;
    let host = host.trim().to_ascii_lowercase();
    let mut lab = lab_context(state, lab_id).await?;
    let before = lab.options.clone();
    lab.options = engine::ownership::with_token(&before, &host, code)?;
    validate_options(&lab.options)?;
    // Only the code changes: whatever else was saved meanwhile stays.
    let profile = state.profiles.update(lab_id, |profile| {
        if let Some(Ok(options)) = profile.options.as_ref().map(|options| engine::ownership::with_token(options, &host, code)) {
            profile.options = Some(options);
        }
    })?;
    engine::web_addresses::new_code(&state.journal, lab_id, &host)?;
    activitylog::write(lab_id, "decision", "", &format!("Saved Perception's code for {host}."));
    write_codes(state, &lab, &before).await?;
    Ok(profile)
}

async fn write_codes(state: &AppState, lab: &LabContext, before: &LabOptions) -> Result<(), String> {
    let api = engine_api(state, &lab.lab_id, true);
    engine::web_addresses::write_new_codes(&StepCtx { lab, api: &api, journal: &state.journal, step_id: engine::web_addresses::STEPS[2] }, before).await
}

/// A run works with the options it started with. Codes pasted while it was
/// going are written at its end, if the zone was not there when they came.
pub(crate) async fn after_run(state: &AppState, lab: &LabContext) {
    let Some(options) = state.profiles.get(&lab.lab_id).ok().and_then(|profile| profile.options) else { return };
    let mut now = lab.clone();
    now.options = options;
    if let Err(e) = write_codes(state, &now, &lab.options).await {
        activitylog::write(&lab.lab_id, "error", "", &format!("Could not write Perception's codes into the lab's DNS zone: {e}"));
    }
}

/// skip: go on without the codes that are missing.
/// verified: Perception shows the hosts as Verified.
#[tauri::command]
pub(crate) fn answer_web_addresses(lab_id: String, answer: String, state: State<'_, AppState>) -> Result<(), String> {
    beside_hydrate(&state, &lab_id)?;
    answer_web_addresses_for(&state, &lab_id, &answer)
}

pub(crate) fn answer_web_addresses_for(state: &AppState, lab_id: &str, answer: &str) -> Result<(), String> {
    let options = state.profiles.get(lab_id)?.options.ok_or("Choose the lab options first.")?;
    engine::web_addresses::answer(&state.journal, lab_id, &options, Answer::parse(answer)?)?;
    activitylog::write(lab_id, "decision", "", match Answer::parse(answer)? {
        Answer::Skip => "Went on without the missing Perception codes.",
        Answer::Verified => "Said that Perception shows the lab's host names as Verified.",
    });
    Ok(())
}

/// Saves the records still to add as a file your DNS provider can import,
/// and returns its path.
#[tauri::command]
pub(crate) async fn save_dns_file(lab_id: String, state: State<'_, AppState>) -> Result<String, String> {
    save_dns_file_for(&state, &lab_id).await
}

pub(crate) async fn save_dns_file_for(state: &AppState, lab_id: &str) -> Result<String, String> {
    let found = web_addresses_for(state, lab_id).await?;
    if engine::web_addresses::to_add(&found).is_empty() {
        return Err("There is no record to add now: public DNS has them all, or Azure has not given their values yet.".into());
    }
    let folder = crate::diagnostics::default_dir();
    let path = folder.join(engine::web_addresses::file_name(&found.domain));
    std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(&path, engine::web_addresses::zone_file(&found))).map_err(|e| format!("Could not write the file to {}: {e}. Check that this folder can be written to, then try again.", folder.display()))?;
    // The Mac's folder is a hidden one: show the file, ready to drag.
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("/usr/bin/open").arg("-R").arg(&path).status();
    Ok(path.display().to_string())
}
