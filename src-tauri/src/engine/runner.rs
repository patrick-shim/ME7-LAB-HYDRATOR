//! Hydrate: the steps run in order, a failed step holds back only the steps
//! that need it, and a step that needs you waits until you have done it.

use super::errors::{access_lost, readable_message};
use super::journal::{Journal, StepState};
use super::{activity, ledger, preflight, secops, stop, Inspection, LabContext, Step, StepCtx, StepMode, NEEDS_PORTAL, SETTLING};
use crate::api::Api;
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepUpdate {
    pub step_id: String,
    pub state: StepState,
    pub message: String,
}

/// A step that a run found blocked for its own reason (a missing role or
/// license, Set up this tenant again) stays to do, with this before the
/// reason. It is your turn, not a failure: trying again changes nothing
/// until you fix the reason, and the steps that do not need it go on.
pub const BLOCKED: &str = "Blocked: ";

/// The steps a run left blocked, as (step id, reason).
pub fn blocked_steps(journal: &Journal, lab_id: &str) -> Result<Vec<(String, String)>, String> {
    Ok(journal
        .steps(lab_id)?
        .into_iter()
        .filter(|s| s.state == StepState::Pending)
        .filter_map(|s| s.message.strip_prefix(BLOCKED).map(|reason| (s.step_id.clone(), reason.to_owned())))
        .collect())
}

const INTERRUPTED: &str = "Interrupted: the app closed while this step ran. Choose Continue hydrating: it checks what already exists first, so nothing is made twice.";

/// Steps left "running" by an app that stopped mid-step become failed, so
/// they are retried instead of showing "Applying…" for ever.
pub fn mark_interrupted(journal: &Journal, lab_id: &str) -> Result<(), String> {
    for record in journal.steps(lab_id)? {
        if record.state == StepState::Running {
            journal.set_step(lab_id, &record.step_id, StepState::Failed, INTERRUPTED)?;
        }
    }
    Ok(())
}

/// Run steps in catalog order. A step that fails stops only the steps that
/// depend on it; the others go on, and the run ends with every failure. A step that
/// needs the user (a portal step, or one blocked by a missing role or license)
/// does not stop the run and is not a failure: steps that do not depend on it go
/// on, and those that do wait for it. Safe to call again: finished steps are
/// re-inspected and skipped, so a second run creates no duplicates.
pub async fn hydrate<F>(lab: &LabContext, api: &dyn Api, journal: &Journal, catalog: &[Box<dyn Step>], selected: &[String], mut notify: F) -> Result<(), String>
where
    F: FnMut(StepUpdate) + Send,
{
    // This run holds the lab: a step still marked running was cut off.
    // A stop asked for while the run was getting ready (sign-in, run mark)
    // still counts: the caller clears old requests when it takes the lab.
    mark_interrupted(journal, &lab.lab_id)?;
    let result = hydrate_steps(lab, api, journal, catalog, selected, &mut notify).await;
    // The run has stopped: the list below is written in full.
    stop::clear(&lab.lab_id);
    // Grants that carry no mark of their own go on the lab's list in the
    // tenant, so Dehydrate on another computer can find them.
    match ledger::remember(&lab.lab_id, api, journal).await {
        Ok(Some(note)) | Err(note) => activity::note(&lab.lab_id, "", &note),
        Ok(None) => {}
    }
    result
}

/// How many times, at the end of a run, a step is asked again while Microsoft
/// settles what it made. Each ask may wait a few minutes itself: a new model
/// deployment was seen to take about 20 minutes before agents could use it.
const SETTLE_ROUNDS: u32 = 4;
/// Said after a settling step's own words (each sentence is translated on its own).
const ASK_AT_END: &str = "The app asks again at the end of this run.";
const ASK_IN_A_MINUTE: &str = "Asking again in a minute.";
const ASK_ON_CONTINUE: &str = "Choose Continue hydrating to ask again.";
/// Said after a step's own words when Microsoft took the change but does not show it yet.
const NOT_SHOWN_YET: &str = "Microsoft accepted the change but does not show it yet. Choose Continue hydrating in a few minutes to check again.";

/// Writes a step's state and tells the pages. A stop asked for mid-step leaves
/// the step to build again, not failed.
fn record<F: FnMut(StepUpdate)>(journal: &Journal, lab_id: &str, notify: &mut F, step_id: &str, state: StepState, message: String) -> Result<(), String> {
    let state = if state == StepState::Failed && stop::is_stopped(&message) { StepState::Pending } else { state };
    journal.set_step(lab_id, step_id, state.clone(), &message)?;
    notify(StepUpdate { step_id: step_id.into(), state, message });
    Ok(())
}

