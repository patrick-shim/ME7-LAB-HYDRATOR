//! Automatic updates from the published GitHub release.
//!
//! The release build signs every installer with the project's update key and
//! publishes `latest.json` next to it. When the app starts and no lab
//! operation runs anywhere, it reads that file, and if a newer version is out
//! it downloads it, checks the signature against the public key built into
//! the app (tauri.conf.json, plugins.updater.pubkey), installs it and
//! restarts. Drafts are never seen: `releases/latest` is the newest
//! *published* release. The next start shows what changed.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// The repository's release downloads. `latest.json` must sit under
/// `releases/latest/download/`, and every installer it names under
/// `releases/download/v<that version>/`.
pub const REPO: &str = "https://github.com/patrick-shim/ME7-LAB-HYDRATOR";

/// Seconds to wait after start before checking, so the window has drawn.
const START_DELAY_SECS: u64 = 4;

/// After a failed check or download at start, the app tries again this many
/// seconds later, once each, while it stays open.
const RETRY_AFTER_SECS: [u64; 3] = [30, 120, 300];

/// While the app stays open, it looks for a newer version this often and
/// says so in the window. It never restarts by itself in the middle of work:
/// the update installs at the next start, or at once with Check for updates.
const RECHECK_SECS: u64 = 6 * 60 * 60;
// Never hammers the server.
const _: () = assert!(RECHECK_SECS >= 60 * 60);

/// The defaults this computer's update setting has been brought up to.
/// 2 (1.0.19): automatic updates are on for everyone, once. A computer where
/// they were off gets them on, with a note; turning them off again sticks.
const DEFAULTS: u32 = 2;

/// The window's note after `DEFAULTS` turned automatic updates back on.
pub const TURNED_ON: &str = "Automatic updates are now on: this version turns them on for everyone, so fixes reach every lab computer. To install updates yourself, clear Install updates automatically.";

/// A connection that cannot be opened, or that stops sending, fails after
/// these; a slow link that keeps sending is given until the cap.
const CONNECT_SECS: u64 = 30;
const STALL_SECS: u64 = 60;
const DOWNLOAD_CAP_SECS: u64 = 30 * 60;
const _: () = assert!(CONNECT_SECS < DOWNLOAD_CAP_SECS && STALL_SECS < DOWNLOAD_CAP_SECS);

/// A client for downloads with the window's limits, for the command line's
/// update when the app is not open: a slow link that keeps sending finishes.
pub(crate) fn download_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(CONNECT_SECS))
        .read_timeout(std::time::Duration::from_secs(STALL_SECS))
        .timeout(std::time::Duration::from_secs(DOWNLOAD_CAP_SECS))
        .build()
        .map_err(|e| e.to_string())
}

/// Where anyone can always get the newest installer by hand.
pub const LATEST_PAGE: &str = "https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest";

/// What the app knows about updates now, for the window and the command line.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub current: String,
    /// Install updates by themselves at start (the default).
    pub auto: bool,
    /// Set right after an update: the version it came from and what changed.
    pub just_updated: Option<JustUpdated>,
    /// The last check: "up-to-date", "available", "installing", "failed" or "skipped".
    pub last: Option<String>,
    /// A sentence for the window (the newer version, why it was skipped, the error).
    pub message: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct JustUpdated {
    pub from: String,
    pub to: String,
    pub notes: String,
}

/// Stored next to the labs: `%LOCALAPPDATA%\ME7LabHydrator\updates.json`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Stored {
    #[serde(default = "yes")]
    auto: bool,
    #[serde(default)]
    pending: Option<JustUpdated>,
    /// A file from before 1.0.19 has none (0).
    #[serde(default)]
    defaults: u32,
}

fn yes() -> bool {
    true
}

impl Default for Stored {
    fn default() -> Self {
        Self { auto: true, pending: None, defaults: DEFAULTS }
    }
}

fn file() -> PathBuf {
    crate::profiles::data_dir().join("updates.json")
}

