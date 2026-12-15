//! "Save diagnostics": one zip a colleague can send when a run goes wrong.
//! It holds the lab's step states, what the lab recorded, its activity log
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

/// Writes the zip to `into` (the Desktop by default) and returns its path.
pub fn save(journal: &crate::engine::journal::Journal, profiles: &crate::profiles::ProfileStore, lab_id: &str, into: Option<&Path>) -> Result<PathBuf, String> {
    if lab_id.is_empty() || !lab_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err("Pick a lab first.".into());
    }
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let name = format!("E7-Lab-diagnostics-{lab_id}-{stamp}");
    let work = std::env::temp_dir().join(&name);
    std::fs::create_dir_all(&work).map_err(|e| format!("Could not prepare the diagnostics folder: {e}"))?;
    let status = status(journal, profiles, lab_id)?;
    // Step messages and outputs are text from Microsoft and the run: redacted like the log.
    std::fs::write(work.join("status.json"), crate::activitylog::redact(&serde_json::to_string_pretty(&status).unwrap_or_default())).map_err(|e| e.to_string())?;
    for file in [format!("{lab_id}.jsonl"), format!("{lab_id}.1.jsonl")] {
        let from = crate::activitylog::dir().join(&file);
        if from.exists() {
            let _ = std::fs::copy(&from, work.join(&file));
        }
    }
    let target_dir = into.map(Path::to_path_buf).or_else(dirs::desktop_dir).unwrap_or_else(std::env::temp_dir);
    let zip = target_dir.join(format!("{name}.zip"));
    // bsdtar ships with Windows 10+ and macOS; -a picks zip from the name.
    let mut tar = std::process::Command::new("tar");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        tar.creation_flags(crate::bootstrap::CREATE_NO_WINDOW);
    }
    let ok = tar
        .arg("-a")
        .arg("-c")
        .arg("-f")
        .arg(&zip)
        .arg("-C")
        .arg(&work)
        .arg(".")
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    let _ = std::fs::remove_dir_all(&work);
    if !ok {
        return Err("Could not write the diagnostics zip.".into());
    }
    Ok(zip)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_looking_outputs_are_left_out() {
        assert!(private_key("connectorSecret"));
        assert!(private_key("tap:lab-user1"));
        assert!(private_key("refreshToken"));
        assert!(!private_key("vmName"));
        assert!(!private_key("groupId"));
    }
}
