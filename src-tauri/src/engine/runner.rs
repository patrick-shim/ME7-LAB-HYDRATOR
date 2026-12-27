//! Hydrate: the steps run in order, a failed step holds back only the steps
//! that need it, and a step that needs you waits until you have done it.

use super::errors::{access_lost, closed, readable_message};
use super::journal::{Journal, StepState};
use super::plan::unfinished_read;
use super::{activity, ledger, preflight, secops, stop, web_addresses, Inspection, LabContext, LabOptions, Step, StepCtx, StepInfo, StepMode, NEEDS_PORTAL, SETTLING};
use crate::api::Api;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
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
/// they are retried instead of showing "Applying…" for ever. Those that run
/// was to ask again at its end say what asks now.
pub fn mark_interrupted(journal: &Journal, lab_id: &str) -> Result<(), String> {
    for record in journal.steps(lab_id)? {
        if record.state == StepState::Running {
            journal.set_step(lab_id, &record.step_id, StepState::Failed, INTERRUPTED)?;
        } else if let Some(said) = record.message.strip_suffix(ASK_AT_END) {
            journal.set_step(lab_id, &record.step_id, record.state, &format!("{said}{ASK_ON_CONTINUE}"))?;
        }
    }
    Ok(())
}

/// Run steps in catalog order. A step that fails stops only the steps that
/// depend on it; the others go on, and the run ends with every failure. A step that
/// needs the user (a portal step, or one blocked by a missing role or license)
/// does not stop the run and is not a failure: steps that do not depend on it go
/// on, and those that do wait for it. Safe to call again: finished steps are
/// looked at together first and passed over while they are in place, so a
/// second run goes straight to what is left and creates no duplicates.
pub async fn hydrate<F>(lab: &LabContext, api: &dyn Api, journal: &Journal, catalog: &[Box<dyn Step>], selected: &[String], notify: F) -> Result<(), String>
where
    F: FnMut(StepUpdate) + Send,
{
    hydrate_asking(lab, &|| None, api, journal, catalog, selected, notify).await
}

/// The lab's saved options as they are now, for a run that is going.
pub type Saved<'a> = &'a (dyn Fn() -> Option<LabOptions> + Sync);

