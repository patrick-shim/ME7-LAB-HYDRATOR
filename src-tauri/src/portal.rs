//! Defender portal actions that Microsoft exposes only to the portal itself.
//!
//! The app opens its own window on security.microsoft.com. The operator signs
//! in there once (until the window closes). The app then runs a fixed
//! script in that page, which calls the portal's own endpoints with the
//! portal's session, exactly as the portal's buttons do. The script reports
//! back through the page's title, so the remote page is never given access to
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
const RESULT_PREFIX: &str = "ME7RESULT:";
/// How the readiness probe's answer starts.
const READY_PREFIX: &str = "ME7READY-";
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
    /// Defender > Permissions > Roles > Workload settings: unified RBAC for
    /// every Defender workload (Endpoint, Office 365, Identity, Cloud Apps),
    /// each after importing its existing roles. Nothing is turned off.
    UnifiedRbac,
}

/// How an action went, said in sentences the window can translate.
#[derive(Debug)]
pub struct Outcome {
    pub ok: bool,
    pub message: String,
    /// Unified RBAC: the workloads the portal shows as active afterwards (Mde, Mdo, Mdi, Mda).
    pub active: Vec<String>,
    /// Unified RBAC: the names of the fields Defender answered with, when it
    /// shows nothing as active. For the log, so a changed answer is visible.
    pub fields: String,
    /// The tenant the window was checked to be signed in to (set by the app, never by the page).
    pub tenant: String,
}

/// What a script answers through the page's title: facts only. The sentences
/// are made here ([`said`]), where they can be translated.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Answer {
    ok: bool,
    changed: bool,
    /// ConnectWorkspace: it is (or became) the tenant's primary workspace.
    primary: bool,
    /// UnifiedRbac: codes of the workloads active afterwards, switched on by
    /// this run, and left alone because their roles could not be read.
    active: Vec<String>,
    activated: Vec<String>,
    unread: Vec<String>,
    refused: Vec<Refused>,
    fields: String,
    /// The script stopped: Defender's HTTP status, or the page's own error.
    status: u16,
    error: String,
}

/// A workload Defender did not switch on.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Refused {
    workload: String,
    status: u16,
    error: String,
}

/// Every Defender workload Perception reads, in the portal's order: the
/// portal's code, and its name. Microsoft Sentinel is activated per workspace.
const WORKLOADS: &[(&str, &str)] = &[("Mde", "Defender for Endpoint"), ("Mdo", "Defender for Office 365"), ("Mdi", "Defender for Identity"), ("Mda", "Defender for Cloud Apps")];

fn workload_names<'a>(codes: impl IntoIterator<Item = &'a String>) -> String {
    let codes: Vec<&String> = codes.into_iter().collect();
    WORKLOADS.iter().filter(|(code, _)| codes.iter().any(|c| c.as_str() == *code)).map(|(_, name)| *name).collect::<Vec<_>>().join(", ")
}

/// Why a call to the portal failed: its status, or the page's words.
fn why(status: u16, error: &str) -> String {
    match (status, error.trim().trim_end_matches('.')) {
        (0, "") => "Defender gave no reason.".into(),
        (0, error) => format!("The page reported this error: {error}."),
        (status, _) => format!("Defender answered with HTTP {status}."),
    }
}

