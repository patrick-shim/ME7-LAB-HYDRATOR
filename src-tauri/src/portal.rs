//! Defender portal actions that Microsoft exposes only to the portal itself.
//!
//! The app opens its own window on security.microsoft.com, unseen. It shows
//! itself only while Microsoft asks for a sign-in, which is kept for the lab
//! (`portal_sign_in`). The app then runs a fixed script in that page, which calls the portal's own endpoints with the
//! portal's session, exactly as the portal's buttons do. The script reports
//! back through the page's title, so the remote page is never given access to
//! the app's commands. Tokens and cookies never leave the page.
//!
//! These endpoints are undocumented and can change; every action is verified
//! afterwards through a supported API, and the guided steps stay as fallback.

use crate::engine::exposure_graph::Held;
use crate::{engine, portal_sign_in};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

const WINDOW: &str = "defender-portal";
const ORIGIN: &str = "https://security.microsoft.com";
const RESULT_PREFIX: &str = "ME7RESULT:";
/// `ME7STAGE:<script>:<stage>`: how far a script is.
const STAGE_PREFIX: &str = "ME7STAGE:";
/// How the readiness probe's answer starts.
const READY_PREFIX: &str = "ME7READY-";
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(300);
/// How long the app asks again when the signed-in portal does not name its tenant.
const TENANT_TIMEOUT: Duration = Duration::from_secs(45);
const ACTION_TIMEOUT: Duration = Duration::from_secs(300);
/// A kept sign-in passes Microsoft's sign-in pages by itself within this time:
/// only one that takes longer needs you, and the window shows.
const PASSES_BY: Duration = Duration::from_secs(4);
/// A portal that does not answer for this long may be asking something itself.
const SHOW_PORTAL: Duration = Duration::from_secs(40);

/// Everything the workspace connect needs, read from Azure beforehand.
#[derive(Clone, Debug)]
pub struct Workspace {
    pub name: String,
    pub customer_id: String,
    pub subscription_id: String,
    pub resource_group: String,
    pub region: String,
}

/// The Defender EASM workspace to connect to Exposure Management.
#[derive(Clone, Debug)]
pub struct EasmWorkspace {
    /// As the portal names it (`exposure_graph::Connection::id`).
    pub id: String,
    pub name: String,
    /// The workspace that may be replaced: connected before, and gone from Azure since.
    pub replace: Option<String>,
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
    /// Defender > Exposure management > Initiatives > External Attack Surface
    /// Protection > Connect data source. The tenant has one such connection:
    /// another workspace is never replaced unasked.
    ConnectEasm(EasmWorkspace),
}

/// How an action went, said in sentences the window can translate.
#[derive(Debug)]
pub struct Outcome {
    pub ok: bool,
    /// Defender took a change, shown yet or not.
    pub changed: bool,
    pub message: String,
    /// Unified RBAC: the workloads the portal shows as active afterwards (Mde, Mdo, Mdi, Mda).
    pub active: Vec<String>,
    /// Unified RBAC: the names of the fields Defender answered with, when it
    /// shows nothing as active. For the log, so a changed answer is visible.
    pub fields: String,
    /// ConnectEasm: the id of the other workspace that is connected.
    pub other: String,
    /// ConnectEasm: Defender does not let a removed lab's workspace be changed yet, by hand neither.
    pub held: Option<Held>,
    /// What Defender wrote with a refusal. For the log: its form is Microsoft's.
    pub detail: String,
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
    other: String,
    /// ConnectEasm: when the other workspace was connected, and when Defender
    /// lets it be changed (ms since 1970).
    since: i64,
    opens: i64,
    /// The script stopped: Defender's HTTP status, or the page's own error.
    status: u16,
    error: String,
    /// What Defender wrote with a refusal.
    detail: String,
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

/// The removed lab's workspace Defender does not let go yet: its name from the id the app asked to replace.
fn held(action: &Action, answer: &Answer) -> Option<Held> {
    let Action::ConnectEasm(EasmWorkspace { replace: Some(old), .. }) = action else { return None };
    (answer.opens > 0).then(|| Held { name: old.split('/').nth(2).unwrap_or_default().to_owned(), since: answer.since, opens: answer.opens })
}

/// The script's answer in whole sentences.
fn said(action: &Action, answer: &Answer) -> String {
    if let Some(held) = held(action, answer) {
        return held.text(chrono::Utc::now().timestamp_millis());
    }
    if let (Action::ConnectEasm(easm), 404) = (action, answer.status) {
        return format!("Defender does not find workspace {} in Azure yet, so it changed nothing. Try again in a few minutes.", easm.name);
    }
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
        Action::ConnectEasm(easm) => {
            let name = &easm.name;
            match (answer.ok, answer.changed) {
                (true, false) => format!("Workspace {name} was already connected to Exposure Management."),
                (true, true) => format!("Connected workspace {name} to Exposure Management. The first data can take up to 32 hours."),
                (false, true) => format!("Exposure Management accepted the connection but does not show workspace {name} yet. Check again in a few minutes."),
                (false, false) if !answer.other.is_empty() => "Exposure Management is connected to another Defender EASM workspace, so the app changed nothing. If nobody needs that one, connect the lab's yourself in the portal with Switch data source.".into(),
                (false, false) => "The app could not read which workspace Exposure Management is connected to, so it changed nothing.".into(),
            }
        }
    }
}

