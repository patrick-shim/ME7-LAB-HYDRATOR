//! Defender portal actions that Microsoft exposes only to the portal itself.
//!
//! The app opens its own window on security.microsoft.com. The operator signs
//! in there once (the window keeps its session). The app then runs a fixed
//! script in that page, which calls the portal's own endpoints with the
//! portal's session, exactly as the portal's buttons do. The script reports
//! back through the window title, so the remote page is never given access to
//! the app's commands. Tokens and cookies never leave the page.
//!
//! These endpoints are undocumented and can change; every action is verified
//! afterwards through a supported API, and the guided steps stay as fallback.

use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

const WINDOW: &str = "defender-portal";
const ORIGIN: &str = "https://security.microsoft.com";
const RESULT_PREFIX: &str = "E7RESULT:";
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(300);
const ACTION_TIMEOUT: Duration = Duration::from_secs(300);

/// Everything the workspace connect needs, read from Azure beforehand.
#[derive(Clone, Debug)]
pub struct Workspace {
    pub name: String,
    pub customer_id: String,
    pub subscription_id: String,
    pub resource_group: String,
    pub region: String,
}

#[derive(Clone, Debug)]
pub enum Action {
    /// Defender > Settings > Endpoints > Advanced features > Microsoft Intune connection.
    IntuneConnection,
    /// Defender > Settings > Microsoft Sentinel > Connect. Secondary when the
    /// tenant already has a primary workspace; primary only when it has none.
    ConnectWorkspace(Workspace),
}

#[derive(Debug, Deserialize)]
pub struct Outcome {
    pub ok: bool,
    #[serde(default)]
    pub message: String,
}

/// Shared helpers for every script: a same-origin call with the portal's
/// anti-forgery header, and the title-based reply.
const PRELUDE: &str = r#"
const __xsrf = () => decodeURIComponent((document.cookie.match(/(?:^|; )XSRF-TOKEN=([^;]+)/) || [])[1] || "");
const __call = async (method, path, body) => {
  const r = await fetch(path, { method, credentials: "include", headers: { "X-XSRF-TOKEN": __xsrf(), "Accept": "application/json", "Content-Type": "application/json" }, body: body === undefined ? undefined : JSON.stringify(body) });
  const text = await r.text();
  let data = null; try { data = JSON.parse(text); } catch (_) { data = text; }
  if (r.status >= 400) throw new Error(method + " " + path.split("?")[0] + " returned " + r.status);
  return data;
};
const __reply = (id, value) => { const t = "E7RESULT:" + id + ":" + JSON.stringify(value); let n = 0; const set = () => { document.title = t; if (++n < 40) setTimeout(set, 250); }; set(); };
"#;