async fn hydrate_steps<F>(lab: &LabContext, api: &dyn Api, journal: &Journal, catalog: &[Box<dyn Step>], selected: &[String], notify: &mut F) -> Result<(), String>
where
    F: FnMut(StepUpdate) + Send,
{
    // A failed step stops only the steps that depend on it; the rest go on.
    let mut failures: Vec<String> = Vec::new();
    // Steps whose change Microsoft is still settling: asked again at the end.
    let mut later: Vec<&dyn Step> = Vec::new();
    for step in catalog {
        let info = step.info();
        if !selected.is_empty() && !selected.iter().any(|s| s == info.id) {
            continue;
        }
        stop::check(&lab.lab_id, &format!("'{}'", info.title))?;
        let ctx = StepCtx { lab, api, journal, step_id: info.id };
        let mut update = |state: StepState, message: String| record(journal, &lab.lab_id, notify, info.id, state, message);
        let mut waiting_on = None;
        for dep in info.depends_on {
            if (selected.is_empty() || selected.iter().any(|s| s == dep)) && journal.step_state(&lab.lab_id, dep)? != StepState::Done {
                waiting_on = Some(*dep);
                break;
            }
        }
        if let Some(dep) = waiting_on {
            // Its prerequisite needs the user (or is not built yet): skip it, go on with the rest.
            // A step already built stays Done: it is not undone because something before it now waits.
            if journal.step_state(&lab.lab_id, info.id)? != StepState::Done {
                let title = catalog.iter().map(|s| s.info()).find(|i| i.id == dep).map_or(dep, |i| i.title);
                update(StepState::Pending, format!("Runs after '{title}'. Once that step is done, choose Continue hydrating to build it."))?;
            }
            continue;
        }
        let was = journal.step_state(&lab.lab_id, info.id)?;
        update(StepState::Running, "Checking current state…".into())?;
        let inspection = match step.inspect(&ctx).await {
            Ok(i) => i,
            Err(e) if e.starts_with("Missing lab value") => Inspection::Needed { changes: vec![] },
            Err(e) => {
                // A step built before stays built: only this check failed.
                if was == StepState::Done && !stop::is_stopped(&e) {
                    update(StepState::Done, format!("Built; could not check it again just now: {}", readable_message(&e)))?;
                } else {
                    update(StepState::Failed, e.clone())?;
                }
                if stop::is_stopped(&e) {
                    return Err(e);
                }
                if let Some(lost) = run_wide(&e, info.title) {
                    return Err(lost);
                }
                if was != StepState::Done {
                    failures.push(format!("{}: {}", info.title, readable_message(&e)));
                }
                continue;
            }
        };
        match inspection {
            Inspection::Done { evidence } => {
                if let Err(e) = step.found_done(&ctx, &evidence).await {
                    ctx.note(format!("Could not note this step as seen done ({e}); it is checked again next time."));
                }
                update(StepState::Done, evidence)?;
                continue;
            }
            Inspection::Blocked { reason } => {
                // Your turn, not a failure: the step stays to do with its reason,
                // and only the steps that need it wait.
                update(StepState::Pending, format!("{BLOCKED}{reason}"))?;
                // The pre-flight comes first: nothing has changed yet, and
                // nothing should while it is blocked.
                if info.id == preflight::STEP_ID {
                    return Err(reason);
                }
                continue;
            }
            Inspection::Needed { .. } => {}
        }
        if info.mode == StepMode::Guided {
            // Applied on every pass: it records the reminder Dehydrate gives
            // (once, since record() keeps one of each, and current when Lab
            // options changed it), and may work out from the tenant what to ask.
            let said = match step.apply(&ctx).await {
                Ok(said) => said,
                Err(e) => {
                    update(StepState::Failed, e.clone())?;
                    if stop::is_stopped(&e) {
                        return Err(e);
                    }
                    failures.push(format!("{}: {}", info.title, readable_message(&e)));
                    continue;
                }
            };
            let ask = if step.apply_asks() && !said.is_empty() {
                said
            } else if let Some(ask) = step.waiting_text() {
                ask.to_owned()
            } else if step.self_attested() {
                "Do this in the portal (the steps are below), then choose I've done it: Microsoft offers no way for the app to check it.".to_owned()
            } else {
                "Do this in the portal (the steps are below). The app checks every 20 seconds and marks it done by itself; then choose Continue hydrating for the steps that wait for it. Check now checks at once.".to_owned()
            };
            // Confirmed (I've done it, Check now) while this run looked at it: keep that.
            if let Some(confirmed) = journal.steps(&lab.lab_id)?.into_iter().find(|r| r.step_id == info.id && r.state == StepState::Done) {
                notify(StepUpdate { step_id: info.id.into(), state: StepState::Done, message: confirmed.message });
                continue;
            }
            update(StepState::WaitingForUser, ask)?;
            continue;
        }
        update(StepState::Running, "Applying…".into())?;
        let applied = match step.apply(&ctx).await {
            Ok(message) => message,
            Err(e) if e.starts_with(NEEDS_PORTAL) => {
                update(StepState::WaitingForUser, e[NEEDS_PORTAL.len()..].trim().to_owned())?;
                continue;
            }
            Err(e) if e.starts_with(SETTLING) => {
                update(StepState::Pending, format!("{} {ASK_AT_END}", e[SETTLING.len()..].trim()))?;
                later.push(step.as_ref());
                continue;
            }
            Err(e) => {
                update(StepState::Failed, e.clone())?;
                if stop::is_stopped(&e) {
                    return Err(e);
                }
                if let Some(lost) = run_wide(&e, info.title) {
                    return Err(lost);
                }
                failures.push(format!("{}: {}", info.title, readable_message(&e)));
                continue;
            }
        };
        update(StepState::Running, format!("{applied} Verifying…"))?;
        let verified = match verify_with_retry(step.as_ref(), &ctx).await {
            Ok(v) => v,
            Err(e) => {
                update(StepState::Failed, e.clone())?;
                if stop::is_stopped(&e) {
                    return Err(e);
                }
                failures.push(format!("{}: {}", info.title, readable_message(&e)));
                continue;
            }
        };
        if verified {
            update(StepState::Done, applied)?;
        } else {
            let message = format!("{applied} {NOT_SHOWN_YET}");
            update(StepState::Failed, message.clone())?;
            failures.push(format!("{}: {message}", info.title));
        }
    }
    for step in later {
        if let Some(failure) = settle(step, lab, api, journal, notify).await? {
            failures.push(failure);
        }
    }
    match failures.len() {
        0 => Ok(()),
        1 => Err(failures.remove(0)),
        n => Err(format!("{n} steps failed (the others went on): {}", failures.join(" | "))),
    }
}

