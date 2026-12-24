//! The app's state: the signed-in session, the lab profiles and journal on
//! this computer, the one lab operation running now, and the engine's access
//! to Microsoft for a lab.

use crate::{activitylog, engine, lablock, profiles};
use crate::api::{ApiError, Audience, HttpApi, TokenSource};
use crate::auth::{AuthSession, Refreshed, Resource};
use crate::engine::journal::Journal;
use crate::models::SessionInfo;
use crate::profiles::ProfileStore;
use async_trait::async_trait;
use serde::Serialize;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tauri::Emitter;
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

pub(crate) struct ConnectedSession {
    pub(crate) lab_id: String,
    pub(crate) auth: AuthSession,
    pub(crate) info: SessionInfo,
    /// The sign-in is kept on this computer (the window always keeps it;
    /// the command line with --remember), so a refresh token Microsoft
    /// rotates is saved again.
    pub(crate) remember: bool,
}

impl ConnectedSession {
    /// Keeps a refreshed access token and returns it. A kept sign-in also
    /// saves the rotated refresh token, off the session lock.
    pub(crate) fn store(&mut self, resource: Resource, refreshed: Refreshed) -> String {
        let rotates = refreshed.rotates();
        let value = self.auth.store(resource, refreshed);
        if rotates && self.remember {
            crate::cli::keep_rotated(&self.lab_id, self.auth.export_refresh_token());
        }
        value
    }
}

type SharedSession = Arc<Mutex<Option<ConnectedSession>>>;

pub(crate) struct AppState {
    pub(crate) session: SharedSession,
    pub(crate) auth_cancel: Mutex<Option<CancellationToken>>,
    /// Browser sign-ins an operation waits for now, at most one per resource.
    pub(crate) access_open: std::sync::Mutex<Vec<(Resource, CancellationToken)>>,
    /// Cancels a tenant setup while it waits for the browser sign-in.
    pub(crate) setup_cancel: Mutex<Option<CancellationToken>>,
    pub(crate) generation: AtomicU64,
    pub(crate) client: reqwest::Client,
    pub(crate) profiles: ProfileStore,
    pub(crate) journal: Journal,
    /// The one long lab operation running now (hydrate, cleanup, portal step).
    pub(crate) busy: std::sync::Mutex<Option<Operation>>,
}

/// A long lab operation, shown on every page until it ends.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Operation {
    pub(crate) lab_id: String,
    pub(crate) kind: String,
    pub(crate) label: String,
    pub(crate) started_at: chrono::DateTime<chrono::Utc>,
    /// "here" (this window) or "elsewhere" (another app window or the command line).
    #[serde(rename = "where")]
    pub(crate) place: &'static str,
}

impl AppState {
    /// Fails (never panics) when the local journal or the HTTP client cannot
    /// be set up, so the window or the command line can say why.
    pub(crate) fn new() -> Result<Self, String> {
        let dir = profiles::data_dir();
        Ok(Self {
            session: Arc::new(Mutex::new(None)),
            auth_cancel: Mutex::new(None),
            access_open: Default::default(),
            setup_cancel: Mutex::new(None),
            generation: AtomicU64::new(0),
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(60))
                // A dead connection fails fast as "could not connect", which is
                // safe to send again, instead of using the whole minute.
                .connect_timeout(Duration::from_secs(15))
                .redirect(reqwest::redirect::Policy::none())
                .user_agent(concat!("E7LabHydrator/", env!("CARGO_PKG_VERSION")))
                .build()
                .map_err(|e| format!("The secure HTTP client could not start: {e}"))?,
            profiles: ProfileStore::new(&dir),
            journal: Journal::open(&dir.join("journal.db")).map_err(|e| {
                format!("{e}. The lab journal is {}. Check that the folder can be written to and the disk is not full; if the file is damaged, move it aside (the app starts a new one) and contact support with Save diagnostics.", dir.join("journal.db").display())
            })?,
            busy: std::sync::Mutex::new(None),
        })
    }

    pub(crate) fn ensure_current(&self, generation: u64) -> Result<(), String> {
        if self.generation.load(Ordering::SeqCst) != generation {
            return Err("Session changed. Sign in again before continuing.".into());
        }
        Ok(())
    }
}

/// Tokens for the engine, fetched per request from the live session so
/// long deployments outlast a single access token.
struct SessionTokens {
    session: SharedSession,
    lab_id: String,
    write: bool,
}

fn resource_audience(resource: Resource) -> Option<Audience> {
    Some(match resource {
        Resource::Graph | Resource::GraphWrite => Audience::Graph,
        Resource::Azure => Audience::Arm,
        Resource::Foundry => Audience::Foundry,
        Resource::Easm => Audience::Easm,
        Resource::Perception => Audience::Perception,
        Resource::Exchange => Audience::Exchange,
        Resource::Compliance => Audience::Compliance,
    })
}

/// What a call says when the sign-in it ran under is gone. Each sentence is a
/// text of its own, so the window knows them inside any message that carries them.
pub(crate) fn signed_out_message() -> String {
    ["You were signed out.", "Sign in on Connect, then run it again."].join(" ")
}

