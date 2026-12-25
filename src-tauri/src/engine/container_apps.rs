//! Azure Container Apps: host names with Azure's free certificate, as Juice
//! Shop, DVWA and WebGoat use them.

use super::arm::{state, text};
use super::StepCtx;
use crate::api::Method;
use serde_json::Value;


pub const APP_API: &str = "api-version=2024-03-01";

pub fn custom_domains(app: &Value) -> Vec<Value> {
    app.pointer("/properties/configuration/ingress/customDomains").and_then(Value::as_array).cloned().unwrap_or_default()
}

/// Whether the app serves `host` with a certificate.
pub fn host_bound(app: &Value, host: &str) -> bool {
    custom_domains(app).iter().any(|d| text(d, "/name").eq_ignore_ascii_case(host) && text(d, "/bindingType") == "SniEnabled" && !text(d, "/certificateId").is_empty())
}

/// Azure's own check of the host name.
pub struct Analysis {
    pub accepted: bool,
    /// Another container app already uses the host name: waiting does not help.
    pub conflict: bool,
    /// What Azure says when it does not accept it.
    pub why: String,
}

pub fn analysis(body: &Value) -> Analysis {
    let conflict = body.get("hasConflictOnManagedEnvironment").and_then(Value::as_bool) == Some(true) || !text(body, "/conflictingContainerAppResourceId").is_empty();
    let why = match text(body, "/customDomainVerificationFailureInfo/message") {
        m if !m.is_empty() => m,
        _ if conflict => "another container app already uses this host name".into(),
        _ => "the CNAME or asuid record is not visible to Azure yet".into(),
    };
    Analysis { accepted: text(body, "/customDomainVerificationTest") == "Passed" && !conflict, conflict, why }
}

/// Azure's check of `host` for the container app at `app` (its address
/// without api-version).
pub async fn azure_accepts(ctx: &StepCtx<'_>, app: &str, host: &str) -> Result<Analysis, String> {
    let url = format!("{app}/listCustomHostNameAnalysis?customHostname={host}&{APP_API}");
    let body = ctx.api.call(Method::Post, &url, None).await.map_err(|e| e.to_string())?;
    Ok(analysis(&body))
}

/// How long to wait for Azure to see new DNS records: public DNS shows a
/// change at once, Azure's DNS can keep the old answer for a few minutes.
const ACCEPT_TRIES: u32 = 20;

/// Waits until Azure accepts the host name for the container app at `app`, up
/// to about 10 minutes. `advice`: what to do when it does not.
pub async fn wait_accepted(ctx: &StepCtx<'_>, app: &str, host: &str, advice: &str) -> Result<(), String> {
    let mut why = String::new();
    for attempt in 0..ACCEPT_TRIES {
        let check = azure_accepts(ctx, app, host).await?;
        if check.accepted {
            return Ok(());
        }
        if check.conflict {
            return Err(format!("Azure can't connect {host}: {}. Remove the host name from the other container app, or choose another host name in Lab options, then choose Continue hydrating.", check.why));
        }
        why = check.why;
        if attempt % 2 == 0 {
            ctx.note(format!(
                "Azure doesn't see the records for {host} yet ({why}). A DNS change can take a few minutes to reach Azure; the app checks every 30 seconds, for up to 10 minutes."
            ));
        }
        super::stop::pause(&ctx.lab.lab_id, super::POLL * 3).await?;
    }
    // Two texts: what happened, and what to do for this app.
    Err([format!("Azure still can't connect {host} after 10 minutes: {why}."), advice.to_owned()].join(" "))
}

/// Waits for the managed certificate (Azure checks the CNAME, then issues
/// it). `advice`: what to do when Azure cannot.
pub async fn wait_certificate(ctx: &StepCtx<'_>, url: &str, host: &str, advice: &str) -> Result<Value, String> {
    for attempt in 0..(25 * 6) {
        let cert = ctx.api.get(url).await.map_err(|e| e.to_string())?;
        match state(&cert).as_str() {
            "Succeeded" => return Ok(cert),
            "Failed" | "Canceled" | "DeleteFailed" => {
                let why = text(&cert, "/properties/error");
                // Removed so the next run asks for a new one.
                ctx.api.delete(url).await.map_err(|e| e.to_string())?;
                // Two texts: what happened, and what to do for this app.
                let failed = format!("Azure could not issue the certificate for {host}{}.", if why.is_empty() { String::new() } else { format!(" ({why})") });
                return Err([failed, advice.to_owned()].join(" "));
            }
            _ => {
                // About once a minute (the app checks every 10 seconds).
                if attempt % 6 == 5 {
                    ctx.note(still_issuing_note(host, (attempt + 1) / 6));
                }
                super::stop::pause(&ctx.lab.lab_id, super::POLL).await?;
            }
        }
    }
    Err(format!("The certificate for {host} is still being issued after 25 minutes. Choose Continue hydrating in a few minutes: the app picks up where it left off."))
}

/// Said when the app asks Azure for the certificate.
pub fn issuing_note(host: &str) -> String {
    format!("Asking Azure for a free certificate for {host}. This usually takes 5 to 15 minutes, at most about 20. Until it is done, https://{host} does not open in a browser: a connection error such as ERR_CONNECTION_RESET is expected.")
}

/// Said about once a minute while Azure issues the certificate.
pub fn still_issuing_note(host: &str, minutes: u32) -> String {
    format!("Azure is still issuing the certificate for {host}: {minutes} min so far, usually 5 to 15, at most about 20. https://{host} opens once this step is done.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn azure_check_tells_a_conflict_from_records_it_does_not_see_yet() {
        let ok = analysis(&json!({ "customDomainVerificationTest": "Passed", "hasConflictOnManagedEnvironment": false }));
        assert!(ok.accepted && !ok.conflict);
        let not_yet = analysis(&json!({ "customDomainVerificationTest": "Failed", "customDomainVerificationFailureInfo": { "message": "A CNAME record pointing from juice.contoso.com to app was not found." } }));
        assert!(!not_yet.accepted && !not_yet.conflict && not_yet.why.contains("CNAME"));
        let taken = analysis(&json!({ "customDomainVerificationTest": "Passed", "hasConflictOnManagedEnvironment": true }));
        assert!(!taken.accepted && taken.conflict && taken.why.contains("another container app"));
    }

    #[test]
    fn a_host_counts_as_connected_only_with_its_certificate() {
        let app = |binding: &str, cert: &str| json!({ "properties": { "configuration": { "ingress": { "customDomains": [{ "name": "juice.contoso.com", "bindingType": binding, "certificateId": cert }] } } } });
        assert!(host_bound(&app("SniEnabled", "/cert"), "Juice.Contoso.com"));
        assert!(!host_bound(&app("Disabled", ""), "juice.contoso.com"));
        assert!(!host_bound(&app("SniEnabled", "/cert"), "other.contoso.com"));
    }
}