/// Reads the signed-in portal's own tenant id, each from the one place that
/// names it: the sign-in of the portal's tenant context, and the top level of
/// the unified RBAC tenant info and of Exposure Management's tenant record
/// (never any other nested id, which may name another tenant). Two different
/// ids: no answer. Once the portal accepts calls, sets the title to
/// `<probe>:<tenant id>|<facts>`: the id is empty when nothing named it, the
/// facts are each answer's status and field names, never values.
fn readiness_probe(probe: &str) -> String {
    READINESS.replace("PROBE", &format!("{probe:?}"))
}

const READINESS: &str = r#"(async()=>{try{
const h={'X-XSRF-TOKEN':decodeURIComponent((document.cookie.match(/(?:^|; )XSRF-TOKEN=([^;]+)/)||[])[1]||''),'Accept':'application/json'};
const r=await fetch('/apiproxy/mtp/responseApiPortal/onboarding/intune/status',{credentials:'include',headers:h});if(!r.ok)return;
const guid=/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;const ids=new Set();const facts=[];
const plain=v=>v!==null&&typeof v==='object'&&!Array.isArray(v);
const find=v=>{if(plain(v))for(const[k,x]of Object.entries(v))if(/^(tenantid|tid|aadtenantid)$/i.test(k)&&typeof x==='string'&&guid.test(x))ids.add(x.toLowerCase());};
const signIn=v=>plain(v)?Object.entries(v).filter(([k])=>/^authinfo$/i.test(k)).map(([,x])=>x)[0]:null;
await Promise.all([['TenantContext','/apiproxy/mtp/sccManagement/mgmt/TenantContext?realTime=true'],['tenantinfo','/apiproxy/mtp/urbacConfiguration/gw/unifiedrbac/configuration/tenantinfo/?api-version=1.0'],['tenants','/apiproxy/mtp/posture/oversight/tenants?warmCache=true&refreshCache=true']].map(async([name,path])=>{
try{const x=await fetch(path,{credentials:'include',headers:h,signal:AbortSignal.timeout(15000)});let seen='';if(x.ok){const v=await x.json();find(v);if(name==='TenantContext')find(signIn(v));seen=' '+(plain(v)?Object.keys(v).slice(0,10).join(','):typeof v);}facts.push(name+' '+x.status+seen);}catch(_){facts.push(name+' no answer');}}));
facts.sort();document.title=PROBE+':'+(ids.size===1?[...ids][0]:'')+'|'+(ids.size>1?'different tenants; ':'')+facts.join('; ').slice(0,600);}catch(_){}})();"#;

/// What the portal's page says while the app works in it: after the sign-in it
/// looks like any Defender page, and closing it stops the app. Raw strings: not
/// texts the app's own window lists.
fn leave_open(lang: Option<&str>) -> &'static str {
    match lang {
        Some("ko") => r"Microsoft ME7 Lab Hydrator가 이 창에서 작업하고 있습니다. 창을 닫지 말고 그대로 두세요. 끝나면 앱이 창을 닫습니다.",
        Some("ja") => r"Microsoft ME7 Lab Hydrator がこのウィンドウで作業しています。閉じずにそのままお待ちください。終わるとアプリがウィンドウを閉じます。",
        _ => r"Microsoft ME7 Lab Hydrator is working in this window. Leave it open: the app closes it when it is done.",
    }
}