/// The script's answer in whole sentences.
fn said(action: &Action, answer: &Answer) -> String {
    if answer.status != 0 || !answer.error.is_empty() {
        return ["Defender did not make the change.".to_owned(), why(answer.status, &answer.error)].join(" ");
    }
    match action {
        Action::IntuneConnection => match (answer.ok, answer.changed) {
            (true, false) => "Microsoft Intune connection was already on.".into(),
            (true, true) => "Turned on Microsoft Intune connection.".into(),
            (false, _) => "Defender accepted the change but the connection is not on yet.".into(),
        },
        Action::ConnectWorkspace(ws) => {
            let name = &ws.name;
            match (answer.ok, answer.changed, answer.primary) {
                (true, false, _) => format!("Workspace {name} was already connected to the Defender portal."),
                (true, true, true) => format!("Connected workspace {name} to the Defender portal as the primary workspace."),
                (true, true, false) => format!("Connected workspace {name} to the Defender portal as a secondary workspace."),
                (false, ..) => format!("Defender accepted the connection but does not list workspace {name} yet. Check again in a few minutes."),
            }
        }
        Action::UnifiedRbac => {
            let mut lines = vec![];
            if !answer.ok && !answer.activated.is_empty() {
                lines.push("Defender accepted the change but shows no workload as active yet. Check Workload settings in a few minutes.".to_owned());
            }
            if !answer.active.is_empty() {
                lines.push(format!("Unified RBAC is active for {}.", workload_names(&answer.active)));
            }
            let (shown, waiting): (Vec<&String>, Vec<&String>) = answer.activated.iter().partition(|c| answer.active.contains(c));
            if !shown.is_empty() {
                lines.push(format!("The app just turned it on for {}.", workload_names(shown)));
            }
            if !waiting.is_empty() && answer.ok {
                lines.push(format!("Defender accepted it but does not show it yet for {}.", workload_names(waiting)));
            }
            if !answer.unread.is_empty() {
                lines.push(format!("The app left {} as it was, because it does not recognize the form of the roles to import.", workload_names(&answer.unread)));
            }
            for refused in &answer.refused {
                lines.push(format!("Defender did not turn it on for {}, usually because this tenant's license does not include it.", workload_names([&refused.workload])));
                lines.push(why(refused.status, &refused.error));
            }
            lines.push("Microsoft Sentinel is activated per workspace in Workload settings.".to_owned());
            lines.join(" ")
        }
    }
}

/// Reads the signed-in portal's own tenant id from the top level of the
/// portal's tenant context and the unified RBAC tenant info (never a nested
/// id, which may name another tenant). Two different ids: no answer. Sets the title to `<probe>:<tenant id>`
/// (empty when neither answers with a GUID) once the portal accepts calls.
fn readiness_probe(probe: &str) -> String {
    format!(
        r#"(async()=>{{try{{
const h={{'X-XSRF-TOKEN':decodeURIComponent((document.cookie.match(/(?:^|; )XSRF-TOKEN=([^;]+)/)||[])[1]||''),'Accept':'application/json'}};
const r=await fetch('/apiproxy/mtp/responseApiPortal/onboarding/intune/status',{{credentials:'include',headers:h}});if(!r.ok)return;
const guid=/^[0-9a-f]{{8}}-[0-9a-f]{{4}}-[0-9a-f]{{4}}-[0-9a-f]{{4}}-[0-9a-f]{{12}}$/i;const ids=new Set();
const find=v=>{{if(v===null||typeof v!=='object'||Array.isArray(v))return;for(const[k,x]of Object.entries(v)){{if(/^(tenantid|tid|aadtenantid)$/i.test(k)&&typeof x==='string'&&guid.test(x))ids.add(x.toLowerCase());}}}};
for(const p of['/apiproxy/mtp/sccManagement/mgmt/TenantContext?realTime=true','/apiproxy/mtp/urbacConfiguration/gw/unifiedrbac/configuration/tenantinfo/?api-version=1.0']){{try{{const x=await fetch(p,{{credentials:'include',headers:h}});if(x.ok)find(await x.json());}}catch(_){{}}}}
const tid=ids.size===1?[...ids][0]:'';
document.title={probe:?}+':'+tid;}}catch(_){{}}}})();"#
    )
}

/// Whether the portal's own tenant id is the lab's. A missing id is not a match.
pub fn same_tenant(seen: &str, lab_tenant: &str) -> bool {
    !seen.is_empty() && seen.trim().eq_ignore_ascii_case(lab_tenant.trim())
}

/// Shared helpers for every script: a same-origin call with the portal's
/// anti-forgery header, and the title-based reply.
const PRELUDE: &str = r#"
const __xsrf = () => decodeURIComponent((document.cookie.match(/(?:^|; )XSRF-TOKEN=([^;]+)/) || [])[1] || "");
const __call = async (method, path, body, extra) => {
  const r = await fetch(path, { method, credentials: "include", headers: Object.assign({ "X-XSRF-TOKEN": __xsrf(), "Accept": "application/json", "Content-Type": "application/json" }, extra || {}), body: body === undefined ? undefined : JSON.stringify(body) });
  const text = await r.text();
  let data = null; try { data = JSON.parse(text); } catch (_) { data = text; }
  if (r.status >= 400) throw Object.assign(new Error("HTTP " + r.status), { status: r.status });
  return data;
};
// Why a call failed, as facts: the app makes the sentences.
const __why = e => ({ status: Number(e && e.status) || 0, error: String(e && e.message || e).slice(0, 300) });
const __reply = (id, value) => { const t = "ME7RESULT:" + id + ":" + JSON.stringify(value); let n = 0; const set = () => { document.title = t; if (++n < 40) setTimeout(set, 250); }; set(); };
"#;

