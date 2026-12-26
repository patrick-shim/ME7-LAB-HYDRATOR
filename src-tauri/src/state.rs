//! The app's state: the signed-in session, the lab profiles and journal on
//! this computer, the one lab operation running now, and the engine's access
//! to Microsoft for a lab.

use crate::{activitylog, profiles};
use crate::api::{ApiError, Audience, HttpApi, TokenSource, PAGE_PATIENCE};
use crate::auth::{AuthSession, RefreshError, Refreshed, Refresher, Resource};
use crate::engine::journal::Journal;
use crate::lablock::{LabWork, Work};
use crate::models::SessionInfo;
use crate::profiles::ProfileStore;
use async_trait::async_trait;
use serde::Serialize;
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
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
    renewals: Arc<Renewals>,
}

/// One renewal at a time for each resource. A page asks for many things at
/// once: the first call renews, and those that waited take its token, or its
/// refusal. The shared pointer also tells one sign-in from the next.
#[derive(Default)]
struct Renewals([Mutex<Option<(Instant, RefreshError)>>; Resource::ALL.len()]);

impl Renewals {
    fn of(&self, resource: Resource) -> &Mutex<Option<(Instant, RefreshError)>> {
        &self.0[Resource::ALL.iter().position(|r| *r == resource).unwrap_or_default()]
    }
}

impl ConnectedSession {
    pub(crate) fn new(lab_id: impl Into<String>, auth: AuthSession, info: SessionInfo, remember: bool) -> Self {
        ConnectedSession { lab_id: lab_id.into(), auth, info, remember, renewals: Arc::default() }
    }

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
    /// Ends the window's automatic check of a step that waits for you, while
    /// one is under way (it holds the lab).
    pub(crate) automatic_check: std::sync::Mutex<Option<CancellationToken>>,
    /// The one long lab operation running now (hydrate, cleanup, portal step).
    pub(crate) busy: std::sync::Mutex<Option<Operation>>,
}

/// A long lab operation, shown on every page until it ends.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Operation {
    pub(crate) lab_id: String,
    pub(crate) kind: Work,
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
                .user_agent(concat!("ME7LabHydrator/", env!("CARGO_PKG_VERSION")))
                .build()
                .map_err(|e| format!("The secure HTTP client could not start: {e}"))?,
            profiles: ProfileStore::new(&dir),
            journal: Journal::open(&dir.join("journal.db")).map_err(|e| {
                // Its own errors name the file and the way on.
                if !e.starts_with(crate::engine::journal::ERROR) {
                    return e;
                }
                format!("{e}. The lab journal is {}. Check that the folder can be written to and the disk is not full.", dir.join("journal.db").display())
            })?,
            automatic_check: Default::default(),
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

impl SessionTokens {
    fn resource(&self, audience: Audience) -> Resource {
        match (audience, self.write) {
            (Audience::Graph, true) => Resource::GraphWrite,
            (Audience::Graph, false) => Resource::Graph,
            (Audience::Arm, _) => Resource::Azure,
            (Audience::Foundry, _) => Resource::Foundry,
            (Audience::Easm, _) => Resource::Easm,
            (Audience::Perception, _) => Resource::Perception,
            (Audience::Exchange, _) => Resource::Exchange,
            (Audience::Compliance, _) => Resource::Compliance,
        }
    }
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

/// Why the session gave no access token.
pub(crate) enum NoToken {
    SignedOut,
    /// The session holds nothing to renew access with.
    CannotRenew(String),
    Refused(RefreshError),
}

impl NoToken {
    /// As a run reads it: a lost network keeps its mark ([`crate::auth::NETWORK_PREFIX`]).
    fn message(&self, resource: Resource) -> String {
        match self {
            NoToken::SignedOut => signed_out_message(),
            NoToken::CannotRenew(why) => why.clone(),
            NoToken::Refused(why) => why.message(resource),
        }
    }

    /// As a person reads it.
    pub(crate) fn user_message(&self, resource: Resource) -> String {
        match self {
            NoToken::Refused(why) => crate::auth::user_message(why, resource),
            _ => self.message(resource),
        }
    }

