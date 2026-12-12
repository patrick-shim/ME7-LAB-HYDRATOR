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
const TIMEOUT: Duration = Duration::from_secs(240);

/// A tenant domain: letters, digits, dots and hyphens only.
pub(crate) fn valid_org(org: &str) -> bool {
    !org.is_empty() && org.len() < 254 && org.contains('.') && org.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
}

/// The script's result line.
pub(crate) fn parse(stdout: &str) -> Option<Value> {
    stdout.lines().rev().find_map(|line| line.trim().strip_prefix("E7LAB-RESULT:")).and_then(|json| serde_json::from_str(json).ok())
}

pub async fn read(tokens: &dyn TokenSource, org: &str) -> Result<ApiResponse, ApiError> {
    if !valid_org(org) {
        return Err(ApiError::Failed("The tenant domain is not valid for a Purview read.".into()));
    }
    let exchange = tokens.token(Audience::Exchange).await?;
    let compliance = tokens.token(Audience::Compliance).await?;
    let dir = std::env::temp_dir().join(format!("e7lab-purview-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).map_err(|_| ApiError::Failed("Could not prepare the Purview check.".into()))?;
    let script = dir.join("purview-read.ps1");
    std::fs::write(&script, SCRIPT).map_err(|_| ApiError::Failed("Could not prepare the Purview check.".into()))?;
    let mut result = Err(ApiError::Failed("PowerShell was not found, so the Purview settings could not be read.".into()));
    for shell in crate::bootstrap::shells() {
        let child = Command::new(shell)
            .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(&script)
            .arg("-Organization")
            .arg(org)
            .env("NO_COLOR", "1")
            .env("E7LAB_EXCHANGE_TOKEN", &exchange)
            .env("E7LAB_COMPLIANCE_TOKEN", &compliance)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn();
        let Ok(child) = child else { continue };
        result = match tokio::time::timeout(TIMEOUT, child.wait_with_output()).await {
            Err(_) => Err(ApiError::Failed("The Purview check took longer than four minutes.".into())),
            Ok(Err(_)) => Err(ApiError::Failed("The Purview check could not run.".into())),
            Ok(Ok(output)) => match parse(&String::from_utf8_lossy(&output.stdout)) {
                Some(body) => Ok(ApiResponse { status: 200, body }),
                None => Err(ApiError::Failed("The Purview check gave no result.".into())),
            },
        };
        break;
    }
    let _ = std::fs::remove_dir_all(&dir);
    result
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
        let body = parse("noise\nE7LAB-RESULT:{\"audit\":true,\"policies\":[]}\n").unwrap();
        assert_eq!(body["audit"], true);
        for line in SCRIPT.lines().filter(|l| !l.trim_start().starts_with('#')) {
            for verb in ["Set-", "New-", "Remove-", "Enable-", "Disable-"] {
                assert!(!line.contains(verb) || line.contains("Disconnect-"), "write cmdlet in purview-read.ps1: {line}");
            }
        }
        assert!(!SCRIPT.contains("Write-Output $env:") && !SCRIPT.contains("Write-Host"), "tokens are never printed");
    }
}