/// Unified RBAC for every Defender workload. The portal's own calls (also
/// described in community write-ups); field names are read tolerantly and the
/// reply lists key names only, never values, so a changed shape is visible.
const URBAC_SCRIPT: &str = r#"
  const BASE = "/apiproxy/mtp/urbacConfiguration/gw/unifiedrbac/configuration";
  const WORKLOADS = ["Mde", "Mdo", "Mdi", "Mda"];
  const on = x => x === true || /^(enabled|active|on|true)$/i.test(String(x));
  const enabledFor = (info, code) => {
    let hit = false;
    const walk = v => {
      if (hit || v === null || typeof v !== "object") return;
      if (Array.isArray(v)) { v.forEach(walk); return; }
      const name = String(v.workload ?? v.workloadName ?? v.name ?? v.id ?? "").toLowerCase();
      if (name === code && [v.enabled, v.isEnabled, v.isActive, v.status, v.state].some(on)) { hit = true; return; }
      for (const [k, x] of Object.entries(v)) {
        if (k.toLowerCase() === code && (on(x) || (x && typeof x === "object" && [x.enabled, x.isEnabled, x.isActive, x.status].some(on)))) { hit = true; return; }
        walk(x);
      }
    };
    walk(info);
    return hit;
  };
  const keys = info => { const w = info && info.workloads; const first = Array.isArray(w) ? w[0] : w; return Object.keys(first || info || {}).slice(0, 12).join(", "); };
  const read = async () => __call("GET", BASE + "/tenantinfo/", undefined, { "api-version": "1.0" });
  const meta = k => k === "value" || k.startsWith("@odata");
  const empty = p => p === null || p === undefined || p === "" || (Array.isArray(p) && p.length === 0)
    || (typeof p === "object" && !Array.isArray(p) && Object.keys(p).every(meta) && (p.value === undefined || (Array.isArray(p.value) && p.value.length === 0)));
  const before = await read();
  const already = WORKLOADS.filter(c => enabledFor(before, c.toLowerCase()));
  const activated = [], unread = [], refused = [];
  for (const code of WORKLOADS) {
    if (already.includes(code)) continue;
    try {
      // Import the workload's existing roles first, so nobody loses access.
      const pending = await __call("GET", BASE + "/migration/importedRoleDefinitions/?workloadsToImportFrom[0]=" + code, undefined, { "api-version": "1.0" });
      const items = [];
      const collect = v => { if (Array.isArray(v)) v.forEach(collect); else if (v && typeof v === "object") { if (v.originalRoleId || v.originalId) items.push(v); else Object.values(v).forEach(collect); } };
      collect(pending);
      // Activate only after an explicit empty list or recognised roles: anything else could take access away.
      if (!empty(pending) && items.length === 0) { unread.push(code); continue; }
      const ids = items.filter(i => !on(i.isImported) && !on(i.imported)).map(i => String(i.originalRoleId || i.originalId));
      if (ids.length) { const body = { originalRoleIdsPerWorkload: {} }; body.originalRoleIdsPerWorkload[code] = ids; await __call("POST", BASE + "/migration/importedRoleDefinitions/", body, { "api-version": "1.0" }); }
      await __call("POST", BASE + "/enablement/?workload=" + code, undefined, { "api-version": "2.0" });
      activated.push(code);
    } catch (e) {
      refused.push(Object.assign({ workload: code }, __why(e)));
    }
  }
  // Wait until the portal shows what was just activated.
  let info = before;
  for (let i = 0; i < 12 && activated.some(c => !enabledFor(info, c.toLowerCase())); i++) {
    await new Promise(r => setTimeout(r, 5000));
    info = await read();
  }
  const active = WORKLOADS.filter(c => enabledFor(info, c.toLowerCase()));
  return { ok: active.length > 0, changed: activated.length > 0, active, activated, unread, refused, fields: active.length ? "" : keys(info) };
"#;

