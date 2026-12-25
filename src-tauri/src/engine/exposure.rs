//! The Web app attack and defense page (1.0.50):
//! what Defender EASM found of the lab, whether Perception may test each
//! host, its last Perception run, and the WAF in front of it. From there the
//! person starts Perception's Run web pen test or Protect web app on a host.
//!
//! Protect web app is started through Microsoft Graph
//! (security/agenticSecurity/sessions), the same API the app reads
//! Perception's sessions with; it needs Perception.Manage.All. Run web pen
//! test is started through Perception's MCP server (perception_mcp.rs),
//! because a session Graph makes for it never runs.

use super::easm::{self, Discovery};
use super::juice::{self, DnsRecord, RecordStatus};
use super::juice_waf;
use super::mcp::text;
use super::perception_mcp;
use super::targets;
use super::LabContext;
use crate::api::{Api, ApiError, Method, GRAPH};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Mutex;
use std::time::Duration;
use tokio::time::{timeout, timeout_at};

/// Perception's playbooks the panel starts, by their unique names.
pub const PEN_TEST: &str = "red-web-pentest";
pub const PROTECT: &str = "find-fix-web-app-security-risks";
const SESSIONS: &str = "beta/security/agenticSecurity/sessions";
/// The newest sessions read for the hosts' last runs.
const RECENT: usize = 15;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExposureView {
    /// The workspace exists (Hydrate made it).
    pub workspace: bool,
    pub discovery: Option<Discovery>,
    /// A problem reading EASM, said in plain words.
    pub easm_problem: Option<String>,
    pub hosts: Vec<HostRow>,
    /// Perception's sessions could not be read (no consent, not set up).
    pub perception_problem: Option<String>,
    /// The Azure portal page of the workspace.
    pub portal_url: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostRow {
    pub host: String,
    /// juice, juice-waf, dvwa, webgoat or found (by EASM only).
    pub origin: String,
    /// EASM confirmed it.
    pub seen: bool,
    /// verified: the _msft-verify TXT record holds Perception's token;
    /// missing: no token yet, or the record is not there; unchecked: DNS
    /// could not be asked, or a host EASM found (Perception checks it).
    pub owner: String,
    /// The TXT record to add, for Show TXT record.
    #[serde(skip_deserializing)]
    pub record: Option<DnsRecord>,
    pub last_run: Option<RunRow>,
    /// The WAF policy in front of it, in plain words; none without a WAF.
    pub waf: Option<String>,
    /// DVWA or WebGoat, stopped by you: it answers nobody.
    #[serde(default)]
    pub stopped: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunRow {
    pub id: String,
    pub name: String,
    /// notStarted, running, succeeded or failed.
    pub status: String,
    pub status_detail: String,
    pub created: String,
    pub modified: String,
    /// Done, but with no output at all: Perception ended it without testing
    /// (its page in the Defender portal says why).
    #[serde(default)]
    pub no_report: bool,
    /// Perception works on the host with it, so no other run starts there.
    #[serde(default)]
    pub holds: bool,
}

/// A run ends within hours. One that Perception still calls running a day
/// after its start was left behind, and must not keep its host for ever.
const A_DAY: chrono::TimeDelta = chrono::TimeDelta::hours(24);

impl RunRow {
    /// Queued or at work.
    pub fn running(&self) -> bool {
        ["running", "notStarted"].contains(&self.status.as_str())
    }

    /// Started within a day; also when it does not say when it started.
    pub(super) fn recent(&self) -> bool {
        chrono::DateTime::parse_from_rfc3339(&self.created).map_or(true, |at| chrono::Utc::now().signed_duration_since(at) < A_DAY)
    }
}

pub(super) fn session_row(session: &Value) -> RunRow {
    // Graph and Perception's MCP server name the times differently.
    let time = |graph: &str, mcp: &str| Some(text(session, graph)).filter(|t| !t.is_empty()).unwrap_or_else(|| text(session, mcp));
    let mut row = RunRow {
        no_report: false,
        holds: false,
        id: text(session, "/id"),
        name: text(session, "/displayName"),
        status: text(session, "/status"),
        status_detail: text(session, "/statusDetail"),
        created: time("/createdDateTime", "/createdAt"),
        modified: time("/lastModifiedDateTime", "/updatedAt"),
    };
    row.holds = row.running() && row.recent();
    row
}

/// Reads the session by its agents' runs. The session's own time can stop an
/// hour before its last agent ends, so a session is done once no agent
/// works any more, at the time the last one ended.
pub(super) fn by_agent_runs(row: &mut RunRow, runs: &[Value]) {
    let working: Vec<&Value> = runs.iter().filter(|r| ["running", "notStarted"].contains(&text(r, "/status").as_str())).collect();
    if row.status == "succeeded" && !working.is_empty() {
        row.status = "running".into();
        row.status_detail = "inProgress".into();
    }
    row.holds = row.running() && row.recent();
    if row.running() && working.iter().any(|r| text(r, "/statusDetail") == "pendingInput") {
        row.status_detail = "waitingForInput".into();
    }
    if row.status == "succeeded" {
        let moment = |at: &str| chrono::DateTime::parse_from_rfc3339(at).ok();
        for ended in runs.iter().flat_map(|r| [text(r, "/completedDateTime"), text(r, "/completedAt")]) {
            if moment(&ended).is_some_and(|e| moment(&row.modified).is_none_or(|m| e > m)) {
                row.modified = ended;
            }
        }
    }
}

/// The record that proves to Perception you own a host: _msft-verify.<host>
/// holding the token Perception showed under Approved targets.
fn owner_record(options: &super::LabOptions, host: &str) -> DnsRecord {
    let token = if Some(host) == juice::host_name(options).as_deref() {
        options.juice_token.trim()
    } else if Some(host) == juice_waf::host_name(options).as_deref() {
        options.juice_waf_token.trim()
    } else if let Some((target, _)) = targets::hosts(options).into_iter().find(|(_, h)| h == host) {
        target.token(options)
    } else {
        ""
    };
    let domain = options.juice_domain.trim().trim_end_matches('.').to_ascii_lowercase();
    let label = host.strip_suffix(&format!(".{domain}")).unwrap_or(host);
    let mut record = DnsRecord {
        kind: "TXT",
        name: format!("_msft-verify.{label}"),
        fqdn: format!("_msft-verify.{host}"),
        value: token.to_owned(),
        required: true,
        status: RecordStatus::Waiting,
        seen: Vec::new(),
        note: String::new(),
    };
    record.note = juice::note(&record);
    record
}

fn owner_state(record: &DnsRecord) -> &'static str {
    // No token pasted: the app cannot check the record, so Perception does
    // when the run starts (it refuses a host it has not verified).
    if record.value.is_empty() {
        return "unchecked";
    }
    match record.status {
        RecordStatus::Found if !record.value.is_empty() => "verified",
        RecordStatus::Unchecked => "unchecked",
        _ => "missing",
    }
}

/// The lab's hosts, then those EASM found under them.
fn host_list(options: &super::LabOptions, discovery: Option<&Discovery>) -> Vec<(String, &'static str)> {
    let mut hosts: Vec<(String, &'static str)> = Vec::new();
    if let Some(host) = juice::host_name(options) {
        hosts.push((host, "juice"));
    }
    if options.juice_waf {
        if let Some(host) = juice_waf::host_name(options) {
            hosts.push((host, "juice-waf"));
        }
    }
    hosts.extend(targets::hosts(options).into_iter().map(|(target, host)| (host, target.id)));
    // The name EASM starts from is only a name: no web app answers at it.
    let zone = targets::zone_name(options).filter(|_| targets::chosen(options));
    for found in discovery.map(|d| d.hosts.as_slice()).unwrap_or_default().iter().filter(|h| Some(&h.name) != zone.as_ref()) {
        if !hosts.iter().any(|(h, _)| *h == found.name) {
            hosts.push((found.name.clone(), "found"));
        }
    }
    hosts
}

/// How long the panel waits for one Microsoft service before it shows the
/// rest without it. A read is several requests, each with its own retries.
const PATIENCE: Duration = Duration::from_secs(25);
/// How long it waits for a session's own details; the session's state shows
/// without them.
const DETAILS: Duration = Duration::from_secs(10);
const NO_ANSWER: &str = "Microsoft did not answer in time. Choose Read again.";

/// The host a session was started on, with the session; none for a session
/// that tests no host.
async fn target(api: &dyn Api, session: Value) -> Result<Option<(String, RunRow)>, ApiError> {
    let Some(inputs) = api.get_opt(&format!("{GRAPH}/{SESSIONS}/{}/inputs", text(&session, "/id"))).await? else { return Ok(None) };
    let host = inputs.get("value").and_then(Value::as_array).into_iter().flatten().find(|i| text(i, "/kind") == "target").map(|i| text(i, "/value"));
    Ok(host.map(|h| (h.trim().trim_end_matches('/').trim_start_matches("https://").to_ascii_lowercase(), session_row(&session))))
}

/// Perception's newest session of each host.
#[derive(Default)]
struct Sessions {
    found: Vec<(String, RunRow)>,
    /// A session, or what its agents left, could not be read: a run may be
    /// missing here, or still be working.
    incomplete: bool,
}

/// Perception's recent sessions, newest first.
async fn recent_sessions(api: &dyn Api) -> Result<Vec<Value>, ApiError> {
    let page = api.get(&format!("{GRAPH}/{SESSIONS}?$top={RECENT}")).await?;
    let mut sessions: Vec<Value> = page.get("value").and_then(Value::as_array).cloned().ok_or_else(|| ApiError::Failed("Perception's answer held no list of sessions.".into()))?;
    sessions.sort_by_key(|s| std::cmp::Reverse(text(s, "/createdDateTime")));
    sessions.truncate(RECENT);
    Ok(sessions)
}

/// The newest of `sessions` for each host. Waits PATIENCE at most: what it
/// read until then still shows.
async fn last_sessions(api: &dyn Api, sessions: Vec<Value>, hosts: &[String]) -> Sessions {
    let until = tokio::time::Instant::now() + PATIENCE;
    // A few at a time, newest first, until every host has its session.
    let reads: Vec<_> = sessions.into_iter().map(|session| target(api, session)).collect();
    let mut read = futures_util::stream::iter(reads).buffered(4);
    let mut last = Sessions::default();
    while last.found.len() < hosts.len() {
        let Ok(next) = timeout_at(until, read.next()).await else {
            last.incomplete = true;
            break;
        };
        let Some(next) = next else { break };
        match next {
            Ok(Some((host, row))) if hosts.contains(&host) && !last.found.iter().any(|(h, _)| *h == host) => last.found.push((host, row)),
            Ok(_) => {}
            Err(_) => last.incomplete = true,
        }
    }
    last
}

/// The session as its agents left it, and whether it left a report. False
/// when an answer is missing: the session's own state still shows.
async fn details(api: &dyn Api, host: String, mut row: RunRow) -> ((String, RunRow), bool) {
    let url = |part: &str| format!("{GRAPH}/{SESSIONS}/{}/{part}", row.id);
    let (agents, outputs) = (url("agentRuns"), url("outputs"));
    let mut complete = true;
    if row.running() || row.status == "succeeded" {
        match timeout(DETAILS, api.list(&agents)).await {
            Ok(Ok(runs)) => by_agent_runs(&mut row, &runs),
            // A running session runs, whatever its agents say.
            _ => complete = row.running(),
        }
    }
    if row.status == "succeeded" {
        // A finished run leaves its report as outputs; none means it did not test.
        match timeout(DETAILS, api.get(&outputs)).await {
            Ok(Ok(outputs)) => row.no_report = outputs.get("value").and_then(Value::as_array).is_some_and(|v| v.is_empty()),
            _ => complete = false,
        }
    }
    ((host, row), complete)
}

/// The WAF policy in plain words; none when the lab has not made it.
async fn waf_summary(api: &dyn Api, lab: &LabContext) -> Option<String> {
    let policy = async {
        let door = juice_waf::FrontDoor::of(api, lab).await?;
        api.get_opt(&door.policy_url()).await.map_err(|e| e.to_string())
    };
    match timeout(PATIENCE, policy).await {
        Ok(Ok(policy)) => policy.map(|policy| juice_waf::policy_summary(&policy)),
        _ => Some("Could not be read".into()),
    }
}

/// Everything the panel shows. Reads only.
pub async fn view(api: &dyn Api, lab: &LabContext, endpoint: Option<String>) -> ExposureView {
    let mut view = ExposureView { portal_url: easm::portal_url(lab), ..Default::default() };
    // None of these needs the answer of another, so all are read at once:
    // Perception alone can take 15 seconds to list its sessions.
    let easm = async {
        match easm::lab_endpoint(api, lab, endpoint).await? {
            Some(endpoint) => Ok::<_, String>((true, Some(easm::discovery(api, lab, &endpoint).await))),
            None => Ok((false, None)),
        }
    };
    let waf = async { if lab.options.juice_waf { waf_summary(api, lab).await } else { None } };
    let (easm, waf, built, sessions) = tokio::join!(timeout(PATIENCE, easm), waf, targets::built(api, lab), timeout(PATIENCE, recent_sessions(api)));
    let unread = |e: &str| Some(format!("Defender EASM could not be read: {e}"));
    match easm {
        Ok(Ok((made, discovery))) => {
            view.workspace = made;
            match discovery {
                Some(Ok(discovery)) => view.discovery = Some(discovery),
                Some(Err(e)) => view.easm_problem = unread(&e),
                None => {}
            }
        }
        Ok(Err(e)) => view.easm_problem = unread(&e),
        // Whether the workspace is made is not known: do not ask to make it.
        Err(_) => (view.workspace, view.easm_problem) = (true, unread(NO_ANSWER)),
    }
    let mut hosts = host_list(&lab.options, view.discovery.as_ref());
    // One you turned off in Lab options still runs until it is removed.
    for app in &built {
        match hosts.iter_mut().find(|(host, _)| *host == app.host) {
            Some((_, origin)) => *origin = app.id,
            None => hosts.push((app.host.clone(), app.id)),
        }
    }
    let mut records: Vec<DnsRecord> = hosts.iter().map(|(h, _)| owner_record(&lab.options, h)).collect();
    // Only a record with a token is worth asking public DNS about.
    let mut asked: Vec<DnsRecord> = records.iter().filter(|r| !r.value.is_empty()).cloned().collect();
    let names: Vec<String> = hosts.iter().map(|(h, _)| h.clone()).collect();
    let last = async {
        match sessions {
            Ok(Ok(sessions)) => Ok(last_sessions(api, sessions, &names).await),
            Ok(Err(e)) => Err(e.to_string()),
            Err(_) => Err(NO_ANSWER.to_owned()),
        }
    };
    let (_, last) = tokio::join!(juice::look_up(&mut asked), last);
    for record in records.iter_mut() {
        if let Some(seen) = asked.iter().find(|a| a.fqdn == record.fqdn) {
            *record = seen.clone();
        }
    }
    let unread = |e: &str| Some(format!("Perception's sessions could not be read: {e}"));
    let runs = match last {
        Ok(last) => {
            let reads: Vec<_> = last.found.into_iter().map(|(host, row)| details(api, host, row)).collect();
            let (runs, complete): (Vec<_>, Vec<bool>) = futures_util::future::join_all(reads).await.into_iter().unzip();
            if last.incomplete || complete.contains(&false) {
                view.perception_problem = Some("Perception did not answer every question, so a run may be missing here, or not show as it is now. Choose Read again.".into());
            }
            runs
        }
        Err(e) => {
            view.perception_problem = unread(&e);
            Vec::new()
        }
    };
    let seen: Vec<String> = view.discovery.as_ref().map(|d| d.hosts.iter().map(|h| h.name.clone()).collect()).unwrap_or_default();
    view.hosts = hosts
        .into_iter()
        .zip(records)
        .map(|((host, origin), record)| HostRow {
            seen: seen.contains(&host),
            stopped: built.iter().any(|app| app.stopped && app.host == host),
            // The app knows Perception's token for the lab's own hosts only;
            // for a host EASM found, Perception checks the record itself.
            owner: if origin == "found" { "unchecked".to_owned() } else { owner_state(&record).to_owned() },
            last_run: runs.iter().find(|(h, _)| *h == host).map(|(_, r)| r.clone()),
            waf: (origin == "juice-waf").then(|| waf.clone()).flatten(),
            record: Some(record),
            origin: origin.to_owned(),
            host,
        })
        .collect();
    view
}

/// DVWA and WebGoat alone, for a lab without Defender EASM: which of them
/// run, and which you stopped.
pub async fn targets_only(api: &dyn Api, lab: &LabContext) -> Vec<HostRow> {
    let built = targets::built(api, lab).await;
    built.into_iter().map(|app| HostRow { host: app.host, origin: app.id.to_owned(), stopped: app.stopped, owner: "unchecked".into(), ..Default::default() }).collect()
}

/// Perception's playbook id for its unique name.
async fn playbook_id(api: &dyn Api, unique: &str) -> Result<String, String> {
    let page = api.get(&format!("{GRAPH}/beta/security/agenticSecurity/playbookDefinitions")).await?;
    page.get("value")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|p| text(p, "/uniqueName") == unique)
        .map(|p| text(p, "/id"))
        .filter(|id| !id.is_empty())
        .ok_or_else(|| format!("Perception does not offer the playbook {} in this tenant. Check Perception > Playbooks in the Defender portal.", playbook_title(unique)))
}

pub fn playbook_title(unique: &str) -> &'static str {
    if unique == PROTECT { "Protect web app" } else { "Run web pen test" }
}

