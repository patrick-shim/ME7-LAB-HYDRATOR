//! Hydration engine: every step implements inspect → apply → verify, and every
//! change it makes is written to the [`journal`] so dehydration can reverse it.

pub mod guides;
pub mod hunting;
pub mod hunting_cases;

/// Human log lines from inside long steps (each poll, each wait), shown in
/// the app's live log. The app or the CLI installs the sink at startup.
pub mod activity {
    use std::sync::{Mutex, OnceLock};
    type Sink = Box<dyn Fn(&str, &str, &str) + Send + Sync>;
    static SINK: OnceLock<Mutex<Option<Sink>>> = OnceLock::new();

    pub fn set_sink(sink: Sink) {
        if let Ok(mut slot) = SINK.get_or_init(Default::default).lock() {
            *slot = Some(sink);
        }
    }

    pub fn note(lab_id: &str, step_id: &str, message: &str) {
        crate::activitylog::note(lab_id, step_id, message);
        if let Some(Ok(slot)) = SINK.get().map(|s| s.lock()) {
            if let Some(sink) = slot.as_ref() {
                sink(lab_id, step_id, message);
            }
        }
    }
}
/// A read whose failure does not stop its step: the lab's log says what could
/// not be read and what the app took instead, so no assumption is silent.
pub(crate) trait OrNoted<T> {
    fn or_noted(self, lab_id: &str, step_id: &str, instead: &str) -> Option<T>;
}

impl<T, E: std::fmt::Display> OrNoted<T> for Result<T, E> {
    fn or_noted(self, lab_id: &str, step_id: &str, instead: &str) -> Option<T> {
        self.map_err(|e| crate::activitylog::note(lab_id, step_id, &format!(r"Not read: {instead} ({})", readable_message(&e.to_string())))).ok()
    }
}

pub mod journal;
pub mod ledger;
pub mod answers;
pub mod arm;
pub mod agentchat;
pub mod ai_agents;
pub mod container_apps;
mod deployment;
pub mod dns;
pub mod foundry;
pub mod governance;
pub mod easm;
pub mod easm_seeds;
pub mod lab_domain;
pub mod exposure;
pub mod exposure_graph;
pub mod ownership;
pub mod perception_mcp;
pub mod juice;
pub mod juice_waf;
pub mod targets;
pub mod licenses;
pub mod playbooks;
pub mod preflight;
pub mod previews;
mod probe;
pub mod reach;
pub mod mcp;
pub mod naming;
pub mod perception;
mod pim;
pub mod perception_cost;
pub mod perception_evidence;
pub mod perception_ready;
pub mod published;
pub mod scenarios;
pub mod scenario_alerts;
pub mod scenario_findings;
pub mod scenario_phish;
pub mod scenario_view;
pub mod gsa;
pub mod identity;
pub mod secops;
pub mod signal_items;
pub mod steps;
pub mod stop;
pub mod sweep;
pub mod vm_agents;
pub mod web_addresses;

// The engine's own parts, one file each. What the app, the command line and
// the steps use from them is named here.
mod adoption;
mod billable;
mod errors;
mod plan;
mod removal;
mod report;
mod runner;
mod teardown;
mod tenant_wide;
pub mod threat_articles;
mod undo;

pub use billable::{billable_preview, remove_billable, remove_identity, BillableItem, BillablePreview, BILLABLE_STEPS};
pub(crate) use errors::{access_lost, mfa_refusal};
pub use errors::{cleanup_reason, closed, readable_message, summarize_error};
pub use plan::{change_summary, effect_of, has_built, left_behind, plan, plan_with_progress, remaining_cost, Effect, PlannedStep, AZURE_STEPS};
pub use runner::{blocked_steps, confirm_guided, hydrate, hydrate_asking, mark_interrupted, StepUpdate, BLOCKED};
use teardown::halt_reason;
#[cfg(test)]
pub use teardown::dehydrate;
pub use adoption::{adopt_lab_grants, unchecked_billing, unchecked_grants, unread_group, Adoption};
pub use report::{
    kept_and_billing, kept_by_choice, not_removed, not_searched, perception_kept, record_not_removed, DehydrateReport, Residual, ResidualKind, KEPT_BILLING, LEFT_ON, NOT_REMOVED_KEY,
    NOT_SEARCHED_KEY, PERCEPTION_OUT_OF_VIEW_START, STILL_DELETING_KEY, UNCHECKED,
};
pub use teardown::{dehydrate_preview, not_clean, only_kept_left, setup_removal_blocker, Pass, Teardown};
pub use tenant_wide::{is_tenant_wide, is_tenant_wide_step, kept_steps, not_shown, subscription_switch_blocker, tenant_wide_entries, tenant_wide_items, unasked, TenantWideItem};
use removal::{leftover_still_deleting, wait_for_leftovers};
use undo::{remove_object, UndoOutcome, POLL};
pub use undo::{DEVICE_DELETE_REFUSED, ENTRA_DEVICES, STILL_DELETING};

