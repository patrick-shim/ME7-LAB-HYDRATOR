//! Gets the computer's optional extras ready: PowerShell 7 and the PowerShell
//! modules the Purview check uses (installer/prereqs.ps1). The Windows installer runs
//! the same script after it installs the app (installer/installer.nsi);
//! `cli prereqs` runs it again, on Windows or a Mac.

use serde_json::Value;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

pub const SCRIPT: &str = include_str!("../installer/prereqs.ps1");
const TIMEOUT: Duration = Duration::from_secs(20 * 60);

/// The app window's handle (Windows), set when the window opens. The
/// script's administrator prompt for PowerShell 7 is owned by it, so the
/// prompt comes to the front instead of waiting as a flashing taskbar button.
pub static OWNER_WINDOW: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// Lets the next window (the administrator prompt, a sign-in) come to the front: only
/// the app in the foreground can hand that on.
#[cfg(windows)]
pub(crate) fn allow_next_window_to_front() {
    #[link(name = "user32")]
    extern "system" {
        fn AllowSetForegroundWindow(process: u32) -> i32;
    }
    // SAFETY: plain Win32 call; ASFW_ANY is (DWORD)-1.
    unsafe {
        AllowSetForegroundWindow(u32::MAX);
    }
}

/// The script's result line.
pub(crate) fn parse(stdout: &str) -> Option<Value> {
    stdout.lines().rev().find_map(|line| line.trim().strip_prefix("ME7LAB-RESULT:")).and_then(|json| serde_json::from_str(json).ok())
}

/// The shell that runs the script. On Windows that is Windows PowerShell,
/// which every PC has, so the script can install PowerShell 7 itself.
fn shells() -> Vec<String> {
    if cfg!(windows) {
        vec!["powershell.exe".to_owned()]
    } else {
        crate::bootstrap::shells()
    }
}

/// Runs the script. `progress` receives each step it reports.
pub async fn run<F>(check_only: bool, skip_powershell: bool, mut progress: F) -> Result<Value, String>
where
    F: FnMut(String) + Send,
{
    let dir = std::env::temp_dir().join(format!("me7lab-prereqs-{}", uuid::Uuid::new_v4().simple()));
    tokio::fs::create_dir_all(&dir).await.map_err(|_| "Could not create a temporary folder for the PowerShell check.")?;
    let script = dir.join("prereqs.ps1");
    tokio::fs::write(&script, SCRIPT).await.map_err(|_| "Could not write the PowerShell check script.")?;
    let mut outcome = Err(if cfg!(windows) {
        "Windows PowerShell did not start.".to_owned()
    } else {
        format!("PowerShell 7 is not installed. {} In the app, open Readiness, choose Check this computer, then Fix everything (it installs Microsoft's signed PowerShell 7 package; macOS asks for an administrator's name and password). Or download the Apple silicon package (osx-arm64.pkg) from {} and open it, or with Homebrew run: brew install powershell. Then run this again.", crate::computer::PWSH_PURPOSE, crate::computer::PWSH_DOWNLOAD_PAGE)
    });
    // Set while the last word from PowerShell 7's install was "approve".
    let mut waiting_for_approval = false;
    #[cfg(windows)]
    if !check_only {
        allow_next_window_to_front();
    }
    let mut spawn_error = None;
    for shell in shells() {
        let mut command = Command::new(&shell);
        command.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"]).arg(&script);
        if check_only {
            command.arg("-CheckOnly");
        }
        if skip_powershell {
            command.arg("-SkipPowerShell");
        }
        command.env("NO_COLOR", "1").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        let owner = OWNER_WINDOW.load(std::sync::atomic::Ordering::Relaxed);
        if owner != 0 {
            command.env("ME7LAB_OWNER_HWND", owner.to_string());
        }
        // The window's computer check runs this on every start: no console
        // window may flash up.
        #[cfg(windows)]
        command.creation_flags(crate::bootstrap::CREATE_NO_WINDOW);
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(e) => {
                spawn_error = Some(e);
                continue;
            }
        };
        let stdout = child.stdout.take().expect("piped stdout");
        // Error output tells a policy refusal from a script that ran and failed.
        let stderr = child.stderr.take().expect("piped stderr");
        let errors = tokio::spawn(async move {
            // Bytes, not text: a refusal printed before the script sets UTF-8
            // comes in the console's code page. Read to the end, past the cap.
            let mut text = String::new();
            let mut reader = BufReader::new(stderr);
            let mut raw = Vec::new();
            loop {
                raw.clear();
                match reader.read_until(b'\n', &mut raw).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                if text.len() < 16_000 {
                    text.push_str(String::from_utf8_lossy(&raw).trim_end());
                    text.push('\n');
                }
            }
            text
        });
        let mut reader_in = BufReader::new(stdout);
        let mut result = None;
        let reader = async {
            // Read bytes, not text: Windows PowerShell may print a line in the
            // console's code page, and one such line must not end the reading.
            let mut raw = Vec::new();
            loop {
                raw.clear();
                match reader_in.read_until(b'\n', &mut raw).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                let text = String::from_utf8_lossy(&raw);
                let line = text.trim();
                if line.starts_with("ME7LAB-RESULT:") {
                    result = parse(line);
                } else if !line.is_empty() {
                    if line.contains("\"id\":\"powershell\"") {
                        waiting_for_approval = line.contains("Approve the Windows prompt");
                    }
                    progress(line.to_owned());
                }
            }
        };
        let finished = tokio::time::timeout(TIMEOUT, async {
            reader.await;
            child.wait().await
        })
        .await;
        let errors = if finished.is_ok() { errors.await.unwrap_or_default() } else { String::new() };
        outcome = match finished {
            Err(_) if waiting_for_approval => Err("The Windows approval prompt for PowerShell 7 was not answered (look for a flashing shield on the taskbar). PowerShell 7 is optional: choose Install on its row to ask again, or carry on without it.".into()),
            Err(_) => Err("The computer check took longer than 20 minutes (a slow network can cause this). Choose Check again.".into()),
            Ok(_) if result.is_none() && crate::bootstrap::script_policy_block(&errors) => Err(crate::bootstrap::script_policy_message("the check of the optional PowerShell extras", crate::bootstrap::OPTIONAL_ONLY)),
            Ok(_) => result.ok_or_else(|| "The computer check did not finish: PowerShell gave no answer (security software sometimes blocks it). Choose Check again. If it keeps failing, ask your IT team to allow PowerShell to run.".to_owned()),
        };
        break;
    }
    let _ = tokio::fs::remove_dir_all(&dir).await;
    // On Windows, PowerShell that cannot start is never "not found": it is
    // always in Windows, so a policy (AppLocker or Application Control) blocks it.
    if let (Err(_), Some(e)) = (&outcome, spawn_error) {
        if cfg!(windows) {
            outcome = Err(crate::bootstrap::spawn_refusal(&e));
        }
    }
    outcome
}