/// Which hosts Perception may be started on from the panel: the lab's own
/// (also DVWA and WebGoat when turned off in Lab options but still there),
/// and those EASM found under them.
pub fn allowed_host(lab: &LabContext, discovery: Option<&Discovery>, host: &str) -> bool {
    host_list(&lab.options, discovery).iter().any(|(h, _)| h == host) || targets::is_host(&lab.options, host)
}

/// What the session is given: Protect web app takes the target only.
pub fn inputs(host: &str) -> Value {
    json!([{ "kind": "target", "value": host }])
}

/// What to say when Perception's answer to a start was lost: each run is
/// billed, so the app never says to just start it again.
pub(super) const MAYBE_STARTED: &str = "Perception's answer to the start was lost, so the run may be under way. Check Perception > Sessions in the Defender portal before you start it again: Perception bills each run.";

/// Whether the request may have started a run although it failed: it was
/// sent, and no clear refusal came back.
pub(super) fn may_have_started(error: &ApiError) -> bool {
    let refused = error.definitely_refused() || matches!(error.status(), Some(409 | 429));
    let said = error.to_string();
    !refused && !said.starts_with(r"Perception answered: ") && !said.contains(r"(could not connect)")
}

/// The labs and hosts a start is being made on right now. A start takes up to a
/// minute, and each run is billed: a second press, another page or the
/// command line must not send a second one meanwhile.
static STARTING: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