fn load_from(path: &Path) -> Stored {
    std::fs::read_to_string(path).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

fn save_to(path: &Path, stored: &Stored) -> Result<(), String> {
    let text = serde_json::to_string_pretty(stored).map_err(|e| e.to_string())?;
    crate::profiles::replace(path, &text).map_err(|e| format!("Could not save the update setting: {e}"))
}

/// One line in `logs/updates.jsonl` (`cli log --lab updates` reads it).
pub fn log(kind: &str, text: &str) {
    crate::activitylog::write("updates", kind, "", text);
}

pub fn auto_enabled() -> bool {
    load_from(&file()).auto
}

pub fn set_auto(on: bool) -> Result<(), String> {
    let mut stored = load_from(&file());
    stored.auto = on;
    // The person's own choice: no later default changes it.
    stored.defaults = DEFAULTS;
    save_to(&file(), &stored)?;
    TURNED_ON_NOW.store(false, std::sync::atomic::Ordering::Relaxed);
    log("setting", if on { "Updates install by themselves: on" } else { "Updates install by themselves: off" });
    Ok(())
}

/// "Updated to ..." for this run of the app: taken from the file once, at
/// start, so it shows once and never again. An update still newer than this
/// version stays in the file: its installer started and did not finish.
static JUST_UPDATED: std::sync::OnceLock<Option<JustUpdated>> = std::sync::OnceLock::new();

fn take_just_updated() -> Option<JustUpdated> {
    JUST_UPDATED
        .get_or_init(|| {
            let mut stored = load_from(&file());
            let pending = stored.pending.take_if(|p| !is_newer(&p.to, env!("CARGO_PKG_VERSION")))?;
            let _ = save_to(&file(), &stored);
            // Shown only when this version is the one the update installed.
            (pending.to == env!("CARGO_PKG_VERSION")).then(|| {
                log("installed", &format!("Now running {} (updated from {})", pending.to, pending.from));
                pending
            })
        })
        .clone()
}

/// Brings the stored setting up to `DEFAULTS`, once per computer. True when
/// that turned automatic updates on (they were off).
fn apply_defaults(path: &Path) -> bool {
    let mut stored = match std::fs::read_to_string(path) {
        Ok(text) => match serde_json::from_str::<Stored>(&text) {
            Ok(stored) => stored,
            // A damaged file already reads as the default (on).
            Err(_) => return false,
        },
        // No file yet: the defaults apply as they are.
        Err(_) => return false,
    };
    if stored.defaults >= DEFAULTS {
        return false;
    }
    let was_off = !stored.auto;
    stored.auto = true;
    stored.defaults = DEFAULTS;
    if save_to(path, &stored).is_err() {
        return false;
    }
    was_off
}

/// Set for this run of the app when `apply_defaults` turned updates on, so
/// the window says why the switch changed. Cleared when the person sets it.
static TURNED_ON_NOW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// At start, before anything reads the setting.
pub fn bring_defaults_up_to_date() {
    if apply_defaults(&file()) {
        TURNED_ON_NOW.store(true, std::sync::atomic::Ordering::Relaxed);
        log("setting", "Updates install by themselves: on (turned on once by version 1.0.19 for every computer)");
    }
}

/// What the window shows.
pub fn status() -> Status {
    let auto = auto_enabled();
    let note = (auto && TURNED_ON_NOW.load(std::sync::atomic::Ordering::Relaxed)).then(|| TURNED_ON.to_owned());
    Status { current: env!("CARGO_PKG_VERSION").to_owned(), auto, just_updated: JUST_UPDATED.get().cloned().flatten(), message: note, ..Default::default() }
}

/// Written when the installer starts: the next start reads whether it finished.
fn keep_pending(pending: Option<JustUpdated>) {
    let mut stored = load_from(&file());
    if stored.pending != pending {
        stored.pending = pending;
        let _ = save_to(&file(), &stored);
    }
}

/// The version whose installer started and did not finish. It is not
/// installed by itself again, or the app would close at every start; Check
/// for updates tries it again, and a later version installs by itself.
fn unfinished_in(stored: &Stored, current: &str) -> Option<String> {
    stored.pending.as_ref().filter(|p| is_newer(&p.to, current)).map(|p| p.to.clone())
}

fn unfinished() -> Option<String> {
    unfinished_in(&load_from(&file()), env!("CARGO_PKG_VERSION"))
}

fn unfinished_message(version: &str) -> String {
    format!("Update {version} did not finish: its installer started, but did not replace this version. Security software can cause this, or a lab run on the command line. Choose Check for updates to try again, or download the newest version and run it.")
}

/// The endpoint and the public key, as tauri.conf.json carries them: one
/// source for the window (through the updater plugin) and the command line.
pub fn config() -> (String, String) {
    let conf: Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap_or_default();
    let updater = &conf["plugins"]["updater"];
    let endpoint = updater["endpoints"].get(0).and_then(Value::as_str).unwrap_or_default().to_owned();
    let pubkey = updater["pubkey"].as_str().unwrap_or_default().to_owned();
    (endpoint, pubkey)
}

/// An installer must come from this repository's release for exactly the
/// version `latest.json` announces. The signature proves the file is ours;
/// this proves it is the version it claims to be, so an old, validly signed
/// build cannot be offered as a new one.
pub fn url_matches(url: &str, version: &str) -> bool {
    let version = version.trim_start_matches('v');
    let prefix = format!("{REPO}/releases/download/v{version}/");
    url.starts_with(&prefix) && url.len() > prefix.len() && !url[prefix.len()..].contains('/') && !url.contains("..")
}

/// Newer than this build (semantic versions; anything unreadable is not newer).
pub fn is_newer(remote: &str, current: &str) -> bool {
    match (semver::Version::parse(remote.trim_start_matches('v')), semver::Version::parse(current.trim_start_matches('v'))) {
        (Ok(remote), Ok(current)) => remote > current,
        _ => false,
    }
}

const REPAIRING_LABEL: &str = "Getting this computer ready (PowerShell 7 and modules)";
const SETUP_LABEL: &str = "Set up this tenant";

/// Lab operations that would be cut off by an install: one in this window,
/// or one another app window or the command line runs.
fn busy_reason(app: &tauri::AppHandle) -> Option<String> {
    use tauri::Manager;
    let state = app.state::<crate::AppState>();
    if let Some(op) = state.busy.lock().ok().and_then(|slot| slot.clone()) {
        return Some(op.label);
    }
    if crate::computer::repairing() {
        return Some(REPAIRING_LABEL.into());
    }
    if crate::commands::labs::setting_up() {
        return Some(SETUP_LABEL.into());
    }
    crate::lablock::held_elsewhere().into_iter().next().map(|(_, held)| format!("{} (another app window or the command line)", held.label))
}

/// The .app bundle this program runs from (macOS).
fn mac_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")).map(Path::to_path_buf)
}

/// Said when the Mac app runs from the disk image, or from the read-only
/// copy macOS makes of an app opened where it was downloaded.
pub const FROM_IMAGE: &str = "Microsoft ME7 Lab Hydrator is running from the disk image or a temporary copy, not from your Applications folder. It cannot update itself there, and it disappears when the disk image closes. Quit it (Command-Q), drag Microsoft ME7 Lab Hydrator onto Applications, run the Terminal line from the install guide, then open it from Applications.";