use crate::api::{Api, ApiError, Method};
use async_trait::async_trait;
use journal::{Change, Journal};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

/// Everything a step needs to know about the lab it is building. Nothing in
/// here is tied to one tenant: it is filled from the user's own choices and
/// from discovery at run time.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LabContext {
    /// The lab's id, used in names: the date and local time the lab was
    /// made (`261226-0930`), in an earlier form for labs made before 1.0.62
    /// (`20261221-1930`) and before 1.0.40 (six random characters). See
    /// `dated`, `short_id` and `global_tail`.
    pub lab_id: String,
    pub tenant_id: String,
    pub default_domain: String,
    pub operator_id: String,
    pub operator_upn: String,
    pub subscription_id: String,
    pub options: LabOptions,
    /// Other labs saved on this machine for the same tenant. Tenant-wide
    /// objects one of them still uses survive this lab's teardown.
    pub other_labs: Vec<OtherLab>,
}

/// Another lab of the same tenant saved on this computer, and the Azure
/// subscription it builds in: a subscription-wide setting is shared only
/// by labs of the same subscription.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OtherLab {
    pub lab_id: String,
    /// Empty when not known: then it may share any subscription.
    pub subscription_id: String,
}

impl From<&str> for OtherLab {
    fn from(lab_id: &str) -> Self {
        OtherLab { lab_id: lab_id.to_owned(), subscription_id: String::new() }
    }
}

/// The lab's own resource group.
pub fn resource_group_name(lab_id: &str) -> String {
    naming::named(lab_id, format!("rg-me7lab-{lab_id}"))
}

impl LabContext {
    pub fn resource_group(&self) -> String {
        resource_group_name(&self.lab_id)
    }

    pub fn rg_url(&self) -> String {
        format!(
            "{}/subscriptions/{}/resourcegroups/{}",
            crate::api::ARM,
            self.subscription_id,
            self.resource_group()
        )
    }

    pub fn group_name(&self) -> String {
        naming::named(&self.lab_id, format!("LAB-ME7-{}", self.lab_id))
    }

    /// The Log Analytics workspace.
    pub fn workspace_name(&self) -> String {
        naming::named(&self.lab_id, format!("law-me7lab-{}", self.lab_id))
    }

