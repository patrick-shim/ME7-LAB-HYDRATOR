//! Defender hunting: practice cases for a security operations center (SOC)
//! analyst, over the signals this lab sends and what Defender EASM sees of it
//! from the internet. Each case tells what happened,
//! gives the queries to run in Defender advanced hunting, asks questions and
//! holds the answers.
//!
//! Tables and columns follow Microsoft's advanced hunting schema (Microsoft
//! Learn, December 2026). The app can run the same queries with the lab app's
//! ThreatHunting.Read.All, to say whether Defender holds records for a case.
//! Reading is all a case does: it changes nothing in the tenant.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::hunting::HuntingQuery;
use super::scenario_view::{INVESTIGATE, TRIAGE, WEB_PEN_TEST};
use super::scenario_phish::SUBJECT;
use super::signal_items::{CLOUD, ENDPOINT, PHISH};
use crate::api::Api;

/// What a case works on: the signals a page sends, or what Defender EASM found.
pub const THREAT_SIGNALS: &str = "signals";
pub const ACTIVE_DIRECTORY: &str = "identity";
pub const EXTERNAL_SURFACE: &str = "easm";

/// A question of a case, with its answer.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Question {
    pub ask: &'static str,
    pub answer: String,
}

/// A Defender product: the short name people use, and its name.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Product {
    pub short: &'static str,
    pub name: &'static str,
}

const MDE: Product = Product { short: "MDE", name: "Microsoft Defender for Endpoint" };
const MDC: Product = Product { short: "MDC", name: "Microsoft Defender for Cloud" };
const MDO: Product = Product { short: "MDO", name: "Microsoft Defender for Office 365" };
const MDI: Product = Product { short: "MDI", name: "Microsoft Defender for Identity" };
const EASM: Product = Product { short: "EASM", name: "Microsoft Defender External Attack Surface Management" };

/// One practice case.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HuntingCase {
    pub id: &'static str,
    pub name: &'static str,
    /// What the case is about, in one sentence.
    pub brief: &'static str,
    pub products: Vec<Product>,
    /// What it works on ([`THREAT_SIGNALS`], [`ACTIVE_DIRECTORY`], [`EXTERNAL_SURFACE`]).
    pub signals: &'static [&'static str],
    /// Whether that is there: the signals were sent, or the EASM workspace is built.
    pub ready: bool,
    pub story: String,
    pub queries: Vec<HuntingQuery>,
    pub questions: Vec<Question>,
    /// What an analyst does next in a real incident.
    pub next: String,
    /// The Perception playbook that works on the same signals.
    pub playbook: &'static str,
}

/// What of the lab the cases name, and which signals went out.
#[derive(Clone, Debug, Default)]
pub struct Lab {
    /// Since when records can belong to this lab, as a KQL datetime value
    /// (`hunting::VM_BUILT_AT`; the signals go out after the VM is there):
    /// advanced hunting keeps 30 days, so the signals of a lab that was
    /// removed since are still found. None: the lab has no VM, or an earlier
    /// version built it, and the queries cover the 30 days.
    pub since: Option<String>,
    /// What every name of the lab's VM starts with (`hunting::vm_prefix`); None in a lab without a VM.
    pub vm: Option<String>,
    pub domain_controller: String,
    pub member_server: String,
    pub honeytoken: String,
    /// The kinds the last set of threat signals sent (endpoint, cloud, phish); empty when none was sent.
    pub sent: Vec<String>,
    /// The Active Directory signals went out.
    pub domain_signals: bool,
    /// Defender EASM; None when the option is off.
    pub external: Option<External>,
}

/// What the case about the internet's view needs.
#[derive(Clone, Debug, Default)]
pub struct External {
    /// Hydrate made the EASM workspace.
    pub built: bool,
    /// The lab's names and address, as `exposure_graph::lab_names` lists them; empty while the lab has no domain.
    pub names: Vec<String>,
}

impl Lab {
    /// Where every query's time range starts.
    fn start(&self) -> String {
        self.since.as_deref().map(|at| format!("datetime({at})")).unwrap_or_else(|| r"ago(30d)".into())
    }

    /// The same, as the query's first line says it.
    fn span(&self) -> &'static str {
        if self.since.is_some() { r"since the lab's VM was built" } else { r"last 30 days" }
    }
}

fn query(title: &str, purpose: &str, text: String) -> HuntingQuery {
    HuntingQuery { title: title.into(), purpose: purpose.into(), text }
}

