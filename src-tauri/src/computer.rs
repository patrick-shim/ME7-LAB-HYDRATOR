//! The computer check: what this computer needs before the app can set up a
//! tenant (PowerShell 7, the Microsoft PowerShell modules, a way through to
//! Microsoft and GitHub), checked one item at a time and, when asked, put
//! right with retries. The window shows it on first start and from the
//! sidebar; `cli prereqs` runs the same check.
//!
//! On Windows installer/prereqs.ps1 does the installing (Windows PowerShell can
//! run it before PowerShell 7 exists). On a Mac the script needs PowerShell 7
//! to run at all, so the app installs PowerShell 7 itself from Microsoft's
//! signed and notarized .pkg, with the macOS password prompt.

use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

/// Tries per item before it is shown as failed with a Try again button.
pub const TRIES: u32 = 3;

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Checking,
    Installing,
    Verifying,
    Ready,
    /// Not there; "Fix everything" adds it.
    Missing,
    Failed,
    Skipped,
}

impl State {
    /// Still being worked on: a row must not stay like this once a check ended.
    fn under_way(self) -> bool {
        matches!(self, Self::Checking | Self::Installing | Self::Verifying)
    }

    fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "checking" => Self::Checking,
            "installing" => Self::Installing,
            "verifying" => Self::Verifying,
            "ready" => Self::Ready,
            "missing" => Self::Missing,
            "failed" => Self::Failed,
            "skipped" => Self::Skipped,
            _ => return None,
        })
    }
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: String,
    pub label: String,
    pub state: State,
    pub detail: String,
    pub attempt: u32,
    pub of: u32,
    /// false: the app works without it (it says what is lost in `detail`).
    pub needed: bool,
}

impl Item {
    fn new(id: &str, label: &str, needed: bool) -> Self {
        Self { id: id.to_owned(), label: label.to_owned(), state: State::Checking, detail: String::new(), attempt: 1, of: TRIES, needed }
    }
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub ready: bool,
    pub items: Vec<Item>,
    pub checked_at: String,
}

/// What the check reports while it works.
pub enum Event {
    Item(Item),
    Line(String),
}

pub const MODULES: &[&str] = &["Microsoft.Graph.Authentication", "ExchangeOnlineManagement"];

/// Said when a module could not be installed: often the PowerShell Gallery is
/// blocked by the organisation, which only its IT can change.
const GALLERY_HINT: &str = "If your organisation blocks the PowerShell Gallery, ask IT for its approved package feed, or carry on without it.";

/// The names installer/prereqs.ps1 shows for the modules.
fn module_label(module: &str) -> &str {
    match module {
        "Microsoft.Graph.Authentication" => "Microsoft Graph module",
        "ExchangeOnlineManagement" => "Exchange Online module",
        other => other,
    }
}

/// Whether a row must be right before a lab run. Tenant setup and every lab
/// step call Microsoft's web services from the app itself, so PowerShell, its
/// modules and its script policy only add the optional Purview check.
fn needed(id: &str) -> bool {
    !(id == "powershell" || id == "scripts" || id.starts_with("module:"))
}

/// What PowerShell 7 is for, said on its row. Windows has Windows PowerShell
/// for the Purview read; a Mac has no other PowerShell.
pub const PWSH_PURPOSE: &str = if cfg!(target_os = "macos") {
    "Optional: the app uses it only to check the Purview settings itself; without it you confirm that step. Tenant setup and the lab do not need it."
} else {
    "Optional: the app reads the Purview settings with Windows PowerShell, built into Windows, when PowerShell 7 is not here. Tenant setup and the lab do not need it."
};

/// What a missing module costs.
fn module_purpose(module: &str) -> &'static str {
    match module {
        "ExchangeOnlineManagement" => "Optional: the app reads the Purview settings with or without it.",
        _ => "Optional: only for running tenant setup by hand, outside the app.",
    }
}

/// Addresses the app talks to. Each must give the answer that service gives
/// (see `answered`): a proxy's or firewall's page in its place is a failure,
/// not a way through. Sign-in and permissions are checked later, by the app.
pub const ENDPOINTS: &[Endpoint] = &[
    ("net:signin", "Microsoft sign-in", "https://login.microsoftonline.com/common/v2.0/.well-known/openid-configuration", true),
    ("net:graph", "Microsoft Graph", "https://graph.microsoft.com/v1.0/$metadata", true),
    ("net:azure", "Azure Resource Manager", "https://management.azure.com/metadata/endpoints?api-version=2022-09-01", true),
    ("net:gallery", "PowerShell Gallery", "https://www.powershellgallery.com/api/v2", false),
    ("net:github", "GitHub", "https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest/download/latest.json", false),
];

static RUNNING: AtomicBool = AtomicBool::new(false);
/// Installing PowerShell 7 or modules now: an app update must wait for it.
static REPAIRING: AtomicBool = AtomicBool::new(false);

/// True while "Fix everything" (or one row's fix) installs something.
pub fn repairing() -> bool {
    REPAIRING.load(Ordering::SeqCst)
}
static LAST: Mutex<Option<Report>> = Mutex::new(None);

/// The last report, if the check ran since the app started.
pub fn last() -> Option<Report> {
    LAST.lock().ok().and_then(|last| last.clone())
}

fn starting_items() -> Vec<Item> {
    let mut items = vec![Item::new("powershell", "PowerShell 7", needed("powershell"))];
    for module in MODULES {
        items.push(Item::new(&format!("module:{module}"), module_label(module), needed(&format!("module:{module}"))));
    }
    for (id, label, _, needed) in ENDPOINTS {
        items.push(Item::new(id, label, *needed));
    }
    if cfg!(target_os = "macos") {
        items.push(Item::new("location", "App location", false));
    }
    items
}

struct Run<'a, F: FnMut(Event) + Send> {
    items: Vec<Item>,
    emit: &'a mut F,
}

impl<F: FnMut(Event) + Send> Run<'_, F> {
    fn set(&mut self, id: &str, state: State, detail: impl Into<String>) {
        let detail = detail.into();
        let item = match self.items.iter_mut().find(|item| item.id == id) {
            Some(item) => item,
            None => {
                self.items.push(Item::new(id, id, true));
                self.items.last_mut().expect("just pushed")
            }
        };
        item.state = state;
        item.detail = detail;
        let copy = item.clone();
        (self.emit)(Event::Item(copy));
    }

    /// A row as the script reported it; a row the app did not know is added.
    fn upsert(&mut self, reported: Item) {
        match self.items.iter_mut().find(|item| item.id == reported.id) {
            Some(item) => {
                item.state = reported.state;
                item.detail = reported.detail;
                item.attempt = reported.attempt.max(item.attempt);
                item.of = reported.of;
                if item.label == item.id {
                    item.label = reported.label;
                }
            }
            None => self.items.push(reported.clone()),
        }
        let copy = self.items.iter().find(|item| item.id == reported.id).cloned();
        if let Some(copy) = copy {
            (self.emit)(Event::Item(copy));
        }
    }

    fn attempt(&mut self, id: &str, attempt: u32) {
        if let Some(item) = self.items.iter_mut().find(|item| item.id == id) {
            item.attempt = attempt;
        }
    }

    fn line(&mut self, text: impl Into<String>) {
        (self.emit)(Event::Line(text.into()));
    }

    fn state(&self, id: &str) -> Option<State> {
        self.items.iter().find(|item| item.id == id).map(|item| item.state)
    }
}

