//! Azure resources, whatever they are: how to read their state, wait for one
//! to be ready, and say what is left to do.

pub use super::answers::text;
use super::{naming, Inspection, StepCtx};
use crate::api::{Method, ARM};
use serde_json::{json, Value};
use std::time::Duration;

/// Resource groups.
pub const GROUP_API: &str = "api-version=2021-04-01";
/// Role assignments.
pub const ROLE_API: &str = "api-version=2022-04-01";

/// The plan line of a step whose option is off.
pub const NOT_CHOSEN: &str = "Not chosen in Lab options.";

/// Azure's own word for how far a resource is, such as Succeeded.
pub fn state(value: &Value) -> String {
    text(value, "/properties/provisioningState")
}

/// Azure is deleting it, or will shortly: Container Apps marks an
/// environment ScheduledForDelete before Deleting.
pub fn deleting(resource: &Value) -> bool {
    matches!(state(resource).as_str(), "Deleting" | "ScheduledForDelete")
}

/// Whether an ARM resource must be written: it is missing, or its last
/// create ended as Failed or Canceled (writing it again retries).
pub fn needs_put(existing: Option<&Value>) -> bool {
    match existing {
        None => true,
        Some(v) => matches!(state(v).as_str(), "Failed" | "Canceled"),
    }
}

/// Waits until a resource is ready, up to `minutes`.
pub async fn wait_ready(ctx: &StepCtx<'_>, url: &str, what: &str, minutes: u64) -> Result<Value, String> {
    let polls = minutes * 6;
    for attempt in 0..polls {
        let current = match ctx.api.get_opt(url).await? {
            Some(current) => current,
            // Gone while waiting: Azure was deleting it (Container Apps first
            // marks an environment ScheduledForDelete).
            None => return Err(format!("{what} was deleted by Azure while the app waited for it. Choose Continue hydrating in a few minutes: the app then makes it again.")),
        };
        match state(&current).as_str() {
            "Succeeded" | "Active" => return Ok(current),
            "Deleting" | "ScheduledForDelete" => {
                return Err(format!("{what} is being deleted. Choose Continue hydrating in a few minutes: the app then makes it again."));
            }
            "Failed" | "Canceled" => {
                // Only a reason Azure gave is known not to clear by itself.
                return Err(match failure_reason(ctx, url, &current).await {
                    Some(reason) => format!(
                        "{what} ended as {}: {reason}. Choose Continue hydrating to create it again; if the same reason comes back, it will not clear by itself.",
                        state(&current)
                    ),
                    None => format!("{what} ended as {} and Azure gave no reason. Choose Continue hydrating to create it again.", state(&current)),
                });
            }
            other => {
                if attempt % 6 == 5 {
                    ctx.note(format!("{what} is still being created ({other})."));
                }
                super::stop::pause(&ctx.lab.lab_id, super::POLL).await?;
            }
        }
    }
    Err(format!("{what} is still being created. Choose Continue hydrating in a few minutes."))
}