fn question(ask: &'static str, answer: impl Into<String>) -> Question {
    Question { ask, answer: answer.into() }
}

/// The cases, from the first look at the queue to one story of it all.
pub fn cases(lab: &Lab) -> Vec<HuntingCase> {
    let sent = |kind: &str| lab.sent.iter().any(|k| k == kind);
    let mut cases = vec![triage(lab, sent(ENDPOINT) || sent(CLOUD))];
    if let Some(vm) = &lab.vm {
        cases.push(powershell(lab, vm, sent(ENDPOINT)));
    }
    cases.push(phish(lab, sent(PHISH)));
    cases.push(recon(lab));
    cases.push(spray(lab));
    cases.push(timeline(lab, !lab.sent.is_empty() && lab.domain_signals));
    cases.extend(lab.external.as_ref().map(external));
    cases
}

fn triage(lab: &Lab, ready: bool) -> HuntingCase {
    let (start, span) = (lab.start(), lab.span());
    HuntingCase {
        id: "triage",
        name: "Sort the morning's alert queue",
        brief: "Decide what to look at first, as a tier 1 analyst does at the start of a shift.",
        products: vec![MDE, MDC],
        signals: &[THREAT_SIGNALS],
        ready,
        story: "You start your shift and dozens of alerts wait. Before you open them one by one, group them by the product that sent them, then pick the ones that name a real device or person.".into(),
        queries: vec![
            query(
                "Group the alerts by product and severity",
                "The product with the most alerts is not always the one to start with. Read the titles too.",
                format!(
                    "// Alerts by product and severity, with some of their titles, {span}
AlertInfo
| where Timestamp > {start}
| summarize Alerts = dcount(AlertId), Last = max(Timestamp), Titles = make_set(Title, 5) by ServiceSource, Severity
| sort by Alerts desc"
                ),
            ),
            query(
                "Set the samples aside, and add the devices and accounts",
                "What is left happened to the lab's own devices and people. Start with the rows that name a device.",
                format!(
                    "// The other alerts, with the devices and accounts behind them, {span}
AlertInfo
| where Timestamp > {start}
| where Title !has \"sample alert\"
| join kind=leftouter (AlertEvidence
    | where Timestamp > {start}
    | summarize Devices = make_set_if(DeviceName, isnotempty(DeviceName), 5),
                Accounts = make_set_if(AccountName, isnotempty(AccountName), 5) by AlertId) on AlertId
| project Timestamp, Title, Severity, ServiceSource, Devices, Accounts
| sort by Timestamp desc"
                ),
            ),
        ],
        questions: vec![
            question(
                "Which product sent the most alerts, and are they real attacks?",
                "Defender for Cloud. Their titles start with [SAMPLE ALERT], and the resources they name do not exist. You can close them.",
            ),
            question(
                "Which alert do you open first?",
                "One that names a device of the lab, such as the alert of Defender for Endpoint on the lab VM: a program really ran there. The next case follows it.",
            ),
            question(
                "Some alerts name Azure VM extensions. Did an attacker use them?",
                "Not here. The app sends its signals to the servers through Azure's Run Command, and an attacker with access to Azure could do the same. In a real incident, look up in the Azure activity log who ran the command.",
            ),
        ],
        next: "Set a classification on the sample alerts and close them, and assign the lab VM's alert to yourself.".into(),
        playbook: TRIAGE,
    }
}

