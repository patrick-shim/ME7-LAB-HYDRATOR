//! Labs on this computer: the list, adding and forgetting one, the tenant
//! setup, a lab's own client ID, and copying an access pass.

use crate::{portal, activitylog, auth, bootstrap, cli, engine, lablock, secretclip};
use crate::auth::AuthConfig;
use crate::profiles::LabProfile;
use crate::lablock::Work;
use crate::state::{ensure_idle, running_operation, AppState};
use std::sync::atomic::{AtomicUsize, Ordering};
use tauri::{Emitter, State};
use tokio_util::sync::CancellationToken;

#[tauri::command]
pub(crate) fn list_labs(state: State<'_, AppState>) -> Result<Vec<LabProfile>, String> {
    state.profiles.load()
}

/// Start (or reopen) the lab for a tenant the user typed.
#[tauri::command]
pub(crate) fn start_lab(tenant: String, state: State<'_, AppState>) -> Result<LabProfile, String> {
    let checked = AuthConfig { tenant: tenant.clone(), client_id: "12345678-1234-4321-9876-123456789abc".into() }.validate()?;
    let profile = state.profiles.for_tenant(&checked.tenant)?;
    state.profiles.upsert(profile)
}

/// Forgets a lab on this computer: its saved settings and any remembered
/// sign-in. Nothing in the tenant changes. Refused only while the lab runs.
#[tauri::command]
pub(crate) async fn forget_lab(lab_id: String, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<String, String> {
    if let Some(running) = running_operation(&state).filter(|op| op.lab_id == lab_id) {
        return Err(format!("{} is still running. Stop it or wait for it to finish, then forget the lab.", running.label));
    }
    crate::state::end_automatic_check(&state).await;
    let _lock = lablock::acquire(&lab_id, Work::Other, &format!("Forgetting lab {lab_id} on this computer"))?;
    portal::forget(&app, &lab_id)?;
    forget_here(&state, &lab_id).await
}

/// The lab's record of what it built stays on this computer: adding the
/// tenant again and signing in continues the same lab (`continue_tenant_lab`),
/// and its Dehydrate then removes everything as before. So forgetting never
/// loses track of anything that costs money; it says what stays.
pub(crate) async fn forget_here(state: &AppState, lab_id: &str) -> Result<String, String> {
    let profile = state.profiles.get(lab_id)?;
    let left = engine::dehydrate_preview(&state.journal, lab_id)?.len();
    if left > 0 {
        // Adding the tenant again brings this lab back, even when the tenant
        // holds no lab group to continue it from (a run that stopped early).
        state.profiles.keep_forgotten(&profile)?;
    }
    let usd = engine::billable_preview(&state.journal, lab_id, &engine::steps::catalog(), 0)?.monthly_usd;
    // The session first, as when signing out: a renewal saves the sign-in
    // again only through it.
    {
        let mut session = state.session.lock().await;
        if session.as_ref().is_some_and(|s| s.lab_id == lab_id) {
            state.generation.fetch_add(1, Ordering::SeqCst);
            *session = None;
        }
    }
    cli::forget_refresh(lab_id)?;
    state.profiles.remove(lab_id)?;
    let message = if left == 0 {
        format!("Forgot lab {lab_id} on this computer. Nothing in the tenant changed.")
    } else {
        format!(
            "Forgot lab {lab_id} on this computer. Nothing in the tenant changed: the {left} change(s) the lab made stay there{}. To remove them, add the tenant again and sign in (this computer continues lab {lab_id}), then Dehydrate.",
            if usd > 0 { format!(", about US${usd} a month in Azure") } else { String::new() }
        )
    };
    activitylog::write(lab_id, "note", "", &message);
    Ok(message)
}

/// Empties the place Cancel looks in when this setup stops listening. A setup
/// that was cancelled has no token there any more: Cancel took it out, or the
/// setup that replaced this one put its own in.
pub(super) fn give_back(mut slot: tokio::sync::MutexGuard<'_, Option<CancellationToken>>, own: &CancellationToken) {
    if !own.is_cancelled() {
        slot.take();
    }
}

#[tauri::command]
pub(crate) async fn setup_tenant(lab_id: String, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<LabProfile, String> {
    let profile = state.profiles.get(&lab_id)?;
    // An update waits for the setup, and the setup for an update installing:
    // either would cut the other off when the app restarts. A Hydrate or
    // Dehydrate goes first too: a setup that makes a new registration ends the
    // sign-in it runs with.
    let _setting_up = {
        let slot = state.busy.lock().map_err(|_| "The app's operation lock is broken. Restart the app.".to_string())?;
        match slot.as_ref() {
            Some(update) if update.kind == Work::Update => return Err(format!("{} is running, and the app restarts when it is done: set up the tenant after that.", update.label)),
            // Only a Hydrate stops part-way.
            Some(running) if running.kind.stoppable() => return Err(format!("{} is running. Wait until it ends, then set up the tenant, or choose Stop first.", running.label)),
            Some(running) => return Err(format!("{} is running. Wait until it ends, then set up the tenant.", running.label)),
            None => SettingUp::start(),
        }
    };
    let scopes: Vec<&str> = auth::GRAPH_SCOPES.iter().chain(auth::GRAPH_WRITE_SCOPES.iter()).copied().collect();
    let cancel = CancellationToken::new();
    if let Some(previous) = state.setup_cancel.lock().await.replace(cancel.clone()) {
        previous.cancel();
    }
    // The Connect page shows the setup also when the command line started it.
    let _ = app.emit("setup-running", serde_json::json!({ "labId": lab_id, "running": true }));
    let result = bootstrap::run(&profile.tenant, &scopes, None, Some(&profile.client_id), &[], &cancel, |step| {
        // Past the sign-in nothing listens for Cancel: say so instead of ignoring it.
        if step == bootstrap::SIGNED_IN {
            if let Ok(slot) = state.setup_cancel.try_lock() {
                give_back(slot, &cancel);
            }
        }
        // In the lab's activity log too: the command line prints it while the
        // window waits, and Save diagnostics keeps it.
        activitylog::note(&lab_id, "", &format!("Set up this tenant: {step}"));
        let _ = app.emit("setup-progress", step);
    })
    .await;
    give_back(state.setup_cancel.lock().await, &cancel);
    let _ = app.emit("setup-running", serde_json::json!({ "labId": lab_id, "running": false }));
    // How it ended stands in the log too, not only in the window.
    let result = result.inspect_err(|e| activitylog::write(&lab_id, if e == bootstrap::SETUP_CANCELLED { "note" } else { "error" }, "", &format!("Set up this tenant: {e}")))?;
    // With permissions it may have lacked: the next Hydrate tries again what it could not delete.
    let _ = state.journal.delete_output(&lab_id, engine::published::TIDY_KEY);
    // The sign-in service may not know a new registration for a minute or
    // two, whether this run made it or found one made a moment ago.
    if result.fresh {
        auth::note_registration_made(&result.app_id);
    }
    // As after a sign-in: the lab as it is saved now, not as it was before the wait.
    let profile = state.profiles.update(&lab_id, |profile| {
        profile.client_id = result.app_id;
        if !result.tenant_id.is_empty() {
            profile.tenant_id = result.tenant_id;
        }
        if !result.tenant_name.is_empty() {
            profile.tenant_name = result.tenant_name;
        }
    })?;
    // The window takes the saved lab also when the command line started the setup.
    let _ = app.emit("lab-saved", &profile);
    activitylog::note(&lab_id, "", &format!("Set up this tenant: {FINISHED}"));
    renew_sign_in(&app, &state, &profile).await;
    Ok(profile)
}

const FINISHED: &str = "Finished without an error.";

/// After setup: a sign-in made with another app registration lacks what
/// this one was just given (seen 2026-12-18: the test phish refused with
/// Mail.Send granted), so it ends and the window asks for a new one. With
/// the same registration, the next call gets tokens with the new permissions.
async fn renew_sign_in(app: &tauri::AppHandle, state: &AppState, profile: &LabProfile) {
    let mut session = state.session.lock().await;
    let Some(current) = session.as_mut().filter(|s| s.lab_id == profile.lab_id) else { return };
    if current.auth.config.client_id.eq_ignore_ascii_case(&profile.client_id) {
        for resource in auth::Resource::ALL {
            current.auth.forget(resource);
        }
        return;
    }
    *session = None;
    state.generation.fetch_add(1, Ordering::SeqCst);
    // A sign-in remembered for the command line was made with the old one too.
    // One the credential store would not remove opens nothing any more, and
    // the setup itself is done.
    if let Err(error) = cli::forget_refresh(&profile.lab_id) {
        activitylog::note(&profile.lab_id, "", &format!("The sign-in kept on this computer, made with the earlier app registration, could not be removed: {error}"));
    }
    activitylog::write(&profile.lab_id, "note", "", SIGN_IN_AGAIN);
    let _ = app.emit("session-ended", serde_json::json!({ "labId": profile.lab_id, "reason": SIGN_IN_AGAIN }));
}

/// How many Set up this tenant runs are going, so an update and a lab
/// operation wait for them. A count: a second setup replaces the first, which
/// ends while the second still runs.
static SETTING_UP: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn setting_up() -> bool {
    SETTING_UP.load(Ordering::SeqCst) > 0
}

pub(super) struct SettingUp;

impl SettingUp {
    pub(super) fn start() -> Self {
        SETTING_UP.fetch_add(1, Ordering::SeqCst);
        SettingUp
    }
}

impl Drop for SettingUp {
    fn drop(&mut self) {
        SETTING_UP.fetch_sub(1, Ordering::SeqCst);
    }
}

pub(crate) const SIGN_IN_AGAIN: &str = "The lab now uses a new app registration: sign in again on Connect, so the app works with what setup gave it.";

/// Copies a Temporary Access Pass and clears it from the clipboard after a
/// minute, even while the window is in the background.
#[tauri::command]
pub(crate) fn copy_secret(value: String) -> Result<(), String> {
    secretclip::copy_then_clear(value)
}

/// Optional, user-supplied client ID for tenants that already have a registration.
#[tauri::command]
pub(crate) fn set_client_id(lab_id: String, client_id: String, state: State<'_, AppState>) -> Result<LabProfile, String> {
    ensure_idle(&state)?;
    let mut profile = state.profiles.get(&lab_id)?;
    let checked = AuthConfig { tenant: profile.tenant.clone(), client_id }.validate()?;
    profile.client_id = checked.client_id;
    state.profiles.upsert(profile)
}