struct Starting((String, String));

impl Starting {
    fn on(lab: &LabContext, host: &str) -> Result<Self, String> {
        let one = (lab.lab_id.clone(), host.to_owned());
        let mut starting = STARTING.lock().unwrap_or_else(|e| e.into_inner());
        if starting.contains(&one) {
            return Err(format!("The app is already starting a Perception run on {host}. Wait until it answers."));
        }
        starting.push(one.clone());
        Ok(Starting(one))
    }
}

impl Drop for Starting {
    fn drop(&mut self) {
        STARTING.lock().unwrap_or_else(|e| e.into_inner()).retain(|one| *one != self.0);
    }
}

/// The run Perception works on the host with, of those started within a day.
async fn run_that_holds(api: &dyn Api, host: &str) -> Result<Option<RunRow>, ApiError> {
    // A failed run has ended: which host it had does not matter.
    let may_hold = |session: &Value| {
        let row = session_row(session);
        row.recent() && row.status != "failed"
    };
    let sessions: Vec<Value> = recent_sessions(api).await?.into_iter().filter(may_hold).collect();
    let reads: Vec<_> = sessions.into_iter().map(|session| target(api, session)).collect();
    let mut read = futures_util::stream::iter(reads).buffered(4);
    while let Some(next) = read.next().await {
        let Some((_, mut run)) = next?.filter(|(on, _)| on == host) else { continue };
        // A session can say it is done while one of its agents still works.
        if !run.running() {
            let agents = api.list(&format!("{GRAPH}/{SESSIONS}/{}/agentRuns", run.id)).await?;
            by_agent_runs(&mut run, &agents);
        }
        if run.holds {
            return Ok(Some(run));
        }
    }
    Ok(None)
}

