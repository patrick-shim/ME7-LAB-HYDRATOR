//! Tenant switches that exist only in an admin portal: Agent 365 activation
//! and Purview DSPM for AI policies. No Microsoft API reads either setting
//! today, so each step shows the exact clicks and the end state and counts as
//! done once you confirm it.

use super::journal::Change;
use super::secops::attested;
use super::{Inspection, Reversibility, Step, StepCtx, StepInfo, StepMode};
use async_trait::async_trait;

pub const AGENT365_URL: &str = "https://admin.cloud.microsoft/";
pub const DSPM_URL: &str = "https://purview.microsoft.com/dspm";

pub struct Agent365;

#[async_trait]
impl Step for Agent365 {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "agent365", stage: "AI agents", title: "Activate Agent 365 for the tenant",
            why: "Agent 365 is the tenant's registry and control plane for agents. Once it is active, the lab's Foundry agent appears under All agents, and Defender and Purview cover it. It is part of the E7 license: activating it adds no charge.",
            mode: StepMode::Guided, reversibility: Reversibility::Partial,
            learn_url: "https://learn.microsoft.com/en-us/microsoft-agent-365/admin/",
            portal_url: Some(AGENT365_URL),
            depends_on: &["foundry-agent"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        attested(ctx, vec![
            "Microsoft 365 admin center > Agents: follow the Agent 365 activation prompt and accept the terms (Global Administrator)".into(),
            format!("Check that Agents > All agents lists the lab agent e7lab-{}-helpdesk", ctx.lab.lab_id),
        ])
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

#[async_trait]
impl Step for PurviewDspm {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "purview-dspm", stage: "AI agents", title: "Turn on Purview DSPM for AI policies",
            why: "Data Security Posture Management for AI shows what data people and agents share with AI, and its one-click policies capture Copilot and agent interactions and flag sensitive data sent to AI sites. The policies this step names are covered by the E7 license. Pay-as-you-go for non-Microsoft AI apps is a separate choice this step does not make.",
            mode: StepMode::Guided, reversibility: Reversibility::Partial,
            learn_url: "https://learn.microsoft.com/en-us/purview/dspm-for-ai",
            portal_url: Some(DSPM_URL),
            depends_on: &[], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        attested(ctx, vec![
            "Purview portal > Data Security Posture Management: turn on auditing if the page asks for it".into(),
            "AI observability > Recommendations: turn on \"DSPM for AI - Capture interactions for Copilot experiences\" and \"DSPM for AI: Detect sensitive info added to AI sites\"".into(),
            "Leave pay-as-you-go billing off: the app does not turn it on".into(),
        ])
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        ctx.record(Change::Manual {
            label: "Purview DSPM for AI policies turned on".into(),
            undo_hint: "Tenant-wide. To revert, turn the policies off in Purview > Data Security Posture Management > Policies. Purview Audit is usually left on.".into(),
            portal_url: DSPM_URL.into(),
        })?;
        Ok("Waiting for you to confirm.".into())
    }

    fn self_attested(&self) -> bool {
        true
    }
}
