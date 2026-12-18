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

/// What PowerShell 7 is for, said on its row.
pub const PWSH_PURPOSE: &str = "Optional: the app uses it only to check the Purview settings itself; without it you confirm that step. Tenant setup and the lab do not need it.";

/// What a missing module costs.
fn module_purpose(module: &str) -> &'static str {
    match module {
        "ExchangeOnlineManagement" => "Optional: lets the app check the Purview audit log and policies itself; without it you confirm that step.",
        _ => "Optional: only for running tenant setup by hand, outside the app.",
    }
}

/// Addresses the app talks to. Any HTTP answer counts: it shows the way
/// through is open (sign-in and permissions are checked later, by the app).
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
    let only = only.filter(|_| earlier.is_some());
    let mut items = match (only, earlier) {
        (Some(_), Some(report)) => report.items,
        _ => starting_items(),
    };
    // The scripts row is the same PowerShell run as the module rows.
    let redo = |id: &str| only.is_none_or(|only| only == id || ((only.starts_with("module:") || only == "scripts") && (id.starts_with("module:") || id == "scripts")));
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
    if redo("powershell") || only.is_some_and(|only| only.starts_with("module:") || only == "scripts") {
        powershell_and_modules(client, &mut run, repair).await;
    }

    let ready = run.items.iter().all(|item| !item.needed || item.state == State::Ready);
    let report = Report { ready, items: run.items, checked_at: chrono::Utc::now().to_rfc3339() };
    if let Ok(mut last) = LAST.lock() {
        *last = Some(report.clone());
    }
    Ok(report)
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
        let answers = futures_util::future::join_all(pending.iter().map(|(_, _, url, _)| probe(client, url))).await;
        let mut again = Vec::new();
        for (endpoint, answer) in pending.into_iter().zip(answers) {
            let (id, label, url, _) = endpoint;
            match answer {
                Ok(status) => {
                    let host = reqwest::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_owned)).unwrap_or_default();
                    run.line(format!("{label}: {host} answered (HTTP {status})."));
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

/// Any HTTP answer: the way through is open.
async fn probe(client: &reqwest::Client, url: &str) -> Result<u16, String> {
    client.get(url).timeout(Duration::from_secs(15)).send().await.map(|response| response.status().as_u16()).map_err(|e| network_reason(&e))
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

/// Said after a failed connection when `pac_unread`: what to do about it.
pub fn proxy_hint() -> &'static str {
    if !pac_unread() {
        ""
    } else if cfg!(target_os = "macos") {
        " This Mac gets its proxy from an automatic configuration script (PAC), which the app cannot read. Ask IT for the proxy's address, then in Terminal run: launchctl setenv HTTPS_PROXY http://<address>:<port> and quit the app (Command-Q) and open it again. Run that line again after each restart of the Mac."
    } else {
        " This computer gets its proxy from an auto-configuration script (PAC), which the app cannot use: set the HTTPS_PROXY environment variable to the proxy's address (IT can tell you which), then restart the app."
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

async fn powershell_and_modules<F: FnMut(Event) + Send>(client: &reqwest::Client, run: &mut Run<'_, F>, repair: bool) {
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
        (Some((_, version)), false) => run.set("powershell", State::Missing, format!("Version {version} is older than 7.2. {PWSH_PURPOSE} Fix everything updates it (Windows asks for approval).")),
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
        let skip_powershell = mac || attempt > 1 || current;
        let result = crate::prereqs::run(!repair, skip_powershell, |line| {
            if let Some(mut item) = parse_item(&line, !repair) {
                if item.id == "powershell" && mac {
                    return;
                }
                item.attempt = item.attempt.max(attempt);
                run.upsert(item);
            } else if !line.starts_with("E7LAB-ITEM:") {
                run.line(line);
            }
        })
        .await;
        match result {
            Ok(result) => {
                if run.items.iter().any(|item| item.id == "scripts") {
                    run.set("scripts", State::Ready, "Allowed");
                }
                settle(run, &result, !repair)
            }
            Err(reason) => {
                for module in MODULES {
                    run.set(&format!("module:{module}"), State::Failed, reason.clone());
                }
                if run.state("powershell") == Some(State::Checking) {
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

/// Final states from the script's E7LAB-RESULT line.
fn settle<F: FnMut(Event) + Send>(run: &mut Run<'_, F>, result: &serde_json::Value, check_only: bool) {
    let details = &result["details"];
    if !cfg!(target_os = "macos") {
        let version = result["powershell"].as_str().unwrap_or("");
        match version {
            // Optional on Windows: the app uses Windows PowerShell instead.
            "" | "missing" => run.set(
                "powershell",
                if check_only { State::Missing } else { State::Failed },
                match details["powershell"].as_str() {
                    Some(why) => format!("Not installed (optional): {why}. The app uses Windows PowerShell, which is built into Windows."),
                    None => "Not installed (optional). The app uses Windows PowerShell, which is built into Windows; Fix everything adds PowerShell 7 (Windows asks for approval).".to_owned(),
                },
            ),
            // The script could not update an old one (no approval, no winget).
            version if !version_at_least(version, 7, 2) => run.set(
                "powershell",
                if check_only { State::Missing } else { State::Failed },
                match details["powershell"].as_str() {
                    Some(why) => format!("Version {version} is older than 7.2, so the app uses Windows PowerShell instead (optional; it could not be updated: {why})."),
                    None => format!("Version {version} is older than 7.2, so the app uses Windows PowerShell instead. Optional: Fix everything updates it (Windows asks for approval)."),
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
            _ => (State::Failed, format!("{} {} {GALLERY_HINT}", details[module].as_str().unwrap_or("Could not be installed. See the log below."), module_purpose(module))),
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

/// One `E7LAB-ITEM: {...}` line from installer/prereqs.ps1. In a check, the
/// script reports something absent as failed with "Not on this PC": shown
/// as missing, which Fix everything adds.
pub(crate) fn parse_item(line: &str, check_only: bool) -> Option<Item> {
    let json: serde_json::Value = serde_json::from_str(line.trim().strip_prefix("E7LAB-ITEM:")?.trim()).ok()?;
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
do shell script "/usr/sbin/installer -pkg " & quoted form of (item 1 of argv) & " -target /" with prompt "E7 Lab Hydrator is installing PowerShell 7 from Microsoft." with administrator privileges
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
        .header("User-Agent", concat!("E7LabHydrator/", env!("CARGO_PKG_VERSION")))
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
    let dir = std::env::temp_dir().join(format!("e7lab-pwsh-{}", uuid::Uuid::new_v4().simple()));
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
        let bytes = bytes.ok_or(format!("The download from GitHub failed {TRIES} times. {last} {}", by_hand()))?;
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
                format!("The macOS installer stopped: {} {}", text.trim().chars().take(200).collect::<String>(), by_hand())
            });
        }
        run.line(format!("PowerShell {} installed.", tag.trim_start_matches('v')));
        Ok::<(), String>(())
    }
    .await;
    let _ = tokio::fs::remove_dir_all(&dir).await;
    outcome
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
        let line = r#"E7LAB-ITEM: {"id":"module:ExchangeOnlineManagement","label":"Exchange Online module","state":"failed","detail":"Not on this PC","attempt":1,"of":3}"#;
        let item = parse_item(line, true).unwrap();
        assert_eq!(item.state, State::Missing);
        assert_eq!(item.label, "Exchange Online module");
        assert_eq!(parse_item(line, false).unwrap().state, State::Failed, "after a repair it really failed");
        assert!(parse_item("Checking PowerShell modules...", false).is_none());
        assert!(parse_item(r#"E7LAB-ITEM: {"id":"x","state":"exploded"}"#, false).is_none(), "unknown states are ignored");
        assert!(parse_item(r#"E7LAB-ITEM: {"id":"webview2","state":"skipped"}"#, false).is_none(), "no WebView2 row on a Mac");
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
        settle(&mut run, &result, false);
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
        settle(&mut run, &blocked, false);
        let exo = run.items.iter().find(|i| i.id == "module:ExchangeOnlineManagement").unwrap();
        assert_eq!(exo.state, State::Skipped, "a blocked Gallery is not retried: {}", exo.detail);
        assert!(exo.detail.contains("Purview"), "{}", exo.detail);
        assert!(!run.items.iter().any(|i| i.id == "webview2"), "no WebView2 row unless the script reports one");
        assert!(ENDPOINTS.iter().any(|(id, _, _, needed)| *id == "net:github" && !needed), "updates are not needed to set up a tenant");
        assert!(ENDPOINTS.iter().filter(|(_, _, _, needed)| *needed).count() == 3);
    }

    #[test]
    fn the_github_address_is_the_one_the_updater_reads() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let endpoint = conf["plugins"]["updater"]["endpoints"][0].as_str().unwrap();
        assert!(ENDPOINTS.iter().any(|(_, _, url, _)| *url == endpoint));
    }
}
