//! The Scenarios page: Perception's playbooks with what this lab gives each
//! one, and what the scenario made, read from what the app recorded.

use super::journal::{Journal, StepState};
use super::scenario_findings::{self as findings, Finding, FindingState, FindingView};
use super::scenario_phish;
use super::scenarios::{
    identity_name, reset_unfinished, rg_name, set_up_unfinished, still_there, vm_name, CLOUD_STEP, IP_KEY, KINDS_BEFORE_1029, PLANS_STEP, SIGNALS_AT, SIGNALS_PROBLEMS, SIGNALS_SENT, SIGNALS_STEP,
    SIGNAL_KINDS, STORAGE_KEY, VAULT_KEY,
};
use super::LabOptions;
use serde::Serialize;

// The playbooks' names in the Defender portal.
pub const TRIAGE: &str = "Triage alert";
pub const INVESTIGATE: &str = "Investigate attack";
pub const PROTECT_THREAT: &str = "Protect against a threat";
pub const DETECT_EMERGING: &str = "Detect emerging threats";
pub const EXTRACT_TI: &str = "Extract threat intelligence";
pub const ATTACK_PATHS: &str = "Identify attack paths";
pub const POSTURE: &str = "Plan for posture remediation";
pub const EXPOSURES: &str = "Reduce exposures risk";
pub const PHISHING_RISK: &str = "Reduce credential phishing risk";
pub const IDENTITY_PATHS: &str = "Close identity attack paths used in your environment";
pub const ASSESS_IDENTITY: &str = "Assess identity risks";
pub const WEB_PEN_TEST: &str = "Run web pen test";
pub const PROTECT_WEB: &str = "Protect web app";

/// Which part of the lab gives a playbook its input (`Playbook::source`).
pub mod source {
    /// The cloud scenario's resources and their findings.
    pub const SCENARIO: &str = "scenario";
    /// The test alerts each set of signals raises.
    pub const SIGNALS: &str = "signals";
    /// The lab's admin personas.
    pub const PERSONAS: &str = "personas";
    /// Juice Shop at your host name.
    pub const JUICE: &str = "juice";
    /// Microsoft's threat intelligence articles: nothing to build.
    pub const THREAT_INTELLIGENCE: &str = "threat-intelligence";
    /// Needs something this lab does not build.
    pub const NONE: &str = "none";
}

/// Each playbook's agents (Microsoft Learn, December 2026) and what in the
/// lab gives it its input.
pub const PLAYBOOK_AGENTS: &[(&str, &[&str], &str)] = &[
    (TRIAGE, &["Triage Agent"], source::SIGNALS),
    (INVESTIGATE, &["Attack Investigation Agent"], source::SIGNALS),
    (PROTECT_THREAT, &["Threat Intelligence Agent", "Recon Agent", "Posture Prioritization Agent", "Detection Authoring Agent"], source::THREAT_INTELLIGENCE),
    (DETECT_EMERGING, &["Threat Intelligence Agent", "Detection Authoring Agent"], source::THREAT_INTELLIGENCE),
    (EXTRACT_TI, &["Threat Intelligence Agent"], source::THREAT_INTELLIGENCE),
    (ATTACK_PATHS, &["Recon Agent"], source::SCENARIO),
    (POSTURE, &["Posture Prioritization Agent"], source::SCENARIO),
    (EXPOSURES, &["Risk Reduction Agent"], source::SCENARIO),
    (PHISHING_RISK, &["Identity Risk Reduction Agent"], source::PERSONAS),
    (IDENTITY_PATHS, &["Identity Risk Reduction Agent"], source::NONE),
    (ASSESS_IDENTITY, &["Recon Agent"], source::SCENARIO),
    (WEB_PEN_TEST, &["Web App Pen Test Agent"], source::JUICE),
    (PROTECT_WEB, &["Web App Pen Test Agent", "Web App Risk Reduction Agent"], source::JUICE),
];

