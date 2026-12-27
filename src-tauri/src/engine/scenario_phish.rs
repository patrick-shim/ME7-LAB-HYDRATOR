//! The test phish for Perception's triage demo: one harmless lure mailed from
//! the lab admin's mailbox to itself. Reporting it in Outlook (Report >
//! Report phishing) raises Defender for Office's alert "Email reported by user
//! as malware or phish", the email alert Microsoft's phishing triage agent
//! works on. Nothing about it needs undoing: it is one message in your own
//! mailbox, and its link opens example.com.

use super::StepCtx;
use crate::api::{ApiError, Method};
use serde_json::json;

/// When the last test phish was sent, its subject and the mailbox it went to.
pub const PHISH_AT: &str = "scenarioPhishAt";
pub const PHISH_SUBJECT_KEY: &str = "scenarioPhishSubject";
pub const PHISH_TO: &str = "scenarioPhishTo";
/// The permission the lab app needs to send it (added in 1.0.29).
pub const MAIL_SEND: &str = "Mail.Send";
/// Microsoft's name for the alert a reported message raises.
pub const ALERT: &str = "Email reported by user as malware or phish";

const SEND_MAIL: &str = "https://graph.microsoft.com/v1.0/me/sendMail";
const LINK: &str = "https://www.example.com/payroll/confirm";

/// How the lure's subject starts, on every set.
pub const SUBJECT: &str = r"Action needed: confirm your payroll details";

/// The lure's subject, with the time it was sent so each demo's message is
/// easy to find.
pub fn subject(at: &str) -> String {
    format!("{SUBJECT} before Friday (ref {at})")
}

/// The lure: the usual pressure, a link that looks like a sign-in page, and a
/// footer that says what it is.
pub fn message(to: &str, subject: &str) -> serde_json::Value {
    let content = format!(
        "<p>Hello,</p>\
         <p>Our payroll provider moves to a new system this month. To keep receiving your salary without delay, \
         confirm your bank details before Friday 17:00. Accounts that are not confirmed are paused.</p>\
         <p><a href=\"{LINK}\">Confirm my payroll details</a></p>\
         <p>Payroll Services</p>\
         <hr><p style=\"color:#888;font-size:11px\">ME7 Lab test message, sent by Microsoft ME7 Lab Hydrator to your own mailbox for \
         the Perception triage demo. It is harmless: the link opens example.com. Report it with Report &gt; Report phishing.</p>"
    );
    json!({
        "message": {
            "subject": subject,
            "body": { "contentType": "HTML", "content": content },
            "toRecipients": [{ "emailAddress": { "address": to } }],
        },
        "saveToSentItems": false,
    })
}

/// Sends the lure to the signed-in admin and records it. The sentence it
/// returns says where to find it and what to do with it.
pub async fn send(ctx: &StepCtx<'_>) -> Result<String, String> {
    let to = ctx.lab.operator_upn.trim();
    if to.is_empty() {
        return Err("The app does not know your account's mailbox yet: sign in again on Connect, then send the signals again.".into());
    }
    let subject = subject(&chrono::Local::now().format("%m%d-%H%M").to_string());
    if let Err(e) = ctx.api.call(Method::Post, SEND_MAIL, Some(message(to, &subject))).await {
        let text = e.to_string();
        // Graph answers an account without a mailbox with 404 or 401 and these codes.
        if text.contains("MailboxNotEnabledForRESTAPI") || text.contains("MailboxNotFound") {
            return Err(format!("Your account {to} has no Exchange Online mailbox, so there is no test phish to report: give it a license with Exchange Online, then send the signals again."));
        }
        if matches!(e, ApiError::Permission(_)) {
            return Err(format!(
                "The lab app may not send mail in this tenant yet ({MAIL_SEND}, added in 1.0.29). On Connect, choose Set up this tenant again as a Global Administrator, then send the signals again."
            ));
        }
        return Err(text);
    }
    ctx.set_output(PHISH_SUBJECT_KEY, &subject)?;
    ctx.set_output(PHISH_TO, to)?;
    ctx.set_output(PHISH_AT, &chrono::Local::now().format("%Y-%m-%d %H:%M").to_string())?;
    Ok(format!("Mailed a harmless test phish to {to}: \"{subject}\"."))
}

/// Seen 2026-12-18: Defender's built-in alert tuning closed the alert the
/// moment it was raised, which a triage playbook may then skip.
pub const AUTO_RESOLVED: &str = "Defender's built-in alert tuning may close that alert at once (Resolved, assigned to Suppression rule): to triage it, open it, choose Manage alert and set its status back to New.";

/// What to do with it, for the Triage alert playbook.
pub fn how(to: &str, subject: &str) -> String {
    let report = format!("In Outlook as {to}, open the test phish \"{subject}\" and choose Report > Report phishing: within minutes Defender raises the alert \"{ALERT}\".");
    format!("{report} {AUTO_RESOLVED}")
}