/// Seconds to wait before try `attempt` (1-based).
pub fn backoff(attempt: u32) -> Duration {
    Duration::from_secs(match attempt {
        0 | 1 => 0,
        2 => 3,
        _ => 10,
    })
}

/// Runs the check. `repair`: install what is missing. `only`: redo that one
/// item (a row's Try again), keeping the others from the last report.
pub async fn check<F>(client: &reqwest::Client, repair: bool, only: Option<&str>, emit: &mut F) -> Result<Report, String>
where
    F: FnMut(Event) + Send,
{
    if RUNNING.swap(true, Ordering::SeqCst) {
        return Err("The computer check is already running.".into());
    }
    REPAIRING.store(repair, Ordering::SeqCst);
    struct Release;
    impl Drop for Release {
        fn drop(&mut self) {
            REPAIRING.store(false, Ordering::SeqCst);
            RUNNING.store(false, Ordering::SeqCst);
        }
    }
    let _release = Release;

    if let Some(only) = only {
        // Rows added by a check (PowerShell scripts allowed) can be checked again too.
        let mut known = starting_items().into_iter().map(|item| item.id).chain(["webview2".to_owned(), "scripts".to_owned()]).collect::<Vec<_>>();
        known.extend(last().into_iter().flat_map(|r| r.items.into_iter().map(|i| i.id)));
        known.dedup();
        if !known.iter().any(|id| id == only) {
            return Err(format!("Unknown item {only}. Items: {}.", known.join(", ")));
        }
    }
    // One row again needs the others from an earlier check; without one
    // (a new command-line process), everything is checked.
    let earlier = last();
    // The row that was asked for keeps its say on PowerShell 7, which only
    // its own row installs, also when everything is checked.
    let asked = only;
    let only = only.filter(|_| earlier.is_some());
    let mut items = match (only, earlier) {
        (Some(_), Some(report)) => report.items,
        _ => starting_items(),
    };
    // The scripts and WebView2 rows come from the same PowerShell run as the module rows.
    let script_row = |id: &str| id.starts_with("module:") || id == "scripts" || id == "webview2";
    let redo = |id: &str| only.is_none_or(|only| only == id || (script_row(only) && script_row(id)));
    // What each row said before, for a row this run leaves unanswered.
    let before: Vec<(String, State, String)> = items.iter().filter(|item| redo(&item.id)).map(|item| (item.id.clone(), item.state, item.detail.clone())).collect();
    for item in items.iter_mut().filter(|item| redo(&item.id)) {
        item.state = State::Checking;
        item.detail.clear();
        item.attempt = 1;
    }
    let mut run = Run { items, emit };
    for item in run.items.clone() {
        (run.emit)(Event::Item(item));
    }
    run.line(if repair { "Checking this computer and fixing what is missing." } else { "Checking this computer." });

    if cfg!(target_os = "macos") && redo("location") {
        match crate::updater::mac_location_problem() {
            Some(problem) => run.set("location", State::Failed, problem),
            None if crate::updater::mac_update_needs_admin() => run.set("location", State::Ready, "In Applications. Updates ask for an administrator's password here; move the app once to the Applications folder in your home folder to update without one."),
            None => run.set("location", State::Ready, "In Applications; updates install by themselves."),
        }
    }
    let targets: Vec<Endpoint> = ENDPOINTS.iter().copied().filter(|(id, ..)| redo(id)).collect();
    reach(client, &mut run, targets).await;
    if redo("powershell") || only.is_some_and(script_row) {
        powershell_and_modules(client, &mut run, repair, asked).await;
    }
    settle_unanswered(&mut run, &before);

    let ready = run.items.iter().all(|item| !item.needed || item.state == State::Ready);
    let report = Report { ready, items: run.items, checked_at: chrono::Utc::now().to_rfc3339() };
    if let Ok(mut last) = LAST.lock() {
        *last = Some(report.clone());
    }
    Ok(report)
}

/// A row nothing answered never spins for ever: it goes back to what it said
/// before, or says that it was not checked.
fn settle_unanswered<F: FnMut(Event) + Send>(run: &mut Run<'_, F>, before: &[(String, State, String)]) {
    let open: Vec<String> = run.items.iter().filter(|item| item.state.under_way()).map(|item| item.id.clone()).collect();
    for id in open {
        match before.iter().find(|(row, state, _)| *row == id && !state.under_way()) {
            Some((_, state, detail)) => run.set(&id, *state, detail.clone()),
            None => run.set(&id, State::Failed, "This check did not get an answer for it. Choose Check again."),
        }
    }
}

type Endpoint = (&'static str, &'static str, &'static str, bool);

/// All addresses at once, then the ones that did not answer again, up to
/// TRIES rounds, so a blocked network costs one wait, not one per address.
async fn reach<F: FnMut(Event) + Send>(client: &reqwest::Client, run: &mut Run<'_, F>, mut pending: Vec<Endpoint>) {
    let mut reasons: std::collections::HashMap<&str, String> = std::collections::HashMap::new();
    for attempt in 1..=TRIES {
        if pending.is_empty() {
            return;
        }
        tokio::time::sleep(backoff(attempt)).await;
        for (id, ..) in &pending {
            run.attempt(id, attempt);
            run.set(id, State::Checking, if attempt == 1 { "Connecting...".to_owned() } else { format!("Trying again ({attempt} of {TRIES})...") });
        }
        let answers = futures_util::future::join_all(pending.iter().map(|(id, _, url, _)| async move { probe(client, url).await.and_then(|answer| answered(id, url, &answer).map(|()| answer.status)) })).await;
        let mut again = Vec::new();
        for (endpoint, answer) in pending.into_iter().zip(answers) {
            let (id, label, url, _) = endpoint;
            match answer {
                Ok(status) => {
                    run.line(format!("{label}: {} answered (HTTP {status}).", host_of(url)));
                    run.set(id, State::Ready, match id {
                        "net:gallery" => "Reachable (for module installs)",
                        "net:github" => "Reachable (for app updates)",
                        _ => "Reachable",
                    });
                }
                Err(reason) => {
                    run.line(format!("{label}: {reason}"));
                    reasons.insert(id, reason);
                    again.push(endpoint);
                }
            }
        }
        pending = again;
    }
    for (id, _, _, needed) in pending {
        let lost = if needed { "" } else if id == "net:github" { " The app works, but cannot update itself." } else { " Only needed when a module has to be installed." };
        run.set(id, State::Failed, format!("{}{lost}", reasons.remove(id).unwrap_or_default()));
    }
}

/// What an address gave back: its status, whether it carries a Microsoft
/// service's request id, and the start of its body.
#[derive(Debug, Default)]
pub(crate) struct Answer {
    pub status: u16,
    pub request_id: bool,
    pub body: String,
}

fn host_of(url: &str) -> String {
    reqwest::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_owned)).unwrap_or_default()
}

