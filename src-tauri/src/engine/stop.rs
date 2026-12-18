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

/// Fails with [`STOPPED`] when a stop was asked for.
pub fn check(lab_id: &str, before: &str) -> Result<(), String> {
    if requested(lab_id) {
        if let Some(why) = taken(lab_id) {
            return Err(format!("{TAKEN} before {before}: {why}"));
        }
        return Err(format!("{STOPPED} before {before}. Nothing was left half done; Continue hydrating picks up from here."));
    }
    Ok(())
}

/// Sleeps, looking for a stop request every second.
pub async fn pause(lab_id: &str, wait: Duration) -> Result<(), String> {
    let end = tokio::time::Instant::now() + wait;
    loop {
        check(lab_id, "the next check")?;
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
        let err = check(&lab, "'Create the lab group'").unwrap_err();
        assert!(err.starts_with(TAKEN) && err.ends_with("Lab x was run on the computer B."), "{err}");
        assert!(is_stopped(&err), "a take-over is not a failure either");
        clear(&lab);
        assert_eq!(taken(&lab), None);
    }
}
