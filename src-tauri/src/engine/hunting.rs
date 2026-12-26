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
//!
//! Advanced hunting keeps 30 days of records, so a deleted VM's records stay
//! there under the same name. The lab queries start at [`VM_BUILT_AT`] when
//! the app has it, so a VM that a rebuild or a Dehydrate replaced does not
//! count.

use serde::Serialize;

use super::journal::Journal;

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

/// Every VM this lab builds has a name that starts with this: the first
/// name (`default_vm_name`: me7-MMDD-HHMM), then nothing, or -2 to -9 when a
/// rebuild had to pick another name. Defender reports the computer name,
/// sometimes with the domain after it, so the queries match on this start
/// rather than on one exact name.
pub fn vm_prefix(lab_id: &str) -> String {
    safe(&super::vm_name_base(lab_id))
}

/// Since when Defender records can belong to the lab's current VM (RFC 3339):
/// recorded when the VM step starts building a new VM, and when a Dehydrate
/// that finished has removed the lab, VM included.
pub const VM_BUILT_AT: &str = "vmBuiltAt";

/// The lab's VMs as the queries find them.
#[derive(Clone, Debug, PartialEq)]
pub struct LabVms {
    /// Every VM name of this lab starts with this ([`vm_prefix`]).
    pub prefix: String,
    /// [`VM_BUILT_AT`] as a KQL datetime value (2026-12-14T04:00:00Z).
    /// None when the app has no such time for this lab (a VM an earlier
    /// version built): the queries then cover the last 30 days.
    pub since: Option<String>,
}

impl LabVms {
    pub fn new(lab_id: &str, built_at: Option<&str>) -> Self {
        Self { prefix: vm_prefix(lab_id), since: built_at.and_then(kql_time) }
    }

    /// Read from the lab's journal.
    pub fn of(journal: &Journal, lab_id: &str) -> Result<Self, String> {
        Ok(Self::new(lab_id, journal.output(lab_id, VM_BUILT_AT)?.as_deref()))
    }

    /// The line that drops records older than the current VM.
    fn since_line(&self) -> String {
        self.since.as_deref().map(|t| format!("\n| where Timestamp > datetime({t})")).unwrap_or_default()
    }

    /// How the query's first line describes the range.
    fn since_note(&self) -> String {
        self.since.as_deref().map(|t| format!(", records after {t}")).unwrap_or_default()
    }

    /// How the purpose explains the range, with a space before it.
    fn since_purpose(&self) -> String {
        match self.since.as_deref() {
            Some(t) => format!(" It counts only records from after {t}: anything older is from a VM that a rebuild or a Dehydrate replaced."),
            None => " An older row can be a VM that a rebuild replaced.".into(),
        }
    }
}

/// An RFC 3339 time as a KQL datetime value in UTC, or None. Only what
/// parses as a time gets into a query.
fn kql_time(stamp: &str) -> Option<String> {
    chrono::DateTime::parse_from_rfc3339(stamp.trim())
        .ok()
        .map(|t| t.with_timezone(&chrono::Utc).format("%Y-%m-%dT%H:%M:%SZ").to_string())
}

/// Letters, digits and hyphens only, so nothing can change the query.
fn safe(text: &str) -> String {
    text.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect()
}

/// An agent's name: AgentName in the table's reference, Name in Microsoft's
/// own sample queries. A column a table does not have would fail the query.
const AGENT_NAME: &str = "column_ifexists(\"AgentName\", column_ifexists(\"Name\", \"\"))";

