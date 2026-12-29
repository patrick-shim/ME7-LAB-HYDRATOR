//! Hydrate: the plan, the run, guided and portal steps, and the mark in the
//! tenant that a computer runs the lab.

use super::session::{ensure_write_access, signed_in, Purpose};
use crate::{activitylog, api, engine, lablock, portal, tenantlab};
use crate::api::Api;
use crate::engine::{LabContext, PlannedStep, StepInfo, StepUpdate};
use crate::engine::journal::StepRecord;
use crate::lablock::Work;
use crate::state::{end_automatic_check, engine_api, running_operation, AutomaticCheck, take_busy, AppState, Operation};
use serde_json::json;
use std::sync::Arc;
use tauri::{Emitter, State};

/// The commands that remove the lab's Front Door (a value: the sentence
/// around it is a text the window knows).
const FRONT_DOOR_COMMANDS: &str = "save-cost --yes, or dehydrate --yes --undo-tenant-wide juice-waf-home";

/// Before removing the tenant setup: reads the tenant once more, and refuses
/// while anything of the lab still costs money or a place could not be read,
/// since without the setup the app can no longer remove it. (Forgetting a lab
/// keeps its record, so it needs no such check.)
pub(crate) async fn refuse_if_billing(state: &AppState, lab_id: &str) -> Result<(), String> {
    let lab = lab_context(state, lab_id).await.map_err(|e| format!("Sign in to the lab first: before removing the tenant setup, the app checks that nothing of it still costs money ({e})."))?;
    let api = engine_api(state, lab_id, false);
    let findings = engine::sweep::still_billing(&lab, &api, &state.journal).await?;
    activitylog::write(lab_id, "check", "", &format!("Billing check before removing the tenant setup: {} billing, {} not checked", findings.leftovers.len(), findings.unchecked.len()));
    if !findings.leftovers.is_empty() {
        return Err(billing_refusal(&findings.leftovers));
    }
    if !findings.unchecked.is_empty() {
        return Err(format!("Not done: could not check {}. Try again when it can be read, before removing the tenant setup.", findings.unchecked.join("; ")));
    }
    Ok(())
}