pub(crate) fn location_problem_of(bundle: &str) -> Option<&'static str> {
    (bundle.starts_with("/Volumes/") || bundle.contains("/AppTranslocation/")).then_some(FROM_IMAGE)
}

/// macOS: why this copy of the app cannot update itself where it is.
pub fn mac_location_problem() -> Option<&'static str> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    location_problem_of(&mac_bundle()?.to_string_lossy())
}

/// macOS: replacing the app needs an administrator (a standard account
/// with the app in /Applications). `test -w` asks the system (access(2)).
pub fn mac_update_needs_admin() -> bool {
    if !cfg!(target_os = "macos") {
        return false;
    }
    let Some(bundle) = mac_bundle() else { return false };
    let Some(parent) = bundle.parent() else { return false };
    [parent, bundle.as_path()].iter().any(|p| std::process::Command::new("/bin/test").arg("-w").arg(p).status().is_ok_and(|s| !s.success()))
}

pub(crate) fn needs_admin_message(version: &str) -> String {
    format!("Version {version} is ready, but replacing the app in Applications needs an administrator on this Mac. Choose Check for updates and an administrator types their name and password, or move Microsoft ME7 Lab Hydrator once to the Applications folder in your home folder (Finder > Go > Home; make a folder named Applications if there is none): from then on updates install without a password.")
}

/// The updater for this app: endpoints and key from tauri.conf.json, plus
/// the checks above.
fn updater(app: &tauri::AppHandle) -> Result<tauri_plugin_updater::Updater, String> {
    use tauri_plugin_updater::UpdaterExt;
    use std::time::Duration;
    app.updater_builder()
        // The installer is 6 to 10 MB: a slow link may need minutes for it.
        // Only a connection that cannot open or stops sending fails early.
        .timeout(Duration::from_secs(DOWNLOAD_CAP_SECS))
        .configure_client(|client| client.connect_timeout(Duration::from_secs(CONNECT_SECS)).read_timeout(Duration::from_secs(STALL_SECS)))
        .version_comparator(|current, release| is_newer(&release.version.to_string(), &current.to_string()))
        // Windows: the installer replaces the app and this process ends at
        // once, without the app's own exit: do its cleanup here.
        .on_before_exit(|| {
            crate::control::forget();
            crate::secretclip::clear_pending();
        })
        .build()
        .map_err(|e| format!("The updater could not start: {e}"))
}

/// Looks for a newer published version. None when this one is the newest: an
/// update that did not finish was then taken back, and is forgotten.
pub async fn check(app: &tauri::AppHandle) -> Result<Option<tauri_plugin_updater::Update>, String> {
    let update = updater(app)?.check().await.map_err(|e| format!("Could not check for updates: {e}"))?;
    match update {
        Some(update) if !url_matches(update.download_url.as_str(), &update.version) => {
            let text = format!("Update {} refused: its download is not this repository's release for that version ({}).", update.version, update.download_url);
            log("refused", &text);
            Err(text)
        }
        None => {
            keep_pending(None);
            Ok(None)
        }
        other => Ok(other),
    }
}

/// Downloads, checks and installs `update`, then restarts. Takes the app's
/// operation slot first, so no run can start in this window meanwhile; the
/// command line is asked for again after the download, because the installer
/// ends every process of the app. On Windows the installer takes over and
/// this process ends inside the call.
pub async fn install(app: &tauri::AppHandle, update: tauri_plugin_updater::Update) -> Result<(), String> {
    use tauri::{Emitter, Manager};
    let state = app.state::<crate::AppState>();
    let label = format!("Installing update {}", update.version);
    {
        let mut slot = state.busy.lock().map_err(|_| "The app's operation lock is broken. Restart the app.".to_string())?;
        if let Some(running) = slot.as_ref() {
            return Err(format!("{} is still running. The update installs when it ends.", running.label));
        }
        if let Some(why) = running_elsewhere() {
            return Err(why);
        }
        if crate::computer::repairing() {
            return Err(format!("{REPAIRING_LABEL} is still running. The update installs when it ends."));
        }
        if crate::commands::labs::setting_up() {
            return Err(format!("{SETUP_LABEL} is still running. The update installs when it ends."));
        }
        let op = crate::Operation { lab_id: String::new(), kind: crate::lablock::Work::Update, label: label.clone(), started_at: chrono::Utc::now(), place: "here" };
        *slot = Some(op.clone());
        let _ = app.emit("operation", Some(op));
    }
    let release = |app: &tauri::AppHandle| {
        if let Ok(mut slot) = app.state::<crate::AppState>().busy.lock() {
            *slot = None;
        }
        let _ = app.emit("operation", Option::<crate::Operation>::None);
    };
    // The updater applies its time limit to the check only: give the
    // download its own cap (a stall still fails after STALL_SECS).
    let mut update = update;
    update.timeout = Some(std::time::Duration::from_secs(DOWNLOAD_CAP_SECS));
    let from = update.current_version.clone();
    let notes = update.body.clone().unwrap_or_default();
    log("install", &format!("{label} (from {from}): downloading {}", update.download_url));
    let before = load_from(&file()).pending;
    let version = update.version.clone();
    let progress = app.clone();
    let mut received: u64 = 0;
    let mut last_percent = 0u64;
    let downloaded = update
        .download(
            move |chunk, total| {
                received += chunk as u64;
                if let Some(total) = total.filter(|t| *t > 0) {
                    let percent = received * 100 / total;
                    if percent >= last_percent + 5 || percent == 100 {
                        last_percent = percent;
                        let _ = progress.emit("update-progress", json!({ "percent": percent }));
                    }
                }
            },
            || log("install", "Download complete; checking its signature, then installing"),
        )
        .await;
    if let (Ok(_), Some(why)) = (&downloaded, running_elsewhere()) {
        crate::control::restore();
        release(app);
        log("refused", &why);
        return Err(why);
    }
    let result = downloaded.and_then(|package| {
        keep_pending(Some(JustUpdated { from, to: version, notes }));
        update.install(package)
    });
    match result {
        Ok(()) => {
            // macOS (and Linux): the new app is in place; start it.
            log("install", &format!("Installed {}; restarting", update.version));
            app.restart();
        }
        Err(e) => {
            // Nothing was replaced and nothing closed: only what was known before stays.
            keep_pending(before);
            // The app stays open: the command line finds it again.
            crate::control::restore();
            release(app);
            let text = format!("Update {} could not be installed: {e}", update.version);
            log("failed", &text);
            Err(text)
        }
    }
}

