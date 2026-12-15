//! AI agents on the lab devices: Defender runtime protection for AI agents
//! (an Intune settings catalog policy for the lab group) and a check that
//! Defender for Endpoint has discovered local agents such as OpenClaw.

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
            Some(p) => {
                ctx.adopt("Intune AI agent protection policy", &format!("{GRAPH}/beta/deviceManagement/configurationPolicies/{}", s(&p, "id")), None)?;
                s(&p, "id")
            }
            None => {
                let label = "Intune AI agent protection policy";
                let name = protection_policy_name(&ctx.lab.lab_id);
                let delete_tpl = format!("{GRAPH}/beta/deviceManagement/configurationPolicies/{{id}}");
                let entry = ctx.pending(label, &format!("{GRAPH}/beta/deviceManagement/configurationPolicies?$select=id,name"), Some(("name", &name)), &delete_tpl, None)?;
                let created = match ctx.api.call(Method::Post, &format!("{GRAPH}/beta/deviceManagement/configurationPolicies"), Some(protection_policy_body(&ctx.lab.lab_id))).await {
                    Ok(created) => created,
                    Err(e) => {
                        ctx.abandon(entry, &e)?;
                        return Err(e.to_string());
                    }
                };
                let id = s(&created, "id");
                ctx.created(entry, label, &id, &delete_tpl, None)?;
                id
            }
        };
        Self::assign(ctx, &id).await?;
        Ok(format!("'{}' is assigned to {} (audit mode).", protection_policy_name(&ctx.lab.lab_id), ctx.lab.group_name()))
    }
}

// ------------------------------------------------------------ discovery

/// Agents Defender found on the lab's VMs and still installed there. The
/// device is in RawAgentInfo.localAgentMetadata (AgentsInfo has no DeviceName
/// column). The step shows the same query for advanced hunting (hunting.rs).
pub fn local_agents_query(vms: &super::hunting::LabVms) -> String {
    super::hunting::local_agents_check(vms)
}

/// Agent discovery needs this Defender platform version or later.
pub const MIN_PLATFORM: &str = "4.18.26090.9";

