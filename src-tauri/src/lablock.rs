//! One lab operation at a time across every process on this PC: the app
//! window and the command line take the same lock file, so a Hydrate cannot
//! start while a Dehydrate of the same lab runs elsewhere. Windows releases
//! the lock when the process ends, even if it crashes.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Held for the length of one operation; dropping it frees the lab.
pub struct LabLock {
    _file: File,
    info: PathBuf,
}

impl Drop for LabLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.info);
    }
}

fn valid_lab(lab_id: &str) -> bool {
    !lab_id.is_empty() && lab_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// Claims `lab_id` for `label` (for example "Hydrating lab abc123").
pub fn acquire(lab_id: &str, label: &str) -> Result<LabLock, String> {
    acquire_in(&crate::profiles::data_dir().join("locks"), lab_id, label)
}

pub(crate) fn acquire_in(dir: &Path, lab_id: &str, label: &str) -> Result<LabLock, String> {
    if !valid_lab(lab_id) {
        return Err(format!("'{lab_id}' is not a lab id."));
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("Could not prepare the lab lock folder: {e}"))?;
    let path = dir.join(format!("{lab_id}.lock"));
    // What runs is written beside the lock: Windows keeps a locked file
    // unreadable to other processes.
    let info = dir.join(format!("{lab_id}.running"));
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|e| format!("Could not open the lab lock: {e}"))?;
    // A holder() probe takes the lock for an instant: try a few times before saying another operation runs.
    let mut tries = 0;
    let taken = loop {
        match file.try_lock() {
            Err(TryLockError::WouldBlock) if tries < 5 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            other => break other,
        }
    };
    match taken {
        Ok(()) => {
            if let Ok(mut f) = File::create(&info) {
                let held = Held {
                    label: format!("{label} (started {})", chrono::Local::now().format("%H:%M")),
                    kind: kind_of(label).into(),
                    started_at: chrono::Utc::now().to_rfc3339(),
                    pid: std::process::id(),
                };
                let _ = write!(f, "{}", serde_json::to_string(&held).unwrap_or_default());
            }
            Ok(LabLock { _file: file, info })
        }
        Err(TryLockError::WouldBlock) => {
            let running = read_held(&info).map(|h| h.label).unwrap_or_else(|| "Another operation".into());
            Err(format!(
                "{running} is already running on lab {lab_id} in another app window or command. Wait for it to finish, then try again."
            ))
        }
        Err(TryLockError::Error(e)) => Err(format!("Could not take the lab lock: {e}")),
    }
}

/// What runs on a lab, as written beside its lock.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Held {
    /// "Hydrating lab abc123 (started 10:24)".
    pub label: String,
    /// hydrate, dehydrate, remove-billable, identity-remove, sweep or other.
    pub kind: String,
    pub started_at: String,
    pub pid: u32,
}

/// The kind the window knows an operation by, from the label it was taken with.
fn kind_of(label: &str) -> &'static str {
    if label.starts_with("Hydrating") {
        "hydrate"
    } else if label.starts_with("Dehydrating") {
        "dehydrate"
    } else if label.starts_with("Removing billable") {
        "remove-billable"
    } else if label.starts_with("Removing the Active Directory") {
        "identity-remove"
    } else if label.starts_with("Looking for leftovers") || label.starts_with("Removing leftovers") {
        "sweep"
    } else {
        "other"
    }
}

fn read_held(info: &Path) -> Option<Held> {
    let text = std::fs::read_to_string(info).ok()?;
    // Older versions wrote the label alone.
    Some(serde_json::from_str(&text).unwrap_or(Held { label: text.trim().to_owned(), kind: "other".into(), started_at: String::new(), pid: 0 }))
}

/// What holds the lab now, if anything ("Hydrating lab abc123 (started 10:24)").
pub fn holder(lab_id: &str) -> Option<String> {
    held_in(&crate::profiles::data_dir().join("locks"), lab_id).map(|h| h.label)
}

pub(crate) fn held_in(dir: &Path, lab_id: &str) -> Option<Held> {
    if !valid_lab(lab_id) {
        return None;
    }
    let file = OpenOptions::new().read(true).write(true).open(dir.join(format!("{lab_id}.lock"))).ok()?;
    match file.try_lock() {
        // Free: nothing runs (the lock is released when `file` drops).
        Ok(()) => None,
        Err(_) => Some(read_held(&dir.join(format!("{lab_id}.running"))).unwrap_or(Held { label: "An operation".into(), kind: "other".into(), started_at: String::new(), pid: 0 })),
    }
}

/// Operations other processes run now (another app window, the command
/// line), by lab. This process's own are left out.
pub fn held_elsewhere() -> Vec<(String, Held)> {
    held_elsewhere_in(&crate::profiles::data_dir().join("locks"))
}

pub(crate) fn held_elsewhere_in(dir: &Path) -> Vec<(String, Held)> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let me = std::process::id();
    entries
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".lock")).map(str::to_owned))
        .filter_map(|lab| held_in(dir, &lab).map(|h| (lab, h)))
        .filter(|(_, h)| h.pid != me)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_lab_says_what_runs_and_its_kind() {
        let dir = std::env::temp_dir().join(format!("e7lab-held-test-{}", std::process::id()));
        let lock = acquire_in(&dir, "abc123", "Hydrating lab abc123").unwrap();
        let held = held_in(&dir, "abc123").expect("held");
        assert_eq!(held.kind, "hydrate");
        assert_eq!(held.pid, std::process::id());
        assert!(held.label.starts_with("Hydrating lab abc123 (started "));
        assert!(!held.started_at.is_empty());
        // Held by this process: not "elsewhere".
        assert!(held_elsewhere_in(&dir).is_empty());
        drop(lock);
        // A process another test starts at this moment can hold a copy of the
        // lock's handle until it has started (seen on macOS): allow a moment.
        let mut free = false;
        for _ in 0..50 {
            if held_in(&dir, "abc123").is_none() {
                free = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(free, "the lab is free once its lock is dropped");
        assert_eq!(kind_of("Removing billable resources of lab x"), "remove-billable");
        assert_eq!(kind_of("Removing the Active Directory of lab x"), "identity-remove");
        assert_eq!(kind_of("Checking a step of lab x"), "other");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_second_operation_on_the_same_lab_is_refused_until_the_first_ends() {
        let dir = std::env::temp_dir().join(format!("e7lab-lock-test-{}", std::process::id()));
        let first = acquire_in(&dir, "abc123", "Dehydrating lab abc123").unwrap();
        let err = acquire_in(&dir, "abc123", "Hydrating lab abc123").err().unwrap();
        assert!(err.starts_with("Dehydrating lab abc123 (started "), "{err}");
        assert!(err.contains("another app window or command"), "{err}");
        // Other labs are not blocked.
        let other = acquire_in(&dir, "xyz789", "Hydrating lab xyz789").unwrap();
        drop(first);
        assert!(acquire_in(&dir, "abc123", "Hydrating lab abc123").is_ok());
        drop(other);
        assert!(acquire_in(&dir, "../x", "x").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_momentary_probe_does_not_look_like_a_running_operation() {
        let dir = std::env::temp_dir().join(format!("e7lab-lock-probe-{}", std::process::id()));
        let probe = acquire_in(&dir, "abc123", "probe").unwrap();
        let released = std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_millis(30)); drop(probe); });
        assert!(acquire_in(&dir, "abc123", "Hydrating lab abc123").is_ok(), "held only for an instant");
        released.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