    pub fn vm_name(&self) -> String {
        default_vm_name(&self.lab_id)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LabOptions {
    pub region: String,
    pub vm_size: String,
    /// skuId of the license given to personas; empty skips licensing.
    pub license_sku_id: String,
    /// Persona aliases to create, from [`steps::PERSONAS`].
    pub personas: Vec<String>,
    /// Daily auto-shutdown, "HHMM".
    pub shutdown_time: String,
    /// Windows time-zone id for the shutdown schedule, e.g. "Korea Standard Time".
    pub time_zone: String,
    pub budget_usd: u32,
    pub include_vm: bool,
    /// Windows 11 Enterprise single-session, one person at a time. Needed for
    /// the Global Secure Access client. The default for new labs since 0.3.20;
    /// labs saved before 0.3.18 keep multi-session.
    #[serde(default)]
    pub single_session: bool,
    /// Lab option: the weather MCP server behind Azure AI Gateway (1.0.7).
    #[serde(default)]
    pub mcp_gateway: bool,
    /// Lab option: Claude Desktop and OpenClaw on the VM, for Defender's AI
    /// agent discovery (1.0.18). Labs saved before keep it off.
    #[serde(default)]
    pub vm_agents: bool,
    /// Lab option: OWASP Juice Shop for Perception's Web App Pen Test Agent (1.0.20).
    #[serde(default)]
    pub juice_shop: bool,
    /// Your own domain for Juice Shop, such as contoso.com; empty: Azure's address only.
    #[serde(default)]
    pub juice_domain: String,
    /// The host name label under that domain, such as juice.
    #[serde(default)]
    pub juice_host: String,
    /// You said on the Hydrate page that the lab goes on without a domain
    /// (1.0.78). Without it an empty domain is one still to be asked for.
    #[serde(default)]
    pub no_domain: bool,
    /// The token Perception shows for the host name under Approved targets (public once in DNS).
    #[serde(default)]
    pub juice_token: String,
    /// Lab option: a second Juice Shop behind Azure Front Door and a WAF
    /// policy, for the WAF part of Perception's Protect web app (1.0.33).
    #[serde(default)]
    pub juice_waf: bool,
    /// Its host name label under the Juice Shop domain; empty: Juice Shop's
    /// own label with -waf, such as juice-waf.
    #[serde(default)]
    pub juice_waf_host: String,
    /// Front Door's tier: standard (custom WAF rules) or premium (also
    /// Microsoft's managed rule sets). Empty is standard.
    #[serde(default)]
    pub juice_waf_tier: String,
    /// The token Perception shows for the WAF host name under Approved targets.
    #[serde(default)]
    pub juice_waf_token: String,
    /// Users of the tenant you agreed may lend their license to the lab when
    /// too few are free (1.0.23). Dehydrate gives the licenses back.
    #[serde(default)]
    pub license_lenders: Vec<String>,
    /// Lab option: publish the sample agent to everyone in the organization
    /// (Teams and Microsoft 365 Copilot), after an admin's approval, instead
    /// of only for you (1.0.24).
    #[serde(default)]
    pub agent_org_share: bool,
    /// Lab option: signals and Azure resources set up wrong on purpose for
    /// Perception's playbooks, and the practice pages that show them (1.0.26).
    #[serde(default)]
    pub perception_scenarios: bool,
    /// Lab option: an Active Directory domain (a domain controller and a
    /// member server) watched by Defender for Identity, for Perception's
    /// identity scenarios (1.0.40).
    #[serde(default)]
    pub identity: bool,
    /// Lab option: Microsoft Defender EASM looks at the lab from the
    /// internet, starting from Juice Shop's host names, and the Perception
    /// scenarios page starts Perception's web playbooks on what it found (1.0.50).
    #[serde(default)]
    pub easm: bool,
    /// Lab option: DVWA, a second kind of vulnerable web app, in an isolated
    /// network, for Defender EASM to find and for pen tests (1.0.64).
    #[serde(default)]
    pub dvwa: bool,
    /// Lab option: WebGoat, beside or instead of DVWA (1.0.64).
    #[serde(default)]
    pub webgoat: bool,
    /// The name under Juice Shop's domain their host names are under; empty:
    /// lab, such as dvwa.lab.contoso.com.
    #[serde(default)]
    pub targets_label: String,
    /// The one public IPv4 address the two may connect to, for a pen test
    /// tool that needs a call back; empty: none.
    #[serde(default)]
    pub targets_callback: String,
    /// The tokens Perception shows for their host names under Approved targets.
    #[serde(default)]
    pub dvwa_token: String,
    #[serde(default)]
    pub webgoat_token: String,
    /// Lab option: while the app is open, it starts Perception's Protect
    /// against a threat by itself on a new threat article (1.0.60).
    #[serde(default)]
    pub threat_articles: bool,
    /// A domain only the lab uses, which Defender EASM gets whole (1.0.80);
    /// empty: none.
    #[serde(default)]
    pub lab_domain: String,
    /// The contact email address its registration (WHOIS) shows; empty: not given.
    #[serde(default)]
    pub lab_domain_email: String,
    /// The organization its registration shows; empty: not given.
    #[serde(default)]
    pub lab_domain_org: String,
    /// The default domain of a tenant that looks like a production one and in
    /// which you chose to go on (1.0.52). Empty: not asked, or not answered.
    #[serde(default)]
    pub lab_tenant: String,
}

impl LabOptions {
    /// Marketplace image of the desktop.
    pub fn image_sku(&self) -> &'static str {
        if self.single_session { "win11-24h2-ent" } else { "win11-24h2-avd" }
    }
    /// Sessions the host pool allows at once.
    pub fn max_sessions(&self) -> u32 {
        if self.single_session { 1 } else { 4 }
    }
    pub fn desktop_kind(&self) -> &'static str {
        if self.single_session { "Windows 11 Enterprise (single-session, one person at a time)" } else { "Windows 11 Enterprise multi-session (up to four people at once)" }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StepMode {
    Auto,
    Guided,
    Wait,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Reversibility {
    Reversible,
    Partial,
    Irreversible,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StepInfo {
    pub id: &'static str,
    pub stage: &'static str,
    pub title: &'static str,
    /// Two sentences on what this does and why it matters for E7.
    pub why: &'static str,
    pub mode: StepMode,
    pub reversibility: Reversibility,
    pub learn_url: &'static str,
    pub portal_url: Option<&'static str>,
    pub depends_on: &'static [&'static str],
    /// Rough monthly Azure consumption this step adds, for the plan screen.
    pub est_monthly_usd: u32,
}

/// What a step found when it looked at the tenant.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Inspection {
    /// Already in the desired state; nothing to do.
    Done { evidence: String },
    /// These changes would be made.
    Needed { changes: Vec<String> },
    /// Cannot proceed; the reason is shown to the user.
    Blocked { reason: String },
    /// Microsoft did not let the app look, and why. `otherwise` is what to do
    /// if the step was never done. Only a step returns this; the plan and the
    /// run turn it into one of the others with [`Inspection::settled`].
    Unread { why: String, otherwise: Vec<String> },
}

impl Inspection {
    /// What an unread answer means. A step done before stays done, like every
    /// step whose check fails: not being able to look is never a change in
    /// the tenant. One never done is still to do. A run says `done_before`
    /// for portal steps only: a step it builds waits for the answer itself
    /// (a new role, a new address), and builds again only what is not there.
    pub(crate) fn settled(self, done_before: bool) -> Result<Inspection, String> {
        match self {
            Inspection::Unread { why, .. } if done_before => Err(why),
            Inspection::Unread { otherwise, .. } => Ok(Inspection::Needed { changes: otherwise }),
            known => Ok(known),
        }
    }
}

/// A step built before whose check failed: it stays built, and says so.
pub(crate) fn unchecked(why: &str) -> String {
    format!("Built; could not check it again just now: {why}")
}

pub struct StepCtx<'a> {
    pub lab: &'a LabContext,
    pub api: &'a dyn Api,
    pub journal: &'a Journal,
    pub step_id: &'static str,
}

/// As [`StepCtx::get_opt_registered`], outside a step.
pub(crate) async fn get_opt_registered(api: &dyn Api, url: &str) -> Result<Option<serde_json::Value>, String> {
    match api.get_opt(url).await {
        Err(e) if e.to_string().contains("MissingSubscriptionRegistration") => Ok(None),
        other => other.map_err(|e| e.to_string()),
    }
}

impl StepCtx<'_> {
    /// Records a change before it is made, so a crash between the call and
    /// the record cannot leave a change nobody undoes. Drop it with
    /// `abandon` when the call fails.
    pub fn record_first(&self, change: &Change) -> Result<i64, String> {
        self.journal.record(&self.lab.lab_id, self.step_id, change)
    }