#[async_trait]
impl TokenSource for SessionTokens {
    async fn token(&self, audience: Audience) -> Result<String, ApiError> {
        let resource = match (audience, self.write) {
            (Audience::Graph, true) => Resource::GraphWrite,
            (Audience::Graph, false) => Resource::Graph,
            (Audience::Arm, _) => Resource::Azure,
            (Audience::Foundry, _) => Resource::Foundry,
            (Audience::Easm, _) => Resource::Easm,
            (Audience::Perception, _) => Resource::Perception,
            (Audience::Exchange, _) => Resource::Exchange,
            (Audience::Compliance, _) => Resource::Compliance,
        };
        let signed_out = || ApiError::Permission(signed_out_message());
        // The lock is held only to read or store: a refresh (and its retries)
        // runs without it, so the window and other calls are never blocked.
        let refresher = {
            let guard = self.session.lock().await;
            let session = guard.as_ref().filter(|s| s.lab_id == self.lab_id).ok_or_else(signed_out)?;
            if let Some(value) = session.auth.cached(resource) {
                return Ok(value);
            }
            session.auth.refresher().map_err(ApiError::Permission)?
        };
        // A run never opens a browser sign-in: it reports what to do instead.
        let refreshed = refresher.refresh(resource, &self.lab_id).await.map_err(|e| {
            let message = e.message(resource);
            // The network, or a proxy's page in place of Microsoft's answer.
            if let Some(text) = message.strip_prefix(crate::auth::NETWORK_PREFIX) {
                let text = text.trim().to_owned();
                activitylog::note(&self.lab_id, "", &format!("Renewing access failed: {text}"));
                ApiError::Failed(format!("Microsoft could not be reached: {text}"))
            } else {
                activitylog::note(&self.lab_id, "", &format!("Access refused: {message}"));
                ApiError::Permission(message)
            }
        })?;
        let mut guard = self.session.lock().await;
        let session = guard.as_mut().filter(|s| s.lab_id == self.lab_id).ok_or_else(signed_out)?;
        Ok(session.store(resource, refreshed))
    }

    async fn renew(&self, audience: Audience) -> Result<String, ApiError> {
        {
            let mut guard = self.session.lock().await;
            if let Some(session) = guard.as_mut().filter(|s| s.lab_id == self.lab_id) {
                for resource in Resource::ALL {
                    if resource_audience(resource) == Some(audience) {
                        session.auth.forget(resource);
                    }
                }
            }
        }
        self.token(audience).await
    }
}

pub(crate) struct BusyGuard<'a> {
    slot: &'a std::sync::Mutex<Option<Operation>>,
    app: tauri::AppHandle,
    // Held across processes: the command line takes the same lock.
    _lab: lablock::LabLock,
}

impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.slot.lock() {
            if let Some(op) = slot.as_ref() {
                activitylog::write(&op.lab_id, "operation", "", &format!("{}: ended", op.label));
            }
            *slot = None;
        }
        let _ = self.app.emit("operation", Option::<Operation>::None);
    }
}

pub(crate) fn running_operation(state: &AppState) -> Option<Operation> {
    state.busy.lock().ok().and_then(|slot| slot.clone())
}

/// Refuses actions that would pull the session or the lab out from under a running operation.
pub(crate) fn ensure_idle(state: &AppState) -> Result<(), String> {
    match running_operation(state) {
        Some(running) => Err(format!("{} is still running. Wait for it to finish, then try again.", running.label)),
        None => Ok(()),
    }
}

/// Claims the single lab-operation slot and tells every page what runs.
pub(crate) fn take_busy<'a>(state: &'a AppState, app: &tauri::AppHandle, lab_id: &str, kind: &str, label: String) -> Result<BusyGuard<'a>, String> {
    let mut slot = state.busy.lock().map_err(|_| "The app's operation lock is broken. Restart the app.".to_string())?;
    if let Some(running) = slot.as_ref() {
        let minutes = (chrono::Utc::now() - running.started_at).num_minutes();
        return Err(format!("{} is still running ({} min so far). It continues on its own; this page shows its progress.", running.label, minutes));
    }
    // A setup that makes a new app registration ends the sign-in this would run with.
    if crate::commands::labs::setting_up() {
        return Err("Set up this tenant is still running. Start this when it ends; Connect shows its progress.".into());
    }
    // Another app window or a command may be working on this lab.
    let lab = lablock::acquire(lab_id, &label)?;
    // A stop request left by an earlier run must not stop this one; a Stop
    // pressed from now on (also while it signs in) does.
    engine::stop::clear(lab_id);
    activitylog::write(lab_id, "operation", "", &format!("{label}: started (app {})", env!("CARGO_PKG_VERSION")));
    let op = Operation { lab_id: lab_id.into(), kind: kind.into(), label, started_at: chrono::Utc::now(), place: "here" };
    *slot = Some(op.clone());
    drop(slot);
    let _ = app.emit("operation", Some(op));
    Ok(BusyGuard { slot: &state.busy, app: app.clone(), _lab: lab })
}

pub(crate) fn engine_api(state: &AppState, lab_id: &str, write: bool) -> HttpApi {
    HttpApi::new(state.client.clone(), Arc::new(SessionTokens { session: state.session.clone(), lab_id: lab_id.into(), write }), lab_id)
}