pub fn script(id: &str, action: &Action) -> String {
    let body = match action {
        Action::IntuneConnection => r#"
  const status = async () => (await __call("GET", "/apiproxy/mtp/responseApiPortal/onboarding/intune/status")) === 1;
  if (await status()) return { ok: true, changed: false };
  await __call("POST", "/apiproxy/mtp/responseApiPortal/onboarding/intune/provision", {});
  return { ok: await status(), changed: true };
"#
        .to_owned(),
        Action::UnifiedRbac => URBAC_SCRIPT.to_owned(),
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
  if (mine) return {{ ok: true, changed: false, primary: mine.workspaceType === "Primary" }};
  const type = before.some(w => w.workspaceType === "Primary") ? "Secondary" : "Primary";
  const connect = {{}};
  connect[ws.id] = {{ WorkspaceName: ws.name, SubscriptionId: ws.sub, WorkspaceId: ws.id, ResourceGroup: ws.rg, WorkspaceRegion: ws.region, WorkspaceType: type, WorkspaceStatus: null }};
  await __call("PUT", "/apiproxy/mtp/sentinelOnboarding/sentinel/onboarding/usercontext", {{ workspacesToConnect: connect, workspacesToDisconnect: [], importIncidentCreationRules: false, isocOnboarding: false }});
  for (let i = 0; i < 48; i++) {{
    const now = (await list()).find(w => (w.workspaceId || "").toLowerCase() === ws.id.toLowerCase());
    if (now) return {{ ok: true, changed: true, primary: type === "Primary" }};
    await new Promise(r => setTimeout(r, 5000));
  }}
  return {{ ok: false, changed: true }};
"#
            )
        }
    };
    format!(
        "(async () => {{ {PRELUDE}\n try {{ const out = await (async () => {{ {body} }})(); __reply({id:?}, out); }} catch (e) {{ __reply({id:?}, Object.assign({{ ok: false }}, __why(e))); }} }})();",
    )
}

/// The last answer a script gave through the page's title.
static ANSWER: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// Keeps a page title that is a script's answer; the portal's own are none.
fn hear(title: String) {
    if title.starts_with(READY_PREFIX) || title.starts_with(RESULT_PREFIX) {
        *ANSWER.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = title;
    }
}

/// What the script with this marker answered, once it has.
fn answer_to(marker: &str) -> Option<String> {
    ANSWER.lock().unwrap_or_else(std::sync::PoisonError::into_inner).strip_prefix(marker).map(str::to_owned)
}

/// The tenant the open Defender window was signed in to.
static WINDOW_TENANT: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// How a Defender window error ends when the change may or may not have
/// been made; run_in_portal adds what to do for that step.
pub const UNSURE: &str = "so the app does not know whether the change was made.";

/// Close the Defender window (sign-out, removed setup, another tenant). It is
/// private (no stored cookies), so its sign-in ends with it.
pub fn close(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window(WINDOW) {
        let _ = window.destroy();
    }
    WINDOW_TENANT.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
}