    /// After a failed call: a record made by `record_first` or `pending` is
    /// dropped only when Microsoft definitely refused (nothing was made). On a
    /// lost answer or a server error the object may exist, so the record
    /// stays and Dehydrate checks for it.
    pub fn abandon(&self, entry_id: i64, error: &ApiError) -> Result<(), String> {
        if error.definitely_refused() {
            self.journal.discard(entry_id)?;
        } else {
            self.note(format!("Kept on the record in case Microsoft made it anyway: {error}"));
        }
        Ok(())
    }

    /// Writes an ARM resource, on the lab's record before Azure is asked, so
    /// Dehydrate removes it whatever happens next; off the record again only
    /// when Azure refused to make it.
    pub async fn put_recorded(&self, url: &str, label: &str, body: serde_json::Value) -> Result<serde_json::Value, ApiError> {
        let entry = match self.recorded(url).map_err(ApiError::failed)? {
            true => None,
            false => Some(self.record_first(&Change::Created { label: label.to_owned(), delete_url: url.to_owned(), purge_url: None }).map_err(ApiError::failed)?),
        };
        let written = self.api.call(Method::Put, url, Some(body)).await;
        if let (Some(entry), Err(e)) = (entry, &written) {
            self.abandon(entry, e).map_err(ApiError::failed)?;
        }
        written
    }

