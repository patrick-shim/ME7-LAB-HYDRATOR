//! First-run setup for a tenant: signs the Global Admin in and creates the
//! tenant's own "Microsoft ME7 Lab Hydrator" app registration, with consent to its
//! permissions for that admin only. The Graph calls are in tenantsetup.rs;
//! templates/bootstrap.ps1 makes the same calls for people who set a tenant up
//! by hand, and the tests below keep that script working.

use serde::{Deserialize, Serialize};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

#[cfg(test)]
pub const SCRIPT: &str = include_str!("../templates/bootstrap.ps1");
#[cfg(test)]
const RESULT_PREFIX: &str = "ME7LAB-RESULT:";
/// Tenant setup's own time limit, worded for setting up (Remove tenant setup words its own).
pub const SETUP_TIMED_OUT: &str = "Tenant setup timed out after 15 minutes. Choose Set up tenant again: it picks up what was already done.";
/// Cancelled while the browser sign-in waited.
pub const SETUP_CANCELLED: &str = "Tenant setup was cancelled before anything changed.";
#[cfg(test)]
const ERROR_PREFIX: &str = "ME7LAB-ERROR:";

/// A setup error said for Remove tenant setup: the setup's own words name
/// setup buttons, and following them would set the tenant up again. `lab`
/// is given on the command line, where the way on is a command.
pub fn removal_message(error: &str, lab: Option<&str>) -> String {
    let command = lab.map(|id| format!("remove-setup --lab {id} --yes"));
    if error == SETUP_TIMED_OUT {
        return match &command {
            None => "Removing the tenant setup timed out after 15 minutes. Choose Remove tenant setup and forget this lab again: it picks up what was already done.".to_owned(),
            Some(command) => format!("Removing the tenant setup timed out after 15 minutes. Run {command} again: it picks up what was already done."),
        };
    }
    if error == crate::auth::SETUP_SIGN_IN_TIMED_OUT {
        return match &command {
            None => "The sign-in timed out after five minutes, so nothing was removed. Choose Remove tenant setup and forget this lab again.".to_owned(),
            Some(command) => format!("The sign-in timed out after five minutes, so nothing was removed. Run {command} again."),
        };
    }
    // Raw: words to find, not a text to show.
    if let Some(why) = error.strip_prefix(r"Tenant setup failed: ") {
        return match &command {
            None => format!("Removing the tenant setup failed: {why}"),
            Some(command) => format!("Removing the tenant setup failed: {why} Once that is solved, run {command} again."),
        };
    }
    if error == SETUP_CANCELLED {
        return "Removing the tenant setup was cancelled before anything changed.".to_owned();
    }
    if error.starts_with("Could not open your default browser") {
        return match &command {
            None => "Could not open your default browser, so nothing was removed. Check your default browser settings, then choose Remove tenant setup and forget this lab again.".to_owned(),
            Some(command) => format!("Could not open your default browser, so nothing was removed. Check your default browser settings, then run {command} again."),
        };
    }
    // The browser sign-in did not go through. Its own advice is for signing
    // in to a lab ("choose Set up this tenant again"): the removal keeps what
    // Microsoft said and gives its own way on.
    if let Some(said) = sign_in_refusal(error) {
        // The network, not the account: the advice about the network and the
        // proxy hint stay, and nothing sends the user to another account.
        if let Some((_, hint)) = error.split_once(NETWORK_ADVICE) {
            let next = match &command {
                None => "Check the network connection (Wi-Fi, VPN or proxy), then choose Remove tenant setup and forget this lab again.".to_owned(),
                // Raw: said on the command line only, so not a text the window lists.
                Some(command) => format!(r"Check the network connection (Wi-Fi, VPN or proxy), then run {command} again."),
            };
            let hint = Some(hint.trim().to_owned()).filter(|hint| !hint.is_empty());
            return [Some(NOT_SIGNED_IN.to_owned()), said, Some(next), hint].into_iter().flatten().collect::<Vec<_>>().join(" ");
        }
        let what = "The sign-in was not finished, so nothing was removed.".to_owned();
        let next = match &command {
            None => "Choose Remove tenant setup and forget this lab again, and sign in with a Global Administrator of the lab tenant.".to_owned(),
            Some(command) => format!("Run {command} again, and sign in with a Global Administrator of the lab tenant."),
        };
        return [Some(what), said, Some(next)].into_iter().flatten().collect::<Vec<_>>().join(" ");
    }
    // The sign-in stopped on this computer, before Microsoft was asked:
    // nothing was removed either, and "sign in again" would name the wrong button.
    if let Some(said) = stopped_before_sign_in(error) {
        let next = match &command {
            None => "Choose Remove tenant setup and forget this lab again.".to_owned(),
            // Raw: said on the command line only, so not a text the window lists.
            Some(command) => format!(r"Run {command} again."),
        };
        return [NOT_SIGNED_IN, said, &next].join(" ");
    }
    // Raw: the button's name as the setup's own sentences below take it in
    // place of theirs, so not a text of its own that the window lists.
    let again = command.map_or(r"Remove tenant setup and forget this lab again".to_owned(), |command| format!("{command} again"));
    let (choose, run) = if lab.is_some() { ("Run", "run") } else { ("Choose", "choose") };
    error
        .replace("Tenant setup stopped", "Removing the tenant setup stopped")
        .replace("Tenant setup finished", "Removing the tenant setup finished")
        .replace("the Setup log", "the Cleanup log")
        .replace("Choose Set up tenant again", &format!("{choose} {again}"))
        .replace("choose Set up tenant again", &format!("{run} {again}"))
        // Raw: words to find in the sign-in's time limit, not a text to show.
        .replace(r"Start setup again", &format!("{choose} {again}"))
}

/// How the removal says a sign-in that never got as far as Microsoft's answer.
const NOT_SIGNED_IN: &str = "The sign-in could not be finished, so nothing was removed.";
/// The sign-in's own advice after a network failure (`auth::sign_in_failure`);
/// the proxy hint follows it. A raw string: words to find, not a text to show.
const NETWORK_ADVICE: &str = r" Check the network connection (Wi-Fi, VPN or proxy), then sign in again.";

/// What stopped a browser sign-in on this computer (`auth::sign_in_as` and
/// what it calls), said without the sign-in's own "try again", which names
/// no button of the removal. None for any other error.
fn stopped_before_sign_in(error: &str) -> Option<&'static str> {
    // Raw strings to find; the texts to show are whole sentences of their own.
    let said: [(&str, &str); 5] = [
        (r"Could not open the local sign-in callback", "The app could not open the local address the browser sign-in answers to: check the local firewall policy."),
        (r"Could not read the callback address", "The app could not read the local address the browser sign-in answers to."),
        (r"The local sign-in listener stopped", "The app's listener for the browser sign-in stopped unexpectedly."),
        (r"Could not initialize the secure authentication client", "The app could not start its secure sign-in client."),
        (r"Microsoft returned an unsupported token response", "Microsoft answered the sign-in with a token the app cannot use."),
    ];
    said.iter().find(|(lead, _)| error.starts_with(lead)).map(|(_, said)| *said)
}