/// At start: check, and install when nothing runs. Never interrupts a run;
/// the next start tries again. Errors only go to the log and the window's
/// update line: a failed check must never stop the app. A check or download
/// that fails (no network yet, a dropped connection) is tried again a few
/// times while the app stays open; a later try that finds the update only
/// says so, so the app never restarts by itself in the middle of your work.
/// After that, the app keeps looking every few hours while it stays open.
pub fn on_start(app: tauri::AppHandle) {
    bring_defaults_up_to_date();
    tauri::async_runtime::spawn(async move {
        take_just_updated();
        if cfg!(debug_assertions) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_secs(START_DELAY_SECS)).await;
        if let Some(version) = unfinished() {
            let text = unfinished_message(&version);
            log("failed", &text);
            report(&app, "failed", text);
        }
        if first_check(&app).await {
            return;
        }
        keep_looking(&app).await;
    });
}

fn report(app: &tauri::AppHandle, last: &str, message: String) {
    use tauri::Emitter;
    let mut status = status();
    status.last = Some(last.into());
    status.message = Some(message);
    let _ = app.emit("update-status", status);
}

/// The check at start, with its retries. True when an install took over or
/// the window shows a newer version already (nothing more to look for).
async fn first_check(app: &tauri::AppHandle) -> bool {
    if !auto_enabled() {
        log("check", "Automatic updates are off; not checking at start.");
        return false;
    }
    let stopped = unfinished();
    let mut error = match check(app).await {
        Ok(None) => {
            log("check", &format!("Up to date ({})", env!("CARGO_PKG_VERSION")));
            if stopped.is_some() {
                report(app, "up-to-date", newest_message());
            }
            return false;
        }
        // Said at start already; a later version is still looked for.
        Ok(Some(update)) if stopped.as_ref() == Some(&update.version) => return false,
        Ok(Some(update)) => {
            if let Some(reason) = busy_reason(app) {
                let text = format!("Version {} is available. Choose Check for updates when {reason} has ended; with Install updates automatically on, it installs the next time the app starts.", update.version);
                log("skipped", &text);
                report(app, "skipped", text);
                return true;
            }
            if let Some(problem) = mac_location_problem() {
                let text = format!("Version {} is available. {problem}", update.version);
                log("skipped", &text);
                report(app, "failed", text);
                return true;
            }
            // No surprise administrator prompt at start: the button asks.
            if mac_update_needs_admin() {
                let text = needs_admin_message(&update.version);
                log("skipped", &text);
                report(app, "available", text);
                return true;
            }
            match install(app, update).await {
                Ok(()) => return true,
                Err(e) => e,
            }
        }
        Err(e) => {
            log("failed", &e);
            e
        }
    };
    for (attempt, delay) in RETRY_AFTER_SECS.iter().enumerate() {
        report(app, "failed", retry_message(&error, Some(*delay)));
        tokio::time::sleep(std::time::Duration::from_secs(*delay)).await;
        // "Check for updates" in the window may be installing it already.
        if installing(app) {
            return true;
        }
        let result = check(app).await;
        // The person may have pressed Check for updates, or turned
        // automatic updates off, while this try waited or ran.
        if installing(app) {
            return true;
        }
        match result {
            Ok(None) => {
                log("check", &format!("Up to date ({}) on try {}", env!("CARGO_PKG_VERSION"), attempt + 2));
                report(app, "up-to-date", newest_message());
                return false;
            }
            Ok(Some(update)) => {
                if unfinished().as_ref() == Some(&update.version) {
                    report(app, "failed", unfinished_message(&update.version));
                    return false;
                }
                let text = available_message(&update.version, &error);
                log("available", &text);
                report(app, if install_failed(&error) { "failed" } else { "available" }, text);
                return true;
            }
            Err(e) => {
                log("failed", &format!("Try {}: {e}", attempt + 2));
                error = e;
            }
        }
    }
    report(app, "failed", retry_message(&error, None));
    false
}

/// While the app stays open: look again every `RECHECK_SECS` and say when a
/// newer version is out. Never installs by itself here, so the app does not
/// restart while someone reads or works in it.
async fn keep_looking(app: &tauri::AppHandle) {
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(RECHECK_SECS)).await;
        if installing(app) {
            return;
        }
        if !auto_enabled() {
            continue;
        }
        match check(app).await {
            // Said at start: the button tries it again.
            Ok(Some(update)) if unfinished().as_ref() == Some(&update.version) => {}
            Ok(Some(update)) if !installing(app) => {
                let text = later_message(&update.version);
                log("available", &text);
                report(app, "available", text);
                return;
            }
            Ok(Some(_)) => return,
            Ok(None) => log("check", &format!("Up to date ({}), checked while open", env!("CARGO_PKG_VERSION"))),
            // A quiet failure: the next look, or the next start, tries again.
            Err(e) => log("failed", &format!("Check while open: {e}")),
        }
    }
}

