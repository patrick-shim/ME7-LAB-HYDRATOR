//! One lab operation at a time across every process on this PC: the app
//! window and the command line take the same lock file, so a Hydrate cannot
//! start while a Dehydrate of the same lab runs elsewhere. Windows releases
//! the lock when the process ends, even if it crashes.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};

/// What an operation does with a lab: the window shows it on that work's
/// page, and only a Hydrate stops part-way.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Work {
    /// The whole plan, or one scenario action, which runs one step of it.
    Hydrate,
    Dehydrate,
    /// Save cost.
    RemoveBillable,
    /// Remove Active Directory.
    IdentityRemove,
    /// Leftovers, another lab's objects and the tenant setup.
    Sweep,
    /// A change in the Microsoft Defender portal.
    Portal,
    /// The app installs a newer version of itself.
    Update,
    /// A short look or change that only keeps the others off the lab, and
    /// what a later version of the app may write.
    #[serde(other)]
    Other,
}

impl Work {
    /// Only a Hydrate stops part-way; a cleanup finishes what it started.
    pub fn stoppable(self) -> bool {
        self == Work::Hydrate
    }
}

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

/// One operation on a lab, in the window or on the command line: it holds the
/// lab, no stop request of an earlier run reaches it, and the lab's log says
/// when it started and ended.
pub struct LabWork {
    lab_id: String,
    label: String,
    _lock: LabLock,
}

impl LabWork {
    pub fn start(lab_id: &str, work: Work, label: &str) -> Result<Self, String> {
        let lock = acquire(lab_id, work, label)?;
        // A stop request left by an earlier run must not stop this one; a Stop
        // pressed from now on (also while it signs in) does.
        crate::engine::stop::clear(lab_id);
        crate::activitylog::write(lab_id, "operation", "", &format!("{label}: started (app {})", env!("CARGO_PKG_VERSION")));
        crate::record_copies::keep_for(lab_id);
        Ok(Self { lab_id: lab_id.to_owned(), label: label.to_owned(), _lock: lock })
    }
}

impl Drop for LabWork {
    fn drop(&mut self) {
        crate::record_copies::keep_for(&self.lab_id);
        crate::activitylog::write(&self.lab_id, "operation", "", &format!("{}: ended", self.label));
    }
}

/// Claims `lab_id` for `label` (for example "Hydrating lab abc123").
pub fn acquire(lab_id: &str, work: Work, label: &str) -> Result<LabLock, String> {
    acquire_in(&crate::profiles::data_dir().join("locks"), lab_id, work, label)
}

pub(crate) fn acquire_in(dir: &Path, lab_id: &str, work: Work, label: &str) -> Result<LabLock, String> {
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
                    kind: work,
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
    pub kind: Work,
    pub started_at: String,
    pub pid: u32,
}

fn read_held(info: &Path) -> Option<Held> {
    let text = std::fs::read_to_string(info).ok()?;
    // Older versions wrote the label alone.
    Some(serde_json::from_str(&text).unwrap_or(Held { label: text.trim().to_owned(), kind: Work::Other, started_at: String::new(), pid: 0 }))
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
        Err(_) => Some(read_held(&dir.join(format!("{lab_id}.running"))).unwrap_or(Held { label: "An operation".into(), kind: Work::Other, started_at: String::new(), pid: 0 })),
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
        let lock = acquire_in(&dir, "abc123", Work::Hydrate, "Hydrating lab abc123").unwrap();
        let held = held_in(&dir, "abc123").expect("held");
        assert_eq!(held.kind, Work::Hydrate);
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
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The window knows the kinds by these names, and a kind of a later
    /// version is one it does not know.
    #[test]
    fn a_kind_is_written_as_the_window_knows_it() {
        let types = include_str!("../../src/types.ts");
        for work in [Work::Hydrate, Work::Dehydrate, Work::RemoveBillable, Work::IdentityRemove, Work::Sweep, Work::Portal, Work::Update, Work::Other] {
            let name = serde_json::to_string(&work).unwrap();
            assert!(types.contains(&format!("| {name}")) || types.contains(&format!("kind: {name} |")), "{name}");
            assert_eq!(serde_json::from_str::<Work>(&name).unwrap(), work);
        }
        assert_eq!(serde_json::from_str::<Work>("\"something-new\"").unwrap(), Work::Other);
    }

    #[test]
    fn a_second_operation_on_the_same_lab_is_refused_until_the_first_ends() {
        let dir = std::env::temp_dir().join(format!("e7lab-lock-test-{}", std::process::id()));
        let first = acquire_in(&dir, "abc123", Work::Dehydrate, "Dehydrating lab abc123").unwrap();
        let err = acquire_in(&dir, "abc123", Work::Hydrate, "Hydrating lab abc123").err().unwrap();
        assert!(err.starts_with("Dehydrating lab abc123 (started "), "{err}");
        assert!(err.contains("another app window or command"), "{err}");
        // Other labs are not blocked.
        let other = acquire_in(&dir, "xyz789", Work::Hydrate, "Hydrating lab xyz789").unwrap();
        drop(first);
        assert!(acquire_in(&dir, "abc123", Work::Hydrate, "Hydrating lab abc123").is_ok());
        drop(other);
        assert!(acquire_in(&dir, "../x", Work::Other, "x").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_momentary_probe_does_not_look_like_a_running_operation() {
        let dir = std::env::temp_dir().join(format!("e7lab-lock-probe-{}", std::process::id()));
        let probe = acquire_in(&dir, "abc123", Work::Other, "probe").unwrap();
        let released = std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_millis(30)); drop(probe); });
        assert!(acquire_in(&dir, "abc123", Work::Hydrate, "Hydrating lab abc123").is_ok(), "held only for an instant");
        released.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