/// Puts `text` across the bottom of the page, once. Clicks go through it.
fn banner(text: &str) -> String {
    format!(
        r##"(()=>{{try{{if(document.getElementById('me7-working'))return;const b=document.createElement('div');b.id='me7-working';b.setAttribute('role','status');b.textContent={text:?};
Object.assign(b.style,{{position:'fixed',left:'0',right:'0',bottom:'0',zIndex:'2147483647',padding:'14px 20px',background:'#1f3a8a',color:'#ffffff',font:'600 15px "Segoe UI",sans-serif',textAlign:'center',pointerEvents:'none'}});
document.documentElement.appendChild(b);}}catch(_){{}}}})();"##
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
  if (r.status >= 400) throw Object.assign(new Error("HTTP " + r.status), { status: r.status, detail: text });
  return data;
};
// Why a call failed, as facts: the app makes the sentences.
const __why = e => ({ status: Number(e && e.status) || 0, error: String(e && e.message || e).slice(0, 300), detail: String(e && e.detail || "").replace(/\s+/g, " ").trim().slice(0, 500) });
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
  __stage("verify");
  let info = before;
  for (let i = 0; i < 12 && activated.some(c => !enabledFor(info, c.toLowerCase())); i++) {
    await new Promise(r => setTimeout(r, 5000));
    info = await read();
  }
  const active = WORKLOADS.filter(c => enabledFor(info, c.toLowerCase()));
  return { ok: active.length > 0, changed: activated.length > 0, active, activated, unread, refused, fields: active.length ? "" : keys(info) };
"#;

/// Defender EASM in Exposure Management, as the portal's Connect does it (seen
/// in the portal's own requests, 2026-12-28). `easm` holds the lab's workspace.
/// An answer that does not name this tenant is not understood: nothing is changed then.
/// The first connection is a POST; over another workspace it is a PUT, which the
/// portal offers 24 hours after the last connection (2 where its flags for the
/// second version are off; read in the portal's own code, 2026-12-29).
const EASM_SCRIPT: &str = r#"
  const BASE = "/apiproxy/mtp/posture/oversight";
  const same = (a, b) => String(a || "").toLowerCase() === String(b || "").toLowerCase();
  const read = () => __call("GET", BASE + "/tenants?warmCache=true&refreshCache=true");
  const connected = answer => String((answer.easmData && answer.easmData.vendorId) || "");
  const before = await read();
  if (!before || typeof before !== "object" || !same(before.tenantId, easm.tenant)) return { ok: false, changed: false, fields: Object.keys(Object(before)).slice(0, 12).join(", ") };
  const now = connected(before);
  if (same(now, easm.id)) return { ok: true, changed: false };
  if (now && !same(now, easm.replace)) return { ok: false, changed: false, other: now.slice(0, 300) };
  if (now) {
    const flags = before.featureFlags || {};
    const hours = flags.showEasmV2 === false && flags.showEasmV2New === false ? 2 : 24;
    const opens = Date.parse(before.easmData.onboardingDate) + hours * 3600000;
    if (opens > Date.now()) return { ok: false, changed: false, since: opens - hours * 3600000, opens };
  }
  await __call(now ? "PUT" : "POST", BASE + "/easm/resourceId", { vendorId: easm.id, vendorName: easm.name, onboardingDate: new Date().toISOString(), isPremium: true });
  __stage("verify");
  for (let i = 0; i < 12; i++) {
    if (same(connected((await read()) || {}), easm.id)) return { ok: true, changed: true };
    await new Promise(r => setTimeout(r, 5000));
  }
  return { ok: false, changed: true };
"#;

/// `tenant`: the lab's tenant id, for a script that reads the tenant's own record.
pub fn script(id: &str, tenant: &str, action: &Action) -> String {
    let body = match action {
        Action::ConnectEasm(easm) => {
            let params = json!({ "id": easm.id, "name": easm.name, "replace": easm.replace, "tenant": tenant });
            format!("\n  const easm = {params};{EASM_SCRIPT}")
        }
        Action::IntuneConnection => r#"
  const status = async () => (await __call("GET", "/apiproxy/mtp/responseApiPortal/onboarding/intune/status")) === 1;
  if (await status()) return { ok: true, changed: false };
  await __call("POST", "/apiproxy/mtp/responseApiPortal/onboarding/intune/provision", {});
  __stage("verify");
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
  __stage("verify");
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
        "(async () => {{ {PRELUDE}\n const __stage = s => {{ document.title = '{STAGE_PREFIX}{id}:' + s; }};\n try {{ const out = await (async () => {{ {body} }})(); __reply({id:?}, out); }} catch (e) {{ __reply({id:?}, Object.assign({{ ok: false }}, __why(e))); }} }})();",
    )
}

/// The last answer a script gave through the page's title.
static ANSWER: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
/// The last stage a script said it is at.
static STAGE: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// Keeps a page title that is a script's answer; the portal's own are none.
fn hear(title: String) {
    if title.starts_with(STAGE_PREFIX) {
        *STAGE.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = title;
    } else if title.starts_with(READY_PREFIX) || title.starts_with(RESULT_PREFIX) {
        *ANSWER.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = title;
    }
}

/// What the script with this marker answered, once it has.
fn answer_to(marker: &str) -> Option<String> {
    ANSWER.lock().unwrap_or_else(std::sync::PoisonError::into_inner).strip_prefix(marker).map(str::to_owned)
}

