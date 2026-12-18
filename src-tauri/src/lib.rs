mod api;
mod auth;
mod bootstrap;
mod browser;
pub mod cli;
mod computer;
mod portal;
pub mod engine;
pub mod models;
pub(crate) mod profiles;
pub mod activitylog;
pub mod control;
mod diagnostics;
mod lablock;
mod tenantlab;
mod tenantsetup;
mod prereqs;
mod purview;
mod readiness;
mod secretclip;
mod timezone;
mod updater;

use api::{Api, ApiError, Audience, HttpApi, Method, TokenSource, GRAPH};
use async_trait::async_trait;
use auth::{AuthConfig, AuthSession, Resource};
use engine::journal::{Entry, Journal, StepRecord};
use engine::{DehydrateReport, LabContext, LabOptions, PlannedStep, StepInfo, StepUpdate};
use models::{ScanReport, SessionInfo, SubscriptionList};
use profiles::{LabProfile, ProfileStore};
use serde::Serialize;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tauri::{Emitter, Manager, State};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
use url::Url;

pub(crate) struct ConnectedSession {
    pub(crate) lab_id: String,
    pub(crate) auth: AuthSession,
    pub(crate) info: SessionInfo,
}

type SharedSession = Arc<Mutex<Option<ConnectedSession>>>;

pub(crate) struct AppState {
    pub(crate) session: SharedSession,
    auth_cancel: Mutex<Option<CancellationToken>>,
    /// Browser sign-ins an operation waits for now, at most one per resource.
    access_open: std::sync::Mutex<Vec<(Resource, CancellationToken)>>,
    /// Cancels a tenant setup while it waits for the browser sign-in.
    setup_cancel: Mutex<Option<CancellationToken>>,
    generation: AtomicU64,
    pub(crate) client: reqwest::Client,
    pub(crate) profiles: ProfileStore,
    pub(crate) journal: Journal,
    /// The one long lab operation running now (hydrate, cleanup, portal step).
    busy: std::sync::Mutex<Option<Operation>>,
}

/// A long lab operation, shown on every page until it ends.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Operation {
    lab_id: String,
    kind: String,
    label: String,
    started_at: chrono::DateTime<chrono::Utc>,
    /// "here" (this window) or "elsewhere" (another app window or the command line).
    #[serde(rename = "where")]
    place: &'static str,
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

    fn ensure_current(&self, generation: u64) -> Result<(), String> {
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
        Resource::Exchange => Audience::Exchange,
        Resource::Compliance => Audience::Compliance,
    })
}

#[async_trait]
impl TokenSource for SessionTokens {
    async fn token(&self, audience: Audience) -> Result<String, ApiError> {
        let resource = match (audience, self.write) {
            (Audience::Graph, true) => Resource::GraphWrite,
            (Audience::Graph, false) => Resource::Graph,
            (Audience::Arm, _) => Resource::Azure,
            (Audience::Foundry, _) => Resource::Foundry,
            (Audience::Exchange, _) => Resource::Exchange,
            (Audience::Compliance, _) => Resource::Compliance,
        };
        let signed_out = || ApiError::Permission("You were signed out. Sign in on Connect, then run it again.".into());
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
        Ok(session.auth.store(resource, refreshed))
    }

    async fn renew(&self, audience: Audience) -> Result<String, ApiError> {
        {
            let mut guard = self.session.lock().await;
            if let Some(session) = guard.as_mut().filter(|s| s.lab_id == self.lab_id) {
                for resource in [Resource::Graph, Resource::GraphWrite, Resource::Azure, Resource::Foundry, Resource::Exchange, Resource::Compliance] {
                    if resource_audience(resource) == Some(audience) {
                        session.auth.forget(resource);
                    }
                }
            }
        }
        self.token(audience).await
    }
}

struct BusyGuard<'a> {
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

fn running_operation(state: &AppState) -> Option<Operation> {
    state.busy.lock().ok().and_then(|slot| slot.clone())
}

/// Refuses actions that would pull the session or the lab out from under a running operation.
fn ensure_idle(state: &AppState) -> Result<(), String> {
    match running_operation(state) {
        Some(running) => Err(format!("{} is still running. Wait for it to finish, then try again.", running.label)),
        None => Ok(()),
    }
}