/// A failure that every step after it would hit too: the network is gone or
/// the sign-in ended. The run stops at once with one message instead of
/// failing each remaining step in turn.
pub(crate) fn run_wide(error: &str, title: &str) -> Option<String> {
    access_lost(error).then(|| format!(
        "The network or your sign-in was lost at '{title}', so nothing after it was tried. Choose Continue hydrating once it is back (choose Sign in again on Connect if the app asks). {}",
        readable_message(error)
    ))
}

/// At the end of a run, asks a step again while Microsoft settles what it made,
/// up to SETTLE_ROUNDS times. Ok(Some(failure)) when it still did not work.
async fn settle<F>(step: &dyn Step, lab: &LabContext, api: &dyn Api, journal: &Journal, notify: &mut F) -> Result<Option<String>, String>
where
    F: FnMut(StepUpdate) + Send,
{
    let info = step.info();
    let ctx = StepCtx { lab, api, journal, step_id: info.id };
    for round in 1..=SETTLE_ROUNDS {
        stop::check(&lab.lab_id, &format!("'{}'", info.title))?;
        record(journal, &lab.lab_id, notify, info.id, StepState::Running, format!("Asking again ({round} of {SETTLE_ROUNDS})…"))?;
        let error = match step.apply(&ctx).await {
            Ok(applied) => {
                return match verify_with_retry(step, &ctx).await {
                    Ok(true) => record(journal, &lab.lab_id, notify, info.id, StepState::Done, applied).map(|_| None),
                    Ok(false) => {
                        let message = format!("{applied} {NOT_SHOWN_YET}");
                        record(journal, &lab.lab_id, notify, info.id, StepState::Failed, message.clone())?;
                        Ok(Some(format!("{}: {message}", info.title)))
                    }
                    Err(e) => {
                        record(journal, &lab.lab_id, notify, info.id, StepState::Failed, e.clone())?;
                        if stop::is_stopped(&e) {
                            return Err(e);
                        }
                        Ok(Some(format!("{}: {}", info.title, readable_message(&e))))
                    }
                };
            }
            Err(e) => e,
        };
        let settling = error.strip_prefix(SETTLING).map(|said| said.trim().to_owned());
        match settling {
            Some(said) if round < SETTLE_ROUNDS => {
                record(journal, &lab.lab_id, notify, info.id, StepState::Running, format!("{said} {ASK_IN_A_MINUTE}"))?;
                if let Err(stopped) = stop::pause(&lab.lab_id, super::POLL * 6).await {
                    record(journal, &lab.lab_id, notify, info.id, StepState::Pending, format!("{said} {ASK_ON_CONTINUE}"))?;
                    return Err(stopped);
                }
            }
            _ => {
                let message = settling.unwrap_or(error);
                record(journal, &lab.lab_id, notify, info.id, StepState::Failed, message.clone())?;
                if stop::is_stopped(&message) {
                    return Err(message);
                }
                if let Some(lost) = run_wide(&message, info.title) {
                    return Err(lost);
                }
                return Ok(Some(format!("{}: {}", info.title, readable_message(&message))));
            }
        }
    }
    Ok(None)
}