/// A browser sign-in Microsoft declined or did not finish (`auth::sign_in_as`
/// and its `denied_reason`): Some, with what Microsoft said as a sentence of
/// its own when it said anything. None for any other error.
fn sign_in_refusal(error: &str) -> Option<Option<String>> {
    // Raw strings: words to find in a message, not texts to show (the list
    // of shown texts leaves raw strings out, so none of these stands in the
    // way of the whole message's translation).
    const LEADS: [&str; 4] = [r"This account has not approved the lab app", r"Microsoft did not let you in", r"Microsoft did not finish the sign-in.", r"Microsoft refused the sign-in."];
    // Where the sign-in's own advice begins, in each of its messages.
    const ADVICE: [&str; 6] = [
        r" Sign in with the admin account",
        r" Check that you picked",
        r" Check the network connection",
        r" Sign in again and finish",
        r" Choose Set up this tenant again",
        r" The lab app was removed or disabled",
    ];
    let lead = LEADS.iter().find(|lead| error.starts_with(**lead))?;
    let end = ADVICE.iter().filter_map(|advice| error.find(advice)).min().unwrap_or(error.len());
    // "(Microsoft said: …)." after the first two leads, " Microsoft said: …." or another reason after the others.
    let said = error[lead.len()..end].trim().trim_end_matches('.');
    let said = said.strip_prefix('(').map_or(said, |inner| inner.strip_suffix(')').unwrap_or(inner)).trim();
    Some((!said.is_empty()).then(|| format!("{said}.")))
}

#[cfg(test)]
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

#[cfg(test)]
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

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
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
    /// Remove only: why the app registration was left in place (empty when it was deleted).
    #[serde(default)]
    pub kept: String,
    /// Setup only: it made a new app registration (false when it found one).
    #[serde(default)]
    pub created: bool,
    /// Setup only: the registration is new or was made in the last few
    /// minutes (also by another run or another computer), so Microsoft's
    /// sign-in service may not know it yet.
    #[serde(default)]
    pub fresh: bool,
}

/// Windows: start a console program (PowerShell, tar, tasklist, hostname)
/// with no window at all. The app has no console of its own, so without
/// this flag Windows opens one for the child; where Windows Terminal is the
/// default terminal, an empty terminal window covers the app until the child
/// ends (a Purview read can take minutes). Every console program the app
/// starts sets it; a test checks the source for any that does not.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// PowerShell 7 if present, else Windows PowerShell (which also runs the Graph module).
/// PowerShell 7 is also looked for where its installer puts it, because an
/// app started before (or by) that installer, or from the Mac Dock, may not
/// have it on its PATH.
pub(crate) fn shells() -> Vec<String> {
    let mut list = Vec::new();
    if cfg!(windows) {
        list.push("pwsh.exe".to_owned());
        for var in ["ProgramW6432", "ProgramFiles"] {
            if let Ok(root) = std::env::var(var) {
                list.push(format!(r"{root}\PowerShell\7\pwsh.exe"));
            }
        }
    } else {
        list.push("pwsh".to_owned());
        for path in ["/usr/local/bin/pwsh", "/opt/homebrew/bin/pwsh", "/usr/local/microsoft/powershell/7/pwsh"] {
            list.push(path.to_owned());
        }
    }
    let mut found: Vec<String> = Vec::new();
    for shell in list {
        let absolute = std::path::Path::new(&shell).is_absolute();
        if (!absolute || std::path::Path::new(&shell).exists()) && !found.contains(&shell) {
            found.push(shell);
        }
    }
    if cfg!(windows) {
        found.push("powershell.exe".to_owned());
    }
    found
}

#[cfg(test)]
pub fn parse_output(stdout: &str) -> Result<BootstrapResult, String> {
    let line = stdout
        .lines()
        .rev()
        .find_map(|l| l.trim().strip_prefix(RESULT_PREFIX))
        .ok_or("Tenant setup finished without a result. Look at the Setup log for the error, then choose Set up tenant again.")?;
    let result: BootstrapResult = serde_json::from_str(line).map_err(|_| "Tenant setup returned an unreadable result.")?;
    if !result.removed && uuid::Uuid::parse_str(&result.app_id).is_err() {
        return Err("Tenant setup did not return a valid application ID.".into());
    }
    Ok(result)
}

/// Said once the browser sign-in is done: from here the setup changes the
/// tenant, and Cancel no longer applies.
pub const SIGNED_IN: &str = "Signed in. The setup now changes the tenant and finishes by itself; it can no longer be cancelled.";

/// Signs the admin in, then sets the tenant up. `progress` receives each step.
/// `known_app_id`: the app this lab set up before (its profile's client ID).
/// It is checked like any other; when it carries the lab tag and you own it
/// but it fails a check, setup stops and names what to undo. `keep`: the
/// client IDs other labs saved on this computer use, which removal leaves.
pub async fn run<F>(
    tenant: &str,
    graph_scopes: &[&str],
    remove_app_id: Option<&str>,
    known_app_id: Option<&str>,
    keep: &[String],
    cancel: &tokio_util::sync::CancellationToken,
    mut progress: F,
) -> Result<BootstrapResult, String>
where
    F: FnMut(String) + Send,
{
    progress("Waiting for your sign-in in the browser (up to 5 minutes). Use a Global Administrator account of the lab tenant.".into());
    // Cancel works while the browser sign-in waits; nothing has changed yet.
    let token = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err(SETUP_CANCELLED.into()),
        token = crate::auth::admin_setup_token(tenant, cancel.clone(), crate::browser::open_sign_in) => token?,
    };
    progress(SIGNED_IN.into());
    // The Graph calls are made here, in the app: no PowerShell, so no
    // PowerShell policy, missing PowerShell 7 or standard Mac account stops it.
    tokio::time::timeout(Duration::from_secs(15 * 60), crate::tenantsetup::run(token, graph_scopes, remove_app_id, known_app_id, keep, &mut progress))
        .await
        .map_err(|_| SETUP_TIMED_OUT.to_string())?
}