    /// Records an object about to be created under a name that finds it
    /// again (see `Change::Pending`). Call `created` with its id afterwards.
    pub fn pending(&self, label: &str, find_url: &str, name: Option<(&str, &str)>, delete_url: &str, purge_url: Option<&str>) -> Result<i64, String> {
        self.record_first(&Change::Pending {
            label: label.to_owned(),
            find_url: find_url.to_owned(),
            name_field: name.map(|(f, _)| f.to_owned()),
            name: name.map(|(_, v)| v.to_owned()),
            delete_url: delete_url.to_owned(),
            purge_url: purge_url.map(str::to_owned),
        })
    }

    /// Completes a pending record with the id Microsoft returned. An empty
    /// id keeps it pending (found by name later) and fails the step.
    pub fn created(&self, entry_id: i64, label: &str, id: &str, delete_url: &str, purge_url: Option<&str>) -> Result<(), String> {
        if id.trim().is_empty() {
            return Err(format!("Microsoft did not return the id of {label}. Choose Continue hydrating: the app looks for it by name first."));
        }
        self.journal.replace(entry_id, &Change::Created {
            label: label.to_owned(),
            delete_url: delete_url.replace("{id}", id),
            purge_url: purge_url.map(|p| p.replace("{id}", id)),
        })
    }

    pub fn record(&self, change: Change) -> Result<(), String> {
        // A portal reminder is recorded once, however often the step is retried.
        if let Change::Manual { label, .. } = &change {
            let open = self.journal.open_entries(&self.lab.lab_id)?;
            if open.iter().any(|e| e.step_id == self.step_id && matches!(&e.change, Change::Manual { label: l, .. } if l == label)) {
                return Ok(());
            }
        }
        self.journal.record(&self.lab.lab_id, self.step_id, &change).map(|_| ())
    }

    /// Whether this lab's record on this computer already removes the
    /// object deleted at `delete_url`.
    pub fn recorded(&self, delete_url: &str) -> Result<bool, String> {
        Ok(self.journal.open_entries(&self.lab.lab_id)?.iter().any(|e| match &e.change {
            Change::Created { delete_url: u, .. } | Change::Pending { delete_url: u, .. } => u.eq_ignore_ascii_case(delete_url),
            _ => false,
        }))
    }

    /// Whether this lab's record on this computer holds an object it made
    /// under `label`, still to remove.
    pub fn recorded_as(&self, label: &str) -> Result<bool, String> {
        Ok(self.journal.open_entries(&self.lab.lab_id)?.iter().any(|e| matches!(&e.change, Change::Created { label: l, .. } if l == label)))
    }

    /// Continues with an object this lab made on another computer (it
    /// carries this lab's marker): recorded here as the lab's, once, so
    /// Dehydrate on this computer removes it too.
    pub fn adopt(&self, label: &str, delete_url: &str, purge_url: Option<&str>) -> Result<(), String> {
        if self.recorded(delete_url)? {
            return Ok(());
        }
        self.note(format!("{label} already exists for this lab (from an earlier run that was cut off, or another computer): continuing with it."));
        self.journal
            .record(&self.lab.lab_id, self.step_id, &Change::Created { label: label.to_owned(), delete_url: delete_url.to_owned(), purge_url: purge_url.map(str::to_owned) })
            .map(|_| ())
    }

    /// An ARM read where the resource's provider may not be registered on
    /// the subscription yet: Azure then answers 409
    /// MissingSubscriptionRegistration, which means it is not there (apply
    /// registers the provider first).
    pub async fn get_opt_registered(&self, url: &str) -> Result<Option<serde_json::Value>, String> {
        get_opt_registered(self.api, url).await
    }