fn newest_message() -> String {
    format!("You have the newest version, {}.", env!("CARGO_PKG_VERSION"))
}

/// A newer version found while the app was open.
fn later_message(version: &str) -> String {
    format!("Version {version} is ready. Choose Check for updates to install it now (the app restarts); with Install updates automatically on, it installs the next time the app starts.")
}

fn installing(app: &tauri::AppHandle) -> bool {
    use tauri::Manager;
    app.state::<crate::AppState>().busy.lock().ok().is_some_and(|slot| slot.as_ref().is_some_and(|op| op.kind == crate::lablock::Work::Update))
}

fn install_failed(error: &str) -> bool {
    error.starts_with("Update ") && error.contains(" could not be installed")
}

/// A later try found the update: say how it gets installed, and keep an
/// install that failed in view instead of hiding it.
fn available_message(version: &str, error: &str) -> String {
    if install_failed(error) {
        format!("{error} {}", later_message(version))
    } else {
        later_message(version)
    }
}

/// The window's line after a failed try: what failed, and what happens next.
fn retry_message(error: &str, retry_in: Option<u64>) -> String {
    match retry_in {
        Some(seconds) if seconds < 60 => format!("{error} The app tries again in {seconds} seconds."),
        Some(seconds) => format!("{error} The app tries again in {} minutes.", seconds / 60),
        None => format!("{error} Choose Check for updates to try again; the newest version is also at {LATEST_PAGE}."),
    }
}

/// The window's "Check for updates": installs at once when a newer version
/// is out and nothing runs (the person chose automatic installs).
pub async fn check_now(app: &tauri::AppHandle) -> Result<Status, String> {
    let mut status = status();
    match check(app).await? {
        None => {
            log("check", &format!("Up to date ({})", status.current));
            status.last = Some("up-to-date".into());
            status.message = Some(newest_message());
            Ok(status)
        }
        Some(update) => {
            if let Some(reason) = busy_reason(app) {
                status.last = Some("skipped".into());
                status.message = Some(format!("Version {} is available. Choose Check for updates again when {reason} has ended.", update.version));
                return Ok(status);
            }
            if let Some(problem) = mac_location_problem() {
                return Err(format!("Version {} is available. {problem}", update.version));
            }
            let version = update.version.clone();
            install(app, update).await?;
            status.last = Some("installing".into());
            status.message = Some(format!("Installing {version}; the app restarts."));
            Ok(status)
        }
    }
}

/// The open app went away while `cli update` waited for it: on Windows the
/// installer has taken over.
pub fn closed_for_install(error: &str) -> bool {
    error.starts_with("The app closed the connection") || error.starts_with("The app did not answer")
}

/// `latest.json`, read directly (the command line has no window).
#[derive(Debug, Deserialize)]
pub struct Latest {
    pub version: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub platforms: std::collections::BTreeMap<String, Platform>,
}

#[derive(Debug, Deserialize)]
pub struct Platform {
    pub signature: String,
    pub url: String,
}

/// This computer's key in `latest.json` (as the updater plugin names it).
pub fn platform_key() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "aarch64") => "windows-aarch64",
        ("windows", _) => "windows-x86_64",
        ("macos", "aarch64") => "darwin-aarch64",
        ("macos", _) => "darwin-x86_64",
        _ => "linux-x86_64",
    }
}