async fn verify_with_retry(step: &dyn Step, ctx: &StepCtx<'_>) -> Result<bool, String> {
    let deadline = tokio::time::Instant::now() + step.verify_timeout();
    let mut wait = Duration::from_secs(3);
    loop {
        if step.verify(ctx).await? {
            return Ok(true);
        }
        let now = tokio::time::Instant::now();
        if now >= deadline {
            return Ok(false);
        }
        // The last check falls on the deadline itself, not a full wait before it.
        stop::pause(&ctx.lab.lab_id, wait.min(deadline - now)).await?;
        wait = (wait * 2).min(Duration::from_secs(60));
    }
}

/// Check now (`done` false) or I've done it (`done` true) on a step that
/// waits for the user. Only "I've done it" records the user's word for steps
/// Microsoft offers no way to check. A step already done answers true and
/// stays as it is.
pub async fn confirm_guided(lab: &LabContext, api: &dyn Api, journal: &Journal, step: &dyn Step, done: bool) -> Result<bool, String> {
    let info = step.info();
    let ctx = StepCtx { lab, api, journal, step_id: info.id };
    let state = journal.step_state(&lab.lab_id, info.id)?;
    // Already done (confirmed earlier, here or elsewhere): asking again is
    // answered as such and changes nothing, so a script can repeat it.
    if state == StepState::Done {
        return Ok(true);
    }
    if state != StepState::WaitingForUser {
        return Err(format!("'{}' is not waiting for you yet. Choose Continue hydrating first.", info.title));
    }
    if info.mode != StepMode::Guided {
        // A step the app builds handed you a portal task (or an access it
        // could not give itself): it is done once the tenant shows the result.
        // Continue hydrating then builds whatever is left.
        return match step.inspect(&ctx).await {
            Ok(Inspection::Done { evidence }) => {
                journal.set_step(&lab.lab_id, info.id, StepState::Done, &evidence)?;
                Ok(true)
            }
            Ok(_) => Ok(false),
            Err(e) => Err(readable_message(&e)),
        };
    }
    if done && step.self_attested() {
        secops::attest(&ctx)?;
    }
    let ok = step.verify(&ctx).await?;
    if ok {
        journal.set_step(&lab.lab_id, info.id, StepState::Done, if step.self_attested() { "Confirmed by you." } else { "Verified." })?;
    } else {
        // Read again now, after the check's wait: a run may have moved the
        // step on meanwhile, and that stays. Keep the step's own instruction:
        // it is what the user must do.
        let current = journal.steps(&lab.lab_id)?.into_iter().find(|r| r.step_id == info.id);
        let moved_on = current.as_ref().is_some_and(|r| r.state != StepState::WaitingForUser);
        let keep = moved_on || current.as_ref().is_some_and(|r| !r.message.is_empty());
        if !keep {
            journal.set_step(&lab.lab_id, info.id, StepState::WaitingForUser, "Not visible yet. Finish the steps below; the app checks again every 20 seconds, or choose Check now in a few minutes.")?;
        }
    }
    Ok(ok)
}