/// One of Perception's playbooks, with what this lab gives it.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Playbook {
    /// The playbook's name in the Defender portal.
    pub name: &'static str,
    /// The Perception agents it runs.
    pub agents: &'static [&'static str],
    /// Each agent's Perception team (red, blue or green), in the same order.
    pub teams: Vec<&'static str>,
    /// Which part of the lab gives it its input (`source`).
    pub source: &'static str,
    /// What the playbook asks for when you run it.
    pub input: &'static str,
    /// ready, waiting, partly or unavailable.
    pub state: &'static str,
    /// What to choose or paste, when the lab has it.
    pub value: String,
    /// What to pick, or what is still missing, in whole sentences.
    pub how: String,
    /// Whether the app can start it (`playbooks::STARTABLE`).
    pub startable: bool,
}

/// Juice Shop behind Azure Front Door's WAF (`juice_waf`).
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WafView {
    /// The last Reset WAF did not finish ([`reset_unfinished`]).
    pub reset_unfinished: bool,
    /// The host name Perception tests, such as juice-waf.contoso.com.
    pub host: String,
    /// The WAF policy Perception's agent changes.
    pub policy: String,
    /// Its resource group, for the portal link.
    pub resource_group: String,
    /// Standard or Premium.
    pub tier: String,
}

/// A resource the cloud scenario made.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScenarioResource {
    /// web-server, identity, vault or storage (`scenario_findings::WEB_SERVER`, ...).
    pub kind: &'static str,
    pub name: String,
    /// The web server's public address; empty for the others.
    pub address: String,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScenarioView {
    pub chosen: bool,
    /// The last Reset the scenario did not finish ([`reset_unfinished`]).
    pub reset_unfinished: bool,
    /// The scenario is built, but the web server's set-up did not run
    /// through ([`set_up_unfinished`]).
    pub set_up_unfinished: bool,
    pub resource_group: String,
    /// What the cloud scenario made, once it is built.
    pub resources: Vec<ScenarioResource>,
    /// Whether Defender for Cloud's plans for the scenario are on.
    pub defender_plans: bool,
    /// endpoint, cloud and phish: what the last set sent.
    pub signal_kinds: Vec<String>,
    pub signals_at: Option<String>,
    pub signals: Option<String>,
    /// What a set sends, item by item, with what the last one did.
    pub signal_items: Vec<super::signal_items::SignalItem>,
    /// What did not go in the last set and why, in whole sentences.
    pub signal_problems: Option<String>,
    pub playbooks: Vec<Playbook>,
    /// Juice Shop behind Azure WAF, once its host name serves it; None when
    /// the option is off or not built yet.
    pub waf: Option<WafView>,
    /// What the cloud scenario set up wrong, as the last run saw it.
    pub findings: Vec<FindingView>,
    /// Queries to paste into Defender advanced hunting to see the signals arrive.
    pub queries: Vec<super::hunting::HuntingQuery>,
    /// The lab's Active Directory and Defender for Identity; None when that
    /// Lab option is off.
    pub identity: Option<super::identity::IdentityView>,
    /// Defender hunting's practice cases.
    pub hunting: Vec<super::hunting_cases::HuntingCase>,
    /// What connects Defender EASM to Exposure Management; None when that Lab option is off.
    pub easm: Option<super::exposure_graph::Connection>,
}

/// What the app recorded that the playbooks' texts depend on.
struct Facts<'a> {
    journal: &'a Journal,
    lab_id: &'a str,
    subscription_id: &'a str,
    options: &'a LabOptions,
    /// The scenario is there, also after a reset or a set-up that did not finish.
    cloud: bool,
    plans: bool,
    personas: bool,
    signals_at: Option<String>,
    /// What the last set gave Perception (endpoint, cloud and phish).
    kinds: Vec<String>,
    /// How to raise the alert of the test phish, when it went out.
    phish: Option<String>,
    vm: String,
    findings: Vec<FindingView>,
    /// The lab's Active Directory (its own Lab option): its signals raise
    /// Defender for Identity's alerts once its sensor runs.
    identity: Option<super::identity::IdentityView>,
    /// Juice Shop's host name, once it serves it.
    web: Option<String>,
    /// The host name for Juice Shop behind Azure WAF, when the option is on.
    waf_host: Option<String>,
    /// Front Door and the second Juice Shop are there and the host name is
    /// connected: after Save cost removed them, the panel and its Reset WAF
    /// go too.
    waf_built: bool,
    /// The Front Door on the lab's record.
    front_door: super::juice_waf::FrontDoor,
}

