//! Drives the open app window from the command line: every button has a
//! command, and while the app runs they go through it, so the window shows
//! what happens and its Defender window can do the "Do it for me" steps.
//!
//! The app listens on 127.0.0.1 only, on a port chosen at start, and writes
//! the port and a random key to control.json in its data folder (readable by
//! this Windows user only, like the rest of that folder). A request without
//! that key is refused. One JSON line in, one JSON line out.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

#[derive(Serialize, Deserialize)]
pub struct Endpoint {
    pub port: u16,
    pub key: String,
    pub pid: u32,
    pub version: String,
}

#[derive(Serialize, Deserialize)]
pub struct Request {
    pub key: String,
    pub command: String,
    #[serde(default)]
    pub args: Value,
}

/// The commands the app answers, the same actions as its buttons.
pub const COMMANDS: &[(&str, &str)] = &[
    ("ping", "The app's version and process"),
    ("operation", "What runs in the app now"),
    ("session", "Who is signed in"),
    ("sign-in", "Sign in (opens your browser)"),
    ("setup", "Connect > Set up this tenant again (a Global Administrator signs in in the browser)"),
    ("plan", "Re-check every step (the Hydrate page's Re-check)"),
    ("cost", "What a Hydrate run would start billing each month"),
    ("hydrate", "Hydrate / Continue / Try again"),
    ("check", "Check now / I've done it on a step (--step)"),
    ("portal", "Do it for me on a step (--step): runs in the app's Defender window"),
    ("status", "The lab's record: personas, VM, step history"),
    ("access-pass", "Access pass for a persona (--alias)"),
    ("vm", "Start the VM / Stop the VM (--action start|deallocate)"),
    ("vm-access", "Whether the desktop is ready to connect"),
    ("billable", "What Save cost would remove"),
    ("remove-billable", "Save cost (--keep-licenses keeps the licenses)"),
    ("scenario-signals", "Threat signals > Send the signals again"),
    ("scenario-reset", "Threat signals > Reset the scenario"),
    ("waf-reset", "Web app attack and defense > Reset WAF"),
    ("identity-signals", "Active Directory > Send the signals again"),
    ("identity-reset", "Active Directory > Set up the weak spots again"),
    ("identity-remove", "Dehydrate > Remove Active Directory (--yes)"),
    ("dehydrate-preview", "What Dehydrate would remove"),
    ("dehydrate", "Dehydrate"),
    ("diagnostics", "Save diagnostics"),
    ("sweep", "Find leftovers of the lab (--remove --yes deletes them)"),
    ("tenant-wide", "List the tenant-wide changes Dehydrate asks about"),
    ("licenses", "License choices for the lab users"),
    ("license-plan", "Free licenses, who needs one, and who could lend one"),
    ("readiness", "The readiness scan (optional --subscription)"),
    ("forget-lab", "Forget a lab on this computer (the tenant is not changed)"),
    ("remove-setup", "Dehydrate > Remove tenant setup and forget this lab (a Global Administrator signs in in the browser)"),
    ("agent-chat", "Agent chat: send a message (--message, optional --conversation)"),
    ("perception-cost", "Perception's cost this month"),
    ("hunting-records", "Defender hunting > Check the records: how many rows each case's queries find"),
    ("scenario-alerts", "Threat signals > Check the alerts: what the last set of signals raised so far"),
    ("exposure", "Web app attack and defense (--action discover|set-aside|pen-test|protect|session|stop|start, --host, --session, --yes)"),
    ("threat-article", "The newest threat article (--yes starts Protect against a threat on it, billed)"),
    ("playbook", "The Perception playbooks' last runs; with --name, what a run would work on and cost (--target, --yes starts it, billed)"),
    ("permissions", "Permissions added in later versions that the lab app was set up without"),
    ("sign-out", "Sign out"),
];

pub fn endpoint_path() -> PathBuf {
    crate::profiles::data_dir().join("control.json")
}

/// The open app's endpoint, if one answers.
pub fn find() -> Option<Endpoint> {
    let text = std::fs::read_to_string(endpoint_path()).ok()?;
    let endpoint: Endpoint = serde_json::from_str(&text).ok()?;
    // Left behind by an app that crashed: the port may now be someone else's,
    // so never send the key there. The file stays (the next window writes its
    // own): a check that failed must not hide a window that is open.
    if !app_process_alive(endpoint.pid) {
        return None;
    }
    std::net::TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], endpoint.port)), std::time::Duration::from_millis(500)).ok()?;
    Some(endpoint)
}

/// Whether `pid` is a running Microsoft ME7 Lab Hydrator (the same program as this one).
fn app_process_alive(pid: u32) -> bool {
    let Ok(me) = std::env::current_exe() else { return false };
    let name = me.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut system = std::process::Command::new("tasklist");
        system.args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"]);
        system.creation_flags(crate::bootstrap::CREATE_NO_WINDOW);
        system.output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).to_lowercase().contains(&format!("\"{name}\"")))
    }
    #[cfg(unix)]
    {
        // macOS and Linux: the command name of the process (comm is cut to 15 characters on Linux).
        std::process::Command::new("ps")
            .args(["-p", &pid.to_string(), "-o", "comm="])
            .output()
            .is_ok_and(|o| {
                let seen = String::from_utf8_lossy(&o.stdout).trim().to_lowercase();
                let seen = seen.rsplit('/').next().unwrap_or_default().to_owned();
                !seen.is_empty() && (seen == name || (seen.len() >= 15 && name.starts_with(&seen)))
            })
    }
}