/// Refuses while Perception still works on the host, or when that cannot be
/// told: each run is billed.
async fn refuse_if_running(api: &dyn Api, host: &str) -> Result<(), String> {
    let why = match timeout(PATIENCE, run_that_holds(api, host)).await {
        Ok(Ok(None)) => return Ok(()),
        Ok(Ok(Some(run))) => return Err(format!("Perception still works on {host} ({}), and each run is billed. Follow it in the Defender portal under Perception > Sessions. Start another once it has ended, or stop it there first.", run.name)),
        Ok(Err(e)) => e.to_string(),
        Err(_) => NO_ANSWER.to_owned(),
    };
    Err(format!("The app started nothing, because it could not read whether Perception already works on {host}, and each run is billed: {why}"))
}

/// Whether a button of the panel (by its --action name) starts a Perception
/// session, which Perception bills: the command line asks for --yes first,
/// here and through the window.
pub fn starts_a_session(action: &str) -> bool {
    matches!(action, "pen-test" | "protect")
}

/// Said when such an action comes without --yes.
pub fn needs_yes(action: &str) -> String {
    format!("{action} starts a Perception session, which Perception bills. Pass --yes.")
}

/// Starts Run web pen test or Protect web app (which also prepares WAF
/// rules for you to approve) on one host.
pub async fn start(api: &dyn Api, lab: &LabContext, playbook: &str, host: &str, discovery: Option<&Discovery>) -> Result<RunRow, String> {
    if ![PEN_TEST, PROTECT].contains(&playbook) {
        return Err("The playbook must be pen-test or protect.".into());
    }
    if !allowed_host(lab, discovery, host) {
        return Err(format!("{host} is not one of the lab's host names or those Defender EASM found under them."));
    }
    if playbook == PROTECT && !(lab.options.juice_waf && juice_waf::host_name(&lab.options).as_deref() == Some(host)) {
        return Err(format!("Protect web app changes Azure Front Door WAF policies only, and {host} is not behind the lab's Front Door. Choose Pen test for it."));
    }
    let record = {
        let mut one = [owner_record(&lab.options, host)];
        if !one[0].value.is_empty() {
            juice::look_up(&mut one).await;
        }
        one[0].clone()
    };
    let lab_host = host_list(&lab.options, None).iter().any(|(h, _)| h == host);
    if lab_host && owner_state(&record) == "missing" && targets::hosts(&lab.options).iter().any(|(_, h)| h == host) {
        return Err(format!("Perception tests {host} only after you prove you own it: in Perception > Approved targets, add {host} and copy its token. Paste it in Lab options, then choose Continue hydrating: the app writes the record itself."));
    }
    if lab_host && owner_state(&record) == "missing" {
        return Err(format!("Perception tests {host} only after you prove you own it: in Perception > Approved targets, add {host}, then add its {} TXT record with the token Perception shows. Paste the token in Lab options, and the app checks the record.", record.fqdn));
    }
    if targets::is_host(&lab.options, host) && targets::built(api, lab).await.iter().any(|app| app.stopped && app.host == host) {
        return Err(format!("{host} is stopped, so there is nothing to test. Start it first."));
    }
    let _starting = Starting::on(lab, host)?;
    refuse_if_running(api, host).await?;
    if playbook == PEN_TEST {
        let session = perception_mcp::start(api, PEN_TEST, playbook_title(PEN_TEST), host).await?;
        return Ok(session_row(&session));
    }
    let id = playbook_id(api, playbook).await?;
    let body = json!({
        "playbookDefinition@odata.bind": format!("{GRAPH}/beta/security/agenticSecurity/playbookDefinitions/{id}"),
        "inputs": inputs(host),
    });
    let session = api.call(Method::Post, &format!("{GRAPH}/{SESSIONS}"), Some(body)).await.map_err(|e| {
        let said = e.to_string();
        if may_have_started(&e) {
            MAYBE_STARTED.to_owned()
        } else if said.contains("403") || said.to_ascii_lowercase().contains("forbidden") {
            format!("Perception refused to start {}: {said} The lab app needs Perception.Manage.All: choose Set up this tenant again on Connect, then Sign in again there.", playbook_title(playbook))
        } else {
            format!("Perception did not start {}: {said}", playbook_title(playbook))
        }
    })?;
    Ok(session_row(&session))
}