/// A playbook's state (`Playbook::state`) and how to run it, or what it waits
/// for, in whole sentences: the window translates each one.
type Ready = (&'static str, String);

fn ready(how: String) -> Ready {
    ("ready", how)
}

fn waiting(what: impl Into<String>) -> Ready {
    ("waiting", what.into())
}

const WAITS_FOR_CLOUD: &str = "Waits for the cloud scenario on Hydrate.";
const AD_TIMING: &str = "With Recommended test mode on in Defender for Identity's settings, its alerts come within minutes; otherwise many wait for a learning period of up to 4 weeks.";

impl<'a> Facts<'a> {
    fn read(journal: &'a Journal, lab_id: &'a str, subscription_id: &'a str, options: &'a LabOptions) -> Result<Self, String> {
        let done = |step: &str| -> Result<bool, String> { Ok(journal.step_state(lab_id, step)? == StepState::Done) };
        // A step Lab options left out is done too, but built nothing.
        let built = |step: &str| super::plan::has_built(journal, lab_id, step);
        let output = |key: &str| journal.output(lab_id, key);
        let chosen = options.perception_scenarios;
        let cloud = chosen && (built(CLOUD_STEP)? || still_there(journal, lab_id, CLOUD_STEP)?);
        let waf_host = super::juice_waf::host_name(options).filter(|_| options.juice_waf && options.juice_shop);
        // A set sent before 1.0.29 named no kinds.
        let kinds: Vec<String> = output(SIGNAL_KINDS)?.unwrap_or_else(|| KINDS_BEFORE_1029.into()).split(',').filter(|k| !k.is_empty()).map(str::to_owned).collect();
        let phish = match (output(scenario_phish::PHISH_TO)?, output(scenario_phish::PHISH_SUBJECT_KEY)?) {
            (Some(to), Some(subject)) if kinds.iter().any(|k| k == "phish") => Some(scenario_phish::how(&to, &subject)),
            _ => None,
        };
        let web = if options.juice_shop && built("juice-domain")? { super::juice::host_name(options) } else { None };
        Ok(Self {
            journal,
            lab_id,
            subscription_id,
            options,
            cloud,
            plans: chosen && built(PLANS_STEP)?,
            personas: done("personas")?,
            signals_at: if chosen { output(SIGNALS_AT)? } else { None },
            kinds,
            phish,
            vm: output("vmName")?.unwrap_or_else(|| super::default_vm_name(lab_id)),
            findings: if cloud { findings::kept(journal, lab_id)? } else { Vec::new() },
            identity: if options.identity { Some(super::identity::view(journal, lab_id)?) } else { None },
            web,
            waf_built: waf_host.is_some()
                && done(super::juice_waf::DOMAIN_STEP)?
                && (built(super::juice_waf::STEP)? || still_there(journal, lab_id, super::juice_waf::STEP)?),
            waf_host,
            front_door: super::juice_waf::FrontDoor::on_record(journal, lab_id)?,
        })
    }

    fn sent(&self, kind: &str) -> bool {
        self.kinds.iter().any(|k| k == kind)
    }

    /// Whether the last set raises an alert: one where nothing that does went
    /// out gives the playbooks nothing.
    fn signals(&self) -> bool {
        self.signals_at.is_some() && !self.kinds.is_empty()
    }

    /// The lab's domain, once Defender for Identity watches it.
    fn watched(&self) -> Option<&super::identity::IdentityView> {
        self.identity.as_ref().filter(|a| a.watched)
    }

    /// The same, once the Active Directory signals went out.
    fn identity_signals(&self) -> Option<&super::identity::IdentityView> {
        self.watched().filter(|a| a.signals_at.is_some())
    }

    /// Whether the scenario still shows a finding: a policy of the
    /// organization can close one soon after the build (seen 2026-12-19: the
    /// subscription's governance app removed the SSH rule half an hour after
    /// it was made).
    fn shows(&self, finding: Finding) -> bool {
        self.findings.is_empty() || self.findings.iter().any(|f| f.id == finding.id() && f.state == FindingState::Present)
    }

    /// A playbook that needs what `ready` holds, or what it waits for.
    fn when(&self, how: Option<String>, waits_for: &str) -> Ready {
        match how {
            Some(how) => ready(how),
            None if self.options.perception_scenarios => waiting(waits_for),
            None => waiting("Turn on Perception scenarios in Lab options, then choose Continue hydrating."),
        }
    }

    /// A playbook either part feeds: the Perception scenario's text first,
    /// then the Active Directory's; while neither is ready, what each waits for.
    fn either(&self, scenario: Option<String>, identity: Option<String>, waits_for: &str) -> Ready {
        let how: Vec<String> = [scenario, identity].into_iter().flatten().collect();
        if how.is_empty() && !self.options.perception_scenarios && self.identity.is_some() {
            return waiting("Waits for Active Directory and Defender for Identity on Hydrate: once its sensor runs, Hydrate sends the Active Directory signals.");
        }
        self.when((!how.is_empty()).then(|| how.join(" ")), waits_for)
    }

    /// What the playbooks that start from an alert wait for.
    fn needs_signals(&self) -> &'static str {
        if self.signals_at.is_some() {
            "Nothing in the last set raises an alert (Threat signals says what did not go out): fix that, then choose Send the signals again."
        } else {
            "Hydrate sends the signals once the scenario is built; then choose Send the signals again on Threat signals for each demo."
        }
    }

    fn triage(&self) -> Ready {
        let vm = &self.vm;
        let mut how: Vec<String> = vec![];
        if self.signals() {
            how.extend(self.phish.clone());
            how.push(match (self.phish.is_some(), self.sent("endpoint"), self.sent("cloud")) {
                (true, true, true) => format!("Choose that alert, the one Defender raised on {vm} after the detection test, or a sample alert from Defender for Cloud."),
                (true, true, false) => format!("Choose that alert, or the one Defender raised on {vm} after the detection test."),
                (true, false, true) => "Choose that alert, or a sample alert from Defender for Cloud.".to_owned(),
                (true, false, false) => "Choose that alert.".to_owned(),
                (false, true, false) => format!("Choose the alert Defender raised on {vm} after the detection test."),
                (false, false, true) => "Choose a sample alert from Defender for Cloud.".to_owned(),
                (false, _, _) => format!("Choose the alert Defender raised on {vm} after the detection test, or a sample alert from Defender for Cloud."),
            });
        }
        if let Some(ad) = self.identity_signals() {
            let domain = &ad.domain;
            how.push(if self.signals() {
                format!("Or choose an alert Defender for Identity raised about domain {domain} after the Active Directory signals.")
            } else {
                format!("Choose an alert Defender for Identity raised about domain {domain} after the Active Directory signals.")
            });
            how.push(AD_TIMING.to_owned());
        }
        if !how.is_empty() {
            how.push("The Triage Agent may be set to pick up only some kinds of alert by itself, so run this playbook on the alert yourself.".to_owned());
        }
        self.either((!how.is_empty()).then(|| how.join(" ")), None, self.needs_signals())
    }

    fn investigate(&self) -> Ready {
        let of_the_scenario = self.signals().then(|| {
            if self.sent("endpoint") {
                format!("Choose the incident Defender made from the test alert on {}.", self.vm)
            } else if self.phish.is_some() {
                "Choose the incident Defender makes from the test phish once you report it.".to_owned()
            } else {
                "Choose an incident Defender made from one of the sample alerts.".to_owned()
            }
        });
        let of_the_domain = self.identity_signals().map(|ad| {
            let domain = &ad.domain;
            if self.signals() {
                format!("Or choose the incident Defender made from an alert Defender for Identity raised about domain {domain}.")
            } else {
                format!("Choose the incident Defender made from an alert Defender for Identity raised about domain {domain}. {AD_TIMING}")
            }
        });
        self.either(of_the_scenario, of_the_domain, self.needs_signals())
    }

    /// The Recon Agent reads roles and settings and assumes the server is
    /// taken over: with no inbound rule at all it still reported the path as
    /// its highest (seen 2026-12-19 and 2026-12-25). Defender for Cloud's own
    /// list starts from what the internet reaches, so it can stay empty.
    fn attack_paths(&self) -> Ready {
        let rg = rg_name(self.lab_id);
        if self.cloud && !self.shows(Finding::OverPrivilegedIdentity) {
            return ("partly", format!("The identity of the web server in {rg} has less access than the scenario gave it, so the Recon Agent may report a shorter path or none. To set it up again, choose Reset the scenario on Threat signals."));
        }
        let how = self.cloud.then(|| format!("The Recon Agent reads roles and settings. It reports how far someone who takes over the web server in {rg} gets through its identity: to the key vault's secret and the customer data. No port needs to be open for this. Defender for Cloud's own list of attack paths is separate, and can stay empty when a policy of your organization closes SSH on the server."));
        self.when(how, WAITS_FOR_CLOUD)
    }

    fn posture(&self) -> Ready {
        let rg = rg_name(self.lab_id);
        self.either(
            self.cloud.then(|| format!("Defender for Cloud lists the scenario's misconfigurations in {rg} as recommendations within a few hours.")),
            self.watched().map(|ad| {
                let domain = &ad.domain;
                format!("Defender for Identity lists the weak spots of domain {domain}, such as an admin whose password never expires, as recommendations once it has assessed the domain (allow up to a day after its sensor runs).")
            }),
            WAITS_FOR_CLOUD,
        )
    }

    fn exposures(&self) -> Ready {
        let rg = rg_name(self.lab_id);
        let of_the_scenario = self.cloud.then(|| match (self.shows(Finding::SshOpen), self.shows(Finding::StorageHttp)) {
            (true, true) => format!("Choose recommendations about the resources in {rg}, such as the open SSH port or the storage account that accepts plain HTTP."),
            (true, false) => format!("Choose recommendations about the resources in {rg}, such as the open SSH port."),
            (false, true) => format!("Choose recommendations about the resources in {rg}, such as the storage account that accepts plain HTTP."),
            (false, false) => format!("Choose recommendations about the resources in {rg} that the scenario's findings list as present."),
        });
        let of_the_domain = self.watched().map(|ad| {
            let (domain, member) = (&ad.domain, &ad.member_server);
            if self.cloud {
                format!("Or choose recommendations about domain {domain}, such as member server {member} trusted for unconstrained delegation.")
            } else {
                format!("Choose recommendations about domain {domain}, such as member server {member} trusted for unconstrained delegation.")
            }
        });
        self.either(of_the_scenario, of_the_domain, WAITS_FOR_CLOUD)
    }

    fn phishing_risk(&self) -> Ready {
        if self.personas {
            ready("The lab's admin personas hold admin roles and sign in with an access pass, not with phishing-resistant sign-in, so the playbook has findings.".to_owned())
        } else {
            waiting("Waits for the lab personas on Hydrate.")
        }
    }

    /// It works on Entra ID Protection's detections of two sign-in attacks and
    /// reads Microsoft Entra data only (Microsoft Learn, December 2026). The
    /// lab makes neither attack, and its Active Directory is not its input.
    fn identity_paths(&self) -> Ready {
        ("unavailable", "This playbook proposes policies against sign-in attacks that Entra ID Protection detected in the tenant: device code phishing, and an attacker between the user and the sign-in page (AiTM). This lab makes no such attack, and the weak spots of its Active Directory are not what the playbook reads. If your tenant has such detections, run it in the Defender portal.".to_owned())
    }

    fn assess_identity(&self) -> Ready {
        let (identity, rg) = (identity_name(self.lab_id), rg_name(self.lab_id));
        self.when(self.cloud.then(|| format!("Choose managed identity {identity}: Contributor on {rg}, able to read the key vault's secret and write to the storage account, more than a web server needs.")), WAITS_FOR_CLOUD)
    }

    /// What a playbook waits for that needs Juice Shop at your host name.
    fn needs_juice(&self) -> Ready {
        waiting(if self.options.juice_shop { "Waits for Juice Shop's domain on Hydrate (Add Juice Shop's DNS records at your DNS provider)." } else { "Turn on Juice Shop in Lab options." })
    }

    fn web_pen_test(&self) -> Ready {
        match &self.web {
            Some(_) => ready("Juice Shop runs at this address; Perception tests it once you verify it under Approved targets.".to_owned()),
            None => self.needs_juice(),
        }
    }

    fn protect_web(&self) -> Ready {
        match &self.waf_host {
            Some(_) if self.waf_built => ready(format!("Juice Shop behind Azure Front Door's WAF runs at this address. Perception tests it once you verify it under Approved targets; its Web App Risk Reduction Agent may change WAF policy {}, which starts in Detection mode with no custom rules. Reset WAF puts the policy back as it started.", self.front_door.policy())),
            Some(_) => waiting("Waits for Juice Shop behind Azure WAF on Hydrate (Wait for the certificate of Juice Shop behind the WAF)."),
            None if self.web.is_some() => ("partly", "The pen test part runs on Juice Shop. The part that changes WAF rules needs Juice Shop behind Azure WAF: turn it on in Lab options (Azure Front Door, about US$35 a month for Standard).".to_owned()),
            None => self.needs_juice(),
        }
    }

    /// The tenant's 13 playbooks, as read in the Defender portal on 2026-12-18.
    fn playbooks(&self) -> Vec<Playbook> {
        let article = || ready("Choose any recent article under Threat intelligence > Threat analytics; the lab needs nothing more.".to_owned());
        let web = self.web.clone().unwrap_or_default();
        let protected = if self.waf_built { self.waf_host.clone().unwrap_or_default() } else { web.clone() };
        let identity = if self.cloud { format!("{} / {}", self.subscription_id, identity_name(self.lab_id)) } else { String::new() };
        let nothing = String::new;
        vec![
            playbook(TRIAGE, "An alert", self.triage(), nothing()),
            playbook(INVESTIGATE, "An incident or alert", self.investigate(), nothing()),
            playbook(PROTECT_THREAT, "A threat intelligence article", article(), nothing()),
            playbook(DETECT_EMERGING, "A threat intelligence article", article(), nothing()),
            playbook(EXTRACT_TI, "A threat intelligence article", article(), nothing()),
            playbook(ATTACK_PATHS, "An Azure subscription", self.attack_paths(), self.subscription_id.to_owned()),
            playbook(POSTURE, "Nothing to choose", self.posture(), nothing()),
            playbook(EXPOSURES, "Exposure recommendations", self.exposures(), nothing()),
            playbook(PHISHING_RISK, "Nothing to choose", self.phishing_risk(), nothing()),
            playbook(IDENTITY_PATHS, "Nothing to choose", self.identity_paths(), nothing()),
            playbook(ASSESS_IDENTITY, "A subscription and a managed identity", self.assess_identity(), identity),
            playbook(WEB_PEN_TEST, "A target domain", self.web_pen_test(), web),
            playbook(PROTECT_WEB, "A target domain", self.protect_web(), protected),
        ]
    }

    /// What the cloud scenario made, once it is built.
    fn resources(&self) -> Result<Vec<ScenarioResource>, String> {
        if !self.cloud {
            return Ok(vec![]);
        }
        let output = |key: &str| self.journal.output(self.lab_id, key);
        let made = [
            (findings::WEB_SERVER, Some(vm_name(self.lab_id)), output(IP_KEY)?),
            (findings::IDENTITY, Some(identity_name(self.lab_id)), None),
            (findings::VAULT, output(VAULT_KEY)?, None),
            (findings::STORAGE, output(STORAGE_KEY)?, None),
        ];
        Ok(made.into_iter().filter_map(|(kind, name, address)| Some(ScenarioResource { kind, name: name?, address: address.unwrap_or_default() })).collect())
    }

    fn waf(&self) -> Result<Option<WafView>, String> {
        let Some(host) = self.waf_host.clone().filter(|_| self.waf_built) else { return Ok(None) };
        let premium = self.journal.output(self.lab_id, super::juice_waf::TIER_KEY)?.is_some_and(|t| t == "premium");
        Ok(Some(WafView {
            reset_unfinished: reset_unfinished(self.journal, self.lab_id, super::juice_waf::STEP)?,
            host,
            policy: self.front_door.policy(),
            resource_group: self.front_door.group(),
            tier: super::juice_waf::tier_name(premium).to_owned(),
        }))
    }
}