/// Sends one command to the open app and waits for its answer.
pub async fn send(endpoint: &Endpoint, command: &str, args: Value) -> Result<Value, String> {
    let stream = tokio::net::TcpStream::connect(("127.0.0.1", endpoint.port)).await.map_err(|e| format!("The app did not answer: {e}"))?;
    let (read, mut write) = stream.into_split();
    let request = serde_json::to_string(&Request { key: endpoint.key.clone(), command: command.into(), args }).map_err(|e| e.to_string())?;
    write.write_all(format!("{request}\n").as_bytes()).await.map_err(|e| e.to_string())?;
    let mut line = String::new();
    BufReader::new(read).read_line(&mut line).await.map_err(|e| e.to_string())?;
    let reply: Value = serde_json::from_str(line.trim()).map_err(|_| "The app closed the connection before answering.".to_string())?;
    if reply["ok"].as_bool() == Some(true) {
        Ok(reply["result"].clone())
    } else {
        Err(reply["error"].as_str().unwrap_or("The app refused the command.").to_owned())
    }
}

fn new_key() -> String {
    format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple())
}

/// Constant-time comparison, so the key cannot be guessed byte by byte.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Starts listening; `handle` runs one command and returns its result.
pub fn serve<F, Fut>(handle: F)
where
    F: Fn(String, Value) -> Fut + Send + Sync + Clone + 'static,
    Fut: std::future::Future<Output = Result<Value, String>> + Send + 'static,
{
    tauri::async_runtime::spawn(async move {
        let Ok(listener) = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await else { return };
        let Ok(addr) = listener.local_addr() else { return };
        let key = new_key();
        let endpoint = Endpoint { port: addr.port(), key: key.clone(), pid: std::process::id(), version: env!("CARGO_PKG_VERSION").into() };
        let _ = std::fs::create_dir_all(crate::profiles::data_dir());
        let text = serde_json::to_string(&endpoint).unwrap_or_default();
        if std::fs::write(endpoint_path(), &text).is_err() {
            return;
        }
        let _ = SERVING.set(text);
        loop {
            let Ok((stream, peer)) = listener.accept().await else {
                // A failing accept (for example no handles left) must not spin a core.
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                continue;
            };
            if !peer.ip().is_loopback() {
                continue;
            }
            let handle = handle.clone();
            let key = key.clone();
            tauri::async_runtime::spawn(async move {
                let (read, mut write) = stream.into_split();
                let mut line = String::new();
                // One request line of at most 1 MiB, within 30 seconds.
                let mut reader = BufReader::new(tokio::io::AsyncReadExt::take(read, 1 << 20));
                match tokio::time::timeout(std::time::Duration::from_secs(30), reader.read_line(&mut line)).await {
                    Ok(Ok(n)) if n > 0 => {}
                    _ => return,
                }
                let reply = match serde_json::from_str::<Request>(line.trim()) {
                    Ok(request) if same(&request.key, &key) => {
                        // Logged to the lab the command is for, not whichever lab the window shows.
                        let line = format!("Command line: {}", request.command);
                        if let Some(lab) = request.args.get("lab").and_then(Value::as_str) {
                            crate::activitylog::write(lab, "note", "", &line);
                        }
                        match handle(request.command, request.args).await {
                            Ok(result) => json!({ "ok": true, "result": result }),
                            Err(error) => json!({ "ok": false, "error": error }),
                        }
                    }
                    _ => json!({ "ok": false, "error": "Refused: wrong or missing key." }),
                };
                let _ = write.write_all(format!("{reply}\n").as_bytes()).await;
            });
        }
    });
}

/// This process's endpoint file, while it serves: `restore` writes it again.
static SERVING: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Writes the endpoint file again after `forget` when the app stays open
/// after all (an update whose installer could not start), so the command
/// line keeps going through this window.
pub fn restore() {
    if let Some(text) = SERVING.get() {
        if !endpoint_path().exists() {
            let _ = std::fs::write(endpoint_path(), text);
        }
    }
}

/// Removes the endpoint file if it is this process's.
pub fn forget() {
    if let Ok(text) = std::fs::read_to_string(endpoint_path()) {
        if serde_json::from_str::<Endpoint>(&text).is_ok_and(|e| e.pid == std::process::id()) {
            let _ = std::fs::remove_file(endpoint_path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_long_random_and_compared_exactly() {
        let (a, b) = (new_key(), new_key());
        assert_eq!(a.len(), 64);
        assert_ne!(a, b);
        assert!(same(&a, &a.clone()));
        assert!(!same(&a, &b));
        assert!(!same(&a, &a[..63]));
    }

    #[test]
    fn a_dead_or_foreign_process_is_never_sent_the_key() {
        // A live process running this same program counts; a gone one does not.
        assert!(app_process_alive(std::process::id()));
        assert!(!app_process_alive(u32::MAX - 7));
    }
}
