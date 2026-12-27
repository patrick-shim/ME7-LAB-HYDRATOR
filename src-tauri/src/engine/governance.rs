//! Tenant switches made only in an admin portal: Agent 365 activation and
//! Purview DSPM for AI policies. The app reads the result where it can (the
//! Agent 365 package catalog; the audit and DLP settings through read-only
//! PowerShell) and says what is still missing. Where the read is refused or
//! unavailable, your confirmation counts instead.

use super::journal::Change;
use super::secops::{attested, attested_key, unread};
use super::{Inspection, Reversibility, Step, StepCtx, StepInfo, StepMode};
use crate::api::{ApiError, PURVIEW_READ, GRAPH};
use async_trait::async_trait;
use serde_json::Value;
use std::time::Duration;

/// The DSPM for AI one-click policy this lab needs: an audit-mode DLP policy
/// that DSPM's setup task "Extend your insights for data discovery" creates,
/// with no pay-as-you-go billing. ("Capture interactions for Copilot
/// experiences" covers Copilot in Fabric and Security Copilot, which need
/// pay-as-you-go billing, so the lab does not ask for it.)
pub const DSPM_POLICIES: &[&str] = &["DSPM for AI: Detect sensitive info added to AI sites"];
/// Where DSPM lists its setup tasks.
pub const DSPM_TASKS_URL: &str = "https://purview.microsoft.com/dspm/tasks";

/// A policy name without its one-click prefix ("DSPM for AI -", "DSPM for AI:"
/// or the preview's "Microsoft AI Hub -"), in lower case, so a renamed
/// separator still matches.
fn policy_words(name: &str) -> String {
    let lower = name.trim().to_lowercase();
    let rest = ["dspm for ai", "microsoft ai hub"].iter().find_map(|prefix| lower.strip_prefix(prefix)).unwrap_or(&lower);
    rest.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, ':' | '-' | '\u{2013}' | '\u{2014}')).trim().to_owned()
}

/// What the Purview read shows is still missing; None when it could not tell.
pub(crate) fn dspm_missing(read: &Value) -> Option<Vec<String>> {
    // DLP policies come from Get-DlpCompliancePolicy and collection policies
    // from Get-FeatureConfiguration. Without the policy read the answer is
    // unknown, not "missing".
    if read.get("moduleMissing").is_some() || read.get("complianceError").is_some() || read.get("policies").is_none() {
        return None;
    }
    let mut missing = Vec::new();
    match read.get("audit").and_then(Value::as_bool) {
        Some(false) => missing.push("Turn on auditing (Purview Audit)".to_owned()),
        Some(true) => {}
        None => return None,
    }
    let policies = read["policies"].as_array().cloned().unwrap_or_default();
    for wanted in DSPM_POLICIES {
        let words = policy_words(wanted);
        let on = policies.iter().any(|p| {
            p.get("name").and_then(Value::as_str).is_some_and(|n| policy_words(n) == words) && p.get("enabled").and_then(Value::as_bool) != Some(false)
        });
        if !on {
            // Collection policies were not read: the policy may be listed there.
            if read.get("featureError").is_some() {
                return None;
            }
            missing.push(format!("Turn on \"{wanted}\""));
        }
    }
    Some(missing)
}

/// The policies for AI that the Purview read lists, with those turned off marked.
pub(crate) fn ai_policies_seen(read: &Value) -> String {
    let seen: Vec<String> = read["policies"]
        .as_array()
        .map(|all| {
            all.iter()
                .filter_map(|p| {
                    let name = p.get("name").and_then(Value::as_str)?;
                    let for_ai = name.contains("DSPM") || name.contains(" AI") || name.starts_with("AI ");
                    let off = p.get("enabled").and_then(Value::as_bool) == Some(false);
                    for_ai.then(|| if off { format!("\"{name}\" (off)") } else { format!("\"{name}\"") })
                })
                .collect()
        })
        .unwrap_or_default();
    if seen.is_empty() {
        "Purview lists no policy for AI yet.".to_owned()
    } else {
        format!("Policies for AI that Purview lists: {}.", seen.join(", "))
    }
}

/// Why the Purview read could not tell: the first error it reported.
pub(crate) fn read_problem(read: &Value) -> Option<String> {
    if read.get("moduleMissing").is_some() {
        return Some("the ExchangeOnlineManagement PowerShell module is not installed.".into());
    }
    ["auditError", "complianceError", "featureError"].iter().find_map(|key| read.get(*key).and_then(Value::as_str)).map(|why| why.trim().to_owned())
}

pub const AGENT365_URL: &str = "https://admin.cloud.microsoft/";

pub struct Agent365;

