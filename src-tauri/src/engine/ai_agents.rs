//! AI agents on the lab devices: Defender runtime protection for AI agents
//! (an Intune settings catalog policy for the lab group) and a check that
//! Defender for Endpoint has discovered local agents such as OpenClaw.

use super::journal::Change;
use super::{Inspection, Reversibility, Step, StepCtx, StepInfo, StepMode};
use crate::api::{ApiError, Method, GRAPH};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::time::Duration;

fn s(value: &Value, key: &str) -> String {
    value.get(key).and_then(Value::as_str).unwrap_or_default().to_owned()
}

pub fn protection_policy_name(lab_id: &str) -> String {
    format!("E7 Lab {lab_id} AI agent protection")
}

fn choice(id: &str, value: u8) -> Value {
    json!({
        "@odata.type": "#microsoft.graph.deviceManagementConfigurationSetting",
        "settingInstance": {
            "@odata.type": "#microsoft.graph.deviceManagementConfigurationChoiceSettingInstance",
            "settingDefinitionId": format!("device_vendor_msft_defender_configuration_{id}"),
            "choiceSettingValue": { "value": format!("device_vendor_msft_defender_configuration_{id}_{value}"), "children": [] }
        }
    })
}

/// Settings catalog policy: prompt and network protection for AI agents in
/// audit mode (2), plus prompt evidence collection (1).
pub fn protection_policy_body(lab_id: &str) -> Value {
    json!({
        "name": protection_policy_name(lab_id),
        "description": "Defender runtime protection for AI agents on lab devices, in audit mode. Managed by E7 Lab Hydrator.",
        "platforms": "windows10",
        "technologies": "mdm,microsoftSense",
        "roleScopeTagIds": ["0"],
        "settings": [choice("aiagentprotection", 2), choice("aiagentnetworkinspection", 2), choice("promptevidencecollection", 1)]
    })
}

pub struct DefenderAiProtection;

impl DefenderAiProtection {
    async fn find(ctx: &StepCtx<'_>) -> Result<Option<Value>, String> {
        let name = protection_policy_name(&ctx.lab.lab_id);
        let list = ctx.api.list(&format!("{GRAPH}/beta/deviceManagement/configurationPolicies?$select=id,name&$expand=assignments")).await?;
        Ok(list.into_iter().find(|p| s(p, "name") == name))
    }

    async fn assign(ctx: &StepCtx<'_>, id: &str) -> Result<(), String> {
        let group_id = ctx.require_output("groupId")?;
        ctx.api
            .call(Method::Post, &format!("{GRAPH}/beta/deviceManagement/configurationPolicies/{id}/assign"), Some(json!({
                "assignments": [{ "target": { "@odata.type": "#microsoft.graph.groupAssignmentTarget", "groupId": group_id } }]
            })))
            .await?;
        Ok(())
    }
}