/// Why the tenant setup is not removed yet, and what removes each thing that
/// still costs money: the lab's own cleanups, never one that cannot reach it.
pub(crate) fn billing_refusal(leftovers: &[engine::sweep::Leftover]) -> String {
    let names: Vec<String> = leftovers.iter().map(|l| l.label()).collect();
    let perception = leftovers.iter().any(|l| l.kind.contains("Perception"));
    let front_door = leftovers.iter().any(|l| l.kind == engine::sweep::FRONT_DOOR);
    let rest = leftovers.iter().any(|l| !l.kind.contains("Perception") && l.kind != engine::sweep::FRONT_DOOR);
    // Whole sentences, so the window can translate them.
    let mut how = vec![];
    if rest {
        how.push(format!("Remove it with Dehydrate lab or Remove leftovers (command line: {}) before removing the tenant setup.", "dehydrate, or sweep --remove --yes"));
    }
    if front_door {
        // Remove leftovers does not list Front Door: it is on the lab's
        // record, outside the lab's resource group.
        how.push(format!("Remove Front Door with Save cost, or with Dehydrate lab and Front Door set to Remove (command line: {}), before removing the tenant setup.", FRONT_DOOR_COMMANDS));
    }
    if perception {
        how.push("Turn Perception pay-as-you-go off in the Defender portal (Perception > Settings) before removing the tenant setup.".to_owned());
    }
    format!("Not done: still costs money: {}. {}", names.join("; "), how.join(" "))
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
pub(crate) fn step_catalog() -> Vec<StepInfo> {
    engine::steps::catalog().iter().map(|s| s.info()).collect()
}

#[tauri::command]
pub(crate) async fn plan_lab(lab_id: String, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<Vec<PlannedStep>, String> {
    let (lab, record) = crate::nextlab::planned(&state, lab_context(&state, &lab_id).await?).await?;
    // Read with the write token: inspections touch the same objects apply will.
    let api = engine_api(&state, &lab_id, true);
    engine::plan_with_progress(&lab, &api, record.as_ref().unwrap_or(&state.journal), &engine::steps::catalog(), |checked, total, title| {
        let _ = app.emit("plan-progress", json!({ "labId": lab_id, "checked": checked, "total": total, "title": title }));
    })
    .await
}

#[tauri::command]
pub(crate) async fn hydrate_lab(lab_id: String, cost_accepted_usd: Option<f64>, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<Vec<StepRecord>, String> {
    let lab_id = new_lab_if_removed(&state, &app, lab_id).await?;
    let _busy = take_busy(&state, &app, &lab_id, Work::Hydrate, format!("Hydrating lab {lab_id}")).await?;
    // The operator's decision, kept with the lab's log.
    match cost_accepted_usd {
        Some(usd) => activitylog::write(&lab_id, "decision", "", &format!("Hydrate started; monthly cost accepted in the window: about US${usd:.0}.")),
        None => activitylog::write(&lab_id, "decision", "", "Hydrate started."),
    }
    run_steps(&lab_id, &[], &app, &state).await
}

/// A Hydrate after a Dehydrate that removed the whole lab builds a new lab
/// with a new id (`nextlab`): the window follows it to that id, and the
/// log says why. Returns the id to hydrate. Only a whole Hydrate does this,
/// not a run of chosen steps (a retry, a scenario action).
async fn new_lab_if_removed(state: &AppState, app: &tauri::AppHandle, lab_id: String) -> Result<String, String> {
    // Something runs already: the Hydrate is refused as it is, by its own id.
    if state.busy.lock().map(|slot| slot.is_some()).unwrap_or(true) {
        return Ok(lab_id);
    }
    match crate::nextlab::before_hydrate(state, &lab_id).await? {
        Some(renamed) => {
            let _ = app.emit("lab-activity", serde_json::json!({ "stepId": "", "message": renamed.message }));
            let _ = app.emit(
                "lab-renamed",
                crate::commands::session::TenantLabNotice { from_lab: renamed.from, tenant_lab: renamed.to.clone(), continued: true, message: renamed.message },
            );
            Ok(renamed.to)
        }
        None => Ok(lab_id),
    }
}

/// Hydrate of just the chosen steps (hydrate --only, retry --step), in the window.
pub(super) async fn hydrate_only(lab_id: String, only: Vec<String>, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<Vec<StepRecord>, String> {
    let catalog = engine::steps::catalog();
    if let Some(unknown) = only.iter().find(|id| !catalog.iter().any(|s| s.info().id == id.as_str())) {
        return Err(format!("Unknown step {unknown}."));
    }
    let _busy = take_busy(&state, &app, &lab_id, Work::Hydrate, format!("Hydrating lab {lab_id}")).await?;
    activitylog::write(&lab_id, "decision", "", &format!("Hydrate started for these steps only: {}.", only.join(", ")));
    run_steps(&lab_id, &only, &app, &state).await
}

/// A Hydrate run of `selected` steps (all when empty), with the window's progress.
pub(super) async fn run_steps(lab_id: &str, selected: &[String], app: &tauri::AppHandle, state: &State<'_, AppState>) -> Result<Vec<StepRecord>, String> {
    let lab_id = lab_id.to_owned();
    let app = app.clone();
    let lab = lab_context(state, &lab_id).await?;
    ensure_write_access(state, &app, &lab_id, Purpose::Hydrate).await?;
    let mark = mark_run(state, &lab_id, "Hydrate").await?;
    if let Err(stopped) = engine::stop::check(&lab_id, engine::stop::Before::FirstStep) {
        engine::stop::clear(&lab_id);
        mark.end().await;
        return Err(stopped);
    }
    // Stop ends this run's waits too.
    let api = engine_api(state, &lab_id, true).stoppable();
    forget_left(&lab_id);
    let saved = || state.profiles.get(&lab_id).ok().and_then(|profile| profile.options);
    let result = engine::hydrate_asking(&lab, &saved, &api, &state.journal, &engine::steps::catalog(), selected, |update: StepUpdate| {
        activitylog::write(&lab_id, "step", &update.step_id, &format!("{:?}: {}", update.state, update.message));
        note_left(&lab_id, &update);
        let _ = app.emit("lab-progress", shown(update));
    })
    .await;
    forget_left(&lab_id);
    super::web_addresses::after_run(state, &lab).await;
    mark.end().await;
    if let Err(e) = &result {
        activitylog::write(&lab_id, engine::stop::log_kind(e), "", e);
    }
    let steps = state.journal.steps(&lab_id)?;
    result.map(|_| steps)
}

/// The steps the Hydrate running now left to you, by lab. A run does not come
/// back to a step it left to you, so a check or your word on one of these goes
/// in beside the run. A step only the journal shows waiting (left so by an
/// earlier run) is not here: this run may still reach it.
static LEFT_TO_YOU: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

fn note_left(lab_id: &str, update: &StepUpdate) {
    let Ok(mut left) = LEFT_TO_YOU.lock() else { return };
    left.retain(|(lab, step)| !(lab == lab_id && *step == update.step_id));
    if update.state == engine::journal::StepState::WaitingForUser {
        left.push((lab_id.to_owned(), update.step_id.clone()));
    }
}

fn forget_left(lab_id: &str) {
    if let Ok(mut left) = LEFT_TO_YOU.lock() {
        left.retain(|(lab, _)| lab != lab_id);
    }
}

fn left_to_you(lab_id: &str, step_id: &str) -> bool {
    LEFT_TO_YOU.lock().is_ok_and(|left| left.iter().any(|(lab, step)| lab == lab_id && step == step_id))
}

/// Whether a check, or your word, on a step of lab `lab_id` goes in beside
/// the operation that is running, and why not when it does not. `left`: the
/// step waits for you and the running Hydrate left it to you.
pub(super) fn beside_running(running: &Operation, lab_id: &str, left: bool) -> Result<(), String> {
    let this_lab = running.kind == Work::Hydrate && running.lab_id == lab_id;
    // A Hydrate of this lab passed this step, left it to you and does not come
    // back to it: your word (or a check) goes in beside the run, which holds
    // the lab, and the steps after it in the run can use it.
    if this_lab && left {
        return Ok(());
    }
    // Only a Hydrate of the lab's plan may still reach the step and leave it
    // to you. A scenario action runs one step of its own as a Hydrate, under
    // a label of its own: it never comes to this step, so "not yet" would not
    // be true of it. How a Hydrate's label starts is a mark, so a raw string.
    if this_lab && running.label.starts_with(r"Hydrating lab ") {
        return Err(format!("{} is running and has not left this step to you yet. When it shows Your turn, try again.", running.label));
    }
    Err(format!("{} is running. Try this again when it ends.", running.label))
}

#[tauri::command]
pub(crate) async fn verify_guided(lab_id: String, step_id: String, done: Option<bool>, automatic: Option<bool>, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<bool, String> {
    end_automatic_check(&state).await;
    let waits = state.journal.step_state(&lab_id, &step_id)? == engine::journal::StepState::WaitingForUser;
    let running = running_operation(&state);
    // Declared before the lock: it says it is over once the lab is free again.
    let check = (automatic == Some(true)).then(|| AutomaticCheck::start(&state));
    let _lock = match running {
        None => Some(lablock::acquire(&lab_id, Work::Other, &format!("Checking a step of lab {lab_id}"))?),
        Some(running) => {
            beside_running(&running, &lab_id, waits && left_to_you(&lab_id, &step_id))?;
            None
        }
    };
    let catalog = engine::steps::catalog();
    let step = catalog.iter().find(|s| s.info().id == step_id).ok_or("Unknown step.")?;
    let done = done.unwrap_or(false);
    let already = state.journal.step_state(&lab_id, &step_id)? == engine::journal::StepState::Done;
    let look = async {
        let lab = lab_context(&state, &lab_id).await?;
        let api = engine_api(&state, &lab_id, true);
        Ok::<_, String>(engine::confirm_guided(&lab, &api, &state.journal, step.as_ref(), done).await)
    };
    let result = match &check {
        None => look.await?,
        Some(check) => tokio::select! {
            result = look => result?,
            // The person started something: the next check looks again.
            () = check.ended.cancelled() => return Ok(false),
        },
    };
    if matches!(result, Ok(true)) && !already {
        // Every page (and a run's progress) shows it at once, without reading the tenant again.
        let message = state.journal.steps(&lab_id)?.into_iter().find(|r| r.step_id == step_id).map(|r| r.message).unwrap_or_default();
        let _ = app.emit("lab-progress", StepUpdate { step_id: step_id.clone(), state: engine::journal::StepState::Done, message });
    }
    // Every check and confirmation is in the lab's log, whoever asked for it.
    let what = if done { "I've done it" } else if automatic == Some(true) { "Automatic check" } else { "Check now" };
    let line = match &result {
        Ok(true) if already => format!("{what}: already done."),
        Ok(true) => format!("{what}: done."),
        Ok(false) => format!("{what}: not done yet."),
        Err(e) => format!("{what}: {e}"),
    };
    activitylog::write(&lab_id, "check", &step_id, &line);
    result
}

/// Steps the app can finish in its own Defender window.
const PORTAL_STEPS: &[&str] = &["defender-intune", "defender-portal", "defender-urbac", engine::exposure_graph::STEP];

/// Runs a portal-only step in the app's own Defender window, then re-checks
/// it through supported APIs and continues the step.
#[tauri::command]
pub(crate) async fn run_in_portal(lab_id: String, step_id: String, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<String, String> {
    if !PORTAL_STEPS.contains(&step_id.as_str()) {
        return Err("This step has no in-app portal action.".into());
    }
    let _busy = take_busy(&state, &app, &lab_id, Work::Portal, "Working in the Microsoft Defender portal".into()).await?;
    let lab = lab_context(&state, &lab_id).await?;
    let api = engine_api(&state, &lab_id, true);
    let easm = if step_id == engine::exposure_graph::STEP {
        let found = engine::exposure_graph::connection(&state.journal, &lab_id, &lab.subscription_id, &lab.options)?;
        Some(found.filter(|easm| easm.built).ok_or("The Defender EASM workspace is not ready yet. Choose Continue hydrating: its step makes it first.")?)
    } else {
        None
    };
    let connect_easm = |easm: &engine::exposure_graph::Connection, replace: Option<String>| portal::Action::ConnectEasm(portal::EasmWorkspace { id: easm.id(), name: easm.resource_name.clone(), replace });
    let action = if let Some(easm) = &easm {
        connect_easm(easm, None)
    } else if step_id == "defender-intune" {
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
        portal::Action::IntuneConnection | portal::Action::UnifiedRbac | portal::Action::ConnectEasm(_) => None,
    };
    let urbac = matches!(action, portal::Action::UnifiedRbac);
    let account = state.session.lock().await.as_ref().filter(|s| s.lab_id == lab_id).map(|s| s.info.user_principal_name.clone()).unwrap_or_default();
    let log = |line: &str| activitylog::write(&lab_id, "portal", &step_id, line);
    let tell = |stage: portal::Stage, waiting: bool| {
        let _ = app.emit("portal-progress", serde_json::json!({ "labId": lab_id, "stepId": step_id, "stage": stage, "waiting": waiting }));
    };
    let run = portal::Run { lab_id: &lab_id, tenant: &tenant, account: &account, log: &log, tell: &tell };
    // A stop asked of an earlier run is not for this one, nor this one's for the next.
    engine::stop::clear(&lab_id);
    let mut result = portal::run(&app, &run, action).await;
    // Another workspace is connected: replaced only when Azure no longer has it.
    let other = result.as_ref().ok().filter(|outcome| !outcome.ok).map(|outcome| outcome.other.clone()).unwrap_or_default();
    if let Some(easm) = easm.as_ref().filter(|_| !other.is_empty()) {
        if engine::exposure_graph::gone(&api, &lab, &other).await {
            activitylog::write(&lab_id, "portal", &step_id, "Exposure Management still names a Defender EASM workspace that was deleted. The app puts the lab's in its place.");
            result = portal::run(&app, &run, connect_easm(easm, Some(other))).await;
        }
    }
    engine::stop::clear(&lab_id);
    let outcome = match result {
        Ok(outcome) if outcome.ok => outcome,
        Ok(outcome) => {
            activitylog::write(&lab_id, "portal", &step_id, &format!("Not done: {}", outcome.message));
            if !outcome.detail.is_empty() {
                activitylog::write(&lab_id, "portal", &step_id, &format!("defender's reason: {}", outcome.detail));
            }
            if !outcome.fields.is_empty() {
                // Names only, never values: they show when Microsoft changed the answer.
                activitylog::write(&lab_id, "portal", &step_id, &format!(r"defender answer fields: {}", outcome.fields));
            }
            // Not made: the way by hand is open below it. Taken but not shown yet, or too soon: it only needs time.
            if let Some(held) = &outcome.held {
                held.keep(&state.journal, &lab_id)?;
                let _ = app.emit("portal-progress", serde_json::json!({ "labId": lab_id, "stepId": step_id, "stage": portal::Stage::Change, "waiting": false, "opensAt": held.opens_at() }));
            }
            let message = if outcome.changed || outcome.held.is_some() { outcome.message } else { [outcome.message.as_str(), "You can do it by hand with the steps below."].join(" ") };
            let _ = state.journal.set_step(&lab_id, &step_id, engine::journal::StepState::WaitingForUser, &message);
            return Err(format!("{NOT_CONFIRMED}{message}"));
        }
        Err(e) => {
            // Name the button this step shows: self-attested steps have I've done
            // it, the others Check now, both under Or do it yourself in the portal.
            let e = if !e.ends_with(portal::UNSURE) {
                e
            } else if urbac || easm.is_some() {
                format!("{e} If Defender shows the change, open Or do it yourself in the portal and choose I've done it; otherwise choose Do it for me to try again.")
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
    if let Some(easm) = &easm {
        easm.keep_seen(&state.journal, &lab_id)?;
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
pub(super) fn portal_result(journal: &engine::journal::Journal, lab_id: &str, step_id: &str, portal_message: String) -> Result<String, String> {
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

/// A step update as the window shows it: a failure in one readable
/// sentence with the next action (the activity log keeps Microsoft's words).
fn shown(mut update: StepUpdate) -> StepUpdate {
    if update.state == engine::journal::StepState::Failed {
        update.message = engine::readable_message(&update.message);
    }
    update
}

/// The lab runs on this computer from now until `end`: marked in the tenant
/// (see `tenantlab`), so another computer of the owner waits instead of
/// working on the same lab. Refuses while another computer runs it.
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
/// refused, with the way on, as at sign-in (`continue_tenant_lab`). Refused
/// too when that could not be read (see [`tenantlab::unread`]).
pub(crate) async fn refuse_second_lab(state: &AppState, api: &dyn Api, lab_id: &str, default_domain: &str) -> Result<(), String> {
    let owner = match tenantlab::owner(api, default_domain).await {
        Ok(Some(owner)) => owner,
        Ok(None) => return Ok(()),
        Err(e) => return tenantlab::unread(lab_id, &e),
    };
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
