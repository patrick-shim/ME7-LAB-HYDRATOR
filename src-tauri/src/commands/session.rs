//! Signing in and out: the session, continuing the tenant's lab, cancelling a
//! sign-in or stopping a run, and the access an operation asks for before it
//! starts.

use crate::{activitylog, auth, browser, cli, engine, lablock, portal, readiness, tenantlab};
use crate::api::{NO_ANSWER, PAGE_PATIENCE};
use crate::auth::{AuthConfig, Resource};
use crate::models::SessionInfo;
use crate::state::{ensure_idle, page_api, session_token, AppState, ConnectedSession, NoToken};
use serde::Serialize;
use serde_json::json;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tauri::{Emitter, State};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ActiveSession {
    lab_id: String,
    info: SessionInfo,
}

#[tauri::command]
pub(crate) async fn get_session(state: State<'_, AppState>) -> Result<Option<ActiveSession>, String> {
    Ok(state
        .session
        .lock()
        .await
        .as_ref()
        .map(|s| ActiveSession { lab_id: s.lab_id.clone(), info: s.info.clone() }))
}

/// What sign-in found. `lab_id` is the lab this computer works on now: a
/// different one when it continues the lab another computer made in this
/// tenant (`notice` then says so).
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SignedIn {
    pub(crate) lab_id: String,
    pub(crate) info: SessionInfo,
    pub(crate) notice: Option<TenantLabNotice>,
    /// Set when the account is not an active Global Administrator.
    pub(crate) role_warning: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TenantLabNotice {
    /// The lab this computer had before signing in.
    pub(crate) from_lab: String,
    /// The tenant's lab.
    pub(crate) tenant_lab: String,
    /// True when this computer now continues the tenant's lab.
    pub(crate) continued: bool,
    pub(crate) message: String,
}

/// After sign-in. One tenant holds one lab, and any computer of its owner
/// carries it on: when the tenant's lab (the one its personas belong to,
/// else the oldest lab group) is not the lab saved on this computer, this
/// computer continues the tenant's lab under its id, with the options and
/// subscription the tenant recorded. What this computer had already changed
/// under its own id stays on the record of the tenant's lab, so Dehydrate
/// removes it too. Not when this computer's own lab has Azure resources
/// that cost money: two labs would bill at once, so it says to dehydrate
/// first. A tenant that cannot be read changes nothing.
pub(crate) async fn continue_tenant_lab(state: &AppState, lab_id: &str) -> Result<Option<TenantLabNotice>, String> {
    let profile = state.profiles.get(lab_id)?;
    let api = page_api(state, lab_id);
    let owner = match tenantlab::owner(&api, &profile.default_domain).await {
        Ok(owner) => owner,
        Err(e) => {
            activitylog::note(lab_id, "", &format!("Could not look for a lab another computer made in this tenant ({e}); going on with lab {lab_id}."));
            return Ok(None);
        }
    };
    let Some(owner) = owner.filter(|o| o.lab_id != lab_id) else { return Ok(None) };
    let tenant_lab = owner.lab_id.clone();
    let machine = if owner.last_machine.is_empty() { "another computer".to_owned() } else { format!("the computer {}", owner.last_machine) };
    let open = state.journal.open_entries(lab_id)?;
    if open.iter().any(|e| engine::BILLABLE_STEPS.contains(&e.step_id.as_str())) {
        let message = format!(
            "This tenant's lab is {tenant_lab}, last run on {machine}. This computer started its own lab {lab_id}, which has Azure resources that cost money, so it stays on lab {lab_id} for now. Dehydrate lab {lab_id} on this computer, then sign in again: this computer then continues lab {tenant_lab}."
        );
        activitylog::write(lab_id, "note", "", &message);
        return Ok(Some(TenantLabNotice { from_lab: lab_id.into(), tenant_lab, continued: false, message }));
    }
    let subscription = match tenantlab::place_of(&api, &owner).await {
        Ok(subscription) => subscription,
        // Continued with this computer's own subscription, Hydrate would build
        // the lab a second time and Dehydrate would look in the wrong place.
        Err(why) => {
            activitylog::note(lab_id, "", &format!("Could not read where lab {tenant_lab} has its Azure resources ({why}); staying on lab {lab_id}."));
            let message = format!("This tenant already has lab {tenant_lab}, last run on {machine}, but the app could not read its options and Azure subscription, so this computer does not continue it yet. On Connect, choose Refresh beside the subscription list and sign in if Azure asks for it, then choose Sign in again. The reason: {why}");
            return Ok(Some(TenantLabNotice { from_lab: lab_id.into(), tenant_lab, continued: false, message }));
        }
    };
    for entry in &open {
        state.journal.transfer(entry.id, &tenant_lab)?;
    }
    // Grants a Dehydrate here could not check go with them: the next
    // Dehydrate of the tenant's lab checks them.
    state.journal.move_grants_to_check(lab_id, &tenant_lab)?;
    state.journal.reset_lab(lab_id)?;
    state
        .profiles
        .rekey(lab_id, &tenant_lab, owner.options.clone(), subscription, &owner.last_machine)?;
    if let Some(session) = state.session.lock().await.as_mut().filter(|s| s.lab_id == lab_id) {
        session.lab_id = tenant_lab.clone();
    }
    cli::move_refresh(lab_id, &tenant_lab);
    // Whole sentences, so the window can show them in any language.
    let mut message = if owner.options.is_some() {
        format!("This tenant already has lab {tenant_lab}, last run on {machine}. This computer continues it, with the same personas, group, Azure resources and lab options.")
    } else {
        format!("This tenant already has lab {tenant_lab}, last run on {machine}. This computer continues it, with the same personas, group and Azure resources. Check the lab options before you hydrate.")
    };
    if !open.is_empty() {
        message.push_str(&format!(" The {} change(s) this computer had made as lab {lab_id} are now on lab {tenant_lab}'s record, so Dehydrate removes them too.", open.len()));
    }
    activitylog::write(&tenant_lab, "note", "", &format!("Continued from {machine} (this computer had lab {lab_id}). {message}"));
    Ok(Some(TenantLabNotice { from_lab: lab_id.into(), tenant_lab, continued: true, message }))
}

#[tauri::command]
pub(crate) async fn sign_in(lab_id: String, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<SignedIn, String> {
    ensure_idle(&state)?;
    let profile = state.profiles.get(&lab_id)?;
    if profile.client_id.is_empty() {
        return Err("Set up this tenant first.".into());
    }
    let config = AuthConfig { tenant: profile.tenant.clone(), client_id: profile.client_id.clone() }.validate()?;
    let generation = state.generation.fetch_add(1, Ordering::SeqCst) + 1;
    let cancel = CancellationToken::new();
    if let Some(previous) = state.auth_cancel.lock().await.replace(cancel.clone()) {
        previous.cancel();
    }
    *state.session.lock().await = None;
    let result: Result<(SessionInfo, Option<String>, Option<String>, u64), String> = async {
        // Before the browser opens: with a registration that is gone,
        // Microsoft shows its own error page and never answers the app.
        let registration = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err("Sign-in was cancelled.".into()),
            registration = auth::app_registration_state(&config) => registration,
        };
        if let Some(message) = registration_refusal(&config, registration) {
            activitylog::note(&lab_id, "", &message);
            return Err(message);
        }
        let mut authenticated = auth::sign_in(config, cancel.clone(), browser::open_sign_in)
        .await?;
        let graph_token = authenticated.access_token(Resource::Graph).await?;
        let info = readiness::get_profile(&state.client, &graph_token, authenticated.requested_tenant()).await?;
        let warning = readiness::admin_role_warning(&state.client, &graph_token, &info).await;
        state.ensure_current(generation)?;
        if cancel.is_cancelled() {
            return Err("Sign-in cancelled.".into());
        }
        let mut session = state.session.lock().await;
        state.ensure_current(generation)?;
        let kept = authenticated.export_refresh_token();
        // Numbered as it is published: a Sign out from now on forgets it.
        let ticket = cli::save_ticket();
        *session = Some(ConnectedSession::new(&lab_id, authenticated, info.clone(), true));
        Ok((info, warning, kept, ticket))
    }
    .await;
    if state.generation.load(Ordering::SeqCst) == generation {
        state.auth_cancel.lock().await.take();
    }
    let (info, role_warning, kept, ticket) = result?;
    keep_sign_in(&lab_id, kept, ticket).await;
    // The sign-in can take minutes: change the lab as it is saved now, so a
    // Lab options change made meanwhile (on the command line) is kept.
    state.profiles.update(&lab_id, |profile| {
        profile.tenant_id = info.tenant_id.clone();
        profile.tenant_name = info.tenant_name.clone();
        profile.default_domain = info.default_domain.clone();
    })?;
    // The log always says how the window got signed in (see resume_sign_in).
    activitylog::note(&lab_id, "", &format!("Signed in as {} in the browser.", info.user_principal_name));
    let notice = continue_tenant_lab(&state, &lab_id).await?;
    let now = notice.as_ref().filter(|n| n.continued).map_or(lab_id, |n| n.tenant_lab.clone());
    if let Some(notice) = &notice {
        let _ = app.emit("lab-continued", notice);
    }
    Ok(SignedIn { lab_id: now, info, notice, role_warning })
}

/// What a sign-in says instead of opening the browser when Microsoft's
/// sign-in service does not know the lab's app registration, or knows it as
/// disabled. None when it is there or the answer said neither.
pub(crate) fn registration_refusal(config: &AuthConfig, registration: auth::AppRegistration) -> Option<String> {
    match registration {
        auth::AppRegistration::Missing => Some(auth::app_missing_message(config)),
        auth::AppRegistration::Disabled => Some(auth::app_disabled_message(config)),
        auth::AppRegistration::Present | auth::AppRegistration::Unknown => None,
    }
}

/// The window keeps its sign-in on this computer, as `cli sign-in
/// --remember` does: the next start, also after an update, signs in without
/// a browser (`resume_sign_in`). Sign out forgets it. Saved before a lab
/// another computer made is continued, which moves it to that lab's id.
async fn keep_sign_in(lab_id: &str, token: Option<String>, ticket: u64) {
    let Some(token) = token else { return };
    let lab = lab_id.to_owned();
    let saved = tokio::task::spawn_blocking(move || cli::store_refresh_token_at(&lab, &token, ticket)).await.unwrap_or_else(|e| Err(e.to_string()));
    if let Err(error) = saved {
        activitylog::note(lab_id, "", &format!("Signed in, but this computer could not keep the sign-in ({error}): after a restart, sign in on Connect again."));
    }
}

/// At start: the sign-in kept on this computer (the window's, or `cli
/// sign-in --remember`) signs the window in to the lab without a browser.
/// None when there is none, or Microsoft no longer accepts it (a password
/// change, a sign-in ended by policy, 90 days unused): Connect then asks as
/// usual. A sign-in started meanwhile wins.
#[tauri::command]
pub(crate) async fn resume_sign_in(lab_id: String, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<Option<SignedIn>, String> {
    let profile = state.profiles.get(&lab_id)?;
    if profile.client_id.is_empty() || state.session.lock().await.is_some() {
        return Ok(None);
    }
    let generation = state.generation.load(Ordering::SeqCst);
    let lab = lab_id.clone();
    let token = match tokio::task::spawn_blocking(move || cli::load_refresh(&lab)).await.unwrap_or_else(|e| Err(e.to_string())) {
        Ok(Some(token)) => token,
        Ok(None) => return Ok(None),
        Err(error) => {
            activitylog::note(&lab_id, "", &format!("The sign-in kept on this computer could not be read ({error}). Sign in on Connect."));
            return Ok(None);
        }
    };
    let config = AuthConfig { tenant: profile.tenant.clone(), client_id: profile.client_id.clone() };
    let resumed: Result<(auth::AuthSession, SessionInfo, Option<String>), String> = async {
        let mut auth = auth::AuthSession::resume(config, token).await?;
        let graph = auth.access_token(Resource::Graph).await?;
        let info = readiness::get_profile(&state.client, &graph, auth.requested_tenant()).await?;
        let warning = readiness::admin_role_warning(&state.client, &graph, &info).await;
        Ok((auth, info, warning))
    }
    .await;
    let (auth, info, role_warning) = match resumed {
        Ok(resumed) => resumed,
        // No network at start: the kept sign-in is fine, so the window says
        // what is wrong instead of only asking to sign in (unless a sign-in
        // started meanwhile).
        Err(error) if error.starts_with(auth::UNREACHABLE) => {
            let message = format!("{error} {}", "Restart the app once the network is back, or sign in on Connect.");
            activitylog::note(&lab_id, "", &message);
            return if state.generation.load(Ordering::SeqCst) == generation { Err(message) } else { Ok(None) };
        }
        // The lab's app registration is gone: Connect says so and offers the
        // way on, instead of a Sign in button that ends on an error page.
        Err(error) if auth::is_app_missing(&error) => {
            activitylog::note(&lab_id, "", &error);
            return if state.generation.load(Ordering::SeqCst) == generation { Err(error) } else { Ok(None) };
        }
        Err(error) => {
            activitylog::note(&lab_id, "", &format!("The sign-in kept on this computer could not be used: {error} Sign in on Connect."));
            return Ok(None);
        }
    };
    let kept = auth.export_refresh_token();
    let ticket = {
        let mut session = state.session.lock().await;
        if session.is_some() || state.generation.load(Ordering::SeqCst) != generation {
            return Ok(None);
        }
        // Numbered as it is published: a Sign out from now on forgets it.
        let ticket = cli::save_ticket();
        *session = Some(ConnectedSession::new(&lab_id, auth, info.clone(), true));
        ticket
    };
    keep_sign_in(&lab_id, kept, ticket).await;
    state.profiles.update(&lab_id, |profile| {
        profile.tenant_id = info.tenant_id.clone();
        profile.tenant_name = info.tenant_name.clone();
        profile.default_domain = info.default_domain.clone();
    })?;
    activitylog::note(&lab_id, "", &format!("Signed in as {} with the sign-in kept on this computer.", info.user_principal_name));
    let notice = continue_tenant_lab(&state, &lab_id).await?;
    let now = notice.as_ref().filter(|n| n.continued).map_or(lab_id, |n| n.tenant_lab.clone());
    if let Some(notice) = &notice {
        let _ = app.emit("lab-continued", notice);
    }
    Ok(Some(SignedIn { lab_id: now, info, notice, role_warning }))
}

/// The browser sign-in the app waits for now, for a window that opens or reloads meanwhile.
#[tauri::command]
pub(crate) fn waiting_sign_in() -> Option<crate::signin_wait::Now> {
    crate::signin_wait::current()
}

/// Show the sign-in window, or Open sign-in again once it was closed.
#[tauri::command]
pub(crate) fn show_sign_in(id: u64) -> Result<(), String> {
    crate::signin_wait::show(id)
}

/// Cancel sign-in: ends the wait for that sign-in, whatever it is for. What
/// waited for it stops before it changed anything.
#[tauri::command]
pub(crate) fn cancel_waiting_sign_in(id: u64) -> Result<(), String> {
    crate::signin_wait::cancel(id)
}

/// Cancel on Connect while tenant setup waits for the browser sign-in.
#[tauri::command]
pub(crate) async fn cancel_setup(state: State<'_, AppState>) -> Result<(), String> {
    match state.setup_cancel.lock().await.take() {
        Some(cancel) => {
            cancel.cancel();
            Ok(())
        }
        None => Err("The sign-in has finished: the setup is changing the tenant now and finishes by itself.".into()),
    }
}

#[tauri::command]
pub(crate) async fn cancel_sign_in(state: State<'_, AppState>) -> Result<(), String> {
    state.generation.fetch_add(1, Ordering::SeqCst);
    if let Some(cancel) = state.auth_cancel.lock().await.take() {
        cancel.cancel();
    }
    if let Ok(open) = state.access_open.lock() {
        open.iter().for_each(|(_, c)| c.cancel());
    }
    *state.session.lock().await = None;
    Ok(())
}

/// Stop: the run on this lab (here, in another window or on the command
/// line) stops at its next step boundary or wait, never mid-change.
#[tauri::command]
pub(crate) fn stop_operation(lab_id: String) -> Result<String, String> {
    if lablock::holder(&lab_id).is_none() {
        return Err(format!("Nothing is running on lab {lab_id}."));
    }
    engine::stop::request(&lab_id)?;
    activitylog::write(&lab_id, "decision", "", "Stop asked for; the run stops after the change under way.");
    Ok("Stopping after the change under way. Continue hydrating picks up from there.".into())
}

#[tauri::command]
pub(crate) async fn sign_out(app: tauri::AppHandle, lab_id: String, state: State<'_, AppState>) -> Result<(), String> {
    ensure_idle(&state)?;
    portal::forget(&app, &lab_id)?;
    // Signing out forgets the sign-in kept on this computer (the window's,
    // and cli sign-in --remember), so nothing of it stays here. The lab is
    // named by the caller: when the credential store refuses, Sign out again
    // still knows which sign-in to forget.
    // The session goes first: a renewal saves a rotated sign-in only through
    // it, so none can come after the forget and bring the sign-in back.
    cancel_sign_in(state).await?;
    cli::forget_refresh(&lab_id)?;
    activitylog::write(&lab_id, "note", "", "Signed out; the sign-in kept on this computer is forgotten.");
    Ok(())
}

pub(crate) async fn signed_in(state: &AppState, lab_id: &str) -> Result<SessionInfo, String> {
    state
        .session
        .lock()
        .await
        .as_ref()
        .filter(|s| s.lab_id == lab_id)
        .map(|s| s.info.clone())
        .ok_or_else(|| "Sign in to this lab's tenant first.".into())
}

/// What the tenant's lab app lacks of the permissions added in later
/// versions, each with what it is for: those one page warns about
/// (dehydrate or scenarios), or all of them. Read from a Graph write token
/// got silently (never a browser sign-in). An error when it cannot tell
/// (the token could not be renewed): that is not "nothing is missing", so
/// a notice that is showing stays and the command line does not say OK.
/// Without a session there is nothing to read and nothing to say.
pub(crate) async fn lab_app_gaps(state: &AppState, page: Option<&str>) -> Result<Vec<String>, String> {
    let Some(lab_id) = state.session.lock().await.as_ref().map(|s| s.lab_id.clone()) else { return Ok(vec![]) };
    let token = match session_token(&state.session, &lab_id, Resource::GraphWrite).await {
        Ok(token) => token,
        // Signed out meanwhile: nothing to say.
        Err(NoToken::SignedOut) => return Ok(vec![]),
        // As a person reads it: without the mark a run uses to stop for a lost network.
        Err(why) => return Err(gaps_unread(&why.user_message(Resource::GraphWrite))),
    };
    Ok(lab_app_gaps_of(&token, page))
}

/// The same from a Graph write token in hand.
pub(super) fn lab_app_gaps_of(token: &str, page: Option<&str>) -> Vec<String> {
    let wanted: Vec<&'static str> = auth::LATER_WRITE_SCOPES.iter().filter(|(_, _, p)| page.is_none_or(|page| page == *p)).map(|(scope, _, _)| *scope).collect();
    auth::missing_scopes(token, &wanted)
        .into_iter()
        .map(|scope| {
            let why = auth::LATER_WRITE_SCOPES.iter().find(|(s, _, _)| *s == scope).map(|(_, why, _)| *why).unwrap_or_default();
            format!("The lab app in this tenant lacks {scope}: {why}. On Connect, choose Set up this tenant again and sign in as a Global Administrator; then choose Sign in again if the app asks.")
        })
        .collect()
}

/// Why the lab app's permissions could not be read, a sentence before the reason's own.
pub(super) fn gaps_unread(why: &str) -> String {
    format!("{} {}", "The lab app's permissions could not be read just now, so the app cannot tell whether one is missing.", engine::closed(why))
}

#[tauri::command]
pub(crate) async fn lab_app_permission_gaps(lab_id: String, page: Option<String>, state: State<'_, AppState>) -> Result<Vec<String>, String> {
    // A session of another lab says nothing about this one.
    if signed_in(&state, &lab_id).await.is_err() {
        return Ok(vec![]);
    }
    tokio::time::timeout(PAGE_PATIENCE, lab_app_gaps(&state, page.as_deref())).await.unwrap_or_else(|_| Err(gaps_unread(NO_ANSWER)))
}

/// Before an operation you started in the window: access to what it uses,
/// with a browser sign-in where Microsoft asks for one (extra verification for
/// Azure, a sign-in ended by policy, a write permission added later). A run
/// itself never opens a sign-in (see `SessionTokens`).
pub(super) async fn ensure_write_access(state: &AppState, app: &tauri::AppHandle, lab_id: &str, purpose: Purpose) -> Result<(), String> {
    let notify = |message: &str| {
        activitylog::note(lab_id, "", message);
        let _ = app.emit("lab-activity", json!({ "labId": lab_id, "stepId": "", "message": message }));
    };
    let (resources, again): (&[Resource], &str) = match purpose {
        // Graph write access is needed for every run; the others are tried so
        // their verification happens now, not as a failed step later.
        Purpose::Hydrate => (&[Resource::GraphWrite, Resource::Azure, Resource::Foundry, Resource::Exchange], "Continue hydrating picks up from here: choose it and sign in when the browser opens."),
        Purpose::Dehydrate => (&[Resource::GraphWrite, Resource::Azure, Resource::Foundry], "Choose Dehydrate lab again and sign in when the browser opens."),
        // Save cost and Other labs also remove the lab's Foundry agent.
        Purpose::SaveCost => (&[Resource::GraphWrite, Resource::Azure, Resource::Foundry], "Choose Save cost again and sign in when the browser opens."),
        Purpose::Leftovers => (&[Resource::GraphWrite, Resource::Azure], "Choose Remove leftovers again and sign in when the browser opens."),
        // Graph deletes Defender for Identity's record of the sensor.
        Purpose::RemoveIdentity => (&[Resource::GraphWrite, Resource::Azure], "Choose Remove Active Directory again and sign in when the browser opens."),
        Purpose::OtherLab => (&[Resource::GraphWrite, Resource::Azure, Resource::Foundry], "Choose to remove that lab's objects again and sign in when the browser opens."),
    };
    let ask = Ask { browser: true, run: true, strict: purpose == Purpose::Hydrate, again, cancel: "choose Cancel sign-in in the app to stop waiting." };
    for &resource in resources {
        ensure_access(state, lab_id, resource, &notify, &ask).await?;
    }
    Ok(())
}

/// What an operation needs access for, and so which sign-ins it asks for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Purpose {
    Hydrate,
    Dehydrate,
    SaveCost,
    Leftovers,
    RemoveIdentity,
    OtherLab,
}

/// How `ensure_access` asks for a browser sign-in, and what it says after
/// one that did not finish.
pub(crate) struct Ask<'a> {
    /// Open the browser when only a sign-in helps; else say how to open it.
    pub(crate) browser: bool,
    /// A cancelled sign-in is the person's own Stop of the run.
    pub(crate) run: bool,
    /// A sign-in that did not finish stops the operation, for every
    /// resource; else only for Graph write access (the rest is noted, and
    /// what needs it says so).
    pub(crate) strict: bool,
    /// What to do next, after a sign-in that did not finish.
    pub(crate) again: &'a str,
    /// How to stop waiting for the browser sign-in.
    pub(crate) cancel: &'a str,
}

