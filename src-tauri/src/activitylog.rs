//! A lab's activity, kept on disk so it can be read while a run goes on and
//! sent when something fails: every note, step change, removal and failed
//! Microsoft call, one JSON line each, in
//! `%LOCALAPPDATA%\ME7LabHydrator\logs\<lab>.jsonl`. The app window and the
//! command line both write it. Never a token, secret or header value.

use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Past this size the file is moved to `<lab>.1.jsonl` and a new one starts.
const ROTATE_BYTES: u64 = 20 * 1024 * 1024;

static WRITE: Mutex<()> = Mutex::new(());

/// Secret values this process made or read (the weather MCP server's key):
/// replaced wherever they appear in a log line, even quoted back by Microsoft
/// in an error, where no secret name stands before them.
static HIDDEN: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Keeps `secret` out of every log line from now on.
pub fn hide(secret: &str) {
    if secret.len() < 8 {
        return;
    }
    let mut hidden = HIDDEN.lock().unwrap_or_else(|e| e.into_inner());
    if !hidden.iter().any(|s| s == secret) {
        if hidden.len() >= 64 {
            hidden.remove(0);
        }
        hidden.push(secret.to_owned());
    }
}

pub fn dir() -> PathBuf {
    crate::profiles::data_dir().join("logs")
}

pub fn path(lab_id: &str) -> PathBuf {
    dir().join(format!("{lab_id}.jsonl"))
}

/// Names whose value is a secret, wherever it appears (query, header, JSON, cookie).
const SECRET_KEYS: &[&str] = &["refresh_token", "access_token", "id_token", "client_secret", "password", "xsrf-token", "x-xsrf-token", "sccauth", "sig", "temporaryaccesspass", "code", "authorization", "cookie", "set-cookie", "bearer"];

fn value_end(bytes: &[u8], start: usize) -> usize {
    let mut end = start;
    while end < bytes.len() && !matches!(bytes[end], b' ' | b'\t' | b'\n' | b'\r' | b'\\' | b'"' | b'\'' | b',' | b';' | b'&' | b'}' | b')' | b']') {
        end += 1;
    }
    end
}

/// Removes secrets from a log line: JWTs anywhere, and the value after any
/// secret name, whether written key=value, key: value, \"key\":\"value\" or
/// as a header or cookie.
pub fn redact(text: &str) -> String {
    let mut owned = text.to_owned();
    for secret in HIDDEN.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        if owned.contains(secret.as_str()) {
            owned = owned.replace(secret.as_str(), "(hidden)");
        }
    }
    let text = owned.as_str();
    let lower = text.to_ascii_lowercase();
    let bytes = text.as_bytes();
    let lb = lower.as_bytes();
    let mut cut: Vec<(usize, usize)> = Vec::new();
    // JWTs (header.payload.signature, base64url starting eyJ).
    let mut from = 0;
    while let Some(at) = text[from..].find("eyJ") {
        let start = from + at;
        let end = value_end(bytes, start);
        cut.push((start, end));
        from = end.max(start + 3);
    }
    for key in SECRET_KEYS {
        let mut from = 0;
        while let Some(at) = lower[from..].find(key) {
            let key_start = from + at;
            let mut i = key_start + key.len();
            from = i;
            // A whole name only: not \"signal\" for \"sig\" or \"codes\" for \"code\".
            let before_ok = key_start == 0 || !lb[key_start - 1].is_ascii_alphanumeric() && lb[key_start - 1] != b'_';
            let after_ok = i >= lb.len() || !(lb[i].is_ascii_alphanumeric() || lb[i] == b'_');
            if !before_ok || !after_ok {
                continue;
            }
            let mut separator = false;
            while i < bytes.len() && matches!(bytes[i], b' ' | b'\"' | b'\'' | b':' | b'=' | b'\\') {
                separator |= matches!(bytes[i], b':' | b'=') || (*key == "bearer" && bytes[i] == b' ');
                i += 1;
            }
            // \"Bearer\" is followed by the token itself; any other name needs a : or =.
            if !separator {
                continue;
            }
            // Authorization: Bearer <token>, Cookie: a=b; c=d: the scheme word stays, its value goes.
            if (*key == "authorization") && lower[i..].starts_with("bearer ") {
                i += "bearer ".len();
            }
            let end = if matches!(*key, "cookie" | "set-cookie") { lower[i..].find('\n').map(|n| i + n).unwrap_or(bytes.len()) } else { value_end(bytes, i) };
            if end > i {
                cut.push((i, end));
            }
        }
    }
    cut.sort();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (start, end) in cut {
        if end <= at {
            continue;
        }
        let start = start.max(at);
        out.push_str(&text[at..start]);
        out.push_str("[redacted]");
        at = end;
    }
    out.push_str(&text[at..]);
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
        // In one write: another process may be writing to the same log.
        let _ = f.write_all(format!("{line}\n").as_bytes());
    }
}

