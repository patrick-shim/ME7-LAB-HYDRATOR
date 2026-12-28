//! Starting Perception's playbooks from the app, and how their last runs go.
//!
//! The app asks Perception's MCP server to start a playbook the way the
//! Defender portal does, with something of this lab as its input. It shows
//! how the run goes and nothing of what the run found: that is read in the
//! portal. Two playbooks are not offered there, so they start in the portal
//! only: Detect emerging threats and Reduce exposures risk.

use super::exposure::{self, RunRow};
use super::arm::text;
use super::perception_mcp::Perception;
use super::scenario_view::{ASSESS_IDENTITY, ATTACK_PATHS, EXTRACT_TI, IDENTITY_PATHS, INVESTIGATE, PHISHING_RISK, POSTURE, PROTECT_THREAT, PROTECT_WEB, TRIAGE, WEB_PEN_TEST};
use super::threat_articles::Article;
use super::{juice, juice_waf, scenario_alerts, scenarios, targets, LabContext};
use crate::api::{Api, ApiError};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// What a playbook works on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Takes {
    /// One of the alerts Defender raised on the lab.
    Alert,
    /// A threat intelligence article.
    Article,
    /// The lab's subscription.
    Subscription,
    /// The managed identity of the scenario's web server.
    Identity,
    /// A host name of the lab.
    Host,
    /// Nothing to choose: it looks at the whole tenant.
    Tenant,
}

/// A playbook the app can start.
#[derive(Debug)]
pub struct Startable {
    /// Its name in the Defender portal.
    pub name: &'static str,
    /// Its `uniqueName`, which its sessions carry too.
    pub unique: &'static str,
    pub takes: Takes,
    /// About what one run costs, in US dollars, from and to. Measured on
    /// runs in a lab tenant in December 2026; Microsoft publishes no price
    /// for a run, and what a run finds to do changes it.
    pub usd: (u32, u32),
    /// About how long one run takes, in minutes.
    pub minutes: u32,
}

const fn startable(name: &'static str, unique: &'static str, takes: Takes, usd: (u32, u32), minutes: u32) -> Startable {
    Startable { name, unique, takes, usd, minutes }
}

pub const STARTABLE: [Startable; 11] = [
    startable(TRIAGE, "triage-security-copilot", Takes::Alert, (1, 5), 10),
    startable(INVESTIGATE, "investigate-incident", Takes::Alert, (10, 40), 70),
    startable(PROTECT_THREAT, super::threat_articles::PLAYBOOK, Takes::Article, (20, 50), 70),
    startable(EXTRACT_TI, "analyze-article", Takes::Article, (5, 20), 30),
    startable(ATTACK_PATHS, "run-reconnaissance", Takes::Subscription, (5, 20), 45),
    startable(POSTURE, "prioritize-posture", Takes::Tenant, (1, 10), 20),
    startable(PHISHING_RISK, "phishing-resistant-authentication", Takes::Tenant, (1, 10), 20),
    startable(IDENTITY_PATHS, "threat-informed-posture-hardening", Takes::Tenant, (1, 5), 5),
    startable(ASSESS_IDENTITY, "assess-identity-risk", Takes::Identity, (1, 5), 10),
    startable(WEB_PEN_TEST, exposure::PEN_TEST, Takes::Host, (5, 30), 50),
    startable(PROTECT_WEB, exposure::PROTECT, Takes::Host, (5, 70), 150),
];

/// The playbook with this name in the Defender portal.
pub fn find(name: &str) -> Result<&'static Startable, String> {
    STARTABLE.iter().find(|p| p.name.eq_ignore_ascii_case(name.trim())).ok_or_else(|| format!("The app cannot start the playbook {name}. Start it in the Defender portal under Perception > Playbooks."))
}

/// Something of the lab a playbook can work on.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Target {
    /// What Perception is given.
    pub value: String,
    /// What people call it.
    pub label: String,
    /// When it came up (an alert, an article); empty otherwise.
    #[serde(default)]
    pub at: String,
}