/// One line for a person: what is ready and what is not. Tenant setup runs
/// inside the app, so PowerShell 7 and the modules are optional extras on
/// every platform: only WebView2 (on Windows) and a finished check decide
/// readiness.
pub(crate) fn summary(result: &Value, windows: bool) -> (bool, String) {
    let powershell = result["powershell"].as_str().unwrap_or("");
    let mut ready = true;
    let mut parts = vec![format!("PowerShell 7: {}", if powershell.is_empty() { "not checked" } else { powershell })];
    // The window needs WebView2 on Windows.
    if windows {
        let webview2 = result["webview2"].as_str().unwrap_or("");
        if matches!(webview2, "missing" | "failed") {
            ready = false;
        }
        if !webview2.is_empty() {
            parts.push(format!("WebView2: {webview2}"));
        }
    }
    // The modules are optional: tenant setup and the Purview check work
    // without them, so they are reported but do not decide readiness.
    match result["modules"].as_object() {
        Some(modules) => {
            for (name, state) in modules {
                let state = state.as_str().unwrap_or("");
                let optional = if matches!(state, "present" | "installed") { "" } else { " (optional)" };
                parts.push(format!("{name}: {state}{optional}"));
            }
        }
        None => ready = false,
    }
    (ready, parts.join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pwsh() -> Option<String> {
        crate::bootstrap::shells().into_iter().find(|shell| std::process::Command::new(shell).args(["-NoProfile", "-Command", "exit 0"]).output().is_ok())
    }

    #[test]
    fn the_installer_runs_the_script_and_never_prompts_when_unattended() {
        let nsi = include_str!("../installer/installer.nsi");
        assert!(nsi.contains("$INSTDIR\\prereqs.ps1\" -SkipPowerShell"), "silent and passive installs skip the PowerShell 7 install");
        assert!(nsi.contains("${OrIf} ${Silent}"));
        let conf: Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(conf["bundle"]["resources"]["installer/prereqs.ps1"], "prereqs.ps1", "the script is installed next to the app");
    }

    #[test]
    fn the_script_installs_only_from_microsoft_and_the_gallery_with_fallbacks() {
        for module in ["Microsoft.Graph.Authentication", "ExchangeOnlineManagement"] {
            assert!(SCRIPT.contains(&format!("'{module}'")), "{module}");
        }
        assert!(SCRIPT.contains("O=Microsoft Corporation"), "the downloaded installer must be signed by Microsoft");
        assert!(SCRIPT.contains("tools/metadata.json"), "a lookup without the API rate limit");
        assert!(SCRIPT.contains("--id Microsoft.PowerShell --exact --source winget"), "winget as the last resort");
        assert!(SCRIPT.contains("-Scope CurrentUser") && !SCRIPT.contains("-Scope AllUsers"));
        assert!(SCRIPT.contains("exit 0") && !SCRIPT.contains("exit 1"), "the install never fails because of this check");
        assert!(SCRIPT.contains("ME7LAB-RESULT:"));
    }

    #[test]
    fn summary_says_what_is_missing() {
        let ready: Value = serde_json::json!({"powershell": "7.6.11", "modules": {"A": "present", "B": "installed"}});
        assert!(summary(&ready, false).0);
        let blocked: Value = serde_json::json!({"powershell": "7.6.11", "modules": {"A": "failed"}});
        assert_eq!(summary(&blocked, true), (true, "PowerShell 7: 7.6.11; A: failed (optional)".to_owned()), "a blocked Gallery does not make the PC not ready");
        assert!(!summary(&serde_json::json!({"powershell": "7.6.11"}), true).0, "no result for the modules: the check did not finish");
        let no_pwsh = serde_json::json!({"powershell": "missing", "modules": {"A": "present"}});
        assert!(summary(&no_pwsh, true).0, "PowerShell 7 is optional on Windows");
        assert!(summary(&no_pwsh, false).0, "PowerShell 7 is optional on a Mac too: tenant setup runs in the app");
        let no_webview = serde_json::json!({"powershell": "", "webview2": "missing", "modules": {}});
        assert!(!summary(&no_webview, true).0, "the window cannot open without WebView2");
    }

    /// Runs the real script with -CheckOnly: it reports and installs nothing.
    #[test]
    fn a_check_only_run_reports_every_module_and_changes_nothing() {
        let Some(shell) = pwsh() else {
            eprintln!("PowerShell not found; skipped");
            return;
        };
        let dir = std::env::temp_dir().join(format!("e7lab-prereqs-test-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("prereqs.ps1");
        std::fs::write(&script, SCRIPT).unwrap();
        let out = std::process::Command::new(&shell).args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"]).arg(&script).arg("-CheckOnly").output().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{text}");
        let result = parse(&text).unwrap_or_else(|| panic!("no result: {text}"));
        assert!(!result["powershell"].as_str().unwrap_or("").is_empty(), "{text}");
        for module in ["Microsoft.Graph.Authentication", "ExchangeOnlineManagement"] {
            assert!(matches!(result["modules"][module].as_str(), Some("present" | "missing")), "{text}");
        }
        assert!(!text.contains("\"state\":\"installed\"") && !text.contains("\"state\":\"installing\""), "a check installs nothing: {text}");
    }

    /// One Windows installer for both chips, built from the two per-chip
    /// setups; installed apps keep updating with the setup for their own chip.
    #[test]
    fn the_release_makes_one_windows_installer_for_both_chips() {
        let release = include_str!("../../.github/workflows/release.yml");
        assert!(release.contains("windows-universal:") && release.contains("needs: [check, build, sign-updates, windows-universal, install-test]"), "the release waits for the combined installer");
        assert!(release.contains("src-tauri/installer/universal.nsi") && release.contains("/DX64_SETUP=") && release.contains("/DARM64_SETUP="), "the combined installer is built from both setups");
        assert!(release.contains("ME7-Lab-Hydrator-windows-setup.exe"), "the release notes offer the one Windows file");
        let latest = include_str!("../../scripts/latest-json.mjs");
        assert!(latest.contains("windows-x64-setup.exe") && latest.contains("windows-arm64-setup.exe") && !latest.contains("windows-setup.exe`"), "updates stay per chip");
    }

    /// macOS calls a downloaded app with no bundle signature "damaged".
    #[test]
    fn the_mac_app_is_signed_ad_hoc_and_the_release_checks_it() {
        let conf: Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(conf["bundle"]["macOS"]["signingIdentity"], "-");
        let release = include_str!("../../.github/workflows/release.yml");
        assert!(release.contains("codesign --verify --deep --strict"));
        assert!(release.contains("Signature=adhoc"));
    }
}
