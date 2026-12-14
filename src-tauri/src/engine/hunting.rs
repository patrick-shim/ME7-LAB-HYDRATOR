//! Ready-made queries for Microsoft Defender advanced hunting
//! (security.microsoft.com, Investigation & response > Hunting > Advanced
//! hunting), shown on the steps whose result you can watch there. You paste
//! one into the query editor and choose Run query.
//!
//! Tables and columns follow Microsoft's advanced hunting schema: AgentsInfo
//! with Platform "LocalAgents" and the device in
//! RawAgentInfo.localAgentMetadata.deviceName, as in Microsoft's own queries
//! for local AI agents, and DeviceInfo, skipping rows without OSPlatform as
//! Microsoft's sample for a device's latest state does. Every query sets its
//! own time range, so the portal's time picker does not hide older rows.

use serde::Serialize;

/// Where the queries are pasted.
pub const ADVANCED_HUNTING: &str = "https://security.microsoft.com/v2/advanced-hunting";

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HuntingQuery {
    /// What the query answers, as a short title.
    pub title: String,
    /// When to use it and how to read the result.
    pub purpose: String,
    /// The query itself, ready to paste.
    pub text: String,
}

/// A device name as it may appear in a query: letters, digits and hyphens
/// only, so nothing in it can change the query.
fn device_name(vm: &str) -> String {
    vm.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect()
}

