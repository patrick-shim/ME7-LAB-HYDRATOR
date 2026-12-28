//! The Web app attack and defense page (1.0.50):
//! what Defender EASM found of the lab, whether Perception may test each
//! host, its last Perception run, and the WAF in front of it. From there the
//! person starts Perception's Run web pen test or Protect web app on a host.
//!
//! Both are started through Perception's MCP server (perception_mcp.rs). In a
//! session made through Microsoft Graph the pen test agent ends within
//! seconds without testing (seen December 2026), so Graph
//! (security/agenticSecurity/sessions) only reads them here.

use super::arm::text;
use super::dns::DnsRecord;
use super::juice;
use super::easm::{self, Discovery};
use super::juice_waf;
use super::ownership::{self, Proof};
use super::perception_mcp;
use super::reach::{self, App, Shown};
use super::targets;
use super::{LabContext, OrNoted};
use crate::api::{Api, ApiError, GRAPH};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Mutex;
use std::time::Duration;
use tokio::time::{timeout, timeout_at};

/// Perception's playbooks the panel starts, by their unique names.
pub const PEN_TEST: &str = "red-web-pentest";
pub const PROTECT: &str = "find-fix-web-app-security-risks";
const SESSIONS: &str = "/beta/security/agenticSecurity/sessions";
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
    /// When it did.
    #[serde(default)]
    pub first_seen: String,
    /// The name given to EASM that leads to it: its own, or one it is under;
    /// empty while EASM has neither.
    #[serde(default)]
    pub seed: String,
    /// The _msft-verify TXT record (ownership::Proof). verified: it holds
    /// the token you gave the app; present: it is there, with a token the
    /// app does not know; missing: it is not there, or holds another value;
    /// unchecked: the app could not tell.
    pub owner: String,
    /// That record.
    #[serde(skip_deserializing)]
    pub record: Option<DnsRecord>,
    pub last_run: Option<RunRow>,
    /// The WAF policy in front of it, in plain words; none without a WAF.
    pub waf: Option<String>,
    /// Protect web app ended here, and that policy still is as the lab made
    /// it: Perception calls a run succeeded also when it changed nothing.
    #[serde(default)]
    pub waf_unchanged: bool,
    /// DVWA or WebGoat, stopped by you: it answers nobody.
    #[serde(default)]
    pub stopped: bool,
    /// Whether it opens, on the internet and on this computer; none for one
    /// that is stopped or that only EASM knows.
    #[serde(default)]
    pub opens: Option<Shown>,
}