fn playbook(name: &'static str, input: &'static str, (state, how): Ready, value: String) -> Playbook {
    let (agents, source) = PLAYBOOK_AGENTS.iter().find(|(n, _, _)| *n == name).map(|(_, a, s)| (*a, *s)).unwrap_or((&[], source::NONE));
    let teams = agents.iter().map(|agent| super::perception::agent_team(agent).unwrap_or("")).collect();
    Playbook { name, agents, teams, source, input, state, value, how, startable: super::playbooks::find(name).is_ok() }
}

/// What the Scenarios page shows. Reads only what the app recorded, so it
/// needs no sign-in.
pub fn view(journal: &Journal, lab_id: &str, subscription_id: &str, options: &LabOptions) -> Result<ScenarioView, String> {
    let facts = Facts::read(journal, lab_id, subscription_id, options)?;
    let chosen = options.perception_scenarios;
    let mut playbooks = facts.playbooks();
    // Set up, with its agents given their access. Not the final check: that
    // one may wait for something a playbook runs without, and must not hold
    // back all of them.
    if journal.step_state(lab_id, "perception-agents")? != StepState::Done {
        for item in &mut playbooks {
            (item.state, item.how) = waiting("Perception is not set up in this tenant yet: finish the Perception steps on Hydrate first.");
        }
    }
    let vms = if options.include_vm { Some(super::hunting::LabVms::of(journal, lab_id)?) } else { None };
    // Only the set the app still counts as sent: a forgotten one is history.
    let sent = facts.signals_at.is_some();
    let of_the_set = |key: &str| if sent { journal.output(lab_id, key) } else { Ok(None) };
    let signals = of_the_set(SIGNALS_SENT)?;
    Ok(ScenarioView {
        chosen,
        reset_unfinished: chosen && reset_unfinished(journal, lab_id, CLOUD_STEP)?,
        set_up_unfinished: chosen && set_up_unfinished(journal, lab_id)?,
        resource_group: rg_name(lab_id),
        resources: facts.resources()?,
        defender_plans: facts.plans,
        signal_kinds: if sent { facts.kinds.clone() } else { vec![] },
        signal_items: if chosen { super::signal_items::of_the_scenario(options.include_vm.then_some(facts.vm.as_str()), signals.as_deref()) } else { vec![] },
        signals,
        signal_problems: of_the_set(SIGNALS_PROBLEMS)?,
        queries: if chosen { super::hunting::for_step(SIGNALS_STEP, vms.as_ref()) } else { vec![] },
        waf: facts.waf()?,
        playbooks,
        signals_at: facts.signals_at,
        findings: facts.findings,
        identity: facts.identity,
        hunting: hunting_cases(journal, lab_id, options)?,
        easm: super::exposure_graph::connection(journal, lab_id, subscription_id, options)?,
    })
}