/// One address, following up to four redirects (the app's client follows
/// none), reading at most the first 16 KB of the answer.
async fn probe(client: &reqwest::Client, url: &str) -> Result<Answer, String> {
    let mut at = reqwest::Url::parse(url).map_err(|_| format!("{url} is not an address."))?;
    for _ in 0..5 {
        let mut response = client.get(at.clone()).timeout(Duration::from_secs(15)).send().await.map_err(|e| network_reason(&e))?;
        let status = response.status().as_u16();
        if (300..400).contains(&status) {
            if let Some(next) = response.headers().get(reqwest::header::LOCATION).and_then(|v| v.to_str().ok()).and_then(|l| at.join(l).ok()) {
                at = next;
                continue;
            }
        }
        let request_id = ["request-id", "x-ms-request-id"].iter().any(|h| response.headers().contains_key(*h));
        let mut body = Vec::new();
        while body.len() < 16 * 1024 {
            match tokio::time::timeout(Duration::from_secs(15), response.chunk()).await {
                Ok(Ok(Some(chunk))) => body.extend_from_slice(&chunk),
                _ => break,
            }
        }
        return Ok(Answer { status, request_id, body: String::from_utf8_lossy(&body).into_owned() });
    }
    Err(format!("{} sent the app from one address to another too many times. A proxy may be redirecting it.", host_of(url)))
}

/// Whether the answer is the service's own, not a page a proxy or firewall
/// put in its place: the error says what came back and what to ask IT for.
pub(crate) fn answered(id: &str, url: &str, answer: &Answer) -> Result<(), String> {
    let json = || serde_json::from_str::<serde_json::Value>(answer.body.trim()).ok();
    let ok = answer.status == 200
        && match id {
            "net:signin" => json().and_then(|j| j["issuer"].as_str().map(|i| i.starts_with("https://login.microsoftonline.com/"))).unwrap_or(false),
            "net:graph" => answer.request_id || answer.body.contains("edmx:Edmx"),
            "net:azure" => json().is_some_and(|j| j.is_object()),
            "net:github" => json().is_some_and(|j| j["version"].is_string()),
            _ => !looks_like_page(&answer.body),
        };
    if ok {
        return Ok(());
    }
    let host = host_of(url);
    let who = if id == "net:github" { "GitHub" } else { "Microsoft" };
    Err(match answer.status {
        407 => format!("This network's proxy asks for a sign-in, which the app cannot give. Ask IT to let {host} through without one."),
        404 if id == "net:github" => "GitHub answered, but the app's update file was not found (HTTP 404). The app works; only its updates are affected.".to_owned(),
        status => format!(
            "Something on this network (a proxy or firewall) answered instead of {who} (HTTP {status}{}). Ask IT to allow {host}.",
            if looks_like_page(&answer.body) { ", a web page" } else { "" }
        ),
    })
}

/// An HTML page, where a service answers with JSON or XML.
fn looks_like_page(body: &str) -> bool {
    let start = body.trim_start().chars().take(200).collect::<String>().to_ascii_lowercase();
    start.starts_with("<!doctype html") || start.starts_with("<html") || start.contains("<head")
}

fn network_reason(e: &reqwest::Error) -> String {
    let reason = if e.is_timeout() {
        "No answer within 15 seconds. A firewall or proxy may be holding the connection."
    } else if e.is_connect() {
        "Could not connect. Check the network, VPN or proxy."
    } else {
        "The connection failed. Check the network, VPN or proxy."
    };
    format!("{reason}{}", proxy_hint())
}

/// Whether this computer takes its proxy from an auto-configuration script
/// (PAC), which the app's connections cannot use (they read only a proxy
/// set by address), with no HTTPS_PROXY set to stand in for it. Read once.
pub fn pac_unread() -> bool {
    static PAC: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *PAC.get_or_init(|| {
        std::env::var_os("HTTPS_PROXY").or_else(|| std::env::var_os("https_proxy")).is_none() && auto_config_set()
    })
}

/// Windows keeps a PAC script's address in the user's Internet Settings.
#[cfg(windows)]
fn auto_config_set() -> bool {
    use std::os::windows::process::CommandExt;
    let mut command = std::process::Command::new("reg");
    command.args(["query", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings", "/v", "AutoConfigURL"]);
    command.creation_flags(crate::bootstrap::CREATE_NO_WINDOW);
    command.output().is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).contains("AutoConfigURL"))
}

/// macOS keeps it in the network settings; `scutil --proxy` prints them
/// (its key names are not translated).
#[cfg(target_os = "macos")]
fn auto_config_set() -> bool {
    std::process::Command::new("/usr/sbin/scutil").arg("--proxy").output().is_ok_and(|o| mac_pac_enabled(&String::from_utf8_lossy(&o.stdout)))
}

#[cfg(not(any(windows, target_os = "macos")))]
fn auto_config_set() -> bool {
    false
}

/// `scutil --proxy` output with a PAC script or automatic proxy discovery on.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn mac_pac_enabled(scutil: &str) -> bool {
    scutil.lines().any(|line| {
        let mut parts = line.split(':').map(str::trim);
        matches!((parts.next(), parts.next()), (Some("ProxyAutoConfigEnable" | "ProxyAutoDiscoveryEnable"), Some("1")))
    })
}

/// What to do about a proxy the app cannot read: on a Mac, and on any other computer.
pub(crate) const PAC_HINTS: [&str; 2] = [
    " This Mac gets its proxy from an automatic configuration script (PAC), which the app cannot read. Ask IT for the proxy's address, then in Terminal run: launchctl setenv HTTPS_PROXY http://<address>:<port> and quit the app (Command-Q) and open it again. Run that line again after each restart of the Mac.",
    " This computer gets its proxy from an auto-configuration script (PAC), which the app cannot use: set the HTTPS_PROXY environment variable to the proxy's address (IT can tell you which), then restart the app.",
];

/// Said after a failed connection when `pac_unread`: what to do about it.
pub fn proxy_hint() -> &'static str {
    if !pac_unread() {
        ""
    } else if cfg!(target_os = "macos") {
        PAC_HINTS[0]
    } else {
        PAC_HINTS[1]
    }
}

/// Whether a version such as "7.1.3" or "7.4.6" is at least major.minor.
fn version_at_least(version: &str, major: u32, minor: u32) -> bool {
    let mut parts = version.trim().split(['.', '-']).map(|p| p.parse::<u32>().unwrap_or(0));
    let (a, b) = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
    (a, b) >= (major, minor)
}

/// The PowerShell 7 this computer has: (path, version).
async fn find_pwsh() -> Option<(String, String)> {
    for shell in crate::bootstrap::shells() {
        if shell.eq_ignore_ascii_case("powershell.exe") {
            continue;
        }
        let mut command = tokio::process::Command::new(&shell);
        command.args(["-NoProfile", "-NonInteractive", "-Command", "$PSVersionTable.PSVersion.ToString()"]).stdin(std::process::Stdio::null()).kill_on_drop(true);
        #[cfg(windows)]
        command.creation_flags(crate::bootstrap::CREATE_NO_WINDOW);
        let output = command.output();
        if let Ok(Ok(output)) = tokio::time::timeout(Duration::from_secs(60), output).await {
            let version = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            if output.status.success() && version.starts_with('7') {
                return Some((shell, version));
            }
        }
    }
    None
}