/// Whether the shell tenant setup starts first runs a script file the way
/// tenant setup does: Some(true) runs, Some(false) refused by a policy, None
/// when no shell started or the answer says neither.
pub async fn scripts_allowed() -> Option<bool> {
    let dir = std::env::temp_dir().join(format!("me7lab-probe-{}", uuid::Uuid::new_v4().simple()));
    tokio::fs::create_dir_all(&dir).await.ok()?;
    let script = dir.join("probe.ps1");
    // A script also runs under Constrained Language mode (WDAC, AppLocker),
    // where tenant setup's .NET calls fail: only Full Language counts.
    tokio::fs::write(&script, "Write-Output \"ME7LAB-PROBE-$($ExecutionContext.SessionState.LanguageMode)\"\n").await.ok()?;
    let mut answer = None;
    for shell in shells() {
        let mut command = Command::new(&shell);
        command.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"]).arg(&script).stdin(Stdio::null()).kill_on_drop(true);
        #[cfg(windows)]
        command.creation_flags(CREATE_NO_WINDOW);
        let Ok(Ok(output)) = tokio::time::timeout(Duration::from_secs(60), command.output()).await else { continue };
        let stdout = String::from_utf8_lossy(&output.stdout);
        answer = if stdout.contains("ME7LAB-PROBE-FullLanguage") {
            Some(true)
        } else if stdout.contains("ME7LAB-PROBE-") || script_policy_block(&String::from_utf8_lossy(&output.stderr)) {
            Some(false)
        } else {
            None
        };
        // A PowerShell 7 that starts but dies at once (a damaged install)
        // says neither: Windows PowerShell gets its turn.
        if answer.is_some() {
            break;
        }
    }
    let _ = tokio::fs::remove_dir_all(&dir).await;
    answer
}

/// Windows: PowerShell is part of Windows, so one that cannot start at all
/// is blocked by a policy (AppLocker or Application Control), never missing.
pub fn spawn_refusal(error: &std::io::Error) -> String {
    format!("Your organisation blocks PowerShell on this PC (Windows would not start it: {error}). Only the optional extras need it: tenant setup and the lab do not, and you confirm the Purview step yourself.")
}

/// Start of the message for a PC whose PowerShell policy refuses the app's
/// scripts (AllSigned, or Constrained Language mode under WDAC or AppLocker).
pub const SCRIPT_POLICY: &str = "Your organisation's PowerShell policy blocks the app's scripts on this PC";

/// Whether PowerShell's error output says a policy refused the script.
pub fn script_policy_block(stderr: &str) -> bool {
    let text = stderr.to_ascii_lowercase();
    // English sentences, then PowerShell's error ids, which stay in English
    // on every Windows language.
    ["is not digitally signed", "running scripts is disabled", "pssecurityexception", "language mode", "cannot invoke method. method invocation is supported only on core types"]
        .iter()
        .any(|p| text.contains(p))
        || text.lines().any(|l| l.contains("fullyqualifiederrorid") && l.trim_end().ends_with(": unauthorizedaccess"))
        || ["methodinvocationnotsupportedinconstrainedlanguage", "propertysetternotsupportedinconstrainedlanguage"].iter().any(|id| text.contains(id))
}

/// The way around the policy for the optional PowerShell extras: none is
/// needed, since tenant setup runs inside the app.
pub const OPTIONAL_ONLY: &str = "Only the optional extras need PowerShell: tenant setup and the lab do not, and you confirm the Purview step yourself.";