/// One session's status now. Reads only.
pub async fn session(api: &dyn Api, id: &str) -> Result<RunRow, String> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err("That is not a Perception session id.".into());
    }
    let mut row = session_row(&api.get(&format!("{GRAPH}/{SESSIONS}/{id}")).await?);
    // Without them a session can look done while an agent still works.
    by_agent_runs(&mut row, &api.list(&format!("{GRAPH}/{SESSIONS}/{id}/agentRuns")).await?);
    Ok(row)
}

/// The lines the command line prints for the panel.
pub fn lines(view: &ExposureView) -> Vec<String> {
    let mut out = Vec::new();
    if !view.workspace {
        out.push("EASM NOT SET UP: turn on Defender EASM in Lab options (needs Juice Shop with your domain), then hydrate.".to_owned());
    }
    if let Some(problem) = &view.easm_problem {
        out.push(format!("EASM PROBLEM {problem}"));
    }
    if let Some(d) = &view.discovery {
        let state = if d.state.is_empty() { "not run yet" } else { d.state.as_str() };
        out.push(format!("DISCOVERY {state} (submitted {}, completed {})", or_dash(&d.submitted), or_dash(&d.completed)));
        if let Some(n) = d.billable {
            out.push(format!("BILLED BY EASM {n} assets (US$0.011 each a day after the 30-day trial)"));
        }
        for asset in &d.outside {
            out.push(format!("NOT THE LAB'S {} {} (billed until set aside: exposure --set-aside)", asset.kind, asset.name));
        }
    }
    for row in &view.hosts {
        let run = row.last_run.as_ref().map(|r| if r.no_report {
            format!("{} finished with no report: open it in the Defender portal to see why", r.name)
        } else {
            format!("{} {} ({})", r.name, r.status, or_dash(&r.status_detail))
        }).unwrap_or_else(|| "no Perception run yet".into());
        out.push(format!(
            "HOST {} [{}]{} easm:{} owner:{} last run: {}{}",
            row.host,
            row.origin,
            if row.stopped { " stopped" } else { "" },
            if row.seen { "seen" } else { "not yet" },
            row.owner,
            run,
            row.waf.as_ref().map(|w| format!(" WAF: {w}")).unwrap_or_default()
        ));
    }
    if let Some(problem) = &view.perception_problem {
        out.push(format!("PERCEPTION PROBLEM {problem}"));
    }
    out
}

fn or_dash(value: &str) -> &str {
    if value.is_empty() { "-" } else { value }
}
