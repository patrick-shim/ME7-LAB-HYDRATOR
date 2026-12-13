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
                let _ = write!(f, "{label} (started {})", chrono::Local::now().format("%H:%M"));
            }
            Ok(LabLock { _file: file, info })
        }
        Err(TryLockError::WouldBlock) => {
            let running = std::fs::read_to_string(&info).unwrap_or_else(|_| "Another operation".into());
            Err(format!(
                "{running} is already running on lab {lab_id} in another app window or command. Wait for it to finish, then try again."
            ))
        }
        Err(TryLockError::Error(e)) => Err(format!("Could not take the lab lock: {e}")),
    }
}

/// What holds the lab now, if anything ("Hydrating lab abc123 (started 10:24)").
pub fn holder(lab_id: &str) -> Option<String> {
    if !valid_lab(lab_id) {
        return None;
    }
    let dir = crate::profiles::data_dir().join("locks");
    let file = OpenOptions::new().read(true).write(true).open(dir.join(format!("{lab_id}.lock"))).ok()?;
    match file.try_lock() {
        // Free: nothing runs (the lock is released when `file` drops).
        Ok(()) => None,
        Err(_) => Some(std::fs::read_to_string(dir.join(format!("{lab_id}.running"))).unwrap_or_else(|_| "An operation".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