/// Why Azure could not build a resource, where it says: a container app's
/// latest revision (image pull, crash on start), or the resource's own error.
async fn failure_reason(ctx: &StepCtx<'_>, url: &str, current: &Value) -> Option<String> {
    let mut parts = Vec::new();
    for key in ["/properties/provisioningError", "/properties/error/message", "/properties/statusMessage"] {
        if let Some(text) = current.pointer(key).and_then(Value::as_str).filter(|t| !t.trim().is_empty()) {
            parts.push(text.trim().to_owned());
        }
    }
    let revision = text(current, "/properties/latestRevisionName");
    if url.contains("/containerApps/") && !revision.is_empty() {
        let (path, query) = url.split_once('?').unwrap_or((url, ""));
        if let Ok(Some(rev)) = ctx.api.get_opt(&format!("{path}/revisions/{revision}?{query}")).await {
            for key in ["/properties/provisioningError", "/properties/runningStateDetails"] {
                if let Some(text) = rev.pointer(key).and_then(Value::as_str).filter(|t| !t.trim().is_empty()) {
                    parts.push(text.trim().to_owned());
                }
            }
        }
    }
    parts.dedup();
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// The plan line for a resource that exists but is not built.
pub fn finish_or_again(what: &str, resource: &Value) -> String {
    match state(resource).as_str() {
        failed @ ("Failed" | "Canceled") => format!("Create {what} again (the last try ended as {failed})"),
        other => format!("Wait for Azure to finish {what} (now {other})"),
    }
}

/// Inspection while the option is off: nothing to do, but say so when an
/// earlier run built this part and it is still there.
pub fn not_chosen(ctx: &StepCtx<'_>, url: &str, what: &str) -> Result<Inspection, String> {
    Ok(Inspection::Done {
        evidence: if ctx.recorded(url)? {
            // Written out in full (not after NOT_CHOSEN) so the window finds it to translate.
            format!("Not chosen in Lab options. {what} from an earlier run is still in the lab: Dehydrate removes it, or choose the option again to use it.")
        } else {
            NOT_CHOSEN.into()
        },
    })
}

pub fn location(resource: &Value) -> String {
    text(resource, "/location").replace(' ', "").to_ascii_lowercase()
}

/// A resource's id from its address.
pub fn id_of(base: &str) -> String {
    base.trim_start_matches(ARM).to_owned()
}

/// Registers a resource provider and waits until Azure reports it registered.
/// Registration is subscription-wide and harmless, so it is not undone.
pub async fn register_provider(ctx: &StepCtx<'_>, namespace: &str) -> Result<(), String> {
    let (api, subscription_id) = (ctx.api, &ctx.lab.subscription_id);
    let url = format!("{ARM}/subscriptions/{subscription_id}/providers/{namespace}?api-version=2021-04-01");
    let state = |v: &Value| v.get("registrationState").and_then(Value::as_str).unwrap_or_default().to_owned();
    if state(&api.get(&url).await?) == "Registered" {
        return Ok(());
    }
    api.call(Method::Post, &url.replace("?api-version", "/register?api-version"), None).await?;
    for _ in 0..30 {
        if state(&api.get(&url).await?) == "Registered" {
            return Ok(());
        }
        super::stop::pause(&ctx.lab.lab_id, Duration::from_secs(10)).await?;
    }
    Err(format!("Azure is still registering {namespace}. Choose Continue hydrating in a few minutes."))
}

/// Makes a resource that is not there or ended badly, or writes it `again`,
/// and waits until it is ready. `what` names it at the start of a sentence.
pub async fn put_ready(ctx: &StepCtx<'_>, url: &str, body: Value, what: &str, again: bool, minutes: u64) -> Result<Value, String> {
    let existing = ctx.get_opt_registered(url).await?;
    if needs_put(existing.as_ref()) || again {
        ctx.note(if existing.is_some() { format!("{what}: writing it again…") } else { format!("{what}: Azure is making it…") });
        ctx.api.call(Method::Put, url, Some(body)).await.map_err(|e| format!("{what}: Azure did not accept it. {e}"))?;
    } else if let Some(ready) = existing.filter(|e| state(e) == "Succeeded") {
        return Ok(ready);
    }
    wait_ready(ctx, url, what, minutes).await
}

/// Waits until Azure has deleted a resource; false when it still is there
/// after `minutes`.
pub async fn gone_within(ctx: &StepCtx<'_>, url: &str, minutes: u64) -> Result<bool, String> {
    for _ in 0..minutes * 6 {
        if ctx.api.get_opt(url).await?.is_none() {
            return Ok(true);
        }
        super::stop::pause(&ctx.lab.lab_id, super::POLL).await?;
    }
    Ok(false)
}

/// What a step says while the resource group it needs is on its way out.
pub fn still_deleting(group: &str) -> String {
    format!("Azure is still deleting resource group {group}. Choose Continue hydrating in a few minutes: the app then builds it again.")
}

/// A resource group of its own for one part of the lab.
pub struct Group {
    pub name: String,
    pub url: String,
    /// Its name on the lab's record.
    pub label: String,
    pub tags: Value,
}

impl Group {
    /// Whether the group is there, for this lab to use: one left by an
    /// earlier run or another computer joins the record, so Dehydrate
    /// removes it too.
    pub async fn found(&self, ctx: &StepCtx<'_>) -> Result<bool, String> {
        self.claim(ctx, ctx.api.get_opt(&self.url).await?.as_ref())
    }

    /// The same, for a caller that has read the group already.
    pub fn claim(&self, ctx: &StepCtx<'_>, existing: Option<&Value>) -> Result<bool, String> {
        let id = &ctx.lab.lab_id;
        match existing {
            None => Ok(false),
            Some(group) if deleting(group) => Err(still_deleting(&self.name)),
            Some(group) if !ctx.recorded(&self.url)? && naming::lab_of(group) != id => {
                Err(format!("Resource group {} exists but was not made by lab {id}. Delete or rename it in the Azure portal, then choose Continue hydrating.", self.name))
            }
            Some(_) => ctx.adopt(&self.label, &self.url, None).map(|_| true),
        }
    }

    pub async fn make(&self, ctx: &StepCtx<'_>) -> Result<(), String> {
        ctx.put_recorded(&self.url, &self.label, json!({ "location": ctx.lab.options.region, "tags": self.tags })).await?;
        Ok(())
    }
}