/// Whether the lab's own hosts open, all looked at at once.
async fn see_what_opens(lab: &LabContext, rows: &mut [HostRow]) {
    let zone = targets::zone_name(&lab.options).unwrap_or_default();
    let looks: Vec<_> = rows.iter().map(|row| {
        let (host, stopped, zone) = (row.host.clone(), row.stopped, &zone);
        let app = match row.origin.as_str() {
            "juice" | "juice-waf" => Some((App::JuiceShop, host.clone())),
            id => targets::Target::all().into_iter().find(|t| t.id == id).map(|t| (App::Target(t), zone.clone())),
        };
        async move {
            let (app, forward) = app.filter(|_| !stopped)?;
            Some(reach::shown(reach::of(app, &host, 8).await, &forward))
        }
    }).collect();
    let seen = futures_util::future::join_all(looks).await;
    for (row, seen) in rows.iter_mut().zip(seen) {
        row.opens = seen;
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunRow {
    /// A run of Protect web app.
    #[serde(skip)]
    pub protects: bool,
    pub id: String,
    pub name: String,
    /// notStarted, running, succeeded or failed.
    pub status: String,
    pub status_detail: String,
    pub created: String,
    pub modified: String,
    /// Done, but with no test report: Perception ended it without testing
    /// (its page in the Defender portal says why).
    #[serde(default)]
    pub no_report: bool,
    /// Perception works on the host with it, so no other run starts there.
    #[serde(default)]
    pub holds: bool,
    /// No agent of it ever did anything, although Perception can call it
    /// running for hours: so it was with hosts Perception refused.
    #[serde(default)]
    pub no_work: bool,
}

/// An agent at work changes its run within a second or two. This long without
/// any change since the start, it is not coming.
const NO_SIGN: chrono::TimeDelta = chrono::TimeDelta::minutes(5);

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
        no_work: false,
        // Perception names a session after the playbook and its target.
        protects: super::playbooks::of_playbook(session, PROTECT, playbook_title(PROTECT)),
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
    // Perception leaves an agent's run as it was made when the agent never begins.
    let untouched = |r: &Value| {
        let of = |graph: &str, mcp: &str| Some(text(r, graph)).filter(|t| !t.is_empty()).unwrap_or_else(|| text(r, mcp));
        let (made, changed) = (of("/createdDateTime", "/createdAt"), of("/lastModifiedDateTime", "/updatedAt"));
        !made.is_empty() && made == changed && text(r, "/status") != "succeeded"
    };
    let long_enough = !row.running() || chrono::DateTime::parse_from_rfc3339(&row.created).is_ok_and(|at| chrono::Utc::now().signed_duration_since(at) > NO_SIGN);
    row.no_work = row.status != "succeeded" && long_enough && !runs.is_empty() && runs.iter().all(untouched);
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

/// Where the host's proof of ownership stands. One that Perception has
/// tested before is known to it, also when its record is gone since; so
/// `tested` is also said when its runs could not be read.
fn owner_id(lab: &LabContext, host: &str, record: &DnsRecord, tested: bool) -> &'static str {
    match Proof::of(record, ownership::own_zone(lab, host)) {
        // Perception knew the owner then, and keeps to it.
        Proof::Missing if tested => Proof::Unknown,
        proof => proof,
    }
    .id()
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

/// An answer that came within `limit`; none after a note in the lab's log
/// that names what is missing from the panel.
async fn answered<T>(lab_id: &str, limit: Duration, what: &str, read: impl std::future::Future<Output = Result<T, ApiError>>) -> Option<T> {
    timeout(limit, read).await.unwrap_or_else(|_| Err(no_answer(limit))).or_noted(lab_id, "", what)
}

fn no_answer(limit: Duration) -> ApiError {
    ApiError::failed(format!(r"no answer within {} seconds", limit.as_secs()))
}

/// The host a session was started on, with the session; none for a session
/// that tests no host.
async fn target(api: &dyn Api, session: Value) -> Result<Option<(String, RunRow)>, ApiError> {
    let inputs = match api.list(&format!("{GRAPH}{SESSIONS}/{}/inputs", text(&session, "/id"))).await {
        Err(ApiError::NotFound(_)) => return Ok(None),
        inputs => inputs?,
    };
    let host = inputs.iter().find(|i| text(i, "/kind") == "target").map(|i| text(i, "/value"));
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

/// Perception's recent sessions, newest first. A page can hold fewer than
/// asked for while more follow.
async fn recent_sessions(api: &dyn Api) -> Result<Vec<Value>, ApiError> {
    let mut sessions = api.list_until(&format!("{GRAPH}{SESSIONS}?$top={RECENT}"), RECENT).await?;
    sessions.sort_by_key(|s| std::cmp::Reverse(text(s, "/createdDateTime")));
    sessions.truncate(RECENT);
    Ok(sessions)
}

/// The newest of `sessions` for each host. Waits PATIENCE at most: what it
/// read until then still shows.
async fn last_sessions(api: &dyn Api, lab_id: &str, sessions: Vec<Value>, hosts: &[String]) -> Sessions {
    let until = tokio::time::Instant::now() + PATIENCE;
    // A few at a time, newest first, until every host has its session.
    let reads: Vec<_> = sessions.into_iter().map(|session| target(api, session)).collect();
    let mut read = futures_util::stream::iter(reads).buffered(4);
    let mut last = Sessions::default();
    while last.found.len() < hosts.len() {
        let Some(next) = timeout_at(until, read.next()).await.map_err(|_| no_answer(PATIENCE)).or_noted(lab_id, "", r"which host each Perception session tested; an older run may be missing") else {
            last.incomplete = true;
            break;
        };
        let Some(next) = next else { break };
        match next.or_noted(lab_id, "", r"what one Perception session tested; the run may be missing") {
            Some(Some((host, row))) if hosts.contains(&host) && !last.found.iter().any(|(h, _)| *h == host) => last.found.push((host, row)),
            Some(_) => {}
            None => last.incomplete = true,
        }
    }
    last
}

/// Whether a web playbook's finished session holds no test report.
/// Perception can call a run done whose test never began, and leaves only its
/// own short summary of it then.
pub(super) async fn without_report(api: &dyn Api, id: &str) -> Result<bool, ApiError> {
    let outputs = api.list(&format!("{GRAPH}{SESSIONS}/{id}/outputs")).await?;
    Ok(outputs.iter().all(|one| text(one, "/kind") == "summary"))
}

/// The session as its agents left it, and whether it left a report. False
/// when an answer is missing: the session's own state still shows.
async fn details(api: &dyn Api, lab_id: &str, host: String, mut row: RunRow) -> ((String, RunRow), bool) {
    let agents = format!("{GRAPH}{SESSIONS}/{}/agentRuns", row.id);
    let mut complete = true;
    if !row.status.is_empty() {
        match answered(lab_id, DETAILS, r"the agents of a Perception session; the session's own state is shown", api.list(&agents)).await {
            Some(runs) => by_agent_runs(&mut row, &runs),
            // A running session runs, whatever its agents say.
            None => complete = row.running(),
        }
    }
    if row.status == "succeeded" {
        match answered(lab_id, DETAILS, r"what a Perception session left; the session's own state is shown", without_report(api, &row.id)).await {
            Some(none) => row.no_report = none,
            None => complete = false,
        }
    }
    ((host, row), complete)
}

/// The WAF policy in plain words, and whether it still is as the lab made
/// it; none when the lab has not made it.
async fn waf_summary(api: &dyn Api, lab: &LabContext) -> Option<(String, bool)> {
    let policy = async {
        let door = juice_waf::FrontDoor::of(api, lab).await?;
        api.get_opt(&door.policy_url()).await.map_err(|e| e.to_string())
    };
    match timeout(PATIENCE, policy).await {
        Ok(Ok(policy)) => policy.map(|policy| (juice_waf::policy_summary(&policy), juice_waf::as_made(&policy))),
        _ => Some(("Could not be read".into(), false)),
    }
}

/// A Protect web app run that did its work to the end.
fn protected(run: &RunRow) -> bool {
    run.protects && run.status == "succeeded" && !run.no_report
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
    let names: Vec<String> = hosts.iter().map(|(h, _)| h.clone()).collect();
    let last = async {
        match sessions {
            Ok(Ok(sessions)) => Ok(last_sessions(api, &lab.lab_id, sessions, &names).await),
            Ok(Err(e)) => Err(e.to_string()),
            Err(_) => Err(NO_ANSWER.to_owned()),
        }
    };
    let (records, last) = tokio::join!(ownership::records(&lab.options, &names), last);
    let unread = |e: &str| Some(format!("Perception's sessions could not be read: {e}"));
    let runs = match last {
        Ok(last) => {
            let reads: Vec<_> = last.found.into_iter().map(|(host, row)| details(api, &lab.lab_id, host, row)).collect();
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
    view.hosts = hosts
        .into_iter()
        .zip(records)
        .map(|((host, origin), record)| {
            let policy = waf.as_ref().filter(|_| origin == "juice-waf");
            let last_run = runs.iter().find(|(h, _)| *h == host).map(|(_, r)| r.clone());
            let found = view.discovery.as_ref().and_then(|d| d.hosts.iter().find(|h| h.name == host));
            HostRow {
                seen: found.is_some(),
                first_seen: found.map(|h| h.first_seen.clone()).unwrap_or_default(),
                seed: view.discovery.as_ref().and_then(|d| d.leads_to(&host)).unwrap_or_default(),
                stopped: built.iter().any(|app| app.stopped && app.host == host),
                owner: owner_id(lab, &host, &record, last_run.as_ref().is_some_and(|r| !r.no_work) || view.perception_problem.is_some()).to_owned(),
                waf: policy.map(|(summary, _)| summary.clone()),
                waf_unchanged: policy.is_some_and(|(_, as_made)| *as_made) && last_run.as_ref().is_some_and(protected),
                last_run,
                record: Some(record),
                origin: origin.to_owned(),
                host,
                opens: None,
            }
        })
        .collect();
    see_what_opens(lab, &mut view.hosts).await;
    view
}

/// DVWA and WebGoat alone, for a lab without Defender EASM: which of them
/// run, and which you stopped.
pub async fn targets_only(api: &dyn Api, lab: &LabContext) -> Vec<HostRow> {
    let built = targets::built(api, lab).await;
    let mut rows: Vec<HostRow> = built.into_iter().map(|app| HostRow { host: app.host, origin: app.id.to_owned(), stopped: app.stopped, owner: "unchecked".into(), ..Default::default() }).collect();
    see_what_opens(lab, &mut rows).await;
    rows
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
            let agents = api.list(&format!("{GRAPH}{SESSIONS}/{}/agentRuns", run.id)).await?;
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
    if targets::is_host(&lab.options, host) && targets::built(api, lab).await.iter().any(|app| app.stopped && app.host == host) {
        return Err(format!("{host} is stopped, so there is nothing to test. Start it first."));
    }
    let _starting = Starting::on(lab, host)?;
    refuse_if_running(api, host).await?;
    let session = perception_mcp::start(api, playbook, playbook_title(playbook), host);
    match session.await {
        Ok(session) => Ok(session_row(&session)),
        Err(said) => Err(refused(api, host, &said).await),
    }
}

/// Why Perception did not start a test, and what to do. It can refuse a start
/// and still leave a session that says it runs and does nothing (seen
/// 2026-12-28), which keeps the host from the next test.
async fn refused(api: &dyn Api, host: &str, said: &str) -> String {
    let for_owner = ownership::refused_for_owner(said);
    if !for_owner && !said.to_ascii_lowercase().contains("forbidden") {
        return said.to_owned();
    }
    match timeout(PATIENCE, run_that_holds(api, host)).await {
        Ok(Ok(Some(run))) => format!("Perception refused to test {host}, but left a run that does nothing: {} (session {}). First stop it in the Defender portal, under Perception > Sessions. Then check under Perception > Agents that the Web App Pen Test Agent is Active and that its Approved targets show {host} as Verified, and start again.", run.name, run.id),
        _ if for_owner => ownership::not_verified(host),
        _ => format!("Perception refused to test {host} ({said}). In the Defender portal, check under Perception > Agents that the Web App Pen Test Agent is Active and that its Approved targets show {host} as Verified, and start again. If it refuses again, check under Permissions that your account may start Perception's agents."),
    }
}

/// One session's status now. Reads only.
pub async fn session(api: &dyn Api, id: &str) -> Result<RunRow, String> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err("That is not a Perception session id.".into());
    }
    let mut row = session_row(&api.get(&format!("{GRAPH}{SESSIONS}/{id}")).await?);
    // Without them a session can look done while an agent still works.
    by_agent_runs(&mut row, &api.list(&format!("{GRAPH}{SESSIONS}/{id}/agentRuns")).await?);
    if row.status == "succeeded" {
        row.no_report = without_report(api, id).await?;
    }
    Ok(row)
}

/// The lines the command line prints for the panel.
pub fn lines(view: &ExposureView) -> Vec<String> {
    let mut out = Vec::new();
    if !view.workspace {
        out.push("EASM NOT SET UP: turn on Defender EASM in Lab options (needs Juice Shop), then hydrate.".to_owned());
    }
    if let Some(problem) = &view.easm_problem {
        out.push(format!("EASM PROBLEM {problem}"));
    }
    if let Some(d) = &view.discovery {
        let state = if d.state.is_empty() { "not run yet" } else { d.state.as_str() };
        out.push(format!("DISCOVERY {state} (submitted {}, completed {})", or_dash(&d.submitted), or_dash(&d.completed)));
        if let Some(n) = d.billable {
            out.push(format!("BILLED BY EASM {n} assets in its newest daily count (US$0.011 each a day after the 30-day trial)"));
        }
        for seed in &d.seeds {
            out.push(format!("SEED {} {}", seed.kind, seed.name));
        }
        for address in &d.addresses {
            out.push(format!("FOUND IN THE IP BLOCK {address}"));
        }
        if !d.networks.is_empty() {
            out.push(format!("READ BY EASM networks (ASN): {}", d.networks.join(", ")));
        }
        if !d.organizations.is_empty() {
            out.push(format!("READ BY EASM organizations (WHOIS): {}", d.organizations.join("; ")));
        }
        for asset in &d.outside {
            out.push(format!("NOT THE LAB'S {} {} (billed until set aside: exposure --action set-aside)", asset.kind, asset.name));
        }
    }
    for row in &view.hosts {
        let run = row.last_run.as_ref().map(|r| if r.no_report {
            format!("{} finished with no report: open it in the Defender portal to see why", r.name)
        } else if r.no_work {
            format!(r"{} {}: no agent has done anything since it started. Stop it, check that Approved targets shows the host as Verified, then start again", r.name, r.status)
        } else {
            format!("{} {} ({})", r.name, r.status, or_dash(&r.status_detail))
        }).unwrap_or_else(|| if view.perception_problem.is_some() { r"could not be read now".into() } else { "no Perception run yet".into() });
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
        match row.opens.as_ref().map(|o| (o.state.as_str(), o)) {
            Some(("here", _)) => out.push(format!("OPENS {}", row.host)),
            Some(("notHere", o)) => out.push(format!(r"OPENS ON THE INTERNET ONLY {}: this computer's DNS does not find it. Have your DNS server ask public DNS for {} (Pi-hole: server=/{}/1.1.1.1).", row.host, o.forward, o.forward)),
            Some((_, o)) => out.push(format!("DOES NOT OPEN {}: {}", row.host, o.why)),
            None => {}
        }
        if row.waf_unchanged {
            out.push(format!(r"WAF UNCHANGED {}: Protect web app ended, and the WAF policy has no rule from it. Open the run in the Defender portal to read why.", row.host));
        }
    }
    if let Some(problem) = &view.perception_problem {
        out.push(format!("PERCEPTION PROBLEM {problem}"));
    }
    out
}

fn or_dash(value: &str) -> &str {
    if value.is_empty() { "-" } else { value }
}
