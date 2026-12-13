//! A lab's activity, kept on disk so it can be read while a run goes on and
//! sent when something fails: every note, step change, removal and failed
//! Microsoft call, one JSON line each, in
//! `%LOCALAPPDATA%\E7LabHydrator\logs\<lab>.jsonl`. The app window and the
//! command line both write it. Never a token, secret or header value.

use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Past this size the file is moved to `<lab>.1.jsonl` and a new one starts.
const ROTATE_BYTES: u64 = 20 * 1024 * 1024;

static CURRENT: Mutex<Option<String>> = Mutex::new(None);
static WRITE: Mutex<()> = Mutex::new(());

pub fn dir() -> PathBuf {
    crate::profiles::data_dir().join("logs")
}

pub fn path(lab_id: &str) -> PathBuf {
    dir().join(format!("{lab_id}.jsonl"))
}

/// The lab the following notes and calls belong to.
pub fn set_current(lab_id: &str) {
    if let Ok(mut current) = CURRENT.lock() {
        *current = Some(lab_id.to_owned());
    }
}

fn current() -> Option<String> {
    CURRENT.lock().ok().and_then(|c| c.clone())
}

/// Removes anything that looks like a token: JWTs (they start with "eyJ"),
/// bearer values and refresh-token fields.
pub fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut skip_next = false;
    for (i, word) in text.split(' ').enumerate() {
        if i > 0 {
            out.push(' ');
        }
        if skip_next {
            out.push_str("[redacted]");
            skip_next = false;
            continue;
        }
        if word.eq_ignore_ascii_case("bearer") {
            out.push_str(word);
            skip_next = true;
            continue;
        }
        let lower = word.to_ascii_lowercase();
        if word.contains("eyJ") || lower.contains("refresh_token") || lower.contains("access_token") || lower.contains("x-xsrf") || lower.contains("xsrf-token") {
            out.push_str("[redacted]");
        } else {
            out.push_str(word);
        }
    }
    out
}

pub fn write(lab_id: &str, kind: &str, step: &str, text: &str) {
    write_in(&dir(), lab_id, kind, step, text);
}

pub(crate) fn write_in(dir: &Path, lab_id: &str, kind: &str, step: &str, text: &str) {
    if lab_id.is_empty() || !lab_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return;
    }
    let line = json!({
        "t": chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false),
        "kind": kind,
        "step": step,
        "text": redact(text),
    });
    let _guard = WRITE.lock();
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let file = dir.join(format!("{lab_id}.jsonl"));
    if std::fs::metadata(&file).map(|m| m.len() > ROTATE_BYTES).unwrap_or(false) {
        let _ = std::fs::rename(&file, dir.join(format!("{lab_id}.1.jsonl")));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&file) {
        let _ = writeln!(f, "{line}");
    }
}

/// A note from a step (the activity log line in the window).
pub fn note(step: &str, text: &str) {
    if let Some(lab) = current() {
        write(&lab, "note", step, text);
    }
}

/// A Microsoft call that did not succeed: what, where, and which claims the
/// token carried (their names only).
pub fn http_failure(method: &str, url: &str, status: u16, request_id: &str, claim_names: &[String], detail: &str) {
    let Some(lab) = current() else { return };
    let where_ = url::Url::parse(url).map(|u| format!("{}{}", u.host_str().unwrap_or_default(), u.path())).unwrap_or_default();
    let detail: String = detail.chars().take(400).collect();
    write(
        &lab,
        "http",
        "",
        &format!("{method} {where_} returned {status} (request-id {request_id}; token claims: {}). {detail}", claim_names.join(",")),
    );
}

/// Names of the claims a token carries, never their values.
pub fn claim_names(token: &str) -> Vec<String> {
    use base64::Engine;
    let Some(payload) = token.split('.').nth(1) else { return vec![] };
    let Ok(bytes) = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')) else { return vec![] };
    let Ok(Value::Object(map)) = serde_json::from_slice::<Value>(&bytes) else { return vec![] };
    map.keys().cloned().collect()
}

/// Lines written in the last `minutes` (all when None).
pub fn read(lab_id: &str, minutes: Option<i64>) -> Vec<Value> {
    let text = std::fs::read_to_string(path(lab_id)).unwrap_or_default();
    let since = minutes.map(|m| chrono::Local::now() - chrono::Duration::minutes(m));
    text.lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| match since {
            None => true,
            Some(since) => v["t"].as_str().and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok()).is_some_and(|t| t >= since),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_log_line_never_carries_a_token() {
        let dir = std::env::temp_dir().join(format!("e7lab-log-test-{}", std::process::id()));
        let jwt = "eyJ0eXAiOiJKV1QifQ.eyJzY3AiOiJ4In0.sig";
        write_in(&dir, "abc123", "note", "gsa-client", &format!("Authorization: Bearer {jwt} refresh_token=0.AXoA123 X-XSRF-TOKEN=abc token {jwt}"));
        let text = std::fs::read_to_string(dir.join("abc123.jsonl")).unwrap();
        assert!(!text.contains("eyJ"), "{text}");
        assert!(!text.contains("0.AXoA123") && !text.contains("XSRF-TOKEN=abc"), "{text}");
        assert!(text.contains("Bearer [redacted]"), "{text}");
        let line: Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
        assert_eq!(line["kind"], "note");
        assert_eq!(line["step"], "gsa-client");
        // Lab ids that could leave the folder are ignored.
        write_in(&dir, "../x", "note", "", "x");
        assert!(!dir.join("../x.jsonl").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_claim_names_are_kept() {
        use base64::Engine;
        let body = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(r#"{"aud":"https://graph.microsoft.com","scp":"User.Read"}"#);
        let names = claim_names(&format!("h.{body}.s"));
        assert_eq!(names, vec!["aud".to_string(), "scp".to_string()]);
    }
}