#[async_trait]
impl Step for Agent365 {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "agent365", stage: "AI agents", title: "Activate Agent 365 for the tenant",
            why: "Agent 365 is the tenant's registry and control plane for agents. Once it is active, the lab's Foundry agent appears under All agents, and Defender and Purview cover it. It is part of the E7 license: activating it adds no charge.",
            mode: StepMode::Guided, reversibility: Reversibility::Partial,
            learn_url: "https://learn.microsoft.com/en-us/microsoft-agent-365/admin/agent-365-overview",
            portal_url: Some(AGENT365_URL),
            // A tenant switch: it does not wait for the lab's Foundry agent.
            depends_on: &[], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        // Agent 365 lists the lab agent in the package catalog once it is
        // active. A refused read (no permission yet) falls back to you.
        let name = ctx.agent_name()?;
        // The catalog may list the agent under its Foundry name or under the
        // name it is published with in Teams and Copilot: either one counts.
        let published = super::foundry::published_name(&ctx.lab.lab_id);
        let changes = vec![
            "Microsoft 365 admin center > Agents: follow the Agent 365 activation prompt and accept the terms (Global Administrator)".into(),
            // One entry under either name: that is what the check below counts as done.
            format!("If the lab's Foundry agent is built, check that Agents > All agents lists it, as {name} or under its name in Teams and Copilot, '{published}'"),
        ];
        match ctx.api.list(&format!("{GRAPH}/v1.0/copilot/admin/catalog/packages")).await {
            Ok(packages) => {
                let listed = packages.iter().filter_map(|p| p.get("displayName").and_then(Value::as_str)).find(|n| n.eq_ignore_ascii_case(&name) || n.eq_ignore_ascii_case(&published));
                if let Some(listed) = listed {
                    return Ok(Inspection::Done { evidence: format!("Agent 365 lists the lab agent {listed}.") });
                }
                if let Some(when) = ctx.output(&attested_key(ctx.step_id))? {
                    return Ok(Inspection::Done { evidence: format!("You confirmed this on {when}. Agent 365 lists neither {name} nor '{published}' yet.") });
                }
                ctx.note(format!("Agent 365 answered but lists neither {name} nor '{published}' yet."));
            }
            // A sign-in or network loss stops the run. Any other refusal of
            // a preview catalog says nothing about Agent 365 itself: your
            // confirmation still decides.
            Err(e) if crate::engine::access_lost(&e.to_string()) => return Err(e.to_string()),
            Err(e) => return unread(ctx, format!("The app could not read the Agent 365 catalog: {e}"), changes),
        }
        attested(ctx, changes)
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        ctx.record(Change::Manual {
            label: "Agent 365 activated".into(),
            undo_hint: "Tenant-wide and usually left on. The lab agent leaves All agents when its Foundry resource is removed.".into(),
            portal_url: AGENT365_URL.into(),
        })?;
        Ok("Waiting for you to confirm.".into())
    }

    fn self_attested(&self) -> bool {
        true
    }
}

pub struct PurviewDspm;

/// The Purview read runs PowerShell (it may install its module first) and
/// may take up to its own limit; the plan waits a little longer for it.
const PURVIEW_INSPECT: Duration = Duration::from_secs(crate::purview::TIMEOUT_SECS + 20);

#[async_trait]
impl Step for PurviewDspm {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "purview-dspm", stage: "AI agents", title: "Turn on Purview DSPM for AI policies",
            why: "Data Security Posture Management (DSPM) shows what data people and agents share with AI. Purview Audit records Microsoft 365 Copilot and agent interactions, and the one-click policies this step names flag sensitive data people paste or upload to AI sites, in audit mode only. Both are covered by the E7 license. Capturing prompts from Copilot in Fabric, Security Copilot and other AI apps needs pay-as-you-go billing, a separate cost decision this step does not make.",
            mode: StepMode::Guided, reversibility: Reversibility::Partial,
            learn_url: "https://learn.microsoft.com/en-us/purview/data-security-posture-management-setup",
            portal_url: Some(DSPM_TASKS_URL),
            depends_on: &[], est_monthly_usd: 0,
        }
    }

    fn inspect_timeout(&self) -> Duration {
        PURVIEW_INSPECT
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        let read = ctx.api.get(&format!("{PURVIEW_READ}?org={}", ctx.lab.default_domain)).await;
        match read.as_ref().ok().and_then(dspm_missing) {
            Some(missing) if missing.is_empty() => {
                return Ok(Inspection::Done { evidence: "Auditing is on and the DSPM for AI policy \"DSPM for AI: Detect sensitive info added to AI sites\" is on (read through Purview PowerShell).".into() });
            }
            Some(missing) => {
                // What Purview does list, so a policy Microsoft renamed shows up here.
                if let Ok(body) = &read {
                    ctx.note(ai_policies_seen(body));
                }
                if let Some(when) = ctx.output(&attested_key(ctx.step_id))? {
                    return Ok(Inspection::Done { evidence: format!("You confirmed this on {when}. The Purview read still shows: {}.", missing.join("; ")) });
                }
                return Ok(Inspection::Needed { changes: missing });
            }
            None => {}
        }
        // Why there is no answer, or the step looks like an ordinary portal
        // step with no reason.
        let why = match &read {
            Ok(body) => match read_problem(body) {
                Some(why) => format!("The app could not read Purview itself: {why}"),
                None => "The app could not read Purview itself: its answer does not say whether auditing is on.".into(),
            },
            // A PowerShell policy on this PC has words of its own.
            Err(ApiError::Failed(why)) if why.starts_with(crate::bootstrap::SCRIPT_POLICY) => why.to_string(),
            Err(e) => format!("The app could not read Purview itself: {e}"),
        };
        unread(ctx, why, vec![
            "Purview portal > DSPM > Tasks and actions > Setup tasks: if \"Activate Microsoft Purview Audit\" is not Completed, open it and turn auditing on".into(),
            "In the same list, open \"Extend your insights for data discovery\" and choose Create policies. One of them is \"DSPM for AI: Detect sensitive info added to AI sites\"".into(),
            "Leave \"Set up pay-as-you-go billing\" as it is: this step does not need it".into(),
        ])
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        ctx.record(Change::Manual {
            label: "Purview DSPM for AI policies turned on".into(),
            undo_hint: "Tenant-wide. To revert, turn the policy \"DSPM for AI: Detect sensitive info added to AI sites\" off in Purview > Data loss prevention > Policies. Purview Audit is usually left on.".into(),
            portal_url: DSPM_TASKS_URL.into(),
        })?;
        Ok("Waiting for you to confirm.".into())
    }

    fn self_attested(&self) -> bool {
        true
    }
}
