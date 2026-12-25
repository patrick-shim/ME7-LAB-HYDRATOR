//! Deployments of an Azure template: started, waited for, and why one failed.

use super::arm::state;
use super::StepCtx;
use crate::api::Method;
use serde_json::{json, Value};
use std::time::Duration;

#[cfg(not(test))]
const POLL: Duration = Duration::from_secs(20);
#[cfg(test)]
const POLL: Duration = Duration::from_millis(1);

/// Why Azure did not build what was asked: its code, empty when it named
/// none, and its message.
pub type Refusal = (String, String);

/// Azure's answers that mean no room for a size, now or within the quota:
/// another size may still fit.
const NO_ROOM: &[&str] = &["SkuNotAvailable", "AllocationFailed", "ZonalAllocationFailed", "OverconstrainedAllocationRequest", "OverconstrainedZonalAllocationRequest", "QuotaExceeded", "OperationNotAllowed"];

/// Whether Azure refused a size for want of room or quota.
pub fn no_room(answer: &str) -> bool {
    NO_ROOM.iter().any(|code| answer.contains(code))
}

/// Where a deployment of the lab is, by its name in the resource group at
/// `group_url`.
pub fn url(group_url: &str, lab_id: &str, name: impl Into<String>) -> String {
    format!("{group_url}/providers/Microsoft.Resources/deployments/{}?api-version=2021-04-01", super::naming::named(lab_id, name))
}

/// A template embedded in the app, with the lab's names in it.
pub fn template(lab_id: &str, text: &str) -> Result<Value, String> {
    serde_json::from_str(&super::naming::named(lab_id, text)).map_err(|e| format!("Bad embedded template: {e}"))
}

/// Whether Azure still works on the deployment.
pub fn in_progress(deployment: &Value) -> bool {
    matches!(state(deployment).as_str(), "Running" | "Accepted" | "Creating")
}

/// The same for the deployment at `url`, when there is one.
pub async fn is_running(ctx: &StepCtx<'_>, url: &str) -> Result<bool, String> {
    Ok(ctx.api.get_opt(url).await?.as_ref().is_some_and(in_progress))
}

/// Starts a deployment and waits until it ended. `vm`: the virtual
/// machine it builds, named while it runs.
pub async fn run(ctx: &StepCtx<'_>, url: &str, template: &Value, parameters: Value, vm: &str) -> Result<Result<Value, Refusal>, String> {
    let body = json!({ "properties": { "mode": "Incremental", "template": template, "parameters": parameters } });
    match ctx.api.call(Method::Put, url, Some(body)).await {
        // Azure checks sizes and policies before it builds anything: a 400 names them.
        Err(e) => Ok(Err((String::new(), e.to_string()))),
        Ok(_) => ended(ctx, url, vm).await,
    }
}

/// Waits until a deployment ended, at most 30 minutes: Ok when it is built.
pub async fn ended(ctx: &StepCtx<'_>, url: &str, vm: &str) -> Result<Result<Value, Refusal>, String> {
    let started = tokio::time::Instant::now();
    loop {
        super::stop::pause(&ctx.lab.lab_id, POLL).await?;
        let deployment = ctx.api.get(url).await?;
        match state(&deployment).as_str() {
            "Succeeded" => return Ok(Ok(deployment)),
            "Failed" | "Canceled" => return Ok(Err(refusal(&deployment))),
            _ if started.elapsed() > Duration::from_secs(30 * 60) => {
                return Err(format!("Azure is still building {vm} after 30 minutes. Choose Continue hydrating later to check again."));
            }
            _ => ctx.note(format!("Azure is building {vm} ({} min so far)…", started.elapsed().as_secs() / 60)),
        }
    }
}

/// Why a deployment failed: the first code, and every resource's reason.
fn refusal(deployment: &Value) -> Refusal {
    let found = deployment.pointer("/properties/error").map(causes).unwrap_or_default();
    let code = found.first().map(|(code, _)| code.clone()).unwrap_or_default();
    let message = match found.as_slice() {
        [] => String::new(),
        [(_, one)] => one.clone(),
        many => many.iter().map(|(code, message)| format!("{code}: {message}")).collect::<Vec<_>>().join(" Also "),
    };
    (code, message)
}

/// Every failure a deployment's error holds, deepest first: a deployment
/// that failed for two resources names both.
pub fn causes(error: &Value) -> Vec<(String, String)> {
    let details = error.get("details").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut found: Vec<(String, String)> = details.iter().filter_map(cause).collect();
    found.dedup();
    if found.is_empty() {
        found.extend(cause(error));
    }
    found
}

/// The innermost code and message of a deployment's error: Azure wraps the
/// cause in layers of details, sometimes as JSON inside a message.
pub fn cause(error: &Value) -> Option<(String, String)> {
    let parsed;
    let error = match error.get("message").and_then(Value::as_str).map(str::trim) {
        Some(m) if m.starts_with('{') && error.get("details").is_none() => match serde_json::from_str::<Value>(m) {
            Ok(inner) => {
                parsed = inner;
                parsed.get("error").unwrap_or(&parsed)
            }
            Err(_) => error,
        },
        _ => error,
    };
    let details = error.get("details").and_then(Value::as_array).cloned().unwrap_or_default();
    // A detail that explains more beats this layer's summary.
    for detail in &details {
        if let Some(found) = cause(detail) {
            return Some(found);
        }
    }
    let message = error.get("message").and_then(Value::as_str).unwrap_or_default().trim();
    if message.is_empty() {
        return None;
    }
    let code = error.get("code").and_then(Value::as_str).unwrap_or("Failed");
    Some((code.to_owned(), message.to_owned()))
}

/// What Azure answered, as the window shows it and closed as a sentence, to
/// stand between the app's own sentences. An answer to a refused request is
/// the API client's wording ("PUT /… returned 400 (…): …"): left as that
/// before the advice, the advice would be cut off with it where it is shown.
pub fn said_by_azure(message: &str) -> String {
    super::closed(&super::readable_message(message))
}