/// What the app asks before it starts a playbook.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Offer {
    pub playbook: String,
    /// Empty when the playbook works on the whole tenant.
    pub targets: Vec<Target>,
    pub usd_from: u32,
    pub usd_to: u32,
    pub minutes: u32,
}

/// What the playbook can work on in this lab, and about what a run costs.
/// `articles` are the newest ones, for a playbook that takes one; `waf`:
/// Juice Shop behind Azure WAF is built. Reads only.
pub async fn offer(api: &dyn Api, lab: &LabContext, playbook: &Startable, articles: &[Article], waf: bool) -> Result<Offer, String> {
    let one = |value: String, label: String| vec![Target { value, label, at: String::new() }];
    let targets = match playbook.takes {
        Takes::Tenant => vec![],
        Takes::Subscription => one(lab.subscription_id.clone(), lab.subscription_id.clone()),
        Takes::Identity => one(identity_id(lab), scenarios::identity_name(&lab.lab_id)),
        Takes::Host => hosts(lab, playbook, waf).into_iter().map(|host| Target { label: host.clone(), value: host, at: String::new() }).collect(),
        Takes::Article => articles.iter().map(|a| Target { value: a.link.clone(), label: a.title.clone(), at: a.published.to_rfc3339() }).collect(),
        Takes::Alert => scenario_alerts::on_the_lab(api, &lab.lab_id).await?,
    };
    if targets.is_empty() && playbook.takes != Takes::Tenant {
        return Err(match playbook.takes {
            Takes::Alert => "Defender has no alert of this lab from the last 30 days yet. Choose Send the signals again on Threat signals, wait about 10 minutes, then try again.",
            Takes::Host if playbook.unique == exposure::PROTECT => "Protect web app works on Juice Shop behind Azure WAF, which this lab does not have yet. Turn it on in Lab options, then choose Continue hydrating on Hydrate.",
            Takes::Host => "This lab has no host name Perception can test yet. Finish Juice Shop's domain on Hydrate first.",
            _ => "There is nothing in this lab the playbook can work on yet.",
        }
        .into());
    }
    let (usd_from, usd_to) = playbook.usd;
    Ok(Offer { playbook: playbook.name.into(), targets, usd_from, usd_to, minutes: playbook.minutes })
}

/// The Azure id of the scenario's managed identity.
fn identity_id(lab: &LabContext) -> String {
    let (group, name) = (scenarios::rg_name(&lab.lab_id), scenarios::identity_name(&lab.lab_id));
    format!("/subscriptions/{}/resourceGroups/{group}/providers/Microsoft.ManagedIdentity/userAssignedIdentities/{name}", lab.subscription_id)
}

/// The lab's host names the playbook can test: Protect web app changes the
/// WAF in front of Juice Shop, so it takes only the one behind it.
fn hosts(lab: &LabContext, playbook: &Startable, waf: bool) -> Vec<String> {
    let open = (playbook.unique == exposure::PEN_TEST).then_some(&lab.options).and_then(juice::host_name);
    let behind_waf = waf.then_some(&lab.options).and_then(juice_waf::host_name);
    let vulnerable = targets::hosts(&lab.options).into_iter().map(|(_, host)| host).filter(|_| playbook.unique == exposure::PEN_TEST);
    open.into_iter().chain(behind_waf).chain(vulnerable).collect()
}