/// `only`: the row whose own button started this run. On Windows PowerShell
/// 7 is optional and its install asks for administrator approval, so only
/// its own row's button installs it, never Fix everything or another row.
async fn powershell_and_modules<F: FnMut(Event) + Send>(client: &reqwest::Client, run: &mut Run<'_, F>, repair: bool, only: Option<&str>) {
    let mac = cfg!(target_os = "macos");
    let mut pwsh = find_pwsh().await;
    // A Mac with PowerShell older than 7.2: Fix everything installs the current one over it.
    if mac && repair && pwsh.as_ref().is_some_and(|(_, version)| !version_at_least(version, 7, 2)) {
        pwsh = None;
    }
    match (&pwsh, mac) {
        (Some((_, version)), _) if version_at_least(version, 7, 2) => run.set("powershell", State::Ready, format!("Version {version}")),
        (Some((_, version)), true) => run.set("powershell", State::Missing, format!("Version {version} is older than 7.2. {PWSH_PURPOSE} Fix everything updates it from Microsoft; macOS asks for an administrator's name and password.")),
        // Windows: the script updates it (with the Windows administrator prompt).
        (Some((_, version)), false) => run.set("powershell", State::Missing, format!("Version {version} is older than 7.2. {PWSH_PURPOSE} Install on this row updates it (Windows asks for administrator approval).")),
        (None, true) if repair => {
            if let Err(reason) = install_pwsh_mac(client, run).await {
                run.set("powershell", State::Failed, reason);
            } else {
                pwsh = find_pwsh().await;
                match &pwsh {
                    Some((_, version)) => run.set("powershell", State::Ready, format!("Version {version} installed")),
                    None => run.set("powershell", State::Failed, "The installer finished, but PowerShell 7 was not found. Restart the app and check again."),
                }
            }
        }
        (None, true) if mac_pwsh_cannot_start() => run.set("powershell", State::Missing, format!("PowerShell 7 is on this Mac but cannot start (it is probably the Intel version). {PWSH_PURPOSE} Fix everything installs the Apple silicon one.")),
        (None, true) => run.set("powershell", State::Missing, format!("Not installed. {PWSH_PURPOSE} Fix everything installs it from Microsoft; macOS asks for an administrator's name and password.")),
        // Windows: the script installs it (with the Windows administrator prompt).
        (None, false) => run.set("powershell", State::Checking, "Not found yet; checking with Windows PowerShell..."),
    }
    if mac && pwsh.is_none() {
        for module in MODULES {
            run.set(&format!("module:{module}"), State::Skipped, format!("Needs PowerShell 7 first. {}", module_purpose(module)));
        }
        return;
    }

    let mut attempt = 1;
    loop {
        for module in MODULES {
            run.attempt(&format!("module:{module}"), attempt);
        }
        if attempt > 1 {
            run.line(format!("Trying the modules again ({attempt} of {TRIES})..."));
        }
        // On a Mac PowerShell 7 is settled above; on Windows the script may
        // install it, unless this is only a check.
        // A PowerShell 7 that is there is used as it is: never upgraded behind
        // an administrator prompt.
        let current = pwsh.as_ref().is_some_and(|(_, version)| version_at_least(version, 7, 2));
        let skip_powershell = mac || attempt > 1 || current || only != Some("powershell");
        let result = crate::prereqs::run(!repair, skip_powershell, |line| {
            if let Some(mut item) = parse_item(&line, !repair) {
                if item.id == "powershell" && mac {
                    return;
                }
                item.attempt = item.attempt.max(attempt);
                run.upsert(item);
            } else if !line.starts_with("ME7LAB-ITEM:") {
                run.line(line);
            }
        })
        .await;
        match result {
            Ok(result) => {
                if run.items.iter().any(|item| item.id == "scripts") {
                    run.set("scripts", State::Ready, "Allowed");
                }
                // Not asked for here, so not a failure: still there to add.
                settle(run, &result, !repair, skip_powershell)
            }
            Err(reason) => {
                for module in MODULES {
                    run.set(&format!("module:{module}"), State::Failed, reason.clone());
                }
                if run.state("powershell").is_some_and(State::under_way) {
                    run.set("powershell", State::Failed, reason.clone());
                }
                // Windows PowerShell is refused, but the Purview check runs in
                // PowerShell 7 first, whose policy may differ: ask that one.
                if reason.starts_with(crate::bootstrap::SCRIPT_POLICY) && cfg!(windows) && pwsh.is_some() && crate::bootstrap::scripts_allowed().await == Some(true) {
                    for module in MODULES {
                        run.set(&format!("module:{module}"), State::Failed, "Windows PowerShell's policy refuses the app's module check on this PC. PowerShell 7 runs the app's scripts here, so at most the optional Purview check is affected; the lab does not need this module.");
                    }
                    if run.items.iter().any(|item| item.id == "scripts") {
                        run.set("scripts", State::Ready, "Allowed in PowerShell 7, which the Purview check uses");
                    }
                    break;
                }
                // The Purview check runs the same kind of script: it falls back
                // to its portal steps. Nothing else needs scripts.
                if reason.starts_with(crate::bootstrap::SCRIPT_POLICY) {
                    if !run.items.iter().any(|item| item.id == "scripts") {
                        run.items.push(Item::new("scripts", "PowerShell scripts allowed", needed("scripts")));
                    }
                    run.set("scripts", State::Skipped, format!("{reason} Only the optional Purview check uses scripts: you confirm that step in the portal instead. Tenant setup and the lab are not affected."));
                    break;
                }
            }
        }
        let failed = MODULES.iter().any(|module| run.state(&format!("module:{module}")) == Some(State::Failed));
        if !repair || !failed || attempt >= TRIES {
            break;
        }
        attempt += 1;
        tokio::time::sleep(backoff(attempt)).await;
    }
}

