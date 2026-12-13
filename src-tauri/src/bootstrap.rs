//! First-run setup for a tenant: runs the bundled PowerShell script that
//! creates the tenant's own "E7 Lab Hydrator" app registration and consents
//! to its permissions for the signed-in Global Admin only.

use serde::{Deserialize, Serialize};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

pub const SCRIPT: &str = include_str!("../templates/bootstrap.ps1");
const RESULT_PREFIX: &str = "E7LAB-RESULT:";
const STEP_PREFIX: &str = "E7LAB-STEP:";
const ERROR_PREFIX: &str = "E7LAB-ERROR:";

/// Removes terminal colour codes (ESC [ ... letter) that PowerShell 7 adds.
pub fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for next in chars.by_ref() {
                    if next.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

/// The message to show for a failed run: the script's own error line if it
/// wrote one, otherwise the last lines PowerShell printed, without colour codes.
pub fn failure_detail(lines: &[String]) -> String {
    if let Some(message) = lines.iter().rev().find_map(|l| strip_ansi(l).trim().strip_prefix(ERROR_PREFIX).map(|m| m.trim().to_owned())) {
        return message;
    }
    let cleaned: Vec<String> = lines.iter().map(|l| strip_ansi(l).trim().to_owned()).filter(|l| !l.is_empty()).collect();
    let tail = cleaned[cleaned.len().saturating_sub(8)..].join(" ");
    tail.chars().take(900).collect()
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapResult {
    #[serde(default)]
    pub app_id: String,
    #[serde(default)]
    pub tenant_id: String,
    #[serde(default)]
    pub tenant_name: String,
    #[serde(default)]
    pub removed: bool,
}

/// PowerShell 7 if present, else Windows PowerShell (which also runs the Graph module).
pub(crate) fn shells() -> Vec<&'static str> {
    if cfg!(windows) {
        vec!["pwsh.exe", "powershell.exe"]
    } else {
        vec!["pwsh"]
    }
}

pub fn parse_output(stdout: &str) -> Result<BootstrapResult, String> {
    let line = stdout
        .lines()
        .rev()
        .find_map(|l| l.trim().strip_prefix(RESULT_PREFIX))
        .ok_or("Tenant setup finished without a result. Check the PowerShell window for errors and try again.")?;
    let result: BootstrapResult = serde_json::from_str(line).map_err(|_| "Tenant setup returned an unreadable result.")?;
    if !result.removed && uuid::Uuid::parse_str(&result.app_id).is_err() {
        return Err("Tenant setup did not return a valid application ID.".into());
    }
    Ok(result)
}

/// Runs the script. `progress` receives the script's step messages.
/// `known_app_id`: the app this lab set up before (its profile's client ID),
/// the only registration reused without the safety checks in the script.
pub async fn run<F>(tenant: &str, graph_scopes: &[&str], remove_app_id: Option<&str>, known_app_id: Option<&str>, mut progress: F) -> Result<BootstrapResult, String>
where
    F: FnMut(String) + Send,
{
    let dir = std::env::temp_dir().join(format!("e7lab-{}", uuid::Uuid::new_v4().simple()));
    tokio::fs::create_dir_all(&dir).await.map_err(|_| "Could not create a temporary folder for tenant setup.")?;
    let script = dir.join("bootstrap.ps1");
    tokio::fs::write(&script, SCRIPT).await.map_err(|_| "Could not write the tenant setup script.")?;

    progress("Sign in as a Global Administrator of the lab tenant in the browser window...".into());
    let token = crate::auth::admin_setup_token(tenant, |url| {
        crate::browser::open(url)
    })
    .await?;
    let mut last_error = String::from(if cfg!(windows) {
        "PowerShell was not found. Install PowerShell 7 (winget install Microsoft.PowerShell) and try again."
    } else {
        "PowerShell 7 was not found. Install it (brew install powershell/tap/powershell) and try again."
    });
    for shell in shells() {
        let mut command = Command::new(shell);
        command
            .arg("-NoProfile")
            .arg("-ExecutionPolicy")
            .arg("Bypass")
            .arg("-File")
            .arg(&script)
            .arg("-TenantId")
            .arg(tenant)
            .arg("-GraphScopes")
            .arg(graph_scopes.join(" "))
            .env("NO_COLOR", "1")
            // Passed in the environment, never on the command line.
            .env("E7LAB_GRAPH_TOKEN", &token)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if let Some(app_id) = remove_app_id {
            command.arg("-RemoveAppId").arg(app_id);
        }
        if let Some(app_id) = known_app_id.filter(|id| !id.is_empty()) {
            command.arg("-KnownAppId").arg(app_id);
        }
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(_) => continue,
        };
        let stderr = child.stderr.take().expect("piped stderr");
        let mut lines = BufReader::new(stderr).lines();
        let mut errors = Vec::new();
        let reader = async {
            while let Ok(Some(line)) = lines.next_line().await {
                if let Some(step) = line.trim().strip_prefix(STEP_PREFIX) {
                    progress(step.trim().to_owned());
                } else if !strip_ansi(&line).trim().is_empty() {
                    errors.push(line);
                }
            }
        };
        let output = tokio::time::timeout(Duration::from_secs(15 * 60), async {
            reader.await;
            child.wait_with_output().await
        })
        .await
        .map_err(|_| "Tenant setup timed out after 15 minutes.".to_string())?
        .map_err(|_| "Tenant setup stopped unexpectedly.".to_string())?;
        let _ = tokio::fs::remove_dir_all(&dir).await;
        let stdout = String::from_utf8_lossy(&output.stdout);
        if output.status.success() {
            return parse_output(&stdout);
        }
        last_error = format!("Tenant setup failed: {}", failure_detail(&errors));
        break;
    }
    let _ = tokio::fs::remove_dir_all(&dir).await;
    Err(last_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs the script's own Test-LabAppSafe with sample apps (C1: a tagged
    /// app made by someone else is never adopted). Skipped without PowerShell.
    #[test]
    fn a_tagged_app_is_reused_only_when_it_is_safe() {
        let start = SCRIPT.find("# BEGIN Select-LabApp").expect("marker");
        let end = SCRIPT.find("# END Select-LabApp").expect("marker");
        let function = &SCRIPT[start..end];
        let cases = r#"
$me = 'me'
$ok = @{ publicClient = @{ redirectUris = @('http://localhost') }; passwordCredentials = @(); keyCredentials = @() }
$secret = @{ publicClient = @{ redirectUris = @('http://localhost') }; passwordCredentials = @(@{ keyId = 'x' }); keyCredentials = @() }
$redirect = @{ publicClient = @{ redirectUris = @('http://localhost') }; web = @{ redirectUris = @('https://evil.example/cb') }; passwordCredentials = @(); keyCredentials = @() }
@(
  (Test-LabAppSafe $ok @('me') 0 $me),
  (Test-LabAppSafe $ok @('someone') 0 $me),
  (Test-LabAppSafe $secret @('me') 0 $me),
  (Test-LabAppSafe $ok @('me') 1 $me),
  (Test-LabAppSafe $redirect @('me') 0 $me)
) | ForEach-Object { "R:[$_]" }
"#;
        let code = format!("{function}
{cases}");
        let shell = if cfg!(windows) { "powershell.exe" } else { "pwsh" };
        let Ok(out) = std::process::Command::new(shell).args(["-NoProfile", "-NonInteractive", "-Command", &code]).output() else {
            eprintln!("PowerShell not found; skipped");
            return;
        };
        let text = String::from_utf8_lossy(&out.stdout);
        let results: Vec<&str> = text.lines().filter_map(|l| l.trim().strip_prefix("R:")).collect();
        assert_eq!(
            results,
            ["[]", "[you are not an owner]", "[it has secrets or certificates]", "[it has federated credentials]", "[it has other redirect addresses]"],
            "{text}{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn the_script_adopts_the_known_app_before_any_tagged_one() {
        let known = SCRIPT.find("if ($KnownAppId)").expect("known app lookup");
        let tagged = SCRIPT.find("tags/any(t:t eq '$tag')").expect("tagged lookup");
        assert!(known < tagged);
        assert!(SCRIPT.contains("$why = Test-LabAppSafe"));
    }

    #[test]
    fn failure_detail_prefers_script_error_and_strips_colour() {
        let lines = vec![
            "\u{1b}[31;1mException: C:\\tmp\\bootstrap.ps1:72\u{1b}[0m".to_string(),
            "\u{1b}[36;1mLine |\u{1b}[0m".to_string(),
            "E7LAB-ERROR: Something specific (bootstrap.ps1 line 72)".to_string(),
        ];
        assert_eq!(failure_detail(&lines), "Something specific (bootstrap.ps1 line 72)");
        let raw = vec!["\u{1b}[31;1mException: boom\u{1b}[0m".to_string(), "\u{1b}[36;1mLine |\u{1b}[0m".to_string()];
        assert_eq!(failure_detail(&raw), "Exception: boom Line |");
    }

    #[test]
    fn script_skips_unknown_scopes_instead_of_failing() {
        assert!(SCRIPT.contains("E7LAB-ERROR:"));
        assert!(SCRIPT.contains("$skipped += $name"));
        assert!(!SCRIPT.contains("has no delegated permission named"));
    }

    #[test]
    fn result_line_is_found_after_other_output() {
        let out = "noise\nE7LAB-RESULT:{\"appId\":\"12345678-1234-4321-9876-123456789abc\",\"tenantId\":\"t\",\"tenantName\":\"Contoso\"}\n";
        let r = parse_output(out).unwrap();
        assert_eq!(r.app_id, "12345678-1234-4321-9876-123456789abc");
        assert_eq!(r.tenant_name, "Contoso");
    }

    #[test]
    fn missing_or_invalid_results_are_errors() {
        assert!(parse_output("nothing here").is_err());
        assert!(parse_output("E7LAB-RESULT:{\"appId\":\"not-a-guid\"}").is_err());
        assert!(parse_output("E7LAB-RESULT:{\"removed\":true}").unwrap().removed);
    }

    #[test]
    fn script_grants_to_the_operator_only_and_tags_the_app() {
        assert!(SCRIPT.contains("consentType = 'Principal'"));
        assert!(!SCRIPT.contains("AllPrincipals"));
        assert!(SCRIPT.contains("signInAudience         = 'AzureADMyOrg'"));
        assert!(SCRIPT.contains("e7-lab-hydrator"));
    }
}