/// One resource's access token, renewed silently and, when only a browser
/// sign-in can fix a refusal, through one. The session lock is held only to
/// read and to store: the sign-in runs without it, and Cancel sign-in, Stop,
/// Cancel on Connect or signing out end it. A refusal a sign-in cannot fix
/// is an error for Graph write access and a note for the rest (the steps
/// that need it say what to do).
pub(crate) async fn ensure_access(state: &AppState, lab_id: &str, resource: Resource, notify: &(dyn Fn(&str) + Sync), ask: &Ask<'_>) -> Result<(), String> {
    let generation = state.generation.load(Ordering::SeqCst);
    let (refresher, browser, config, needs_browser) = {
        let guard = state.session.lock().await;
        let session = guard.as_ref().filter(|s| s.lab_id == lab_id).ok_or("Sign in to this lab's tenant first.")?;
        // Microsoft asked for more than the token carries: reads still work with it.
        let needs_browser = session.auth.needs_browser(resource);
        if session.auth.cached(resource).is_some() && !(needs_browser && ask.browser) {
            return Ok(());
        }
        (session.auth.refresher()?, session.auth.browser_sign_in(resource), session.auth.config.clone(), needs_browser)
    };
    let name = auth::resource_name(resource);
    let renewed = if needs_browser { Err(auth::RefreshError::Refused(auth::MORE_VERIFICATION.into())) } else { refresher.refresh(resource, lab_id, auth::REFRESH_WAITS).await };
    let mut by_browser = false;
    let refreshed = match renewed {
        Ok(refreshed) => refreshed,
        Err(auth::RefreshError::Refused(reason)) if auth::browser_can_fix(resource, &reason) && !ask.browser => {
            // Three texts joined: the request, what Microsoft said, the next step.
            let asks = format!("{name} asks for a browser sign-in (extra verification, or the sign-in ended).");
            return Err(format!("{asks}{reason} {}", ask.again));
        }
        Err(auth::RefreshError::Refused(reason)) if auth::browser_can_fix(resource, &reason) => {
            // A browser sign-in with a registration that is gone or disabled
            // would wait five minutes on Microsoft's error page.
            if let Some(message) = registration_refusal(&config, auth::app_registration_state(&config).await) {
                activitylog::note(lab_id, "", &message);
                return Err(message);
            }
            // One browser sign-in per resource at a time. Its token sits in
            // `access_open`, so Cancel sign-in and signing out end it.
            let cancel = CancellationToken::new();
            {
                let mut open = state.access_open.lock().map_err(|_| "The app's sign-in state is unavailable.")?;
                if open.iter().any(|(r, _)| *r == resource) {
                    return Err(format!("A browser sign-in for {name} is already open. Finish it there first; {}", ask.cancel));
                }
                open.push((resource, cancel.clone()));
            }
            notify(&format!(
                "Microsoft asks for a sign-in for {name}.{reason} A browser window opens: sign in there with the same account and finish any verification it asks for. The app waits up to 5 minutes; {}",
                ask.cancel
            ));
            let stopped = async {
                while !engine::stop::requested(lab_id) {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            };
            let result = tokio::select! {
                biased;
                _ = stopped => {
                    engine::stop::clear(lab_id);
                    cancel.cancel();
                    Err(String::new())
                }
                result = browser.run(cancel.clone()) => result,
            };
            if let Ok(mut open) = state.access_open.lock() {
                open.retain(|(r, _)| *r != resource);
            }
            match result {
                Ok(refreshed) => {
                    by_browser = true;
                    refreshed
                }
                Err(_) if cancel.is_cancelled() => {
                    let message = if ask.run {
                        format!("{} while the browser sign-in for {name} was open, so nothing was started and nothing in the tenant was changed. {}", engine::stop::STOPPED, ask.again)
                    } else {
                        format!("The browser sign-in for {name} was cancelled. {}", ask.again)
                    };
                    activitylog::note(lab_id, "", &message);
                    return Err(message);
                }
                Err(error) => {
                    let message = format!("{name} access needs a browser sign-in, and it did not finish: {error} Nothing in the tenant was changed. {}", ask.again);
                    activitylog::note(lab_id, "", &message);
                    if resource == Resource::GraphWrite || ask.strict {
                        return Err(message);
                    }
                    return Ok(());
                }
            }
        }
        // The lab's app registration is gone: nothing of the lab can be
        // reached until this computer has the tenant's current one.
        Err(e @ auth::RefreshError::AppMissing(_)) => {
            let message = auth::user_message(&e, resource);
            activitylog::note(lab_id, "", &message);
            return Err(message);
        }
        Err(e) if resource == Resource::GraphWrite => return Err(auth::user_message(&e, resource)),
        Err(e) => {
            // The steps that use it report it, with what to do.
            activitylog::note(lab_id, "", &format!("{name} access is not available yet: {}", auth::user_message(&e, resource)));
            return Ok(());
        }
    };
    state.ensure_current(generation)?;
    let mut guard = state.session.lock().await;
    let session = guard.as_mut().filter(|s| s.lab_id == lab_id).ok_or_else(crate::state::signed_out_message)?;
    session.store(resource, refreshed);
    if by_browser {
        session.auth.challenge_met(resource);
    }
    Ok(())
}