    /// Only signing in helps: nothing is said about the app's permissions.
    fn asks_to_sign_in(&self) -> bool {
        match self {
            NoToken::SignedOut | NoToken::CannotRenew(_) => true,
            NoToken::Refused(why) => why.asks_to_sign_in(),
        }
    }
}

/// The session's access token for `resource`, renewed when it ran out. The
/// lock is held only to read and to store: a renewal, with its new tries,
/// runs without it, so no page and no other call waits for it. It outlasts a
/// network that comes back after a sleep, as any other request does. Never
/// opens a browser sign-in. A sign-in that was replaced meanwhile gets nothing of
/// the old one.
pub(crate) async fn session_token(session: &Mutex<Option<ConnectedSession>>, lab_id: &str, resource: Resource) -> Result<String, NoToken> {
    token_or_renew(session, lab_id, resource, |refresher| async move { refresher.refresh(resource, lab_id, &crate::api::NETWORK_WAITS).await }).await
}

/// [`session_token`], with the call to Microsoft as `renew`.
async fn token_or_renew<F: Future<Output = Result<Refreshed, RefreshError>>>(session: &Mutex<Option<ConnectedSession>>, lab_id: &str, resource: Resource, renew: impl FnOnce(Refresher) -> F) -> Result<String, NoToken> {
    let asked = Instant::now();
    let renewals = {
        let guard = session.lock().await;
        let session = guard.as_ref().filter(|s| s.lab_id == lab_id).ok_or(NoToken::SignedOut)?;
        if let Some(value) = session.auth.cached(resource) {
            return Ok(value);
        }
        session.renewals.clone()
    };
    let mut last_refusal = renewals.of(resource).lock().await;
    if let Some((_, why)) = last_refusal.as_ref().filter(|(at, _)| *at >= asked) {
        return Err(NoToken::Refused(why.clone()));
    }
    let same = |s: &&ConnectedSession| s.lab_id == lab_id && Arc::ptr_eq(&s.renewals, &renewals);
    let refresher = {
        let guard = session.lock().await;
        let session = guard.as_ref().filter(same).ok_or(NoToken::SignedOut)?;
        // Another call may have renewed it while this one waited.
        if let Some(value) = session.auth.cached(resource) {
            return Ok(value);
        }
        session.auth.refresher().map_err(NoToken::CannotRenew)?
    };
    let refreshed = renew(refresher).await.map_err(|why| {
        *last_refusal = Some((Instant::now(), why.clone()));
        NoToken::Refused(why)
    })?;
    let mut guard = session.lock().await;
    let session = guard.as_mut().filter(|s| same(&&**s)).ok_or(NoToken::SignedOut)?;
    Ok(session.store(resource, refreshed))
}

#[async_trait]
impl TokenSource for SessionTokens {
    async fn token(&self, audience: Audience) -> Result<String, ApiError> {
        let resource = self.resource(audience);
        session_token(&self.session, &self.lab_id, resource).await.map_err(|why| {
            let message = why.message(resource);
            // The network, or a proxy's page in place of Microsoft's answer.
            if let Some(text) = message.strip_prefix(crate::auth::NETWORK_PREFIX) {
                let text = text.trim().to_owned();
                activitylog::note(&self.lab_id, "", &format!("Renewing access failed: {text}"));
                return ApiError::failed(format!("Microsoft could not be reached: {text}"));
            }
            if matches!(why, NoToken::Refused(_)) {
                activitylog::note(&self.lab_id, "", &format!("Access refused: {message}"));
            }
            if why.asks_to_sign_in() { ApiError::SignedOut(message.into()) } else { ApiError::Permission(message.into()) }
        })
    }

    async fn renew(&self, audience: Audience, refused: &str) -> Result<String, ApiError> {
        {
            let mut guard = self.session.lock().await;
            if let Some(session) = guard.as_mut().filter(|s| s.lab_id == self.lab_id) {
                for resource in Resource::ALL {
                    if resource_audience(resource) == Some(audience) {
                        session.auth.forget_refused(resource, refused);
                    }
                }
            }
        }
        self.token(audience).await
    }