/// Local AI agents on this lab's VMs that are still installed, one row per
/// agent with its latest record. The app's own check and the query shown
/// to you share these lines.
fn local_agents_on(vms: &LabVms) -> String {
    let prefix = safe(&vms.prefix);
    format!(
        "AgentsInfo
| where Timestamp > ago(30d){}
| where Platform == \"LocalAgents\"
| summarize arg_max(Timestamp, *) by AgentId
| where tostring(LifecycleStatus) !in~ (\"Deleted\", \"Uninstalled\")
| extend AgentMetadata = RawAgentInfo.localAgentMetadata
| extend Device = tostring(AgentMetadata.deviceName), Agent = {AGENT_NAME}
| where Device startswith \"{prefix}\"",
        vms.since_line()
    )
}

/// The query the app runs to see whether Defender found an agent on a VM of
/// this lab.
pub fn local_agents_check(vms: &LabVms) -> String {
    format!("{}\n| take 50", local_agents_on(vms))
}

fn agents_on_vm(vms: &LabVms) -> HuntingQuery {
    let prefix = safe(&vms.prefix);
    let since = vms.since_note();
    HuntingQuery {
        title: format!("AI agents Defender found on the lab VM ({prefix}…)"),
        purpose: format!("The same check the app makes, with the useful columns first. It matches every VM of this lab: their names start with {prefix}.{} No rows yet: Defender has not reported an agent on the VM; it can take a few hours after the agent starts.", if vms.since.is_some() { vms.since_purpose() } else { String::new() }),
        text: format!(
            "// AI agents that Defender for Endpoint found on the lab's VMs (names starting with {prefix}{since})\n{}
| project LastSeen = Timestamp, Agent, Vendor = tostring(AgentMetadata.vendor), Version, Device,
          Process = tostring(AgentMetadata.relatedProcess), Account = tostring(AgentMetadata.accountName)
| sort by Agent asc",
            local_agents_on(vms)
        ),
    }
}

fn agents_in_tenant() -> HuntingQuery {
    HuntingQuery {
        title: "Every local AI agent Defender found in this tenant".into(),
        purpose: "Lists agents on every onboarded device, with the device name Defender reports. Use it when the query for the lab VM shows nothing, to see whether the VM reports under another name.".into(),
        text: format!("// Local AI agents that Defender for Endpoint found on any device in this tenant
AgentsInfo
| where Timestamp > ago(30d)
| where Platform == \"LocalAgents\"
| summarize arg_max(Timestamp, *) by AgentId
| where tostring(LifecycleStatus) !in~ (\"Deleted\", \"Uninstalled\")
| extend AgentMetadata = RawAgentInfo.localAgentMetadata
| project LastSeen = Timestamp, Device = tostring(AgentMetadata.deviceName), Agent = {AGENT_NAME},
          Vendor = tostring(AgentMetadata.vendor), Version, Process = tostring(AgentMetadata.relatedProcess)
| sort by Device asc, Agent asc"),
    }
}

fn vm_reporting(vms: &LabVms) -> HuntingQuery {
    let prefix = safe(&vms.prefix);
    let since = vms.since_note();
    let older = vms.since_purpose();
    HuntingQuery {
        title: format!("Is the lab VM ({prefix}…) reporting to Defender for Endpoint?"),
        purpose: format!("Onboarding status and sensor health of each VM of this lab (names starting with {prefix}{since}), newest first.{older} No row: the VM is not onboarded yet; onboarding through Intune can take an hour or more after the VM starts."),
        text: format!(
            "// Onboarding status and sensor health of the lab's VMs (names starting with {prefix}{since})
DeviceInfo
| where Timestamp > ago(30d){}
| where DeviceName startswith \"{prefix}\"
| where isnotempty(OSPlatform)
| summarize arg_max(Timestamp, *) by DeviceId
| project LastSeen = Timestamp, DeviceName, OnboardingStatus, SensorHealthState,
          OSPlatform, OSVersion, ClientVersion, JoinType
| sort by LastSeen desc",
            vms.since_line()
        ),
    }
}

fn scenario_alerts(vms: Option<&LabVms>) -> HuntingQuery {
    // The detection test's alert carries no fixed title: Defender names what
    // it saw (run through Azure Run Command: "Suspicious RunCommandExtension.exe
    // behavior detected", seen 2026-12-19), so any Defender for Endpoint alert
    // on the lab VM counts.
    let on_vm = vms.map(|vms| format!(
        "\nlet LabVm = AlertEvidence
    | where Timestamp > ago(7d) and DeviceName startswith \"{}\"
    | distinct AlertId;",
        vms.prefix
    ));
    let endpoint = if on_vm.is_some() { "\n    or (ServiceSource == \"Microsoft Defender for Endpoint\" and AlertId in (LabVm))" } else { "" };
    HuntingQuery {
        title: "Alerts from the Perception scenario's signals".into(),
        purpose: "Defender for Endpoint's alerts on the lab VM (the detection test raises one), Defender for Cloud's sample alerts and the alert for the test phish once you report it, of the last 7 days, newest first, with the devices they name. No row for the lab VM 15 minutes after the signals were sent: the VM may not report to Defender for Endpoint yet (see the next query).".into(),
        text: format!(
            "// Alerts from the lab's Perception signals, last 7 days{}
AlertInfo
| where Timestamp > ago(7d)
| where Title has \"test alert\" or Title has \"sample alert\" or ServiceSource == \"Microsoft Defender for Cloud\"
    or Title == \"Email reported by user as malware or phish\"{endpoint}
| join kind=leftouter (AlertEvidence
    | where Timestamp > ago(7d) and isnotempty(DeviceName)
    | summarize Devices = make_set(DeviceName, 5) by AlertId) on AlertId
| project Timestamp, Title, Severity, ServiceSource, Devices
| sort by Timestamp desc",
            on_vm.unwrap_or_default()
        ),
    }
}

/// When Defender first heard from the lab's current VM: a detection test run
/// before then is not recorded (seen 2026-12-19, a rebuilt VM's first records
/// came a minute after its test). One row; First is empty when it has not.
pub fn first_heard_query(vms: &LabVms) -> String {
    format!(
        "union DeviceInfo, DeviceProcessEvents
| where Timestamp > ago(1d){}
| where DeviceName startswith \"{}\"
| summarize First = min(Timestamp)",
        vms.since_line(),
        vms.prefix
    )
}

/// The lab's Active Directory (Lab option Active Directory and Defender for
/// Identity): what Defender for Identity saw from the member server's
/// signals, and the alerts it raised about the domain. `dc` and `member` are
/// the servers' computer names, `netbios` the domain's NetBIOS name.
pub fn identity_queries(dc: &str, member: &str, netbios: &str) -> Vec<HuntingQuery> {
    let (dc, member, netbios) = (safe(dc), safe(member), safe(netbios));
    vec![
        HuntingQuery {
            title: "Alerts Defender for Identity raised about the lab's domain".into(),
            purpose: "Defender for Identity's alerts of the last 7 days that name the lab's servers or an account of its domain, newest first. With Recommended test mode on, they come within minutes of the Active Directory signals; otherwise many wait for a learning period.".into(),
            text: format!(
                "// Defender for Identity's alerts about the lab's domain, last 7 days
let LabDomain = AlertEvidence
    | where Timestamp > ago(7d)
    | where DeviceName startswith \"{dc}\" or DeviceName startswith \"{member}\" or AccountDomain =~ \"{netbios}\"
    | distinct AlertId;
AlertInfo
| where Timestamp > ago(7d)
| where ServiceSource == \"Microsoft Defender for Identity\" and AlertId in (LabDomain)
| project Timestamp, Title, Severity, Category
| sort by Timestamp desc"
            ),
        },
        HuntingQuery {
            title: "What Defender for Identity sees on the lab's domain controller".into(),
            purpose: "The LDAP, SAMR, DNS and sign-in activity Defender for Identity recorded on the domain controller in the last day, by kind. Rows from the member server after Send the signals again show that the sensor sees the signals; none an hour after the sensor runs: check its health in the Defender portal (Settings > Identities > Sensors).".into(),
            text: format!(
                "// Activity Defender for Identity recorded on the lab's domain controller, last day
union IdentityQueryEvents, IdentityLogonEvents, IdentityDirectoryEvents
| where Timestamp > ago(1d)
| where DestinationDeviceName startswith \"{dc}\" or DeviceName startswith \"{member}\" or DeviceName startswith \"{dc}\"
| summarize Count = count(), Last = max(Timestamp) by ActionType, Protocol
| sort by Last desc"
            ),
        },
    ]
}

/// The queries for a step. `vms` is None when the lab has no VM: both
/// steps are then skipped, so they offer none.
pub fn for_step(step_id: &str, vms: Option<&LabVms>) -> Vec<HuntingQuery> {
    match (step_id, vms) {
        ("local-agents", Some(vms)) => vec![agents_on_vm(vms), agents_in_tenant(), vm_reporting(vms)],
        ("mde-onboarding", Some(vms)) => vec![vm_reporting(vms)],
        ("scenario-signals", Some(vms)) => vec![scenario_alerts(Some(vms)), vm_reporting(vms)],
        ("scenario-signals", None) => vec![scenario_alerts(None)],
        _ => vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vms(prefix: &str) -> LabVms {
        LabVms { prefix: prefix.into(), since: None }
    }

    fn built(prefix: &str, at: &str) -> LabVms {
        LabVms { prefix: prefix.into(), since: kql_time(at) }
    }

    #[test]
    fn every_vm_of_the_lab_matches_by_its_name_start() {
        assert_eq!(vm_prefix("lbca96"), "e7lab-lbca96");
        let check = local_agents_check(&LabVms::new("lbca96", None));
        assert!(check.contains("| where Device startswith \"e7lab-lbca96\""), "{check}");
        assert!(!check.contains("=~"), "no exact name: a rebuilt VM is e7lab-<id>-2 and Defender may add the domain");
        let reporting = &for_step("mde-onboarding", Some(&vms("e7lab-lbca96")))[0].text;
        assert!(reporting.contains("| where DeviceName startswith \"e7lab-lbca96\""), "{reporting}");
    }

    #[test]
    fn a_replaced_vm_does_not_count_once_the_build_time_is_known() {
        let lab = built("e7lab-lbca96", "2026-12-14T13:05:09.123+09:00");
        assert_eq!(lab.since.as_deref(), Some("2026-12-14T04:05:09Z"), "UTC, whole seconds");
        let line = "| where Timestamp > ago(30d)\n| where Timestamp > datetime(2026-12-14T04:05:09Z)\n";
        assert!(local_agents_check(&lab).contains(line), "{}", local_agents_check(&lab));
        let queries = for_step("local-agents", Some(&lab));
        assert!(queries[0].text.contains(line) && queries[2].text.contains(line), "{:?}", queries);
        assert!(queries[0].text.lines().next().unwrap().contains("records after 2026-12-14T04:05:09Z"));
        assert!(queries[0].purpose.contains("only records from after 2026-12-14T04:05:09Z") && queries[2].purpose.contains("only records from after 2026-12-14T04:05:09Z"));
        assert!(!queries[2].purpose.contains("older row"));
        assert!(!queries[1].text.contains("datetime("), "the tenant-wide list stays the last 30 days");
        // Nothing recorded (a VM built by an older version): the last 30 days.
        assert!(!local_agents_check(&vms("e7lab-lbca96")).contains("datetime("));
        let plain = for_step("local-agents", Some(&vms("e7lab-lbca96")));
        assert!(plain[2].purpose.contains("older row") && !plain[0].purpose.contains("older row"), "{plain:?}");
    }

    #[test]
    fn the_time_comes_from_the_journal() {
        let journal = Journal::in_memory().unwrap();
        assert_eq!(LabVms::of(&journal, "abc123").unwrap(), LabVms { prefix: "e7lab-abc123".into(), since: None });
        journal.set_output("abc123", VM_BUILT_AT, "2026-12-14T04:05:09+00:00").unwrap();
        assert_eq!(LabVms::of(&journal, "abc123").unwrap().since.as_deref(), Some("2026-12-14T04:05:09Z"));
        journal.reset_lab("abc123").unwrap();
        assert_eq!(LabVms::of(&journal, "abc123").unwrap().since, None);
    }

    #[test]
    fn the_shown_query_makes_the_same_check_as_the_app() {
        for lab in [vms("e7lab-abc123"), built("e7lab-abc123", "2026-12-14T04:05:09Z")] {
            let check = local_agents_check(&lab);
            let shown = &for_step("local-agents", Some(&lab))[0].text;
            let base = check.trim_end_matches("\n| take 50");
            assert!(shown.contains(base), "{shown}");
            assert!(check.contains("Platform == \"LocalAgents\"") && check.contains("RawAgentInfo.localAgentMetadata") && check.contains("Uninstalled"));
        }
    }

    #[test]
    fn nothing_from_the_journal_can_change_the_query() {
        let q = local_agents_check(&vms("e7lab-abc123\" or 1==1 //"));
        assert!(q.contains("Device startswith \"e7lab-abc123or11\""), "{q}");
        assert!(!q.contains("1==1") && !q.contains("//"), "{q}");
        for query in for_step("local-agents", Some(&vms("x\"y"))) {
            assert!(!query.text.contains("x\"y") && !query.title.contains("x\"y"), "{}", query.text);
        }
        for bad in ["2026-12-14) | take 1 //", "yesterday", "", "2026-12-14"] {
            assert_eq!(built("e7lab-abc123", bad).since, None, "{bad}");
        }
    }

    #[test]
    fn every_query_sets_its_own_time_range_and_uses_known_tables() {
        for step in ["local-agents", "mde-onboarding"] {
            for lab in [vms("e7lab-abc123"), built("e7lab-abc123", "2026-12-14T04:05:09Z")] {
                let queries = for_step(step, Some(&lab));
                assert!(!queries.is_empty(), "{step}");
                for q in queries {
                    assert!(q.text.contains("| where Timestamp > ago(30d)"), "{}", q.text);
                    assert!(q.text.contains("\nAgentsInfo\n") || q.text.contains("\nDeviceInfo\n"), "{}", q.text);
                    assert!(!q.text.contains("AIAgentsInfo"), "the retired table");
                    assert!(q.text.lines().next().unwrap().starts_with("// "), "a pasted query says what it is");
                    assert_eq!(q.text.matches("//").count(), 1, "one comment, on the first line: {}", q.text);
                    assert!(!q.title.is_empty() && !q.purpose.is_empty());
                }
            }
        }
    }

    #[test]
    fn the_follow_up_guide_shows_the_same_queries() {
        // Windows checkouts may turn the guide's line endings into CRLF.
        let guide = include_str!("../../../docs/follow-up-guide.md").replace("\r\n", "\n");
        for query in for_step("local-agents", Some(&vms("PREFIX"))) {
            let text = query.text.replace("PREFIX", "me7-MMDD-HHMM");
            assert!(guide.contains(&format!("```kusto\n{text}\n```")), "docs/follow-up-guide.md lacks:\n{text}");
            let title = query.title.replace("PREFIX", "me7-MMDD-HHMM");
            assert!(guide.contains(&format!("**{title}**")), "docs/follow-up-guide.md lacks the title {title}");
        }
        assert!(guide.contains("| where Timestamp > datetime("), "the guide says how the app limits a rebuilt lab's queries");
    }

    #[test]
    fn steps_without_a_vm_offer_no_vm_queries() {
        assert!(for_step("mde-onboarding", None).is_empty());
        assert!(for_step("local-agents", None).is_empty(), "the step is skipped when the lab has no VM");
        assert!(for_step("defender-portal", Some(&vms("e7lab-abc123"))).is_empty());
        let reporting = &for_step("mde-onboarding", Some(&vms("e7lab-abc123")))[0].text;
        assert!(reporting.contains("| where isnotempty(OSPlatform)\n| summarize"), "skips rows without OSPlatform, as Microsoft's sample for a device's latest state does");
    }
}