pub fn script(id: &str, action: &Action) -> String {
    let body = match action {
        Action::IntuneConnection => r#"
  const status = async () => (await __call("GET", "/apiproxy/mtp/responseApiPortal/onboarding/intune/status")) === 1;
  if (await status()) return { ok: true, changed: false, message: "Microsoft Intune connection was already on." };
  await __call("POST", "/apiproxy/mtp/responseApiPortal/onboarding/intune/provision", {});
  return (await status()) ? { ok: true, changed: true, message: "Turned on Microsoft Intune connection." } : { ok: false, message: "Defender accepted the change but the connection is not on yet." };
"#
        .to_owned(),
        Action::ConnectWorkspace(ws) => {
            let params = json!({
                "name": ws.name, "id": ws.customer_id, "sub": ws.subscription_id, "rg": ws.resource_group, "region": ws.region
            });
            format!(
                r#"
  const ws = {params};
  const list = async () => Object.values(((await __call("GET", "/apiproxy/mtp/urbacConfiguration/gw/unifiedrbac/configuration/workspaces?includeCanWorkspaceBeEnabled=false&includeWorkspaceSyncStatus=true")) || {{}}).workspaces || {{}});
  const before = await list();
  const mine = before.find(w => (w.workspaceId || "").toLowerCase() === ws.id.toLowerCase());
  if (mine) return {{ ok: true, changed: false, message: ws.name + " was already connected (" + mine.workspaceType + ")." }};
  const type = before.some(w => w.workspaceType === "Primary") ? "Secondary" : "Primary";
  const connect = {{}};
  connect[ws.id] = {{ WorkspaceName: ws.name, SubscriptionId: ws.sub, WorkspaceId: ws.id, ResourceGroup: ws.rg, WorkspaceRegion: ws.region, WorkspaceType: type, WorkspaceStatus: null }};
  await __call("PUT", "/apiproxy/mtp/sentinelOnboarding/sentinel/onboarding/usercontext", {{ workspacesToConnect: connect, workspacesToDisconnect: [], importIncidentCreationRules: false, isocOnboarding: false }});
  for (let i = 0; i < 48; i++) {{
    const now = (await list()).find(w => (w.workspaceId || "").toLowerCase() === ws.id.toLowerCase());
    if (now) return {{ ok: true, changed: true, message: "Connected " + ws.name + " to the Defender portal as " + type.toLowerCase() + "." }};
    await new Promise(r => setTimeout(r, 5000));
  }}
  return {{ ok: false, message: "Defender accepted the connection but " + ws.name + " is not listed yet. Check again in a few minutes." }};
"#
            )
        }
    };
    format!(
        "(async () => {{ {PRELUDE}\n try {{ const out = await (async () => {{ {body} }})(); __reply({id:?}, out); }} catch (e) {{ __reply({id:?}, {{ ok: false, message: String(e && e.message || e) }}); }} }})();",
    )
}

/// The tenant the open Defender window was signed in to.
static WINDOW_TENANT: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// Close the Defender window (sign-out, removed setup, another tenant). It is
/// private (no stored cookies), so its sign-in ends with it.
pub fn close(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window(WINDOW) {
        let _ = window.destroy();
    }
    WINDOW_TENANT.lock().unwrap().clear();
}