    /// The sign-in answers silently when it can; else the next run opens
    /// the browser for it before it starts (`ensure_access`).
    async fn answer_challenge(&self, audience: Audience, refused: &str, claims: &str, again: bool) -> Result<String, ApiError> {
        let resource = self.resource(audience);
        if let Some(session) = self.session.lock().await.as_mut().filter(|s| s.lab_id == self.lab_id) {
            session.auth.challenge(resource, claims, again);
        }
        if again {
            return Err(ApiError::SignedOut(RefreshError::Refused(crate::auth::MORE_VERIFICATION.into()).message(resource).into()));
        }
        self.renew(audience, refused).await
    }
}

pub(crate) struct BusyGuard<'a> {
    slot: &'a std::sync::Mutex<Option<Operation>>,
    app: tauri::AppHandle,
    // Held across processes: the command line takes the same lock.
    _work: LabWork,
}

impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.slot.lock() {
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

/// The window's automatic check of a step that waits for you, while it is
/// under way. It only looks, so what the person starts ends it.
pub(crate) struct AutomaticCheck<'a> {
    slot: &'a std::sync::Mutex<Option<CancellationToken>>,
    pub(crate) ended: CancellationToken,
}

impl<'a> AutomaticCheck<'a> {
    pub(crate) fn start(state: &'a AppState) -> Self {
        let ended = CancellationToken::new();
        if let Ok(mut slot) = state.automatic_check.lock() {
            *slot = Some(ended.clone());
        }
        Self { slot: &state.automatic_check, ended }
    }
}

impl Drop for AutomaticCheck<'_> {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.slot.lock() {
            slot.take();
        }
    }
}

/// Before the lab is taken for something the person starts: an automatic
/// check under way stops and lets go of the lab (at once; two seconds at most).
pub(crate) async fn end_automatic_check(state: &AppState) {
    let under_way = || state.automatic_check.lock().ok().and_then(|slot| slot.clone());
    let started = std::time::Instant::now();
    while let Some(check) = under_way() {
        check.cancel();
        if started.elapsed() > Duration::from_secs(2) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Claims the single lab-operation slot and tells every page what runs.
pub(crate) async fn take_busy<'a>(state: &'a AppState, app: &tauri::AppHandle, lab_id: &str, kind: Work, label: String) -> Result<BusyGuard<'a>, String> {
    end_automatic_check(state).await;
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
    let work = LabWork::start(lab_id, kind, &label)?;
    let op = Operation { lab_id: lab_id.into(), kind, label, started_at: chrono::Utc::now(), place: "here" };
    *slot = Some(op.clone());
    drop(slot);
    let _ = app.emit("operation", Some(op));
    Ok(BusyGuard { slot: &state.busy, app: app.clone(), _work: work })
}

pub(crate) fn engine_api(state: &AppState, lab_id: &str, write: bool) -> HttpApi {
    HttpApi::new(state.client.clone(), Arc::new(SessionTokens { session: state.session.clone(), lab_id: lab_id.into(), write }), lab_id)
}