    pub fn output(&self, key: &str) -> Result<Option<String>, String> {
        self.journal.output(&self.lab.lab_id, key)
    }

    pub fn require_output(&self, key: &str) -> Result<String, String> {
        self.output(key)?
            .ok_or_else(|| format!("Missing lab value '{key}'. Run the earlier steps first."))
    }

    pub fn set_output(&self, key: &str, value: &str) -> Result<(), String> {
        self.journal.set_output(&self.lab.lab_id, key, value)
    }

    /// One line for the live log.
    pub fn note(&self, message: impl AsRef<str>) {
        activity::note(&self.lab.lab_id, self.step_id, message.as_ref());
    }

    /// The lab VM's name (and Windows host name). A rebuild may pick a new
    /// one when Entra still holds a device by the old name.
    pub fn vm_name(&self) -> Result<String, String> {
        Ok(self.output("vmName")?.unwrap_or_else(|| self.lab.vm_name()))
    }

    /// The lab's Foundry agent. A lab moves to a new name when Foundry keeps
    /// an agent under the usual one that it cannot delete (see
    /// `foundry::FoundryAgent`).
    pub fn agent_name(&self) -> Result<String, String> {
        foundry::lab_agent_name(self.journal, &self.lab.lab_id)
    }
}

#[async_trait]
pub trait Step: Send + Sync {
    fn info(&self) -> StepInfo;
    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String>;
    /// Make the change. Must record every created or modified object.
    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String>;
    /// Confirm the outcome is observable. Guided steps use this after the
    /// user says they finished the portal task.
    async fn verify(&self, ctx: &StepCtx<'_>) -> Result<bool, String> {
        Ok(matches!(self.inspect(ctx).await?, Inspection::Done { .. }))
    }
    /// A run (not a plan, which only reads) found the step done: keep what
    /// the finding proves, for checks later in the run that may not see it.
    async fn found_done(&self, _ctx: &StepCtx<'_>, _evidence: &str) -> Result<(), String> {
        Ok(())
    }
    /// How long `verify` may keep retrying (propagation, enrollment).
    fn verify_timeout(&self) -> Duration {
        Duration::from_secs(90)
    }
    /// How long reading this step may take while the plan is read.
    fn inspect_timeout(&self) -> Duration {
        INSPECT_TIMEOUT
    }
    /// Guided steps that no API can observe: the operator's confirmation is
    /// the verification, and it is recorded with its date.
    fn self_attested(&self) -> bool {
        false
    }
    /// Whether this block ends the run: nothing after it should be built
    /// while it stands (the tenant's personas belong to another lab, so
    /// this run would build a second lab that bills beside it).
    fn block_ends_run(&self, _reason: &str) -> bool {
        false
    }
    /// A step the run works through that changes nothing itself: once what it
    /// found is put right, Check now is all it takes.
    fn only_checks(&self) -> bool {
        false
    }
    /// What a step that only checks asks for now, given what the plan's read
    /// found: the last run's words may name what has been put right since.
    fn asks(&self, _found: &Inspection) -> Option<String> {
        None
    }
    /// The portal clicks for this step, given what the plan's read found.
    fn guide(&self, _lab: &LabContext, _found: &Inspection) -> Vec<guides::GuideItem> {
        guides::for_step(self.info().id)
    }
    /// DNS records the user adds for this step, with what public DNS shows now.
    async fn records(&self, _ctx: &StepCtx<'_>) -> Result<Vec<dns::DnsRecord>, String> {
        Ok(Vec::new())
    }
    /// What the step asks while it waits for the user, when not a portal task.
    fn waiting_text(&self) -> Option<&'static str> {
        None
    }
    /// A guided step whose apply says what the person does now, worked out
    /// from the tenant: that is what it asks while it waits.
    fn apply_asks(&self) -> bool {
        false
    }
}

/// An automatic step's apply returns an error starting with this when it
/// cannot make the change itself (a missing permission, a portal-only
/// switch). The engine then waits for the user instead of failing.
pub const NEEDS_PORTAL: &str = "NEEDS_PORTAL:";