/// Run one action in the app's Defender window, signing in first if needed.
pub async fn run(app: &tauri::AppHandle, tenant: &str, action: Action) -> Result<Outcome, String> {
    // Never act in a window signed in to another lab's tenant.
    if *WINDOW_TENANT.lock().unwrap() != tenant {
        close(app);
    }
    let window = match app.get_webview_window(WINDOW) {
        Some(window) => window,
        None => {
            *WINDOW_TENANT.lock().unwrap() = tenant.to_owned();
            let url = format!("{ORIGIN}/homepage?tid={}", urlencoding(tenant));
            WebviewWindowBuilder::new(app, WINDOW, WebviewUrl::External(url.parse().map_err(|_| "Bad portal address.")?))
                .title("Microsoft Defender — sign in once; E7 Lab Hydrator does the rest")
                .inner_size(1100.0, 780.0)
                // No cookies kept on disk: the sign-in ends with the window.
                .incognito(true)
                .build()
                .map_err(|e| format!("Could not open the Defender window: {e}"))?
        }
    };
    let _ = window.show();
    let _ = window.set_focus();

    // Wait until the portal itself is loaded (not the Microsoft sign-in page).
    let deadline = tokio::time::Instant::now() + SIGN_IN_TIMEOUT;
    loop {
        let on_portal = window.url().ok().is_some_and(|u| u.origin().ascii_serialization() == ORIGIN && !u.path().starts_with("/login"));
        if on_portal {
            let probe = format!("E7READY-{}", uuid::Uuid::new_v4().simple());
            let _ = window.eval(format!(
                "(async()=>{{try{{const r=await fetch('/apiproxy/mtp/responseApiPortal/onboarding/intune/status',{{credentials:'include',headers:{{'X-XSRF-TOKEN':decodeURIComponent((document.cookie.match(/(?:^|; )XSRF-TOKEN=([^;]+)/)||[])[1]||''),'Accept':'application/json'}}}});if(r.ok)document.title={probe:?};}}catch(_){{}}}})();"
            ));
            tokio::time::sleep(Duration::from_secs(2)).await;
            if window.title().ok().as_deref() == Some(probe.as_str()) {
                break;
            }
        }
        if tokio::time::Instant::now() > deadline {
            return Err("Sign in to Microsoft Defender in the window the app opened, then try again.".into());
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }

    let id = uuid::Uuid::new_v4().simple().to_string();
    window.eval(script(&id, &action)).map_err(|e| format!("Could not run the portal action: {e}"))?;
    let marker = format!("{RESULT_PREFIX}{id}:");
    let deadline = tokio::time::Instant::now() + ACTION_TIMEOUT;
    loop {
        if let Some(raw) = window.title().ok().and_then(|t| t.strip_prefix(&marker).map(str::to_owned)) {
            let outcome: Outcome = serde_json::from_str(&raw).map_err(|_| "The portal returned an unreadable answer.".to_string())?;
            let _ = window.hide();
            return Ok(outcome);
        }
        if tokio::time::Instant::now() > deadline {
            return Err("The Defender portal did not answer in five minutes.".into());
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

fn urlencoding(value: &str) -> String {
    value.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.')).collect()
}

/// Reads the workspace details the connect action needs from its ARM record.
pub fn workspace_from_arm(record: &Value) -> Option<Workspace> {
    let id = record.get("id")?.as_str()?;
    let parts: Vec<&str> = id.split('/').collect();
    let at = |key: &str| parts.iter().position(|p| p.eq_ignore_ascii_case(key)).and_then(|i| parts.get(i + 1)).map(|s| s.to_string());
    Some(Workspace {
        name: record.get("name")?.as_str()?.to_owned(),
        customer_id: record.pointer("/properties/customerId")?.as_str()?.to_owned(),
        subscription_id: at("subscriptions")?,
        resource_group: at("resourceGroups")?,
        region: record.get("location")?.as_str()?.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_details_come_from_the_arm_record() {
        let ws = workspace_from_arm(&json!({
            "id": "/subscriptions/s1/resourceGroups/rg-e7lab-x/providers/Microsoft.OperationalInsights/workspaces/law-e7lab-x",
            "name": "law-e7lab-x", "location": "eastus2", "properties": { "customerId": "c1" }
        }))
        .unwrap();
        assert_eq!((ws.subscription_id.as_str(), ws.resource_group.as_str(), ws.customer_id.as_str()), ("s1", "rg-e7lab-x", "c1"));
    }

    #[test]
    fn scripts_reply_through_the_title_and_never_reveal_the_session() {
        let ws = Workspace { name: "law\"x".into(), customer_id: "c1".into(), subscription_id: "s".into(), resource_group: "r".into(), region: "eastus2".into() };
        for action in [Action::IntuneConnection, Action::ConnectWorkspace(ws)] {
            let s = script("abc", &action);
            assert!(s.contains("__reply(\"abc\""));
            // Values are JSON-encoded, so a name cannot break out of the script.
            assert!(!s.contains("law\"x\""));
            // The session never leaves the page: only same-origin relative paths.
            assert!(!s.contains("https://"));
        }
    }

    #[test]
    fn a_second_workspace_never_replaces_an_existing_primary() {
        let s = script("id", &Action::ConnectWorkspace(Workspace { name: "w".into(), customer_id: "c".into(), subscription_id: "s".into(), resource_group: "r".into(), region: "x".into() }));
        assert!(s.contains(r#"before.some(w => w.workspaceType === "Primary") ? "Secondary" : "Primary""#));
        assert!(s.contains("workspacesToDisconnect: []"));
    }
}

#[cfg(test)]
#[test]
#[ignore = "writes the scripts to E7_SCRIPT_DIR for a manual check in a signed-in page"]
fn dump_scripts() {
    let dir = std::env::var("E7_SCRIPT_DIR").unwrap();
    let ws = Workspace { name: "law-e7lab-abc123".into(), customer_id: "00000000-0000-0000-0000-000000000001".into(), subscription_id: "00000000-0000-0000-0000-000000000002".into(), resource_group: "rg-e7lab-abc123".into(), region: "eastus2".into() };
    std::fs::write(format!("{dir}/intune.js"), script("t1", &Action::IntuneConnection)).unwrap();
    std::fs::write(format!("{dir}/connect.js"), script("t2", &Action::ConnectWorkspace(ws))).unwrap();
}