/// The same for a page of the window, which only reads: it never waits
/// longer than [`PAGE_PATIENCE`] in all.
pub(crate) fn page_api(state: &AppState, lab_id: &str) -> HttpApi {
    engine_api(state, lab_id, false).for_a_page(PAGE_PATIENCE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn signed_in() -> ConnectedSession {
        let info = SessionInfo { tenant_id: String::new(), tenant_name: String::new(), user_id: String::new(), display_name: String::new(), user_principal_name: String::new(), default_domain: String::new() };
        ConnectedSession::new("abc123", AuthSession::for_a_test("graph"), info, false)
    }

    /// Asks for an Azure token; Microsoft answers after a second.
    async fn ask(session: &Mutex<Option<ConnectedSession>>, asked: &AtomicUsize, answer: Result<&str, RefreshError>) -> Result<String, NoToken> {
        token_or_renew(session, "abc123", Resource::Azure, |_| async {
            asked.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_secs(1)).await;
            answer.map(Refreshed::for_a_test)
        })
        .await
    }

    #[tokio::test(start_paused = true)]
    async fn calls_that_need_the_same_access_renew_it_once() {
        let (session, asked) = (Mutex::new(Some(signed_in())), AtomicUsize::new(0));
        let all = futures_util::future::join_all((0..20).map(|_| ask(&session, &asked, Ok("azure")))).await;
        assert!(all.into_iter().all(|t| matches!(t.as_deref(), Ok("azure"))));
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        // A token another call has renewed meanwhile is not thrown away.
        session.lock().await.as_mut().unwrap().auth.forget_refused(Resource::Azure, "older");
        assert!(ask(&session, &asked, Ok("again")).await.is_ok_and(|t| t == "azure"));
        session.lock().await.as_mut().unwrap().auth.forget_refused(Resource::Azure, "azure");
        assert!(ask(&session, &asked, Ok("again")).await.is_ok_and(|t| t == "again"));
    }

    #[tokio::test(start_paused = true)]
    async fn a_refused_renewal_is_the_answer_for_all_that_waited_and_the_next_call_asks_again() {
        let (session, asked) = (Mutex::new(Some(signed_in())), AtomicUsize::new(0));
        let all = futures_util::future::join_all((0..20).map(|_| ask(&session, &asked, Err(RefreshError::Network)))).await;
        assert!(all.iter().all(|t| matches!(t, Err(NoToken::Refused(RefreshError::Network)))));
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        assert!(ask(&session, &asked, Ok("azure")).await.is_ok());
    }

    /// The run reads an ended sign-in apart from a permission the app lacks.
    #[tokio::test]
    async fn only_a_refusal_that_signing_in_fixes_says_the_sign_in_ended() {
        let refused = |reason: &str| NoToken::Refused(RefreshError::Refused(reason.into()));
        assert!(NoToken::SignedOut.asks_to_sign_in());
        assert!(refused(" Microsoft said: AADSTS700082: expired.").asks_to_sign_in());
        for other in [refused(" Microsoft said: AADSTS65001: no consent."), refused(" Microsoft said: AADSTS53003: blocked."), NoToken::Refused(RefreshError::Network)] {
            assert!(!other.asks_to_sign_in());
        }
        let tokens = SessionTokens { session: Arc::default(), lab_id: "abc123".into(), write: false };
        assert_eq!(tokens.token(Audience::Graph).await, Err(ApiError::SignedOut(signed_out_message().into())));
    }

    /// Azure asks for more than a fresh token carries: said as a sign-in, and
    /// kept so that the next run opens the browser before it starts. Reads go
    /// on with the token there is.
    #[tokio::test]
    async fn a_challenge_a_renewal_does_not_meet_waits_for_the_browser() {
        let mut signed_in = signed_in();
        signed_in.auth.store(Resource::Azure, Refreshed::for_a_test("azure"));
        let session: SharedSession = Arc::new(Mutex::new(Some(signed_in)));
        let tokens = SessionTokens { session: session.clone(), lab_id: "abc123".into(), write: true };
        let refused = tokens.answer_challenge(Audience::Arm, "azure", "{}", true).await.unwrap_err();
        assert!(matches!(&refused, ApiError::SignedOut(m) if m.contains("Microsoft asks you to sign in again for Azure") && m.contains("multifactor authentication")), "{refused}");
        assert!(!crate::engine::access_lost(&refused.to_string()), "only this step stops");
        assert_eq!(tokens.token(Audience::Arm).await.unwrap(), "azure");
        let mut guard = session.lock().await;
        let auth = &mut guard.as_mut().unwrap().auth;
        assert!(auth.needs_browser(Resource::Azure) && !auth.needs_browser(Resource::GraphWrite));
        auth.challenge_met(Resource::Azure);
        assert!(!auth.needs_browser(Resource::Azure));
    }

    #[tokio::test(start_paused = true)]
    async fn a_new_sign_in_gets_nothing_of_the_one_it_replaced() {
        let (session, asked) = (Mutex::new(Some(signed_in())), AtomicUsize::new(0));
        let replace = async {
            tokio::time::sleep(Duration::from_millis(500)).await;
            *session.lock().await = Some(signed_in());
        };
        let (old, ()) = tokio::join!(ask(&session, &asked, Ok("of the old account")), replace);
        assert!(matches!(old, Err(NoToken::SignedOut)));
        assert_eq!(session.lock().await.as_ref().unwrap().auth.cached(Resource::Azure), None);
    }
}