/// Final states from the script's ME7LAB-RESULT line.
/// `pwsh_not_asked`: this run did not try to install PowerShell 7, so its
/// absence is still something to add, not a failure.
fn settle<F: FnMut(Event) + Send>(run: &mut Run<'_, F>, result: &serde_json::Value, check_only: bool, pwsh_not_asked: bool) {
    let details = &result["details"];
    let pwsh_state = if check_only || pwsh_not_asked { State::Missing } else { State::Failed };
    if !cfg!(target_os = "macos") {
        let version = result["powershell"].as_str().unwrap_or("");
        match version {
            // Optional on Windows: the app uses Windows PowerShell instead.
            "" | "missing" => run.set(
                "powershell",
                pwsh_state,
                match details["powershell"].as_str() {
                    Some(why) => format!("Not installed (optional): {why}. The app uses Windows PowerShell, which is built into Windows."),
                    None => "Not installed (optional). The app uses Windows PowerShell, which is built into Windows. To add PowerShell 7, choose Install on this row (Windows asks for administrator approval).".to_owned(),
                },
            ),
            // The script could not update an old one (no approval, no winget).
            version if !version_at_least(version, 7, 2) => run.set(
                "powershell",
                pwsh_state,
                match details["powershell"].as_str() {
                    Some(why) => format!("Version {version} is older than 7.2, so the app uses Windows PowerShell instead (optional; it could not be updated: {why})."),
                    None => format!("Version {version} is older than 7.2, so the app uses Windows PowerShell instead. Optional: Install on this row updates it (Windows asks for administrator approval)."),
                },
            ),
            version => run.set("powershell", State::Ready, format!("Version {version}")),
        }
    }
    for module in MODULES {
        let id = format!("module:{module}");
        let version = result["versions"][module].as_str().map(|v| format!("Version {v}"));
        let (state, detail) = match result["modules"][module].as_str().unwrap_or("") {
            "present" => (State::Ready, version.unwrap_or_else(|| "Installed".into())),
            "installed" => (State::Ready, version.map(|v| format!("{v} installed")).unwrap_or_else(|| "Installed now".into())),
            // Absent, or a version this PowerShell cannot use (the script says which).
            "missing" => (State::Missing, details[module].as_str().map(str::to_owned).unwrap_or_else(|| format!("Not installed. Fix everything installs it for your user account. {}", module_purpose(module)))),
            // The organisation blocks the PowerShell Gallery: nothing to retry
            // and nothing wrong with this computer.
            _ if details[module].as_str().is_some_and(|d| d.contains("blocks the PowerShell Gallery")) => {
                (State::Skipped, format!("Your organisation blocks the PowerShell Gallery. {}", module_purpose(module)))
            }
            _ => {
                let why = details[module].as_str().unwrap_or("Could not be installed. See the log below.");
                let feed = ["gallery", "feed", "download", "repository", "no match was found", "unable to resolve", "nuget", "did not answer"].iter().any(|w| why.to_ascii_lowercase().contains(w));
                let why = if why.contains("Access to the path") && why.contains("denied") {
                    "Windows refused to save the module to your Documents folder (often Controlled folder access in Windows Security).".to_owned()
                } else {
                    why.to_owned()
                };
                (State::Failed, format!("{why} {}{}", module_purpose(module), if feed { format!(" {GALLERY_HINT}") } else { String::new() }))
            }
        };
        run.set(&id, state, detail);
    }
    // WebView2 (Windows): a version, "missing", or empty where not checked.
    match result["webview2"].as_str().unwrap_or("") {
        "" | "skipped" => {}
        value => {
            let (state, detail) = match value {
                "missing" if check_only => (State::Missing, "Not installed.".to_owned()),
                "missing" | "failed" => (State::Failed, details["webview2"].as_str().unwrap_or("Not installed.").to_owned()),
                version => (State::Ready, format!("Version {version}")),
            };
            if !run.items.iter().any(|item| item.id == "webview2") {
                run.items.push(Item::new("webview2", "WebView2 runtime", true));
            }
            run.set("webview2", state, detail);
        }
    }
}

/// One `ME7LAB-ITEM: {...}` line from installer/prereqs.ps1. In a check, the
/// script reports something absent as failed with "Not on this PC": shown
/// as missing, which Fix everything adds.
pub(crate) fn parse_item(line: &str, check_only: bool) -> Option<Item> {
    let json: serde_json::Value = serde_json::from_str(line.trim().strip_prefix("ME7LAB-ITEM:")?.trim()).ok()?;
    let id = json["id"].as_str()?.to_owned();
    let mut state = State::parse(json["state"].as_str()?)?;
    let detail = json["detail"].as_str().unwrap_or("").to_owned();
    if check_only && state == State::Failed && detail.contains("Not on this") {
        state = State::Missing;
    }
    if state == State::Skipped && id == "webview2" {
        return None;
    }
    Some(Item {
        label: json["label"].as_str().unwrap_or(&id).to_owned(),
        needed: needed(&id),
        id,
        state,
        detail,
        attempt: json["attempt"].as_u64().unwrap_or(1) as u32,
        of: json["of"].as_u64().unwrap_or(TRIES as u64) as u32,
    })
}

// ---- PowerShell 7 on a Mac -------------------------------------------------

const METADATA: &str = "https://raw.githubusercontent.com/PowerShell/PowerShell/master/tools/metadata.json";
const RELEASES: &str = "https://api.github.com/repos/PowerShell/PowerShell/releases?per_page=30";
/// Where a person downloads it by hand when the app cannot.
pub const PWSH_DOWNLOAD_PAGE: &str = "https://aka.ms/powershell-release?tag=lts";
/// Microsoft's Apple team id, as pkgutil shows it on the PowerShell .pkg.
const MICROSOFT_INSTALLER: &str = "Developer ID Installer: Microsoft Corporation (UBF8T346G9)";

/// The latest LTS tag ("v7.4.6") from PowerShell's own release metadata.
pub(crate) fn lts_tag(metadata: &serde_json::Value) -> Option<String> {
    let tag = match &metadata["LTSReleaseTag"] {
        serde_json::Value::Array(tags) => tags.first()?.as_str()?.to_owned(),
        value => value.as_str()?.to_owned(),
    };
    let ok = tag.starts_with('v') && tag[1..].split('.').count() == 3 && tag[1..].split('.').all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()));
    ok.then_some(tag)
}

pub(crate) fn pkg_name(tag: &str, arm: bool) -> String {
    format!("powershell-{}-osx-{}.pkg", tag.trim_start_matches('v'), if arm { "arm64" } else { "x64" })
}

pub(crate) fn pkg_url(tag: &str, arm: bool) -> String {
    format!("https://github.com/PowerShell/PowerShell/releases/download/{tag}/{}", pkg_name(tag, arm))
}

/// pkgutil --check-signature: signed by Microsoft with an Apple-issued
/// Developer ID, and notarized.
pub(crate) fn signature_ok(pkgutil: &str) -> bool {
    pkgutil.contains(MICROSOFT_INSTALLER) && pkgutil.contains("signed by a developer certificate issued by Apple") && pkgutil.contains("Notarization: trusted by the Apple notary service")
}

/// The AppleScript that runs the macOS installer with the system's own
/// password prompt. The path is passed as an argument, never spliced into
/// the script text.
pub(crate) const ADMIN_INSTALL: &str = r#"on run argv
do shell script "/usr/sbin/installer -pkg " & quoted form of (item 1 of argv) & " -target /" with prompt "Microsoft ME7 Lab Hydrator is installing PowerShell 7 from Microsoft." with administrator privileges
end run"#;

/// Said before the password prompt on a standard account: macOS asks for an
/// administrator's name and password, which someone else may type.
pub(crate) const MAC_NOT_ADMIN: &str = "Your Mac account is not an administrator, so macOS asks for an administrator's name and password (your IT team can type it, or install PowerShell 7 for you from Self Service or Company Portal). PowerShell 7 is optional: without it you confirm the Purview step yourself.";

/// A PowerShell 7 that is on this Mac but does not start (an Intel build
/// with no Rosetta, for example).
fn mac_pwsh_cannot_start() -> bool {
    cfg!(target_os = "macos") && ["/usr/local/microsoft/powershell/7/pwsh", "/usr/local/bin/pwsh", "/opt/homebrew/bin/pwsh"].iter().any(|path| std::path::Path::new(path).exists())
}