/// Starts the playbook on one of the offer's targets. Billed.
pub async fn start(api: &dyn Api, lab: &LabContext, playbook: &Startable, offer: &Offer, target: &str) -> Result<PlaybookRun, String> {
    let chosen = match offer.targets.as_slice() {
        [] => None,
        [only] if target.is_empty() => Some(only),
        _ if target.is_empty() => return Err(format!("Choose what {} works on.", playbook.name)),
        // A newer alert or article can take the place of the one you were shown.
        targets => Some(targets.iter().find(|t| t.value.eq_ignore_ascii_case(target)).ok_or_else(|| format!("What you chose for {} is no longer offered, so nothing started. Choose Start again to see what it can work on now.", playbook.name))?),
    };
    let mut perception = Perception::connect(api).await?;
    let host = chosen.filter(|_| playbook.takes == Takes::Host);
    let ready = match host {
        Some(_) => None,
        None => {
            let definition = perception.playbook(playbook.unique, playbook.name).await?;
            let inputs = inputs(&definition, lab, playbook, chosen)?;
            Some((definition, inputs))
        }
    };
    let sessions = perception.sessions().await?;
    if let Some(run) = newest(&mut perception, &sessions, playbook).await.map_err(|e| format!("The app started nothing, because it could not read whether the playbook already runs, and each run is billed: {e}"))? {
        if run.run.holds {
            return Err(format!("{} is still running, and each run is billed. Start another once it has ended, or stop it in the Defender portal under Perception > Sessions.", playbook.name));
        }
    }
    let run = match (host, ready) {
        (_, Some((definition, inputs))) => exposure::session_row(&perception.start(&definition, inputs).await?),
        // The web app page's start: it also checks that you proved you own the host.
        (Some(host), None) => exposure::start(api, lab, playbook.unique, &host.value, None).await?,
        (None, None) => return Err(format!("Choose what {} works on.", playbook.name)),
    };
    Ok(PlaybookRun { playbook: playbook.name.into(), run, agents: vec![] })
}

/// What Perception is given, built from the playbook's own definition, so an
/// input it does not take is never sent.
fn inputs(definition: &Value, lab: &LabContext, playbook: &Startable, chosen: Option<&Target>) -> Result<Vec<Value>, String> {
    let mut inputs = Vec::new();
    for input in definition.pointer("/triggers/0/inputs").and_then(Value::as_array).into_iter().flatten() {
        let accepted: Vec<&str> = input.get("acceptedInputTypes").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
        let subscription = Target { value: lab.subscription_id.clone(), label: lab.subscription_id.clone(), at: String::new() };
        let given = match text(input, "/key").as_str() {
            "subscription" => Some((&subscription, "azureSubscriptionId")),
            "identity" => chosen.map(|t| (t, "azureIdentityId")),
            "article" => chosen.map(|t| (t, "defenderThreatIntelligenceId")),
            "incidentOrAlert" => chosen.map(|t| (t, "defenderAlertId")),
            "triage-alert" => chosen.map(|t| (t, "defenderTriageAlertId")),
            _ => None,
        };
        match given {
            Some((target, kind)) if accepted.contains(&kind) => {
                let mut one = json!({ "key": text(input, "/key"), "type": kind, "values": [target.value] });
                // An article outside Defender is named by its link alone.
                if playbook.takes != Takes::Article {
                    one["displayName"] = json!(target.label);
                }
                inputs.push(one);
            }
            _ if input.get("required").and_then(Value::as_bool) == Some(true) => return Err(super::perception_mcp::asks_for_more(input)),
            _ => {}
        }
    }
    if inputs.is_empty() && playbook.takes != Takes::Tenant {
        return Err(format!("Perception's playbook {} no longer takes an input from the app. Start it in the Defender portal.", playbook.name));
    }
    Ok(inputs)
}

/// The last run of a playbook in this tenant.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybookRun {
    pub playbook: String,
    #[serde(flatten)]
    pub run: RunRow,
    /// The agents at work in it, in the order they started.
    pub agents: Vec<AgentRun>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentRun {
    pub name: String,
    /// notStarted, running, succeeded or failed.
    pub status: String,
}