#[async_trait]
impl Step for DefenderAiProtection {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "defender-ai-protection", stage: "AI agents", title: "Turn on Defender protection for AI agents",
            why: "Defender scans the prompts and network traffic of AI agents on the lab devices (OpenClaw, coding agents) and keeps prompt evidence for investigations. Audit mode logs detections without blocking, so you can see what it would stop.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/defender-endpoint/ai-agent-protection",
            portal_url: Some("https://intune.microsoft.com/#view/Microsoft_Intune_Workflows/SecurityManagementMenu/~/antivirus"),
            depends_on: &["lab-group", "defender-intune"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        let group_id = ctx.output("groupId")?.unwrap_or_default();
        Ok(match Self::find(ctx).await? {
            Some(p) if p.get("assignments").and_then(Value::as_array).is_some_and(|a| a.iter().any(|x| x.pointer("/target/groupId").and_then(Value::as_str) == Some(group_id.as_str()))) => {
                Inspection::Done { evidence: format!("'{}' is assigned to {}.", s(&p, "name"), ctx.lab.group_name()) }
            }
            Some(_) => Inspection::Needed { changes: vec![format!("Assign '{}' to {}", protection_policy_name(&ctx.lab.lab_id), ctx.lab.group_name())] },
            None => Inspection::Needed { changes: vec![format!(
                "Create Intune policy '{}' (prompt and network protection in audit mode, prompt evidence on) for {}",
                protection_policy_name(&ctx.lab.lab_id), ctx.lab.group_name()
            )] },
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let id = match Self::find(ctx).await? {
            Some(p) => s(&p, "id"),
            None => {
                let created = ctx.api.call(Method::Post, &format!("{GRAPH}/beta/deviceManagement/configurationPolicies"), Some(protection_policy_body(&ctx.lab.lab_id))).await?;
                let id = s(&created, "id");
                ctx.record(Change::Created {
                    label: "Intune AI agent protection policy".into(),
                    delete_url: format!("{GRAPH}/beta/deviceManagement/configurationPolicies/{id}"),
                    purge_url: None,
                })?;
                id
            }
        };
        Self::assign(ctx, &id).await?;
        Ok(format!("'{}' is assigned to {} (audit mode).", protection_policy_name(&ctx.lab.lab_id), ctx.lab.group_name()))
    }
}

// ------------------------------------------------------------ discovery

pub const LOCAL_AGENTS_QUERY: &str = "AgentsInfo | where Platform == \"LocalAgents\" | summarize arg_max(Timestamp, *) by AgentId | take 50";

/// Agent names from a runHuntingQuery result, whatever the exact column is called.
pub fn agent_names(result: &Value) -> Vec<String> {
    let rows = result.get("results").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut names: Vec<String> = rows
        .iter()
        .map(|r| {
            let name = ["AgentName", "Name", "DisplayName", "AgentId"].iter().map(|k| s(r, k)).find(|v| !v.is_empty()).unwrap_or_default();
            let device = s(r, "DeviceName");
            if device.is_empty() { name } else { format!("{name} on {device}") }
        })
        .filter(|n| !n.is_empty())
        .collect();
    names.sort();
    names.dedup();
    names
}

pub struct LocalAgents;

impl LocalAgents {
    async fn query(ctx: &StepCtx<'_>) -> Result<Result<Vec<String>, String>, String> {
        match ctx.api.call(Method::Post, &format!("{GRAPH}/v1.0/security/runHuntingQuery"), Some(json!({ "Query": LOCAL_AGENTS_QUERY }))).await {
            Ok(result) => Ok(Ok(agent_names(&result))),
            Err(ApiError::Permission(_)) => Ok(Err(
                "The lab app needs Defender hunting read (ThreatHunting.Read.All). On Connect, choose Set up this tenant again and sign in as a Global Administrator, then hydrate again.".into(),
            )),
            Err(e) => Err(e.to_string()),
        }
    }
}

#[async_trait]
impl Step for LocalAgents {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "local-agents", stage: "AI agents", title: "Check that Defender sees the AI agents on the lab VM",
            why: "Defender for Endpoint discovers AI agents running on onboarded devices, such as OpenClaw, and lists them under Assets > AI agents. That inventory feeds Agent 365 and Purview. Installing an agent does not register it anywhere; discovery does.",
            mode: StepMode::Wait, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/defender-endpoint/ai-agent-discovery",
            portal_url: Some("https://security.microsoft.com/v2/advanced-hunting"),
            depends_on: &["mde-onboarding"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        Ok(match Self::query(ctx).await? {
            Ok(names) if !names.is_empty() => Inspection::Done { evidence: format!("Defender discovered: {}.", names.join(", ")) },
            Ok(_) => Inspection::Needed { changes: vec![
                "Run an AI agent on the lab VM (for example OpenClaw), then wait for Defender to discover it; this can take a few hours after the VM onboards".into(),
            ] },
            Err(reason) => Inspection::Blocked { reason },
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20 * 60);
        loop {
            match Self::query(ctx).await? {
                Ok(names) if !names.is_empty() => return Ok(format!("Defender discovered: {}.", names.join(", "))),
                Err(reason) => return Err(reason),
                Ok(_) => {}
            }
            if tokio::time::Instant::now() > deadline {
                return Err("No AI agents discovered yet. Discovery can take a few hours after the VM onboards: keep an agent such as OpenClaw running on the VM, then resume.".into());
            }
            ctx.note("Checked Defender advanced hunting: no local agents yet. Next check in 2 min.");
            tokio::time::sleep(Duration::from_secs(120)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protection_policy_uses_audit_mode() {
        let body = protection_policy_body("abc123").to_string();
        assert!(body.contains("aiagentprotection_2") && body.contains("aiagentnetworkinspection_2") && body.contains("promptevidencecollection_1"));
        assert!(!body.contains("templateReference"));
    }

    #[test]
    fn agent_names_reads_any_name_column() {
        let result = json!({"results": [{"AgentName": "OpenClaw", "DeviceName": "e7lab-x"}, {"Name": "Copilot CLI"}, {"AgentName": "OpenClaw", "DeviceName": "e7lab-x"}]});
        assert_eq!(agent_names(&result), vec!["Copilot CLI".to_owned(), "OpenClaw on e7lab-x".to_owned()]);
    }
}