fn powershell(lab: &Lab, vm: &str, ready: bool) -> HuntingCase {
    let (start, span) = (lab.start(), lab.span());
    HuntingCase {
        id: "powershell",
        name: "Follow a hidden PowerShell",
        brief: "Start from one alert, and find what ran and how far it spread.",
        products: vec![MDE],
        signals: &[THREAT_SIGNALS],
        ready,
        story: format!("On the lab VM {vm}, a PowerShell with a hidden window tried to download a program named invoice.exe. Find out what started it, and whether another device shows the same."),
        queries: vec![
            query(
                "See the command line and what started it",
                "Read the options in ProcessCommandLine, and the program in InitiatingProcessFileName that started this PowerShell.",
                format!(
                    "// PowerShell that downloads something on the lab VM, {span}
DeviceProcessEvents
| where Timestamp > {start}
| where DeviceName startswith \"{vm}\"
| where FileName =~ \"powershell.exe\"
| where ProcessCommandLine has \"DownloadFile\" and ProcessCommandLine has \"invoice.exe\"
| project Timestamp, DeviceName, AccountName, ProcessCommandLine,
          InitiatingProcessFileName, InitiatingProcessParentFileName
| sort by Timestamp desc"
                ),
            ),
            query(
                "Look for the same on every device",
                "The device's name is no longer part of the query. One row means that it stayed on one device.",
                format!(
                    "// The same behavior on any device in the tenant, {span}
DeviceProcessEvents
| where Timestamp > {start}
| where FileName =~ \"powershell.exe\"
| where ProcessCommandLine has \"DownloadFile\" and ProcessCommandLine has \"Hidden\"
| summarize Runs = count(), First = min(Timestamp), Last = max(Timestamp) by DeviceName, AccountName
| sort by Last desc"
                ),
            ),
        ],
        questions: vec![
            question(
                "Which three things in the command line look suspicious?",
                "It gets around the execution policy (-ExecutionPolicy Bypass), hides its window (-WindowStyle Hidden) and keeps its errors quiet (silentlycontinue).",
            ),
            question(
                "What started it, and as which account?",
                "Another powershell.exe, which cmd.exe had started, as the account system. That is how Azure's Run Command works, which the lab uses to send its signals.",
            ),
            question(
                "What did it try to download, and from where?",
                "The program invoice.exe, from the VM's own address (http://127.0.0.1/1.exe). The row shows the attempt only. It cannot succeed, because the VM offers no such program: this is Microsoft's own detection test.",
            ),
        ],
        next: "In a real incident, isolate the device and block the file and the address it came from. MITRE ATT&CK techniques: T1059.001 (PowerShell) and T1105 (Ingress Tool Transfer).".into(),
        playbook: TRIAGE,
    }
}

fn phish(lab: &Lab, ready: bool) -> HuntingCase {
    let (start, span) = (lab.start(), lab.span());
    HuntingCase {
        id: "phish",
        name: "Find everyone who got a phishing mail",
        brief: "Go from one reported message to all who received it and all who clicked.",
        products: vec![MDO],
        signals: &[THREAT_SIGNALS],
        ready,
        story: "Someone reports a mail that asks them to confirm their payroll details. Check who sent it and where its link leads, then find out who else received it and who clicked the link.".into(),
        queries: vec![
            query(
                "See the mail and the links in it",
                "Delivered in the DeliveryAction column means that the mail reached the person's mailbox.",
                format!(
                    "// The payroll phish, where it was delivered and the links in it, {span}
EmailEvents
| where Timestamp > {start}
| where Subject startswith \"{SUBJECT}\"
| join kind=leftouter (EmailUrlInfo
    | where Timestamp > {start}
    | summarize Links = make_set(Url, 5) by NetworkMessageId) on NetworkMessageId
| project Timestamp, SenderFromAddress, RecipientEmailAddress, Subject, DeliveryAction, DeliveryLocation, Links
| sort by Timestamp desc"
                ),
            ),
            query(
                "Find who clicked the link",
                "No rows means that no click was recorded. A click shows only where Safe Links checks the links.",
                format!(
                    "// Who clicked a link in the payroll phish, {span}
let Phish = EmailEvents
| where Timestamp > {start}
| where Subject startswith \"{SUBJECT}\"
| distinct NetworkMessageId;
UrlClickEvents
| where Timestamp > {start}
| where NetworkMessageId in (Phish)
| project Timestamp, AccountUpn, Url, ActionType, IsClickedThrough, Workload
| sort by Timestamp desc"
                ),
            ),
        ],
        questions: vec![
            question("How many people received this mail?", "One. The lab mails the test phish only to the mailbox of the account that runs the lab. If you sent the signals more than once, there can be more rows."),
            question(
                "Which signs of phishing does the mail show?",
                "The row shows a deadline in the subject (before Friday) and a sender whose address is the recipient's own instead of the payroll provider's. The mail itself adds a threat: accounts that are not confirmed are paused. The link leads to example.com, which is harmless.",
            ),
        ],
        next: "In a real incident, delete the mail from every mailbox that got it, then reset the password and end the sessions of everyone who clicked. MITRE ATT&CK technique: T1566.002 (Spearphishing Link).".into(),
        playbook: TRIAGE,
    }
}