/// A note from a step (the activity log line in the window).
/// Always for a named lab: two labs can run side by side, so nothing here
/// guesses which lab a line belongs to.
pub fn note(lab_id: &str, step: &str, text: &str) {
    write(lab_id, "note", step, text);
}

/// Microsoft's id of a request, or "none" when the answer carried none.
pub fn id_or_none(request_id: &str) -> &str {
    if request_id.is_empty() { "none" } else { request_id }
}

/// A Microsoft call that did not succeed: what, where, and which claims the
/// token carried (their names only).
pub fn http_failure(lab: &str, method: &str, url: &str, status: u16, request_id: &str, claim_names: &[String], detail: &str) {
    let where_ = url::Url::parse(url).map(|u| format!("{}{}", u.host_str().unwrap_or_default(), u.path())).unwrap_or_default();
    let detail: String = detail.chars().take(400).collect();
    write(
        lab,
        "http",
        "",
        &format!("{method} {where_} returned {status} (request-id {}; token claims: {}). {detail}", id_or_none(request_id), claim_names.join(",")),
    );
}

/// A Microsoft call that took long, answered or not: what a page or a step waited for.
pub fn slow_request(lab: &str, method: &str, url: &str, took: std::time::Duration) {
    let where_ = url::Url::parse(url).map(|u| format!("{}{}", u.host_str().unwrap_or_default(), u.path())).unwrap_or_default();
    write(lab, "http", "", &format!("{method} {where_} took {} s, its new tries included.", took.as_secs()));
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
    fn a_hidden_secret_never_reaches_a_log_line_even_quoted_back_bare() {
        let key = "4f1c2a9be07d43c6a1f0d2e3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7";
        hide(key);
        let line = redact(&format!(r#"PUT /toolServers returned 400 (BadRequest): header value '{key}' is not valid; {{"value":"{key}"}}"#));
        assert!(!line.contains(key), "{line}");
        assert!(line.contains("(hidden)"), "{line}");
        // Short values are never registered: they would hide ordinary words.
        hide("abc");
        assert_eq!(redact("abc def"), "abc def");
    }

    #[test]
    fn secrets_are_redacted_in_json_headers_cookies_and_queries() {
        let cases = [
            (r#"{"refresh_token": "0.AXoA-secret", "scope": "x"}"#, "0.AXoA-secret"),
            ("Cookie: sccauth=AbCd123; XSRF-TOKEN=xyz%3D", "AbCd123"),
            ("Cookie: sccauth=AbCd123; XSRF-TOKEN=xyz%3D", "xyz%3D"),
            ("GET https://x.blob.core.windows.net/a?sv=1&sig=S1gn4ture%2B&se=2", "S1gn4ture"),
            ("password: Hunter2!", "Hunter2!"),
            ("client_secret=abc~def", "abc~def"),
            (r#"{"temporaryAccessPass":"K7#pass"}"#, "K7#pass"),
            ("Authorization: Bearer abc.def", "abc.def"),
        ];
        for (line, secret) in cases {
            let out = redact(line);
            assert!(!out.contains(secret), "{line} -> {out}");
            assert!(out.contains("[redacted]"), "{out}");
        }
        assert_eq!(redact("signal codes passwordless sign-in"), "signal codes passwordless sign-in");
        assert_eq!(redact("returned 500 (request-id 30f2aabb)"), "returned 500 (request-id 30f2aabb)");
    }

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
