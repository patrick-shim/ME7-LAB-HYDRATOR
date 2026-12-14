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

/// Every VM this lab builds has a name that starts with this: e7lab- and
/// the lab ID, then nothing, or -2 to -9 when a rebuild had to pick another
/// name. Defender reports the computer name, sometimes with the domain after
/// it, so the queries match on this start rather than on one exact name.
pub fn vm_prefix(lab_id: &str) -> String {
    safe(&super::default_vm_name(lab_id).chars().take(12).collect::<String>())
}

/// Letters, digits and hyphens only, so nothing can change the query.
fn safe(text: &str) -> String {
    text.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect()
}

/// Local AI agents on this lab's VMs that are still installed, one row per
/// agent with its latest record. The app's own check and the query shown
/// to you share these lines.
fn local_agents_on(prefix: &str) -> String {
    let prefix = safe(prefix);
    format!(
        "AgentsInfo
| where Timestamp > ago(30d)
| where Platform == \"LocalAgents\"
| summarize arg_max(Timestamp, *) by AgentId
| where tostring(LifecycleStatus) !in~ (\"Deleted\", \"Uninstalled\")
| extend AgentMetadata = RawAgentInfo.localAgentMetadata
| extend Device = tostring(AgentMetadata.deviceName)
| where Device startswith \"{prefix}\""
    )
}

/// The query the app runs to see whether Defender found an agent on a VM of
/// this lab (`prefix` from [`vm_prefix`]).
pub fn local_agents_check(prefix: &str) -> String {
    format!("{}\n| take 50", local_agents_on(prefix))
}

fn agents_on_vm(prefix: &str) -> HuntingQuery {
    let prefix = safe(prefix);
    HuntingQuery {
        title: format!("AI agents Defender found on the lab VM ({prefix}…)"),
        purpose: format!("The same check the app makes, with the useful columns first. It matches every VM of this lab: their names start with {prefix}. No rows yet: Defender has not reported an agent on the VM; it can take a few hours after the agent starts."),
        text: format!(
            "// AI agents that Defender for Endpoint found on the lab's VMs (names starting with {prefix})\n{}
| project LastSeen = Timestamp, Agent = Name, Vendor = tostring(AgentMetadata.vendor), Version, Device,
          Process = tostring(AgentMetadata.relatedProcess), Account = tostring(AgentMetadata.accountName)
| sort by Agent asc",
            local_agents_on(&prefix)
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

fn vm_reporting(prefix: &str) -> HuntingQuery {
    let prefix = safe(prefix);
    HuntingQuery {
        title: format!("Is the lab VM ({prefix}…) reporting to Defender for Endpoint?"),
        purpose: format!("Onboarding status and sensor health of each VM of this lab (names starting with {prefix}), newest first. An older row can be a VM that a rebuild replaced. No row: the VM is not onboarded yet; onboarding through Intune can take an hour or more after the VM starts."),
        text: format!(
            "// Onboarding status and sensor health of the lab's VMs (names starting with {prefix})
DeviceInfo
| where Timestamp > ago(30d)
| where DeviceName startswith \"{prefix}\"
| where isnotempty(OSPlatform)
| summarize arg_max(Timestamp, *) by DeviceId
| project LastSeen = Timestamp, DeviceName, OnboardingStatus, SensorHealthState,
          OSPlatform, OSVersion, ClientVersion, JoinType
| sort by LastSeen desc"
        ),
    }
}

/// The queries for a step. `prefix` comes from [`vm_prefix`], or is None when
/// the lab has no VM: both steps are then skipped, so they offer none.
pub fn for_step(step_id: &str, prefix: Option<&str>) -> Vec<HuntingQuery> {
    match (step_id, prefix) {
        ("local-agents", Some(prefix)) => vec![agents_on_vm(prefix), agents_in_tenant(), vm_reporting(prefix)],
        ("mde-onboarding", Some(prefix)) => vec![vm_reporting(prefix)],
        _ => vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_vm_of_the_lab_matches_by_its_name_start() {
        assert_eq!(vm_prefix("lbca96"), "e7lab-lbca96");
        let check = local_agents_check(&vm_prefix("lbca96"));
        assert!(check.contains("| where Device startswith \"e7lab-lbca96\""), "{check}");
        assert!(!check.contains("=~"), "no exact name: a rebuilt VM is e7lab-<id>-2 and Defender may add the domain");
        let reporting = &for_step("mde-onboarding", Some("e7lab-lbca96"))[0].text;
        assert!(reporting.contains("| where DeviceName startswith \"e7lab-lbca96\""), "{reporting}");
    }

    #[test]
    fn the_shown_query_makes_the_same_check_as_the_app() {
        let check = local_agents_check("e7lab-abc123");
        let shown = &for_step("local-agents", Some("e7lab-abc123"))[0].text;
        let base = check.trim_end_matches("\n| take 50");
        assert!(shown.contains(base), "{shown}");
        assert!(check.contains("Platform == \"LocalAgents\"") && check.contains("RawAgentInfo.localAgentMetadata") && check.contains("Uninstalled"));
    }

    #[test]
    fn a_name_cannot_change_the_query() {
        let q = local_agents_check("e7lab-abc123\" or 1==1 //");
        assert!(q.contains("Device startswith \"e7lab-abc123or11\""), "{q}");
        assert!(!q.contains("1==1") && !q.contains("//"), "{q}");
        for query in for_step("local-agents", Some("x\"y")) {
            assert!(!query.text.contains("x\"y") && !query.title.contains("x\"y"), "{}", query.text);
        }
    }

    #[test]
    fn every_query_sets_its_own_time_range_and_uses_known_tables() {
        for step in ["local-agents", "mde-onboarding"] {
            let queries = for_step(step, Some("e7lab-abc123"));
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
        for query in for_step("local-agents", Some("PREFIX")) {
            let text = query.text.replace("PREFIX", "e7lab-<id>");
            assert!(guide.contains(&format!("```kusto\n{text}\n```")), "docs/follow-up-guide.md lacks:\n{text}");
            let title = query.title.replace("PREFIX", "e7lab-<id>");
            assert!(guide.contains(&format!("**{title}**")), "docs/follow-up-guide.md lacks the title {title}");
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
