//! Read-only Purview and audit checks through Exchange Online and Security &
//! Compliance PowerShell, which have no REST read. The app passes its own
//! delegated tokens (never on the command line, never printed), and the
//! script limits each session to the Get-* cmdlets it uses.

use crate::api::{ApiError, ApiResponse, Audience, TokenSource};
use serde_json::Value;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

pub const SCRIPT: &str = include_str!("../templates/purview-read.ps1");
/// How long one Purview PowerShell read may run (module install, two sign-ins, the reads).
pub const TIMEOUT_SECS: u64 = 240;
const TIMEOUT: Duration = Duration::from_secs(TIMEOUT_SECS);

/// The way around a script policy for the Purview step: its portal
/// instructions, which need no script on this PC.
pub const POLICY_INSTEAD: &str = "Do the Purview step's setup tasks in the Purview portal yourself (the step lists them), then choose I've done it.";

/// A tenant domain: letters, digits, dots and hyphens only.
pub(crate) fn valid_org(org: &str) -> bool {
    !org.is_empty() && org.len() < 254 && org.contains('.') && org.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
}

/// The script's result line.
pub(crate) fn parse(stdout: &str) -> Option<Value> {
    stdout.lines().rev().find_map(|line| line.trim().strip_prefix("ME7LAB-RESULT:")).and_then(|json| serde_json::from_str(json).ok())
}