/// The lab whose sign-in the open Defender window has.
static WINDOW_LAB: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// The end of every message about an action whose result never arrived. What
/// to do next depends on the step's buttons, so the caller adds that.
pub const UNSURE: &str = "so the app does not know whether the change was made.";

/// Close the Defender window (sign-out, removed setup, another lab). The
/// lab's kept sign-in stays: [`forget`] removes it.
pub fn close(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window(WINDOW) {
        let _ = window.destroy();
    }
    WINDOW_LAB.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
}

/// Closes the window and removes the lab's kept sign-in, in the background
/// while the browser still holds its files.
pub fn forget(app: &tauri::AppHandle, lab_id: &str) -> Result<(), String> {
    if *WINDOW_LAB.lock().unwrap_or_else(std::sync::PoisonError::into_inner) == lab_id {
        close(app);
    }
    let marked = portal_sign_in::forget(lab_id);
    let app = app.clone();
    tauri::async_runtime::spawn(async move { portal_sign_in::sweep(&app).await });
    marked
}

/// How far an action is, for the card in the app's window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Stage {
    SignIn,
    Tenant,
    Change,
    Verify,
}

/// Whom an action is for, and who hears about it.
pub struct Run<'a> {
    pub lab_id: &'a str,
    /// The lab's tenant id (a GUID): the action runs only after the portal
    /// itself reports that same tenant.
    pub tenant: &'a str,
    /// The account the app is signed in with, offered on Microsoft's sign-in page.
    pub account: &'a str,
    pub log: &'a (dyn Fn(&str) + Sync),
    /// The stage, and whether the window shows because it needs you.
    pub tell: &'a (dyn Fn(Stage, bool) + Sync),
}

/// The sign-in page with the lab's account filled in: Microsoft's own
/// `login_hint`. None for any other page, and for one that has it.
fn with_account(url: &tauri::Url, account: &str) -> Option<tauri::Url> {
    let asks = url.scheme() == "https" && url.host_str() == Some("login.microsoftonline.com") && url.path().ends_with("/authorize") && !url.query_pairs().any(|(key, _)| key == "login_hint");
    if !asks || !account.contains('@') {
        return None;
    }
    let mut filled = url.clone();
    filled.query_pairs_mut().append_pair("login_hint", account);
    Some(filled)
}

/// The window's title, seen while you sign in.
fn title(lang: Option<&str>) -> &'static str {
    match lang {
        Some("ko") => r"로그인하세요. 끝나면 이 창은 저절로 사라집니다 (Microsoft ME7 Lab Hydrator)",
        Some("ja") => r"サインインしてください。終わるとこのウィンドウは自動で消えます (Microsoft ME7 Lab Hydrator)",
        _ => r"Sign in. This window goes away by itself (Microsoft ME7 Lab Hydrator)",
    }
}

fn open(app: &tauri::AppHandle, run: &Run<'_>) -> Result<tauri::WebviewWindow, String> {
    *WINDOW_LAB.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = run.lab_id.to_owned();
    let url = format!("{ORIGIN}/homepage?tid={}", urlencoding(run.tenant));
    let (handle, account) = (app.clone(), run.account.to_owned());
    // Once: a page that drops the account again is left as it is.
    let offered = std::sync::atomic::AtomicBool::new(false);
    let window = WebviewWindowBuilder::new(app, WINDOW, WebviewUrl::External(url.parse().map_err(|_| "Bad portal address.")?))
        .title(title(crate::window_language().as_deref()))
        .inner_size(SIGN_IN_SIZE.0, SIGN_IN_SIZE.1)
        .center()
        .visible(false)
        // A page in a window nobody sees goes on working (macOS).
        .background_throttling(tauri::utils::config::BackgroundThrottlingPolicy::Disabled)
        .on_navigation(move |url| {
            let Some(filled) = with_account(url, &account).filter(|_| !offered.swap(true, std::sync::atomic::Ordering::SeqCst)) else { return true };
            let app = handle.clone();
            // Not from inside the browser's own question about this page.
            tauri::async_runtime::spawn(async move {
                if let Some(window) = app.get_webview_window(WINDOW) {
                    let _ = window.navigate(filled);
                }
            });
            false
        })
        // The page answers in its title. The window keeps its own title, so
        // the answer is taken from the page here.
        .on_document_title_changed(|_, title| hear(title));
    portal_sign_in::sign_in_with(window, portal_sign_in::folder(run.lab_id).as_deref())
        .build()
        .map_err(|e| format!("Could not open the Defender window: {e}"))
}

const SIGN_IN_SIZE: (f64, f64) = (560.0, 720.0);

