//! Stopping a run safely. A request is a small file beside the lab's lock,
//! so the app window, the command line and a closing window all reach the
//! process that runs, whichever it is. The run stops at the next step
//! boundary or wait: never in the middle of a change, so the record stays
//! true and Continue hydrating picks up where it stopped.

use std::path::PathBuf;
use std::time::Duration;

/// Starts every message of a run that stopped because it was asked to.
pub const STOPPED: &str = "Stopped at your request";
/// Starts the message of a run that stopped because another computer took
/// the lab over (or deleted it) while this one slept. Not a failure either.
pub const TAKEN: &str = "Stopped because another computer ran this lab";
/// A stop request that carries its reason holds it after this prefix.
const REASON: &str = "reason:";

/// The kind of a run's end in the activity log: a stop asked for is no error.
pub fn log_kind(end: &str) -> &'static str {
    if is_stopped(end) { "note" } else { "error" }
}

fn file(lab_id: &str) -> PathBuf {
    crate::profiles::data_dir().join("locks").join(format!("{lab_id}.stop"))
}

/// Asks the run on `lab_id` to stop (in this process or another).
pub fn request(lab_id: &str) -> Result<(), String> {
    let path = file(lab_id);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Could not ask the run to stop: {e}"))?;
    }
    std::fs::write(&path, chrono::Utc::now().to_rfc3339()).map_err(|e| format!("Could not ask the run to stop: {e}"))
}

/// Asks the run on `lab_id` to stop, with the reason the person reads:
/// another computer took the lab over while this one slept.
pub fn request_because(lab_id: &str, why: &str) -> Result<(), String> {
    let path = file(lab_id);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Could not ask the run to stop: {e}"))?;
    }
    std::fs::write(&path, format!("{REASON}{why}")).map_err(|e| format!("Could not ask the run to stop: {e}"))
}

/// The reason of a stop asked because another computer took the lab over.
pub fn taken(lab_id: &str) -> Option<String> {
    std::fs::read_to_string(file(lab_id)).ok()?.strip_prefix(REASON).map(str::to_owned)
}

pub fn requested(lab_id: &str) -> bool {
    file(lab_id).exists()
}

/// A new run starts without an old request; a finished run leaves none.
pub fn clear(lab_id: &str) {
    let _ = std::fs::remove_file(file(lab_id));
}

/// Where a run is when it looks for a stop request.
#[derive(Clone, Copy)]
pub enum Before<'a> {
    /// The step with this title.
    Step(&'a str),
    /// The run's first step: it was still getting ready.
    FirstStep,
    /// The next look of a step that waits.
    NextCheck,
}

/// Fails with [`STOPPED`] when a stop was asked for.
pub fn check(lab_id: &str, before: Before) -> Result<(), String> {
    if !requested(lab_id) {
        return Ok(());
    }
    if let Some(why) = taken(lab_id) {
        // A take-over is told by its reason: the window's end notice shows
        // only what follows the colon, and a step's row keeps only that
        // (step_message).
        let before = match before {
            Before::Step(title) => format!("'{title}'"),
            Before::FirstStep => "the first step".to_owned(),
            Before::NextCheck => "the next check".to_owned(),
        };
        return Err(format!("{TAKEN} before {before}: {why}"));
    }
    // Each case is a whole text of its own, with the quotes around a step's
    // title in it: the window then shows all of it, the title too, in the
    // user's language. Words put in as a value would stay in English.
    Err(match before {
        Before::Step(title) => format!("{STOPPED} before '{title}'. Nothing was left half done; Continue hydrating picks up from here."),
        Before::FirstStep => format!("{STOPPED} before the first step. Nothing was left half done; Continue hydrating picks up from here."),
        Before::NextCheck => format!("{STOPPED} before the next check. Nothing was left half done; Continue hydrating picks up from here."),
    })
}

/// Sleeps, looking for a stop request every second.
pub async fn pause(lab_id: &str, wait: Duration) -> Result<(), String> {
    let end = tokio::time::Instant::now() + wait;
    loop {
        check(lab_id, Before::NextCheck)?;
        let now = tokio::time::Instant::now();
        if now >= end {
            return Ok(());
        }
        tokio::time::sleep((end - now).min(Duration::from_secs(1))).await;
    }
}

/// Also when a step put its own words before the stop message.
pub fn is_stopped(message: &str) -> bool {
    message.contains(STOPPED) || message.contains(TAKEN)
}

/// What a step's row keeps of a stop met inside the step. A take-over is its
/// reason alone ("Lab x was run on …. Choose Continue hydrating here once
/// … is done."), which the window has a text for; the head before it says
/// where the run was and is for the run's own end notice. Your own Stop
/// stays whole.
pub fn step_message(message: &str) -> &str {
    let Some(at) = message.find(TAKEN) else { return message };
    message[at..].split_once(": ").map_or(message, |(_, why)| why)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_stop_request_ends_a_wait_and_is_cleared() {
        let lab = format!("stoptest{}", std::process::id());
        clear(&lab);
        assert!(pause(&lab, Duration::from_millis(10)).await.is_ok());
        request(&lab).unwrap();
        let started = std::time::Instant::now();
        let err = pause(&lab, Duration::from_secs(30)).await.unwrap_err();
        assert!(is_stopped(&err), "{err}");
        assert!(is_stopped(&format!("Security Administrator for lab-user1@contoso.com: {err}")), "a step's own words before it");
        assert!(!is_stopped("Microsoft answered 409."));
        assert!(started.elapsed() < Duration::from_secs(2));
        clear(&lab);
        assert!(!requested(&lab));
        request_because(&lab, "Lab x was run on the computer B.").unwrap();
        let err = check(&lab, Before::Step("Create the lab group")).unwrap_err();
        assert_eq!(err, format!("{TAKEN} before 'Create the lab group': Lab x was run on the computer B."));
        assert!(is_stopped(&err), "a take-over is not a failure either");
        // A step's row keeps the reason, not where the run was; your own Stop is kept whole.
        assert_eq!(step_message(&err), "Lab x was run on the computer B.");
        assert_eq!(step_message(&format!("Security Administrator for lab-user1@contoso.com: {err}")), "Lab x was run on the computer B.");
        assert_eq!(step_message(&format!("{TAKEN} before the next check: Lab x was run on the computer B.")), "Lab x was run on the computer B.");
        let own = format!("{STOPPED} before the next check. Nothing was left half done; Continue hydrating picks up from here.");
        assert_eq!(step_message(&own), own);
        assert_eq!(step_message("Microsoft answered 409: try later."), "Microsoft answered 409: try later.");
        clear(&lab);
        assert_eq!(taken(&lab), None);
    }

    /// The window has a text for each of these with the step's title as its
    /// only changing part: a title passed in with its quotes, or words such
    /// as "the first step" passed in as a value, would be shown in English.
    #[test]
    fn where_a_run_stopped_is_a_whole_text_for_each_case() {
        let lab = format!("stopwhere{}", std::process::id());
        clear(&lab);
        assert!(check(&lab, Before::FirstStep).is_ok(), "nothing asked, nothing stopped");
        request(&lab).unwrap();
        let rest = "Nothing was left half done; Continue hydrating picks up from here.";
        assert_eq!(check(&lab, Before::Step("Create the lab group")).unwrap_err(), format!("{STOPPED} before 'Create the lab group'. {rest}"));
        assert_eq!(check(&lab, Before::FirstStep).unwrap_err(), format!("{STOPPED} before the first step. {rest}"));
        assert_eq!(check(&lab, Before::NextCheck).unwrap_err(), format!("{STOPPED} before the next check. {rest}"));
        clear(&lab);
    }
}