pub async fn fetch_latest(client: &reqwest::Client) -> Result<Latest, String> {
    let (endpoint, _) = config();
    let response = client.get(&endpoint).send().await.map_err(|e| format!("Could not reach {endpoint}: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("{endpoint} answered {}.", response.status()));
    }
    response.json::<Latest>().await.map_err(|e| format!("{endpoint} is not a valid update file: {e}"))
}

/// The same check the updater plugin makes: a minisign signature by the
/// project's key over the exact bytes.
pub fn verify(bytes: &[u8], signature_b64: &str, pubkey_b64: &str) -> Result<(), String> {
    use base64::Engine;
    let decode = |text: &str| -> Result<String, String> {
        let raw = base64::engine::general_purpose::STANDARD.decode(text.trim()).map_err(|e| format!("Not base64: {e}"))?;
        String::from_utf8(raw).map_err(|_| "Not text.".to_string())
    };
    let key = minisign_verify::PublicKey::decode(&decode(pubkey_b64)?).map_err(|e| format!("The app's update key is unreadable: {e}"))?;
    let signature = minisign_verify::Signature::decode(&decode(signature_b64)?).map_err(|e| format!("The update's signature is unreadable: {e}"))?;
    key.verify(bytes, &signature, true).map_err(|_| "The download is not signed with the project's update key. Nothing was installed.".to_string())
}

/// The version a verified signature was made for must be the one announced
/// (the Tauri build writes `version:<v>` into the signed trusted comment).
pub fn signed_for(signature_b64: &str, version: &str) -> Result<(), String> {
    use base64::Engine;
    let raw = base64::engine::general_purpose::STANDARD.decode(signature_b64.trim()).map_err(|e| format!("Not base64: {e}"))?;
    let text = String::from_utf8(raw).map_err(|_| "Not text.".to_string())?;
    let signature = minisign_verify::Signature::decode(&text).map_err(|e| format!("The update's signature is unreadable: {e}"))?;
    let signed = signature.trusted_comment().split('\t').find_map(|f| f.strip_prefix("version:")).map(str::to_owned);
    match signed {
        Some(v) if v.trim_start_matches('v') == version.trim_start_matches('v') => Ok(()),
        Some(v) => Err(format!("The update was signed for version {v}, not {version}. Nothing was installed.")),
        None => Err("The update's signature does not name its version. Nothing was installed.".into()),
    }
}

/// Why no update installs now: an operation in another process of the app,
/// which the installer would end.
fn running_elsewhere() -> Option<String> {
    let (_, held) = crate::lablock::held_elsewhere().into_iter().next()?;
    Some(format!("{} is still running in another app window or on the command line. The update installs when it ends.", held.label))
}

/// `cli update` without the window (Windows): download, check the signature,
/// start the installer unattended and end, so it can replace this program.
pub async fn install_headless(client: &reqwest::Client, latest: &Latest) -> Result<String, String> {
    let platform = latest.platforms.get(platform_key()).ok_or_else(|| format!("Version {} has no update for {}.", latest.version, platform_key()))?;
    if !url_matches(&platform.url, &latest.version) {
        return Err(format!("Update {} refused: its download is not this repository's release for that version.", latest.version));
    }
    if !cfg!(windows) {
        return Err("On a Mac, updates install from the app window: open the app (it installs them when it starts), or choose Check for updates in its App settings.".into());
    }
    let (_, pubkey) = config();
    log("install", &format!("Command line: downloading {}", platform.url));
    let bytes = client.get(&platform.url).send().await.and_then(|r| r.error_for_status()).map_err(|e| format!("Download failed: {e}"))?.bytes().await.map_err(|e| format!("Download failed: {e}"))?;
    verify(&bytes, &platform.signature, &pubkey)?;
    signed_for(&platform.signature, &latest.version)?;
    let path = std::env::temp_dir().join(format!("ME7-Lab-Hydrator-{}-setup.exe", latest.version));
    std::fs::write(&path, &bytes).map_err(|e| format!("Could not save the installer: {e}"))?;
    if let Some(why) = running_elsewhere() {
        return Err(why);
    }
    keep_pending(Some(JustUpdated { from: env!("CARGO_PKG_VERSION").into(), to: latest.version.clone(), notes: latest.notes.clone() }));
    // /P passive (progress only), /UPDATE keeps settings; no /R: the user starts the app.
    std::process::Command::new(&path).args(["/P", "/UPDATE"]).spawn().map_err(|e| {
        keep_pending(None);
        format!("Could not start the installer: {e}")
    })?;
    log("install", &format!("Command line: installer for {} started", latest.version));
    Ok(format!("Installing {} (signature checked). The installer finishes in under a minute; then open the app.", latest.version))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mac_app_run_from_the_disk_image_says_how_to_install_it() {
        assert_eq!(location_problem_of("/Volumes/Microsoft ME7 Lab Hydrator/Microsoft ME7 Lab Hydrator.app"), Some(FROM_IMAGE));
        assert_eq!(location_problem_of("/private/var/folders/x/T/AppTranslocation/ABC/d/Microsoft ME7 Lab Hydrator.app"), Some(FROM_IMAGE));
        assert_eq!(location_problem_of("/Applications/Microsoft ME7 Lab Hydrator.app"), None);
        assert_eq!(location_problem_of("/Users/a/Applications/Microsoft ME7 Lab Hydrator.app"), None);
        assert!(needs_admin_message("1.2.3").contains("Applications folder in your home folder"));
    }

    #[test]
    fn only_this_repositorys_release_for_the_announced_version_is_accepted() {
        let good = format!("{REPO}/releases/download/v0.3.34/ME7-Lab-Hydrator-0.3.34-windows-x64-setup.exe");
        assert!(url_matches(&good, "0.3.34"));
        assert!(url_matches(&good, "v0.3.34"));
        assert!(!url_matches(&good, "0.3.35"), "an old build offered as a newer version");
        assert!(!url_matches(&format!("{REPO}/releases/download/v0.3.34/"), "0.3.34"));
        assert!(!url_matches(&format!("{REPO}/releases/download/v0.3.34/../v0.3.20/x.exe"), "0.3.34"));
        assert!(!url_matches("https://github.com/someone/else/releases/download/v0.3.34/x.exe", "0.3.34"));
        assert!(!url_matches(&format!("{REPO}/releases/download/v0.3.34.evil/x.exe"), "0.3.34"));
        assert!(!url_matches("http://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/download/v0.3.34/x.exe", "0.3.34"));
    }

    #[test]
    fn a_failed_try_says_when_the_next_one_is() {
        assert!(retry_message("Could not check for updates: offline.", Some(30)).ends_with("tries again in 30 seconds."));
        assert!(retry_message("x", Some(120)).ends_with("tries again in 2 minutes."));
        assert!(retry_message("x", None).contains("Check for updates") && retry_message("x", None).contains(LATEST_PAGE));
        let mut total = 0;
        for delay in RETRY_AFTER_SECS {
            assert!(delay >= 30, "never hammers the server");
            total += delay;
        }
        assert!(total <= 10 * 60, "all tries end within minutes of the start");
        assert!(LATEST_PAGE.starts_with(REPO));
    }

    #[test]
    fn a_later_try_keeps_a_failed_install_in_view() {
        let failed = "Update 1.0.13 could not be installed: signature.";
        let text = available_message("1.0.13", failed);
        assert!(text.starts_with(failed) && text.contains("Version 1.0.13 is ready"), "{text}");
        assert!(install_failed(failed));
        let text = available_message("1.0.13", "Could not check for updates: offline");
        assert!(text.starts_with("Version 1.0.13 is ready") && text.contains("with Install updates automatically on"), "true with the setting on or off: {text}");
    }

    /// An installer that starts and then fails ends the app without a word:
    /// the next start says so instead of closing for the same one again.
    #[test]
    fn an_update_whose_installer_did_not_finish_is_not_installed_by_itself_again() {
        let stored = |to: &str| Stored { pending: Some(JustUpdated { from: "1.0.57".into(), to: to.into(), notes: String::new() }), ..Stored::default() };
        assert_eq!(unfinished_in(&stored("1.0.58"), "1.0.57").as_deref(), Some("1.0.58"));
        assert_eq!(unfinished_in(&stored("1.0.58"), "1.0.58"), None, "installed");
        assert_eq!(unfinished_in(&stored("1.0.58"), "1.0.59"), None, "a newer one was installed by hand");
        assert_eq!(unfinished_in(&Stored::default(), "1.0.57"), None);
        let source = include_str!("updater.rs");
        let (install, remember) = (source.find("let downloaded = update").unwrap(), source.find("keep_pending(Some(").unwrap());
        assert!(install < remember, "an app closed during the download has no unfinished installer");
    }

    #[test]
    fn the_app_closing_for_the_installer_is_not_a_failure() {
        assert!(closed_for_install("The app closed the connection before answering."));
        assert!(closed_for_install("The app did not answer: connection refused"));
        assert!(!closed_for_install("Update 0.3.34 could not be installed: signature"));
    }

    #[test]
    fn only_a_newer_version_is_installed() {
        assert!(is_newer("0.3.34", "0.3.33"));
        assert!(is_newer("0.4.0", "0.3.99"));
        assert!(!is_newer("0.3.33", "0.3.33"));
        assert!(!is_newer("0.3.20", "0.3.33"));
        assert!(!is_newer("garbage", "0.3.33"));
    }

    #[test]
    fn the_setting_defaults_to_on_and_the_notice_shows_once_for_the_new_version() {
        let dir = std::env::temp_dir().join(format!("e7lab-updates-{}", std::process::id()));
        let path = dir.join("updates.json");
        let _ = std::fs::remove_file(&path);
        assert!(load_from(&path).auto, "automatic updates are on by default");
        save_to(&path, &Stored { auto: false, pending: Some(JustUpdated { from: "0.3.33".into(), to: "0.3.34".into(), notes: "n".into() }), defaults: DEFAULTS }).unwrap();
        let back = load_from(&path);
        assert!(!back.auto);
        assert_eq!(back.pending.unwrap().to, "0.3.34");
        std::fs::write(&path, "{ not json").unwrap();
        assert!(load_from(&path).auto, "a damaged file falls back to the default");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn automatic_updates_are_turned_on_once_for_a_computer_that_had_them_off() {
        let dir = std::env::temp_dir().join(format!("e7lab-update-defaults-{}", std::process::id()));
        let path = dir.join("updates.json");
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!apply_defaults(&path), "no file: nothing to change, the default is on");
        std::fs::create_dir_all(&dir).unwrap();
        // A file saved by 1.0.18 or older, with updates off and an update pending.
        std::fs::write(&path, r#"{ "auto": false, "pending": { "from": "1.0.17", "to": "1.0.18", "notes": "n" } }"#).unwrap();
        assert!(apply_defaults(&path), "off before 1.0.19: turned on, and the window says so");
        let back = load_from(&path);
        assert!(back.auto && back.defaults == DEFAULTS);
        assert_eq!(back.pending.unwrap().to, "1.0.18", "the pending notice is kept");
        assert!(!apply_defaults(&path), "only once");
        // The person turns them off again: that sticks at every later start.
        save_to(&path, &Stored { auto: false, pending: None, defaults: DEFAULTS }).unwrap();
        assert!(!apply_defaults(&path));
        assert!(!load_from(&path).auto);
        // An old file with updates on: brought up to date without a note.
        std::fs::write(&path, r#"{ "auto": true }"#).unwrap();
        assert!(!apply_defaults(&path));
        assert_eq!(load_from(&path).defaults, DEFAULTS);
        assert!(TURNED_ON.contains("Install updates automatically"), "the note names the switch in the window");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_version_found_while_open_waits_for_the_next_start_or_the_button() {
        let text = later_message("1.0.20");
        assert!(text.contains("1.0.20") && text.contains("next time the app starts") && text.contains("Check for updates"), "{text}");
    }

    #[test]
    fn the_app_carries_the_projects_update_key_and_the_release_endpoint() {
        let (endpoint, pubkey) = config();
        assert_eq!(endpoint, format!("{REPO}/releases/latest/download/latest.json"));
        use base64::Engine;
        let key = String::from_utf8(base64::engine::general_purpose::STANDARD.decode(&pubkey).expect("pubkey is base64")).unwrap();
        assert!(key.starts_with("untrusted comment: minisign public key:"), "{key}");
        assert!(minisign_verify::PublicKey::decode(&key).is_ok());
        let conf: Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(conf["plugins"]["updater"]["requireSignedVersion"], json!(true), "a signature must name its version");
    }

    #[test]
    fn a_signature_by_the_key_is_accepted_and_changed_bytes_are_not() {
        // A throwaway key pair (not the project's) and its signature over "hello\n".
        let pubkey = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IEE4NkRENjc5RDI4NEFDOEUKUldTT3JJVFNlZFp0cUNWYVBPU0ExQ0tMME1iWk1wcU55MVdwUDhYek9oSUFxT1o4Qm5FMDRERzIK";
        let signature = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVTT3JJVFNlZFp0cVBDay80L1l1TXQ2OUpsWGxxc091MmxhR1BVdm52am9xR2FDdmpoN0wrckJSWlJONE5iZGljNnN1RnJvaVBQQ1dNUTNQY0I1STAyTkw1WVF2cVZhTndJPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk3MTYyMjA2CWZpbGU6ZgpXU1dvZFAyUC82UTQ5Z3prSWtsL29DOXJVL2UxTTNGQWpORW1xVGJhUi9XQ1Q0TnlXNzV5NUFIWHFZQUpaaGxOWkZzSE9QY0QzTHA4eVQ5dVRmWVlBUT09Cg==";
        assert!(verify(b"hello\n", signature, pubkey).is_ok());
        assert!(verify(b"hello!\n", signature, pubkey).is_err());
    }

    #[test]
    fn a_signature_must_name_the_announced_version() {
        // The real signature of the 0.3.33 Mac update package (public, from latest.json).
        let with_version = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVSMmNoakgvcHNsNDZ1b1BPU25iTE5WSkRDSk1pWFVlMkV5bG5VbmtscEVMam9JeGlvUEtRbFVCbStmd3p0Y1VsTVBaNmFGSVlkWFJEWjR5Q0N5U2FjNmEvTldjSjA2UmdjPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk3MTYzNjU0CWZpbGU6RTcgTGFiIEh5ZHJhdG9yLmFwcC50YXIuZ3oJdmVyc2lvbjowLjMuMzMKS3ZSbEszaUMxa1cwcnZsVExDR0tYUVo4V2Y0Mk5INjIyTU5RQTEwYWF6STNPaGtOYXJNM0t4ZmFCU1RYajAxU3orS0RPSmVTODdUaTFaaXcyN1V4QXc9PQo=";
        assert!(signed_for(with_version, "0.3.33").is_ok());
        assert!(signed_for(with_version, "0.3.40").unwrap_err().contains("signed for version 0.3.33"));
        let without = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVTT3JJVFNlZFp0cVBDay80L1l1TXQ2OUpsWGxxc091MmxhR1BVdm52am9xR2FDdmpoN0wrckJSWlJONE5iZGljNnN1RnJvaVBQQ1dNUTNQY0I1STAyTkw1WVF2cVZhTndJPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk3MTYyMjA2CWZpbGU6ZgpXU1dvZFAyUC82UTQ5Z3prSWtsL29DOXJVL2UxTTNGQWpORW1xVGJhUi9XQ1Q0TnlXNzV5NUFIWHFZQUpaaGxOWkZzSE9QY0QzTHA4eVQ5dVRmWVlBUT09Cg==";
        assert!(signed_for(without, "0.3.33").is_err());
    }

    #[test]
    fn a_signature_from_another_key_is_refused() {
        let (_, pubkey) = config();
        // A real minisign signature, made with a throwaway key that is not the project's.
        let other = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVTT3JJVFNlZFp0cVBDay80L1l1TXQ2OUpsWGxxc091MmxhR1BVdm52am9xR2FDdmpoN0wrckJSWlJONE5iZGljNnN1RnJvaVBQQ1dNUTNQY0I1STAyTkw1WVF2cVZhTndJPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk3MTYyMjA2CWZpbGU6ZgpXU1dvZFAyUC82UTQ5Z3prSWtsL29DOXJVL2UxTTNGQWpORW1xVGJhUi9XQ1Q0TnlXNzV5NUFIWHFZQUpaaGxOWkZzSE9QY0QzTHA4eVQ5dVRmWVlBUT09Cg==";
        let err = verify(b"hello\n", other, &pubkey).unwrap_err();
        assert!(err.contains("not signed with the project's update key"), "{err}");
    }

    #[test]
    fn platform_keys_match_what_the_release_publishes() {
        let release = include_str!("../../scripts/latest-json.mjs");
        for key in ["windows-x86_64", "windows-aarch64", "darwin-aarch64"] {
            assert!(release.contains(key), "latest.json does not carry {key}");
        }
        assert!(["windows-x86_64", "windows-aarch64", "darwin-aarch64", "darwin-x86_64", "linux-x86_64"].contains(&platform_key()));
    }

    /// Code signing changes the installer's bytes, so the update signature is
    /// made afterwards, bound to the version (requireSignedVersion), and only
    /// in the job that compiles nothing.
    #[test]
    fn updates_are_signed_after_the_build_by_the_only_job_that_holds_the_key() {
        let release = include_str!("../../.github/workflows/release.yml");
        let signpath = release.find("signpath/github-action-submit-signing-request@").expect("SignPath step");
        let job = release.find("\n  sign-updates:").expect("job sign-updates");
        let end = job + release[job..].find("\n  windows-universal:").expect("the next job");
        assert!(job > signpath && release[job..end].contains("needs: build"), "the update is signed after the code signing");
        assert!(release[job..end].contains("npx tauri signer sign --app-version \"$version\"") && release[job..end].contains("npm ci --ignore-scripts"));
        assert_eq!(release.matches("secrets.TAURI_SIGNING_PRIVATE_KEY").count(), release[job..end].matches("secrets.TAURI_SIGNING_PRIVATE_KEY").count(), "no other job holds the update key");
        let pin = &release[signpath + "signpath/github-action-submit-signing-request@".len()..][..40];
        assert!(pin.chars().all(|c| c.is_ascii_hexdigit()), "the third-party action is pinned to a commit");
        assert!(release.contains("pattern: \"[wm]*\""), "the copies handed to SignPath are not published");
        assert!(release.contains("if: startsWith(matrix.name, 'windows-') && env.SIGNPATH_READY == 'true'"), "signing waits for its settings");
    }
}
