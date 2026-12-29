//! Defender EASM in Exposure Management (1.0.80): the lab's EASM workspace is
//! connected to the External Attack Surface Protection initiative. Microsoft
//! documents no API for it (Microsoft Learn, December 2026), so the app does it
//! in its own Defender window (`portal::Action::ConnectEasm`), or you do it in
//! the portal. From then on what EASM confirms is in the exposure graph, beside
//! the tenant's devices and accounts, and Defender hunting has a case about it.

use super::arm::NOT_CHOSEN;
use super::guides::{self, GuideItem};
use super::journal::{Change, Journal, StepState};
use super::secops::{attested, attested_key};
use super::{easm, lab_domain, scenarios, targets, Inspection, LabContext, LabOptions, Reversibility, Step, StepCtx, StepInfo, StepMode};
use crate::api::{Api, ARM};
use async_trait::async_trait;
use chrono::TimeZone;
use serde::Serialize;

pub const STEP: &str = "easm-exposure";
/// The workspace the Defender portal showed as connected: "<id> <when>".
const SEEN_KEY: &str = "easmExposureWorkspace";
/// A removed lab's workspace that Defender does not let go yet: "<since> <opens> <name>".
const HELD_KEY: &str = "easmExposureHeld";
const PORTAL: &str = "https://security.microsoft.com/";
/// The app can do it and check it, in its own Defender window only: the usual
/// request for a step nobody can check does not fit.
const ASK: &str = "The app can connect the lab's workspace to Exposure Management and check it: choose Do it for me.";
const UNDO: &str = "Exposure Management keeps the name of the lab's Defender EASM workspace after the workspace is deleted. The next lab's Hydrate puts its own in that place. To change it yourself: Defender portal > Exposure management > Initiatives > External Attack Surface Protection > Switch data source.";

/// The lab's workspace, by the four values the Defender portal asks for.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Connection {
    /// Hydrate made the workspace: there is something to connect.
    pub built: bool,
    /// The app saw it connected, or you said that it is.
    pub connected: bool,
    pub resource_name: String,
    pub subscription_id: String,
    pub resource_group: String,
    pub region: &'static str,
}

/// None when the Defender EASM option is off.
pub fn connection(journal: &Journal, lab_id: &str, subscription_id: &str, options: &LabOptions) -> Result<Option<Connection>, String> {
    if !easm::chosen(options) {
        return Ok(None);
    }
    let mut connection = Connection {
        built: built(journal, lab_id)?,
        connected: false,
        resource_name: easm::workspace_name(lab_id),
        subscription_id: subscription_id.to_owned(),
        resource_group: super::resource_group_name(lab_id),
        region: easm::region(&options.region),
    };
    connection.connected = connection.built && (connection.seen(journal, lab_id)?.is_some() || journal.output(lab_id, &attested_key(STEP))?.is_some());
    Ok(Some(connection))
}

impl Connection {
    /// The workspace as the Defender portal names it.
    pub fn id(&self) -> String {
        format!("{}/{}/{}/{}", self.subscription_id, self.resource_group, self.resource_name, self.region)
    }

    /// When the Defender portal showed this very workspace as connected.
    fn seen(&self, journal: &Journal, lab_id: &str) -> Result<Option<String>, String> {
        Ok(journal.output(lab_id, SEEN_KEY)?.as_deref().and_then(|seen| seen.split_once(' ')).filter(|(id, _)| *id == self.id()).map(|(_, when)| when.to_owned()))
    }

    /// The Defender portal shows it as connected now.
    pub fn keep_seen(&self, journal: &Journal, lab_id: &str) -> Result<(), String> {
        journal.delete_output(lab_id, HELD_KEY)?;
        journal.set_output(lab_id, SEEN_KEY, &format!("{} {}", self.id(), chrono::Local::now().format("%Y-%m-%d %H:%M")))
    }
}

/// Exposure Management still names a removed lab's workspace, and Defender does
/// not let it be changed yet: which one, since when, and from when it can be.
#[derive(Clone, Debug, PartialEq)]
pub struct Held {
    pub name: String,
    /// Both in ms since 1970, as Defender gives them.
    pub since: i64,
    pub opens: i64,
}