/// Local AI agents on the lab VM that are still installed, one row per
/// agent with its latest record. The app's own check and the query shown
/// to you share these lines.
fn local_agents_on(vm: &str) -> String {
    let vm = device_name(vm);
    format!(
        "AgentsInfo
| where Timestamp > ago(30d)
| where Platform == \"LocalAgents\"
| summarize arg_max(Timestamp, *) by AgentId
| where tostring(LifecycleStatus) !in~ (\"Deleted\", \"Uninstalled\")
| extend AgentMetadata = RawAgentInfo.localAgentMetadata
| extend Device = tostring(AgentMetadata.deviceName)
| where Device =~ \"{vm}\" or Device startswith \"{vm}.\""
    )
}

/// The query the app runs to see whether Defender found an agent on the VM.
pub fn local_agents_check(vm: &str) -> String {
    format!("{}\n| take 50", local_agents_on(vm))
}

fn agents_on_vm(vm: &str) -> HuntingQuery {
    let vm = device_name(vm);
    HuntingQuery {
        title: format!("AI agents Defender found on {vm}"),
        purpose: "The same check the app makes, with the useful columns first. No rows yet: Defender has not reported an agent on the VM; it can take a few hours after the agent starts.".into(),
        text: format!(
            "// AI agents that Defender for Endpoint found on the lab VM {vm}\n{}
| project LastSeen = Timestamp, Agent = Name, Vendor = tostring(AgentMetadata.vendor), Version, Device,
          Process = tostring(AgentMetadata.relatedProcess), Account = tostring(AgentMetadata.accountName)
| sort by Agent asc",
            local_agents_on(&vm)
        ),
    }
}

fn agents_in_tenant() -> HuntingQuery {
    HuntingQuery {
        title: "Every local AI agent Defender found in this tenant".into(),
        purpose: "Lists agents on every onboarded device, with the device name Defender reports. Use it when the query for the lab VM shows nothing, to see whether the VM reports under another name.".into(),
        text: "// Local AI agents that Defender for Endpoint found on any device in this tenant
AgentsInfo
| where Timestamp > ago(30d)
| where Platform == \"LocalAgents\"
| summarize arg_max(Timestamp, *) by AgentId
| where tostring(LifecycleStatus) !in~ (\"Deleted\", \"Uninstalled\")
| extend AgentMetadata = RawAgentInfo.localAgentMetadata
| project LastSeen = Timestamp, Device = tostring(AgentMetadata.deviceName), Agent = Name,
          Vendor = tostring(AgentMetadata.vendor), Version, Process = tostring(AgentMetadata.relatedProcess)
| sort by Device asc, Agent asc"
            .into(),
    }
}

fn vm_reporting(vm: &str) -> HuntingQuery {
    let vm = device_name(vm);
    HuntingQuery {
        title: format!("Is {vm} reporting to Defender for Endpoint?"),
        purpose: "The VM's onboarding status and sensor health from its latest report, newest first. No row: the VM is not onboarded yet; onboarding through Intune can take an hour or more after the VM starts.".into(),
        text: format!(
            "// Onboarding status and sensor health of the lab VM {vm}
DeviceInfo
| where Timestamp > ago(30d)
| where DeviceName =~ \"{vm}\" or DeviceName startswith \"{vm}.\"
| where isnotempty(OSPlatform)
| summarize arg_max(Timestamp, *) by DeviceId
| project LastSeen = Timestamp, DeviceName, OnboardingStatus, SensorHealthState,
          OSPlatform, OSVersion, ClientVersion, JoinType
| sort by LastSeen desc"
        ),
    }
}

/// The queries for a step. `vm` is the lab VM's name, or None when the lab
/// has no VM: both steps are then skipped, so they offer none.
pub fn for_step(step_id: &str, vm: Option<&str>) -> Vec<HuntingQuery> {
    match (step_id, vm) {
        ("local-agents", Some(vm)) => vec![agents_on_vm(vm), agents_in_tenant(), vm_reporting(vm)],
        ("mde-onboarding", Some(vm)) => vec![vm_reporting(vm)],
        _ => vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shown_query_makes_the_same_check_as_the_app() {
        let check = local_agents_check("e7lab-abc123-2");
        let shown = &for_step("local-agents", Some("e7lab-abc123-2"))[0].text;
        let base = check.trim_end_matches("\n| take 50");
        assert!(shown.contains(base), "{shown}");
        assert!(check.contains("Platform == \"LocalAgents\"") && check.contains("RawAgentInfo.localAgentMetadata") && check.contains("Uninstalled"));
    }

    #[test]
    fn a_device_name_cannot_change_the_query() {
        let q = local_agents_check("e7lab-abc123\" or 1==1 //");
        assert!(q.contains("Device =~ \"e7lab-abc123or11\""), "{q}");
        assert!(!q.contains("1==1") && !q.contains("//"), "{q}");
        for query in for_step("local-agents", Some("x\"y")) {
            assert!(!query.text.contains("x\"y"), "{}", query.text);
        }
    }

    #[test]
    fn every_query_sets_its_own_time_range_and_uses_known_tables() {
        for (step, vm) in [("local-agents", Some("e7lab-abc123")), ("mde-onboarding", Some("e7lab-abc123"))] {
            let queries = for_step(step, vm);
            assert!(!queries.is_empty(), "{step}");
            for q in queries {
                assert!(q.text.contains("| where Timestamp > ago(30d)"), "{}", q.text);
                assert!(q.text.contains("\nAgentsInfo\n") || q.text.contains("\nDeviceInfo\n"), "{}", q.text);
                assert!(!q.text.contains("AIAgentsInfo"), "the retired table");
                assert!(q.text.lines().next().unwrap().starts_with("// "), "a pasted query says what it is");
                assert!(!q.title.is_empty() && !q.purpose.is_empty());
            }
        }
    }

    #[test]
    fn the_follow_up_guide_shows_the_same_queries() {
        // Windows checkouts may turn the guide's line endings into CRLF.
        let guide = include_str!("../../../docs/follow-up-guide.md").replace("\r\n", "\n");
        for query in for_step("local-agents", Some("VMNAME")) {
            let text = query.text.replace("VMNAME", "e7lab-<id>");
            assert!(guide.contains(&format!("```kusto\n{text}\n```")), "docs/follow-up-guide.md lacks:\n{text}");
            assert!(guide.contains(&format!("**{}**", query.title.replace("VMNAME", "the lab VM"))), "docs/follow-up-guide.md lacks the title {}", query.title);
        }
    }

    #[test]
    fn steps_without_a_vm_offer_no_vm_queries() {
        assert!(for_step("mde-onboarding", None).is_empty());
        assert!(for_step("local-agents", None).is_empty(), "the step is skipped when the lab has no VM");
        assert!(for_step("defender-portal", Some("e7lab-abc123")).is_empty());
        let reporting = &for_step("mde-onboarding", Some("e7lab-abc123"))[0].text;
        assert!(reporting.contains("| where isnotempty(OSPlatform)\n| summarize"), "skips rows without OSPlatform, as Microsoft's sample for a device's latest state does");
    }
}
