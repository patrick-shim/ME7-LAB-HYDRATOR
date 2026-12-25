//! "Save diagnostics": one zip a colleague can send when a run goes wrong.
//! It holds this computer's check and its install, update and crash logs,
//! and, for a lab, the lab's step states, what it recorded, its activity log
//! and its settings, with anything secret-looking left out. Never tokens.

use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Output keys that may hold something private are not copied.
fn private_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    ["secret", "password", "token", "tap", "key", "credential"].iter().any(|w| k.contains(w))
}

pub fn status(journal: &crate::engine::journal::Journal, profiles: &crate::profiles::ProfileStore, lab_id: &str) -> Result<Value, String> {
    let outputs: serde_json::Map<String, Value> = journal
        .outputs(lab_id)?
        .into_iter()
        .map(|(k, v)| if private_key(&k) { (k, Value::String("[left out]".into())) } else { (k, Value::String(crate::activitylog::redact(&v))) })
        .collect();
    Ok(json!({
        "appVersion": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "savedAt": chrono::Local::now().to_rfc3339(),
        "running": crate::lablock::holder(lab_id),
        "profile": profiles.get(lab_id).ok(),
        "steps": journal.steps(lab_id)?,
        "openEntries": journal.open_entries(lab_id)?,
        "outputs": outputs,
    }))
}

/// This computer: the app's own place, the system, and the last check.
fn computer() -> Value {
    let os_version = if cfg!(target_os = "macos") {
        std::process::Command::new("/usr/bin/sw_vers").arg("-productVersion").output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
    } else {
        None
    };
    json!({
        "appVersion": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "osVersion": os_version,
        "arch": std::env::consts::ARCH,
        "appPath": std::env::current_exe().ok().map(|p| crate::activitylog::redact(&p.display().to_string())),
        "savedAt": chrono::Local::now().to_rfc3339(),
        "lastCheck": crate::computer::last(),
    })
}

/// Logs about this computer rather than a lab: its check, updates, the
/// installer and its PowerShell setup, crashes and a failed start.
const COMPUTER_LOGS: &[&str] = &[
    "computer.jsonl", "computer.1.jsonl", "updates.jsonl", "install.log", "install.1.log", "prerequisites.log", "powershell7-msi.log", "crash.log", "startup-error.txt",
];

/// A log as text. The Windows installer writes install.log in UTF-16 with a
/// byte order mark (so Notepad shows it), and Windows Installer writes its
/// own logs the same way; everything else is UTF-8.
fn log_text(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let units: Vec<u16> = rest.as_chunks::<2>().0.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
        return String::from_utf16_lossy(&units);
    }
    String::from_utf8_lossy(bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes)).into_owned()
}

/// Where the zip goes when the caller names no folder. On a Mac the Desktop
/// is behind a privacy prompt (asked again after each update of an app
/// without an Apple Developer ID), so the app's own folder is used and
/// shown in Finder.
pub fn default_dir() -> PathBuf {
    if cfg!(target_os = "macos") {
        crate::profiles::data_dir().join("diagnostics")
    } else {
        dirs::desktop_dir().unwrap_or_else(std::env::temp_dir)
    }
}