/// [`hydrate`], which also takes the answer about your domain given while it
/// runs: the steps that waited for it are then built by the same run.
pub async fn hydrate_asking<F>(lab: &LabContext, saved: Saved<'_>, api: &dyn Api, journal: &Journal, catalog: &[Box<dyn Step>], selected: &[String], mut notify: F) -> Result<(), String>
where
    F: FnMut(StepUpdate) + Send,
{
    // This run holds the lab: a step still marked running was cut off.
    // A stop asked for while the run was getting ready (sign-in, run mark)
    // still counts: the caller clears old requests when it takes the lab.
    mark_interrupted(journal, &lab.lab_id)?;
    let result = hydrate_steps(lab, saved, api, journal, catalog, selected, &mut notify).await;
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
/// Said once the last round still did not work: only then is the button the user's next step.
const ASK_LATER: &str = "Choose Continue hydrating in a few minutes to ask again.";
/// Said after a step's result while the run checks the change. A text of its
/// own: the window shows a result of several sentences one sentence at a
/// time, and this word is then the last of them. A result that is a list
/// with no full stop of its own ("A: already held; B: assigned") gets one
/// before it, so the word never reads as part of the list's last item.
const VERIFYING: &str = "Verifying…";
/// Said after a step's own words when Microsoft took the change but does not show it yet.
const NOT_SHOWN_YET: &str = "Microsoft accepted the change but does not show it yet. Choose Continue hydrating in a few minutes to check again.";

/// A step's result as it stands before [`VERIFYING`]: closed as a sentence,
/// unless it ends in a closing quote, as the weather check's does (it ends
/// with the agent's answer in quotes). The window ends a sentence at a
/// closing quote already, and with a full stop after the quote it would no
/// longer find that sentence's text.
fn before_verifying(applied: &str) -> String {
    let applied = applied.trim();
    if applied.ends_with(['"', '”']) {
        applied.to_owned()
    } else {
        closed(applied)
    }
}

/// Writes a step's state and tells the pages. A stop asked for mid-step leaves
/// the step to build again, not failed; after a take-over its row says why
/// (the other computer and what to do), not where this run was.
fn record<F: FnMut(StepUpdate)>(journal: &Journal, lab_id: &str, notify: &mut F, step_id: &str, state: StepState, message: String) -> Result<(), String> {
    let stopped = state == StepState::Failed && stop::is_stopped(&message);
    let state = if stopped { StepState::Pending } else { state };
    let message = if stopped { stop::step_message(&message).to_owned() } else { message };
    journal.set_step(lab_id, step_id, state.clone(), &message)?;
    notify(StepUpdate { step_id: step_id.into(), state, message });
    Ok(())
}

/// What the log says while the steps built before are looked at together.
const BUILT_FIRST: &str = "Checking what is already built, all at once. The run then goes on with what is left.";
const BUILT_LAST: &str = "Checking once more that everything built before is still in place.";

/// How often a run looks back at the steps it left to you: between its
/// steps, and while a step waits on Microsoft.
const LOOK_BACK: Duration = Duration::from_secs(60);

/// What a portal step asks when the app can check it, each sentence a text
/// of its own. Who checks depends on the run. While one is going, only the
/// run does (the window's own check waits for the run to end): between two
/// of its steps. Inside a step it looks only every [`LOOK_BACK`] while one
/// of the few steps whose mode is Wait is in hand, and not even then when
/// that step is built after a step you finished; every other step, however
/// long it takes (Front Door's certificate can take an hour), is not
/// looked into. So the sentence promises the look between steps alone and
/// says that a long step delays it. After the run, the window's Hydrate
/// page checks, every 20 seconds.
const CHECKED_ASK: [&str; 4] = [
    "Do this in the portal (the steps are below).",
    "The app checks it by itself and marks it done: a run that is still going looks at it between its steps, so a long step can delay that, and the Hydrate page checks every 20 seconds once the run has ended.",
    "A run that is still going then builds the steps that wait for it; once it has ended, choose Continue hydrating.",
    "Check now checks at once.",
];

/// What a check that saw nothing yet leaves on a waiting step that has no
/// words of its own, each sentence a text of its own. It gives no interval:
/// how often the app checks depends on whether a run is going.
const NOT_VISIBLE_YET: &str = concat!("Not done yet.", " ", "Finish the steps below; the app checks again by itself, or choose Check now in a few minutes.");

#[cfg(test)]
thread_local! {
    /// A test's own interval, so it does not wait a minute.
    pub(crate) static LOOK_BACK_IN_TEST: std::cell::Cell<Option<Duration>> = const { std::cell::Cell::new(None) };
}

fn look_back_every() -> Duration {
    #[cfg(test)]
    if let Some(every) = LOOK_BACK_IN_TEST.with(std::cell::Cell::get) {
        return every;
    }
    LOOK_BACK
}

/// One run, from step to step.
struct Run<'a, F> {
    /// The lab, with the answers taken since the run began.
    lab: Arc<LabContext>,
    saved: Saved<'a>,
    api: &'a dyn Api,
    journal: &'a Journal,
    catalog: &'a [Box<dyn Step>],
    selected: &'a [String],
    notify: &'a mut F,
    /// A failed step stops only the steps that depend on it; the rest go on.
    failures: Vec<String>,
    /// Steps whose change Microsoft is still settling: asked again at the end.
    later: Vec<&'a dyn Step>,
    /// Steps passed by because a step they need was not done yet: this run
    /// builds them as soon as it is.
    passed: Vec<&'a dyn Step>,
    /// Steps left to you that the app can check itself.
    asked: Vec<&'a dyn Step>,
    /// Built steps the tenant showed in place when the run began.
    in_place: Vec<&'static str>,
    /// The steps built when the run began: one you confirm meanwhile is not
    /// among them, and your word on it stands.
    built_at_start: Vec<&'static str>,
    /// Steps whose turn has come in this run.
    met: Vec<&'static str>,
    /// Steps this run went on with, so what needs them is looked at anew.
    worked_on: Vec<&'static str>,
    /// How often those are checked, and when they last were.
    every: Duration,
    looked: tokio::time::Instant,
    /// What ends the run, met while a waiting step looked back (lost
    /// access, a block that ends a run): the step in hand is let finish
    /// first, then the run ends with it, as it would between two steps.
    ended: Option<String>,
}

async fn hydrate_steps<F>(lab: &LabContext, saved: Saved<'_>, api: &dyn Api, journal: &Journal, catalog: &[Box<dyn Step>], selected: &[String], notify: &mut F) -> Result<(), String>
where
    F: FnMut(StepUpdate) + Send,
{
    let mut run = Run {
        lab: Arc::new(lab.clone()),
        saved,
        api,
        journal,
        catalog,
        selected,
        notify,
        failures: Vec::new(),
        later: Vec::new(),
        passed: Vec::new(),
        asked: Vec::new(),
        in_place: Vec::new(),
        built_at_start: Vec::new(),
        met: Vec::new(),
        worked_on: Vec::new(),
        every: look_back_every(),
        looked: tokio::time::Instant::now(),
        ended: None,
    };
    if !run.chosen(preflight::STEP_ID) && catalog.iter().any(|s| s.info().id == preflight::STEP_ID) {
        preflight::ask_about_tenant(&StepCtx { lab, api, journal, step_id: preflight::STEP_ID }).await?;
    }
    let ended = run.all(catalog).await;
    run.leave_for_later()?;
    ended?;
    match run.failures.len() {
        0 => Ok(()),
        1 => Err(run.failures.remove(0)),
        n => Err(format!("{n} steps failed (the others went on): {}", run.failures.join(" | "))),
    }
}

impl<'a, F> Run<'a, F>
where
    F: FnMut(StepUpdate) + Send,
{
    /// The steps built before, all looked at together, then every step in
    /// turn, then the ones that waited. Err when the run ends before that: a
    /// stop, lost access or a blocked pre-flight.
    async fn all(&mut self, catalog: &'a [Box<dyn Step>]) -> Result<(), String> {
        let mut looked_at_built = false;
        for step in catalog {
            if !self.chosen(step.info().id) {
                continue;
            }
            // After the pre-flight, which says whether this tenant is the
            // right one at all.
            if !looked_at_built && step.info().id != preflight::STEP_ID {
                looked_at_built = true;
                self.built_at_start = self.built_before()?.iter().map(|step| step.info().id).collect();
                self.look_at_built(BUILT_FIRST).await?;
            }
            // What you finished while the run worked: the steps that waited for
            // it are built now, not at the next Continue hydrating.
            self.look_back(false).await?;
            self.step(step.as_ref(), true).await?;
            if let Some(ended) = self.ended.take() {
                return Err(ended);
            }
        }
        // Before the run ends: the steps that can be built by now, what
        // Microsoft was still settling, and one last look at the steps passed
        // over, which can start both again.
        let mut last_look = false;
        loop {
            let built = self.look_back(false).await?;
            let settling = self.later.len();
            if !built && settling == 0 {
                if last_look || !self.look_again_at_built().await? {
                    return Ok(());
                }
                last_look = true;
            }
            for _ in 0..settling {
                // Off the list once it is settled: a stop leaves it on.
                let step = self.later[0];
                self.settle(step).await?;
                self.later.remove(0);
            }
        }
    }

    /// The steps of this run built before it, which it has not worked on.
    fn built_before(&self) -> Result<Vec<&'a dyn Step>, String> {
        let mut built: Vec<&'a dyn Step> = Vec::new();
        for step in self.catalog {
            let id = step.info().id;
            if id != preflight::STEP_ID && self.chosen(id) && !self.worked_on.contains(&id) && self.journal.step_state(&self.lab.lab_id, id)? == StepState::Done {
                built.push(step.as_ref());
            }
        }
        Ok(built)
    }

    /// Reads the steps built before all at once, as the plan does: a run
    /// goes straight to what is left. One that is in place stays done and is
    /// passed over in its turn; one that is not, or could not be read, is
    /// left to its turn, where it is read by itself. Reading changes nothing.
    async fn look_at_built(&mut self, say: &str) -> Result<(), String> {
        let (lab, api, journal) = (self.lab.clone(), self.api, self.journal);
        let lab = lab.as_ref();
        let built = self.built_before()?;
        self.in_place.clear();
        if built.is_empty() {
            return Ok(());
        }
        stop::check(&lab.lab_id, stop::Before::Step(built[0].info().title))?;
        activity::note(&lab.lab_id, "", say);
        let reads = built.iter().map(|step| async move {
            let ctx = StepCtx { lab, api, journal, step_id: step.info().id };
            let found = tokio::time::timeout(step.inspect_timeout(), step.inspect(&ctx)).await;
            let Ok(Ok(Inspection::Done { evidence })) = found else { return None };
            Some(evidence)
        });
        let found = futures_util::future::join_all(reads).await;
        // What a step noted anew here, and the steps after it read before that.
        let mut noted: Vec<&str> = Vec::new();
        for (step, evidence) in built.iter().zip(found) {
            let Some(evidence) = evidence else { continue };
            let info = step.info();
            let id = info.id;
            if info.depends_on.iter().any(|dep| noted.contains(dep)) {
                continue;
            }
            let before = journal.outputs(&lab.lab_id)?;
            if step.found_done(&StepCtx { lab, api, journal, step_id: id }, &evidence).await.is_err() {
                continue;
            }
            if journal.outputs(&lab.lab_id)? != before {
                noted.push(id);
            }
            // Left as it is when it changed meanwhile (a check in the window).
            if journal.step_state(&lab.lab_id, id)? == StepState::Done {
                self.update(id, StepState::Done, evidence)?;
                self.in_place.push(id);
            }
        }
        Ok(())
    }

    /// Whether this step's turn is over already: it was in place when the run
    /// began, and the run went on with nothing it needs.
    fn still_in_place(&self, info: &StepInfo) -> bool {
        self.in_place.contains(&info.id) && !info.depends_on.iter().any(|dep| self.worked_on.contains(dep))
    }

    /// A run that built something looks once more, all at once, at the steps
    /// it passed over: what it built may have touched one that does not name
    /// it as needed, and one that was not in place may have waited for a step
    /// that is done by now. Such a step gets its turn now, and so does one that
    /// needs a step built again here. Whether anything was built.
    async fn look_again_at_built(&mut self) -> Result<bool, String> {
        let mut passed_over = self.built_before()?;
        passed_over.retain(|step| self.built_at_start.contains(&step.info().id));
        if self.worked_on.is_empty() || passed_over.is_empty() {
            return Ok(false);
        }
        self.look_at_built(BUILT_LAST).await?;
        let before = self.worked_on.len();
        for step in passed_over {
            let info = step.info();
            let id = info.id;
            let needs_what_changed = info.depends_on.iter().any(|dep| self.worked_on[before..].contains(dep));
            if !self.worked_on.contains(&id) && (needs_what_changed || !self.in_place.contains(&id)) {
                self.step(step, true).await?;
                if let Some(ended) = self.ended.take() {
                    return Err(ended);
                }
            }
        }
        Ok(self.worked_on.len() > before)
    }

    /// A run that ended early does not ask again what Microsoft was still
    /// settling: those steps say what does.
    fn leave_for_later(&mut self) -> Result<(), String> {
        for step in std::mem::take(&mut self.later) {
            let id = step.info().id;
            let said = self.journal.steps(&self.lab.lab_id)?.into_iter().find(|r| r.step_id == id).map(|r| r.message).unwrap_or_default();
            if let Some(said) = said.strip_suffix(ASK_AT_END) {
                self.update(id, StepState::Pending, format!("{said}{ASK_ON_CONTINUE}"))?;
            }
        }
        Ok(())
    }

    fn update(&mut self, step_id: &str, state: StepState, message: String) -> Result<(), String> {
        record(self.journal, &self.lab.lab_id, self.notify, step_id, state, message)
    }

    /// Whether this run builds the step (all of them, unless some were named).
    fn chosen(&self, step_id: &str) -> bool {
        self.selected.is_empty() || self.selected.iter().any(|s| s == step_id)
    }

    /// The first step this one needs that is not done.
    fn waits_for(&self, info: &StepInfo) -> Result<Option<&'static str>, String> {
        for dep in info.depends_on {
            if self.chosen(dep) && self.journal.step_state(&self.lab.lab_id, dep)? != StepState::Done {
                return Ok(Some(*dep));
            }
        }
        Ok(None)
    }

    /// One step: checked, built where needed, verified. A failure stays with
    /// the step and the run goes on; Err ends the run (a stop, lost access,
    /// a blocked pre-flight).
    async fn step(&mut self, step: &'a dyn Step, look_back: bool) -> Result<(), String> {
        let (lab, api, journal) = (self.lab.clone(), self.api, self.journal);
        let lab = lab.as_ref();
        let info = step.info();
        stop::check(&lab.lab_id, stop::Before::Step(info.title))?;
        self.met.push(info.id);
        let ctx = StepCtx { lab, api, journal, step_id: info.id };
        if web_addresses::waits(&ctx)? {
            // Only this step, and what needs it, waits for your domain.
            self.update(info.id, StepState::Pending, web_addresses::WAITS.into())?;
            self.passed.push(step);
            return Ok(());
        }
        if let Some(dep) = self.waits_for(&info)? {
            // Its prerequisite needs the user (or is not built yet): pass it by, go on with the rest.
            // A step already built stays Done: it is not undone because something before it now waits.
            if journal.step_state(&lab.lab_id, info.id)? != StepState::Done {
                let title = self.catalog.iter().map(|s| s.info()).find(|i| i.id == dep).map_or(dep, |i| i.title);
                self.update(info.id, StepState::Pending, format!("Runs after '{title}'. A run that is still going builds it once that step is done; once it has ended, choose Continue hydrating."))?;
                self.passed.push(step);
            }
            return Ok(());
        }
        if self.still_in_place(&info) {
            return Ok(());
        }
        let was = journal.step_state(&lab.lab_id, info.id)?;
        self.update(info.id, StepState::Running, "Checking current state…".into())?;
        let inspection = match crate::notices::hold(info.id, step.inspect(&ctx).await).and_then(|found| found.settled(was == StepState::Done && info.mode == StepMode::Guided)) {
            Ok(i) => i,
            Err(e) if e.starts_with("Missing lab value") => Inspection::Needed { changes: vec![] },
            // A step built before stays built: only this check failed, or the
            // run stopped before it could look.
            Err(e) if was == StepState::Done => {
                let said = if stop::is_stopped(&e) { "Built. Not checked again, because the run stopped first.".into() } else { super::unchecked(&readable_message(&e)) };
                self.update(info.id, StepState::Done, said)?;
                return ends_run(&info, e).map(|_| ());
            }
            Err(e) => return self.fail(&info, e),
        };
        match inspection {
            Inspection::Done { evidence } => {
                if let Err(e) = step.found_done(&ctx, &evidence).await {
                    ctx.note(format!("Could not note this step as seen done ({e}); it is checked again next time."));
                }
                return self.update(info.id, StepState::Done, evidence);
            }
            Inspection::Blocked { reason } => {
                // Your turn, not a failure: the step stays to do with its reason,
                // and only the steps that need it wait.
                self.update(info.id, StepState::Pending, format!("{BLOCKED}{reason}"))?;
                // The pre-flight comes first: nothing has changed yet, and
                // nothing should while it is blocked.
                if info.id == preflight::STEP_ID || step.block_ends_run(&reason) {
                    return Err(reason);
                }
                return Ok(());
            }
            Inspection::Needed { .. } | Inspection::Unread { .. } => {}
        }
        if info.mode == StepMode::Guided {
            // Applied on every pass: it records the reminder Dehydrate gives
            // (once, since record() keeps one of each, and current when Lab
            // options changed it), and may work out from the tenant what to ask.
            let said = match step.apply(&ctx).await {
                Ok(said) => said,
                Err(e) => return self.fail(&info, e),
            };
            let ask = if step.apply_asks() && !said.is_empty() {
                said
            } else if let Some(ask) = step.waiting_text() {
                ask.to_owned()
            } else if step.self_attested() {
                "Do this in the portal (the steps are below), then choose I've done it: Microsoft offers no way for the app to check it.".to_owned()
            } else {
                CHECKED_ASK.join(" ")
            };
            // Confirmed (I've done it, Check now) while this run looked at it: keep that.
            if let Some(confirmed) = journal.steps(&lab.lab_id)?.into_iter().find(|r| r.step_id == info.id && r.state == StepState::Done) {
                (self.notify)(StepUpdate { step_id: info.id.into(), state: StepState::Done, message: confirmed.message });
                return Ok(());
            }
            self.update(info.id, StepState::WaitingForUser, ask)?;
            if !step.self_attested() {
                self.asked.push(step);
            }
            return Ok(());
        }
        self.worked_on.push(info.id);
        self.update(info.id, StepState::Running, "Applying…".into())?;
        let applied = match self.apply(step, &ctx, look_back).await {
            Ok(message) => message,
            Err(e) if e.starts_with(NEEDS_PORTAL) => {
                self.update(info.id, StepState::WaitingForUser, e[NEEDS_PORTAL.len()..].trim().to_owned())?;
                self.asked.push(step);
                return Ok(());
            }
            Err(e) if e.starts_with(SETTLING) => {
                self.update(info.id, StepState::Pending, format!("{} {ASK_AT_END}", e[SETTLING.len()..].trim()))?;
                self.later.push(step);
                return Ok(());
            }
            Err(e) => return self.fail(&info, e),
        };
        self.update(info.id, StepState::Running, format!("{} {VERIFYING}", before_verifying(&applied)))?;
        self.verify(step, &ctx, applied).await
    }

    /// Whether Microsoft shows the change a step made: done when it does.
    async fn verify(&mut self, step: &dyn Step, ctx: &StepCtx<'_>, applied: String) -> Result<(), String> {
        let info = step.info();
        match verify_with_retry(step, ctx).await {
            Ok(true) => self.update(info.id, StepState::Done, applied),
            Ok(false) => self.fail(&info, format!("{applied} {NOT_SHOWN_YET}")),
            Err(e) => self.fail(&info, e),
        }
    }

    /// At the end of a run, asks a step again while Microsoft settles what it
    /// made, up to SETTLE_ROUNDS times.
    async fn settle(&mut self, step: &dyn Step) -> Result<(), String> {
        let info = step.info();
        let lab = self.lab.clone();
        let ctx = StepCtx { lab: lab.as_ref(), api: self.api, journal: self.journal, step_id: info.id };
        let mut round = 0;
        loop {
            round += 1;
            stop::check(&self.lab.lab_id, stop::Before::Step(info.title))?;
            self.update(info.id, StepState::Running, format!("Asking again ({round} of {SETTLE_ROUNDS})…"))?;
            let error = match step.apply(&ctx).await {
                Ok(applied) => return self.verify(step, &ctx, applied).await,
                Err(e) => e,
            };
            let Some(said) = error.strip_prefix(SETTLING).map(str::trim) else {
                return self.fail(&info, error);
            };
            if round == SETTLE_ROUNDS {
                return self.fail(&info, format!("{said} {ASK_LATER}"));
            }
            self.update(info.id, StepState::Running, format!("{said} {ASK_IN_A_MINUTE}"))?;
            if let Err(stopped) = stop::pause(&self.lab.lab_id, super::POLL * 6).await {
                self.update(info.id, StepState::Pending, format!("{said} {ASK_ON_CONTINUE}"))?;
                return Err(stopped);
            }
        }
    }

    /// The step failed. The failure stays with it and the run goes on,
    /// unless it ends the run.
    fn fail(&mut self, info: &StepInfo, error: String) -> Result<(), String> {
        self.update(info.id, StepState::Failed, error.clone())?;
        let error = ends_run(info, error)?;
        self.failures.push(format!("{}: {}", info.title, readable_message(&error)));
        Ok(())
    }

    /// Makes the step's change. A step that waits on Microsoft can take an
    /// hour: meanwhile the run looks back every minute, so a step you finish
    /// in a portal, and the steps that waited for it, do not wait for this one.
    async fn apply(&mut self, step: &'a dyn Step, ctx: &StepCtx<'_>, look_back: bool) -> Result<String, String> {
        if !look_back || step.info().mode != StepMode::Wait {
            return step.apply(ctx).await;
        }
        let apply = step.apply(ctx);
        tokio::pin!(apply);
        let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + self.every, self.every);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut looking = true;
        loop {
            tokio::select! {
                result = &mut apply => return result,
                _ = tick.tick(), if looking => {
                    if let Err(e) = self.look_back(true).await {
                        // Looking back fails only with what ends a run. A stop is
                        // met by the step in hand itself. Anything else is kept:
                        // the step in hand finishes, then the run ends with it,
                        // so its words ("nothing after it was tried") stay true.
                        looking = false;
                        if !stop::is_stopped(&e) {
                            self.ended = Some(e);
                        }
                    }
                }
            }
        }
    }

    /// Takes what you said about your domain since the run began. The steps
    /// about it that the run has met get their turn again, in order.
    fn take_answer(&mut self) -> Result<(), String> {
        let Some(saved) = (self.saved)() else { return Ok(()) };
        let mut lab = self.lab.as_ref().clone();
        if !web_addresses::take_answer(&mut lab.options, &saved) {
            return Ok(());
        }
        self.lab = Arc::new(lab);
        let said = if saved.no_domain { "The lab goes on without a domain." } else { "Your domain is there: the steps that waited for it are built now." };
        activity::note(&self.lab.lab_id, "", said);
        let mut again: Vec<&'a dyn Step> = Vec::new();
        for step in self.catalog {
            let id = step.info().id;
            if !web_addresses::is_about_domain(id) || !self.met.contains(&id) {
                continue;
            }
            let record = self.journal.steps(&self.lab.lab_id)?.into_iter().find(|r| r.step_id == id);
            let open = record.is_none_or(|r| matches!(r.state, StepState::Pending | StepState::WaitingForUser) || (r.state == StepState::Done && super::plan::skipped_by_options(&r.message)));
            if open {
                self.journal.set_step(&self.lab.lab_id, id, StepState::Pending, "")?;
                again.push(step.as_ref());
            }
        }
        let ids: Vec<&str> = again.iter().map(|step| step.info().id).collect();
        self.asked.retain(|step| !ids.contains(&step.info().id));
        self.passed.retain(|step| !ids.contains(&step.info().id));
        self.in_place.retain(|id| !ids.contains(id));
        self.passed.extend(again);
        Ok(())
    }

    /// Looks back at the steps this run went past. A step left to you that
    /// the tenant now shows done is marked done: asked once per interval, or
    /// `now`. Steps that waited only for steps that are done now are built.
    /// Ok(true) when it built any.
    async fn look_back(&mut self, now: bool) -> Result<bool, String> {
        self.take_answer()?;
        let (lab, api, journal) = (self.lab.clone(), self.api, self.journal);
        let lab = lab.as_ref();
        if now || self.looked.elapsed() >= self.every {
            for step in std::mem::take(&mut self.asked) {
                let info = step.info();
                // Done meanwhile (your word or a check in the window), or changed: nothing to ask.
                if journal.step_state(&lab.lab_id, info.id)? != StepState::WaitingForUser {
                    continue;
                }
                if stop::requested(&lab.lab_id) {
                    self.asked.push(step);
                    continue;
                }
                match confirm_guided(lab, api, journal, step, false).await {
                    Ok(true) => {
                        let message = journal.steps(&lab.lab_id)?.into_iter().find(|r| r.step_id == info.id).map(|r| r.message).unwrap_or_default();
                        activity::note(&lab.lab_id, info.id, &format!("'{}' is done now: the run goes on with the steps that waited for it.", info.title));
                        (self.notify)(StepUpdate { step_id: info.id.into(), state: StepState::Done, message });
                    }
                    _ => self.asked.push(step),
                }
            }
            self.looked = tokio::time::Instant::now();
        }
        let mut built = false;
        loop {
            let mut ready = None;
            for (at, step) in self.passed.iter().enumerate() {
                let info = step.info();
                let ctx = StepCtx { lab, api, journal, step_id: info.id };
                if journal.step_state(&lab.lab_id, info.id)? == StepState::Pending && self.waits_for(&info)?.is_none() && !web_addresses::waits(&ctx)? {
                    ready = Some(at);
                    break;
                }
            }
            let Some(at) = ready else { break };
            let step = self.passed.remove(at);
            // Boxed: a step looks back while it waits, and looking back runs steps.
            Box::pin(self.step(step, false)).await?;
            built = true;
        }
        Ok(built)
    }
}

/// Err when a step's failure ends the whole run: a stop, or lost access.
/// Otherwise the failure, which is the step's own.
fn ends_run(info: &StepInfo, error: String) -> Result<String, String> {
    if stop::is_stopped(&error) {
        return Err(error);
    }
    match run_wide(&error, info.title) {
        Some(lost) => Err(lost),
        None => Ok(error),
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
        let limit = step.inspect_timeout();
        let read = tokio::time::timeout(limit, step.inspect(&ctx)).await.unwrap_or_else(|_| Err(unfinished_read(limit)));
        return match read {
            Ok(Inspection::Done { evidence }) => {
                // What a run notes when it sees the step done (the sensor's
                // id, say), so that Dehydrate knows what to remove.
                if let Err(e) = step.found_done(&ctx, &evidence).await {
                    ctx.note(format!("Could not note this step as seen done ({e}); it is checked again next time."));
                }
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
    let limit = step.inspect_timeout();
    let ok = tokio::time::timeout(limit, step.verify(&ctx)).await.unwrap_or_else(|_| Err(unfinished_read(limit)))?;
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
            journal.set_step(&lab.lab_id, info.id, StepState::WaitingForUser, NOT_VISIBLE_YET)?;
        }
    }
    Ok(ok)
}