fn recon(lab: &Lab) -> HuntingCase {
    let (server, dc) = (&lab.member_server, &lab.domain_controller);
    let (start, span) = (lab.start(), lab.span());
    HuntingCase {
        id: "recon",
        name: "Catch someone exploring the domain",
        brief: "Find the traces of one stolen account that looked around the domain.",
        products: vec![MDI],
        signals: &[ACTIVE_DIRECTORY],
        ready: lab.domain_signals,
        story: format!("An attacker took over an employee's account and asked the domain controller {dc} about its users and admins, from the member server {server}. Defender for Identity records each question, whether or not an alert comes."),
        queries: vec![
            query(
                "See what the server asked the domain",
                "QueryTarget and Query say who or what it asked about. Read the rows with no AccountName too: Defender does not name an account for every question.",
                format!(
                    "// What the member server asked the domain controller, {span}
IdentityQueryEvents
| where Timestamp > {start}
| where DeviceName startswith \"{server}\"
| project Timestamp, AccountName, ActionType, QueryType, QueryTarget, Query, Protocol, DestinationDeviceName
| sort by Timestamp desc"
                ),
            ),
            query(
                "Compare it with a normal hour",
                "Many questions within one hour, after hours with few, are what exploring looks like.",
                format!(
                    "// Questions to the domain controller per hour and device, {span}
IdentityQueryEvents
| where Timestamp > {start}
| summarize Questions = count(), Targets = dcount(QueryTarget) by Hour = bin(Timestamp, 1h), DeviceName
| sort by Hour desc"
                ),
            ),
        ],
        questions: vec![
            question("Which group would an attacker ask about first?", "Domain Admins. Its members control the whole domain."),
            question(
                "Why is this not an admin's tool at work?",
                "Within a few minutes, this server asked for all users, the admins, the service accounts and a copy of the whole DNS zone (Axfr). Nobody's daily work needs that.",
            ),
        ],
        next: "In a real incident, disable the employee's account and reset its password, then check where else it signed in. MITRE ATT&CK techniques: T1087.002 (Domain Account) and T1069.002 (Domain Groups).".into(),
        playbook: INVESTIGATE,
    }
}

fn spray(lab: &Lab) -> HuntingCase {
    let server = &lab.member_server;
    let (start, span) = (lab.start(), lab.span());
    HuntingCase {
        id: "spray",
        name: "Find a password spray",
        brief: "One wrong password per account locks nobody out. It shows only when you group the sign-ins.",
        products: vec![MDI],
        signals: &[ACTIVE_DIRECTORY],
        ready: lab.domain_signals,
        story: "An attacker tried one password on many accounts. Each account alone looks like a typing mistake, so group the failed sign-ins by the device they came from.".into(),
        queries: vec![
            query(
                "Count the accounts that failed on one device",
                "Five or more accounts within 10 minutes are hardly one person's mistakes.",
                format!(
                    "// Devices that failed to sign in with many accounts within 10 minutes, {span}
IdentityLogonEvents
| where Timestamp > {start}
| where ActionType == \"LogonFailed\"
| summarize Tries = count(), Accounts = dcount(AccountName), Names = make_set(AccountName, 40)
    by DeviceName, Time = bin(Timestamp, 10m)
| where Accounts >= 5
| sort by Time desc"
                ),
            ),
            query(
                "Check whether a sign-in worked afterwards",
                "An account that failed first and signed in right after has a password the attacker now knows.",
                format!(
                    "// Successful sign-ins from the same server, {span}
IdentityLogonEvents
| where Timestamp > {start}
| where DeviceName startswith \"{server}\" and ActionType == \"LogonSuccess\"
| summarize SignIns = count(), First = min(Timestamp), Last = max(Timestamp) by AccountName, Protocol
| sort by Last desc"
                ),
            ),
        ],
        questions: vec![
            question("Which device tried the accounts, and how many?", format!("The member server {server}, with 31 accounts: the lab's ten users, 20 names the domain does not have, and a decoy. Defender can record one try more than once, so count the accounts and not the tries.")),
            question(
                "One of the names is a decoy. Which one?",
                format!("{}. Nobody uses this account, so a single try to sign in with it is a sign of an intruder.", lab.honeytoken),
            ),
            question(
                "Did one of the accounts sign in afterwards?",
                "No. The sign-ins that worked are those of the employee's account the attacker already had. Some rows name no account, so the records do not say whose sign-ins those are.",
            ),
        ],
        next: "In a real incident, first block any account that signed in after the tries, then require multifactor authentication. MITRE ATT&CK technique: T1110.003 (Password Spraying).".into(),
        playbook: INVESTIGATE,
    }
}