/// Run one action in the app's Defender window, signing in first if needed.
/// `tenant` is the lab's tenant id (a GUID); the action runs only after the
/// portal itself reports that same tenant.
pub async fn run(app: &tauri::AppHandle, tenant: &str, action: Action) -> Result<Outcome, String> {
    // Never act in a window signed in to another lab's tenant.
    if *WINDOW_TENANT.lock().unwrap_or_else(std::sync::PoisonError::into_inner) != tenant {
        close(app);
    }
    let window = match app.get_webview_window(WINDOW) {
        Some(window) => window,
        None => {
            *WINDOW_TENANT.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = tenant.to_owned();
            let url = format!("{ORIGIN}/homepage?tid={}", urlencoding(tenant));
            WebviewWindowBuilder::new(app, WINDOW, WebviewUrl::External(url.parse().map_err(|_| "Bad portal address.")?))
                .title("Microsoft Defender — sign in once; Microsoft ME7 Lab Hydrator makes this one change")
                .inner_size(1100.0, 780.0)
                // No cookies kept on disk: the sign-in ends with the window.
                .incognito(true)
                // The page answers in its title. The window keeps its own
                // title, so the answer is taken from the page here.
                .on_document_title_changed(|_, title| hear(title))
                .build()
                .map_err(|e| format!("Could not open the Defender window: {e}"))?
        }
    };
    let _ = window.show();
    let _ = window.set_focus();

    // Wait until the portal itself is loaded (not the Microsoft sign-in page).
    let deadline = tokio::time::Instant::now() + SIGN_IN_TIMEOUT;
    // One marker for every round, so a slow portal's late answer still counts.
    let probe = format!("{READY_PREFIX}{}", uuid::Uuid::new_v4().simple());
    let signed_in_to;
    loop {
        let on_portal = window.url().ok().is_some_and(|u| u.origin().ascii_serialization() == ORIGIN && !u.path().starts_with("/login"));
        if on_portal {
            let _ = window.eval(readiness_probe(&probe));
            tokio::time::sleep(Duration::from_secs(3)).await;
            if let Some(seen) = answer_to(&format!("{probe}:")) {
                signed_in_to = seen;
                break;
            }
        }
        if app.get_webview_window(WINDOW).is_none() {
            return Err("You closed the Defender window, so the app changed nothing. Choose Do it for me to try again, or do the step by hand with the steps below.".into());
        }
        if tokio::time::Instant::now() > deadline {
            return Err("Sign in to Microsoft Defender in the window the app opened within 5 minutes, then choose Do it for me again.".into());
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }

    if !same_tenant(&signed_in_to, tenant) {
        close(app);
        return Err(if signed_in_to.is_empty() {
            format!("The Defender window could not confirm which tenant it is signed in to, so the app changed nothing. The lab is in tenant {tenant}; do this step by hand with the steps below.")
        } else {
            format!("The Defender window is signed in to tenant {signed_in_to}, but the lab is in tenant {tenant}. The app changed nothing and closed the window; choose Do it for me again and sign in with an account of the lab's tenant.")
        });
    }
    let id = uuid::Uuid::new_v4().simple().to_string();
    window.eval(script(&id, &action)).map_err(|e| format!("Could not run the portal action: {e}"))?;
    let marker = format!("{RESULT_PREFIX}{id}:");
    let deadline = tokio::time::Instant::now() + ACTION_TIMEOUT;
    loop {
        if let Some(raw) = answer_to(&marker) {
            let answer: Answer = serde_json::from_str(&raw).map_err(|_| "The portal returned an unreadable answer.".to_string())?;
            let _ = window.hide();
            return Ok(Outcome { ok: answer.ok, message: said(&action, &answer), active: answer.active, fields: answer.fields, tenant: signed_in_to });
        }
        if app.get_webview_window(WINDOW).is_none() {
            return Err(format!("The Defender window was closed before it reported back, {UNSURE}"));
        }
        if tokio::time::Instant::now() > deadline {
            let _ = window.hide();
            return Err(format!("The Defender portal did not answer in five minutes, {UNSURE}"));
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
    fn the_portal_must_report_the_labs_own_tenant() {
        let lab = "11111111-1111-1111-1111-111111111111";
        assert!(same_tenant("11111111-1111-1111-1111-111111111111", lab));
        assert!(same_tenant("11111111-1111-1111-1111-111111111111".to_uppercase().as_str(), lab));
        assert!(!same_tenant("", lab), "an unknown tenant is never assumed");
        assert!(!same_tenant("22222222-2222-2222-2222-222222222222", lab));
        assert!(readiness_probe("ME7READY-x").contains("TenantContext"));
    }

    /// A window keeps the title it was made with: without the handler no
    /// answer ever arrives, and the step waits until it gives up.
    #[test]
    fn answers_come_from_the_pages_title_and_only_to_the_script_that_asked() {
        let (code, _) = include_str!("portal.rs").split_once("mod tests {").unwrap();
        assert!(code.contains(".on_document_title_changed(|_, title| hear(title))"));
        hear("ME7READY-a1:11111111-1111-1111-1111-111111111111".into());
        hear("Home - Microsoft Defender".into());
        assert_eq!(answer_to("ME7READY-a1:").as_deref(), Some("11111111-1111-1111-1111-111111111111"), "the portal's own title does not hide it");
        assert_eq!(answer_to("ME7RESULT:b2:"), None);
        hear("ME7RESULT:b2:{\"ok\":true}".into());
        assert_eq!(answer_to("ME7RESULT:b2:").as_deref(), Some("{\"ok\":true}"));
        assert_eq!(answer_to("ME7RESULT:c3:"), None);
    }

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
        for action in [Action::IntuneConnection, Action::ConnectWorkspace(ws), Action::UnifiedRbac] {
            let s = script("abc", &action);
            assert!(s.contains("__reply(\"abc\""));
            // Values are JSON-encoded, so a name cannot break out of the script.
            assert!(!s.contains("law\"x\""));
            // The session never leaves the page: only same-origin relative paths.
            assert!(!s.contains("https://"));
        }
    }

    #[test]
    fn unified_rbac_imports_existing_roles_before_it_activates_and_turns_nothing_off() {
        let s = script("id", &Action::UnifiedRbac);
        let import = s.find("/migration/importedRoleDefinitions/\", body").expect("imports roles");
        let enable = s.find("/enablement/?workload=\" + code").expect("activates each workload");
        assert!(import < enable);
        // Already active: nothing is sent for that workload.
        assert!(s.find("already.includes(code)) continue").unwrap() < import);
        for w in ["Mde", "Mdo", "Mdi", "Mda"] {
            assert!(s.contains(&format!("\"{w}\"")), "{w}");
            assert!(WORKLOADS.iter().any(|(code, _)| *code == w), "{w}");
        }
        assert!(!s.to_lowercase().contains("disable") && !s.contains("\"DELETE\""));
    }

    #[test]
    fn a_second_workspace_never_replaces_an_existing_primary() {
        let s = script("id", &Action::ConnectWorkspace(Workspace { name: "w".into(), customer_id: "c".into(), subscription_id: "s".into(), resource_group: "r".into(), region: "x".into() }));
        assert!(s.contains(r#"before.some(w => w.workspaceType === "Primary") ? "Secondary" : "Primary""#));
        assert!(s.contains("workspacesToDisconnect: []"));
    }
}

#[cfg(test)]
mod sentences {
    use super::*;

    fn answer(json: Value) -> Answer {
        serde_json::from_value(json).unwrap()
    }

    /// The scripts answer facts; no sentence is made in the page, where the
    /// window could not translate it.
    #[test]
    fn the_app_makes_the_sentences() {
        let ws = || Action::ConnectWorkspace(Workspace { name: "law-me7lab-1".into(), customer_id: "c".into(), subscription_id: "s".into(), resource_group: "r".into(), region: "x".into() });
        for action in [Action::IntuneConnection, ws(), Action::UnifiedRbac] {
            assert!(!script("a", &action).contains("message:"), "{action:?}");
        }
        for (action, reply, says) in [
            (Action::IntuneConnection, json!({"ok": true, "changed": false}), "Microsoft Intune connection was already on."),
            (Action::IntuneConnection, json!({"ok": true, "changed": true}), "Turned on Microsoft Intune connection."),
            (ws(), json!({"ok": true, "changed": true, "primary": false}), "Connected workspace law-me7lab-1 to the Defender portal as a secondary workspace."),
            (ws(), json!({"ok": false, "changed": true}), "Defender accepted the connection but does not list workspace law-me7lab-1 yet. Check again in a few minutes."),
            (ws(), json!({"ok": false, "status": 403, "error": "HTTP 403"}), "Defender did not make the change. Defender answered with HTTP 403."),
            (Action::IntuneConnection, json!({"ok": false, "status": 0, "error": "Failed to fetch"}), "Defender did not make the change. The page reported this error: Failed to fetch."),
            (Action::UnifiedRbac, json!({"ok": false, "activated": ["Mde"], "fields": "a, b"}), "Defender accepted the change but shows no workload as active yet. Check Workload settings in a few minutes. Microsoft Sentinel is activated per workspace in Workload settings."),
        ] {
            assert_eq!(said(&action, &answer(reply)), says);
        }
    }
}

#[cfg(test)]
mod urbac_behaviour {
    use super::{said, Action, Answer, PRELUDE, URBAC_SCRIPT};

    /// The answer the script gave, as the app says it.
    fn told(out: &str) -> String {
        let out: serde_json::Value = serde_json::from_str(out).unwrap();
        said(&Action::UnifiedRbac, &serde_json::from_value::<Answer>(out["r"].clone()).unwrap())
    }

    /// Runs the script in node against a fake portal. None when node is not installed.
    fn run(pending: &str) -> Option<String> {
        run_with(pending, "[]", "[]")
    }

    fn run_with(pending: &str, already: &str, refuse: &str) -> Option<String> {
        let why = PRELUDE.split_once("const __why = ").unwrap().1.split_once(";\n").unwrap().0;
        let harness = format!(r#"
const __why = {why};
const calls = []; const enabled = new Set({already}); const refuse = {refuse};
const __call = async (m, p, b) => {{ calls.push(m + " " + p + (b ? " " + JSON.stringify(b) : ""));
  const w = (p.match(/workload=(\w+)/) || [])[1];
  if (p.includes("/enablement/")) {{ if (refuse.includes(w)) throw Object.assign(new Error("HTTP 400"), {{ status: 400 }}); enabled.add(w); }}
  if (p.includes("tenantinfo")) return {{ workloads: ["Mde", "Mdo", "Mdi", "Mda"].map(x => ({{ workload: x, isEnabled: enabled.has(x) }})) }};
  if (m === "GET" && p.includes("importedRoleDefinitions")) return {pending}; return {{}}; }};
const setTimeout = f => f();
(async () => {{ {URBAC_SCRIPT} }})().then(r => console.log(JSON.stringify({{ r, calls }})));
"#);
        let out = std::process::Command::new("node").arg("-e").arg(harness).output().ok()?;
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    #[test]
    fn an_unrecognised_role_list_changes_nothing() {
        let Some(out) = run(r#"{ Mde: { roles: [{ id: "1", name: "Tier 1" }] } }"#) else { return };
        assert!(out.contains(r#""ok":false"#), "{out}");
        assert!(!out.contains("enablement"), "must not activate: {out}");
        assert!(told(&out).starts_with("The app left Defender for Endpoint, Defender for Office 365, Defender for Identity, Defender for Cloud Apps as it was, because"), "{}", told(&out));
    }

    #[test]
    fn every_workload_is_activated_and_one_that_is_refused_does_not_stop_the_others() {
        let Some(out) = run_with("[]", r#"["Mde"]"#, r#"["Mdi"]"#) else { return };
        assert!(!out.contains("workload=Mde"), "Endpoints was already active: {out}");
        for w in ["Mdo", "Mda"] {
            assert!(out.contains(&format!("enablement/?workload={w}")), "{w}: {out}");
        }
        assert!(out.contains(r#""ok":true"#) && out.contains(r#""active":["Mde","Mdo","Mda"]"#), "{out}");
        assert_eq!(told(&out), "Unified RBAC is active for Defender for Endpoint, Defender for Office 365, Defender for Cloud Apps. The app just turned it on for Defender for Office 365, Defender for Cloud Apps. Defender did not turn it on for Defender for Identity, usually because this tenant's license does not include it. Defender answered with HTTP 400. Microsoft Sentinel is activated per workspace in Workload settings.");
    }

    #[test]
    fn nothing_is_called_when_every_workload_is_already_active() {
        let Some(out) = run_with("[]", r#"["Mde","Mdo","Mdi","Mda"]"#, "[]") else { return };
        assert!(!out.contains("POST") && out.contains(r#""changed":false"#), "{out}");
    }

    #[test]
    fn recognised_roles_are_imported_before_activation_and_an_empty_list_just_activates() {
        let Some(out) = run(r#"{ value: [{ originalRoleId: "r1" }] }"#) else { return };
        let import = out.find("originalRoleIdsPerWorkload").expect(&out);
        assert!(import < out.find("enablement").expect(&out) && out.contains("r1"));
        let Some(out) = run("[]") else { return };
        assert!(out.contains("enablement") && !out.contains("originalRoleIdsPerWorkload"), "{out}");
    }
}

#[cfg(test)]
#[test]
#[ignore = "writes the scripts to ME7_SCRIPT_DIR for a manual check in a signed-in page"]
fn dump_scripts() {
    let dir = std::env::var("ME7_SCRIPT_DIR").unwrap();
    let ws = Workspace { name: "law-e7lab-abc123".into(), customer_id: "00000000-0000-0000-0000-000000000001".into(), subscription_id: "00000000-0000-0000-0000-000000000002".into(), resource_group: "rg-e7lab-abc123".into(), region: "eastus2".into() };
    std::fs::write(format!("{dir}/intune.js"), script("t1", &Action::IntuneConnection)).unwrap();
    std::fs::write(format!("{dir}/connect.js"), script("t2", &Action::ConnectWorkspace(ws))).unwrap();
}