/// Claims the single lab-operation slot and tells every page what runs.
fn take_busy<'a>(state: &'a AppState, app: &tauri::AppHandle, lab_id: &str, kind: &str, label: String) -> Result<BusyGuard<'a>, String> {
    let mut slot = state.busy.lock().map_err(|_| "The app's operation lock is broken. Restart the app.".to_string())?;
    if let Some(running) = slot.as_ref() {
        let minutes = (chrono::Utc::now() - running.started_at).num_minutes();
        return Err(format!("{} is still running ({} min so far). It continues on its own; this page shows its progress.", running.label, minutes));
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

/// Leftovers: what carries this lab's name or tag but is not in its record.
/// Lists them; removes them only when `remove` is true.
#[tauri::command]
async fn sweep_lab(lab_id: String, remove: bool, confirmed: Option<bool>, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<Value, String> {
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
    activitylog::write(&lab_id, "sweep", "", &format!("Removed {}; left {}", report.removed.len(), report.left.len()));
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
async fn find_other_labs(lab_id: String, state: State<'_, AppState>) -> Result<tenantlab::OtherLabs, String> {
    let lab = lab_context(&state, &lab_id).await?;
    let api = engine_api(&state, &lab_id, false);
    Ok(tenantlab::others(&api, &lab_id, &lab.default_domain).await)
}

/// Removes what carries another lab's marker, the way Find leftovers does
/// for this lab. Never implied: the window asks, the command line needs --yes.
#[tauri::command]
async fn remove_other_lab(lab_id: String, other_lab_id: String, confirmed: Option<bool>, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<DehydrateReport, String> {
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
        // goes as in Dehydrate (with what the record misses). Its tenant-wide
        // settings stay, and the labs saved here keep what they share.
        notify(format!("Lab {other} was forgotten on this computer, which kept its record: removing what that record lists, as Dehydrate does. Its tenant-wide settings stay as they are."));
        let keep: Vec<String> = engine::tenant_wide_items(journal, other, &engine::steps::catalog())?.into_iter().map(|i| i.step_id).collect();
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
    for (label, reason) in swept.left {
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

/// Writes a diagnostics zip (this computer's logs, and a lab's step states,
/// activity log and settings when one is given; no tokens) and returns
/// where it went. An empty lab ID saves this computer's logs only.
#[tauri::command]
fn save_diagnostics(lab_id: String, state: State<'_, AppState>) -> Result<String, String> {
    diagnostics::save(&state.journal, &state.profiles, &lab_id, None).map(|p| p.display().to_string())
}

/// The lab operation running now, if any; pages call this when they open.
#[tauri::command]
fn current_operation(state: State<'_, AppState>) -> Option<Operation> {
    running_operation(&state).or_else(operation_elsewhere)
}

/// A run another process holds (another app window, the command line), so
/// the window shows it as running rather than interrupted. Reads lock files
/// only: cheap enough for the window's 5-second poll.
fn operation_elsewhere() -> Option<Operation> {
    lablock::held_elsewhere().into_iter().next().map(|(lab_id, held)| Operation {
        lab_id,
        kind: held.kind,
        label: format!("{} in another app window or on the command line", held.label),
        started_at: chrono::DateTime::parse_from_rfc3339(&held.started_at).map(|t| t.with_timezone(&chrono::Utc)).unwrap_or_else(|_| chrono::Utc::now()),
        place: "elsewhere",
    })
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ActiveSession {
    lab_id: String,
    info: SessionInfo,
}

#[tauri::command]
async fn get_session(state: State<'_, AppState>) -> Result<Option<ActiveSession>, String> {
    Ok(state
        .session
        .lock()
        .await
        .as_ref()
        .map(|s| ActiveSession { lab_id: s.lab_id.clone(), info: s.info.clone() }))
}

// ------------------------------------------------------------ labs & setup

#[tauri::command]
fn list_labs(state: State<'_, AppState>) -> Result<Vec<LabProfile>, String> {
    state.profiles.load()
}

/// Start (or reopen) the lab for a tenant the user typed.
#[tauri::command]
fn start_lab(tenant: String, state: State<'_, AppState>) -> Result<LabProfile, String> {
    let checked = AuthConfig { tenant: tenant.clone(), client_id: "12345678-1234-4321-9876-123456789abc".into() }.validate()?;
    let profile = state.profiles.for_tenant(&checked.tenant)?;
    state.profiles.upsert(profile)
}

/// Forgets a lab on this computer: its saved settings and any remembered
/// sign-in. Nothing in the tenant changes. Refused only while the lab runs.
#[tauri::command]
async fn forget_lab(lab_id: String, state: State<'_, AppState>) -> Result<String, String> {
    if let Some(running) = running_operation(&state).filter(|op| op.lab_id == lab_id) {
        return Err(format!("{} is still running. Stop it or wait for it to finish, then forget the lab.", running.label));
    }
    let _lock = lablock::acquire(&lab_id, &format!("Forgetting lab {lab_id} on this computer"))?;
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
    let _ = cli::forget_refresh(lab_id);
    {
        let mut session = state.session.lock().await;
        if session.as_ref().is_some_and(|s| s.lab_id == lab_id) {
            state.generation.fetch_add(1, Ordering::SeqCst);
            *session = None;
        }
    }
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

#[tauri::command]
async fn setup_tenant(lab_id: String, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<LabProfile, String> {
    let profile = state.profiles.get(&lab_id)?;
    let scopes: Vec<&str> = auth::GRAPH_SCOPES.iter().chain(auth::GRAPH_WRITE_SCOPES.iter()).copied().collect();
    let cancel = CancellationToken::new();
    if let Some(previous) = state.setup_cancel.lock().await.replace(cancel.clone()) {
        previous.cancel();
    }
    let result = bootstrap::run(&profile.tenant, &scopes, None, Some(&profile.client_id), &cancel, |step| {
        // Past the sign-in nothing listens for Cancel: say so instead of ignoring it.
        if step == bootstrap::SIGNED_IN {
            if let Ok(mut slot) = state.setup_cancel.try_lock() {
                slot.take();
            }
        }
        let _ = app.emit("setup-progress", step);
    })
    .await;
    state.setup_cancel.lock().await.take();
    let result = result?;
    // As after a sign-in: the lab as it is saved now, not as it was before the wait.
    state.profiles.update(&lab_id, |profile| {
        profile.client_id = result.app_id;
        if !result.tenant_id.is_empty() {
            profile.tenant_id = result.tenant_id;
        }
        if !result.tenant_name.is_empty() {
            profile.tenant_name = result.tenant_name;
        }
    })
}

/// Copies a Temporary Access Pass and clears it from the clipboard after a
/// minute, even while the window is in the background.
#[tauri::command]
fn copy_secret(value: String) -> Result<(), String> {
    secretclip::copy_then_clear(value)
}

/// Optional, user-supplied client ID for tenants that already have a registration.
#[tauri::command]
fn set_client_id(lab_id: String, client_id: String, state: State<'_, AppState>) -> Result<LabProfile, String> {
    ensure_idle(&state)?;
    let mut profile = state.profiles.get(&lab_id)?;
    let checked = AuthConfig { tenant: profile.tenant.clone(), client_id }.validate()?;
    profile.client_id = checked.client_id;
    state.profiles.upsert(profile)
}

// ------------------------------------------------------------ sign-in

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
    let api = engine_api(state, lab_id, false);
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
    // Where the lab's Azure resources are: recorded with the lab, else found by their tag.
    let subscription = if owner.subscription_id.is_empty() {
        tenantlab::subscription_of(&api, &tenant_lab).await.unwrap_or_default()
    } else {
        (owner.subscription_id.clone(), owner.subscription_name.clone())
    };
    for entry in &open {
        state.journal.transfer(entry.id, &tenant_lab)?;
    }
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
async fn sign_in(lab_id: String, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<SignedIn, String> {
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
    let result: Result<(SessionInfo, Option<String>), String> = async {
        let mut authenticated = auth::sign_in(config, cancel.clone(), |url| {
            browser::open(url)
        })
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
        *session = Some(ConnectedSession { lab_id: lab_id.clone(), auth: authenticated, info: info.clone() });
        Ok((info, warning))
    }
    .await;
    if state.generation.load(Ordering::SeqCst) == generation {
        state.auth_cancel.lock().await.take();
    }
    let (info, role_warning) = result?;
    // The sign-in can take minutes: change the lab as it is saved now, so a
    // Lab options change made meanwhile (on the command line) is kept.
    state.profiles.update(&lab_id, |profile| {
        profile.tenant_id = info.tenant_id.clone();
        profile.tenant_name = info.tenant_name.clone();
        profile.default_domain = info.default_domain.clone();
    })?;
    let notice = continue_tenant_lab(&state, &lab_id).await?;
    let now = notice.as_ref().filter(|n| n.continued).map_or(lab_id, |n| n.tenant_lab.clone());
    if let Some(notice) = &notice {
        let _ = app.emit("lab-continued", notice);
    }
    Ok(SignedIn { lab_id: now, info, notice, role_warning })
}

/// Cancel on Connect while tenant setup waits for the browser sign-in.
#[tauri::command]
async fn cancel_setup(state: State<'_, AppState>) -> Result<(), String> {
    match state.setup_cancel.lock().await.take() {
        Some(cancel) => {
            cancel.cancel();
            Ok(())
        }
        None => Err("The sign-in has finished: the setup is changing the tenant now and finishes by itself.".into()),
    }
}

#[tauri::command]
async fn cancel_sign_in(state: State<'_, AppState>) -> Result<(), String> {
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
fn stop_operation(lab_id: String) -> Result<String, String> {
    if lablock::holder(&lab_id).is_none() {
        return Err(format!("Nothing is running on lab {lab_id}."));
    }
    engine::stop::request(&lab_id)?;
    activitylog::write(&lab_id, "decision", "", "Stop asked for; the run stops after the change under way.");
    Ok("Stopping after the change under way. Continue hydrating picks up from there.".into())
}

#[tauri::command]
async fn sign_out(app: tauri::AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    ensure_idle(&state)?;
    portal::close(&app);
    // Signing out forgets a sign-in remembered for the command line too
    // (cli sign-in --remember), so nothing of it stays on this PC.
    let lab = state.session.lock().await.as_ref().map(|s| s.lab_id.clone());
    if let Some(lab) = lab {
        cli::forget_refresh(&lab)?;
        activitylog::write(&lab, "note", "", "Signed out; the remembered sign-in on this PC is forgotten.");
    }
    cancel_sign_in(state).await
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
/// versions, each with what it is for. Read from a Graph write token got
/// silently (never a browser sign-in); empty when it cannot tell.
pub(crate) async fn lab_app_gaps(state: &AppState) -> Vec<String> {
    let mut guard = state.session.lock().await;
    let Some(session) = guard.as_mut() else { return vec![] };
    let token = match session.auth.cached(Resource::GraphWrite) {
        Some(token) => token,
        None => match session.auth.refresher() {
            Ok(refresher) => match refresher.refresh(Resource::GraphWrite, &session.lab_id).await {
                Ok(refreshed) => session.auth.store(Resource::GraphWrite, refreshed),
                Err(_) => return vec![],
            },
            Err(_) => return vec![],
        },
    };
    let wanted: Vec<&'static str> = auth::LATER_WRITE_SCOPES.iter().map(|(scope, _)| *scope).collect();
    auth::missing_scopes(&token, &wanted)
        .into_iter()
        .map(|scope| {
            let why = auth::LATER_WRITE_SCOPES.iter().find(|(s, _)| *s == scope).map(|(_, why)| *why).unwrap_or_default();
            format!("The lab app in this tenant lacks {scope}: {why}. On Connect, choose Set up this tenant again as a Global Administrator, then choose Sign in again there.")
        })
        .collect()
}

#[tauri::command]
async fn lab_app_permission_gaps(lab_id: String, state: State<'_, AppState>) -> Result<Vec<String>, String> {
    if signed_in(&state, &lab_id).await.is_err() {
        return Ok(vec![]);
    }
    Ok(lab_app_gaps(&state).await)
}

/// Before an operation you started in the window: access to what it uses,
/// with a browser sign-in where Microsoft asks for one (extra verification for
/// Azure, a sign-in ended by policy, a write permission added later). A run
/// itself never opens a sign-in (see `SessionTokens`).
async fn ensure_write_access(state: &AppState, app: &tauri::AppHandle, lab_id: &str, purpose: Purpose) -> Result<(), String> {
    let notify = |message: &str| {
        activitylog::note(lab_id, "", message);
        let _ = app.emit("lab-activity", json!({ "labId": lab_id, "stepId": "", "message": message }));
    };
    let shown = |open: Option<&str>| {
        let _ = app.emit("access-sign-in", json!({ "labId": lab_id, "name": open }));
    };
    let (resources, again): (&[Resource], &str) = match purpose {
        // Graph write access is needed for every run; the others are tried so
        // their verification happens now, not as a failed step later.
        Purpose::Hydrate => (&[Resource::GraphWrite, Resource::Azure, Resource::Foundry, Resource::Exchange], "Continue hydrating picks up from here: choose it and sign in when the browser opens."),
        Purpose::Dehydrate => (&[Resource::GraphWrite, Resource::Azure, Resource::Foundry], "Choose Dehydrate lab again and sign in when the browser opens."),
        // Save cost and Other labs also remove the lab's Foundry agent.
        Purpose::SaveCost => (&[Resource::GraphWrite, Resource::Azure, Resource::Foundry], "Choose Save cost again and sign in when the browser opens."),
        Purpose::Leftovers => (&[Resource::GraphWrite, Resource::Azure], "Choose Remove leftovers again and sign in when the browser opens."),
        Purpose::OtherLab => (&[Resource::GraphWrite, Resource::Azure, Resource::Foundry], "Choose to remove that lab's objects again and sign in when the browser opens."),
    };
    let ask = Ask { browser: true, run: true, strict: purpose == Purpose::Hydrate, again, cancel: "choose Cancel sign-in at the top of the window to stop waiting.", shown: &shown };
    for &resource in resources {
        ensure_access(state, lab_id, resource, &notify, &ask).await?;
    }
    Ok(())
}

/// What an operation needs access for, and so which sign-ins it asks for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Purpose {
    Hydrate,
    Dehydrate,
    SaveCost,
    Leftovers,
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
    /// Told when a browser sign-in opens (its resource) and when it ends (None).
    pub(crate) shown: &'a (dyn Fn(Option<&str>) + Sync),
}

/// One resource's access token, renewed silently and, when only a browser
/// sign-in can fix a refusal, through one. The session lock is held only to
/// read and to store: the sign-in runs without it, and Cancel sign-in, Stop,
/// Cancel on Connect or signing out end it. A refusal a sign-in cannot fix
/// is an error for Graph write access and a note for the rest (the steps
/// that need it say what to do).
pub(crate) async fn ensure_access(state: &AppState, lab_id: &str, resource: Resource, notify: &(dyn Fn(&str) + Sync), ask: &Ask<'_>) -> Result<(), String> {
    let generation = state.generation.load(Ordering::SeqCst);
    let (refresher, browser) = {
        let guard = state.session.lock().await;
        let session = guard.as_ref().filter(|s| s.lab_id == lab_id).ok_or("Sign in to this lab's tenant first.")?;
        if session.auth.cached(resource).is_some() {
            return Ok(());
        }
        (session.auth.refresher()?, session.auth.browser_sign_in(resource))
    };
    let name = auth::resource_name(resource);
    let refreshed = match refresher.refresh(resource, lab_id).await {
        Ok(refreshed) => refreshed,
        Err(auth::RefreshError::Refused(reason)) if auth::browser_can_fix(resource, &reason) && !ask.browser => {
            return Err(format!("{name} asks for a browser sign-in (extra verification, or the sign-in ended).{reason} {}", ask.again));
        }
        Err(auth::RefreshError::Refused(reason)) if auth::browser_can_fix(resource, &reason) => {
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
            (ask.shown)(Some(name));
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
            (ask.shown)(None);
            match result {
                Ok(refreshed) => refreshed,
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
        Err(e) if resource == Resource::GraphWrite => return Err(auth::user_message(&e, resource)),
        Err(e) => {
            // The steps that use it report it, with what to do.
            activitylog::note(lab_id, "", &format!("{name} access is not available yet: {}", auth::user_message(&e, resource)));
            return Ok(());
        }
    };
    state.ensure_current(generation)?;
    let mut guard = state.session.lock().await;
    let session = guard.as_mut().filter(|s| s.lab_id == lab_id).ok_or("You were signed out. Sign in on Connect, then run it again.")?;
    session.auth.store(resource, refreshed);
    Ok(())
}

/// Cancel sign-in: ends the browser sign-in an operation waits for. The
/// session stays; the operation stops before it changed anything.
#[tauri::command]
async fn cancel_access_sign_in(state: State<'_, AppState>) -> Result<(), String> {
    let open: Vec<CancellationToken> = state.access_open.lock().map(|o| o.iter().map(|(_, c)| c.clone()).collect()).unwrap_or_default();
    if open.is_empty() {
        return Err("No browser sign-in is open: the run has gone on, or it already stopped.".into());
    }
    for cancel in open {
        cancel.cancel();
    }
    Ok(())
}

pub(crate) fn engine_api(state: &AppState, lab_id: &str, write: bool) -> HttpApi {
    HttpApi::new(state.client.clone(), Arc::new(SessionTokens { session: state.session.clone(), lab_id: lab_id.into(), write }), lab_id)
}

// ------------------------------------------------------------ subscription & options

#[tauri::command]
async fn list_subscriptions(interactive: Option<bool>, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<SubscriptionList, String> {
    let generation = state.generation.load(Ordering::SeqCst);
    // Azure may ask for extra verification the Graph sign-in did not. The
    // browser opens for it only when you chose Refresh; opening Connect
    // says so instead of opening a browser by itself.
    let lab_id = state.session.lock().await.as_ref().map(|s| s.lab_id.clone()).ok_or("Sign in before listing subscriptions.")?;
    let notify = |message: &str| {
        activitylog::note(&lab_id, "", message);
        let _ = app.emit("lab-activity", json!({ "labId": lab_id, "stepId": "", "message": message }));
    };
    let shown = |open: Option<&str>| {
        let _ = app.emit("access-sign-in", json!({ "labId": lab_id, "name": open }));
    };
    let ask = Ask {
        browser: interactive.unwrap_or(false),
        run: false,
        strict: true,
        again: "Choose Refresh beside the subscription list and sign in when the browser opens.",
        cancel: "choose Cancel sign-in at the top of the window to stop waiting.",
        shown: &shown,
    };
    if let Err(error) = ensure_access(&state, &lab_id, Resource::Azure, &notify, &ask).await {
        state.ensure_current(generation)?;
        return Ok(SubscriptionList { subscriptions: vec![], warning: Some(error) });
    }
    let (token, tenant_id) = {
        let mut guard = state.session.lock().await;
        let session = guard.as_mut().ok_or("Sign in before listing subscriptions.")?;
        (session.auth.access_token(Resource::Azure).await, session.info.tenant_id.clone())
    };
    let result = match token {
        Ok(token) => match readiness::list_subscriptions(&state.client, &token).await {
            Ok(subscriptions) => {
                let subscriptions: Vec<_> = subscriptions.into_iter().filter(|s| s.tenant_id.eq_ignore_ascii_case(&tenant_id)).collect();
                // Azure lists only subscriptions where the account holds a role.
                let warning = subscriptions.is_empty().then(|| {
                    NO_SUBSCRIPTION.to_owned()
                });
                SubscriptionList { subscriptions, warning }
            }
            Err(error) => SubscriptionList { subscriptions: vec![], warning: Some(error) },
        },
        Err(error) => SubscriptionList { subscriptions: vec![], warning: Some(error) },
    };
    state.ensure_current(generation)?;
    Ok(result)
}

#[tauri::command]
async fn select_subscription(lab_id: String, subscription_id: String, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<LabProfile, String> {
    ensure_idle(&state)?;
    let info = signed_in(&state, &lab_id).await?;
    uuid::Uuid::parse_str(&subscription_id).map_err(|_| "Select a valid Azure subscription.")?;
    let list = list_subscriptions(Some(false), app, state.clone()).await?;
    // Azure could not be read (a sign-in it asks for): say that, not "not enabled".
    if let (true, Some(warning)) = (list.subscriptions.is_empty(), list.warning.as_ref()) {
        return Err(warning.clone());
    }
    let subscription = list
        .subscriptions
        .into_iter()
        .find(|s| s.id.eq_ignore_ascii_case(&subscription_id) && s.state.eq_ignore_ascii_case("Enabled"))
        .ok_or("That subscription is not an enabled subscription in the signed-in tenant.")?;
    let mut profile = state.profiles.get(&lab_id)?;
    if let Some(why) = engine::subscription_switch_blocker(&state.journal, &lab_id, &profile.subscription_id, &subscription.id)? {
        return Err(why);
    }
    profile.subscription_id = subscription.id;
    profile.subscription_name = subscription.display_name;
    profile.tenant_id = info.tenant_id;
    state.profiles.upsert(profile)
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LicenseSku {
    pub(crate) sku_id: String,
    pub(crate) sku_part_number: String,
    pub(crate) available: i64,
    pub(crate) recommended: bool,
}

#[tauri::command]
async fn list_license_skus(lab_id: String, state: State<'_, AppState>) -> Result<Vec<LicenseSku>, String> {
    license_skus(&state, &lab_id).await
}

/// How well a license covers the lab: E7 first, then an E5 suite, then an
/// Agent 365 add-on (which alone turns on no Defender, Intune or Purview).
fn license_rank(part: &str, has_agent_365: bool) -> u8 {
    let part = part.to_ascii_uppercase();
    if part.contains("E7") {
        0
    } else if part.contains("E5") && !part.contains("SECURITY") && !part.contains("COMPLIANCE") {
        1
    } else if has_agent_365 {
        2
    } else {
        3
    }
}

/// The tenant's enabled licenses, best for the lab first (E7, then E5, then
/// an Agent 365 add-on), then by free seats. Only the best kind the tenant
/// has is recommended. The window's license list and `cli licenses` show it.
pub(crate) async fn license_skus(state: &AppState, lab_id: &str) -> Result<Vec<LicenseSku>, String> {
    signed_in(state, lab_id).await?;
    let api = engine_api(state, lab_id, false);
    let skus = api.list(&format!("{GRAPH}/v1.0/subscribedSkus?$select=skuId,skuPartNumber,prepaidUnits,consumedUnits,capabilityStatus,servicePlans")).await?;
    let mut ranked: Vec<(u8, LicenseSku)> = skus
        .iter()
        .filter(|s| s.get("capabilityStatus").and_then(Value::as_str) == Some("Enabled"))
        .map(|s| {
            let part = s.get("skuPartNumber").and_then(Value::as_str).unwrap_or_default().to_owned();
            let enabled = s.pointer("/prepaidUnits/enabled").and_then(Value::as_i64).unwrap_or(0);
            let consumed = s.get("consumedUnits").and_then(Value::as_i64).unwrap_or(0);
            let has_agent_365 = s
                .get("servicePlans")
                .and_then(Value::as_array)
                .is_some_and(|plans| plans.iter().any(|p| p.get("servicePlanName").and_then(Value::as_str) == Some("AGENT_365")));
            let rank = license_rank(&part, has_agent_365);
            (rank, LicenseSku { sku_id: s.get("skuId").and_then(Value::as_str).unwrap_or_default().to_owned(), recommended: false, sku_part_number: part, available: (enabled - consumed).max(0) })
        })
        .collect();
    ranked.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.available.cmp(&a.1.available)));
    let best = ranked.first().map(|(rank, _)| *rank).filter(|rank| *rank < 3);
    Ok(ranked.into_iter().map(|(rank, mut sku)| {
        sku.recommended = Some(rank) == best;
        sku
    }).collect())
}

/// The lab's license plan: free seats of the chosen license, the lab users
/// that still need one, and, when they are short, the sample users who could
/// lend theirs. Read before anything is borrowed: Lab options and the
/// Licenses step show it, and nothing is borrowed until you confirm who.
/// `options` are the window's unsaved options; without them, the saved ones.
/// Connect's advice when no subscription in the tenant gives your account a role.
const NO_SUBSCRIPTION: &str = "No Azure subscription in this tenant gives your account access. The lab's VM, logs and AI resources need one where you are Owner. If the tenant has one you cannot see, a Global Administrator can allow themselves in: Azure portal > Microsoft Entra ID > Manage > Properties > Access management for Azure resources > Yes > Save. Otherwise start one while signed in as this tenant's admin (Azure portal > Subscriptions > Add), or move one you own into this tenant (signed in with that subscription's account: Azure portal > Subscriptions > the subscription > Change directory; the move removes its role assignments). Then choose Refresh; if it still does not show, choose Sign in again.";

#[tauri::command]
async fn license_plan(lab_id: String, options: Option<LabOptions>, state: State<'_, AppState>) -> Result<engine::licenses::LicensePlan, String> {
    license_plan_for(&state, &lab_id, options).await
}

pub(crate) async fn license_plan_for(state: &AppState, lab_id: &str, options: Option<LabOptions>) -> Result<engine::licenses::LicensePlan, String> {
    let info = signed_in(state, lab_id).await?;
    let profile = state.profiles.get(lab_id)?;
    let options = options.or(profile.options).ok_or("Choose the lab options first.")?;
    if info.default_domain.is_empty() {
        return Err("Could not read the tenant's default domain. Sign in again.".into());
    }
    let lab = LabContext {
        lab_id: profile.lab_id,
        tenant_id: info.tenant_id,
        default_domain: info.default_domain,
        operator_id: info.user_id,
        operator_upn: info.user_principal_name,
        subscription_id: profile.subscription_id,
        options,
        other_labs: vec![],
    };
    let api = engine_api(state, lab_id, false);
    let ctx = engine::StepCtx { lab: &lab, api: &api, journal: &state.journal, step_id: "licenses" };
    engine::licenses::plan(&ctx).await
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PersonaInfo {
    alias: String,
    display_name: String,
    purpose: String,
    directory_roles: Vec<String>,
}

#[tauri::command]
fn persona_catalog() -> Vec<PersonaInfo> {
    engine::steps::PERSONAS
        .iter()
        .map(|p| PersonaInfo {
            alias: p.alias.into(),
            display_name: p.display_name.into(),
            purpose: p.purpose.into(),
            directory_roles: p.directory_roles.iter().map(|r| (*r).into()).collect(),
        })
        .collect()
}

/// The options a new lab starts with: the defaults, with the shutdown in
/// this computer's time zone. `browser_zone` is the IANA zone the window
/// reports; Windows' own zone is used when the list has no match for it.
/// Empty when neither is known, so the user picks one before saving.
pub(crate) fn new_lab_options(browser_zone: Option<&str>) -> LabOptions {
    let zone = browser_zone.and_then(timezone::from_iana).map(str::to_owned).or_else(timezone::local).unwrap_or_default();
    LabOptions { time_zone: zone, ..initial_options() }
}

#[tauri::command]
fn default_options(browser_zone: Option<String>) -> LabOptions {
    new_lab_options(browser_zone.as_deref())
}

#[tauri::command]
fn time_zones() -> Vec<timezone::TimeZone> {
    timezone::list()
}

pub(crate) fn initial_options() -> LabOptions {
    LabOptions {
        region: "eastus2".into(),
        vm_size: "Standard_D4s_v5".into(),
        license_sku_id: String::new(),
        personas: engine::steps::PERSONAS.iter().map(|p| p.alias.to_owned()).collect(),
        shutdown_time: "1900".into(),
        // Replaced by the computer's own zone for a new lab (new_lab_options).
        time_zone: "UTC".into(),
        budget_usd: 300,
        include_vm: true,
        // New labs get the desktop that runs every ME7 feature, the GSA client included.
        single_session: true,
        mcp_gateway: false,
        // New labs give Defender AI agents to discover without a manual install.
        vm_agents: true,
        juice_shop: false,
        juice_domain: String::new(),
        juice_host: String::new(),
        juice_token: String::new(),
        license_lenders: vec![],
        agent_org_share: false,
        perception_scenarios: false,
    }
}

pub(crate) fn validate_options(options: &LabOptions) -> Result<(), String> {
    let region_ok = !options.region.is_empty() && options.region.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    if !region_ok {
        return Err("Pick an Azure region such as eastus2.".into());
    }
    if !options.vm_size.starts_with("Standard_") || !options.vm_size.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err("Pick a VM size such as Standard_D4s_v5.".into());
    }
    if !options.license_sku_id.is_empty() {
        uuid::Uuid::parse_str(&options.license_sku_id).map_err(|_| "Pick a license from the list.")?;
    }
    let clock = options.shutdown_time.as_bytes();
    let shutdown_ok = clock.len() == 4 && clock.iter().all(u8::is_ascii_digit) && &options.shutdown_time[..2] < "24" && clock[2] < b'6';
    if !shutdown_ok {
        return Err("Shutdown time must be HHMM, for example 1900.".into());
    }
    // The zone only schedules the VM's shutdown.
    if options.include_vm && options.time_zone.trim().is_empty() {
        return Err("Choose a time zone for the shutdown schedule.".into());
    }
    if !options.time_zone.is_empty() && !timezone::plausible(&options.time_zone) {
        return Err(format!("{} is not a Windows time zone ID such as Pacific Standard Time.", options.time_zone));
    }
    if options.personas.is_empty() {
        return Err("Pick at least one persona.".into());
    }
    if options.personas.iter().any(|a| !engine::steps::PERSONAS.iter().any(|p| p.alias == a)) {
        return Err("Unknown persona selected.".into());
    }
    if !(10..=5000).contains(&options.budget_usd) {
        return Err("Budget must be between 10 and 5000 US dollars.".into());
    }
    engine::juice::check_options(options)
}

#[tauri::command]
fn save_options(lab_id: String, options: LabOptions, state: State<'_, AppState>) -> Result<LabProfile, String> {
    ensure_idle(&state)?;
    validate_options(&options)?;
    let mut profile = state.profiles.get(&lab_id)?;
    profile.options = Some(options);
    state.profiles.upsert(profile)
}

// ------------------------------------------------------------ readiness (M1)

#[tauri::command]
async fn scan_readiness(subscription_id: Option<String>, state: State<'_, AppState>) -> Result<ScanReport, String> {
    if let Some(id) = subscription_id.as_ref() {
        uuid::Uuid::parse_str(id).map_err(|_| "Select a valid Azure subscription ID.")?;
    }
    let generation = state.generation.load(Ordering::SeqCst);
    let (graph_token, arm_token, info) = {
        let mut guard = state.session.lock().await;
        let session = guard.as_mut().ok_or("Sign in before running a scan.")?;
        let graph = session.auth.access_token(Resource::Graph).await?;
        let azure = session.auth.access_token(Resource::Azure).await;
        (graph, azure, session.info.clone())
    };
    if let (Some(id), Ok(token)) = (subscription_id.as_deref(), arm_token.as_ref()) {
        let subscriptions = readiness::list_subscriptions(&state.client, token).await?;
        if !subscriptions.iter().any(|s| s.id.eq_ignore_ascii_case(id) && s.tenant_id.eq_ignore_ascii_case(&info.tenant_id) && s.state.eq_ignore_ascii_case("Enabled")) {
            return Err("The selected subscription is not an enabled subscription in the signed-in tenant.".into());
        }
    }
    state.ensure_current(generation)?;
    let report = readiness::scan(&state.client, &graph_token, arm_token, &info, subscription_id.as_deref()).await?;
    state.ensure_current(generation)?;
    Ok(report)
}

// ------------------------------------------------------------ hydrate / dehydrate

/// Before the app forgets a lab: read the tenant once more, and refuse while
/// anything of the lab still bills or a place could not be read. Once the
/// lab is forgotten, nothing on this PC would remind you of it.
/// Before removing the tenant setup: refuses while anything of the lab still costs money.
pub(crate) async fn refuse_if_billing(state: &AppState, lab_id: &str) -> Result<(), String> {
    let lab = lab_context(state, lab_id).await.map_err(|e| format!("Sign in to the lab first: before removing the tenant setup, the app checks that nothing of it still costs money ({e})."))?;
    let api = engine_api(state, lab_id, false);
    let findings = engine::sweep::still_billing(&lab, &api, &state.journal).await?;
    activitylog::write(lab_id, "check", "", &format!("Billing check before removing the tenant setup: {} billing, {} not checked", findings.leftovers.len(), findings.unchecked.len()));
    if !findings.leftovers.is_empty() {
        let names: Vec<String> = findings.leftovers.iter().map(|l| format!("{} {}", l.kind, l.name)).collect();
        let (perception, rest): (Vec<_>, Vec<_>) = findings.leftovers.iter().partition(|l| l.kind.contains("Perception"));
        // Whole sentences, so the window can translate them.
        let mut how = vec![];
        if !rest.is_empty() {
            how.push(format!("Remove it with Dehydrate lab or Remove leftovers (command line: {}) before removing the tenant setup.", "dehydrate, or sweep --remove --yes"));
        }
        if !perception.is_empty() {
            how.push("Turn Perception pay-as-you-go off in the Defender portal (Perception > Settings) before removing the tenant setup.".to_owned());
        }
        return Err(format!("Not done: still costs money: {}. {}", names.join("; "), how.join(" ")));
    }
    if !findings.unchecked.is_empty() {
        return Err(format!("Not done: could not check {}. Try again when it can be read, before removing the tenant setup.", findings.unchecked.join("; ")));
    }
    Ok(())
}

pub(crate) async fn lab_context(state: &AppState, lab_id: &str) -> Result<LabContext, String> {
    let info = signed_in(state, lab_id).await?;
    let profile = state.profiles.get(lab_id)?;
    if profile.subscription_id.is_empty() {
        return Err("Choose an Azure subscription first.".into());
    }
    let options = profile.options.clone().ok_or("Choose the lab options first.")?;
    let other_labs = state
        .profiles
        .load()?
        .into_iter()
        .filter(|p| p.lab_id != profile.lab_id && !p.tenant_id.is_empty() && p.tenant_id == info.tenant_id)
        .map(|p| engine::OtherLab { lab_id: p.lab_id, subscription_id: p.subscription_id })
        .collect();
    if info.default_domain.is_empty() {
        return Err("Could not read the tenant's default domain. Sign in again.".into());
    }
    Ok(LabContext {
        lab_id: profile.lab_id,
        tenant_id: info.tenant_id,
        default_domain: info.default_domain,
        operator_id: info.user_id,
        operator_upn: info.user_principal_name,
        subscription_id: profile.subscription_id,
        options,
        other_labs,
    })
}

#[tauri::command]
fn step_catalog() -> Vec<StepInfo> {
    engine::steps::catalog().iter().map(|s| s.info()).collect()
}

#[tauri::command]
async fn plan_lab(lab_id: String, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<Vec<PlannedStep>, String> {
    let lab = lab_context(&state, &lab_id).await?;
    // Read with the write token: inspections touch the same objects apply will.
    let api = engine_api(&state, &lab_id, true);
    engine::plan_with_progress(&lab, &api, &state.journal, &engine::steps::catalog(), |checked, total, title| {
        let _ = app.emit("plan-progress", json!({ "labId": lab_id, "checked": checked, "total": total, "title": title }));
    })
    .await
}

#[tauri::command]
async fn hydrate_lab(lab_id: String, cost_accepted_usd: Option<f64>, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<Vec<StepRecord>, String> {
    let _busy = take_busy(&state, &app, &lab_id, "hydrate", format!("Hydrating lab {lab_id}"))?;
    // The operator's decision, kept with the lab's log.
    match cost_accepted_usd {
        Some(usd) => activitylog::write(&lab_id, "decision", "", &format!("Hydrate started; monthly cost accepted in the window: about US${usd:.0}.")),
        None => activitylog::write(&lab_id, "decision", "", "Hydrate started."),
    }
    run_steps(&lab_id, &[], &app, &state).await
}

/// Hydrate of just the chosen steps (hydrate --only, retry --step), in the window.
async fn hydrate_only(lab_id: String, only: Vec<String>, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<Vec<StepRecord>, String> {
    let catalog = engine::steps::catalog();
    if let Some(unknown) = only.iter().find(|id| !catalog.iter().any(|s| s.info().id == id.as_str())) {
        return Err(format!("Unknown step {unknown}."));
    }
    let _busy = take_busy(&state, &app, &lab_id, "hydrate", format!("Hydrating lab {lab_id}"))?;
    activitylog::write(&lab_id, "decision", "", &format!("Hydrate started for these steps only: {}.", only.join(", ")));
    run_steps(&lab_id, &only, &app, &state).await
}

/// Perception scenarios: the playbooks and what the lab gives each one.
/// Reads only what the app recorded, so it needs no sign-in.
#[tauri::command]
fn scenario_view(lab_id: String, state: State<'_, AppState>) -> Result<engine::scenarios::ScenarioView, String> {
    scenario_view_for(&state, &lab_id)
}

pub(crate) fn scenario_view_for(state: &AppState, lab_id: &str) -> Result<engine::scenarios::ScenarioView, String> {
    let profile = state.profiles.get(lab_id)?;
    let options = profile.options.clone().unwrap_or_else(initial_options);
    engine::scenarios::view(&state.journal, lab_id, &profile.subscription_id, &options)
}

/// Perception scenarios > Send the signals again ("signals") or Reset the
/// scenario ("reset"): runs that one step again, as Hydrate would.
#[tauri::command]
async fn scenario_run(lab_id: String, action: String, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<Vec<StepRecord>, String> {
    let step = scenario_step(&action)?;
    if !state.profiles.get(&lab_id)?.options.is_some_and(|o| o.perception_scenarios) {
        return Err("Turn on Perception scenarios in Lab options first, then choose Continue hydrating.".into());
    }
    let label = if action == "reset" { format!("Resetting the Perception scenario of lab {lab_id}") } else { format!("Sending Perception signals for lab {lab_id}") };
    let _busy = take_busy(&state, &app, &lab_id, "hydrate", label.clone())?;
    scenario_prepare(&state.journal, &lab_id, &action)?;
    activitylog::write(&lab_id, "decision", "", &format!("{label}."));
    run_steps(&lab_id, &[step.to_owned()], &app, &state).await
}

/// The step a scenario action runs again.
pub(crate) fn scenario_step(action: &str) -> Result<&'static str, String> {
    match action {
        "signals" => Ok(engine::scenarios::SIGNALS_STEP),
        "reset" => Ok(engine::scenarios::CLOUD_STEP),
        _ => Err("The action must be signals or reset.".into()),
    }
}

/// Makes the step run again: new signals, or the resources set up wrong again.
pub(crate) fn scenario_prepare(journal: &engine::journal::Journal, lab_id: &str, action: &str) -> Result<(), String> {
    match action {
        "signals" => journal.delete_output(lab_id, engine::scenarios::SIGNALS_AT),
        _ => journal.set_output(lab_id, engine::scenarios::RESET, "1"),
    }
}

/// A Hydrate run of `selected` steps (all when empty), with the window's progress.
async fn run_steps(lab_id: &str, selected: &[String], app: &tauri::AppHandle, state: &State<'_, AppState>) -> Result<Vec<StepRecord>, String> {
    let lab_id = lab_id.to_owned();
    let app = app.clone();
    let lab = lab_context(state, &lab_id).await?;
    ensure_write_access(state, &app, &lab_id, Purpose::Hydrate).await?;
    let mark = mark_run(state, &lab_id, "Hydrate").await?;
    if let Err(stopped) = engine::stop::check(&lab_id, "the first step") {
        engine::stop::clear(&lab_id);
        mark.end().await;
        return Err(stopped);
    }
    // Stop ends this run's waits too.
    let api = engine_api(state, &lab_id, true).stoppable();
    let result = engine::hydrate(&lab, &api, &state.journal, &engine::steps::catalog(), selected, |update: StepUpdate| {
        activitylog::write(&lab_id, "step", &update.step_id, &format!("{:?}: {}", update.state, update.message));
        let _ = app.emit("lab-progress", shown(update));
    })
    .await;
    mark.end().await;
    if let Err(e) = &result {
        activitylog::write(&lab_id, "error", "", e);
    }
    let steps = state.journal.steps(&lab_id)?;
    result.map(|_| steps)
}

#[tauri::command]
async fn verify_guided(lab_id: String, step_id: String, done: Option<bool>, automatic: Option<bool>, state: State<'_, AppState>) -> Result<bool, String> {
    if let Some(running) = running_operation(&state) {
        // The running operation re-checks this step itself.
        return Err(format!("{} is running; it checks this step itself.", running.label));
    }
    let _lock = lablock::acquire(&lab_id, &format!("Checking a step of lab {lab_id}"))?;
    let lab = lab_context(&state, &lab_id).await?;
    let api = engine_api(&state, &lab_id, true);
    let catalog = engine::steps::catalog();
    let step = catalog.iter().find(|s| s.info().id == step_id).ok_or("Unknown step.")?;
    let done = done.unwrap_or(false);
    let result = engine::confirm_guided(&lab, &api, &state.journal, step.as_ref(), done).await;
    // Every check and confirmation is in the lab's log, whoever asked for it.
    let what = if done { "I've done it" } else if automatic == Some(true) { "Automatic check" } else { "Check now" };
    let line = match &result {
        Ok(true) => format!("{what}: done."),
        Ok(false) => format!("{what}: not visible yet."),
        Err(e) => format!("{what}: {e}"),
    };
    activitylog::write(&lab_id, "check", &step_id, &line);
    result
}

/// Steps the app can finish in its own Defender window.
const PORTAL_STEPS: &[&str] = &["defender-intune", "defender-portal", "defender-urbac"];

/// Runs a portal-only step in the app's own Defender window, then re-checks
/// it through supported APIs and continues the step.
#[tauri::command]
async fn run_in_portal(lab_id: String, step_id: String, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<String, String> {
    if !PORTAL_STEPS.contains(&step_id.as_str()) {
        return Err("This step has no in-app portal action.".into());
    }
    let _busy = take_busy(&state, &app, &lab_id, "portal", "Working in the Microsoft Defender portal".into())?;
    let lab = lab_context(&state, &lab_id).await?;
    let api = engine_api(&state, &lab_id, true);
    let action = if step_id == "defender-intune" {
        portal::Action::IntuneConnection
    } else if step_id == "defender-urbac" {
        portal::Action::UnifiedRbac
    } else {
        let workspace_id = state.journal.output(&lab_id, "workspaceId")?.ok_or("Run the Sentinel step first.")?;
        let record = api::Api::send(&api, api::Method::Get, &format!("{}{workspace_id}?api-version=2023-09-01", api::ARM), None)
            .await
            .map_err(|e| e.to_string())?;
        portal::Action::ConnectWorkspace(portal::workspace_from_arm(&record.body).ok_or("Could not read the lab workspace.")?)
    };
    // The verified tenant id of the lab, never the typed tenant name: the portal must report this one.
    let tenant = lab.tenant_id.clone();
    if tenant.is_empty() {
        return Err("The lab's tenant id is not known yet. Sign in again, then try again.".into());
    }
    let connected_workspace = match &action {
        portal::Action::ConnectWorkspace(ws) => Some(ws.customer_id.clone()),
        portal::Action::IntuneConnection | portal::Action::UnifiedRbac => None,
    };
    let urbac = matches!(action, portal::Action::UnifiedRbac);
    let outcome = match portal::run(&app, &tenant, action).await {
        Ok(outcome) if outcome.ok => outcome,
        Ok(outcome) => {
            activitylog::write(&lab_id, "portal", &step_id, &format!("Not done: {}", outcome.message));
            let _ = state.journal.set_step(&lab_id, &step_id, engine::journal::StepState::WaitingForUser, &outcome.message);
            return Err(format!("{NOT_CONFIRMED}{}", outcome.message));
        }
        Err(e) => {
            // Name the button this step shows: self-attested steps have I've done
            // it, the others Check now, both under Or do it yourself in the portal.
            let e = if !e.ends_with(portal::UNSURE) {
                e
            } else if urbac {
                format!("{e} If Defender shows it turned on, open Or do it yourself in the portal and choose I've done it; otherwise choose Do it for me to try again.")
            } else {
                format!("{e} To see, open Or do it yourself in the portal and choose Check now, or choose Do it for me to try again.")
            };
            activitylog::write(&lab_id, "portal", &step_id, &format!("Stopped: {e}"));
            // Sign-in timeout or a closed window: the step is still the user's.
            let _ = state.journal.set_step(&lab_id, &step_id, engine::journal::StepState::WaitingForUser, &e);
            let _ = app.emit("lab-progress", StepUpdate { step_id: step_id.clone(), state: engine::journal::StepState::WaitingForUser, message: e.clone() });
            return Err(format!("{NOT_CONFIRMED}{e}"));
        }
    };
    activitylog::write(&lab_id, "portal", &step_id, &outcome.message);
    if !portal::same_tenant(&outcome.tenant, &lab.tenant_id) {
        return Err("The Defender window's tenant changed during the action; nothing was recorded.".into());
    }
    if let Some(customer_id) = connected_workspace {
        // The portal listed it as connected; keep that for the step's check.
        state.journal.set_output(&lab_id, "defenderPortalWorkspace", &customer_id)?;
    }
    if urbac {
        // The portal showed unified RBAC active; the step's check reads this.
        // Recorded with the tenant it was seen in, so it never counts for another tenant.
        state.journal.set_output(&lab_id, "defenderUrbacActive", &format!("{} {}", outcome.tenant, chrono::Local::now().format("%Y-%m-%d %H:%M")))?;
        // Which workloads the portal showed active (Mde, Mdo, Mdi, Mda), for the Perception check.
        state.journal.set_output(&lab_id, "defenderUrbacWorkloads", &outcome.active.join(","))?;
    }
    engine::hydrate(&lab, &api, &state.journal, &engine::steps::catalog(), std::slice::from_ref(&step_id), |update: StepUpdate| {
        activitylog::write(&lab_id, "step", &update.step_id, &format!("{:?}: {}", update.state, update.message));
        let _ = app.emit("lab-progress", shown(update));
    })
    .await?;
    portal_result(&state.journal, &lab_id, &step_id, outcome.message)
}

/// Starts the answer of a portal action that ran but left the step waiting
/// for you: the command line exits 3 for it, the window shows it as your turn.
/// Any other failure (a busy lab, no sign-in, a step without a portal action)
/// comes without it.
pub(crate) const NOT_CONFIRMED: &str = "Not confirmed yet: ";

/// The portal did its part; the step decides whether it is done. A step still
/// waiting for you is reported as such, never as a success.
fn portal_result(journal: &engine::journal::Journal, lab_id: &str, step_id: &str, portal_message: String) -> Result<String, String> {
    match journal.step_state(lab_id, step_id)? {
        engine::journal::StepState::Done => Ok(portal_message),
        _ => Err(format!(
            "{NOT_CONFIRMED}{}",
            journal
                .steps(lab_id)?
                .into_iter()
                .find(|s| s.step_id == step_id)
                .map(|s| s.message)
                .filter(|m| !m.is_empty())
                .unwrap_or_else(|| "The portal change is not visible yet. Choose Check now in a few minutes.".into())
        )),
    }
}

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
struct LabStatus {
    steps: Vec<StepRecord>,
    personas: Vec<PersonaStatus>,
    resource_group: String,
    vm_name: String,
    open_changes: usize,
}

#[tauri::command]
fn lab_status(lab_id: String, state: State<'_, AppState>) -> Result<LabStatus, String> {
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
        resource_group: format!("rg-e7lab-{id}"),
        vm_name: state.journal.output(id, "vmName")?.unwrap_or_else(|| format!("e7lab-{id}").chars().take(15).collect()),
        open_changes: state.journal.open_entries(id)?.len(),
    })
}

/// Issues a Temporary Access Pass for a persona and returns it once. Never stored.
#[tauri::command]
async fn issue_access_pass(lab_id: String, alias: String, state: State<'_, AppState>) -> Result<String, String> {
    signed_in(&state, &lab_id).await?;
    let user_id = state
        .journal
        .output(&lab_id, &format!("user:{alias}"))?
        .ok_or("That persona has not been created yet.")?;
    let api = engine_api(&state, &lab_id, true);
    engine::steps::issue_access_pass(&api, &user_id).await
}

#[tauri::command]
async fn vm_power(lab_id: String, action: String, state: State<'_, AppState>) -> Result<String, String> {
    ensure_idle(&state)?;
    let _lock = lablock::acquire(&lab_id, &format!("Changing the power of lab {lab_id}'s VM"))?;
    let lab = lab_context(&state, &lab_id).await?;
    let verb = match action.as_str() {
        "start" => "start",
        "deallocate" => "deallocate",
        _ => return Err("Unknown VM action.".into()),
    };
    let api = engine_api(&state, &lab_id, false);
    let vm_name = engine::steps::lab_vm_name(&api, &lab, &state.journal).await?;
    api.call(
        Method::Post,
        &format!("{}/providers/Microsoft.Compute/virtualMachines/{vm_name}/{verb}?api-version=2024-03-01", lab.rg_url()),
        None,
    )
    .await
    .map_err(|e| vm_power_error(e, &vm_name))?;
    Ok(if verb == "start" { "Starting the VM. It takes a few minutes." } else { "Deallocating the VM. Compute charges stop once it shows Stopped (deallocated)." }.into())
}

#[tauri::command]
async fn vm_access(lab_id: String, state: State<'_, AppState>) -> Result<engine::steps::DesktopAccess, String> {
    let lab = lab_context(&state, &lab_id).await?;
    let api = engine_api(&state, &lab_id, false);
    let vm_name = engine::steps::lab_vm_name(&api, &lab, &state.journal).await?;
    engine::steps::desktop_access(&api, &lab, &vm_name).await.map_err(|e| engine::readable_message(&e))
}

/// Asks the lab's sample agent one thing (Lab overview > Try the agent).
/// Without a conversation, starts one; pass the reply's back to go on.
#[tauri::command]
async fn agent_chat(lab_id: String, conversation: Option<String>, message: String, state: State<'_, AppState>) -> Result<engine::agentchat::AgentReply, String> {
    agent_chat_for(&state, &lab_id, conversation.as_deref(), &message).await
}

pub(crate) async fn agent_chat_for(state: &AppState, lab_id: &str, conversation: Option<&str>, message: &str) -> Result<engine::agentchat::AgentReply, String> {
    signed_in(state, lab_id).await?;
    if state.journal.step_state(lab_id, "foundry-agent")? != engine::journal::StepState::Done {
        return Err("The lab's sample agent is not built yet: Hydrate makes it (step 'Create a sample agent with its own Entra Agent ID').".into());
    }
    let api = engine_api(state, lab_id, false);
    let reply = engine::agentchat::chat(&api, lab_id, conversation, message).await.map_err(String::from)?;
    let tools: Vec<String> = reply.tools.iter().map(|t| if t.error.is_empty() { t.tool.clone() } else { format!("{} (failed)", t.tool) }).collect();
    activitylog::write(
        lab_id,
        "info",
        "",
        &if tools.is_empty() {
            format!("Try the agent: {} answered in conversation {}.", reply.agent, reply.conversation)
        } else {
            format!("Try the agent: {} answered in conversation {}, using {}.", reply.agent, reply.conversation, tools.join(", "))
        },
    );
    Ok(reply)
}

/// Perception's cost this month, from Cost Management where it bills. Read only.
#[tauri::command]
async fn perception_cost(lab_id: String, state: State<'_, AppState>) -> Result<engine::perception_cost::PerceptionCost, String> {
    perception_cost_for(&state, &lab_id).await
}

pub(crate) async fn perception_cost_for(state: &AppState, lab_id: &str) -> Result<engine::perception_cost::PerceptionCost, String> {
    let info = signed_in(state, lab_id).await?;
    let api = engine_api(state, lab_id, false);
    let tenant = if info.default_domain.is_empty() { info.tenant_id } else { info.default_domain };
    engine::perception_cost::perception_cost(&api, &tenant).await
}

/// Start or Stop the VM refused: a VM that is not there says what to do.
pub(crate) fn vm_power_error(e: api::ApiError, vm_name: &str) -> String {
    match e {
        api::ApiError::NotFound(_) => format!("The lab VM {vm_name} is not built: Save cost or Dehydrate removed it, or Hydrate has not built it yet. Open Hydrate and choose Continue hydrating."),
        other => engine::readable_message(&other.to_string()),
    }
}

/// The lab runs on this computer from now until `end`: marked in the tenant
/// (see `tenantlab`), so another computer of the owner waits instead of
/// working on the same lab. Refuses while another computer runs it.
/// A step update as the window shows it: a failure in one readable
/// sentence with the next action (the activity log keeps Microsoft's words).
fn shown(mut update: StepUpdate) -> StepUpdate {
    if update.state == engine::journal::StepState::Failed {
        update.message = engine::readable_message(&update.message);
    }
    update
}

pub(crate) async fn mark_run(state: &AppState, lab_id: &str, op: &str) -> Result<tenantlab::RunMark, String> {
    let profile = state.profiles.get(lab_id)?;
    let api: Arc<dyn Api> = Arc::new(engine_api(state, lab_id, true));
    if op == "Hydrate" {
        refuse_second_lab(state, api.as_ref(), lab_id, &profile.default_domain).await?;
    }
    let group = state.journal.output(lab_id, "groupId")?;
    let mark = tenantlab::begin(api.clone(), &profile, group, op).await?;
    // The grants on this computer's record that carry no mark of their own
    // go on the lab's list in the tenant, so any computer can undo them.
    match engine::ledger::remember(lab_id, api.as_ref(), &state.journal).await {
        Ok(Some(note)) | Err(note) => activitylog::write(lab_id, "note", "", &note),
        Ok(None) => {}
    }
    Ok(mark)
}

/// One tenant holds one lab. When the tenant's lab (the one its personas
/// belong to, else the oldest lab group) is another one, a Hydrate here
/// would build a second lab next to it (two labs cannot share the personas):
/// refused, with the way on, as at sign-in (`continue_tenant_lab`). A tenant
/// that cannot be read does not stop the run (the Personas step checks again).
pub(crate) async fn refuse_second_lab(state: &AppState, api: &dyn Api, lab_id: &str, default_domain: &str) -> Result<(), String> {
    let Ok(Some(owner)) = tenantlab::owner(api, default_domain).await else { return Ok(()) };
    if owner.lab_id.eq_ignore_ascii_case(lab_id) {
        return Ok(());
    }
    let other = owner.lab_id;
    let last = if owner.last_machine.is_empty() { String::new() } else { format!(" Lab {other} last ran on the computer {}.", owner.last_machine) };
    let remove = format!("If lab {other} is no longer used, remove it under Other labs in this tenant on the Dehydrate page (command line: other-labs --remove-lab {other} --yes), then hydrate again.");
    let billing = state.journal.open_entries(lab_id)?.iter().any(|e| engine::BILLABLE_STEPS.contains(&e.step_id.as_str()));
    Err(if billing {
        format!("This tenant also has lab {other}, and lab {lab_id} here already has Azure resources.{last} Two labs cannot share the tenant's personas, so lab {lab_id} cannot be finished. To use lab {other}: Dehydrate lab {lab_id} here, then choose Sign in again on Connect (command line: sign-in), which continues lab {other}. {remove}")
    } else {
        format!("This tenant already has lab {other}, so hydrating lab {lab_id} would build a second lab that bills alongside it.{last} Choose Sign in again on Connect (command line: sign-in): this computer then continues lab {other}. {remove}")
    })
}

/// After Dehydrate: what still carries this lab's name and marker but is
/// not on this computer's record (made while another computer ran the lab,
/// or left by an interrupted run) is removed too, the way Find leftovers
/// removes it. What only the portal can remove is left to Find leftovers
/// and the billing check.
/// Dehydrate in order: the lab's recorded changes, then what carries its
/// marker but is not on this computer's record, then your own admin roles
/// and subscription Owner, which the deletes before may need.
pub(crate) async fn dehydrate_everything<F: FnMut(String) + Send + Copy>(lab: &LabContext, api: &dyn Api, journal: &Journal, keep: &[String], progress: F) -> Result<DehydrateReport, String> {
    let mut notify = progress;
    let mut teardown = engine::Teardown::start(journal, &lab.lab_id)?;
    teardown.undo(lab, api, journal, keep, &mut notify, engine::Pass::Lab).await?;
    if teardown.halted.is_none() {
        remove_unrecorded(lab, api, journal, &mut teardown.report, progress).await;
    }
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
    for item in findings.leftovers.iter().filter(|l| l.delete_url.is_none() && !l.billable && !l.kind.contains("being deleted")) {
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
    for (label, reason) in swept.left {
        report.residuals.push(engine::Residual { label, reason, portal_url: None });
    }
}

#[tauri::command]
fn dehydrate_preview(lab_id: String, state: State<'_, AppState>) -> Result<Vec<Entry>, String> {
    engine::dehydrate_preview(&state.journal, &lab_id)
}

/// You checked in Entra the grants Dehydrate could not check: it stops asking.
#[tauri::command]
fn grants_checked(lab_id: String, state: State<'_, AppState>) -> Result<(), String> {
    ensure_idle(&state)?;
    state.journal.delete_output(&lab_id, engine::journal::GRANTS_TO_CHECK)?;
    activitylog::write(&lab_id, "undo", "", "You checked the grants Dehydrate could not check: it no longer asks about them.");
    Ok(())
}

/// Why the tenant setup cannot be removed yet; nothing when it can.
#[tauri::command]
fn setup_removal_blocker(lab_id: String, state: State<'_, AppState>) -> Result<Option<String>, String> {
    engine::setup_removal_blocker(&state.journal, &lab_id)
}

#[tauri::command]
async fn dehydrate_lab(lab_id: String, undo: Option<Vec<String>>, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<DehydrateReport, String> {
    let _busy = take_busy(&state, &app, &lab_id, "dehydrate", format!("Dehydrating lab {lab_id}"))?;
    let lab = lab_context(&state, &lab_id).await?;
    ensure_write_access(&state, &app, &lab_id, Purpose::Dehydrate).await?;
    let api = engine_api(&state, &lab_id, true);
    // Roles this lab gave on another computer: recorded here first. The
    // preview records them too; one that appears only now was never offered,
    // so Dehydrate stops and asks again instead of keeping it unasked.
    let offered = engine::tenant_wide_entries(&state.journal, &lab_id)?;
    let unchecked = engine::adopt_lab_grants(&lab, &api, &state.journal).await.err();
    if let Some(e) = &unchecked {
        activitylog::write(&lab_id, "undo", "", &format!("Not every grant this lab made on another computer could be checked: {e}"));
    }
    let items = engine::tenant_wide_items(&state.journal, &lab_id, &engine::steps::catalog())?;
    let unasked = engine::unasked(&state.journal, &lab_id, &offered)?;
    if !unasked.is_empty() {
        return Err(format!("Dehydrate found tenant-wide changes this lab made on another computer: {}. Nothing was removed. Choose Undo or Leave as is for them, then Dehydrate again.", unasked.join("; ")));
    }
    let keep = engine::kept_steps(&items, undo.as_deref());
    activitylog::write(&lab_id, "undo", "", &format!("Tenant-wide changes kept by choice: {}", if keep.is_empty() { "none".into() } else { keep.join(", ") }));
    let mark = mark_run(&state, &lab_id, "Dehydrate").await?;
    let progress = |message: String| {
        activitylog::write(&lab_id, "undo", "", &message);
        let _ = app.emit("dehydrate-progress", message);
    };
    for gap in lab_app_gaps(&state).await {
        progress(gap);
    }
    let report = dehydrate_everything(&lab, &api, &state.journal, &keep, progress).await;
    mark.end().await;
    let mut report = report.inspect_err(|e| activitylog::write(&lab_id, "error", "", &format!("Stopped: {e}")))?;
    if let Some(e) = &unchecked {
        report.residuals.push(engine::unchecked_grants(e));
    }
    nothing_billable_left(&lab, &api, &state.journal, &mut report, false).await;
    state.journal.set_output(&lab_id, engine::NOT_REMOVED_KEY, &engine::not_removed(&report).to_string())?;
    Ok(report)
}

/// Refuses while the last Dehydrate left items it could not remove: the next
/// one needs the app's access.
pub(crate) fn refuse_if_not_clean(journal: &Journal, lab_id: &str) -> Result<(), String> {
    engine::not_clean(journal, lab_id)?.map_or(Ok(()), Err)
}

/// The last word of a Dehydrate: checked against Azure and Entra, not assumed.
/// `licenses_kept`: Save cost left the persona licenses by choice, so a
/// licensed persona user is what you asked for, not a leftover.
pub(crate) async fn nothing_billable_left(lab: &engine::LabContext, api: &dyn Api, journal: &Journal, report: &mut DehydrateReport, licenses_kept: bool) {
    let mut lines = vec![];
    match engine::sweep::still_billing(lab, api, journal).await {
        Ok(found) => {
            for item in &found.leftovers {
                let label = format!("{} {}", item.kind, item.name);
                // Already listed by Dehydrate (Perception kept open while it bills).
                if report.residuals.iter().any(|r| r.reason.starts_with("Still costs money") && (r.label == label || label.contains("Perception") && r.label.contains("Perception"))) {
                    continue;
                }
                // Kept by choice, or for another lab: already said, with why.
                if report.residuals.iter().any(|r| r.label == item.name && r.reason.starts_with("Kept")) {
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
                let persona = item.kind.contains("holds a license")
                    && item.delete_url.as_deref().is_some_and(|url| {
                        engine::steps::PERSONAS.iter().any(|p| journal.output(&lab.lab_id, &format!("user:{}", p.alias)).ok().flatten().is_some_and(|uid| url.ends_with(&format!("/users/{uid}"))))
                    });
                let reason = if persona {
                    "Still costs money: it still holds the lab's license. Choose Save cost with Also take the license back ticked (command line: save-cost without --keep-licenses), or remove the license in the Microsoft 365 admin center."
                } else if item.kind == "Defender for Cloud plan" {
                    "Still costs money for every resource it covers in the subscription. Choose Save cost or Dehydrate again: they put back the plan the subscription had before the lab."
                } else if item.delete_url.is_some() {
                    "Still costs money. Delete it with Remove leftovers under Leftovers below (command line: sweep --remove --yes), or Dehydrate again."
                } else {
                    "Still costs money. Turn it off or delete it in the portal."
                };
                report.residuals.push(engine::Residual { label: label.clone(), reason: reason.into(), portal_url: None });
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
            if found.leftovers.is_empty() && found.unchecked.is_empty() && !report.residuals.iter().any(|r| r.reason.starts_with("Still costs money")) {
                lines.push("Checked: nothing of this lab is left that costs money (deletions still in progress aside).".into());
            }
        }
        Err(e) => {
            report.residuals.push(engine::Residual { label: format!("Billing check: could not check ({e})"), reason: "Could not check: the answer is incomplete. Check again.".into(), portal_url: None });
            lines.push(format!("Could not check for anything still costing money: {e}"));
        }
    }
    let line = lines.join(" | ");
    activitylog::write(&lab.lab_id, "undo", "", &line);
}

/// The tenant-wide changes Dehydrate asks about (undo or leave each). When
/// signed in, the roles this lab gave on another computer are recorded
/// first, so they are offered too.
#[tauri::command]
async fn tenant_wide_preview(lab_id: String, state: State<'_, AppState>) -> Result<Vec<engine::TenantWideItem>, String> {
    if signed_in(&state, &lab_id).await.is_ok() {
        if let Ok(lab) = lab_context(&state, &lab_id).await {
            // The write token (refreshed silently, never a browser) also
            // reads Perception's agents, as Dehydrate does, so what the
            // preview offers is what Dehydrate finds.
            let api = engine_api(&state, &lab_id, true);
            if let Err(e) = engine::adopt_lab_grants(&lab, &api, &state.journal).await {
                activitylog::write(&lab_id, "undo", "", &format!("Not every grant this lab made on another computer could be checked: {e}"));
            }
        }
    }
    engine::tenant_wide_items(&state.journal, &lab_id, &engine::steps::catalog())
}

fn persona_user_ids(state: &AppState, lab_id: &str) -> Result<Vec<String>, String> {
    Ok(state.journal.outputs(lab_id)?.into_iter().filter(|(k, _)| k.starts_with("user:")).map(|(_, v)| v).collect())
}

/// What "Remove billable resources only" would delete, with the monthly saving.
#[tauri::command]
async fn billable_preview(lab_id: String, state: State<'_, AppState>) -> Result<engine::BillablePreview, String> {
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
    let api = engine_api(state, lab_id, false);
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
async fn remove_billable(lab_id: String, remove_licenses: bool, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<DehydrateReport, String> {
    let _busy = take_busy(&state, &app, &lab_id, "remove-billable", format!("Removing billable resources of lab {lab_id}"))?;
    let lab = lab_context(&state, &lab_id).await?;
    ensure_write_access(&state, &app, &lab_id, Purpose::SaveCost).await?;
    let api = engine_api(&state, &lab_id, true);
    let users = if remove_licenses { persona_user_ids(&state, &lab_id)? } else { vec![] };
    let mark = mark_run(&state, &lab_id, "Save cost").await?;
    // What this lab turned on from another computer (a subscription's
    // Defender plans): recorded here first, so Save cost turns it off too.
    let unchecked = engine::adopt_lab_grants(&lab, &api, &state.journal).await.err();
    let report = engine::remove_billable(&lab, &api, &state.journal, &users, |message| {
        activitylog::write(&lab_id, "undo", "", &message);
        let _ = app.emit("dehydrate-progress", message);
    })
    .await;
    mark.end().await;
    let mut report = report.inspect_err(|e| activitylog::write(&lab_id, "error", "", &format!("Stopped: {e}")))?;
    if let Some(e) = unchecked {
        report.residuals.push(engine::unchecked_billing(&e));
    }
    nothing_billable_left(&lab, &api, &state.journal, &mut report, !remove_licenses).await;
    Ok(report)
}

/// Last step of a full teardown: delete the tenant's lab app registration.
#[tauri::command]
/// Returns why the app registration was left in place, or nothing when it was deleted.
async fn remove_tenant_setup(lab_id: String, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<String, String> {
    ensure_idle(&state)?;
    let _lock = lablock::acquire(&lab_id, &format!("Removing the tenant setup of lab {lab_id}"))?;
    if let Some(why) = engine::setup_removal_blocker(&state.journal, &lab_id)? {
        return Err(why);
    }
    refuse_if_not_clean(&state.journal, &lab_id)?;
    refuse_if_billing(&state, &lab_id).await?;
    let profile = state.profiles.get(&lab_id)?;
    let mut kept = String::new();
    if !profile.client_id.is_empty() {
        kept = bootstrap::run(&profile.tenant, &[], Some(&profile.client_id), None, &CancellationToken::new(), |step| {
            let _ = app.emit("setup-progress", step);
        })
        .await
        // The setup's own words name setup buttons; this is the removal.
        .map_err(|e| {
            if e == bootstrap::SETUP_TIMED_OUT {
                return "Removing the tenant setup timed out after 15 minutes. Choose Remove tenant setup and forget this lab again: it picks up what was already done.".to_owned();
            }
            e.replace("Tenant setup stopped", "Removing the tenant setup stopped")
                .replace("Tenant setup finished", "Removing the tenant setup finished")
                .replace("the Setup log", "the Cleanup log")
                .replace("Choose Set up tenant again", "Choose Remove tenant setup and forget this lab again")
                .replace("choose Set up tenant again", "choose Remove tenant setup and forget this lab again")
        })?
        .kept;
    }
    cancel_sign_in(state.clone()).await?;
    let _ = cli::forget_refresh(&lab_id);
    portal::close(&app);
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

// ------------------------------------------------------------ links

fn validate_external_url(value: &str) -> Result<Url, String> {
    const HOSTS: &[&str] = &[
        "learn.microsoft.com", "portal.azure.com", "entra.microsoft.com",
        "intune.microsoft.com", "admin.microsoft.com", "security.microsoft.com",
        "purview.microsoft.com", "ai.azure.com", "aifoundry.microsoft.com",
        "myaccount.microsoft.com", "windows.cloud.microsoft", "admin.cloud.microsoft", "aka.ms", "ai.gateway.azure.com",
        "m365.cloud.microsoft", "teams.microsoft.com",
    ];
    let url = Url::parse(value).map_err(|_| "Invalid help URL.")?;
    // The app's own release page, for downloading the newest version by hand.
    let own_releases = url.host_str() == Some("github.com") && url.path().starts_with("/patrick-shim/ME7-LAB-HYDRATOR/releases");
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some()
        || url.port_or_known_default() != Some(443)
        || !(own_releases || url.host_str().is_some_and(|host| HOSTS.contains(&host))) {
        return Err("Only approved Microsoft HTTPS help and admin portals can be opened.".into());
    }
    Ok(url)
}

/// Edge profiles on this computer, the choice this lab uses (None = default
/// browser, "inprivate" = an Edge InPrivate window) and whether Edge is installed.
#[tauri::command]
fn browser_profiles(lab_id: String, state: State<'_, AppState>) -> Result<(Vec<browser::EdgeProfile>, Option<String>, bool), String> {
    state.profiles.get(&lab_id)?;
    Ok((browser::edge_profiles(), browser::current(), browser::edge_installed()))
}

/// Pick the Edge profile for a lab's sign-ins and portal pages ("default" =
/// system browser, "inprivate" = an Edge InPrivate window).
#[tauri::command]
fn set_browser_profile(lab_id: String, directory: String, state: State<'_, AppState>) -> Result<LabProfile, String> {
    let mut profile = state.profiles.get(&lab_id)?;
    profile.browser_profile = Some(directory);
    state.profiles.upsert(profile)
}

/// The languages of the window (the command line stays in English).
pub(crate) const UI_LANGUAGES: [&str; 3] = ["en", "ko", "ja"];

fn ui_language_file() -> std::path::PathBuf {
    profiles::data_dir().join("ui-language")
}

/// The window's language as last chosen in the window, on the command line or
/// in the Windows installer; None until one of them chose (the window then
/// follows the computer's language).
pub(crate) fn saved_ui_language() -> Option<String> {
    let text = std::fs::read_to_string(ui_language_file()).ok()?;
    let lang = text.trim().trim_start_matches('\u{feff}').to_ascii_lowercase();
    UI_LANGUAGES.contains(&lang.as_str()).then_some(lang)
}

pub(crate) fn save_ui_language(lang: &str) -> Result<(), String> {
    let lang = lang.trim().to_ascii_lowercase();
    if !UI_LANGUAGES.contains(&lang.as_str()) {
        return Err(format!("Unknown language '{lang}': choose en, ko or ja."));
    }
    let file = ui_language_file();
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Could not save the language in {}: {e}", dir.display()))?;
    }
    std::fs::write(&file, &lang).map_err(|e| format!("Could not save the language in {}: {e}", file.display()))
}

#[tauri::command]
fn ui_language() -> Option<String> {
    saved_ui_language()
}

#[tauri::command]
fn set_ui_language(lang: String) -> Result<(), String> {
    save_ui_language(&lang)
}

#[tauri::command]
fn open_external(url: String) -> Result<(), String> {
    let url = validate_external_url(&url)?;
    browser::open(url.as_str())
}

/// The version, whether updates install by themselves, and "Updated to ..."
/// right after an update.
#[tauri::command]
fn update_status() -> updater::Status {
    updater::status()
}

/// "Check for updates": installs at once when a newer version is out and no
/// lab operation runs (the app then restarts).
#[tauri::command]
async fn check_for_updates(app: tauri::AppHandle) -> Result<updater::Status, String> {
    updater::check_now(&app).await
}

/// The computer check (PowerShell 7, modules, network). `repair` installs
/// what is missing; `only` redoes one row. Rows arrive as "computer-item"
/// events and log lines as "computer-log" while it works.
#[tauri::command]
async fn computer_check(app: tauri::AppHandle, state: tauri::State<'_, AppState>, repair: bool, only: Option<String>) -> Result<computer::Report, String> {
    use tauri::Emitter;
    if repair {
        // Installing modules under a running step could break that step.
        ensure_idle(&state)?;
    }
    let client = state.client.clone();
    let mut emit = |event: computer::Event| match event {
        computer::Event::Item(item) => {
            crate::activitylog::write("computer", "item", "", &format!("{}: {:?} {}", item.label, item.state, item.detail));
            let _ = app.emit("computer-item", item);
        }
        computer::Event::Line(line) => {
            crate::activitylog::write("computer", "line", "", &line);
            let _ = app.emit("computer-log", line);
        }
    };
    computer::check(&client, repair, only.as_deref(), &mut emit).await
}

/// The last computer check since the app started, if any.
#[tauri::command]
fn computer_status() -> Option<computer::Report> {
    computer::last()
}

#[tauri::command]
fn set_auto_update(on: bool) -> Result<updater::Status, String> {
    updater::set_auto(on)?;
    Ok(updater::status())
}

fn value<T: Serialize>(result: Result<T, String>) -> Result<Value, String> {
    result.and_then(|x| serde_json::to_value(x).map_err(|e| e.to_string()))
}

/// Runs one command-line request in the open app, through the same code as
/// its buttons, so the window shows it as if clicked.
async fn control_command(app: tauri::AppHandle, command: String, args: Value) -> Result<Value, String> {
    let text = |name: &str| args.get(name).and_then(Value::as_str).map(str::to_owned);
    let lab = || text("lab").ok_or_else(|| "Missing --lab.".to_string());
    let step = || text("step").ok_or_else(|| "Missing --step.".to_string());
    let state = || app.state::<AppState>();
    match command.as_str() {
        "ping" => Ok(json!({ "version": env!("CARGO_PKG_VERSION"), "pid": std::process::id() })),
        "operation" => value(Ok(current_operation(state()))),
        "update" => value(check_for_updates(app.clone()).await),
        "update-status" => value(Ok(update_status())),
        "session" => value(get_session(state()).await),
        "sign-in" => value(sign_in(lab()?, app.clone(), state()).await),
        "plan" => {
            let plan = plan_lab(lab()?, app.clone(), state()).await?;
            // The command line prints the CHANGES lines a run here prints.
            if args.get("changes").and_then(Value::as_bool) == Some(true) {
                let changes = engine::change_summary(&plan);
                Ok(json!({ "plan": plan, "changes": changes }))
            } else {
                value(Ok(plan))
            }
        }
        "cost" => {
            let plan = plan_lab(lab()?, app.clone(), state()).await?;
            Ok(json!(engine::remaining_cost(&plan, &[]).into_iter().map(|(title, usd)| json!({ "title": title, "usd": usd })).collect::<Vec<_>>()))
        }
        "hydrate" => {
            // The cost gate lives here too, not only in the window and the command line.
            if args.get("yes").and_then(Value::as_bool) != Some(true) {
                let plan = plan_lab(lab()?, app.clone(), state()).await?;
                let costed = engine::remaining_cost(&plan, &[]);
                if !costed.is_empty() {
                    let total: u32 = costed.iter().map(|(_, usd)| usd).sum();
                    return Err(format!("This run starts about US${total} a month in Azure charges. Run again with --yes to go ahead."));
                }
            }
            let only: Vec<String> = args.get("only").and_then(Value::as_array).map(|ids| ids.iter().filter_map(Value::as_str).map(str::to_owned).collect()).unwrap_or_default();
            if only.is_empty() {
                value(hydrate_lab(lab()?, None, app.clone(), state()).await)
            } else {
                value(hydrate_only(lab()?, only, app.clone(), state()).await)
            }
        }
        "check" => value(verify_guided(lab()?, step()?, args.get("done").and_then(Value::as_bool), None, state()).await),
        "portal" => value(run_in_portal(lab()?, step()?, app.clone(), state()).await),
        "status" => value(lab_status(lab()?, state())),
        "access-pass" => {
            let pass = issue_access_pass(lab()?, text("alias").ok_or("Missing --alias.")?, state()).await?;
            if args.get("copy").and_then(Value::as_bool) == Some(true) {
                // Copied here and cleared after a minute: the pass never goes back to the command line.
                secretclip::copy_then_clear(pass)?;
                Ok(json!({ "copied": true, "clearedAfterSeconds": secretclip::CLEAR_AFTER.as_secs() }))
            } else {
                value(Ok(pass))
            }
        }
        "vm" => value(vm_power(lab()?, text("action").ok_or("Missing --action start|deallocate.")?, state()).await),
        "vm-access" => value(vm_access(lab()?, state()).await),
        "billable" => value(billable_preview(lab()?, state()).await),
        "remove-billable" | "dehydrate" if args.get("yes").and_then(Value::as_bool) != Some(true) => {
            Err("This deletes lab resources. Pass --yes.".into())
        }
        "remove-billable" => value(remove_billable(lab()?, !args.get("keepLicenses").and_then(Value::as_bool).unwrap_or(false), app.clone(), state()).await),
        "scenario-signals" => value(scenario_run(lab()?, "signals".into(), app.clone(), state()).await),
        "scenario-reset" => value(scenario_run(lab()?, "reset".into(), app.clone(), state()).await),
        "dehydrate-preview" => value(dehydrate_preview(lab()?, state())),
        "tenant-wide" => value(tenant_wide_preview(lab()?, state()).await),
        "dehydrate" => {
            // The caller must have chosen for every tenant-wide change: never undone or kept silently.
            let undo: Vec<String> = serde_json::from_value(args.get("undo").cloned().ok_or("Choose what to do with the tenant-wide changes (undo).")?)
                .map_err(|_| "undo must be a list of step ids.".to_string())?;
            value(dehydrate_lab(lab()?, Some(undo), app.clone(), state()).await)
        }
        "diagnostics" => value(save_diagnostics(text("lab").unwrap_or_default(), state())),
        "sweep" => {
            let remove = args.get("remove").and_then(Value::as_bool).unwrap_or(false);
            if remove && args.get("yes").and_then(Value::as_bool) != Some(true) {
                return Err("Removing leftovers deletes them. Pass --remove --yes.".into());
            }
            sweep_lab(lab()?, remove, Some(remove), app.clone(), state()).await
        }
        "licenses" => value(list_license_skus(lab()?, state()).await),
        "license-plan" => value(license_plan(lab()?, None, state()).await),
        "readiness" => value(scan_readiness(text("subscription"), state()).await),
        "forget-lab" => value(forget_lab(lab()?, state()).await),
        "agent-chat" => value(agent_chat(lab()?, text("conversation"), text("message").ok_or("Missing --message.")?, state()).await),
        "perception-cost" => value(perception_cost(lab()?, state()).await),
        "sign-out" => value(sign_out(app.clone(), state()).await),
        "stop" => value(stop_operation(lab()?)),
        other => Err(format!("Unknown app command {other}. Commands: {}", control::COMMANDS.iter().map(|(c, _)| *c).collect::<Vec<_>>().join(", "))),
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
/// Writes a panic to the log folder (crash.log), with secrets removed, so a
/// crash leaves a trace even when no window could show it.
pub fn install_panic_log() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let place = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        let what = info.payload().downcast_ref::<&str>().map(|s| (*s).to_owned()).or_else(|| info.payload().downcast_ref::<String>().cloned()).unwrap_or_default();
        let line = format!("{} panic at {place}: {}\n", chrono::Local::now().to_rfc3339(), activitylog::redact(&what));
        let dir = activitylog::dir();
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("crash.log")) {
            use std::io::Write;
            let _ = f.write_all(line.as_bytes());
        }
        previous(info);
    }));
}

/// The window was asked to close while a run works: stop it safely and close
/// once it has stopped, or keep the window open.
fn close_during_run(app: tauri::AppHandle, op: Operation) {
    // Only Hydrate stops part-way; a cleanup finishes what it started.
    let stoppable = op.kind == "hydrate";
    // Windows shows Yes and No; the Mac dialog shows the buttons named here.
    let yes_label = if stoppable { "Stop and close" } else { "Close when it finishes" };
    let (yes, no) = if cfg!(windows) { ("Yes", "No") } else { (yes_label, "Keep open") };
    let question = if stoppable {
        format!(
            "{} is still running.\n\n{yes}: stop it safely (after the change under way) and close.\n{no}: keep the window open; the run carries on.\n\nContinue hydrating picks up a stopped run later.",
            op.label
        )
    } else {
        format!(
            "{} is still running and cannot be stopped part-way.\n\n{yes}: close the window by itself as soon as it finishes.\n{no}: keep the window open.",
            op.label
        )
    };
    if !ask_yes_no(&question, yes_label) {
        return;
    }
    if stoppable && engine::stop::request(&op.lab_id).is_err() {
        return;
    }
    let _ = app.emit("closing-after-run", op.label.clone());
    activitylog::write(
        &op.lab_id,
        "decision",
        "",
        if stoppable { "Window closed during the run: stopping after the change under way, then closing." } else { "Window closed during the run: closing when it finishes." },
    );
    // Close once the run has let go of the lab (at most a few minutes: steps
    // check for a stop at every wait).
    loop {
        std::thread::sleep(std::time::Duration::from_millis(500));
        let busy = app.state::<AppState>().busy.lock().map(|slot| slot.is_some()).unwrap_or(false);
        if !busy {
            app.exit(0);
            return;
        }
    }
}

const QUIT_MENU_ID: &str = "e7-quit";

/// The Mac's default menu with its Quit (⌘Q) replaced by one that asks first
/// while a run is under way, as closing the window does. (The system's own
/// Quit would end the app mid-change without asking.)
#[cfg(target_os = "macos")]
fn mac_menu(handle: &tauri::AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{Menu, MenuItem, MenuItemKind};
    let menu = Menu::default(handle)?;
    if let Some(MenuItemKind::Submenu(app_menu)) = menu.items()?.into_iter().next() {
        let quit = app_menu
            .items()?
            .iter()
            .position(|item| matches!(item, MenuItemKind::Predefined(p) if p.text().is_ok_and(|t| t.starts_with("Quit"))));
        if let Some(position) = quit {
            app_menu.remove_at(position)?;
            let name = handle.package_info().name.clone();
            let item = MenuItem::with_id(handle, QUIT_MENU_ID, format!("Quit {name}"), true, Some("CmdOrCtrl+Q"))?;
            app_menu.insert(&item, position)?;
        }
    }
    Ok(menu)
}

/// Quit from the menu: at once when idle, otherwise the same question as
/// closing the window during a run.
fn quit_or_ask(app: tauri::AppHandle) {
    let running = app.state::<AppState>().busy.lock().ok().and_then(|slot| slot.clone());
    match running.filter(|op| op.kind != "update") {
        Some(op) => {
            std::thread::spawn(move || close_during_run(app, op));
        }
        None => app.exit(0),
    }
}

/// Yes / No on Windows; on the Mac, "Keep open" and `yes_label`.
#[cfg_attr(windows, allow(unused_variables))]
fn ask_yes_no(question: &str, yes_label: &str) -> bool {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        extern "system" {
            fn MessageBoxW(hwnd: *mut std::ffi::c_void, text: *const u16, caption: *const u16, kind: u32) -> i32;
        }
        let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
        let (body, caption) = (wide(question), wide("E7 Lab Hydrator"));
        // MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2 | MB_TOPMOST; IDYES = 6.
        // SAFETY: plain Win32 call with NUL-terminated UTF-16 strings that outlive it.
        unsafe { MessageBoxW(std::ptr::null_mut(), body.as_ptr(), caption.as_ptr(), 0x4 | 0x30 | 0x100 | 0x40000) == 6 }
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new("osascript")
            .args(["-e", &format!("display dialog {:?} buttons {{\"Keep open\", {:?}}} default button \"Keep open\" with icon caution", question, yes_label)])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).contains(yes_label))
            .unwrap_or(false)
    }
}

/// A message box for errors before any window exists.
fn startup_error(message: &str) {
    let text = format!("E7 Lab Hydrator could not start.\n\n{message}");
    let _ = std::fs::create_dir_all(activitylog::dir());
    let _ = std::fs::write(activitylog::dir().join("startup-error.txt"), &text);
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        extern "system" {
            fn MessageBoxW(hwnd: *mut std::ffi::c_void, text: *const u16, caption: *const u16, kind: u32) -> i32;
        }
        let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
        let (body, caption) = (wide(&text), wide("E7 Lab Hydrator"));
        // SAFETY: plain Win32 call with NUL-terminated UTF-16 strings that outlive it.
        unsafe {
            MessageBoxW(std::ptr::null_mut(), body.as_ptr(), caption.as_ptr(), 0x10);
        }
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("osascript")
            .args(["-e", &format!("display alert \"E7 Lab Hydrator could not start\" message {:?} as critical", message)])
            .status();
        eprintln!("{text}");
    }
}

pub fn run() {
    install_panic_log();
    let state = match AppState::new() {
        Ok(state) => state,
        Err(e) => {
            startup_error(&e);
            std::process::exit(1);
        }
    };
    let builder = tauri::Builder::default();
    // Windows has no menu bar; the Mac keeps its default menu, with Quit
    // asking first during a run.
    #[cfg(target_os = "macos")]
    let builder = builder.menu(mac_menu);
    let built = builder
        .manage(state)
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .on_menu_event(|app, event| {
            if event.id() == QUIT_MENU_ID {
                quit_or_ask(app.clone());
            }
        })
        .on_window_event(|window, event| {
            // Only the main window guards a run: the Defender window simply closes
            // (the portal action sees that and stops).
            if window.label() != "main" {
                return;
            }
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle().clone();
                let running = app.state::<AppState>().busy.lock().ok().and_then(|slot| slot.clone());
                // An update download may simply stop: the next start tries again.
                if let Some(op) = running.filter(|op| op.kind != "update") {
                    // Never close in the middle of a change without asking.
                    api.prevent_close();
                    std::thread::spawn(move || close_during_run(app, op));
                }
            }
            // The hidden Defender window would keep the app running with no
            // window at all: it goes with the main window.
            if let tauri::WindowEvent::Destroyed = event {
                portal::close(window.app_handle());
            }
        })
        .setup(|app| {
            let handle = app.handle().clone();
            engine::activity::set_sink(Box::new(move |lab_id, step_id, message| {
                let _ = handle.emit("lab-activity", json!({ "labId": lab_id, "stepId": step_id, "message": message }));
            }));
            let control_app = app.handle().clone();
            control::serve(move |command, args| control_command(control_app.clone(), command, args));
            // The version in the title bar, so it is never a guess which one runs.
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.set_title(&format!("E7 Lab Hydrator {}", env!("CARGO_PKG_VERSION")));
                // Owner of the PowerShell 7 approval prompt (Fix everything).
                #[cfg(windows)]
                if let Ok(hwnd) = window.hwnd() {
                    prereqs::OWNER_WINDOW.store(hwnd.0 as isize, std::sync::atomic::Ordering::Relaxed);
                }
            }
            updater::on_start(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            copy_secret,
            lab_app_permission_gaps,
            find_other_labs,
            remove_other_lab,
            browser_profiles,
            set_browser_profile,
            vm_access,
            agent_chat,
            perception_cost,
            scenario_view,
            scenario_run,
            get_session, current_operation, save_diagnostics, sweep_lab, tenant_wide_preview, list_labs, start_lab, forget_lab, setup_tenant, set_client_id,
            sign_in, cancel_sign_in, cancel_access_sign_in, cancel_setup, sign_out, list_subscriptions, select_subscription,
            list_license_skus, license_plan, persona_catalog, default_options, time_zones, save_options, scan_readiness,
            step_catalog, plan_lab, hydrate_lab, verify_guided, run_in_portal, lab_status,
            issue_access_pass, vm_power, dehydrate_preview, dehydrate_lab, billable_preview, remove_billable, remove_tenant_setup, setup_removal_blocker, grants_checked,
            open_external, stop_operation,
            update_status, check_for_updates, set_auto_update,
            computer_check, computer_status,
            ui_language,
            set_ui_language,
        ])
        .build(tauri::generate_context!());
    let app = match built {
        Ok(app) => app,
        Err(e) => {
            // On Windows the usual cause is a missing WebView2 runtime (for
            // example Windows 10 LTSC, or a PC where IT never approved it).
            let hint = if cfg!(windows) {
                "\n\nThe app's window needs the Microsoft Edge WebView2 Runtime. If this PC does not have it, install \"Microsoft Edge WebView2 Runtime\" from Company Portal, ask IT, or run Microsoft's installer from https://go.microsoft.com/fwlink/p/?LinkId=2124703. Then start E7 Lab Hydrator again."
            } else {
                ""
            };
            startup_error(&format!("The window could not be created: {e}{hint}"));
            std::process::exit(1);
        }
    };
    app.run(|app, event| match event {
        // A request to end the app (not ours: app.exit passes a code) waits
        // for the same question while a run is under way.
        tauri::RunEvent::ExitRequested { api, code: None, .. } => {
            let running = app.state::<AppState>().busy.lock().ok().and_then(|slot| slot.clone());
            if let Some(op) = running.filter(|op| op.kind != "update") {
                api.prevent_exit();
                let app = app.clone();
                std::thread::spawn(move || close_during_run(app, op));
            }
        }
        tauri::RunEvent::Exit => {
            control::forget();
            // A copied access pass never outlives the app.
            secretclip::clear_pending();
        }
        _ => {}
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn e7_then_an_e5_suite_comes_before_an_agent_365_add_on() {
        assert_eq!(super::license_rank("Microsoft_365_E7", true), 0);
        assert_eq!(super::license_rank("SPE_E5", false), 1);
        assert_eq!(super::license_rank("AGENT_365_ADDON", true), 2, "an add-on alone turns on no Defender, Intune or Purview");
        assert_eq!(super::license_rank("IDENTITY_THREAT_PROTECTION", false), 3);
        assert_eq!(super::license_rank("Microsoft_365_E5_Security", false), 3, "E5 Security is not the suite");
    }

    #[test]
    fn a_portal_step_still_waiting_is_not_reported_as_done() {
        let journal = crate::engine::journal::Journal::in_memory().unwrap();
        journal.set_step("l1", "defender-intune", crate::engine::journal::StepState::WaitingForUser, "Turn on the switch in Defender.").unwrap();
        assert_eq!(super::portal_result(&journal, "l1", "defender-intune", "was already on".into()).unwrap_err(), "Not confirmed yet: Turn on the switch in Defender.");
        journal.set_step("l1", "defender-intune", crate::engine::journal::StepState::Done, "").unwrap();
        assert!(super::portal_result(&journal, "l1", "defender-intune", "on".into()).is_ok());
    }

    use super::*;

    fn test_state() -> (AppState, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("e7test-{}", uuid::Uuid::new_v4().simple()));
        let state = AppState {
            session: Arc::new(Mutex::new(None)),
            auth_cancel: Mutex::new(None),
            access_open: Default::default(),
            setup_cancel: Mutex::new(None),
            generation: AtomicU64::new(0),
            client: reqwest::Client::new(),
            profiles: ProfileStore::new(&dir),
            journal: Journal::in_memory().unwrap(),
            busy: std::sync::Mutex::new(None),
        };
        (state, dir)
    }

    #[tokio::test]
    async fn dehydrate_also_removes_the_labs_objects_made_on_another_computer_but_not_what_it_reported() {
        use crate::api::FakeApi;
        let lab = LabContext {
            lab_id: "abc123".into(),
            tenant_id: "t".into(),
            default_domain: "contoso.onmicrosoft.com".into(),
            operator_id: "op".into(),
            operator_upn: "admin@contoso.onmicrosoft.com".into(),
            subscription_id: String::new(),
            options: initial_options(),
            other_labs: vec![],
        };
        let journal = Journal::in_memory().unwrap();
        // A user whose delete failed: still on the record, reported by Dehydrate already.
        journal.record("abc123", "personas", &engine::journal::Change::Created { label: "User lab-user1".into(), delete_url: "https://graph.microsoft.com/v1.0/users/u9".into(), purge_url: None }).unwrap();
        let api = FakeApi::lenient();
        api.expect(Method::Get, "/groups?$filter", 200, json!({"value": [{"id": "g5", "displayName": "LAB-E7-abc123", "description": engine::sweep::group_marker("abc123")}]}))
            .expect(Method::Get, "/users/lab-user1@", 200, json!({"id": "u9", "employeeType": "E7 Lab abc123"}))
            .expect(Method::Delete, "/groups/g5", 204, json!(null))
            .expect(Method::Delete, "deletedItems/g5", 204, json!(null));
        let mut report = DehydrateReport { removed: vec![], residuals: vec![] };
        remove_unrecorded(&lab, &api, &journal, &mut report, |_| {}).await;
        assert_eq!(report.removed, vec!["Entra group LAB-E7-abc123".to_string()], "{report:?}");
        assert!(api.calls_matching(Method::Delete, "/users/u9").is_empty(), "never twice");
        assert!(report.residuals.is_empty());

        // A place Microsoft did not answer for may hold the lab's objects: never Clean.
        let api = FakeApi::lenient();
        api.expect(Method::Get, "/groups?$filter", 503, json!({"error": {"code": "ServiceUnavailable"}}));
        let mut report = DehydrateReport { removed: vec![], residuals: vec![] };
        remove_unrecorded(&lab, &api, &journal, &mut report, |_| {}).await;
        let unsearched = report.residuals.iter().find(|r| r.label.starts_with(engine::UNCHECKED)).expect("the unsearched place is reported");
        assert!(unsearched.label.contains("Entra groups") && unsearched.reason.contains("Dehydrate lab again"), "{unsearched:?}");
        assert_eq!(engine::not_removed(&report), 1, "{report:?}");
    }

    fn contoso_lab() -> LabContext {
        LabContext {
            lab_id: "abc123".into(),
            tenant_id: "t".into(),
            default_domain: "contoso.onmicrosoft.com".into(),
            operator_id: "op".into(),
            operator_upn: "admin@contoso.onmicrosoft.com".into(),
            subscription_id: "sub-1".into(),
            options: initial_options(),
            other_labs: vec![],
        }
    }

    #[tokio::test]
    async fn other_labs_are_found_by_group_persona_and_resource_group_but_this_lab_is_not() {
        use crate::api::FakeApi;
        let api = FakeApi::lenient();
        api.expect(Method::Get, "/groups?$filter=startswith", 200, json!({"value": [
                {"id": "g1", "displayName": "LAB-E7-abc123", "description": engine::sweep::group_marker("abc123")},
                {"id": "g2", "displayName": "LAB-E7-old999", "description": engine::sweep::group_marker("old999")},
                {"id": "g3", "displayName": "LAB-E7-fake11", "description": "someone else's group"}
            ]}))
            .expect(Method::Get, "deletedItems/microsoft.graph.user", 200, json!({"value": [{"id": "u7", "userPrincipalName": "x@contoso.onmicrosoft.com", "employeeType": "E7 Lab mac777"}]}))
            .expect(Method::Post, "Microsoft.ResourceGraph/resources", 200, json!({"data": [
                {"name": "rg-e7lab-old999", "subscriptionId": "sub-2", "lab": "old999"},
                {"name": "rg-e7lab-abc123", "subscriptionId": "sub-1", "lab": "abc123"}
            ]}));
        let found = tenantlab::others(&api, "abc123", "contoso.onmicrosoft.com").await;
        let ids: Vec<&str> = found.labs.iter().map(|l| l.lab_id.as_str()).collect();
        assert_eq!(ids, vec!["old999", "mac777"], "{found:?}");
        let old = &found.labs[0];
        assert_eq!(old.subscription_id, "sub-2");
        assert!(old.seen.iter().any(|s| s.starts_with("lab group LAB-E7-old999")) && old.seen.iter().any(|s| s == "Azure resource group rg-e7lab-old999"), "{old:?}");
        assert!(found.unchecked.is_empty(), "{:?}", found.unchecked);
    }

    #[tokio::test]
    async fn another_labs_objects_are_removed_only_when_it_is_not_this_lab_or_saved_here() {
        use crate::api::FakeApi;
        let lab = contoso_lab();
        let journal = Journal::in_memory().unwrap();
        let api = Arc::new(FakeApi::lenient());
        let dyn_api = || api.clone() as Arc<dyn Api>;
        let saved = vec!["empty7".to_string()];
        assert!(remove_other(&lab, dyn_api(), &journal, &saved, None, "abc123", |_| {}).await.unwrap_err().contains("use Dehydrate"));
        // Saved here with nothing recorded yet (continued here, not hydrated): refused too.
        assert!(remove_other(&lab, dyn_api(), &journal, &saved, None, "EMPTY7", |_| {}).await.unwrap_err().contains("saved on this computer"));
        assert!(remove_other(&lab, dyn_api(), &journal, &saved, None, "nope00", |_| {}).await.unwrap_err().contains("No lab nope00"));
        // Forgotten here, its record kept: removed from that record, as Dehydrate does.
        journal.record("gone77", "lab-group", &engine::journal::Change::Created { label: "Group LAB-E7-gone77".into(), delete_url: "https://graph.microsoft.com/v1.0/groups/gx".into(), purge_url: None }).unwrap();
        // ...but never a record of another tenant: its objects would read as gone here.
        let refused = remove_other(&lab, dyn_api(), &journal, &saved, Some("99999999-9999-9999-9999-999999999999"), "gone77", |_| {}).await.unwrap_err();
        assert!(refused.contains("not in this tenant") && refused.contains("Nothing was removed"), "{refused}");
        assert!(remove_other(&lab, dyn_api(), &journal, &saved, None, "gone77", |_| {}).await.is_err(), "tenant unknown");
        assert_eq!(journal.open_entries("gone77").unwrap().len(), 1);
        let forgotten = FakeApi::lenient();
        forgotten.expect(Method::Delete, "/groups/gx", 204, json!(null));
        let report = remove_other(&lab, Arc::new(forgotten), &journal, &saved, Some(&lab.tenant_id.to_ascii_uppercase()), "gone77", |_| {}).await.unwrap();
        assert_eq!(report.removed, vec!["Group LAB-E7-gone77".to_string()], "{report:?}");
        assert!(journal.open_entries("gone77").unwrap().is_empty());
        assert!(api.calls_matching(Method::Delete, "").is_empty(), "nothing deleted");

        let group = json!({"value": [{"id": "g2", "displayName": "LAB-E7-old999", "description": engine::sweep::group_marker("old999")}]});
        // Lab old999's record in the tenant (read twice by the lab list, then by the run mark).
        let record = json!({"options": serde_json::to_string(&crate::initial_options()).unwrap(), "subscriptionId": "sub-9", "subscriptionName": "Lab sub"});
        api.expect(Method::Get, "/groups?$filter=startswith", 200, group.clone())
            .expect(Method::Get, "/groups?$filter=displayName eq 'LAB-E7-old999'", 200, group.clone())
            .expect(Method::Get, "/groups?$filter=displayName%20eq%20'LAB-E7-old999'", 200, group)
            .expect(Method::Get, "/groups/g2/extensions/", 200, record.clone())
            .expect(Method::Get, "/groups/g2/extensions/", 200, record.clone())
            .expect(Method::Get, "/groups/g2/extensions/", 200, record)
            // The run mark checks the group it found still exists.
            .expect(Method::Get, "/groups/g2?$select=id", 200, json!({"id": "g2"}))
            .expect(Method::Delete, "/groups/g2", 204, json!(null))
            .expect(Method::Delete, "deletedItems/g2", 204, json!(null));
        let report = remove_other(&lab, dyn_api(), &journal, &saved, None, "old999", |_| {}).await.unwrap();
        assert_eq!(report.removed, vec!["Entra group LAB-E7-old999".to_string()], "{report:?}");
        assert!(api.calls_matching(Method::Delete, "abc123").is_empty(), "this lab is never touched");
        // Lab old999 was marked as running in the tenant while its objects went.
        let marks = api.calls_matching(Method::Patch, "/groups/g2");
        assert!(!marks.is_empty(), "run mark written");
        // What lab old999's record says about its options and subscription is kept.
        for body in marks.iter().flatten() {
            assert_eq!(body["subscriptionId"], "sub-9", "{body}");
            assert!(!body["options"].as_str().unwrap_or_default().is_empty(), "{body}");
        }
    }

    #[test]
    fn find_leftovers_never_deletes_a_continued_labs_live_objects() {
        let (state, dir) = test_state();
        let mut lab = state.profiles.for_tenant("contoso.onmicrosoft.com").unwrap();
        lab.continued_from = Some("DESKTOP-1".into());
        let lab = state.profiles.upsert(lab).unwrap();
        let leftover = |kind: &str| engine::sweep::Leftover { kind: kind.into(), name: "x".into(), delete_url: Some("https://graph.microsoft.com/v1.0/groups/g".into()), purge_url: None, billable: false, held: false };
        let mut findings = engine::sweep::Findings { leftovers: vec![leftover("Entra group"), leftover("Intune policy")], ..Default::default() };
        hold_live_lab(&state, &lab.lab_id, &mut findings).unwrap();
        assert!(findings.leftovers.iter().all(|l| l.delete_url.is_none() && l.kind.contains("made for this lab on another computer")), "{:?}", findings.leftovers);
        // Once this computer has built the lab group, what the record misses is a real leftover.
        state.journal.record(&lab.lab_id, "lab-group", &engine::journal::Change::Created { label: "Group".into(), delete_url: "https://graph.microsoft.com/v1.0/groups/g1".into(), purge_url: None }).unwrap();
        let mut findings = engine::sweep::Findings { leftovers: vec![leftover("Intune policy")], ..Default::default() };
        hold_live_lab(&state, &lab.lab_id, &mut findings).unwrap();
        assert!(findings.leftovers[0].delete_url.is_some());
        std::fs::remove_dir_all(dir).ok();
    }

    #[tokio::test]
    async fn forget_always_works_keeps_the_record_and_says_what_stays_in_the_tenant() {
        let (state, dir) = test_state();
        let lab = state.profiles.upsert(state.profiles.for_tenant("contoso.onmicrosoft.com").unwrap()).unwrap();
        let empty = state.profiles.upsert(state.profiles.for_tenant("fabrikam.onmicrosoft.com").unwrap()).unwrap();
        let change = engine::journal::Change::Created { label: "Resource group rg-e7lab-x".into(), delete_url: "https://management.azure.com/subscriptions/s/resourcegroups/rg-e7lab-x".into(), purge_url: None };
        state.journal.record(&lab.lab_id, "resource-group", &change).unwrap();
        // Not signed in, resources still recorded: forgetting still works.
        let message = forget_here(&state, &lab.lab_id).await.unwrap();
        assert!(message.contains("the 1 change(s) the lab made stay there"), "{message}");
        assert!(message.contains(&format!("continues lab {}", lab.lab_id)), "{message}");
        assert_eq!(state.profiles.load().unwrap().len(), 1);
        assert_eq!(state.journal.open_entries(&lab.lab_id).unwrap().len(), 1, "the record stays, for when this computer continues the lab");
        assert!(forget_here(&state, &empty.lab_id).await.unwrap().ends_with("Nothing in the tenant changed."));
        assert!(state.profiles.load().unwrap().is_empty());
        assert!(forget_here(&state, &lab.lab_id).await.is_err(), "already forgotten");
        // Adding the tenant again continues the forgotten lab, as the message says.
        assert_eq!(state.profiles.for_tenant("contoso.onmicrosoft.com").unwrap().lab_id, lab.lab_id);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn help_links_cannot_launch_arbitrary_urls_or_commands() {
        assert!(validate_external_url("https://learn.microsoft.com/en-us/graph/overview").is_ok());
        assert!(validate_external_url("https://entra.microsoft.com/#view/Microsoft_AAD_IAM/TenantOverview.ReactView").is_ok());
        assert!(validate_external_url(updater::LATEST_PAGE).is_ok(), "the newest version can be downloaded by hand");
        for invalid in ["javascript:alert(1)", "file:///C:/Windows/System32/cmd.exe", "https://learn.microsoft.com.attacker.invalid", "https://attacker@learn.microsoft.com", "https://learn.microsoft.com:444/", "http://learn.microsoft.com/",
            "https://github.com/someone/else", "https://github.com/patrick-shim/ME7-LAB-HYDRATOR/blob/main/x", "http://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest", "https://github.com.attacker.invalid/patrick-shim/ME7-LAB-HYDRATOR/releases"] {
            assert!(validate_external_url(invalid).is_err(), "accepted {invalid}");
        }
    }

    #[test]
    fn every_step_portal_and_learn_link_is_openable() {
        for step in engine::steps::catalog() {
            let info = step.info();
            assert!(validate_external_url(info.learn_url).is_ok(), "{}", info.learn_url);
            if let Some(portal) = info.portal_url {
                assert!(validate_external_url(portal).is_ok(), "{portal}");
            }
        }
    }

    #[test]
    fn option_validation_rejects_injection_and_bad_values() {
        let good = default_options(Some("Europe/Madrid".into()));
        assert_eq!(good.time_zone, "Romance Standard Time", "a new lab starts in the computer's zone");
        assert!(validate_options(&good).is_ok());
        let mut bad = good.clone();
        bad.time_zone = String::new();
        assert!(validate_options(&bad).is_err(), "a lab with a VM needs a zone for its shutdown");
        bad.include_vm = false;
        assert!(validate_options(&bad).is_ok(), "a lab without a VM does not");
        let mut bad = good.clone();
        bad.time_zone = "Korea\"; rm".into();
        assert!(validate_options(&bad).is_err());
        for time in ["2400", "1960", "19:0"] {
            let mut bad = good.clone();
            bad.shutdown_time = time.into();
            assert!(validate_options(&bad).is_err(), "{time}");
        }
        let mut bad = good.clone();
        bad.region = "eastus2/../x".into();
        assert!(validate_options(&bad).is_err());
        let mut bad = good.clone();
        bad.vm_size = "Standard_D4s_v5'; drop".into();
        assert!(validate_options(&bad).is_err());
        let mut bad = good.clone();
        bad.personas = vec!["global-admin".into()];
        assert!(validate_options(&bad).is_err());
        let mut bad = good;
        bad.shutdown_time = "7pm".into();
        assert!(validate_options(&bad).is_err());
    }
}