fn show(window: &tauri::WebviewWindow, size: (f64, f64)) {
    if !window.is_visible().unwrap_or(false) {
        let _ = window.set_size(tauri::LogicalSize::new(size.0, size.1));
        let _ = window.center();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// Out of sight, and the app's own window in front: what goes on is said there.
fn hide(app: &tauri::AppHandle, window: &tauri::WebviewWindow) {
    if window.is_visible().unwrap_or(true) {
        let _ = window.hide();
        if let Some(main) = app.get_webview_window("main") {
            let _ = main.set_focus();
        }
    }
}

/// Run one action in the app's Defender window, signing in first if needed.
pub async fn run(app: &tauri::AppHandle, run: &Run<'_>, action: Action) -> Result<Outcome, String> {
    let (lab_id, tenant) = (run.lab_id, run.tenant);
    let now = tokio::time::Instant::now;
    // Never act in a window signed in for another lab.
    if *WINDOW_LAB.lock().unwrap_or_else(std::sync::PoisonError::into_inner) != lab_id {
        close(app);
    }
    (run.tell)(Stage::SignIn, false);
    let window = match app.get_webview_window(WINDOW) {
        Some(window) => window,
        None => {
            portal_sign_in::sweep(app).await;
            open(app, run)?
        }
    };

    // Wait until the portal itself is loaded (not the Microsoft sign-in page).
    let mut deadline = now() + SIGN_IN_TIMEOUT;
    // One marker for every round, so a slow portal's late answer still counts.
    let probe = format!("{READY_PREFIX}{}", uuid::Uuid::new_v4().simple());
    let working = banner(leave_open(crate::window_language().as_deref()));
    let (mut signing_in, mut on_portal_since): (Option<tokio::time::Instant>, Option<tokio::time::Instant>) = (None, None);
    let mut unnamed: Option<tokio::time::Instant> = None;
    let signed_in_to;
    loop {
        if app.get_webview_window(WINDOW).is_none() {
            return Err("You closed the sign-in window, so the app changed nothing. Choose Do it for me to try again, or do the step by hand.".into());
        }
        if engine::stop::requested(lab_id) {
            close(app);
            return Err("Stopped at your request. The app changed nothing in Defender.".into());
        }
        if now() > deadline {
            close(app);
            return Err("Nobody signed in within 5 minutes, so the app closed the window and changed nothing. Choose Do it for me to try again.".into());
        }
        let on_portal = window.url().ok().is_some_and(|u| u.origin().ascii_serialization() == ORIGIN && !u.path().starts_with("/login"));
        if on_portal {
            signing_in = None;
            let since = *on_portal_since.get_or_insert_with(now);
            if since.elapsed() < SHOW_PORTAL {
                hide(app, &window);
                (run.tell)(Stage::Tenant, false);
            } else {
                show(&window, (1100.0, 780.0));
                (run.tell)(Stage::Tenant, true);
            }
            let _ = window.eval(&working);
            let _ = window.eval(readiness_probe(&probe));
            tokio::time::sleep(Duration::from_secs(3)).await;
            if let Some(answer) = answer_to(&format!("{probe}:")) {
                let (seen, facts) = answer.split_once('|').unwrap_or((&answer, ""));
                let since = *unnamed.get_or_insert_with(now);
                if !seen.is_empty() || since.elapsed() >= TENANT_TIMEOUT {
                    if seen.is_empty() {
                        // Names only, never values: they show when Microsoft changed an answer.
                        (run.log)(&format!(r"defender tenant answers: {facts}"));
                    }
                    signed_in_to = seen.to_owned();
                    break;
                }
            }
        } else {
            on_portal_since = None;
            if signing_in.get_or_insert_with(now).elapsed() >= PASSES_BY && !window.is_visible().unwrap_or(false) {
                show(&window, SIGN_IN_SIZE);
                (run.tell)(Stage::SignIn, true);
                deadline = now() + SIGN_IN_TIMEOUT;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }
    hide(app, &window);

    if !same_tenant(&signed_in_to, tenant) {
        if signed_in_to.is_empty() {
            return Err(format!("The Defender window could not confirm which tenant it is signed in to, so the app changed nothing. The lab is in tenant {tenant}; do this step by hand."));
        }
        // An account of another tenant: the next try asks for one again.
        let _ = forget(app, lab_id);
        return Err(format!("The Defender window is signed in to tenant {signed_in_to}, but the lab is in tenant {tenant}. The app changed nothing and forgot that sign-in; choose Do it for me again and sign in with an account of the lab's tenant."));
    }
    (run.tell)(Stage::Change, false);
    let id = uuid::Uuid::new_v4().simple().to_string();
    window.eval(script(&id, tenant, &action)).map_err(|e| format!("Could not run the portal action: {e}"))?;
    let marker = format!("{RESULT_PREFIX}{id}:");
    let deadline = now() + ACTION_TIMEOUT;
    let mut verifying = false;
    loop {
        if let Some(raw) = answer_to(&marker) {
            let answer: Answer = serde_json::from_str(&raw).map_err(|_| "The portal returned an unreadable answer.".to_string())?;
            if answer.ok {
                (run.tell)(Stage::Verify, false);
            }
            let held = held(&action, &answer);
            return Ok(Outcome { ok: answer.ok, changed: answer.changed, message: said(&action, &answer), active: answer.active, fields: answer.fields, other: answer.other, held, detail: answer.detail, tenant: signed_in_to });
        }
        if !verifying && *STAGE.lock().unwrap_or_else(std::sync::PoisonError::into_inner) == format!("{STAGE_PREFIX}{id}:verify") {
            verifying = true;
            (run.tell)(Stage::Verify, false);
        }
        if engine::stop::requested(lab_id) {
            // With its window the script ends, wherever it is.
            close(app);
            return Err(format!("You stopped it before Defender answered, {UNSURE}"));
        }
        if app.get_webview_window(WINDOW).is_none() {
            return Err(format!("The Defender window was closed before it reported back, {UNSURE}"));
        }
        if now() > deadline {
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

    #[test]
    fn only_microsofts_sign_in_page_gets_the_account_and_only_once() {
        let url = |text: &str| tauri::Url::parse(text).unwrap();
        let filled = with_account(&url("https://login.microsoftonline.com/common/oauth2/v2.0/authorize?client_id=x&state=a%2Bb"), "admin@contoso.onmicrosoft.com").unwrap();
        assert_eq!(filled.as_str(), "https://login.microsoftonline.com/common/oauth2/v2.0/authorize?client_id=x&state=a%2Bb&login_hint=admin%40contoso.onmicrosoft.com");
        assert_eq!(with_account(&filled, "admin@contoso.onmicrosoft.com"), None);
        for other in ["https://security.microsoft.com/authorize", "http://login.microsoftonline.com/common/authorize", "https://login.microsoftonline.com.contoso.com/authorize", "https://login.microsoftonline.com/common/login"] {
            assert_eq!(with_account(&url(other), "admin@contoso.onmicrosoft.com"), None, "{other}");
        }
        assert_eq!(with_account(&url("https://login.microsoftonline.com/common/authorize"), ""), None);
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
        let easm = EasmWorkspace { id: "s/r/law\"x/eastus".into(), name: "law\"x".into(), replace: None };
        for action in [Action::IntuneConnection, Action::ConnectWorkspace(ws), Action::UnifiedRbac, Action::ConnectEasm(easm)] {
            let s = script("abc", "t1", &action);
            assert!(s.contains("__reply(\"abc\""));
            // Values are JSON-encoded, so a name cannot break out of the script.
            assert!(!s.contains("law\"x\""));
            // The session never leaves the page: only same-origin relative paths.
            assert!(!s.contains("https://"));
        }
    }

    #[test]
    fn unified_rbac_imports_existing_roles_before_it_activates_and_turns_nothing_off() {
        let s = script("id", "t1", &Action::UnifiedRbac);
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
        let s = script("id", "t1", &Action::ConnectWorkspace(Workspace { name: "w".into(), customer_id: "c".into(), subscription_id: "s".into(), resource_group: "r".into(), region: "x".into() }));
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
        let easm = || Action::ConnectEasm(EasmWorkspace { id: "s/r/easmme7lab1/eastus".into(), name: "easmme7lab1".into(), replace: None });
        for action in [Action::IntuneConnection, ws(), Action::UnifiedRbac, easm()] {
            assert!(!script("a", "t1", &action).contains("message:"), "{action:?}");
        }
        for (action, reply, says) in [
            (Action::IntuneConnection, json!({"ok": true, "changed": false}), "Microsoft Intune connection was already on."),
            (Action::IntuneConnection, json!({"ok": true, "changed": true}), "Turned on Microsoft Intune connection."),
            (ws(), json!({"ok": true, "changed": true, "primary": false}), "Connected workspace law-me7lab-1 to the Defender portal as a secondary workspace."),
            (ws(), json!({"ok": false, "changed": true}), "Defender accepted the connection but does not list workspace law-me7lab-1 yet. Check again in a few minutes."),
            (ws(), json!({"ok": false, "status": 403, "error": "HTTP 403"}), "Defender did not make the change. Defender answered with HTTP 403."),
            (Action::IntuneConnection, json!({"ok": false, "status": 0, "error": "Failed to fetch"}), "Defender did not make the change. The page reported this error: Failed to fetch."),
            (Action::UnifiedRbac, json!({"ok": false, "activated": ["Mde"], "fields": "a, b"}), "Defender accepted the change but shows no workload as active yet. Check Workload settings in a few minutes. Microsoft Sentinel is activated per workspace in Workload settings."),
            (easm(), json!({"ok": true, "changed": false}), "Workspace easmme7lab1 was already connected to Exposure Management."),
            (easm(), json!({"ok": false, "changed": true}), "Exposure Management accepted the connection but does not show workspace easmme7lab1 yet. Check again in a few minutes."),
            (easm(), json!({"ok": false, "changed": false, "fields": "a"}), "The app could not read which workspace Exposure Management is connected to, so it changed nothing."),
            (easm(), json!({"ok": false, "status": 404, "error": "HTTP 404"}), "Defender does not find workspace easmme7lab1 in Azure yet, so it changed nothing. Try again in a few minutes."),
            (easm(), json!({"ok": false, "status": 409, "error": "HTTP 409", "detail": "{}"}), "Defender did not make the change. Defender answered with HTTP 409."),
        ] {
            assert_eq!(said(&action, &answer(reply)), says);
        }
        // A removed lab's workspace that Defender keeps for now: which one, and from when.
        let replacing = Action::ConnectEasm(EasmWorkspace { id: "s/r/easmme7lab1/eastus".into(), name: "easmme7lab1".into(), replace: Some("s/old/easmme7lab0/eastus".into()) });
        let early = answer(json!({"ok": false, "changed": false, "since": 4_000_000_000_024_i64, "opens": 4_000_086_400_024_i64}));
        assert_eq!(held(&replacing, &early), Some(Held { name: "easmme7lab0".into(), since: 4_000_000_000_024, opens: 4_000_086_400_024 }));
        assert!(said(&replacing, &early).starts_with("Exposure Management is still connected to easmme7lab0, "));
        assert_eq!(held(&replacing, &answer(json!({"ok": true, "changed": true}))), None);
    }
}

#[cfg(test)]
mod tenant_named_by_the_portal {
    use super::readiness_probe;

    const LAB: &str = "11111111-1111-4111-8111-111111111111";
    const OTHER: &str = "22222222-2222-4222-8222-222222222222";

    /// The title the probe sets when the portal gives these answers (null: refused).
    fn title(context: &str, info: &str, tenants: &str) -> Option<String> {
        let harness = format!(
            r#"const document = {{ cookie: "", title: "" }};
const answer = v => ({{ ok: v !== null, status: v === null ? 403 : 200, json: async () => v }});
const fetch = async p => p.includes("intune/status") ? answer(1) : p.includes("TenantContext") ? answer({context}) : p.includes("tenantinfo") ? answer({info}) : answer({tenants});
{} setTimeout(() => {{ console.log(document.title); process.exit(0); }}, 200);"#,
            readiness_probe("P")
        );
        let out = std::process::Command::new("node").arg("-e").arg(harness).output().ok()?;
        Some(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    }

    #[test]
    fn it_is_read_from_the_sign_in_and_the_tenants_own_records_only() {
        let context = format!(r#"{{ OrgId: "x", AuthInfo: {{ TenantId: "{LAB}", UserName: "someone" }} }}"#);
        let Some(seen) = title(&context, "{ workloads: [] }", "null") else { return };
        // Field names and statuses beside the id, no values.
        assert_eq!(seen, format!("P:{LAB}|TenantContext 200 OrgId,AuthInfo; tenantinfo 200 workloads; tenants 403"));
        let tenants = format!(r#"{{ orgId: "x", tenantId: "{LAB}" }}"#);
        assert!(title("null", "null", &tenants).unwrap().starts_with(&format!("P:{LAB}|")));
        // Another tenant named elsewhere in the answer does not count.
        let nested = format!(r#"{{ partner: {{ tenantId: "{OTHER}" }} }}"#);
        assert!(title(&nested, "null", "null").unwrap().starts_with("P:|"));
        // Two different tenants: none.
        let other = format!(r#"{{ tenantId: "{OTHER}" }}"#);
        assert!(title(&context, "null", &other).unwrap().starts_with("P:|different tenants; "));
    }
}

#[cfg(test)]
mod working_banner {
    use super::{banner, leave_open};

    /// Added once, however often the app looks at the page, in the window's language.
    #[test]
    fn the_page_says_once_to_leave_the_window_open() {
        let texts: std::collections::HashSet<_> = [None, Some("ko"), Some("ja")].into_iter().map(leave_open).collect();
        assert_eq!(texts.len(), 3);
        for text in texts {
            let twice = banner(text).repeat(2);
            let harness = format!("const added = []; const document = {{ getElementById: id => added.find(b => b.id === id) || null, createElement: () => ({{ style: {{}}, setAttribute() {{}} }}), documentElement: {{ appendChild: b => added.push(b) }} }}; {twice} console.log(added.map(b => b.textContent).join('|'));");
            let Ok(out) = std::process::Command::new("node").arg("-e").arg(harness).output() else { return };
            assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), text);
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
const setTimeout = f => f(); const __stage = () => {{}};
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
mod easm_behaviour {
    use super::EASM_SCRIPT;

    /// Runs the script in node against a fake portal: what the tenant's record
    /// holds, and which workspace may be replaced. None when node is not installed.
    fn run(record: &str, replace: &str) -> Option<String> {
        let harness = format!(
            r#"
const easm = {{ id: "s/rg/mine/eastus", name: "mine", replace: {replace}, tenant: "t1" }};
let record = {record}; const calls = [];
const __call = async (m, p, b) => {{ calls.push(m + " " + p); if (m !== "GET") record = {{ tenantId: "t1", easmData: b }}; return record; }};
const setTimeout = f => f(); const __stage = () => {{}};
(async () => {{ {EASM_SCRIPT} }})().then(r => console.log(JSON.stringify({{ r, calls, record }})));
"#
        );
        let out = std::process::Command::new("node").arg("-e").arg(harness).output().ok()?;
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    #[test]
    fn the_labs_workspace_is_connected_once_and_no_other_is_replaced_unasked() {
        let Some(out) = run(r#"{ tenantId: "T1", easmData: null }"#, "null") else { return };
        assert!(out.contains(r#""ok":true,"changed":true"#) && out.contains(r#"POST /apiproxy/mtp/posture/oversight/easm/resourceId"#), "{out}");
        assert!(out.contains(r#""vendorId":"s/rg/mine/eastus","vendorName":"mine","onboardingDate":"#), "{out}");
        let already = run(r#"{ tenantId: "t1", easmData: { vendorId: "S/RG/mine/eastus" } }"#, "null").unwrap();
        assert!(already.contains(r#""ok":true,"changed":false"#) && !already.contains("POST"), "{already}");
        let other = r#"{ tenantId: "t1", easmData: { vendorId: "s/rg/other/eastus" } }"#;
        let kept = run(other, "null").unwrap();
        assert!(kept.contains(r#""other":"s/rg/other/eastus""#) && !kept.contains("POST"), "{kept}");
        let replaced = run(other, r#""s/rg/other/eastus""#).unwrap();
        assert!(replaced.contains(r#""ok":true,"changed":true"#) && replaced.contains("PUT /apiproxy/mtp/posture/oversight/easm/resourceId") && !replaced.contains("POST"), "{replaced}");
    }

    /// As the portal does: a workspace connected a short while ago stays.
    #[test]
    fn a_workspace_connected_today_is_not_replaced_yet() {
        let hours_ago = |hours: i64, flags: &str| {
            let at = (chrono::Utc::now() - chrono::Duration::hours(hours)).format("%Y-%m-%dT%H:%M:%S.0238249Z");
            format!(r#"{{ tenantId: "t1", featureFlags: {flags}, easmData: {{ vendorId: "s/rg/other/eastus", onboardingDate: "{at}" }} }}"#)
        };
        for (hours, flags, changes) in [(23, "{ showEasmV2: true, showEasmV2New: false }", false), (25, "{ showEasmV2: true, showEasmV2New: false }", true), (3, "{ showEasmV2: false, showEasmV2New: false }", true), (3, "null", false)] {
            let Some(out) = run(&hours_ago(hours, flags), r#""s/rg/other/eastus""#) else { return };
            assert_eq!(out.contains("PUT"), changes, "{hours} {flags}: {out}");
            assert_eq!(out.contains(r#""opens":"#), !changes, "{hours} {flags}: {out}");
        }
    }

    #[test]
    fn an_answer_about_no_or_another_tenant_changes_nothing() {
        for record in ["null", "\"sign in\"", "{ value: [] }", r#"{ tenantId: "t2", easmData: null }"#] {
            let Some(out) = run(record, "null") else { return };
            assert!(out.contains(r#""ok":false,"changed":false"#) && !out.contains("POST"), "{record}: {out}");
        }
    }
}

#[cfg(test)]
#[test]
#[ignore = "writes the scripts to ME7_SCRIPT_DIR for a manual check in a signed-in page"]
fn dump_scripts() {
    let dir = std::env::var("ME7_SCRIPT_DIR").unwrap();
    let ws = Workspace { name: "law-e7lab-abc123".into(), customer_id: "00000000-0000-0000-0000-000000000001".into(), subscription_id: "00000000-0000-0000-0000-000000000002".into(), resource_group: "rg-e7lab-abc123".into(), region: "eastus2".into() };
    std::fs::write(format!("{dir}/intune.js"), script("t1", "tenant-1", &Action::IntuneConnection)).unwrap();
    std::fs::write(format!("{dir}/connect.js"), script("t2", "tenant-1", &Action::ConnectWorkspace(ws))).unwrap();
}