/// A minute of this computer's time.
fn minute(ms: i64) -> String {
    chrono::Local.timestamp_millis_opt(ms).single().map(|at| at.format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default()
}

impl Held {
    /// The whole minute from which it opens: rounded up, so never named too early.
    pub fn opens_at(&self) -> i64 {
        (self.opens + 59_999) / 60_000 * 60_000
    }

    /// What it means, at this time.
    pub fn text(&self, now: i64) -> String {
        let Held { name, since, opens } = self;
        if self.opens_at() <= now {
            return format!("Defender now lets you replace {name}, the workspace of a removed lab. Choose Do it for me.");
        }
        let hours = (opens - since) / 3_600_000;
        format!(
            "Exposure Management is still connected to {name}, the Defender EASM workspace of a removed lab. That connection was made on {}, and Defender lets you change it {hours} hours later at the earliest. From {} on, choose Do it for me: the app then connects this lab's workspace. Until then nothing is wrong, and the rest of the lab works.",
            minute(*since),
            minute(self.opens_at())
        )
    }

    pub fn keep(&self, journal: &Journal, lab_id: &str) -> Result<(), String> {
        journal.set_output(lab_id, HELD_KEY, &format!("{} {} {}", self.since, self.opens, self.name))
    }
}

/// What Defender last said about a removed lab's workspace in this one's
/// place. None once this lab's is connected.
pub fn held(journal: &Journal, lab_id: &str) -> Result<Option<Held>, String> {
    Ok(journal.output(lab_id, HELD_KEY)?.and_then(|kept| {
        let mut parts = kept.splitn(3, ' ');
        Some(Held { since: parts.next()?.parse().ok()?, opens: parts.next()?.parse().ok()?, name: parts.next()?.to_owned() })
    }))
}

/// The workspace was deleted: what was known about its connection does not
/// hold for the next one, and Hydrate asks again.
pub(super) fn forget(journal: &Journal, lab_id: &str) -> Result<(), String> {
    journal.delete_output(lab_id, SEEN_KEY)?;
    journal.delete_output(lab_id, HELD_KEY)?;
    journal.delete_output(lab_id, &attested_key(STEP))
}

/// Whether the workspace with this id (as the portal names it) is gone from
/// the lab's subscription, such as an earlier lab's after Dehydrate. An id of
/// another subscription or form, or a read that failed, does not count as gone.
pub async fn gone(api: &dyn Api, lab: &LabContext, id: &str) -> bool {
    let parts: Vec<&str> = id.split('/').collect();
    let [subscription, group, name, _region] = parts[..] else { return false };
    let plain = |part: &str| !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
    if !subscription.eq_ignore_ascii_case(&lab.subscription_id) || !plain(group) || !plain(name) {
        return false;
    }
    let url = format!("{ARM}/subscriptions/{}/resourceGroups/{group}/providers/Microsoft.Easm/workspaces/{name}?{}", lab.subscription_id, easm::ARM_API);
    matches!(api.get_opt(&url).await, Ok(None))
}

pub struct EasmExposure;

fn connection_of(ctx: &StepCtx<'_>) -> Result<Option<Connection>, String> {
    connection(ctx.journal, &ctx.lab.lab_id, &ctx.lab.subscription_id, &ctx.lab.options)
}

#[async_trait]
impl Step for EasmExposure {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: STEP, stage: "Security operations", title: "Connect Defender EASM to Exposure Management",
            why: "Exposure Management then shows what Defender EASM found beside the tenant's devices and accounts, and Defender hunting can ask about it. The tenant has one such connection. If a workspace that still exists is connected, the app leaves it alone. Microsoft only offers this in the portal.",
            mode: StepMode::Guided, reversibility: Reversibility::Partial,
            learn_url: "https://learn.microsoft.com/en-us/security-exposure-management/external-attack-surface-management-initiative",
            portal_url: Some(PORTAL),
            depends_on: &[easm::WORKSPACE_STEP], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        let Some(connection) = connection_of(ctx)? else { return Ok(Inspection::Done { evidence: NOT_CHOSEN.into() }) };
        let name = &connection.resource_name;
        if let Some(when) = connection.seen(ctx.journal, &ctx.lab.lab_id)? {
            return Ok(Inspection::Done { evidence: format!("The Defender portal showed workspace {name} connected to Exposure Management ({when}).") });
        }
        attested(ctx, vec![
            "Sign in with your admin account (Global Administrator, or the Defender permission Core security settings (manage))".into(),
            format!("Connect Defender EASM workspace {name} in the Defender portal, under Exposure management > Initiatives > External Attack Surface Protection"),
        ])
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        ctx.record(Change::Manual { label: "Defender EASM connected to Exposure Management".into(), undo_hint: UNDO.into(), portal_url: PORTAL.into() })?;
        Ok("Waiting for the portal step.".into())
    }

    fn self_attested(&self) -> bool {
        true
    }

    fn waiting_text(&self) -> Option<&'static str> {
        Some(ASK)
    }

    fn guide(&self, lab: &LabContext, _found: &Inspection) -> Vec<GuideItem> {
        let mut guide = guides::for_step(STEP);
        for item in guide.iter_mut().filter(|item| item.control == Some("Region")) {
            item.value = Some(easm::region(&lab.options.region));
        }
        guide
    }
}

pub(super) fn built(journal: &Journal, lab_id: &str) -> Result<bool, String> {
    Ok(journal.step_state(lab_id, easm::WORKSPACE_STEP)? == StepState::Done)
}

/// What the exposure graph's nodes of this lab are named after: the names and
/// the address EASM starts from.
pub(super) fn lab_names(journal: &Journal, lab_id: &str, options: &LabOptions) -> Result<Vec<String>, String> {
    let mut names = easm::seeds(options);
    names.extend(targets::hosts(options).into_iter().map(|(_, host)| host));
    names.extend(lab_domain::name(options));
    if options.perception_scenarios {
        names.extend(journal.output(lab_id, scenarios::IP_KEY)?.filter(|ip| !ip.is_empty()));
    }
    let mut seen = std::collections::HashSet::new();
    names.retain(|name| seen.insert(name.clone()));
    Ok(names)
}

/// The command line's lines: the values, and where they go.
pub fn lines(connection: &Connection) -> Vec<String> {
    if !connection.built {
        return vec!["EASM     NOT BUILT | Hydrate makes the Defender EASM workspace first: run hydrate.".into()];
    }
    if connection.connected {
        return vec![format!("EASM     CONNECTED | Exposure Management reads workspace {}. The first data can take up to 32 hours.", connection.resource_name)];
    }
    vec![
        "EASM     CONNECT ONCE | Run portal --step easm-exposure (the app must be open). By hand: in the Defender portal, open Exposure management > Initiatives > External Attack Surface Protection > Open initiative page > Connect data source > Connect your MDEASM workspace, enter these values and choose Connect. Data can take up to 32 hours.".into(),
        format!("EASM     Resource Name | {}", connection.resource_name),
        format!("EASM     Subscription ID | {}", connection.subscription_id),
        format!("EASM     Resource Group Name | {}", connection.resource_group),
        format!("EASM     Region | {}", connection.region),
    ]
}
