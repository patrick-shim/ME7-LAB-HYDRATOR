//! hydrate --until-ready: runs again until nothing is left to retry, then
//! sums up the run.

use super::args::{step_list, Args};
use super::run::run;
use super::through_app::WINDOW_NOT_SIGNED_IN;
use crate::AppState;
use crate::engine::journal::StepState;

/// Set by --until-ready on each run: its summary prints the steps that wait
/// for you once, at the end.
pub(super) const SUMMARY_LATER: &str = "summary-later";

/// Steps in each state, from the lab's journal.
type StepList = Vec<(String, String)>;

/// With `only` (--only, retry --step), just those steps: an older row of a
/// step the run did not touch is not this run's.
pub(super) fn summary(journal: &crate::engine::journal::Journal, lab_id: &str, only: &[String]) -> Result<(usize, StepList, StepList), String> {
    let steps: Vec<_> = journal.steps(lab_id)?.into_iter().filter(|s| only.is_empty() || only.contains(&s.step_id)).collect();
    let done = steps.iter().filter(|s| s.state == StepState::Done).count();
    let of = |state: StepState| steps.iter().filter(|s| s.state == state).map(|s| (s.step_id.clone(), s.message.clone())).collect::<Vec<_>>();
    Ok((done, of(StepState::WaitingForUser), of(StepState::Failed)))
}

/// The line a hydrate ends with: what is done, what waits for you (blocked
/// steps too) and what failed, of the steps it covers.
pub(super) fn summary_line(journal: &crate::engine::journal::Journal, lab_id: &str, only: &[String]) -> Result<String, String> {
    let (done, waiting, failed) = summary(journal, lab_id, only)?;
    let blocked = crate::engine::blocked_steps(journal, lab_id)?.into_iter().filter(|(id, _)| only.is_empty() || only.contains(id)).count();
    let total = if only.is_empty() { crate::engine::steps::catalog().len() } else { only.len() };
    let steps = if total == 1 { "step" } else { "steps" };
    Ok(format!("SUMMARY {done} of {total} {steps} done, {} waiting for you, {} failed", waiting.len() + blocked, failed.len()))
}

/// hydrate --until-ready: runs up to three times (failed steps retried twice) with
/// a growing pause, and ends with what is done, what waits for you and
/// what failed (and why).
pub(super) async fn until_ready(mut args: Args) -> Result<(), String> {
    args.flags.retain(|f| f != "until-ready");
    args.flags.push(SUMMARY_LATER.into());
    let mut lab = args.require("lab")?.to_owned();
    let only: Vec<String> = args.value("only").or(args.value("step")).map(step_list).unwrap_or_default();
    let state = AppState::new()?;
    const PAUSES: [u64; 2] = [30, 90];
    let mut attempt = 0;
    let mut last_error: Option<String>;
    loop {
        attempt += 1;
        println!("RUN attempt {attempt} of {}", PAUSES.len() + 1);
        let outcome = Box::pin(run(args.clone())).await;
        // The first run may have started a new lab with a new id: go on with it.
        lab = state.profiles.resolve(&lab);
        args.values.insert("lab".into(), lab.clone());
        // Steps that wait for you (a portal step, a missing role or license) are
        // not a failed run: trying again changes nothing, and the summary lists them.
        last_error = outcome.as_ref().err().filter(|e| !e.starts_with("Waiting for you on:")).cloned();
        if let Some(e) = &last_error {
            println!("RUN ended: {e}");
            if is_refusal(e) {
                // Cost not agreed, or another run going: nothing ran, nothing to retry.
                return outcome;
            }
        }
        let (_, _, failed) = summary(&state.journal, &lab, &only)?;
        // A run error that left no failed step (sign-in, network, app did not answer) is a failed attempt too.
        let retry = !failed.is_empty() || last_error.is_some();
        if !retry || attempt > PAUSES.len() {
            break;
        }
        let pause = PAUSES[attempt - 1];
        let what = if failed.is_empty() { "the run".to_owned() } else { failed.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>().join(", ") };
        println!("RETRY in {pause} s: {what}");
        tokio::time::sleep(std::time::Duration::from_secs(pause)).await;
    }
    let (done, mut waiting, failed) = summary(&state.journal, &lab, &only)?;
    // A step blocked by a missing role or license is your turn too.
    let blocked: StepList = crate::engine::blocked_steps(&state.journal, &lab)?.into_iter().filter(|(id, _)| only.is_empty() || only.contains(id)).collect();
    let total = if only.is_empty() { crate::engine::steps::catalog().len() } else { only.len() };
    println!("{}", summary_line(&state.journal, &lab, &only)?);
    for (id, message) in &waiting {
        println!("YOUR TURN {id}: {message}");
    }
    for (id, reason) in &blocked {
        println!("BLOCKED {id}: {reason}");
        if id == "licenses" && reason.contains("The app can borrow") {
            println!("NEXT licenses --lenders shows who could lend a license; options --borrow auto confirms them.");
        }
    }
    waiting.extend(blocked);
    for (id, message) in &failed {
        println!("FAILED {id}: {message}");
    }
    if !failed.is_empty() {
        Err(format!("Failed after {attempt} attempts: {}", failed.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>().join(", ")))
    } else if let Some(e) = last_error {
        Err(format!("The run did not finish after {attempt} attempts: {e}"))
    } else if !waiting.is_empty() {
        Err(format!("Waiting for you on: {}", waiting.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>().join(", ")))
    } else if done < total {
        Err(format!("{} step(s) are not built yet (waiting on an earlier step or not reached).", total - done))
    } else if !only.is_empty() {
        // Only the chosen steps were run: the rest of the lab is not checked.
        println!("DONE {}", only.join(", "));
        Ok(())
    } else {
        println!("READY Your lab is ready.");
        Ok(())
    }
}

/// Refusals before anything ran: the exact wordings of the cost gate and
/// the one-run-per-lab lock. Anything else is a run error and is retried.
pub(crate) fn is_refusal(e: &str) -> bool {
    e.ends_with("Run again with --yes to go ahead.")
        || e.contains(" is already running on lab ")
        || e.ends_with(" is still running. Wait for it to finish, then try again.")
        || e.ends_with("It continues on its own; this page shows its progress.")
        || crate::engine::stop::is_stopped(e)
        // Not set up on this computer: retrying cannot fix it.
        || e.starts_with("No stored sign-in for this lab")
        || e == "That lab is not saved on this computer. Add its tenant on Labs to continue it."
        || e == "Run setup first."
        // The pre-flight found what only you can fix (a role, the subscription).
        || crate::engine::preflight::waits_for_you(e)
        // Another lab holds the tenant: a sign-in or a Dehydrate decides.
        || e.starts_with("This tenant already has lab ")
        || e.starts_with("This tenant also has lab ")
        // A persona of another lab ended the run: the same decision, found later.
        || (e.contains(crate::engine::steps::OTHER_LABS_PERSONA) && e.contains("which another computer made in this tenant"))
        // Only a sign-in fixes these: the window's, or a new cli sign-in.
        || e.starts_with("Sign in to this lab's tenant first.")
        || e.starts_with(WINDOW_NOT_SIGNED_IN)
        || e.contains("needs a browser sign-in, and it did not finish")
        || e.contains("asks for a browser sign-in")
        || (e.contains("could not be resumed") && !e.contains("Could not reach login.microsoftonline.com"))
}