/// True when `version` (a.b.c.d) is at least `min`.
pub fn version_at_least(version: &str, min: &str) -> bool {
    let parse = |v: &str| v.split('.').map(|p| p.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    parse(version) >= parse(min)
}

/// Agent names from a runHuntingQuery result, whatever the exact column is called.
pub fn agent_names(result: &Value) -> Vec<String> {
    let rows = result.get("results").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut names: Vec<String> = rows
        .iter()
        .map(|r| {
            let name = ["AgentName", "Name", "DisplayName", "AgentId"].iter().map(|k| s(r, k)).find(|v| !v.is_empty()).unwrap_or_default();
            let device = ["Device", "DeviceName"].iter().map(|k| s(r, k)).find(|v| !v.is_empty()).unwrap_or_default();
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
    /// Why discovery cannot work on the VM yet, read from Intune.
    async fn prerequisite_gap(ctx: &StepCtx<'_>) -> Result<Option<String>, String> {
        let Some(device) = ctx.output("managedDeviceId")? else { return Ok(None) };
        let vm = ctx.output("vmName")?.unwrap_or_default();
        let state = match ctx.api.get_opt(&format!("{GRAPH}/beta/deviceManagement/managedDevices/{device}/windowsProtectionState")).await {
            Ok(Some(state)) => state,
            // Not readable: don't guess, let the query speak.
            Ok(None) | Err(_) => return Ok(None),
        };
        let version = s(&state, "antiMalwareVersion");
        if !version.is_empty() && !version_at_least(&version, MIN_PLATFORM) {
            return Ok(Some(format!(
                "Update the Defender platform on {vm}: it has {version} and agent discovery needs {MIN_PLATFORM} or later. On the VM run Windows Update (Microsoft Defender Antivirus platform update, KB4052623), then choose Check now."
            )));
        }
        if state.get("realTimeProtectionEnabled").and_then(Value::as_bool) == Some(false) {
            return Ok(Some(format!("Turn on Defender real-time protection on {vm}; agent discovery needs it. Then choose Check now.")));
        }
        Ok(None)
    }

    async fn query(ctx: &StepCtx<'_>) -> Result<Result<Vec<String>, String>, String> {
        // Every VM of this lab, by the start of its name, as the step's
        // advanced hunting queries show it: a rebuilt VM is e7lab-<id>-2, and
        // Defender may report the computer name with its domain. Records from
        // before the current VM was built (a replaced VM) don't count.
        let vms = super::hunting::LabVms::of(ctx.journal, &ctx.lab.lab_id)?;
        match ctx.api.call(Method::Post, &format!("{GRAPH}/v1.0/security/runHuntingQuery"), Some(json!({ "Query": local_agents_query(&vms) }))).await {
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
            // Your turn: the app installs no agent, so someone has to run one.
            mode: StepMode::Guided, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/defender-endpoint/ai-agent-discovery",
            portal_url: Some("https://security.microsoft.com/v2/advanced-hunting"),
            depends_on: &["mde-onboarding", "vm-agents"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if !ctx.lab.options.include_vm {
            return Ok(Inspection::Done { evidence: "VM skipped by choice.".into() });
        }
        Ok(match Self::query(ctx).await? {
            // Each name says the device it was found on.
            Ok(names) if !names.is_empty() => Inspection::Done { evidence: format!("Defender discovered: {}.", names.join(", ")) },
            Ok(_) => match Self::prerequisite_gap(ctx).await? {
                Some(gap) => Inspection::Needed { changes: vec![gap] },
                None => Inspection::Needed { changes: vec![Self::what_to_do(ctx).into()] },
            },
            Err(reason) => Inspection::Blocked { reason },
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        // Nothing to create: the instruction is on the step until Defender reports an agent.
        let _ = Duration::ZERO;
        Ok(match Self::prerequisite_gap(ctx).await? {
            Some(gap) => gap,
            None => Self::what_to_do(ctx).into(),
        })
    }
}

impl LocalAgents {
    /// The person's part: with the lab option on, only a sign-in.
    fn what_to_do(ctx: &StepCtx<'_>) -> &'static str {
        if ctx.lab.options.vm_agents {
            "Sign in to the lab VM once (Lab overview > Open Windows App) and stay signed in for a few minutes: Claude Desktop and OpenClaw start by themselves. Defender can take a few hours to list them; choose Check now later."
        } else {
            "Run an AI agent on the lab VM (for example OpenClaw) and leave it running, or turn on Lab options > Install Claude Desktop and OpenClaw on the VM. Defender can take a few hours to discover it; choose Check now later."
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_reads_only_the_lab_vm_and_installed_agents() {
        let vms = super::super::hunting::LabVms { prefix: "e7lab-abc123\" or 1==1".into(), since: None };
        let q = local_agents_query(&vms);
        assert!(q.contains("Device startswith \"e7lab-abc123or11\""), "{q}");
        assert!(!q.contains("or 1==1\""), "the VM name is sanitised");
        assert!(q.contains("Uninstalled") && q.contains("RawAgentInfo.localAgentMetadata") && q.contains("tostring(AgentMetadata.deviceName)"));
    }

    #[test]
    fn platform_versions_compare_numerically() {
        assert!(!version_at_least("4.18.25080.5", MIN_PLATFORM));
        assert!(version_at_least("4.18.26090.9", MIN_PLATFORM));
        assert!(version_at_least("4.18.26100.1", MIN_PLATFORM));
        assert!(version_at_least("4.19.1.0", MIN_PLATFORM));
    }

    #[test]
    fn protection_policy_uses_audit_mode() {
        let body = protection_policy_body("abc123").to_string();
        assert!(body.contains("aiagentprotection_2") && body.contains("aiagentnetworkinspection_2") && body.contains("promptevidencecollection_1"));
        assert!(!body.contains("templateReference"));
    }

    #[test]
    fn agent_names_reads_any_name_column() {
        let result = json!({"results": [{"AgentName": "OpenClaw", "Device": "e7lab-x"}, {"Name": "Copilot CLI"}, {"AgentName": "OpenClaw", "DeviceName": "e7lab-x"}]});
        assert_eq!(agent_names(&result), vec!["Copilot CLI".to_owned(), "OpenClaw on e7lab-x".to_owned()]);
    }
}