/// What to do where the policy blocks the scripts, for `what` (tenant setup,
/// the Purview check, ...), with `instead`: the way around it for that task.
pub fn script_policy_message(what: &str, instead: &str) -> String {
    format!("{SCRIPT_POLICY} (AllSigned, or Constrained Language mode from WDAC or AppLocker), so {what} cannot run here. {instead}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_setup_error_during_removal_never_sends_the_user_to_set_the_tenant_up_again() {
        for error in [SETUP_TIMED_OUT, crate::auth::SETUP_SIGN_IN_TIMED_OUT, "Tenant setup failed: Microsoft Graph refused DELETE v1.0/applications/x: Insufficient privileges.", "Tenant setup finished without a result. Look at the Setup log for the error, then choose Set up tenant again."] {
            let window = removal_message(error, None);
            assert!(!window.contains("Set up tenant") && !window.contains("Start setup") && !window.contains("Setup log") && !window.starts_with("Tenant setup"), "{window}");
            let cli = removal_message(error, Some("20261221-2100"));
            assert!(!cli.contains("Set up tenant") && !cli.contains("Start setup") && !cli.contains("Choose") && !cli.contains("choose"), "the command line has no buttons: {cli}");
            assert!(cli.contains("remove-setup --lab 20261221-2100 --yes again"), "{cli}");
        }
        assert_eq!(
            removal_message(SETUP_TIMED_OUT, None),
            "Removing the tenant setup timed out after 15 minutes. Choose Remove tenant setup and forget this lab again: it picks up what was already done."
        );
        assert_eq!(removal_message("Tenant setup failed: Graph said no.", None), "Removing the tenant setup failed: Graph said no.");
        // Anything else is said as it is.
        assert_eq!(removal_message("You are not a Global Administrator of this tenant.", None), "You are not a Global Administrator of this tenant.");
    }

    /// The errors a removal really gets come from the browser sign-in, whose
    /// advice is for signing in to a lab: none of it reaches the removal.
    #[test]
    fn a_sign_in_that_fails_during_removal_says_how_to_remove_not_how_to_set_up() {
        let consent = "AADSTS65004: User declined to consent to access the app";
        let sign_in = [
            format!("This account has not approved the lab app (Microsoft said: {consent}). Sign in with the admin account that set up this tenant, or choose Set up this tenant again with this account."),
            "Microsoft did not let you in (Microsoft said: access_denied). Check that you picked the lab tenant's admin account, not your everyday work account, and finish any extra verification Microsoft asks for. Then sign in again.".to_owned(),
            "Microsoft did not finish the sign-in. Could not reach login.microsoftonline.com (network, proxy or timeout). Check the network connection (Wi-Fi, VPN or proxy), then sign in again.".to_owned(),
            "Microsoft did not finish the sign-in. Microsoft said: AADSTS50076: Due to a configuration change made by your administrator, you must use multi-factor authentication. Sign in again and finish the verification it asks for.".to_owned(),
            "Microsoft did not finish the sign-in. Microsoft said: AADSTS65001: The user or administrator has not consented to use the application. Choose Set up this tenant again on Connect, then sign in again.".to_owned(),
            "Microsoft refused the sign-in. Microsoft said: AADSTS700016: Application was not found in the directory. The lab app was removed or disabled, the account is disabled or not in this tenant, or Conditional Access blocks it: choose Set up this tenant again on Connect, or ask the tenant's admin to allow the app for your account.".to_owned(),
            "Microsoft did not finish the sign-in. Sign in again and finish the verification it asks for.".to_owned(),
            "Could not open your default browser. Check your default browser settings and retry sign-in.".to_owned(),
            SETUP_CANCELLED.to_owned(),
        ];
        for error in &sign_in {
            let window = removal_message(error, None);
            assert!(!window.contains("Set up th") && !window.contains("Set up tenant") && !window.contains("lab app") && !window.contains("sign in again") && !window.starts_with("Tenant setup"), "{window}");
            let cli = removal_message(error, Some("20261221-2100"));
            assert!(!cli.contains("Set up th") && !cli.contains("Choose") && !cli.contains("choose") && !cli.contains("sign in again"), "the command line has no buttons: {cli}");
            if error != SETUP_CANCELLED {
                assert!(window.contains("nothing was removed") && window.contains("Remove tenant setup and forget this lab again"), "{window}");
                assert!(cli.contains("remove-setup --lab 20261221-2100 --yes again"), "{cli}");
            }
        }
        assert_eq!(
            removal_message(&sign_in[0], None),
            format!("The sign-in was not finished, so nothing was removed. Microsoft said: {consent}. Choose Remove tenant setup and forget this lab again, and sign in with a Global Administrator of the lab tenant.")
        );
        // The network, not the account: the network advice stays, and so does the proxy hint.
        assert_eq!(
            removal_message(&sign_in[2], Some("20261221-2100")),
            "The sign-in could not be finished, so nothing was removed. Could not reach login.microsoftonline.com (network, proxy or timeout). Check the network connection (Wi-Fi, VPN or proxy), then run remove-setup --lab 20261221-2100 --yes again."
        );
        let hint = "This computer gets its proxy from a script (PAC), which the app cannot read: set HTTPS_PROXY to the proxy's address.";
        assert_eq!(
            removal_message(&format!("{} {hint}", sign_in[2]), None),
            format!("The sign-in could not be finished, so nothing was removed. Could not reach login.microsoftonline.com (network, proxy or timeout). Check the network connection (Wi-Fi, VPN or proxy), then choose Remove tenant setup and forget this lab again. {hint}")
        );
        let page = "Microsoft did not finish the sign-in. Microsoft's token endpoint returned an HTML page (field 'access_token'). Check the network connection (Wi-Fi, VPN or proxy), then sign in again.";
        assert!(!removal_message(page, None).contains("Global Administrator") && removal_message(page, None).contains("returned an HTML page (field 'access_token')."), "{}", removal_message(page, None));
        // Microsoft gave no reason: no empty sentence in its place.
        assert_eq!(
            removal_message(&sign_in[6], None),
            "The sign-in was not finished, so nothing was removed. Choose Remove tenant setup and forget this lab again, and sign in with a Global Administrator of the lab tenant."
        );
    }

    /// The same with the messages as the sign-in itself writes them, so a
    /// sentence reworded there cannot slip past the removal unnoticed: each
    /// gets the removal's words, and none of the sign-in's own advice.
    #[test]
    fn every_message_the_sign_in_writes_gets_the_removals_words() {
        use crate::auth::{denied_reason, remedy, sign_in_failure, Remedy};
        let unreachable = "Could not reach login.microsoftonline.com (network, proxy or timeout).";
        let hint = crate::computer::PAC_HINTS[1];
        let written = [
            denied_reason("consent_required", "AADSTS65004: User declined to consent to access the app. Trace ID: 1 Correlation ID: 2"),
            denied_reason("access_denied", "AADSTS50105: The signed in user is not assigned to a role for the application."),
            denied_reason("access_denied", ""),
            sign_in_failure(remedy(unreachable), unreachable, ""),
            sign_in_failure(remedy(unreachable), unreachable, hint),
            sign_in_failure(Remedy::Network, "Microsoft's token endpoint returned an HTML page (field 'access_token').", ""),
            sign_in_failure(Remedy::SignIn, "Microsoft said: AADSTS50076: Due to a configuration change made by your administrator, you must use multi-factor authentication.", ""),
            sign_in_failure(Remedy::Setup, "Microsoft said: AADSTS65001: The user or administrator has not consented to use the application.", ""),
            sign_in_failure(Remedy::Setup, "", ""),
            sign_in_failure(Remedy::Blocked, "Microsoft said: AADSTS700016: Application was not found in the directory.", ""),
        ];
        for error in &written {
            let window = removal_message(error, None);
            assert!(window.starts_with("The sign-in ") && window.contains(", so nothing was removed. "), "not recognised: {error}\n-> {window}");
            assert!(window.contains("Remove tenant setup and forget this lab again"), "{window}");
            assert!(!window.contains("Set up th") && !window.contains("lab app") && !window.contains("sign in again") && !window.contains("Sign in again") && !window.contains("on Connect"), "{window}");
            assert_eq!(crate::engine::readable_message(&window), window);
            let cli = removal_message(error, Some("20261221-2100"));
            assert!(cli.contains("remove-setup --lab 20261221-2100 --yes again") && !cli.contains("Choose") && !cli.contains("choose") && !cli.contains("on Connect"), "{cli}");
        }
        // The proxy hint the sign-in added is still there, last.
        assert!(removal_message(&written[4], None).ends_with(hint.trim()), "{}", removal_message(&written[4], None));
    }

    /// A sign-in that stopped on this computer, before Microsoft answered,
    /// removed nothing either: the removal says so and how to run it again,
    /// without the sign-in's own "sign in again" or "retry".
    #[test]
    fn a_sign_in_that_stopped_on_this_computer_says_nothing_was_removed() {
        // As auth.rs writes them (the test below keeps the two files in step).
        let stopped = [
            "Could not open the local sign-in callback. Check local firewall policy and try again.",
            "Could not read the callback address.",
            "The local sign-in listener stopped unexpectedly. Please retry.",
            "Could not initialize the secure authentication client.",
            "Microsoft returned an unsupported token response. Sign in again.",
        ];
        let auth = include_str!("auth.rs");
        for error in stopped {
            assert!(auth.contains(&format!("\"{error}\"")), "auth.rs no longer writes: {error}");
            let window = removal_message(error, None);
            assert!(window.starts_with("The sign-in could not be finished, so nothing was removed. ") && window.ends_with(" Choose Remove tenant setup and forget this lab again."), "{window}");
            assert!(!window.contains("Sign in again") && !window.contains("retry") && !window.contains("try again"), "{window}");
            assert_eq!(crate::engine::readable_message(&window), window);
            let cli = removal_message(error, Some("20261221-2100"));
            assert!(cli.ends_with(" Run remove-setup --lab 20261221-2100 --yes again.") && !cli.contains("Choose"), "{cli}");
        }
        assert_eq!(
            removal_message(stopped[0], None),
            "The sign-in could not be finished, so nothing was removed. The app could not open the local address the browser sign-in answers to: check the local firewall policy. Choose Remove tenant setup and forget this lab again."
        );
    }

    #[test]
    fn a_powershell_policy_refusal_is_named() {
        assert!(script_policy_block("File C:\\x\\prereqs.ps1 cannot be loaded. The file is not digitally signed. ... PSSecurityException"));
        assert!(script_policy_block("Cannot invoke method. Method invocation is supported only on core types in this language mode."));
        assert!(!script_policy_block("Connect-MgGraph: AADSTS50076"));
        // Localized Windows: the sentence is in the console's language, the ids are not.
        let localized = format!("{}\n    + CategoryInfo          : SecurityError: (:) [], ParentContainsErrorRecordException\n    + FullyQualifiedErrorId : UnauthorizedAccess", String::from_utf8_lossy(&[0x83, 0x58, 0x83, 0x4e, 0x83, 0x8a, 0x83, 0x76, 0x83, 0x67]));
        assert!(script_policy_block(&localized));
        assert!(script_policy_block("+ FullyQualifiedErrorId : MethodInvocationNotSupportedInConstrainedLanguage"));
        assert!(!script_policy_block("+ FullyQualifiedErrorId : CommandNotFoundException"));
        // An ordinary access-denied error on a file is not a policy.
        assert!(!script_policy_block("+ FullyQualifiedErrorId : GetContentWriterUnauthorizedAccessError,Microsoft.PowerShell.Commands.SetContentCommand"));
        assert!(script_policy_message("the optional PowerShell extras", OPTIONAL_ONLY).contains("tenant setup and the lab do not"));
        let purview = script_policy_message("the Purview check", crate::purview::POLICY_INSTEAD);
        assert!(purview.contains("I've done it") && !purview.contains("app registration"));
    }

    /// No console program the app starts may open a window over it (an empty
    /// terminal on Windows). Programs with windows of their own (Edge, the
    /// update installer) and macOS-only tools are the only exceptions.
    #[test]
    fn every_console_program_starts_without_a_window() {
        let windowed = ["Command::new(&edge)", "Command::new(\"open\")", "Command::new(&path).args([\"/P\"", "Command::new(\"osascript\")", "Command::new(\"/usr/", "Command::new(\"scutil\")", "Command::new(\"ps\")", "Command::new(\"/bin/"];
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = vec![];
        let mut dirs = vec![src];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    if path.file_name().is_some_and(|n| n != "tests") {
                        dirs.push(path);
                    }
                } else if path.extension().is_some_and(|e| e == "rs") && path.file_name().is_some_and(|n| n != "tests.rs") {
                    files.push(path);
                }
            }
        }
        let mut checked = 0;
        for path in files {
            let text = std::fs::read_to_string(&path).unwrap();
            // Tests run PowerShell from the test runner's own console.
            let code = text.split("#[cfg(test)]").next().unwrap_or_default();
            let lines: Vec<&str> = code.lines().collect();
            for (index, line) in lines.iter().enumerate() {
                if !line.contains("Command::new(") || windowed.iter().any(|w| line.contains(w)) {
                    continue;
                }
                checked += 1;
                let next = lines[index..lines.len().min(index + 30)].join("\n");
                assert!(next.contains("creation_flags(crate::bootstrap::CREATE_NO_WINDOW)") || next.contains("creation_flags(CREATE_NO_WINDOW)"), "{}:{} starts a program that may open a window: {line}", path.display(), index + 1);
            }
        }
        assert!(checked >= 7, "the check found the launches ({checked})");
    }

    /// PowerShell 7 comes first, by name and then where its installer puts
    /// it; Windows PowerShell is the last resort; no path is listed twice.
    #[test]
    fn powershell_7_is_tried_first_and_found_off_the_path() {
        let list = shells();
        assert_eq!(list.first().map(String::as_str), Some(if cfg!(windows) { "pwsh.exe" } else { "pwsh" }));
        if cfg!(windows) {
            assert_eq!(list.last().map(String::as_str), Some("powershell.exe"));
        }
        for shell in &list {
            assert_eq!(list.iter().filter(|s| *s == shell).count(), 1, "{shell} listed twice");
            let path = std::path::Path::new(shell);
            assert!(!path.is_absolute() || path.exists(), "{shell} listed but missing");
        }
    }

    /// The installer's prerequisites script installs every module the
    /// app's PowerShell scripts import.
    #[test]
    fn the_installer_installs_every_module_the_scripts_use() {
        let prereqs = include_str!("../installer/prereqs.ps1");
        for script in [SCRIPT, include_str!("../templates/purview-read.ps1")] {
            // A module imported by name, or found by name and imported by its path.
            let names = script.lines().filter_map(|l| {
                let words: Vec<&str> = l.split_whitespace().collect();
                let at = words.iter().position(|w| *w == "Import-Module").map(|i| i + 1).or_else(|| words.windows(2).position(|w| w[0].ends_with("Get-Module") && w[1] == "-ListAvailable").map(|i| i + 2))?;
                let at = if words.get(at) == Some(&"-Name") { at + 1 } else { at };
                words.get(at).map(|name| name.trim_end_matches(')')).filter(|name| !name.starts_with('$') && !name.is_empty()).map(str::to_owned)
            });
            let mut seen = 0;
            for module in names {
                seen += 1;
                assert!(prereqs.contains(&format!("'{module}'")), "prereqs.ps1 does not install {module}");
            }
            assert!(seen > 0 || !script.contains("Import-Module"), "no module name found in a script that imports one");
        }
    }

    /// The installer's "Getting your PC ready" page: shown only to someone
    /// watching, fed by the status file prereqs.ps1 writes, and every install
    /// in the script is checked afterwards and tried again.
    #[test]
    fn the_installer_page_shows_each_item_live_and_can_retry() {
        let nsi = include_str!("../installer/installer.nsi");
        let page = include_str!("../installer/prereqs-page.nsh");
        let prereqs = include_str!("../installer/prereqs.ps1");
        assert!(nsi.contains("!include \"${TAURIDIR}\\installer\\prereqs-page.nsh\""));
        assert!(nsi.contains("Page custom ME7PrereqsPageCreate ME7PrereqsPageLeave"));
        let instfiles = nsi.find("!insertmacro MUI_PAGE_INSTFILES").unwrap();
        let ready = nsi.find("Page custom ME7PrereqsPageCreate").unwrap();
        let finish = nsi.find("!insertmacro MUI_PAGE_FINISH").unwrap();
        assert!(instfiles < ready && ready < finish, "after the files, before Finish");
        assert!(page.contains("${OrIf} ${Silent}") && page.contains("/NOPREREQS"), "never in an unattended install");
        assert!(page.contains("-StatusFile \"$ME7Ini\""));
        // Every item the page shows is a section the script writes.
        for section in ["webview2", "powershell", "Microsoft.Graph.Authentication", "ExchangeOnlineManagement"] {
            assert!(page.contains(&format!("ME7_UPDATE \"{section}\"")), "{section}");
            assert!(prereqs.contains(&format!("'{section}'")) || prereqs.contains(&format!("{section} =")), "{section}");
        }
        let lang = include_str!("../installer/lang.nsh");
        assert!(page.contains("ME7Retry") && page.contains("$(me7OpenLog)") && lang.contains("${LANG_ENGLISH} \"Open the log\""));
        assert!(prereqs.contains("Write-Status 'done'"), "the page knows when the script ends");
        assert!(prereqs.contains("Invoke-Retry") && prereqs.contains("$Tries = 3"));
        assert!(prereqs.contains("Stop-Retrying 'administrator approval was declined'"), "a declined prompt is not asked again");
        // Whether an install is final decides which button the page shows: the hint names no other.
        assert!(prereqs.contains("$next = if ($retry -eq '1') { 'Choose Try again.' }") && lang.contains("e7Retry ${LANG_ENGLISH} \"Try again\""), "the hint names the page's button");
        // The page reads 90 silent seconds as a blocked script: waiting for another check is said.
        let waits = prereqs.find("'Waiting for another check...'").unwrap();
        assert!(waits < prereqs.find("WaitOne([TimeSpan]::FromMinutes(15))").unwrap() && prereqs.find("function Set-Step").unwrap() < waits);
        assert!(prereqs.contains("Import-Module -Name `$ok[0].Path -ErrorAction Stop"), "a module counts only when it loads");
        assert!(prereqs.contains("ME7LAB-ITEM: "), "the app's ready check reads the same states");
        // The modules are optional, and a blocked PowerShell Gallery is said
        // plainly, without tries that cannot work and without a red failure.
        assert!(prereqs.contains("'Your organisation blocks the PowerShell Gallery. Optional: the app works without it.'"));
        assert!(prereqs.contains("if ($why -match $BlockedPattern) { Stop-Retrying $why }"));
        assert!(prereqs.contains("'blocked' { 'skipped' }") && prereqs.contains("'optional' { 'failed' }"), "ME7LAB-ITEM states stay as they were");
        for state in ["optional", "blocked"] {
            assert!(page.contains(&format!("${{OrIf}} $1 == \"{state}\"")) || page.contains(&format!("${{ElseIf}} $1 == \"{state}\"")), "{state}");
        }
        assert!(page.contains("$(me7PcReady)") && lang.contains("${LANG_ENGLISH} \"Your PC is ready.\""));
        assert!(page.contains("$(me7HintGalleryBlocked)") && lang.contains("Your organisation blocks the PowerShell Gallery, so the optional modules were not installed. The app works without them."));
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        for image in ["sidebarImage", "headerImage"] {
            let path = conf["bundle"]["windows"]["nsis"][image].as_str().unwrap();
            assert!(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path).exists(), "{path}");
        }
    }

    /// The Windows installer asks for its language first (English, Korean or
    /// Japanese), shows its own pages in it, passes it to the computer check
    /// (prereqs-text.json) and makes it the window's language (ui-language).
    /// An update or an unattended install asks nothing and keeps the window's.
    #[test]
    fn the_windows_installer_speaks_english_korean_and_japanese() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let nsis = &conf["bundle"]["windows"]["nsis"];
        assert_eq!(nsis["languages"], serde_json::json!(["English", "Korean", "Japanese"]));
        assert_eq!(nsis["displayLanguageSelector"], true);
        assert_eq!(conf["bundle"]["resources"]["installer/prereqs-text.json"], "prereqs-text.json");
        // A Windows checkout may have CRLF line endings; the checks below look across lines.
        let (nsi, page) = (include_str!("../installer/installer.nsi").replace("\r\n", "\n"), include_str!("../installer/prereqs-page.nsh").replace("\r\n", "\n"));
        let (nsi, page) = (nsi.as_str(), page.as_str());
        let webview = include_str!("../installer/webview2-me7.nsh");
        let universal = include_str!("../installer/universal.nsi");
        for (file, lang, languages) in [
            ("lang.nsh", include_str!("../installer/lang.nsh"), ["${LANG_ENGLISH}", "${LANG_KOREAN}", "${LANG_JAPANESE}"]),
            ("universal-lang.nsh", include_str!("../installer/universal-lang.nsh"), ["${LANG_ENGLISH}", "${LANG_KOREAN}", "${LANG_JAPANESE}"]),
        ] {
            assert!(lang.starts_with('\u{feff}'), "{file} is UTF-8 with a byte order mark, so makensis reads it as Unicode");
            // Every string in all three languages, and every one used is defined.
            let names: std::collections::BTreeSet<&str> = lang.lines().filter_map(|l| l.strip_prefix("LangString ")).filter_map(|l| l.split_whitespace().next()).collect();
            for name in &names {
                for language in languages {
                    assert!(lang.contains(&format!("LangString {name} {language} \"")), "{file}: {name} in {language}");
                }
            }
            let users = if file == "lang.nsh" { [nsi, page, webview].join("\n") } else { universal.to_string() };
            for used in users.split("$(").skip(1).filter_map(|rest| rest.split(')').next()) {
                if used.starts_with("me7") {
                    assert!(names.contains(used), "{file}: $({used}) is not defined");
                }
            }
        }
        assert!(nsi.contains("!include \"${TAURIDIR}\\installer\\lang.nsh\""));
        assert!(nsi.contains("!define MUI_LANGDLL_ALWAYSSHOW"));
        let ask = nsi.find("!insertmacro MUI_LANGDLL_DISPLAY").unwrap();
        let guard = &nsi[..ask];
        assert!(guard.ends_with("${AndIf} $UpdateMode <> 1\n      ") || guard.contains("${AndIf} $UpdateMode <> 1"), "no language question in an update");
        assert!(nsi.contains("FileOpen $R8 \"$LOCALAPPDATA\\ME7LabHydrator\\ui-language\" w"), "the window's language");
        // Windows language ids, not ${LANG_KOREAN}: the page is included before
        // the language files define those, and an undefined one never equals
        // the id, so every choice read as English (makensis warning 6000).
        for (id, code) in [("1042", "ko"), ("1041", "ja")] {
            assert!(nsi.contains(&format!("$LANGUAGE = {id}\n      StrCpy $R9 \"{code}\"")), "{code}");
            assert!(page.contains(&format!("$LANGUAGE = {id}\n    StrCpy $ME7Lang \"{code}\"")), "{code}");
            assert!(crate::UI_LANGUAGES.contains(&code));
        }
        assert!(!nsi.contains("$LANGUAGE = ${LANG_") && !page.contains("$LANGUAGE = ${LANG_"), "no language define in a comparison");
        assert!(page.contains("-StatusFile \"$ME7Ini\" -Lang $ME7Lang"));
        let prereqs = include_str!("../installer/prereqs.ps1");
        assert!(prereqs.contains("[string]$Lang = ''") && prereqs.contains("'prereqs-text.json'"));
        assert!(prereqs.contains("'detail=' + ((Tr $Steps[$key].detail)") && prereqs.contains("'hint=' + ((Tr $Steps[$key].hint)"), "only the installer page's status file is translated");
        assert!(prereqs.is_ascii(), "Windows PowerShell reads a script without a byte order mark in the PC's code page");
    }

    /// Up to 1.0.61 the app had another name, and with it another folder,
    /// Start menu entry and entry in Installed apps. Setup moves an install
    /// under that name over, after the new files are in place.
    #[test]
    fn setup_moves_an_install_under_the_earlier_name_over() {
        let nsi = include_str!("../installer/installer.nsi").replace("\r\n", "\n");
        let earlier = include_str!("../installer/earlier-name.nsh");
        for name in ["!define EARLIER_NAME \"E7 Lab Hydrator\"", "!define EARLIER_EXE \"e7-lab-hydrator.exe\"", "!define EARLIER_DATA \"$LOCALAPPDATA\\E7LabHydrator\""] {
            assert!(earlier.contains(name), "{name}");
        }
        let at = |text: &str| nsi.find(text).unwrap_or_else(|| panic!("installer.nsi: {text}"));
        assert!(at("Call ME7FindEarlier") < at("Call RestorePreviousInstallLocation"), "found before the folder is chosen");
        assert!(at("!insertmacro CheckIfAppIsRunning \"$EarlierDir\\${EARLIER_EXE}\"") < at("File \"${MAINBINARYSRCPATH}\""), "closed before anything changes");
        assert!(at("Call ME7RemoveEarlier") > at("WriteUninstaller"), "removed only once the new one is there");
        let held = nsi.matches("!insertmacro ME7_LAB_RUN_HELD \"${EARLIER_DATA}\"").count();
        assert_eq!(held, 1, "a lab run of the earlier version is not cut off either");
        for file in ["prereqs.ps1", "prereqs-text.json", "uninstall.exe", "e7lab.cmd"] {
            assert!(earlier.contains(&format!("Delete \"$EarlierDir\\{file}\"")), "{file} goes");
        }
    }

    /// One Windows download for Intel/AMD and ARM: universal.nsi carries both
    /// setup programs, runs the one for this PC's processor with the same
    /// command line, and hands back its exit code. It downloads nothing.
    #[test]
    fn the_windows_installer_picks_the_processor_and_passes_everything_on() {
        let nsi = include_str!("../installer/universal.nsi");
        assert!(nsi.contains("!include x64.nsh") && nsi.contains("${If} ${IsNativeARM64}") && nsi.contains("${ElseIf} ${IsNativeAMD64}"));
        assert!(nsi.contains("\"${ARM64_SETUP}\"") && nsi.contains("\"${X64_SETUP}\""), "both setups are inside");
        assert!(nsi.contains("SilentInstall silent") && nsi.contains("RequestExecutionLevel user"), "no pages of its own, no elevation");
        assert!(nsi.contains("${GetParameters} $R0") && nsi.contains("ExecWait '\"$PLUGINSDIR\\ME7-Lab-Hydrator-setup.exe\" $R0' $R1"), "the command line passes through");
        assert!(nsi.contains("StrCpy $R0 \"$R0 /D=$INSTDIR\""), "a folder given with /D= reaches the app's installer");
        assert!(nsi.contains("SetErrorLevel $R1"), "the app installer's exit code is the result");
        assert!(nsi.contains("${GetOptions} $2 \"/S\" $3") && nsi.contains("${GetOptions} $2 \"/P\" $3"), "a second silent or passive setup waits instead of asking");
        let lang = include_str!("../installer/universal-lang.nsh");
        assert!(nsi.contains("!include \"universal-lang.nsh\"") && nsi.contains("$(me7uNot64)") && lang.contains("needs 64-bit Windows") && nsi.contains("SetErrorLevel 1"));
        assert!(!lang.contains("http"), "nothing is downloaded");
        assert!(!nsi.contains("http") && !nsi.contains("NSISdl") && !nsi.contains("inetc"), "nothing is downloaded");
        assert!(nsi.contains("VIAddVersionKey \"CompanyName\" \"Patrick Shim\""));
    }

    /// PowerShell does not wait for a window program: Windows installs get
    /// me7lab.cmd, which does, and output already sent to a pipe or a file
    /// stays there instead of going to the console.
    #[test]
    fn the_windows_command_line_works_from_powershell() {
        let windows: serde_json::Value = serde_json::from_str(include_str!("../tauri.windows.conf.json")).unwrap();
        assert_eq!(windows["bundle"]["resources"]["installer/me7lab.cmd"], "me7lab.cmd");
        let wrapper = include_str!("../installer/me7lab.cmd");
        assert!(wrapper.contains("\"%~dp0me7-lab-hydrator.exe\" cli %*") && wrapper.contains("exit /b %ERRORLEVEL%"));
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert!(conf["bundle"]["resources"].get("installer/me7lab.cmd").is_none(), "Windows only, not in the Mac app");
        let main = include_str!("main.rs");
        assert!(main.find("GetStdHandle(STD_OUTPUT_HANDLE)").unwrap() < main.find("AttachConsole(ATTACH_PARENT_PROCESS);").unwrap());
    }

    /// Runs the script's own Test-LabAppSafe with sample apps (C1: a tagged
    /// app made by someone else is never adopted). Skipped without PowerShell.
    #[test]
    fn a_tagged_app_is_reused_only_when_it_is_safe() {
        let start = SCRIPT.find("# BEGIN Select-LabApp").expect("marker");
        let end = SCRIPT.find("# END Select-LabApp").expect("marker");
        let function = &SCRIPT[start..end];
        let cases = r#"
$me = 'me'
$ok = @{ tags = @('me7-lab-hydrator'); publicClient = @{ redirectUris = @('http://localhost') }; passwordCredentials = @(); keyCredentials = @() }
$mine = @{ tags = @(); publicClient = @{ redirectUris = @('http://localhost') }; passwordCredentials = @(); keyCredentials = @() }
$secret = @{ tags = @('me7-lab-hydrator'); publicClient = @{ redirectUris = @('http://localhost') }; passwordCredentials = @(@{ keyId = 'x' }); keyCredentials = @() }
$redirect = @{ tags = @('me7-lab-hydrator'); publicClient = @{ redirectUris = @('http://localhost') }; web = @{ redirectUris = @('https://evil.example/cb') }; passwordCredentials = @(); keyCredentials = @() }
@(
  (Test-LabAppSafe $ok @('me') 0 $me),
  (Test-LabAppSafe $ok @('someone') 0 $me),
  (Test-LabAppSafe $secret @('me') 0 $me),
  (Test-LabAppSafe $ok @('me') 1 $me),
  (Test-LabAppSafe $redirect @('me') 0 $me),
  (Test-LabAppSafe $mine @('me') 0 $me),
  (Test-LabAppSafe $ok @('me', 'someone') 0 $me),
  (Test-LabAppSafe $ok @() 0 $me)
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
            [
                "[]",
                "[you are not an owner]",
                "[it has secrets or certificates]",
                "[it has federated credentials]",
                "[it has other redirect addresses]",
                "[tenant setup did not create it (it has no me7-lab-hydrator tag)]",
                "[other accounts also own it]",
                "[]"
            ],
            "{text}{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn the_known_app_is_looked_up_first_but_adopted_only_when_setup_made_it() {
        let known = SCRIPT.find("if ($KnownAppId)").expect("known app lookup");
        let tagged = known + SCRIPT[known..].find("tags/any(t:t eq '$tag')").expect("tagged lookup");
        // An app registration entered by hand is checked like any other: never
        // renamed, re-tagged or consented unless tenant setup made it.
        let checked = &SCRIPT[known..tagged];
        assert!(checked.contains("$why = Get-ReuseRefusal $knownApp") && checked.contains("unchanged"));
        assert!(SCRIPT.contains("Test-LabAppSafe $App $owners $federated"));
        assert!(SCRIPT.contains("$_ -in 'me7-lab-hydrator', 'e7-lab-hydrator'"));
    }

    #[test]
    fn failure_detail_prefers_script_error_and_strips_colour() {
        let lines = vec![
            "\u{1b}[31;1mException: C:\\tmp\\bootstrap.ps1:72\u{1b}[0m".to_string(),
            "\u{1b}[36;1mLine |\u{1b}[0m".to_string(),
            "ME7LAB-ERROR: Something specific (bootstrap.ps1 line 72)".to_string(),
        ];
        assert_eq!(failure_detail(&lines), "Something specific (bootstrap.ps1 line 72)");
        let raw = vec!["\u{1b}[31;1mException: boom\u{1b}[0m".to_string(), "\u{1b}[36;1mLine |\u{1b}[0m".to_string()];
        assert_eq!(failure_detail(&raw), "Exception: boom Line |");
    }

    #[test]
    fn script_skips_unknown_scopes_instead_of_failing() {
        assert!(SCRIPT.contains("ME7LAB-ERROR:"));
        assert!(SCRIPT.contains("$skipped += $name"));
        assert!(!SCRIPT.contains("has no delegated permission named"));
    }

    #[test]
    fn result_line_is_found_after_other_output() {
        let out = "noise\nME7LAB-RESULT:{\"appId\":\"12345678-1234-4321-9876-123456789abc\",\"tenantId\":\"t\",\"tenantName\":\"Contoso\"}\n";
        let r = parse_output(out).unwrap();
        assert_eq!(r.app_id, "12345678-1234-4321-9876-123456789abc");
        assert_eq!(r.tenant_name, "Contoso");
    }

    #[test]
    fn missing_or_invalid_results_are_errors() {
        assert!(parse_output("nothing here").is_err());
        assert!(parse_output("ME7LAB-RESULT:{\"appId\":\"not-a-guid\"}").is_err());
        assert!(parse_output("ME7LAB-RESULT:{\"removed\":true}").unwrap().removed);
    }

    #[test]
    fn script_grants_to_the_operator_only_and_tags_the_app() {
        assert!(SCRIPT.contains("consentType = 'Principal'"));
        assert!(!SCRIPT.contains("AllPrincipals"));
        assert!(SCRIPT.contains("signInAudience         = 'AzureADMyOrg'"));
        assert!(SCRIPT.contains("me7-lab-hydrator"));
    }

    /// The app's own sign-in is enough: with the token the script makes plain
    /// Graph web calls, never looks for or installs the Graph PowerShell
    /// module (some organisations block the PowerShell Gallery), shows Graph's
    /// own reason when a call is refused, and never prints the token. Runs
    /// the real script against a stand-in for Graph in every PowerShell found.
    #[test]
    fn tenant_setup_needs_no_powershell_module() {
        let shells: Vec<String> = shells().into_iter().filter(|shell| std::process::Command::new(shell).args(["-NoProfile", "-Command", "exit 0"]).output().is_ok()).collect();
        if shells.is_empty() {
            eprintln!("PowerShell not found; skipped");
            return;
        }
        let dir = std::env::temp_dir().join(format!("e7lab-bootstrap-test-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("bootstrap.ps1");
        let mock = dir.join("mock.ps1");
        std::fs::write(&script, SCRIPT).unwrap();
        std::fs::write(&mock, include_str!("testdata/bootstrap-mock.ps1")).unwrap();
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
            format!("{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
        };
        for shell in &shells {
            let made = run(shell, "create");
            assert!(made.contains(r#"ME7LAB-RESULT:{"appId":"new-app""#) || made.contains(r#""appId":"new-app""#), "{shell}: {made}");
            assert!(made.contains("ENV LEFT: []"), "{shell}: the token leaves the environment: {made}");
            assert!(!made.contains("Installing the Microsoft.Graph"), "{shell}: {made}");
            let unnamed = run(shell, "noorg");
            assert!(unnamed.contains(r#""tenantId":"aaaaaaaa-1111-2222-3333-444444444444""#), "{shell}: a refused /organization only loses the name: {unnamed}");
            assert!(unnamed.contains(r#""tenantName":"""#), "{shell}: {unnamed}");
            let mine = run(shell, "byhand");
            assert!(mine.contains("Leaving the app registration my-app (My own app) unchanged: tenant setup did not create it"), "{shell}: {mine}");
            assert!(mine.contains(r#""appId":"new-app""#) && !mine.contains("unexpected PATCH"), "{shell}: an app entered by hand is never patched: {mine}");
            let removed = run(shell, "remove");
            assert!(removed.contains(r#""tenantId":"aaaaaaaa-1111-2222-3333-444444444444""#), "{shell}: the tenant comes from the token: {removed}");
            assert!(removed.contains("was left in place: you are not an owner") && !removed.contains("CALL DELETE https://graph.microsoft.com/v1.0/applications") && !removed.contains("unexpected"), "{shell}: a registration you do not own is never deleted: {removed}");
            assert!(removed.contains("CALL DELETE https://graph.microsoft.com/v1.0/oauth2PermissionGrants/gr1"), "{shell}: your consent to it is removed: {removed}");
            assert!(parse_output(&removed).unwrap().kept.contains("Delete it under App registrations"), "{shell}: {removed}");
            let mine = run(shell, "removemine");
            assert!(mine.contains("Deleting the lab app registration") && !mine.contains("unexpected"), "{shell}: {mine}");
            let coowned = run(shell, "coowned");
            assert!(coowned.contains("ME7LAB-ERROR: The lab's app registration lab-app") && coowned.contains("other accounts also own it"), "{shell}: {coowned}");
            assert!(!coowned.contains("POST v1.0/applications") && !coowned.contains("Creating the lab app registration"), "{shell}: no second registration: {coowned}");
            let refused = run(shell, "error");
            assert!(refused.contains("ME7LAB-ERROR: Microsoft Graph refused GET v1.0/applications: Insufficient privileges"), "{shell}: {refused}");
            assert!(!refused.contains("eyJhbGciOiJub25lIn0"), "{shell}: the token is never printed");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