/// Each startable playbook's last run, and after it the others of it that still
/// go on: each of them can wait for your approval. Reads only.
pub async fn runs(api: &dyn Api) -> Result<Vec<PlaybookRun>, String> {
    let mut perception = Perception::connect(api).await?;
    let sessions = perception.sessions().await?;
    let mut runs = Vec::new();
    for playbook in &STARTABLE {
        let mut its: Vec<&Value> = sessions.iter().filter(|s| of_playbook(s, playbook.unique, playbook.name)).collect();
        its.sort_by_key(|s| std::cmp::Reverse((exposure::session_row(s).holds, text(s, "/createdAt"))));
        for (at, session) in its.into_iter().enumerate() {
            if at > 0 && !exposure::session_row(session).holds {
                break;
            }
            let mut one = read_run(&mut perception, session, playbook).await?;
            if at == 0 && playbook.takes == Takes::Host && one.run.status == "succeeded" {
                one.run.no_report = exposure::without_report(api, &one.run.id).await?;
            }
            runs.push(one);
        }
    }
    Ok(runs)
}

/// Whether a session runs this playbook: by its tag, or one without it by the
/// name Perception gave the session.
pub(super) fn of_playbook(session: &Value, unique: &str, name: &str) -> bool {
    let mut tags = session.get("tags").and_then(Value::as_array).into_iter().flatten().filter_map(|t| t.as_str()?.strip_prefix("playbookId=")).peekable();
    if tags.peek().is_some() { tags.any(|id| id == unique) } else { text(session, "/displayName").contains(name) }
}

/// The playbook's newest session that still runs, or else its newest. Perception can call a session finished
/// while its agents still work, so the agents of a run that may still go on
/// are read too.
async fn newest(perception: &mut Perception<'_>, sessions: &[Value], playbook: &Startable) -> Result<Option<PlaybookRun>, ApiError> {
    let its = sessions.iter().filter(|s| of_playbook(s, playbook.unique, playbook.name));
    let Some(session) = its.max_by_key(|s| (exposure::session_row(s).holds, text(s, "/createdAt"))) else { return Ok(None) };
    read_run(perception, session, playbook).await.map(Some)
}

async fn read_run(perception: &mut Perception<'_>, session: &Value, playbook: &Startable) -> Result<PlaybookRun, ApiError> {
    let mut run = exposure::session_row(session);
    let mut agents = Vec::new();
    if run.recent() {
        let mut read = perception.agent_runs(&run.id).await?;
        read.sort_by_key(|r| text(r, "/createdAt"));
        exposure::by_agent_runs(&mut run, &read);
        agents = read.iter().map(|r| AgentRun { name: text(r, "/agent/displayName"), status: text(r, "/status") }).filter(|a| !a.name.is_empty()).collect();
    }
    Ok(PlaybookRun { playbook: playbook.name.into(), run, agents })
}

/// The line the command line prints for a run.
pub fn run_line(run: &PlaybookRun) -> String {
    let agents: Vec<String> = run.agents.iter().map(|a| format!("{} {}", a.name, a.status)).collect();
    let agents = if agents.is_empty() { String::new() } else { format!(" | {}", agents.join(", ")) };
    let status = if run.run.no_work { r"has done nothing since it started" } else if run.run.no_report { r"ended without a test report" } else { run.run.status.as_str() };
    format!("RUN {} | {status} ({}) | started {} | changed {} | session {}{agents}", run.playbook, run.run.status_detail, run.run.created, run.run.modified, run.run.id)
}

/// The lines the command line prints for an offer.
pub fn offer_lines(offer: &Offer) -> Vec<String> {
    let mut lines = vec![format!("PLAYBOOK {}: a run costs roughly US${} to US${} and takes about {} minutes.", offer.playbook, offer.usd_from, offer.usd_to, offer.minutes)];
    lines.extend(offer.targets.iter().map(|t| format!("TARGET {} | {}{}", t.value, t.label, if t.at.is_empty() { String::new() } else { format!(" ({})", t.at) })));
    lines.push(if offer.targets.len() > 1 { "NOTE Pass --target <value> --yes to start it.".into() } else { "NOTE Pass --yes to start it.".into() });
    lines
}