pub async fn read(tokens: &dyn TokenSource, org: &str) -> Result<ApiResponse, ApiError> {
    if !valid_org(org) {
        return Err(ApiError::Failed("The tenant domain is not valid for a Purview read.".into()));
    }
    let exchange = tokens.token(Audience::Exchange).await?;
    let compliance = tokens.token(Audience::Compliance).await?;
    let dir = std::env::temp_dir().join(format!("me7lab-purview-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).map_err(|_| ApiError::Failed("Could not prepare the Purview check.".into()))?;
    // Also when nobody waits for the answer any more and this read is dropped.
    let dir = Folder(dir);
    let script = dir.0.join("purview-read.ps1");
    std::fs::write(&script, SCRIPT).map_err(|_| ApiError::Failed("Could not prepare the Purview check.".into()))?;
    let mut result = Err(ApiError::Failed("PowerShell was not found, so the Purview settings could not be read.".into()));
    for shell in crate::bootstrap::shells() {
        let mut command = Command::new(shell);
        command
            .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(&script)
            .arg("-Organization")
            .arg(org)
            .env("NO_COLOR", "1")
            .env("ME7LAB_EXCHANGE_TOKEN", &exchange)
            .env("ME7LAB_COMPLIANCE_TOKEN", &compliance)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        // The plan read and the 20-second check of a portal step run this
        // while you work: it must never open a window.
        #[cfg(windows)]
        command.creation_flags(crate::bootstrap::CREATE_NO_WINDOW);
        let child = command.spawn();
        let Ok(child) = child else { continue };
        // A shell that gave no result (it could not start, or its policy
        // refused the script) is not the last word: the read changes nothing,
        // so the next shell (Windows PowerShell after PowerShell 7) tries it.
        result = match tokio::time::timeout(TIMEOUT, child.wait_with_output()).await {
            Err(_) => {
                result = Err(ApiError::Failed("The Purview check took longer than four minutes.".into()));
                break;
            }
            Ok(Err(_)) => Err(ApiError::Failed("The Purview check could not run.".into())),
            Ok(Ok(output)) => match parse(&String::from_utf8_lossy(&output.stdout)) {
                Some(body) => {
                    result = Ok(ApiResponse { status: 200, body, ..Default::default() });
                    break;
                }
                None if crate::bootstrap::script_policy_block(&String::from_utf8_lossy(&output.stderr)) => Err(ApiError::failed(crate::bootstrap::script_policy_message("the Purview check", POLICY_INSTEAD))),
                None => Err(ApiError::Failed("The Purview check gave no result.".into())),
            },
        };
    }
    result
}

/// A folder that is deleted with this value.
struct Folder(std::path::PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_domain_reaches_the_command_line() {
        assert!(valid_org("contoso.onmicrosoft.com"));
        for bad in ["", "contoso", "a.com; Set-Thing", "a.com -X", "a.com`b", "$env:x.com"] {
            assert!(!valid_org(bad), "{bad}");
        }
    }

    #[test]
    fn reads_the_result_line_and_never_runs_a_set_cmdlet() {
        let body = parse("noise\nME7LAB-RESULT:{\"audit\":true,\"policies\":[]}\n").unwrap();
        assert_eq!(body["audit"], true);
        for line in SCRIPT.lines().filter(|l| !l.trim_start().starts_with('#')) {
            for verb in ["Set-", "New-", "Remove-", "Enable-", "Disable-"] {
                assert!(!line.contains(verb) || line.contains("Disconnect-"), "write cmdlet in purview-read.ps1: {line}");
            }
        }
        assert!(!SCRIPT.contains("Write-Output $env:") && !SCRIPT.contains("Write-Host"), "tokens are never printed");
        // The direct reads name only Get-* cmdlets.
        for line in SCRIPT.lines().filter(|l| l.contains("Invoke-AdminCmdlet $")) {
            assert!(line.contains("'Get-"), "the direct read runs a cmdlet that is not Get-*: {line}");
        }
    }

    /// Without the module, or with one Microsoft did not sign, the script
    /// still reads the audit setting and the policies through the admin
    /// services. It never installs a module: its process holds the admin's
    /// tokens. And the tokens are never printed.
    #[test]
    fn reads_purview_without_the_module() {
        let shells: Vec<String> = crate::bootstrap::shells().into_iter().filter(|shell| std::process::Command::new(shell).args(["-NoProfile", "-Command", "exit 0"]).output().is_ok()).collect();
        if shells.is_empty() {
            eprintln!("PowerShell not found; skipped");
            return;
        }
        let dir = std::env::temp_dir().join(format!("e7lab-purview-test-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("purview-read.ps1");
        let mock = dir.join("mock.ps1");
        std::fs::write(&script, SCRIPT).unwrap();
        std::fs::write(&mock, include_str!("testdata/purview-mock.ps1")).unwrap();
        let run = |shell: &str, mode: &str| {
            let out = std::process::Command::new(shell)
                .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"])
                .arg(&mock)
                .arg("-Script")
                .arg(&script)
                .arg("-Mode")
                .arg(mode)
                .output()
                .unwrap();
            format!("{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)).replace("\r\n", "\n")
        };
        for shell in &shells {
            let read = run(shell, "direct");
            let body = parse(&read).unwrap_or_else(|| panic!("{shell}: no result: {read}"));
            assert_eq!(body["via"], "direct", "{shell}: {read}");
            assert_eq!(body["audit"], true, "{shell}: {read}");
            assert_eq!(body["policies"].as_array().map(Vec::len), Some(2), "{shell}: {read}");
            assert_eq!(crate::engine::governance::dspm_missing(&body), Some(vec![]), "{shell}: both policies read as on: {read}");
            assert!(!read.contains("CALL: INSTALL") && !read.contains("CALL: REGISTER"), "{shell}: nothing is installed beside the tokens: {read}");
            assert!(!read.contains("eyJhbGciOiJub25lIn0"), "{shell}: a token was printed: {read}");

            // A module too old to sign in with a token counts as none, and so
            // does one Microsoft did not sign (Windows can tell).
            for mode in ["old", "unsigned"] {
                let other = run(shell, mode);
                let body = parse(&other).unwrap_or_else(|| panic!("{shell}: no result: {other}"));
                assert_eq!(body["via"], "direct", "{shell} {mode}: {other}");
                assert_eq!(body["audit"], true, "{shell} {mode}: {other}");
                if mode == "unsigned" && cfg!(windows) && !body["moduleError"].is_null() {
                    assert!(body["moduleError"].as_str().is_some_and(|e| e.contains("not signed by Microsoft")), "{shell}: {other}");
                }
            }

            let refused = parse(&run(shell, "refused")).unwrap();
            assert_eq!(refused["auditError"], "Get-AdminAuditLogConfig was refused: The user isn't assigned to any management roles.", "{shell}");
            assert!(crate::engine::governance::dspm_missing(&refused).is_none(), "{shell}: a refused read is unknown, not missing");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