/// Writes the zip to `into` (see `default_dir`) and returns its path. With
/// no lab (`lab_id` empty) it holds this computer's logs only.
pub fn save(journal: &crate::engine::journal::Journal, profiles: &crate::profiles::ProfileStore, lab_id: &str, into: Option<&Path>) -> Result<PathBuf, String> {
    if !lab_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err("That is not a lab ID.".into());
    }
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let name = if lab_id.is_empty() { format!("ME7-Lab-diagnostics-computer-{stamp}") } else { format!("ME7-Lab-diagnostics-{lab_id}-{stamp}") };
    let work = std::env::temp_dir().join(&name);
    std::fs::create_dir_all(&work).map_err(|e| format!("Could not prepare the diagnostics folder: {e}"))?;
    let redacted = |value: &Value| crate::activitylog::redact(&serde_json::to_string_pretty(value).unwrap_or_default());
    std::fs::write(work.join("computer.json"), redacted(&computer())).map_err(|e| e.to_string())?;
    let mut files: Vec<String> = COMPUTER_LOGS.iter().map(|f| (*f).to_owned()).collect();
    if !lab_id.is_empty() {
        // Step messages and outputs are text from Microsoft and the run: redacted like the log.
        std::fs::write(work.join("status.json"), redacted(&status(journal, profiles, lab_id)?)).map_err(|e| e.to_string())?;
        files.extend([format!("{lab_id}.jsonl"), format!("{lab_id}.1.jsonl")]);
    }
    for file in files {
        let from = crate::activitylog::dir().join(&file);
        if let Ok(text) = std::fs::read(&from) {
            // Logs are redacted when written; again here, for older lines.
            let _ = std::fs::write(work.join(&file), crate::activitylog::redact(&log_text(&text)));
        }
    }
    let target_dir = into.map(Path::to_path_buf).unwrap_or_else(default_dir);
    let _ = std::fs::create_dir_all(&target_dir);
    let zip = target_dir.join(format!("{name}.zip"));
    let made = zip_folder(&work, &format!("{name}.zip"));
    let _ = std::fs::remove_dir_all(&work);
    let made = made?;
    // Moved, not written, to where you chose: tar reads its arguments in the
    // system's code page, which may not spell your user folder's name.
    if std::fs::rename(&made, &zip).is_err() {
        let copied = std::fs::copy(&made, &zip);
        let _ = std::fs::remove_file(&made);
        copied.map_err(|e| format!("Could not write the diagnostics zip to {}: {e}. Check that this folder can be written to, then try again.", target_dir.display()))?;
    }
    // Show it, so it is easy to attach to a message.
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("/usr/bin/open").arg("-R").arg(&zip).status();
    Ok(zip)
}

/// Zips `folder` with the system's bsdtar (Windows 10 and later, macOS) into
/// a file of that name next to it. tar gets only names this app chose, all
/// ASCII, relative to the folder it runs in: a non-ASCII user folder in the
/// path never reaches its arguments.
fn zip_folder(folder: &Path, name: &str) -> Result<PathBuf, String> {
    let parent = folder.parent().ok_or("The diagnostics folder has no parent folder.")?;
    // -a picks zip from the name.
    let mut tar = std::process::Command::new("tar");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        tar.creation_flags(crate::bootstrap::CREATE_NO_WINDOW);
    }
    let output = tar.current_dir(folder).arg("-a").arg("-c").arg("-f").arg(Path::new("..").join(name)).arg(".").output().map_err(|e| format!("Could not write the diagnostics zip: the tar program did not start ({e})."))?;
    if !output.status.success() {
        let why: String = String::from_utf8_lossy(&output.stderr).trim().chars().take(300).collect();
        return Err(format!("Could not write the diagnostics zip ({why}). Check that the temporary folder can be written to, then try again."));
    }
    Ok(parent.join(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_with_hangul_in_its_name_is_zipped() {
        let base = std::env::temp_dir().join(format!("진단-診断-{}", uuid::Uuid::new_v4().simple()));
        let work = base.join("ME7-Lab-diagnostics-test");
        std::fs::create_dir_all(&work).unwrap();
        std::fs::write(work.join("computer.json"), "{}").unwrap();
        match zip_folder(&work, "ME7-Lab-diagnostics-test.zip") {
            Ok(zip) => assert!(std::fs::metadata(&zip).unwrap().len() > 0),
            // No tar on this machine: nothing to check.
            Err(e) if e.contains("did not start") => {}
            Err(e) => panic!("{e}"),
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn secret_looking_outputs_are_left_out() {
        assert!(private_key("connectorSecret"));
        assert!(private_key("tap:lab-user1"));
        assert!(private_key("refreshToken"));
        assert!(!private_key("vmName"));
        assert!(!private_key("groupId"));
    }

    #[test]
    fn the_installer_log_in_utf16_is_read_as_text() {
        let mut bytes = vec![0xFF, 0xFE];
        for unit in "2026-12-18 09:00:00  WebView2: found\r\n".encode_utf16() {
            bytes.extend(unit.to_le_bytes());
        }
        assert_eq!(log_text(&bytes), "2026-12-18 09:00:00  WebView2: found\r\n");
        assert_eq!(log_text("{\"a\":1}".as_bytes()), "{\"a\":1}");
        assert_eq!(log_text(&[0xEF, 0xBB, 0xBF, b'o', b'k']), "ok");
        assert!(COMPUTER_LOGS.contains(&"install.log"));
    }
}