/// Said when Microsoft reports a state this version does not know: neither
/// on nor off to the app, so nothing is changed.
pub(crate) fn unknown_state(what: &str, state: &str) -> String {
    format!("Microsoft reports a state for {what} that this version of the app does not know ({state}), so the app changed nothing here. On App settings, choose Check for updates, or look at it in the portal, then try again.")
}

/// An automatic step's apply returns an error starting with this when
/// Microsoft is still settling what the step made (a new model deployment, a
/// new role): the run goes on with the other steps and asks the step again at
/// its end, a few times, before it counts as failed.
pub const SETTLING: &str = "SETTLING:";

/// `days` digits, a hyphen and the time as four digits.
fn date_and_time(lab_id: &str, days: usize) -> bool {
    let b = lab_id.as_bytes();
    b.len() == days + 5 && b.iter().enumerate().all(|(i, c)| if i == days { *c == b'-' } else { c.is_ascii_digit() })
}

/// A lab id of today, made from the date and the local time the lab was
/// made, on the computer that made it: `YYMMDD-HHMM`, such as `261226-0930`
/// (1.0.62 on). Its names say ME7; labs with an id of an earlier form keep
/// the E7 names they were built with (see [`naming`]).
pub fn is_me7(lab_id: &str) -> bool {
    date_and_time(lab_id, 6)
}

/// A lab id made from the date and time: today's `YYMMDD-HHMM`, or
/// `YYYYMMDD-HHMM` (1.0.40 to 1.0.61). Labs made before 1.0.40 keep their
/// six random characters.
pub fn dated(lab_id: &str) -> bool {
    is_me7(lab_id) || date_and_time(lab_id, 8)
}

/// Whether `id` has the form of a lab id: the letters and digits of an
/// earlier lab, or a dated one. For ids read from the tenant
/// (a tag, a persona's marker), before they go into a name or an address.
pub fn is_lab_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 32 && !id.starts_with('-') && !id.ends_with('-') && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// The lab id where Windows allows 15 characters at most (computer names,
/// the domain's NetBIOS name): `MMDD-HHMM` for a dated id, the id itself
/// for an earlier one.
pub fn short_id(lab_id: &str) -> String {
    if dated(lab_id) {
        // The year goes: two digits today, four before.
        lab_id[lab_id.len() - 9..].to_owned()
    } else {
        lab_id.to_owned()
    }
}

/// The end of a name that must be unique in all of Azure, not only in the
/// tenant (the Foundry resource's address, the AI gateway's): labs made in
/// the same minute in other tenants share a dated id, so their names end
/// with the start of the tenant's id. Earlier labs' random ids are unique
/// enough on their own, and keep their names.
pub fn global_tail(lab_id: &str, tenant_id: &str) -> String {
    if !dated(lab_id) {
        return String::new();
    }
    let tag: String = tenant_id.chars().filter(char::is_ascii_alphanumeric).take(4).collect::<String>().to_ascii_lowercase();
    if tag.is_empty() {
        String::new()
    } else {
        format!("-{tag}")
    }
}

/// The lab VM's first name (and Windows host name). Windows computer names
/// are limited to 15 characters, and a rebuild may add -2 to -9 (see
/// [`vm_name_base`]), so the name is at most 13: `me7-MMDD-HHMM`. Labs made
/// before have `e7-MMDD-HHMM`, or `e7lab-` and their six characters.
pub fn default_vm_name(lab_id: &str) -> String {
    if is_me7(lab_id) {
        format!("me7-{}", short_id(lab_id))
    } else if dated(lab_id) {
        format!("e7-{}", short_id(lab_id))
    } else {
        format!("e7lab-{lab_id}").chars().take(15).collect()
    }
}

/// What every name of the lab's VM starts with: a rebuild that finds the
/// first name taken tries this with `-2` to `-9` at its end.
pub fn vm_name_base(lab_id: &str) -> String {
    default_vm_name(lab_id).chars().take(if is_me7(lab_id) { 13 } else { 12 }).collect()
}

/// How long one step may take to read before the plan shows it as not read.
const INSPECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(45);

/// Helper for steps: the first item of a Graph `$filter` query, if any.
pub async fn find_one(api: &dyn Api, url: &str) -> Result<Option<Value>, String> {
    Ok(api.list(url).await?.into_iter().next())
}

#[cfg(test)]
mod tests;