fn timeline(lab: &Lab, ready: bool) -> HuntingCase {
    let server = &lab.member_server;
    let (start, span) = (lab.start(), lab.span());
    let endpoint = lab
        .vm
        .as_ref()
        .map(|vm| {
            format!(
                "
  (DeviceProcessEvents
  | where Timestamp > {start} and DeviceName startswith \"{vm}\"
  | where FileName =~ \"powershell.exe\" and ProcessCommandLine has \"DownloadFile\" and ProcessCommandLine has \"invoice.exe\"
  | project Timestamp, Source = \"Endpoint\", Where = DeviceName, What = ProcessCommandLine),"
            )
        })
        .unwrap_or_default();
    HuntingCase {
        id: "timeline",
        name: "Tell it as one story",
        brief: "Put the mail, the device and the domain on one timeline, the backbone of a report.",
        products: if lab.vm.is_some() { vec![MDE, MDO, MDI] } else { vec![MDO, MDI] },
        signals: &[THREAT_SIGNALS, ACTIVE_DIRECTORY],
        ready,
        story: "Your lead asks what happened, on one page. Bring the records of the mail, the device and the domain into one table, in the order of time.".into(),
        queries: vec![query(
            "Put the records of all products in order",
            "Read the What column from top to bottom.",
            format!(
                "// One timeline of mail, endpoint and domain, {span}
union
  (EmailEvents
  | where Timestamp > {start} and Subject startswith \"{SUBJECT}\"
  | project Timestamp, Source = \"Mail\", Where = RecipientEmailAddress, What = Subject),{endpoint}
  (IdentityQueryEvents
  | where Timestamp > {start} and DeviceName startswith \"{server}\"
  | summarize Questions = count() by Timestamp = bin(Timestamp, 10m), DeviceName
  | project Timestamp, Source = \"Domain\", Where = DeviceName, What = strcat(\"Asked the domain controller \", Questions, \" questions\")),
  (IdentityLogonEvents
  | where Timestamp > {start} and DeviceName startswith \"{server}\" and ActionType == \"LogonFailed\"
  | summarize Accounts = dcount(AccountName) by Timestamp = bin(Timestamp, 10m), DeviceName
  | project Timestamp, Source = \"Domain\", Where = DeviceName, What = strcat(\"Failed to sign in with \", Accounts, \" accounts\"))
| sort by Timestamp asc"
            ),
        )],
        questions: vec![
            question(
                "Sum it up in three sentences: one for the device, one for the domain and one for the mailbox.",
                "For example: On the lab VM, a hidden PowerShell tried to download a program. From the member server, a stolen account explored the domain and tried a password on 31 others, and none of those signed in afterwards. One person received a mail that asked for payroll details, and no click on its link was recorded.",
            ),
            question(
                "Did one of these lead to the next?",
                "No. The lab sends these signals separately, so their order differs from lab to lab. That two records lie close together in time does not prove that one caused the other: look for the same account, device or address before you say so.",
            ),
        ],
        next: "Give the same alerts to Perception, and compare its report with your three sentences.".into(),
        playbook: TRIAGE,
    }
}

/// The exposure graph's tables hold what is there now, so these queries have no time range.
fn external(external: &External) -> HuntingCase {
    let mut queries = vec![query(
        "Count what EASM found, by kind",
        "No rows means that Exposure Management has nothing from EASM yet: it is not connected, or the first data is on its way.",
        "// What Defender EASM brought into Exposure Management, by kind, as it is now
ExposureGraphNodes
| where tostring(NodeProperties.rawData.deepLink) has \"Microsoft_Azure_EASM\"
| summarize Assets = dcount(NodeId), Names = make_set(NodeName, 10) by NodeLabel
| sort by Assets desc"
            .into(),
    )];
    if !external.names.is_empty() {
        let names = external.names.iter().map(|name| format!("\"{name}\"")).collect::<Vec<_>>().join(", ");
        queries.push(query(
            "Look up the lab's own hosts",
            "Details holds what is known about each one. Open a row to read it.",
            format!(
                "// The lab's names and address in Exposure Management, as they are now
ExposureGraphNodes
| where NodeName has_any ({names})
| project NodeLabel, NodeName, Categories, Details = NodeProperties.rawData
| sort by NodeLabel asc, NodeName asc"
            ),
        ));
        queries.push(query(
            "Follow what they are connected to",
            "Read each row as a sentence: the source, the connection, the target.",
            format!(
                "// What the lab's names and address are connected to, as it is now
let Names = dynamic([{names}]);
ExposureGraphEdges
| where SourceNodeName has_any (Names) or TargetNodeName has_any (Names)
| project SourceNodeLabel, SourceNodeName, EdgeLabel, TargetNodeLabel, TargetNodeName
| sort by EdgeLabel asc, SourceNodeName asc"
            ),
        ));
    }
    HuntingCase {
        id: "external",
        name: "See the lab as the internet does",
        brief: "Find the lab's web hosts in Exposure Management, and what each one is connected to.",
        products: vec![EASM],
        signals: &[EXTERNAL_SURFACE],
        ready: external.built,
        story: "An attacker starts with what the internet shows. Defender EASM looked at the lab from there, and Exposure Management keeps what it found beside your devices and accounts. No alert leads you here: you look before somebody attacks.".into(),
        queries,
        questions: vec![
            question(
                "Which of these did EASM find by itself?",
                "All that is not a name or an address on the list of seeds on Web app attack and defense. The app gives EASM only those; the rest follows from them.",
            ),
            question(
                "Why do these queries set no time range, unlike the other cases?",
                "The other tables record events, each with its time. These two hold what is there now and have no Timestamp column, so they do not say since when a host is open to the internet.",
            ),
            question(
                "The lab's address shows weak spots or certificates of a server you do not know. Are they the lab's?",
                "Look at when EASM last saw them. Azure gives a released address to another customer, and EASM keeps what it saw there before (seen with a lab in December 2026). What is older than the lab belonged to whoever had the address then.",
            ),
            question(
                "A host of the lab is missing. Is it hidden from the internet?",
                "Do not conclude that. EASM may not have confirmed it yet, or the newest data has not reached Exposure Management. Compare with the hosts on Web app attack and defense.",
            ),
        ],
        next: "In a real review, find the owner of every host and ask whether it must be open to the internet. Take down what nobody needs, and test the rest. MITRE ATT&CK technique of an attacker who looks for such hosts: T1595 (Active Scanning).".into(),
        playbook: WEB_PEN_TEST,
    }
}

/// What Defender holds for one query of a case.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryRecords {
    pub title: String,
    pub rows: u64,
    /// The first rows, when one case was asked for.
    #[serde(default)]
    pub sample: Vec<Value>,
    /// Why Defender did not answer this query.
    #[serde(default)]
    pub problem: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaseRecords {
    pub id: String,
    pub queries: Vec<QueryRecords>,
}

/// How many rows one case's answer shows.
const SAMPLE: usize = 20;

/// A row without the notes on its columns' types that Microsoft Graph adds.
fn without_types(mut row: Value) -> Value {
    if let Some(columns) = row.as_object_mut() {
        columns.retain(|name, _| !name.contains("@odata"));
    }
    row
}

/// Runs the cases' queries in Defender advanced hunting: how many rows each
/// finds, and with `only` (a case's id) that case's first rows. Read only.
pub async fn records(api: &dyn Api, cases: &[HuntingCase], only: Option<&str>) -> Result<Vec<CaseRecords>, String> {
    if let Some(id) = only {
        if !cases.iter().any(|case| case.id == id) {
            return Err(format!("Unknown case '{id}'. This lab's cases: {}.", cases.iter().map(|case| case.id).collect::<Vec<_>>().join(", ")));
        }
    }
    let mut found = Vec::new();
    for case in cases.iter().filter(|case| only.is_none_or(|id| case.id == id)) {
        let mut queries = Vec::new();
        for query in &case.queries {
            let answer = super::scenario_alerts::try_hunt(api, &query.text).await?;
            let rows = answer.as_ref().ok().and_then(|a| a["results"].as_array().cloned()).unwrap_or_default();
            queries.push(QueryRecords {
                title: query.title.clone(),
                rows: rows.len() as u64,
                sample: if only.is_some() { rows.into_iter().take(SAMPLE).map(without_types).collect() } else { vec![] },
                problem: answer.err(),
            });
        }
        found.push(CaseRecords { id: case.id.into(), queries });
    }
    Ok(found)
}

/// Why a case cannot be worked on yet.
fn not_ready(case: &HuntingCase) -> &'static str {
    if case.signals.contains(&EXTERNAL_SURFACE) { r" (Defender EASM is not built yet)" } else { r" (its signals were not sent yet)" }
}

/// The command line's lines for the cases: what each is about and its queries.
pub fn lines(cases: &[HuntingCase]) -> Vec<String> {
    let mut out = Vec::new();
    for case in cases {
        out.push(format!("CASE {} | {}{}", case.id, case.name, if case.ready { "" } else { not_ready(case) }));
        out.push(case.story.clone());
        for query in &case.queries {
            out.push(format!("QUERY {}: {}", case.id, query.title));
            out.push(query.purpose.clone());
            out.push(query.text.clone());
        }
        for (at, question) in case.questions.iter().enumerate() {
            out.push(format!("QUESTION {}: {}", at + 1, question.ask));
            out.push(format!("ANSWER {}: {}", at + 1, question.answer));
        }
        out.push(format!("NEXT {}", case.next));
        out.push(String::new());
    }
    out
}

/// The command line's lines for what Defender holds.
pub fn record_lines(records: &[CaseRecords]) -> Vec<String> {
    let mut out = Vec::new();
    for case in records {
        for query in &case.queries {
            out.push(match &query.problem {
                Some(problem) => format!("RECORDS {} ? | {}: {problem}", case.id, query.title),
                None => format!("RECORDS {} {} | {}", case.id, query.rows, query.title),
            });
            out.extend(query.sample.iter().map(|row| format!("ROW {row}")));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{FakeApi, Method};
    use serde_json::json;

    fn lab() -> Lab {
        Lab {
            since: Some("2026-12-27T02:10:00Z".into()),
            vm: Some("me7-1227-1054".into()),
            domain_controller: "me7dc-1227-1054".into(),
            member_server: "me7ws-1227-1054".into(),
            honeytoken: "me7lab-honeytoken".into(),
            sent: vec![ENDPOINT.into(), CLOUD.into(), PHISH.into()],
            domain_signals: true,
            external: Some(External { built: true, names: vec!["juice.contoso.com".into(), "20.1.2.3".into()] }),
        }
    }

    /// The columns the queries use, by table, as Microsoft Learn lists them (December 2026).
    const SCHEMA: &[(&str, &[&str])] = &[
        ("AlertInfo", &["Timestamp", "AlertId", "Title", "Category", "Severity", "ServiceSource", "DetectionSource", "AttackTechniques"]),
        ("AlertEvidence", &["Timestamp", "AlertId", "DeviceName", "AccountName"]),
        ("DeviceProcessEvents", &["Timestamp", "DeviceName", "FileName", "ProcessCommandLine", "AccountName", "InitiatingProcessFileName", "InitiatingProcessParentFileName"]),
        ("EmailEvents", &["Timestamp", "NetworkMessageId", "SenderFromAddress", "RecipientEmailAddress", "Subject", "DeliveryAction", "DeliveryLocation"]),
        ("EmailUrlInfo", &["Timestamp", "NetworkMessageId", "Url"]),
        ("UrlClickEvents", &["Timestamp", "NetworkMessageId", "AccountUpn", "Url", "ActionType", "IsClickedThrough", "Workload"]),
        ("IdentityQueryEvents", &["Timestamp", "DeviceName", "AccountName", "ActionType", "QueryType", "QueryTarget", "Query", "Protocol", "DestinationDeviceName"]),
        ("IdentityLogonEvents", &["Timestamp", "DeviceName", "AccountName", "ActionType", "Protocol"]),
        ("ExposureGraphNodes", &["NodeId", "NodeLabel", "NodeName", "Categories", "NodeProperties"]),
        ("ExposureGraphEdges", &["SourceNodeLabel", "SourceNodeName", "EdgeLabel", "TargetNodeLabel", "TargetNodeName"]),
    ];

    #[test]
    fn every_query_sets_its_own_time_range_and_uses_microsofts_columns() {
        for case in [lab(), Lab { since: None, ..lab() }].iter().flat_map(cases) {
            for query in &case.queries {
                let text = &query.text;
                assert!(text.lines().next().unwrap().starts_with("// ") && text.matches("//").count() == 1, "one comment, on the first line: {text}");
                let tables: Vec<_> = SCHEMA.iter().filter(|(table, _)| text.contains(table)).collect();
                assert!(!tables.is_empty(), "{text}");
                let ranges = text.matches("Timestamp > ago(30d)").count() + text.matches("Timestamp > datetime(2026-12-27T02:10:00Z)").count();
                let events = tables.iter().filter(|(_, columns)| columns.contains(&"Timestamp")).count();
                assert!(ranges >= events, "each table of events has its range: {text}");
                // Every word that looks like a column is one of a table the query reads, or one it makes itself.
                let made: Vec<&str> = text.split([' ', '\n', '(', ',']).zip(text.split([' ', '\n', '(', ',']).skip(1)).filter(|(_, next)| *next == "=").map(|(name, _)| name).collect();
                let code: String = text.lines().skip(1).collect::<Vec<_>>().join("\n");
                let unquoted: String = code.split('"').step_by(2).collect::<Vec<_>>().join(" ");
                for word in unquoted.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| w.starts_with(|c: char| c.is_ascii_uppercase())) {
                    let known = SCHEMA.iter().any(|(table, _)| *table == word) || tables.iter().any(|(_, columns)| columns.contains(&word)) || made.contains(&word);
                    assert!(known, "{word} is no column of the tables in {}: {text}", case.id);
                }
            }
        }
    }

    #[test]
    fn a_case_is_ready_once_its_own_signals_went_out() {
        let ready = |lab: &Lab| cases(lab).iter().filter(|case| case.ready).map(|case| case.id).collect::<Vec<_>>();
        assert_eq!(ready(&lab()), ["triage", "powershell", "phish", "recon", "spray", "timeline", "external"]);
        assert_eq!(ready(&Lab { domain_signals: false, ..lab() }), ["triage", "powershell", "phish", "external"]);
        let quiet = || Lab { external: None, ..lab() };
        assert_eq!(ready(&Lab { sent: vec![CLOUD.into()], domain_signals: false, ..quiet() }), ["triage"]);
        assert_eq!(ready(&Lab { sent: vec![], ..quiet() }), ["recon", "spray"]);
    }

    #[test]
    fn a_lab_without_a_vm_has_no_case_about_it() {
        let without = cases(&Lab { vm: None, external: None, ..lab() });
        assert_eq!(without.iter().map(|case| case.id).collect::<Vec<_>>(), ["triage", "phish", "recon", "spray", "timeline"]);
        let story = &without.last().unwrap().queries[0].text;
        assert!(!story.contains("DeviceProcessEvents") && story.contains("EmailEvents") && story.contains("IdentityLogonEvents"), "{story}");
    }

    #[test]
    fn the_case_about_the_internet_names_the_labs_hosts() {
        let external = |external: Option<External>| cases(&Lab { external, ..lab() }).into_iter().find(|case| case.id == "external");
        assert!(external(None).is_none(), "no case with Defender EASM off");
        let whole = external(lab().external).unwrap();
        assert_eq!(whole.queries.len(), 3);
        assert!(whole.queries[1].text.contains("NodeName has_any (\"juice.contoso.com\", \"20.1.2.3\")"), "{}", whole.queries[1].text);
        let early = external(Some(External::default())).unwrap();
        assert!(!early.ready && early.queries.len() == 1, "nothing to look up before the lab has a domain");
    }

    #[tokio::test]
    async fn the_records_count_each_querys_rows_and_show_one_cases() {
        let api = FakeApi::lenient();
        let row = json!({ "DeviceName@odata.type": "#String", "DeviceName": "me7-1227-1054" });
        for _ in 0..16 {
            api.expect(Method::Post, "security/runHuntingQuery", 200, json!({ "results": [row, row] }));
        }
        let all = records(&api, &cases(&lab()), None).await.unwrap();
        assert_eq!(all.len(), 7);
        assert!(all.iter().flat_map(|case| &case.queries).all(|query| query.rows == 2 && query.sample.is_empty() && query.problem.is_none()));
        let one = records(&api, &cases(&lab()), Some("powershell")).await.unwrap();
        assert_eq!((one.len(), one[0].queries[0].sample.len()), (1, 2));
        assert_eq!(record_lines(&one)[..2], ["RECORDS powershell 2 | See the command line and what started it".to_owned(), "ROW {\"DeviceName\":\"me7-1227-1054\"}".to_owned()]);
        assert!(records(&api, &cases(&lab()), Some("nothing")).await.unwrap_err().contains("triage, powershell, phish"));
    }

    #[tokio::test]
    async fn a_refused_query_is_told_apart_from_a_missing_permission() {
        let api = FakeApi::lenient();
        api.expect(Method::Post, "security/runHuntingQuery", 400, json!({ "error": { "code": "BadRequest", "message": "Semantic error" } }));
        let found = records(&api, &cases(&lab()), Some("recon")).await.unwrap();
        assert!(found[0].queries[0].problem.as_ref().is_some_and(|problem| problem.contains("did not answer")), "{found:?}");
        let api = FakeApi::lenient();
        api.expect(Method::Post, "security/runHuntingQuery", 403, json!({ "error": { "code": "Forbidden", "message": "" } }));
        assert!(records(&api, &cases(&lab()), None).await.unwrap_err().contains("ThreatHunting.Read.All"));
    }
}