/// PowerShell's newest LTS tag: its release metadata, else GitHub's release
/// list (some networks block raw.githubusercontent.com but not the API).
async fn pwsh_tag<F: FnMut(Event) + Send>(client: &reqwest::Client, run: &mut Run<'_, F>) -> Result<String, String> {
    let mut last = String::new();
    for attempt in 1..=TRIES {
        tokio::time::sleep(backoff(attempt)).await;
        match client.get(METADATA).timeout(Duration::from_secs(30)).send().await.and_then(|r| r.error_for_status()) {
            Ok(response) => match response.json::<serde_json::Value>().await.ok().as_ref().and_then(lts_tag) {
                Some(tag) => return Ok(tag),
                None => last = "PowerShell's release information has no LTS version.".into(),
            },
            Err(e) => last = format!("raw.githubusercontent.com: {}", network_reason(&e)),
        }
    }
    run.line(format!("PowerShell release information: {last} Trying GitHub's release list."));
    let releases: serde_json::Value = client
        .get(RELEASES)
        .header("User-Agent", concat!("ME7LabHydrator/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("PowerShell 7 could not be looked up. {last} api.github.com: {}", network_reason(&e)))?
        .json()
        .await
        .map_err(|_| "GitHub's PowerShell release list could not be read.".to_owned())?;
    release_tag(&releases).ok_or_else(|| "GitHub's PowerShell release list has no Apple silicon package.".to_owned())
}

/// The newest stable 7.x release with an Apple silicon package.
pub(crate) fn release_tag(releases: &serde_json::Value) -> Option<String> {
    releases.as_array()?.iter().find_map(|release| {
        let tag = release["tag_name"].as_str()?;
        let stable = !release["draft"].as_bool().unwrap_or(true) && !release["prerelease"].as_bool().unwrap_or(true);
        let wanted = pkg_name(tag, true);
        let has_pkg = release["assets"].as_array()?.iter().any(|a| a["name"].as_str() == Some(wanted.as_str()));
        (stable && has_pkg && tag.starts_with("v7.")).then(|| tag.to_owned())
    })
}

async fn install_pwsh_mac<F: FnMut(Event) + Send>(_app_client: &reqwest::Client, run: &mut Run<'_, F>) -> Result<(), String> {
    // GitHub serves release files through a redirect to its download host,
    // which the app's own client (no redirects, for tokens) would not follow.
    // Only public files are fetched here, and pkgutil checks what arrives.
    let client = &reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::limited(5))
        .https_only(true)
        .build()
        .map_err(|_| "Could not start a download.".to_owned())?;
    // A standard account can still install it when an administrator types
    // their name and password into macOS's own prompt: say so first.
    let mut standard = false;
    if let Ok(user) = std::env::var("USER") {
        if let Ok(member) = tokio::process::Command::new("/usr/sbin/dseditgroup").args(["-o", "checkmember", "-m", &user, "admin"]).output().await {
            standard = String::from_utf8_lossy(&member.stdout).trim_start().starts_with("no ");
        }
    }
    if standard {
        run.line(MAC_NOT_ADMIN);
    }
    run.set("powershell", State::Installing, "Looking up the latest PowerShell 7 (LTS)...");
    let tag = pwsh_tag(client, run).await.map_err(|why| format!("{why} {}", by_hand()))?;
    let arm = cfg!(target_arch = "aarch64");
    let url = pkg_url(&tag, arm);
    let dir = std::env::temp_dir().join(format!("me7lab-pwsh-{}", uuid::Uuid::new_v4().simple()));
    tokio::fs::create_dir_all(&dir).await.map_err(|_| "Could not create a temporary folder.")?;
    let pkg = dir.join(pkg_name(&tag, arm));
    let outcome = async {
        let mut last = String::new();
        let mut bytes = None;
        for attempt in 1..=TRIES {
            tokio::time::sleep(backoff(attempt)).await;
            run.attempt("powershell", attempt);
            run.set("powershell", State::Installing, format!("Downloading PowerShell {} from Microsoft{}...", tag.trim_start_matches('v'), if attempt > 1 { format!(" (try {attempt} of {TRIES})") } else { String::new() }));
            match client.get(&url).timeout(Duration::from_secs(600)).send().await.and_then(|r| r.error_for_status()) {
                Ok(response) => match response.bytes().await {
                    Ok(body) => {
                        bytes = Some(body);
                        break;
                    }
                    Err(e) => last = network_reason(&e),
                },
                Err(e) => last = network_reason(&e),
            }
            run.line(format!("PowerShell download: {last}"));
        }
        // Three texts joined: what failed, why, and how to install it by hand.
        let bytes = bytes.ok_or_else(|| [format!("The download from GitHub failed {TRIES} times."), last.clone(), by_hand()].join(" "))?;
        tokio::fs::write(&pkg, &bytes).await.map_err(|_| "Could not save the download.")?;
        run.set("powershell", State::Verifying, "Checking that the package is Microsoft's and notarized by Apple...");
        let signature = tokio::process::Command::new("/usr/sbin/pkgutil").arg("--check-signature").arg(&pkg).output().await.map_err(|_| "pkgutil could not be run.")?;
        if !signature_ok(&String::from_utf8_lossy(&signature.stdout)) {
            return Err("The downloaded package is not signed by Microsoft and notarized by Apple, so it was not installed.".to_owned());
        }
        run.line("The package is signed by Microsoft Corporation and notarized by Apple.");
        run.set("powershell", State::Installing, if standard { "Installing. macOS asks for an administrator's name and password..." } else { "Installing. macOS asks for your password..." });
        let install = tokio::process::Command::new("/usr/bin/osascript").arg("-e").arg(ADMIN_INSTALL).arg(&pkg).output().await.map_err(|_| "osascript could not be run.")?;
        if !install.status.success() {
            let text = String::from_utf8_lossy(&install.stderr);
            return Err(if text.contains("-128") || text.to_lowercase().contains("cancel") {
                format!("The password prompt was closed, so PowerShell 7 was not installed. {PWSH_PURPOSE} Press Try again when you or an administrator can type the password.")
            } else if std::env::var_os("SSH_CONNECTION").is_some() {
                "Installing PowerShell 7 needs the macOS password prompt, which cannot show over SSH. Run this in Terminal on the Mac itself.".to_owned()
            } else {
                [installer_stopped(&text), by_hand()].join(" ")
            });
        }
        run.line(format!("PowerShell {} installed.", tag.trim_start_matches('v')));
        Ok::<(), String>(())
    }
    .await;
    let _ = tokio::fs::remove_dir_all(&dir).await;
    outcome
}

/// What the macOS installer said when it stopped, as one closed sentence:
/// its lines on one line, cut at a word, ending in a stop. The advice that
/// follows then starts a sentence of its own, in every language.
fn installer_stopped(said: &str) -> String {
    let said = crate::api::clip(&said.split_whitespace().collect::<Vec<_>>().join(" "), 400);
    if said.is_empty() {
        return "The macOS installer stopped without saying why.".to_owned();
    }
    format!("The macOS installer stopped: {}", crate::engine::closed(&said))
}

/// The way to install it without the app.
fn by_hand() -> String {
    format!("To install it yourself: download the Apple silicon package (powershell-<version>-osx-arm64.pkg) from {PWSH_DOWNLOAD_PAGE} and open it, or with Homebrew run: brew install powershell. Then choose Check again.")
}

/// One line for a person or the CLI.
pub fn summary(report: &Report) -> String {
    report
        .items
        .iter()
        .filter(|item| item.state != State::Skipped)
        .map(|item| format!("{}: {}", item.label, if item.detail.is_empty() { format!("{:?}", item.state).to_lowercase() } else { item.detail.clone() }))
        .collect::<Vec<_>>()
        .join("; ")
}

#[cfg(test)]
mod tests {
    use super::{answered, settle_unanswered, starting_items, Answer, Event, Run, State};

    /// The script ended between "Installing" and an answer, also for a row
    /// that only this run added.
    #[test]
    fn a_row_under_way_when_the_check_ends_is_settled() {
        let mut emit = |_: Event| {};
        let mut run = Run { items: starting_items(), emit: &mut emit };
        run.items[0].state = State::Installing;
        run.items[1].state = State::Verifying;
        run.items[2].state = State::Ready;
        let ids: Vec<String> = run.items.iter().map(|item| item.id.clone()).collect();
        settle_unanswered(&mut run, &[(ids[0].clone(), State::Missing, "Not here".into())]);
        assert_eq!((run.state(&ids[0]), run.items[0].detail.as_str()), (Some(State::Missing), "Not here"));
        assert_eq!(run.state(&ids[1]), Some(State::Failed));
        assert_eq!(run.state(&ids[2]), Some(State::Ready));
    }

    fn answer(status: u16, request_id: bool, body: &str) -> Answer {
        Answer { status, request_id, body: body.to_owned() }
    }

    #[test]
    fn a_proxy_page_in_place_of_microsoft_is_not_a_way_through() {
        let signin = "https://login.microsoftonline.com/common/v2.0/.well-known/openid-configuration";
        assert!(answered("net:signin", signin, &answer(200, false, r#"{"issuer":"https://login.microsoftonline.com/{tenantid}/v2.0","jwks_uri":"x"}"#)).is_ok());
        let blocked = answered("net:signin", signin, &answer(403, false, "<!DOCTYPE html><html><head><title>Access denied</title></head></html>")).unwrap_err();
        assert_eq!(blocked, "Something on this network (a proxy or firewall) answered instead of Microsoft (HTTP 403, a web page). Ask IT to allow login.microsoftonline.com.");
        // A 200 block page is caught too.
        assert!(answered("net:signin", signin, &answer(200, false, "<html><head></head><body>Blocked by policy</body></html>")).is_err());
        let graph = "https://graph.microsoft.com/v1.0/$metadata";
        assert!(answered("net:graph", graph, &answer(200, true, "<?xml version=\"1.0\"?>")).is_ok());
        assert!(answered("net:graph", graph, &answer(200, false, "<?xml version=\"1.0\"?><edmx:Edmx Version=\"4.0\">")).is_ok());
        assert!(answered("net:graph", graph, &answer(200, false, "<html><head></head></html>")).is_err());
        let azure = "https://management.azure.com/metadata/endpoints?api-version=2022-09-01";
        assert!(answered("net:azure", azure, &answer(200, false, r#"{"authentication":{}}"#)).is_ok());
        assert!(answered("net:azure", azure, &answer(407, false, "")).unwrap_err().starts_with("This network's proxy asks for a sign-in"));
        let github = "https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest/download/latest.json";
        assert!(answered("net:github", github, &answer(200, false, r#"{"version":"1.0.22","platforms":{}}"#)).is_ok());
        assert!(answered("net:github", github, &answer(404, false, "Not Found")).unwrap_err().contains("update file was not found"));
        let gallery = "https://www.powershellgallery.com/api/v2";
        assert!(answered("net:gallery", gallery, &answer(200, false, "<?xml version=\"1.0\" encoding=\"utf-8\"?><service>")).is_ok());
        assert!(answered("net:gallery", gallery, &answer(200, false, "<!doctype html><html>")).is_err());
    }

    #[test]
    fn powershell_older_than_7_2_is_not_current() {
        assert!(super::version_at_least("7.4.6", 7, 2));
        assert!(super::version_at_least("7.2.0", 7, 2));
        assert!(super::version_at_least("7.10.1", 7, 2));
        assert!(!super::version_at_least("7.1.3", 7, 2));
        assert!(!super::version_at_least("7.0.0-preview.1", 7, 2));
        assert!(!super::version_at_least("", 7, 2));
    }

    use super::*;

    #[test]
    fn powershell_and_its_script_policy_never_hold_up_a_lab() {
        for id in ["powershell", "scripts", "module:ExchangeOnlineManagement", "module:Microsoft.Graph.Authentication"] {
            assert!(!needed(id), "{id}");
        }
        assert!(needed("net:graph"));
        assert!(starting_items().iter().filter(|item| item.id == "powershell").all(|item| !item.needed));
    }

    #[test]
    fn what_the_mac_installer_said_is_one_closed_sentence_before_the_advice() {
        // osascript's usual ending "(1)" gets its stop, so the advice starts a sentence.
        assert_eq!(
            installer_stopped("0:146: execution error: installer: Error - the package path specified was invalid: '/tmp/x.pkg'. (1)\n"),
            "The macOS installer stopped: 0:146: execution error: installer: Error - the package path specified was invalid: '/tmp/x.pkg'. (1)."
        );
        // Several lines become one, and the installer's own reason is kept whole.
        let long = "0:146: execution error: installer: Package name is PowerShell - 7.6.2\ninstaller: Installing at base path /\ninstaller: The install failed. (The Installer encountered an error that caused the installation to fail. Contact the software manufacturer for assistance. An unknown installation error occurred.) (1)";
        assert_eq!(
            installer_stopped(long),
            "The macOS installer stopped: 0:146: execution error: installer: Package name is PowerShell - 7.6.2 installer: Installing at base path / installer: The install failed. (The Installer encountered an error that caused the installation to fail. Contact the software manufacturer for assistance. An unknown installation error occurred.) (1)."
        );
        // A text without an end mark gets one; nothing said is said so.
        assert_eq!(installer_stopped("The administrator user name or password was incorrect"), "The macOS installer stopped: The administrator user name or password was incorrect.");
        assert_eq!(installer_stopped(" \n "), "The macOS installer stopped without saying why.");
        // A very long answer is cut at a word, never mid-word, and the advice starts its own sentence.
        let cut = installer_stopped(&"installer said ".repeat(60));
        assert!((cut.ends_with(" installer…") || cut.ends_with(" said…")) && cut.chars().count() < 440, "{cut}");
        let shown = [cut, by_hand()].join(" ");
        assert!(shown.contains("… To install it yourself: download"), "{shown}");
    }

    #[test]
    fn a_mac_pac_proxy_is_noticed() {
        assert!(mac_pac_enabled("<dictionary> {\n  ProxyAutoConfigEnable : 1\n  ProxyAutoConfigURLString : http://wpad/proxy.pac\n}"));
        assert!(mac_pac_enabled("  ProxyAutoDiscoveryEnable : 1"));
        assert!(!mac_pac_enabled("<dictionary> {\n  HTTPEnable : 0\n  ProxyAutoConfigEnable : 0\n}"));
    }

    #[test]
    fn the_github_release_list_gives_the_newest_stable_apple_silicon_package() {
        let releases = serde_json::json!([
            { "tag_name": "v7.7.0-preview.1", "draft": false, "prerelease": true, "assets": [{ "name": "powershell-7.7.0-preview.1-osx-arm64.pkg" }] },
            { "tag_name": "v7.6.2", "draft": false, "prerelease": false, "assets": [{ "name": "powershell-7.6.2-osx-x64.pkg" }, { "name": "powershell-7.6.2-osx-arm64.pkg" }] },
            { "tag_name": "v7.5.9", "draft": false, "prerelease": false, "assets": [{ "name": "powershell-7.5.9-osx-arm64.pkg" }] }
        ]);
        assert_eq!(release_tag(&releases).as_deref(), Some("v7.6.2"));
        assert_eq!(release_tag(&serde_json::json!([])), None);
    }

    #[test]
    fn script_lines_become_rows_and_a_check_shows_absent_as_missing() {
        let line = r#"ME7LAB-ITEM: {"id":"module:ExchangeOnlineManagement","label":"Exchange Online module","state":"failed","detail":"Not on this PC","attempt":1,"of":3}"#;
        let item = parse_item(line, true).unwrap();
        assert_eq!(item.state, State::Missing);
        assert_eq!(item.label, "Exchange Online module");
        assert_eq!(parse_item(line, false).unwrap().state, State::Failed, "after a repair it really failed");
        assert!(parse_item("Checking PowerShell modules...", false).is_none());
        assert!(parse_item(r#"ME7LAB-ITEM: {"id":"x","state":"exploded"}"#, false).is_none(), "unknown states are ignored");
        assert!(parse_item(r#"ME7LAB-ITEM: {"id":"webview2","state":"skipped"}"#, false).is_none(), "no WebView2 row on a Mac");
    }

    #[test]
    fn the_mac_package_comes_from_microsofts_release_and_must_be_signed_and_notarized() {
        let metadata = serde_json::json!({"LTSReleaseTag": ["v7.4.6"], "StableReleaseTag": ["v7.5.0"]});
        let tag = lts_tag(&metadata).unwrap();
        assert_eq!(pkg_url(&tag, true), "https://github.com/PowerShell/PowerShell/releases/download/v7.4.6/powershell-7.4.6-osx-arm64.pkg");
        assert!(lts_tag(&serde_json::json!({"LTSReleaseTag": ["v7.4.6/../../x"]})).is_none(), "a strange tag is refused");
        assert!(lts_tag(&serde_json::json!({})).is_none());
        let good = "Package \"powershell.pkg\":\n   Status: signed by a developer certificate issued by Apple for distribution\n   Notarization: trusted by the Apple notary service\n   Certificate Chain:\n    1. Developer ID Installer: Microsoft Corporation (UBF8T346G9)\n";
        assert!(signature_ok(good));
        assert!(!signature_ok(&good.replace("Microsoft Corporation (UBF8T346G9)", "Someone Else (ABCDE12345)")));
        assert!(!signature_ok(&good.replace("Notarization: trusted by the Apple notary service\n", "")), "not notarized: refused");
        assert!(ADMIN_INSTALL.contains("quoted form of (item 1 of argv)"), "the path is an argument, not part of the script");
        assert!(ADMIN_INSTALL.contains("with administrator privileges"));
    }

    #[test]
    fn every_try_waits_a_little_longer() {
        assert_eq!(backoff(1), Duration::ZERO);
        assert!(backoff(2) < backoff(3));
        assert_eq!(TRIES, 3);
    }

    #[test]
    fn needed_items_decide_ready_and_the_script_result_settles_rows() {
        let mut events = Vec::new();
        let mut emit = |event: Event| {
            if let Event::Item(item) = event {
                events.push(item);
            }
        };
        let mut run = Run { items: starting_items(), emit: &mut emit };
        let result = serde_json::json!({
            "powershell": "7.4.6",
            "modules": {"Microsoft.Graph.Authentication": "present", "ExchangeOnlineManagement": "failed"},
            "versions": {"Microsoft.Graph.Authentication": "2.25.0"},
            "details": {"ExchangeOnlineManagement": "The PowerShell Gallery did not answer."}
        });
        settle(&mut run, &result, false, false);
        let graph = run.items.iter().find(|i| i.id == "module:Microsoft.Graph.Authentication").unwrap();
        assert_eq!((graph.state, graph.detail.as_str()), (State::Ready, "Version 2.25.0"));
        let exo = run.items.iter().find(|i| i.id == "module:ExchangeOnlineManagement").unwrap();
        assert_eq!(exo.state, State::Failed);
        assert!(exo.detail.starts_with("The PowerShell Gallery did not answer. Optional:"), "{}", exo.detail);
        assert!(exo.detail.contains("ask IT"), "{}", exo.detail);
        // Tenant setup needs no module, so neither decides whether the computer is ready.
        assert!(run.items.iter().filter(|i| i.id.starts_with("module:")).all(|i| !i.needed));
        assert!(!needed("module:ExchangeOnlineManagement") && needed("webview2") && needed("net:graph"));
        let blocked = serde_json::json!({
            "powershell": "7.4.6",
            "modules": {"Microsoft.Graph.Authentication": "failed", "ExchangeOnlineManagement": "failed"},
            "details": {
                "Microsoft.Graph.Authentication": "Your organisation blocks the PowerShell Gallery. Optional: the app works without it.",
                "ExchangeOnlineManagement": "Your organisation blocks the PowerShell Gallery. Optional: the app works without it."
            }
        });
        settle(&mut run, &blocked, false, false);
        let exo = run.items.iter().find(|i| i.id == "module:ExchangeOnlineManagement").unwrap();
        assert_eq!(exo.state, State::Skipped, "a blocked Gallery is not retried: {}", exo.detail);
        assert!(exo.detail.contains("Purview"), "{}", exo.detail);
        assert!(!run.items.iter().any(|i| i.id == "webview2"), "no WebView2 row unless the script reports one");
        assert!(ENDPOINTS.iter().any(|(id, _, _, needed)| *id == "net:github" && !needed), "updates are not needed to set up a tenant");
        assert!(ENDPOINTS.iter().filter(|(_, _, _, needed)| *needed).count() == 3);
        // Windows: Fix everything leaves optional PowerShell 7 out, so its absence stays something to add.
        if !cfg!(target_os = "macos") {
            let absent = serde_json::json!({"powershell": "missing", "modules": {}});
            settle(&mut run, &absent, false, true);
            let pwsh = run.items.iter().find(|i| i.id == "powershell").unwrap();
            assert_eq!(pwsh.state, State::Missing);
            assert!(pwsh.detail.contains("choose Install on this row"), "{}", pwsh.detail);
            settle(&mut run, &absent, false, false);
            assert_eq!(run.items.iter().find(|i| i.id == "powershell").unwrap().state, State::Failed);
        }
        // The feed hint is for feed and download failures only.
        let denied = serde_json::json!({"powershell": "7.4.6", "modules": {"ExchangeOnlineManagement": "failed"}, "details": {"ExchangeOnlineManagement": "Access to the path is denied."}});
        settle(&mut run, &denied, false, false);
        let exo = run.items.iter().find(|i| i.id == "module:ExchangeOnlineManagement").unwrap();
        assert!(!exo.detail.contains("package feed"), "{}", exo.detail);
    }

    #[test]
    fn the_github_address_is_the_one_the_updater_reads() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let endpoint = conf["plugins"]["updater"]["endpoints"][0].as_str().unwrap();
        assert!(ENDPOINTS.iter().any(|(_, _, url, _)| *url == endpoint));
    }
}