/// Defender hunting's practice cases, with this lab's names.
pub fn hunting_cases(journal: &Journal, lab_id: &str, options: &LabOptions) -> Result<Vec<super::hunting_cases::HuntingCase>, String> {
    use super::exposure_graph;
    use super::identity::{self, computer_name, honeytoken, Role};
    let sent = if options.perception_scenarios && journal.output(lab_id, SIGNALS_AT)?.is_some() {
        // A set sent before 1.0.29 named no kinds.
        journal.output(lab_id, SIGNAL_KINDS)?.unwrap_or_else(|| KINDS_BEFORE_1029.into())
    } else {
        String::new()
    };
    Ok(super::hunting_cases::cases(&super::hunting_cases::Lab {
        since: super::hunting::LabVms::of(journal, lab_id)?.since,
        vm: options.include_vm.then(|| super::hunting::vm_prefix(lab_id)),
        domain_controller: computer_name(lab_id, Role::Dc),
        member_server: computer_name(lab_id, Role::Ws),
        honeytoken: honeytoken(lab_id),
        sent: sent.split(',').filter(|kind| !kind.is_empty()).map(str::to_owned).collect(),
        domain_signals: options.identity && journal.output(lab_id, identity::SIGNALS_AT)?.is_some(),
        external: if super::easm::chosen(options) {
            Some(super::hunting_cases::External { built: exposure_graph::built(journal, lab_id)?, names: exposure_graph::lab_names(journal, lab_id, options)? })
        } else {
            None
        },
    }))
}

/// The scenario's lines for the command line.
pub fn view_lines(view: &ScenarioView) -> Vec<String> {
    let mut lines = vec![if view.chosen {
        format!("SCENARIO resource group {}; signals last sent {}", view.resource_group, view.signals_at.as_deref().unwrap_or("never"))
    } else {
        "SCENARIO off: turn on Perception scenarios in Lab options (options --scenarios on), then hydrate.".into()
    }];
    if let Some(problems) = &view.signal_problems {
        lines.push(format!("SIGNALS  NOT ALL SENT | {problems}"));
    }
    lines.extend(super::signal_items::lines(&view.signal_items, view.signals_at.as_deref()));
    if view.reset_unfinished {
        lines.push("RESET    NOT FINISHED | The last scenario-reset did not finish: run scenario-reset again, or hydrate, to finish it.".into());
    }
    if view.set_up_unfinished {
        lines.push("SERVER   NOT SET UP | The scenario is built, but the web server's set-up did not run through: run hydrate to run it again.".into());
    }
    if let Some(waf) = &view.waf {
        lines.push(format!("WAF      https://{} through Azure Front Door {}, WAF policy {} in {} | reset: me7lab waf-reset", waf.host, waf.tier, waf.policy, waf.resource_group));
        if waf.reset_unfinished {
            lines.push("WAF      RESET NOT FINISHED | The last waf-reset did not finish: run waf-reset again, or hydrate, to finish it.".into());
        }
    }
    if let Some(identity) = &view.identity {
        lines.extend(super::identity::view_lines(identity));
    }
    for r in &view.resources {
        let address = if r.address.is_empty() { String::new() } else { format!(" {}", r.address) };
        lines.push(format!("RESOURCE {:<11} {}{address}", r.kind, r.name));
    }
    for f in &view.findings {
        let state = match f.state {
            findings::FindingState::Present => "PRESENT",
            findings::FindingState::Fixed => "FIXED",
            findings::FindingState::Blocked => "NOT SET UP",
        };
        let note = if f.note.is_empty() { String::new() } else { format!(" | {}", f.note) };
        // Said as it is now: a fixed finding must not read as one still open.
        let text = match f.state {
            findings::FindingState::Present => f.text.clone(),
            findings::FindingState::Fixed => format!(r"No longer so: {}", f.text),
            findings::FindingState::Blocked => format!(r"Not made: {}", f.text),
        };
        lines.push(format!("FINDING  {state:<11} {text}{note}"));
        // The playbooks that work on it, while it is there to find.
        if f.state == findings::FindingState::Present && !f.playbooks.is_empty() {
            lines.push(format!("  USED BY {}", f.playbooks.join(", ")));
        }
    }
    for p in &view.playbooks {
        let value = if p.value.is_empty() { String::new() } else { format!(" | {}", p.value) };
        lines.push(format!("PLAYBOOK {:<11} {} ({}){value} | {}", p.state.to_uppercase(), p.name, p.input, p.how));
        if !p.agents.is_empty() {
            let agents: Vec<String> = p.agents.iter().zip(&p.teams).map(|(agent, team)| if team.is_empty() { agent.to_string() } else { format!("{agent} ({team} team)") }).collect();
            lines.push(format!("  AGENTS  {}", agents.join(", ")));
        }
    }
    lines
}
