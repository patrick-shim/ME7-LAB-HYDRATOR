//! Hydration engine: every step implements inspect → apply → verify, and every
//! change it makes is written to the [`journal`] so dehydration can reverse it.

pub mod guides;
pub mod hunting;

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
pub mod journal;
pub mod ledger;
pub mod agentchat;
pub mod ai_agents;
pub mod foundry;
pub mod governance;
pub mod juice;
pub mod licenses;
pub mod preflight;
pub mod mcp;
pub mod perception;
pub mod perception_cost;
pub mod scenarios;
pub mod scenario_findings;
pub mod gsa;
pub mod secops;
pub mod steps;
pub mod stop;
pub mod sweep;
pub mod vm_agents;

use crate::api::{Api, ApiError, Method};
use async_trait::async_trait;
use journal::{Change, Journal, StepState};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

/// Everything a step needs to know about the lab it is building. Nothing in
/// here is tied to one tenant: it is filled from the user's own choices and
/// from discovery at run time.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LabContext {
    /// Short random id, used in names so labs never collide.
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

impl LabContext {
    pub fn resource_group(&self) -> String {
        format!("rg-e7lab-{}", self.lab_id)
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
        format!("LAB-E7-{}", self.lab_id)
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
    /// The token Perception shows for the host name under Approved targets (public once in DNS).
    #[serde(default)]
    pub juice_token: String,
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
    /// Perception's playbooks, and the Perception scenarios page (1.0.26).
    #[serde(default)]
    pub perception_scenarios: bool,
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
}

pub struct StepCtx<'a> {
    pub lab: &'a LabContext,
    pub api: &'a dyn Api,
    pub journal: &'a Journal,
    pub step_id: &'static str,
}

impl StepCtx<'_> {
    /// Records a change before it is made, so a crash between the call and
    /// the record cannot leave a change nobody undoes. Drop it with
    /// `forget` when the call fails.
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
        match self.api.get_opt(url).await {
            Err(e) if e.to_string().contains("MissingSubscriptionRegistration") => Ok(None),
            other => other.map_err(|e| e.to_string()),
        }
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
    /// DNS records the user adds for this step, with what public DNS shows now.
    async fn records(&self, _ctx: &StepCtx<'_>) -> Vec<juice::DnsRecord> {
        Vec::new()
    }
    /// What the step asks while it waits for the user, when not a portal task.
    fn waiting_text(&self) -> Option<&'static str> {
        None
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedStep {
    pub info: StepInfo,
    pub inspection: Inspection,
    pub state: StepState,
    /// The operator's confirmation is the verification (no API can see it).
    pub self_attested: bool,
    /// Click-by-click portal instructions, for the parts with no API.
    pub guide: Vec<guides::GuideItem>,
    /// Queries to paste into Defender advanced hunting to watch this step.
    pub queries: Vec<hunting::HuntingQuery>,
    /// What the last run said about this step (why it failed, what it waits for).
    pub message: String,
    /// Where the change lands: "tenant" (Microsoft 365) or "azure" (the subscription).
    pub scope: &'static str,
    /// A setting of the whole tenant, not only the lab: Dehydrate asks before it undoes it.
    pub tenant_wide: bool,
    /// What a run does here, for the before-and-after summary.
    pub effect: Effect,
    /// DNS records to add at your own DNS provider, with their state now.
    pub records: Vec<juice::DnsRecord>,
}

/// What hydrating does to one step's part of the tenant or subscription.
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    /// There before the lab: used as it is, not changed.
    Reused,
    /// Made or checked by an earlier run of this lab, and still in place.
    Built,
    /// Off in Lab options: the run does nothing here.
    Skipped,
    /// The run makes it for the lab; Dehydrate removes it.
    Create,
    /// The run changes a setting of the whole tenant; Dehydrate asks to undo or keep it.
    TenantWide,
    /// A task for you in a Microsoft portal, with the steps shown in the app.
    You,
    /// Cannot go ahead until its reason is fixed.
    Blocked,
    /// Waits for a blocked step.
    Waits,
}

/// Steps whose change lands in the Azure subscription: the lab resource
/// group and what is in it, or (Entra logs) a setting whose data and cost
/// land there. Every other step changes the Microsoft 365 tenant.
pub const AZURE_STEPS: &[&str] = &[
    "resource-group", "log-analytics", "entra-diagnostics", "budget", "azure-roles", "session-host", "sentinel",
    "foundry-account", "foundry-project", "foundry-model", "foundry-access", "foundry-agent",
    "mcp-server", "mcp-gateway", "mcp-agent-tool", "juice-shop", "juice-dns", "juice-domain",
    "scenario-cloud", "scenario-defender", "scenario-signals",
];

/// Evidence of a step that Lab options turned off.
pub fn skipped_by_options(evidence: &str) -> bool {
    evidence.contains("skipped by choice") || evidence.starts_with("Not chosen")
}

/// The steps done by building something: done, and not because the lab's
/// options left them out.
fn built_steps(journal: &Journal, lab_id: &str) -> Result<Vec<String>, String> {
    Ok(journal.steps(lab_id)?.into_iter().filter(|r| r.state == StepState::Done && !skipped_by_options(&r.message)).map(|r| r.step_id).collect())
}

/// What a run does to this step, from what the plan read found.
pub fn effect_of(info: &StepInfo, inspection: &Inspection, state: &StepState) -> Effect {
    match inspection {
        Inspection::Done { evidence } if skipped_by_options(evidence) => Effect::Skipped,
        Inspection::Done { .. } if *state == StepState::Done => Effect::Built,
        Inspection::Done { .. } => Effect::Reused,
        Inspection::Blocked { reason } if reason.starts_with("Waits for") => Effect::Waits,
        Inspection::Blocked { .. } => Effect::Blocked,
        Inspection::Needed { .. } if info.mode == StepMode::Guided || *state == StepState::WaitingForUser => Effect::You,
        Inspection::Needed { .. } if TENANT_WIDE_STEPS.contains(&info.id) => Effect::TenantWide,
        Inspection::Needed { .. } => Effect::Create,
    }
}

/// The summary before a run, for the command line (the window draws its own
/// from the same `effect` of each step).
pub fn change_summary(plan: &[PlannedStep]) -> Vec<String> {
    let count = |scope: &str, effect: Effect| plan.iter().filter(|p| p.scope == scope && p.effect == effect).count();
    let mut lines = Vec::new();
    for (scope, name) in [("tenant", "Microsoft 365 tenant"), ("azure", "Azure subscription")] {
        let mut parts = vec![format!("{} new for the lab", count(scope, Effect::Create))];
        let wide = count(scope, Effect::TenantWide);
        if wide > 0 {
            parts.push(format!("{wide} tenant-wide setting(s) changed"));
        }
        let you = count(scope, Effect::You);
        if you > 0 {
            parts.push(format!("{you} portal task(s) for you"));
        }
        parts.push(format!("{} already there, used as is", count(scope, Effect::Reused) + count(scope, Effect::Built)));
        let skipped = count(scope, Effect::Skipped);
        if skipped > 0 {
            parts.push(format!("{skipped} off in Lab options"));
        }
        if scope == "azure" {
            let usd: u32 = remaining_cost(plan, &[]).iter().map(|(_, usd)| usd).sum();
            if usd > 0 {
                parts.push(format!("about US${usd} a month until you dehydrate"));
            }
        }
        lines.push(format!("CHANGES {name}: {}", parts.join(", ")));
    }
    let blocked = plan.iter().filter(|p| p.effect == Effect::Blocked).count();
    if blocked > 0 {
        let waits = plan.iter().filter(|p| p.effect == Effect::Waits).count();
        lines.push(format!("CHANGES blocked: {blocked} step(s) cannot start yet{}", if waits > 0 { format!(", {waits} more wait for them") } else { String::new() }));
    }
    lines.push("CHANGES deleted: nothing that was there before the lab".into());
    lines
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepUpdate {
    pub step_id: String,
    pub state: StepState,
    pub message: String,
}

/// An automatic step's apply returns an error starting with this when it
/// cannot make the change itself (a missing permission, a portal-only
/// switch). The engine then waits for the user instead of failing.
pub const NEEDS_PORTAL: &str = "NEEDS_PORTAL:";

/// The lab VM's first name (and Windows host name). Windows computer names
/// are limited to 15 characters.
pub fn default_vm_name(lab_id: &str) -> String {
    format!("e7lab-{lab_id}").chars().take(15).collect()
}

/// A step that a run found blocked for its own reason (a missing role or
/// license, Set up this tenant again) stays to do, with this before the
/// reason. It is your turn, not a failure: trying again changes nothing
/// until you fix the reason, and the steps that do not need it go on.
pub const BLOCKED: &str = "Blocked: ";

/// The steps a run left blocked, as (step id, reason).
pub fn blocked_steps(journal: &Journal, lab_id: &str) -> Result<Vec<(String, String)>, String> {
    Ok(journal
        .steps(lab_id)?
        .into_iter()
        .filter(|s| s.state == StepState::Pending)
        .filter_map(|s| s.message.strip_prefix(BLOCKED).map(|reason| (s.step_id.clone(), reason.to_owned())))
        .collect())
}

/// Inspect every step without changing anything.
pub async fn plan(lab: &LabContext, api: &dyn Api, journal: &Journal, catalog: &[Box<dyn Step>]) -> Result<Vec<PlannedStep>, String> {
    plan_with_progress(lab, api, journal, catalog, |_, _, _| {}).await
}

/// How long one step may take to read before the plan shows it as not read.
const INSPECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(45);

/// Reads every step at once (each is a few independent GETs), reporting
/// each one as it finishes, then applies the dependency rule in order.
pub async fn plan_with_progress<F>(lab: &LabContext, api: &dyn Api, journal: &Journal, catalog: &[Box<dyn Step>], progress: F) -> Result<Vec<PlannedStep>, String>
where
    F: Fn(usize, usize, &str) + Sync,
{
    let total = catalog.len();
    let checked = std::sync::atomic::AtomicUsize::new(0);
    let reads = futures_util::future::join_all(catalog.iter().map(|step| {
        let (checked, progress) = (&checked, &progress);
        async move {
            let info = step.info();
            let ctx = StepCtx { lab, api, journal, step_id: info.id };
            let limit = step.inspect_timeout();
            let result = match tokio::time::timeout(limit, step.inspect(&ctx)).await {
                Ok(result) => result,
                Err(_) => Err(format!(
                    "Reading this step did not finish within {} seconds (Microsoft throttling a busy tenant, a slow network or a slow PowerShell module). Choose Re-check; Continue hydrating also reads it again.",
                    limit.as_secs()
                )),
            };
            let records = if result.is_ok() { step.records(&ctx).await } else { Vec::new() };
            let n = checked.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            progress(n, total, info.title);
            (result, records)
        }
    }))
    .await;

    // Nothing holds the lab, yet a step says it is running: the app stopped.
    if crate::lablock::holder(&lab.lab_id).is_none() {
        mark_interrupted(journal, &lab.lab_id)?;
    }
    let journal_messages: std::collections::HashMap<String, String> =
        journal.steps(&lab.lab_id)?.into_iter().map(|r| (r.step_id, r.message)).collect();
    // The lab's VMs (name start, build time), for the advanced hunting queries.
    let vms = if lab.options.include_vm { Some(hunting::LabVms::of(journal, &lab.lab_id)?) } else { None };
    let mut planned: Vec<PlannedStep> = Vec::new();
    // Steps whose read failed this time: not a real block, so the steps after
    // them stay "next in line" and keep counting in the cost the user accepts.
    let mut unread: Vec<&str> = Vec::new();
    for (step, (read, records)) in catalog.iter().zip(reads) {
        let info = step.info();
        let mut state = journal.step_state(&lab.lab_id, info.id)?;
        let deps: Vec<&PlannedStep> = info.depends_on.iter().filter_map(|dep| planned.iter().find(|p| p.info.id == *dep)).collect();
        let blocked_dep = deps.iter().find(|p| matches!(p.inspection, Inspection::Blocked { .. }) && !unread.contains(&p.info.id));
        let pending_dep = deps.iter().find(|p| !matches!(p.inspection, Inspection::Done { .. }));
        let read = match read {
            Ok(inspection) => inspection,
            // A step whose inputs come from an earlier step can't be
            // inspected until that step has run; show it as needed.
            Err(e) if e.starts_with("Missing lab value") => Inspection::Needed { changes: vec![info.title.to_owned()] },
            // Read while planning: the button beside a blocked step is Re-check.
            Err(e) => {
                unread.push(info.id);
                Inspection::Blocked { reason: summarize_error(&e).replace("choose Continue hydrating", "choose Re-check") }
            }
        };
        let inspection = match (blocked_dep, pending_dep, read) {
            (_, _, done @ Inspection::Done { .. }) => done,
            (Some(dep), _, _) => Inspection::Blocked { reason: format!("Waits for '{}'.", dep.info.title) },
            // An earlier step still has to run: this one is simply next in line,
            // never "your turn" and never an error yet.
            (None, Some(dep), _) => {
                if matches!(state, StepState::WaitingForUser | StepState::Failed) {
                    state = StepState::Pending;
                }
                Inspection::Needed { changes: vec![format!("Runs after '{}'", dep.info.title)] }
            }
            (None, None, read) => read,
        };
        // A portal task the user has finished since: the tenant shows it, so
        // the step is done (the user's word is needed only where Microsoft
        // offers no way to check).
        // The same for a step that failed or was cut off but is in place now.
        if matches!(state, StepState::WaitingForUser | StepState::Failed) && matches!(inspection, Inspection::Done { .. }) && !step.self_attested() {
            state = StepState::Done;
        }
        // The pre-flight checks again on every read: passed before is not passed now.
        if info.id == preflight::STEP_ID && matches!(inspection, Inspection::Blocked { .. }) && state == StepState::Done {
            state = StepState::Pending;
        }
        let guide = guides::for_step(info.id);
        let queries = hunting::for_step(info.id, vms.as_ref());
        // Built once, but the tenant no longer matches: show it as to do
        // again, with what changed, instead of a stale "done".
        let changed = state == StepState::Done && matches!(inspection, Inspection::Needed { .. });
        if changed {
            state = StepState::Pending;
        }
        let message = match state {
            StepState::Failed | StepState::WaitingForUser | StepState::Running => readable_message(journal_messages.get(info.id).map(String::as_str).unwrap_or_default()),
            StepState::Pending if changed => match &inspection {
                Inspection::Needed { changes } => format!("Changed since it was built: {}. Continue hydrating puts it right.", changes.join("; ")),
                _ => String::new(),
            },
            _ => String::new(),
        };
        let effect = effect_of(&info, &inspection, &state);
        let (scope, tenant_wide) = (if AZURE_STEPS.contains(&info.id) { "azure" } else { "tenant" }, TENANT_WIDE_STEPS.contains(&info.id));
        // The price shown beside the step is the one its plan states (the
        // scenario's server size decides it), else the one it was built at.
        let mut info = info;
        if let Some(cost) = planned_cost(&inspection) {
            info.est_monthly_usd = cost;
        } else if info.id == scenarios::CLOUD_STEP {
            if let Some(size) = journal.output(&lab.lab_id, scenarios::SIZE_KEY)? {
                info.est_monthly_usd = scenarios::monthly_usd(&size);
            }
        }
        planned.push(PlannedStep { info, inspection, state, self_attested: step.self_attested(), guide, queries, message, scope, tenant_wide, effect, records });
    }
    Ok(planned)
}

const INTERRUPTED: &str = "Interrupted: the app closed while this step ran. Choose Continue hydrating: it checks what already exists first, so nothing is made twice.";

/// Steps left "running" by an app that stopped mid-step become failed, so
/// they are retried instead of showing "Applying…" for ever.
pub fn mark_interrupted(journal: &Journal, lab_id: &str) -> Result<(), String> {
    for record in journal.steps(lab_id)? {
        if record.state == StepState::Running {
            journal.set_step(lab_id, &record.step_id, StepState::Failed, INTERRUPTED)?;
        }
    }
    Ok(())
}

/// A stored step message as the user should read it.
/// A cleanup failure as the user should read it: Microsoft's answer in one
/// sentence, naming the button that runs the cleanup again.
pub fn cleanup_reason(error: &str, again: &str) -> String {
    // "Dehydrate again" too: Save cost and Remove leftovers name their own retry.
    readable_message(error).replace("Continue hydrating", again).replace("Dehydrate lab again", again).replace("Dehydrate again", again)
}

pub fn readable_message(message: &str) -> String {
    if message.contains("hostname is already used") {
        return "The VM could not join Entra: Entra still holds a device with its name from an earlier build. Choose Continue hydrating: the app replaces the VM under a new name.".into();
    }
    if api_failure(message).is_some() || (message.contains(" returned ") && message.contains('{')) {
        return summarize_error(message);
    }
    message.to_owned()
}

/// A Microsoft API failure as the API client words it:
/// "<METHOD> <path> returned <status> (<code>): <message>", maybe after the
/// caller's own words and "Permission required: " or "Not found: ".
/// Gives (the caller's words, status, code, message).
fn api_failure(error: &str) -> Option<(&str, u16, &str, &str)> {
    let at = ["GET /", "POST /", "PUT /", "PATCH /", "DELETE /"].iter().filter_map(|m| error.find(m)).min()?;
    let rest = &error[at..];
    let returned = rest.find(" returned ")?;
    let after = &rest[returned + " returned ".len()..];
    let status: u16 = after.get(..3)?.parse().ok().filter(|code| (100..600).contains(code))?;
    let mut tail = &after[3..];
    let mut code = "";
    if let Some(inner) = tail.strip_prefix(" (") {
        let close = inner.find(')')?;
        code = &inner[..close];
        tail = &inner[close + 1..];
    }
    let message = tail.strip_prefix(':').unwrap_or(tail).trim();
    let before = error[..at].trim_end();
    let before = before.strip_suffix("Permission required:").or_else(|| before.strip_suffix("Not found:")).unwrap_or(before).trim_end();
    Some((before, status, code, message))
}

/// 403 codes that mean the account or the lab app lacks a permission.
const PERMISSION_CODES: [&str; 6] = ["Authorization_RequestDenied", "AuthorizationFailed", "Forbidden", "accessDenied", "InsufficientPermissions", "LinkedAuthorizationFailed"];

/// The first sentence of a Microsoft message, at most 220 characters.
fn first_sentence(message: &str) -> String {
    let first: String = message.split(". ").next().unwrap_or(message).chars().take(220).collect();
    first.trim_end_matches('.').trim().to_owned()
}

/// One readable sentence from an API error, without URLs, paths or JSON,
/// and with the next action for a refused sign-in, a missing permission or
/// throttling.
pub fn summarize_error(error: &str) -> String {
    if let Some((before, status, code, message)) = api_failure(error) {
        // An older record kept Microsoft's JSON answer whole.
        let message = match message.find("\"message\":\"") {
            Some(at) if message.starts_with('{') => message[at + 11..].split('"').next().unwrap_or(message),
            _ => message,
        };
        let (core, details) = match message.split_once(" Details: ") {
            Some((core, details)) => (core, Some(details)),
            None => (message, None),
        };
        let first = first_sentence(core);
        let what = if first.is_empty() { if code.is_empty() { String::new() } else { format!(" ({code})") } } else { format!(": {first}") };
        // Only these 403s mean a missing permission: others (an Azure Policy
        // deny, a disabled subscription, Conditional Access) need what
        // Microsoft says, Details included.
        let permission = status == 403 && code != crate::api::NOT_FROM_MICROSOFT && (code.is_empty() || PERMISSION_CODES.iter().any(|c| c.eq_ignore_ascii_case(code)));
        // The API layer adds its advice once it has tried again; an older
        // record carries only Microsoft's words.
        let busy = status == 409 && (error.contains(crate::api::BUSY_ADVICE) || crate::api::busy_conflict(409, message));
        let mut text = match status {
            // A proxy's page: the client words it with what to do.
            _ if code == crate::api::NOT_FROM_MICROSOFT => core.to_owned(),
            // The client already words a refused token with what to do.
            401 if code == "SignInRejected" => message.to_owned(),
            401 => format!("Microsoft refused the sign-in (401){what}. Choose Sign in again on Connect, then Continue hydrating."),
            // Azure's own refusal: Global Administrator is not an Azure role,
            // and setting up the tenant again does not change it.
            403 if ["AuthorizationFailed", "LinkedAuthorizationFailed"].iter().any(|c| c.eq_ignore_ascii_case(code)) => format!(
                "Microsoft refused this (403){what}. Your account may not do this in the Azure subscription: Global Administrator is not enough for Azure, you need the Owner role on the subscription. Ask a subscription Owner to add you (Azure portal > Subscriptions > the lab subscription > Access control (IAM) > Add role assignment > Owner), then choose Continue hydrating."
            ),
            403 if permission => format!("Microsoft refused this (403){what}. Your account or the lab app lacks a permission: check that your account holds the roles the step names, or choose Set up this tenant again on Connect, then Continue hydrating."),
            403 if first.is_empty() => format!("Microsoft refused this (403, {code})."),
            403 => format!("Microsoft refused this (403, {code}): {first}."),
            429 => "Microsoft is throttling requests to this tenant (429): wait a few minutes, then choose Continue hydrating.".to_owned(),
            409 if busy => {
                "Microsoft answered 409 because it was still busy with other changes in this tenant, after the app tried again for a few minutes: wait a few minutes, then choose Continue hydrating.".to_owned()
            }
            _ => format!("Microsoft answered {status}{what}."),
        };
        if let Some(details) = details.filter(|_| !([401, 429].contains(&status) || permission || busy)) {
            let details: String = details.chars().take(240).collect();
            text = format!("{} Details: {}", text, details.trim_end_matches('.'));
            text.push('.');
        }
        return if before.is_empty() { text } else { format!("{} {text}", before.trim_end_matches(':')) };
    }
    // Not an API failure and no JSON: already the app's own words, with the next step.
    if !error.contains("\"message\":\"") && !error.contains(" returned ") {
        return error.to_owned();
    }
    let message = error
        .find("\"message\":\"")
        .map(|at| &error[at + 11..])
        .and_then(|rest| rest.split('"').next())
        .unwrap_or(error);
    let status = ["400", "401", "403", "404", "409", "429", "500", "503"].iter().find(|code| error.contains(&format!("returned {code}")));
    let first = first_sentence(message);
    match status {
        Some(code) if first != error => format!("Microsoft answered {code}: {first}."),
        _ => format!("{first}."),
    }
}

/// Run steps in catalog order. A step that fails stops only the steps that
/// depend on it; the others go on, and the run ends with every failure. A step that
/// needs the user (a portal step, or one blocked by a missing role or license)
/// does not stop the run and is not a failure: steps that do not depend on it go
/// on, and those that do wait for it. Safe to call again: finished steps are
/// re-inspected and skipped, so a second run creates no duplicates.
pub async fn hydrate<F>(lab: &LabContext, api: &dyn Api, journal: &Journal, catalog: &[Box<dyn Step>], selected: &[String], mut notify: F) -> Result<(), String>
where
    F: FnMut(StepUpdate) + Send,
{
    // This run holds the lab: a step still marked running was cut off.
    // A stop asked for while the run was getting ready (sign-in, run mark)
    // still counts: the caller clears old requests when it takes the lab.
    mark_interrupted(journal, &lab.lab_id)?;
    let result = hydrate_steps(lab, api, journal, catalog, selected, &mut notify).await;
    // The run has stopped: the list below is written in full.
    stop::clear(&lab.lab_id);
    // Grants that carry no mark of their own go on the lab's list in the
    // tenant, so Dehydrate on another computer can find them.
    match ledger::remember(&lab.lab_id, api, journal).await {
        Ok(Some(note)) | Err(note) => activity::note(&lab.lab_id, "", &note),
        Ok(None) => {}
    }
    result
}

async fn hydrate_steps<F>(lab: &LabContext, api: &dyn Api, journal: &Journal, catalog: &[Box<dyn Step>], selected: &[String], notify: &mut F) -> Result<(), String>
where
    F: FnMut(StepUpdate) + Send,
{
    // A failed step stops only the steps that depend on it; the rest go on.
    let mut failures: Vec<String> = Vec::new();
    for step in catalog {
        let info = step.info();
        if !selected.is_empty() && !selected.iter().any(|s| s == info.id) {
            continue;
        }
        stop::check(&lab.lab_id, &format!("'{}'", info.title))?;
        let ctx = StepCtx { lab, api, journal, step_id: info.id };
        let mut update = |state: StepState, message: String| -> Result<(), String> {
            // A stop asked for mid-step leaves the step to build again, not failed.
            let state = if state == StepState::Failed && stop::is_stopped(&message) { StepState::Pending } else { state };
            journal.set_step(&lab.lab_id, info.id, state.clone(), &message)?;
            notify(StepUpdate { step_id: info.id.into(), state, message });
            Ok(())
        };
        let mut waiting_on = None;
        for dep in info.depends_on {
            if (selected.is_empty() || selected.iter().any(|s| s == dep)) && journal.step_state(&lab.lab_id, dep)? != StepState::Done {
                waiting_on = Some(*dep);
                break;
            }
        }
        if let Some(dep) = waiting_on {
            // Its prerequisite needs the user (or is not built yet): skip it, go on with the rest.
            // A step already built stays Done: it is not undone because something before it now waits.
            if journal.step_state(&lab.lab_id, info.id)? != StepState::Done {
                let title = catalog.iter().map(|s| s.info()).find(|i| i.id == dep).map_or(dep, |i| i.title);
                update(StepState::Pending, format!("Runs after '{title}'. Once that step is done, choose Continue hydrating to build it."))?;
            }
            continue;
        }
        let was = journal.step_state(&lab.lab_id, info.id)?;
        update(StepState::Running, "Checking current state…".into())?;
        let inspection = match step.inspect(&ctx).await {
            Ok(i) => i,
            Err(e) if e.starts_with("Missing lab value") => Inspection::Needed { changes: vec![] },
            Err(e) => {
                // A step built before stays built: only this check failed.
                if was == StepState::Done && !stop::is_stopped(&e) {
                    update(StepState::Done, format!("Built; could not check it again just now: {}", readable_message(&e)))?;
                } else {
                    update(StepState::Failed, e.clone())?;
                }
                if stop::is_stopped(&e) {
                    return Err(e);
                }
                if let Some(lost) = run_wide(&e, info.title) {
                    return Err(lost);
                }
                if was != StepState::Done {
                    failures.push(format!("{}: {}", info.title, readable_message(&e)));
                }
                continue;
            }
        };
        match inspection {
            Inspection::Done { evidence } => {
                if let Err(e) = step.found_done(&ctx, &evidence).await {
                    ctx.note(format!("Could not note this step as seen done ({e}); it is checked again next time."));
                }
                update(StepState::Done, evidence)?;
                continue;
            }
            Inspection::Blocked { reason } => {
                // Your turn, not a failure: the step stays to do with its reason,
                // and only the steps that need it wait.
                update(StepState::Pending, format!("{BLOCKED}{reason}"))?;
                // The pre-flight comes first: nothing has changed yet, and
                // nothing should while it is blocked.
                if info.id == preflight::STEP_ID {
                    return Err(reason);
                }
                continue;
            }
            Inspection::Needed { .. } => {}
        }
        if info.mode == StepMode::Guided {
            if journal.step_state(&lab.lab_id, info.id)? != StepState::WaitingForUser {
                // Record once so dehydration can remind the user to reverse it.
                if let Err(e) = step.apply(&ctx).await {
                    update(StepState::Failed, e.clone())?;
                    if stop::is_stopped(&e) {
                        return Err(e);
                    }
                    failures.push(format!("{}: {}", info.title, readable_message(&e)));
                    continue;
                }
            }
            let ask = if let Some(ask) = step.waiting_text() {
                ask
            } else if step.self_attested() {
                "Do this in the portal (the steps are below), then choose I've done it: Microsoft offers no way for the app to check it."
            } else {
                "Do this in the portal (the steps are below). The app checks every 20 seconds and marks it done by itself; then choose Continue hydrating for the steps that wait for it. Check now checks at once."
            };
            update(StepState::WaitingForUser, ask.into())?;
            continue;
        }
        update(StepState::Running, "Applying…".into())?;
        let applied = match step.apply(&ctx).await {
            Ok(message) => message,
            Err(e) if e.starts_with(NEEDS_PORTAL) => {
                update(StepState::WaitingForUser, e[NEEDS_PORTAL.len()..].trim().to_owned())?;
                continue;
            }
            Err(e) => {
                update(StepState::Failed, e.clone())?;
                if stop::is_stopped(&e) {
                    return Err(e);
                }
                if let Some(lost) = run_wide(&e, info.title) {
                    return Err(lost);
                }
                failures.push(format!("{}: {}", info.title, readable_message(&e)));
                continue;
            }
        };
        update(StepState::Running, format!("{applied} Verifying…"))?;
        let verified = match verify_with_retry(step.as_ref(), &ctx).await {
            Ok(v) => v,
            Err(e) => {
                update(StepState::Failed, e.clone())?;
                if stop::is_stopped(&e) {
                    return Err(e);
                }
                failures.push(format!("{}: {}", info.title, readable_message(&e)));
                continue;
            }
        };
        if verified {
            update(StepState::Done, applied)?;
        } else {
            let message = format!("{applied} Microsoft accepted the change but does not show it yet. Choose Continue hydrating in a few minutes to check again.");
            update(StepState::Failed, message.clone())?;
            failures.push(format!("{}: {message}", info.title));
        }
    }
    match failures.len() {
        0 => Ok(()),
        1 => Err(failures.remove(0)),
        n => Err(format!("{n} steps failed (the others went on): {}", failures.join(" | "))),
    }
}

/// A failure that every step after it would hit too: the network is gone or
/// the sign-in ended. The run stops at once with one message instead of
/// failing each remaining step in turn.
pub(crate) fn run_wide(error: &str, title: &str) -> Option<String> {
    access_lost(error).then(|| format!(
        "The network or your sign-in was lost at '{title}', so nothing after it was tried. Choose Continue hydrating once it is back (choose Sign in again on Connect if the app asks). {}",
        readable_message(error)
    ))
}

/// The network or the sign-in is gone: every further request would wait and
/// fail the same way. Only Microsoft sign-in (no address in the message) or
/// Microsoft Graph not answering means the network is gone. Any other
/// address (Azure behind a proxy the app cannot use, Exchange, a lab
/// resource's new name still reaching DNS) stops just its step; a real loss
/// shows at the next Graph call. The same for the sign-in: only Microsoft
/// Graph's ends everything. A sign-in that ended for Foundry, Azure or
/// Exchange fails just what needs it, so a Dehydrate still removes the rest
/// (the billable resource group among it).
pub(crate) fn access_lost(error: &str) -> bool {
    let unreachable = error.find("Microsoft could not be reached").is_some_and(|at| match error[at..].split_once(" at https://") {
        None => true,
        Some((_, host)) => host.starts_with("graph.microsoft.com") || host.starts_with("login.microsoftonline.com"),
    });
    unreachable
        || error.starts_with(crate::auth::NETWORK_PREFIX)
        || error.contains("You were signed out")
        || error.contains("Microsoft refused the sign-in token for https://graph.microsoft.com")
        || error.contains(&format!("{} for Microsoft Graph", crate::auth::SIGN_IN_AGAIN))
}

/// Why a removal pass stops before its next item: another computer took the
/// lab over, or (after `error`) the network or the sign-in was lost.
pub(crate) fn halt_reason(lab_id: &str, error: Option<&str>) -> Option<String> {
    if let Some(why) = stop::taken(lab_id) {
        return Some(why);
    }
    error.filter(|e| access_lost(e)).map(|e| format!("the network or your sign-in was lost ({})", readable_message(e).trim_end_matches('.')))
}

/// The residual for what a stopped removal pass did not try.
pub(crate) fn not_tried(why: &str, again: &str) -> Residual {
    Residual {
        label: "The rest of the lab's changes".into(),
        reason: format!("Not tried: {why}. They stay on the record: {again} once that is fixed, and it picks up from there."),
        portal_url: None,
    }
}

async fn verify_with_retry(step: &dyn Step, ctx: &StepCtx<'_>) -> Result<bool, String> {
    let deadline = tokio::time::Instant::now() + step.verify_timeout();
    let mut wait = Duration::from_secs(3);
    loop {
        if step.verify(ctx).await? {
            return Ok(true);
        }
        let now = tokio::time::Instant::now();
        if now >= deadline {
            return Ok(false);
        }
        // The last check falls on the deadline itself, not a full wait before it.
        stop::pause(&ctx.lab.lab_id, wait.min(deadline - now)).await?;
        wait = (wait * 2).min(Duration::from_secs(60));
    }
}

/// Check now (`done` false) or I've done it (`done` true) on a step that
/// waits for the user. Only "I've done it" records the user's word for steps
/// Microsoft offers no way to check.
pub async fn confirm_guided(lab: &LabContext, api: &dyn Api, journal: &Journal, step: &dyn Step, done: bool) -> Result<bool, String> {
    let info = step.info();
    let ctx = StepCtx { lab, api, journal, step_id: info.id };
    let state = journal.step_state(&lab.lab_id, info.id)?;
    if state != StepState::WaitingForUser {
        return Err(format!("'{}' is not waiting for you yet. Choose Continue hydrating first.", info.title));
    }
    if info.mode != StepMode::Guided {
        // A step the app builds handed you a portal task (or an access it
        // could not give itself): it is done once the tenant shows the result.
        // Continue hydrating then builds whatever is left.
        return match step.inspect(&ctx).await {
            Ok(Inspection::Done { evidence }) => {
                journal.set_step(&lab.lab_id, info.id, StepState::Done, &evidence)?;
                Ok(true)
            }
            Ok(_) => Ok(false),
            Err(e) => Err(readable_message(&e)),
        };
    }
    if done && step.self_attested() {
        secops::attest(&ctx)?;
    }
    let ok = step.verify(&ctx).await?;
    if ok {
        journal.set_step(&lab.lab_id, info.id, StepState::Done, if step.self_attested() { "Confirmed by you." } else { "Verified." })?;
    } else {
        // Keep the step's own instruction: it is what the user must do.
        let current = journal.steps(&lab.lab_id)?.into_iter().find(|r| r.step_id == info.id);
        let keep = current.as_ref().is_some_and(|r| r.state == StepState::WaitingForUser && !r.message.is_empty());
        if !keep {
            journal.set_step(&lab.lab_id, info.id, StepState::WaitingForUser, "Not visible yet. Finish the steps below; the app checks again every 20 seconds, or choose Check now in a few minutes.")?;
        }
    }
    Ok(ok)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Residual {
    pub label: String,
    pub reason: String,
    pub portal_url: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DehydrateReport {
    pub removed: Vec<String>,
    pub residuals: Vec<Residual>,
}

/// Where the last Dehydrate's count of items it could not remove is kept,
/// so Remove the tenant setup waits for a clean one, in any window or the
/// command line.
pub const NOT_REMOVED_KEY: &str = "lastDehydrateNotRemoved";

/// How many items a cleanup could not remove (not what was kept, left as is,
/// only a portal can undo, or a billing line): what makes it "Not clean".
pub fn not_removed(report: &DehydrateReport) -> usize {
    report
        .residuals
        .iter()
        .filter(|r| r.portal_url.is_none() || r.reason == DEVICE_DELETE_REFUSED)
        .filter(|r| !(r.reason.starts_with("Kept:") || r.reason.starts_with("Left as is") || r.reason.starts_with("Still costs money") || r.label.starts_with("Billing check:")))
        .count()
}

/// Preview of what dehydration would do, newest change first.
pub fn dehydrate_preview(journal: &Journal, lab_id: &str) -> Result<Vec<journal::Entry>, String> {
    let mut entries = journal.open_entries(lab_id)?;
    entries.reverse();
    Ok(entries)
}

/// Steps still to build that cost money every month, as (title, US$):
/// everything not done, except steps only waiting for another step. A plan
/// line "Cost: about US$<n> a month ..." gives the price for this tenant
/// (the Perception scenario's server size); else the step's estimate.
pub fn remaining_cost(plan: &[PlannedStep], only: &[String]) -> Vec<(String, u32)> {
    plan.iter()
        .filter(|p| only.is_empty() || only.iter().any(|o| o == p.info.id))
        .filter(|p| p.info.est_monthly_usd > 0)
        .filter(|p| match &p.inspection {
            Inspection::Done { .. } => false,
            Inspection::Blocked { reason } => !reason.starts_with("Waits for"),
            Inspection::Needed { .. } => true,
        })
        .map(|p| (p.info.title.to_owned(), planned_cost(&p.inspection).unwrap_or(p.info.est_monthly_usd)))
        .collect()
}

/// The monthly price a plan line states ("Cost: about US$75 a month…").
fn planned_cost(inspection: &Inspection) -> Option<u32> {
    let Inspection::Needed { changes } = inspection else { return None };
    changes.iter().find_map(|c| {
        let rest = c.strip_prefix("Cost:")?.trim_start().strip_prefix("about US$")?;
        rest.split(|ch: char| !ch.is_ascii_digit()).next()?.parse::<u32>().ok().filter(|_| rest.contains(" a month"))
    })
}

/// Steps whose resources cost money every month. "Remove billable resources
/// only" undoes just these, keeps everything else (identities, groups,
/// policies, Defender and Intune configuration) so the lab can be rebuilt
/// later by hydrating again. The weather server and its AI gateway live in
/// the resource group: they are listed so Save cost names them and the next
/// Hydrate rebuilds them, instead of showing them as done.
pub const BILLABLE_STEPS: &[&str] = &[
    "session-host", "intune-enrollment", "sentinel", "entra-diagnostics", "log-analytics", "budget",
    "mcp-agent-tool", "mcp-gateway", "mcp-server", "juice-domain", "juice-shop",
    "foundry-agent", "foundry-access", "foundry-model", "foundry-project", "foundry-account", "resource-group",
    "scenario-cloud", "scenario-defender",
];

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BillableItem {
    pub label: String,
    pub step_id: String,
    /// Estimated monthly saving of the step this item belongs to (first item only).
    pub monthly_usd: u32,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BillablePreview {
    pub items: Vec<BillableItem>,
    /// Personas that hold a license the lab assigned.
    pub licensed_personas: usize,
    pub monthly_usd: u32,
}

pub fn billable_preview(journal: &Journal, lab_id: &str, catalog: &[Box<dyn Step>], licensed_personas: usize) -> Result<BillablePreview, String> {
    let mut items = vec![];
    let mut counted: Vec<String> = vec![];
    // The Perception scenario's price follows the server size it was built as.
    let scenario_size = journal.output(lab_id, scenarios::SIZE_KEY)?;
    let estimate = |info: StepInfo| match (&scenario_size, info.id) {
        (Some(size), scenarios::CLOUD_STEP) => scenarios::monthly_usd(size),
        _ => info.est_monthly_usd,
    };
    for entry in dehydrate_preview(journal, lab_id)? {
        if !BILLABLE_STEPS.contains(&entry.step_id.as_str()) {
            continue;
        }
        let first = !counted.contains(&entry.step_id);
        let cost = if first { catalog.iter().find(|s| s.info().id == entry.step_id).map_or(0, |s| estimate(s.info())) } else { 0 };
        counted.push(entry.step_id.clone());
        items.push(BillableItem { label: entry.change.label().to_owned(), step_id: entry.step_id, monthly_usd: cost });
    }
    // Resources deployed inside the resource group (the VM, its disk and
    // network) have no entry of their own; they go with the group, so they
    // count only while the group is on record. A step done because it was
    // not chosen built nothing, and the Defender plans are a subscription
    // setting, never deleted with a group.
    if counted.iter().any(|c| c == "resource-group") {
        let built = built_steps(journal, lab_id)?;
        for step in catalog.iter().map(|s| s.info()).filter(|i| BILLABLE_STEPS.contains(&i.id) && !counted.iter().any(|c| c == i.id) && i.id != scenarios::PLANS_STEP) {
            if built.iter().any(|b| b == step.id) && step.est_monthly_usd > 0 {
                items.push(BillableItem { label: format!("{} (deleted with the resource group)", step.title), step_id: step.id.into(), monthly_usd: estimate(step.clone()) });
            }
        }
    }
    let monthly_usd = items.iter().map(|i| i.monthly_usd).sum();
    Ok(BillablePreview { items, licensed_personas, monthly_usd })
}

/// Undo only the billable resources (newest first) and optionally take the
/// lab's licenses back from the personas. Tenant configuration stays.
/// Affected steps go back to Pending so the next hydrate rebuilds them.
pub async fn remove_billable<F>(lab: &LabContext, api: &dyn Api, journal: &Journal, persona_user_ids: &[String], mut notify: F) -> Result<DehydrateReport, String>
where
    F: FnMut(String) + Send,
{
    let mut report = DehydrateReport { removed: vec![], residuals: vec![] };
    let mut halted = None;
    let mut pending = vec![];
    // Settings put back here leave the lab's list in the tenant, which stays
    // with the lab group for the next Hydrate.
    let mut put_back: Vec<String> = vec![];
    for entry in dehydrate_preview(journal, &lab.lab_id)?.into_iter().filter(|e| BILLABLE_STEPS.contains(&e.step_id.as_str())) {
        if let Some(other) = still_used_by(lab, journal, &entry)? {
            report.residuals.push(Residual { label: entry.change.label().to_owned(), reason: format!("Kept: lab {other} still uses it. Save cost or Dehydrate of lab {other} turns it off."), portal_url: None });
            continue;
        }
        if let Some(why) = halt_reason(&lab.lab_id, None) {
            halted = Some(why);
            break;
        }
        let label = entry.change.label().to_owned();
        notify(format!("Removing {label}…"));
        let outcome = undo(api, Some(&lab.lab_id), &entry.change, true).await;
        note_undo(journal, &lab.lab_id, entry.id, outcome.is_err())?;
        match outcome {
            Ok(UndoOutcome::Removed) => {
                journal.mark_undone(entry.id)?;
                put_back.extend(ledger::key_of(&entry));
                report.removed.push(label);
            }
            Ok(UndoOutcome::Deleting(url)) => {
                notify(format!("Azure is deleting {label}; the app checks it again at the end."));
                pending.push(PendingDelete { entry_id: entry.id, step_id: entry.step_id.clone(), label, url });
            }
            Ok(UndoOutcome::Drifted(reason)) => {
                journal.mark_undone(entry.id)?;
                report.residuals.push(Residual { label, reason, portal_url: None });
            }
            Ok(UndoOutcome::Manual(hint, portal)) => {
                journal.mark_undone(entry.id)?;
                report.residuals.push(Residual { label, reason: hint, portal_url: Some(portal) });
            }
            // A stale Entra device record costs nothing. Deleting it needs the
            // lab app's Directory.AccessAsUser.All permission (added in 1.0.8)
            // and a device admin role. Kept open: the next run retries.
            Err(e) if device_delete_refused(&e) => {
                report.residuals.push(Residual { label, reason: DEVICE_DELETE_REFUSED.into(), portal_url: Some(ENTRA_DEVICES.into()) });
            }
            Err(e) => {
                crate::activitylog::write(&lab.lab_id, "error", &entry.step_id, &format!("Save cost: could not remove {label}: {e}"));
                report.residuals.push(Residual { label, reason: cleanup_reason(&e, "Remove billable resources again"), portal_url: None });
                if let Some(why) = halt_reason(&lab.lab_id, Some(&e)) {
                    halted = Some(why);
                    break;
                }
            }
        }
    }
    settle_deletes(&lab.lab_id, api, journal, pending, &mut report, &mut notify, "Choose Save cost again in 15 minutes to confirm it is gone.").await?;
    if let Err(e) = ledger::forget(&lab.lab_id, api, journal, &put_back).await {
        crate::activitylog::write(&lab.lab_id, "error", "", &e);
    }
    if let Some(why) = &halted {
        crate::activitylog::note(&lab.lab_id, "", &format!("Save cost stopped: {why}."));
        report.residuals.push(not_tried(why, "Choose Save cost again"));
    }
    // The workspace goes with the resource group: the portal reminders that
    // belong to it (disconnect it from the Defender portal) are shown now, and
    // closed only once nothing billable of the lab is left open.
    let billable_left = dehydrate_preview(journal, &lab.lab_id)?.iter().any(|e| BILLABLE_STEPS.contains(&e.step_id.as_str()));
    for entry in dehydrate_preview(journal, &lab.lab_id)?.into_iter().filter(|e| e.step_id == "defender-portal") {
        if let Change::Manual { label, portal_url, .. } = &entry.change {
            if !billable_left {
                journal.mark_undone(entry.id)?;
            }
            report.residuals.push(Residual { label: label.clone(), reason: secops::DEFENDER_PORTAL_UNDO.into(), portal_url: Some(portal_url.clone()) });
        }
    }
    let sku = &lab.options.license_sku_id;
    // Personas are shared by name across labs in a tenant: keep their licenses
    // while another lab still has them assigned.
    // Licenses are shared only if another lab recorded the same persona users.
    let mut licenses_shared = false;
    for other in &lab.other_labs {
        let theirs = journal.outputs(&other.lab_id)?;
        if theirs.iter().any(|(key, value)| key.starts_with("user:") && persona_user_ids.iter().any(|id| id == value)) {
            licenses_shared = true;
        }
    }
    if licenses_shared && !persona_user_ids.is_empty() {
        report.residuals.push(Residual { label: "Persona licenses".into(), reason: "Kept: another lab in this tenant still uses these personas.".into(), portal_url: None });
    }
    if !licenses_shared && halted.is_none() {
        let mut returned_all = true;
        let mut returned_any = false;
        for id in persona_user_ids {
            // The licenses the lab gave this persona (also under an earlier
            // license option) and the one its options name now.
            let skus = licenses::to_take_back(journal, &lab.lab_id, id, sku)?;
            if skus.is_empty() {
                continue;
            }
            // Only a persona that holds one gives it back: a second Save
            // cost, or a persona that never got one, has nothing to return.
            let user = match api.get_opt(&format!("https://graph.microsoft.com/v1.0/users/{id}?$select=userPrincipalName,assignedLicenses")).await {
                Ok(Some(user)) => user,
                Ok(None) => continue,
                Err(e) => serde_json::json!({ "userPrincipalName": id, "readError": e.to_string() }),
            };
            let name = user.get("userPrincipalName").and_then(serde_json::Value::as_str).unwrap_or(id).to_owned();
            let held: Vec<&String> = if user.get("readError").is_some() { skus.iter().collect() } else { skus.iter().filter(|s| licenses::holds(&user, s)).collect() };
            if held.is_empty() {
                journal.delete_output(&lab.lab_id, &licenses::assigned_key(id))?;
                continue;
            }
            notify(format!("Returning the license of {name} to the pool…"));
            match api
                .call(Method::Post, &format!("https://graph.microsoft.com/v1.0/users/{id}/assignLicense"), Some(serde_json::json!({ "addLicenses": [], "removeLicenses": held })))
                .await
            {
                Ok(_) => {
                    journal.delete_output(&lab.lab_id, &licenses::assigned_key(id))?;
                    returned_any = true;
                    report.removed.push(format!("License of {name}"));
                }
                Err(e) => {
                    returned_all = false;
                    crate::activitylog::write(&lab.lab_id, "error", "licenses", &format!("Save cost: could not return the license of {name}: {e}"));
                    report.residuals.push(Residual { label: format!("License of {name}"), reason: cleanup_reason(&e.to_string(), "Remove billable resources again"), portal_url: None });
                }
            }
        }
        // The seats are free again: the licenses borrowed from sample users
        // go back to them now, before their mailboxes are at risk.
        if returned_all && !persona_user_ids.is_empty() {
            for entry in dehydrate_preview(journal, &lab.lab_id)?.into_iter().filter(|e| licenses::is_borrow(&e.change)) {
                let Change::Patched { url, prior, label, .. } = &entry.change else { continue };
                notify(format!("Giving back {label}…"));
                match licenses::give_back(api, url, prior, true).await {
                    Ok(UndoOutcome::Removed) => {
                        journal.mark_undone(entry.id)?;
                        report.removed.push(label.clone());
                    }
                    Ok(UndoOutcome::Drifted(reason)) | Ok(UndoOutcome::Manual(reason, _)) => {
                        journal.mark_undone(entry.id)?;
                        report.residuals.push(Residual { label: label.clone(), reason, portal_url: None });
                    }
                    Ok(UndoOutcome::Deleting(_)) => {}
                    Err(e) => report.residuals.push(Residual { label: label.clone(), reason: format!("Not given back: {e} Choose Save cost again; Microsoft deletes a mailbox about 30 days after its license is removed."), portal_url: None }),
                }
            }
        }
        if returned_any && returned_all {
            journal.set_step(&lab.lab_id, "licenses", StepState::Pending, "Licenses returned to save cost. Continue hydrating gives them back.")?;
        }
    }
    // A step is shown as removed only when nothing it recorded is still open.
    let still_open: Vec<String> = dehydrate_preview(journal, &lab.lab_id)?.into_iter().map(|e| e.step_id).collect();
    // What was learned about the old workspace does not hold for a new one.
    if !still_open.iter().any(|s| s == "resource-group") {
        for key in [secops::VERIFIED_KEY, "defenderPortalWorkspace"] {
            journal.delete_output(&lab.lab_id, key)?;
        }
    }
    // A step left out by the lab's options built nothing: it stays as it is.
    let built = built_steps(journal, &lab.lab_id)?;
    for step in BILLABLE_STEPS.iter().chain(["defender-portal"].iter()) {
        if built.iter().any(|b| b == step) && !still_open.iter().any(|s| s == step) {
            journal.set_step(&lab.lab_id, step, StepState::Pending, "Removed to save cost. Continue hydrating builds it again.")?;
        }
    }
    // Perception may have billed the lab subscription: read it again on the
    // next hydrate instead of trusting an earlier confirmation.
    journal.delete_output(&lab.lab_id, &secops::attested_key("perception"))?;
    if journal.step_state(&lab.lab_id, "perception")? == StepState::Done {
        journal.set_step(&lab.lab_id, "perception", StepState::Pending, "Check Perception billing again after saving cost.")?;
    }
    if halted.is_none() {
        check_agent_identity_gone(lab, api, journal, &mut report).await;
    }
    Ok(report)
}

/// The other lab in this tenant that still uses a tenant-wide object this lab
/// recorded: one whose same step is done, for a change that is not named after
/// this lab (personas, connectors, your roles; not rg-e7lab-<id>).
fn still_used_by(lab: &LabContext, journal: &Journal, entry: &journal::Entry) -> Result<Option<String>, String> {
    // Only tenant-wide settings can be shared: patches of tenant policies,
    // portal changes, and roles held by the operator. Objects a lab created
    // (users, groups, resources) are always its own.
    // Shared by step, not by kind of change: a portal-made EDR policy or the
    // workspace connection belong to one lab even though they are Manual.
    if !is_tenant_wide(entry) {
        return Ok(None);
    }
    // A setting of one Azure subscription (a Defender plan, a role on it)
    // is shared only by a lab that builds in that subscription.
    let subscription = subscription_of(entry);
    // Juice Shop's home serves the lab whose Juice Shop runs in it.
    let step = if entry.step_id == juice::HOME_STEP { "juice-shop" } else { entry.step_id.as_str() };
    for other in &lab.other_labs {
        let same_place = match (&subscription, other.subscription_id.as_str()) {
            (Some(sub), theirs) if !theirs.is_empty() => sub.eq_ignore_ascii_case(theirs),
            _ => true,
        };
        if same_place && journal.step_state(&other.lab_id, step)? == StepState::Done {
            return Ok(Some(other.lab_id.clone()));
        }
    }
    Ok(None)
}

/// Why the lab cannot move to subscription `new` yet, or None: its own
/// resources are still in the old one (`old`). Settings Dehydrate kept by
/// your choice do not count: each is undone at its own address later.
pub fn subscription_switch_blocker(journal: &Journal, lab_id: &str, old: &str, new: &str) -> Result<Option<String>, String> {
    if old.is_empty() || old.eq_ignore_ascii_case(new) {
        return Ok(None);
    }
    let labels: Vec<String> = journal
        .open_entries(lab_id)?
        .iter()
        .filter(|e| !is_tenant_wide(e) && subscription_of(e).is_some_and(|s| s.eq_ignore_ascii_case(old)))
        .map(|e| e.change.label().to_owned())
        .collect();
    Ok(match labels.as_slice() {
        [] => None,
        [one] => Some(format!("This lab still has {one} in subscription {old}. Dehydrate the lab before you switch subscriptions.")),
        many => Some(format!("This lab still has {} items in subscription {old}, such as {}. Dehydrate the lab before you switch subscriptions.", many.len(), many[..2].join(" and "))),
    })
}

/// The Azure subscription a recorded change is in, if it is in one.
fn subscription_of(entry: &journal::Entry) -> Option<String> {
    let url = match &entry.change {
        Change::Patched { url, .. } => url.as_str(),
        Change::Created { delete_url, .. } => delete_url.as_str(),
        Change::RoleAssigned { .. } | Change::Manual { .. } | Change::Pending { .. } => return None,
    };
    let rest = url.strip_prefix(crate::api::ARM)?.strip_prefix("/subscriptions/")?;
    rest.split(['/', '?']).next().filter(|s| !s.is_empty()).map(str::to_owned)
}

/// True when everything the lab still records is a tenant-wide change you
/// chose to keep: the lab's own objects are gone, so its setup can be
/// removed and the lab forgotten.
pub fn only_kept_left(journal: &Journal, lab_id: &str) -> Result<bool, String> {
    // Perception's reminder is never dropped while it may still bill.
    Ok(journal.open_entries(lab_id)?.iter().all(|e| is_tenant_wide(e) && e.step_id != "perception"))
}

/// Why the tenant setup cannot be removed yet, or None when it can.
pub fn setup_removal_blocker(journal: &Journal, lab_id: &str) -> Result<Option<String>, String> {
    if only_kept_left(journal, lab_id)? {
        return not_clean(journal, lab_id);
    }
    let open = journal.open_entries(lab_id)?;
    if open.iter().all(is_tenant_wide) {
        // Only Perception's reminder stands in the way.
        return Ok(Some("Perception pay-as-you-go is still on for this lab. Turn it off in the Defender portal (Perception > Settings), choose Dehydrate lab again so the app sees it is off, then remove the tenant setup.".into()));
    }
    Ok(Some("Dehydrate the lab first: this computer still records objects of the lab that are not removed yet.".into()))
}

/// Why the tenant setup must stay: the last Dehydrate left items it could
/// not remove, and removing the setup takes away the access that needs.
pub fn not_clean(journal: &Journal, lab_id: &str) -> Result<Option<String>, String> {
    Ok(match journal.output(lab_id, NOT_REMOVED_KEY)?.and_then(|n| n.parse::<usize>().ok()) {
        Some(n) if n > 0 => Some(format!("The last Dehydrate was not clean: {n} item(s) could not be removed. Dehydrate again until it ends clean; removing the tenant setup takes away the access that needs.")),
        _ => None,
    })
}

/// A change to a tenant setting (or your own roles) rather than an object
/// named for this lab.
pub fn is_tenant_wide(entry: &journal::Entry) -> bool {
    match &entry.change {
        // Perception's agents serve the whole tenant: their Graph permissions
        // and roles are offered as Undo or Leave like any tenant setting.
        // The Sentinel grant on the lab's own workspace is the lab's: it goes
        // with the workspace.
        Change::Created { delete_url, .. } if entry.step_id == "perception-agents" && delete_url.contains("/Microsoft.OperationalInsights/workspaces/") => false,
        Change::Created { .. } | Change::Pending { .. } if entry.step_id == "perception-agents" => true,
        // Juice Shop's home outlives the lab, so its address stays the same:
        // offered as Remove or Keep for next time, kept unless you choose.
        Change::Created { .. } if entry.step_id == juice::HOME_STEP => true,
        Change::Patched { .. } | Change::Manual { .. } => TENANT_WIDE_STEPS.contains(&entry.step_id.as_str()),
        Change::RoleAssigned { .. } => entry.step_id == "operator-roles",
        // The operator's subscription Owner serves every lab in that subscription.
        Change::Created { delete_url, .. } => entry.step_id == "operator-roles" && delete_url.contains("/Microsoft.Authorization/roleAssignments/"),
        // Objects named for this lab.
        Change::Pending { .. } => false,
    }
}

/// One tenant-wide change Dehydrate asks about: undo it, or leave it as is.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TenantWideItem {
    pub step_id: String,
    pub title: String,
    /// What else in the tenant it affects.
    pub affects: String,
    /// Whether it can cost money while it stays.
    pub billing: bool,
    /// What Dehydrate does if nobody chooses: undo billing, keep the rest.
    pub default_undo: bool,
    /// The recorded changes it covers.
    pub changes: Vec<String>,
}

fn affects(step_id: &str) -> (&'static str, bool) {
    match step_id {
        "operator-roles" => ("The admin roles and subscription Owner the lab gave you, or the admin who ran it on another computer. You may need them for other work.", false),
        "tap-policy" => ("The Temporary Access Pass sign-in method for the tenant: who may sign in with a one-time pass.", false),
        "mdm-scope" => ("Intune automatic enrollment: whose Windows devices enroll in Intune when they join Entra.", false),
        "defender-intune" => ("The Defender for Endpoint connection in Intune, used by every device Intune manages.", false),
        "defender-urbac" => ("Unified RBAC for Defender for Endpoint: the Defender permissions of every admin. Turning it off is done in the Defender portal.", false),
        "perception" => ("Perception pay-as-you-go billing on your Azure subscription: charges for use anywhere in the tenant.", true),
        "perception-agents" => ("The access Perception's agents were given (the Recon Agent's read permissions and roles, Security Reader): taking it back stops those agents from working.", false),
        "gsa-tenant" => ("Global Secure Access for the whole tenant.", false),
        "gsa-profiles" => ("Microsoft and Internet traffic forwarding: the traffic of every user who runs the Global Secure Access client.", false),
        "agent365" => ("Agent 365 for the tenant: how every agent is listed and governed.", false),
        "purview-dspm" => ("Purview DSPM for AI policies: capture of every user's AI interactions.", false),
        "juice-home" => ("The Container Apps environment Juice Shop runs in, outside the lab. Kept, Juice Shop comes back at the same address on your next Hydrate, so your DNS records keep working. It costs nothing while empty; Azure removes it by itself after 90 days empty. Remove it if you are done with Juice Shop: the next one gets a new address.", false),
        "scenario-defender" => ("Defender CSPM and Defender for Key Vault on your Azure subscription: they cover and bill every server, storage account, database and key vault in it, not only the lab's.", true),
        "mcp-agent365" => ("The Agent 365 connection to Azure AI Gateway: which gateways' MCP servers Agent 365 lists for the whole tenant. Only a Global Administrator can turn it off, in the Microsoft 365 admin center.", false),
        _ => ("A tenant setting other work may rely on.", false),
    }
}

/// The tenant-wide changes of this lab that Dehydrate asks about, one per step.
pub fn tenant_wide_items(journal: &Journal, lab_id: &str, catalog: &[Box<dyn Step>]) -> Result<Vec<TenantWideItem>, String> {
    let mut items: Vec<TenantWideItem> = Vec::new();
    for entry in journal.open_entries(lab_id)?.iter().filter(|e| is_tenant_wide(e)) {
        if let Some(item) = items.iter_mut().find(|i| i.step_id == entry.step_id) {
            item.changes.push(entry.change.label().to_owned());
            continue;
        }
        let (affects, billing) = affects(&entry.step_id);
        let title = if entry.step_id == juice::HOME_STEP {
            "Juice Shop home (keeps Juice Shop's address)".to_owned()
        } else {
            catalog.iter().map(|s| s.info()).find(|i| i.id == entry.step_id).map(|i| i.title.to_owned()).unwrap_or_else(|| entry.step_id.clone())
        };
        items.push(TenantWideItem { step_id: entry.step_id.clone(), title, affects: affects.into(), billing, default_undo: billing, changes: vec![entry.change.label().to_owned()] });
    }
    Ok(items)
}

/// The recorded tenant-wide changes by their record id, with their label:
/// what Dehydrate offered, so one recorded after the offer is never undone
/// unasked, even when it reads like one offered.
pub fn tenant_wide_entries(journal: &Journal, lab_id: &str) -> Result<Vec<(i64, String)>, String> {
    Ok(journal.open_entries(lab_id)?.into_iter().filter(is_tenant_wide).map(|e| (e.id, e.change.label().to_owned())).collect())
}

/// What was recorded since `offered` was read, by label.
pub fn unasked(journal: &Journal, lab_id: &str, offered: &[(i64, String)]) -> Result<Vec<String>, String> {
    Ok(tenant_wide_entries(journal, lab_id)?.into_iter().filter(|(id, _)| !offered.iter().any(|(o, _)| o == id)).map(|(_, label)| label).collect())
}

/// Which tenant-wide changes to leave in place. `None` takes each item's default.
pub fn kept_steps(items: &[TenantWideItem], undo: Option<&[String]>) -> Vec<String> {
    items
        .iter()
        .filter(|i| match undo {
            Some(chosen) => !chosen.iter().any(|s| s == &i.step_id),
            None => !i.default_undo,
        })
        .map(|i| i.step_id.clone())
        .collect()
}

/// Steps whose changes are tenant settings every lab relies on.
const TENANT_WIDE_STEPS: &[&str] = &["tap-policy", "mdm-scope", "defender-intune", "defender-urbac", "perception", "perception-agents", "gsa-tenant", "gsa-profiles", "operator-roles", "agent365", "mcp-agent365", "purview-dspm", "scenario-defender"];

/// A policy that stays on (kept, or handed to another lab) no longer targets
/// this lab's group, which Dehydrate deletes. Left as is when the lab group is
/// its only target: Microsoft needs at least one.
async fn drop_lab_group_target(lab: &LabContext, api: &dyn Api, journal: &Journal, entry: &journal::Entry) -> Result<(), String> {
    if let Change::Patched { url, applied, .. } = &entry.change {
        if let (Some(_), Some(group)) = (applied.get("includeTargets"), journal.output(&lab.lab_id, "groupId")?) {
            // The policy is gone already: nothing targets the lab group.
            let Some(current) = api.get_opt(url).await? else { return Ok(()) };
            let all = current.get("includeTargets").and_then(serde_json::Value::as_array).cloned().unwrap_or_default();
            let targets: Vec<serde_json::Value> = all.iter().filter(|t| t.get("id").and_then(serde_json::Value::as_str) != Some(group.as_str())).cloned().collect();
            if !targets.is_empty() && targets.len() < all.len() {
                api.call(Method::Patch, url, Some(serde_json::json!({ "@odata.type": applied.get("@odata.type").cloned().unwrap_or_default(), "includeTargets": targets }))).await?;
            }
        }
    }
    Ok(())
}

/// Keep the change if another lab still uses it, handing it to that lab.
async fn keep_for_other_lab(lab: &LabContext, api: &dyn Api, journal: &Journal, entry: &journal::Entry, report: &mut DehydrateReport) -> Result<bool, String> {
    let Some(other) = still_used_by(lab, journal, entry)? else { return Ok(false) };
    // The policy stays on for the other lab, but this lab's group leaves it.
    drop_lab_group_target(lab, api, journal, entry).await?;
    journal.transfer(entry.id, &other)?;
    report.residuals.push(Residual {
        label: entry.change.label().to_owned(),
        reason: format!("Kept: still used by lab {other}. It is removed when you dehydrate {other}."),
        portal_url: None,
    });
    Ok(true)
}

/// Reverse every recorded change, newest first. Failures don't stop the run;
/// they come back as residuals with the object and the next action.
/// Undoes the lab, newest change first. Tenant-wide changes whose step is in
/// `keep` are left as they are (the user chose so) and closed in the record.
pub async fn dehydrate<F>(lab: &LabContext, api: &dyn Api, journal: &Journal, keep: &[String], mut notify: F) -> Result<DehydrateReport, String>
where
    F: FnMut(String) + Send,
{
    let mut teardown = Teardown::start(journal, &lab.lab_id)?;
    teardown.undo(lab, api, journal, keep, &mut notify, Pass::Lab).await?;
    teardown.undo(lab, api, journal, keep, &mut notify, Pass::Operator).await?;
    teardown.finish(lab, api, journal).await
}

/// The grants this lab made on another computer, recorded here too so
/// Dehydrate offers them as tenant-wide changes: the Azure roles on the lab
/// subscription (your Owner and Perception's agents' reader roles), found by
/// their lab-made names, and your directory roles and the agents' Graph
/// permissions and Entra roles, found on the lab's list in the tenant. Read
/// before the choice is offered.
/// An error names what could not be checked; what could was recorded.
pub async fn adopt_lab_grants(lab: &LabContext, api: &dyn Api, journal: &Journal) -> Result<usize, String> {
    let mut count = 0;
    let mut unchecked = vec![];
    match adopt_azure_grants(lab, api, journal).await {
        Ok(n) => count += n,
        Err(e) => unchecked.push(format!("the lab subscription's role assignments: {e}")),
    }
    match ledger::adopt(lab, api, journal).await {
        Ok(found) => {
            count += found.count;
            unchecked.extend(found.unchecked);
        }
        Err(e) => unchecked.push(e),
    }
    if unchecked.is_empty() { Ok(count) } else { Err(format!("Could not check {}", unchecked.join("; "))) }
}

/// Before the label of an item Dehydrate could not check: the result is
/// then Not confirmed clean.
pub const UNCHECKED: &str = "Could not check: ";

/// What Dehydrate reports when it could not check every grant this lab made
/// on another computer: they may still be in place, so the result is not Clean.
pub fn unchecked_grants(error: &str) -> Residual {
    Residual {
        label: format!("{UNCHECKED}grants this lab may have made on another computer"),
        reason: format!("{error}. Look in Entra for admin roles the lab gave (Security Administrator, AI Administrator and the other lab roles, given with the note 'E7 lab') and for the permissions of Perception's agents, and remove those you do not want. Then choose I've checked these, so Dehydrate stops asking. Or Dehydrate again from the computer that ran the lab."),
        portal_url: Some("https://entra.microsoft.com/#view/Microsoft_AAD_IAM/AllRolesBlade".into()),
    }
}

/// What Save cost reports when it could not read what this lab turned on
/// from another computer: a subscription's Defender plans may still bill.
pub fn unchecked_billing(error: &str) -> Residual {
    Residual {
        label: format!("{UNCHECKED}settings this lab may have turned on from another computer"),
        reason: format!("{error}. Defender CSPM and Defender for Key Vault may still be on for the subscription: look in Defender for Cloud > Environment settings > the subscription, or choose Save cost again."),
        portal_url: Some("https://portal.azure.com/#view/Microsoft_Azure_Security/SecurityMenuBlade/~/EnvironmentSettings".into()),
    }
}

async fn adopt_azure_grants(lab: &LabContext, api: &dyn Api, journal: &Journal) -> Result<usize, String> {
    if lab.subscription_id.is_empty() {
        return Ok(0);
    }
    let scope = format!("/subscriptions/{}", lab.subscription_id);
    let listed = api.list(&format!("{}{scope}/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01&$filter=atScope()", crate::api::ARM)).await?;
    let mut adopted = 0;
    for a in &listed {
        let text = |path: &str| a.pointer(path).and_then(Value::as_str).unwrap_or_default().to_owned();
        let (name, principal) = (text("/name"), text("/properties/principalId"));
        if !text("/properties/scope").eq_ignore_ascii_case(&scope) || name.is_empty() || principal.is_empty() {
            continue;
        }
        let role = text("/properties/roleDefinitionId").rsplit('/').next().unwrap_or_default().to_ascii_lowercase();
        if !name.eq_ignore_ascii_case(&steps::role_assignment_name(&lab.lab_id, &principal, &role)) {
            continue;
        }
        let (step_id, label) = if role == steps::azure_role::OWNER {
            ("operator-roles", steps::OWNER_LABEL.to_owned())
        } else if let Some(role_name) = perception::azure_role_name(&role) {
            ("perception-agents", format!("Azure {role_name} on the lab subscription for a Perception agent"))
        } else {
            continue;
        };
        let url = format!("{}{scope}/providers/Microsoft.Authorization/roleAssignments/{name}?api-version=2022-04-01", crate::api::ARM);
        let ctx = StepCtx { lab, api, journal, step_id };
        if !ctx.recorded(&url)? {
            ctx.adopt(&label, &url, None)?;
            adopted += 1;
        }
    }
    Ok(adopted)
}

/// Which recorded changes a Dehydrate pass undoes. Your own admin roles
/// and subscription Owner go last: every other delete (and the removal of
/// objects made on other computers, between the passes) may need them.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Pass {
    Lab,
    Operator,
}

/// A kept Perception reminder that closed: billing is not found any more.
const PERCEPTION_OFF: &str = "Perception pay-as-you-go is no longer billed in any subscription you can read (turned off, or its resource group was deleted)";

/// Perception still answers, but its billing is not where you can read it.
const PERCEPTION_OUT_OF_VIEW: &str = "Could not find where Perception pay-as-you-go bills (it may be a subscription you cannot read), and Perception still answers, so it may still cost money. Check Perception > Settings in the Defender portal; this reminder stays until Perception is off.";

/// One Dehydrate, in passes: `undo` for each pass, then `finish`.
pub struct Teardown {
    touched: std::collections::BTreeSet<String>,
    pub report: DehydrateReport,
    /// Set once a pass stopped early (network or sign-in lost, or another
    /// computer took the lab over): the passes after it try nothing.
    pub halted: Option<String>,
}

impl Teardown {
    pub fn start(journal: &Journal, lab_id: &str) -> Result<Self, String> {
        Ok(Self { touched: dehydrate_preview(journal, lab_id)?.into_iter().map(|e| e.step_id).collect(), report: DehydrateReport { removed: vec![], residuals: vec![] }, halted: None })
    }

    pub async fn undo<F>(&mut self, lab: &LabContext, api: &dyn Api, journal: &Journal, keep: &[String], notify: &mut F, pass: Pass) -> Result<(), String>
    where
        F: FnMut(String) + Send,
    {
        if self.halted.is_some() {
            return Ok(());
        }
        let report = &mut self.report;
        // Borrowed licenses go back in the last pass too: only once the lab's
        // users, also those made on other computers, are gone is a seat free.
        let last = |e: &journal::Entry| e.step_id == "operator-roles" || licenses::is_borrow(&e.change);
        let mut order: Vec<journal::Entry> = dehydrate_preview(journal, &lab.lab_id)?.into_iter().filter(|e| last(e) == (pass == Pass::Operator)).collect();
        // Perception's billing is checked last of the lab's changes: when it
        // bills to the lab's resource group, deleting that group ends it, so
        // an earlier check would report billing that is about to stop.
        order.sort_by_key(|e| e.step_id == "perception");
        // Your roles go only once everything else is gone: a retried delete
        // or purge may still need them.
        let left = not_removed(report);
        if pass == Pass::Operator && left > 0 {
            let before = order.len();
            order.retain(|e| keep.iter().any(|s| s == &e.step_id) || licenses::is_borrow(&e.change));
            if order.len() < before {
                report.residuals.push(Residual {
                    label: "Your admin roles and subscription Owner".into(),
                    reason: format!("Kept for now: removing the {left} item(s) above may still need them. They are removed last, by the Dehydrate that removes everything else: fix those items, then choose Dehydrate lab again."),
                    portal_url: None,
                });
            }
        }
        // Records added before this lab (found by the DNS step, so not on its
        // record) still need removing once the Juice Shop home goes.
        let dns_on_record = order.iter().any(|e| e.step_id == "juice-dns");
        let mut pending = vec![];
        for entry in order {
        if let Some(why) = halt_reason(&lab.lab_id, None) {
            report.residuals.push(not_tried(&why, "Dehydrate lab again"));
            self.halted = Some(why);
            break;
        }
        match keep_for_other_lab(lab, api, journal, &entry, report).await {
            Ok(true) => continue,
            Ok(false) => {}
            Err(e) => {
                // Another lab may rely on it: leave it, say why, and go on with the rest.
                crate::activitylog::write(&lab.lab_id, "error", &entry.step_id, &format!("Dehydrate: could not hand {} to the other lab: {e}", entry.change.label()));
                report.residuals.push(Residual { label: entry.change.label().to_owned(), reason: format!("Not removed: another lab may still use it, and handing it over failed ({}). Dehydrate again to retry.", readable_message(&e)), portal_url: None });
                continue;
            }
        }
        if is_tenant_wide(&entry) && keep.iter().any(|s| s == &entry.step_id) {
            if let Err(e) = drop_lab_group_target(lab, api, journal, &entry).await {
                crate::activitylog::write(&lab.lab_id, "error", &entry.step_id, &format!("Dehydrate: could not take the lab group out of {}: {e}", entry.change.label()));
            }
            // Perception keeps billing: its reminder stays open while it is
            // enabled, and closes once you have turned it off.
            if entry.step_id == "perception" {
                match secops::perception_billing_state(api).await {
                    Ok(secops::PerceptionBilling::Off) => {
                        journal.mark_undone(entry.id)?;
                        report.removed.push(PERCEPTION_OFF.into());
                    }
                    Ok(secops::PerceptionBilling::OutOfView) => report.residuals.push(Residual { label: entry.change.label().to_owned(), reason: PERCEPTION_OUT_OF_VIEW.into(), portal_url: match &entry.change { Change::Manual { portal_url, .. } => Some(portal_url.clone()), _ => None } }),
                    _ => report.residuals.push(Residual { label: entry.change.label().to_owned(), reason: format!("Kept: you chose to leave it. {} Remind me to turn it off: it stays on this list while pay-as-you-go is enabled.", affects(&entry.step_id).0), portal_url: None }),
                }
                continue;
            }
            // Left open, so it can still be undone later from Dehydrate.
            let reason = if entry.step_id == juice::HOME_STEP {
                juice::HOME_KEPT.to_owned()
            } else {
                format!("Kept: you chose to leave it. {} You can undo it later from Dehydrate.", affects(&entry.step_id).0)
            };
            report.residuals.push(Residual { label: entry.change.label().to_owned(), reason, portal_url: None });
            continue;
        }
        let label = entry.change.label().to_owned();
        notify(format!("Removing {label}…"));
        let outcome = match (&entry.change, entry.step_id.as_str()) {
            // A license borrowed from a sample user: given back once a seat is
            // free. Until everything else is removed, a seat may still be held.
            (Change::Patched { url, prior, .. }, _) if licenses::is_borrow(&entry.change) => licenses::give_back(api, url, prior, not_removed(report) == 0).await,
            // The policy was made in the portal (the app lacked permission then),
            // but it carries the lab's name: find it and delete it.
            (Change::Manual { undo_hint, portal_url, .. }, "mde-onboarding") => match delete_named_edr_policy(api, &lab.lab_id).await {
                Ok(true) => Ok(UndoOutcome::Removed),
                Ok(false) => Ok(UndoOutcome::Manual(undo_hint.clone(), portal_url.clone())),
                // Keep the entry open so the next dehydrate retries the delete.
                Err(e) => Err(format!("Could not delete '{}' yet ({e}). Dehydrate again to retry.", format_args!("E7 Lab {} EDR onboarding", lab.lab_id))),
            },
            // Labs recorded before 0.3.21 carry an older wording.
            (Change::Manual { portal_url, .. }, "defender-portal") => Ok(UndoOutcome::Manual(secops::DEFENDER_PORTAL_UNDO.into(), portal_url.clone())),
            // Juice Shop's DNS records keep working while its home stays.
            (Change::Manual { label, portal_url, .. }, "juice-dns") => {
                let home_kept = keep.iter().any(|s| s == juice::HOME_STEP) && journal.open_entries(&lab.lab_id)?.iter().any(|e| e.step_id == juice::HOME_STEP);
                Ok(if home_kept {
                    UndoOutcome::Drifted(juice::DNS_KEPT.into())
                } else {
                    UndoOutcome::Manual(juice::dns_remove_hint(label), portal_url.clone())
                })
            }
            // Perception bills until it is turned off in the portal: the entry
            // stays open (a reminder) while pay-as-you-go is still enabled.
            (Change::Manual { undo_hint, portal_url, .. }, "perception") => match secops::perception_billing_state(api).await {
                Ok(secops::PerceptionBilling::Off) => Ok(UndoOutcome::Removed),
                Ok(secops::PerceptionBilling::OutOfView) => {
                    report.residuals.push(Residual { label: label.clone(), reason: PERCEPTION_OUT_OF_VIEW.into(), portal_url: Some(portal_url.clone()) });
                    continue;
                }
                Ok(secops::PerceptionBilling::On(where_)) => {
                    report.residuals.push(Residual { label: label.clone(), reason: format!("Still costs money: Perception pay-as-you-go is still enabled ({where_}). {undo_hint}"), portal_url: Some(portal_url.clone()) });
                    continue;
                }
                Err(e) => Err(format!("Could not check whether Perception still bills: {e}")),
            },
            _ => undo(api, Some(&lab.lab_id), &entry.change, true).await,
        };
        note_undo(journal, &lab.lab_id, entry.id, outcome.is_err())?;
        match outcome {
            Ok(UndoOutcome::Removed) => {
                journal.mark_undone(entry.id)?;
                // The lab group is gone, and the lab's list of grants with it:
                // its id no longer stands for a list that can be read.
                if matches!(&entry.change, Change::Created { delete_url, .. } if entry.step_id == "lab-group" && delete_url.contains("/groups/") && !delete_url.contains("/members")) {
                    journal.delete_output(&lab.lab_id, "groupId")?;
                }
                report.removed.push(if licenses::is_borrow(&entry.change) { format!("Gave back: {label}") } else { label });
                if entry.step_id == juice::HOME_STEP && !dns_on_record {
                    if let Some(host) = juice::host_name(&lab.options) {
                        let label = format!("DNS records for {host}");
                        report.residuals.push(Residual { reason: juice::dns_remove_hint(&label), label, portal_url: Some(juice::CUSTOM_DOMAINS_DOC.into()) });
                    }
                }
            }
            Ok(UndoOutcome::Drifted(reason)) => {
                journal.mark_undone(entry.id)?;
                report.residuals.push(Residual { label, reason, portal_url: None });
            }
            Ok(UndoOutcome::Manual(hint, portal)) => {
                journal.mark_undone(entry.id)?;
                report.residuals.push(Residual { label, reason: hint, portal_url: Some(portal) });
            }
            Ok(UndoOutcome::Deleting(url)) => {
                notify(format!("Azure is deleting {label}; the app checks it again at the end."));
                pending.push(PendingDelete { entry_id: entry.id, step_id: entry.step_id.clone(), label, url });
            }
            // Kept open, so Dehydrate retries it after Set up this tenant again.
            Err(e) if device_delete_refused(&e) => report.residuals.push(Residual { label, reason: DEVICE_DELETE_REFUSED.into(), portal_url: Some(ENTRA_DEVICES.into()) }),
            Err(e) => {
                // Microsoft's full answer goes to the activity log; the line says what to do.
                crate::activitylog::write(&lab.lab_id, "error", &entry.step_id, &format!("Dehydrate: could not remove {label}: {e}"));
                report.residuals.push(Residual { label, reason: cleanup_reason(&e, "Dehydrate lab again"), portal_url: None });
                // Each further delete would wait and fail the same way.
                if let Some(why) = halt_reason(&lab.lab_id, Some(&e)) {
                    crate::activitylog::note(&lab.lab_id, "", &format!("Dehydrate stopped: {why}."));
                    report.residuals.push(not_tried(&why, "Dehydrate lab again"));
                    self.halted = Some(why);
                    break;
                }
            }
        }
        }
        // Slow Azure deletes ran on meanwhile: wait for them together.
        for item in settle_deletes(&lab.lab_id, api, journal, pending, report, notify, "Choose Dehydrate lab again in 15 minutes to confirm it is gone.").await? {
            if item.step_id == juice::HOME_STEP && !dns_on_record {
                if let Some(host) = juice::host_name(&lab.options) {
                    let label = format!("DNS records for {host}");
                    report.residuals.push(Residual { reason: juice::dns_remove_hint(&label), label, portal_url: Some(juice::CUSTOM_DOMAINS_DOC.into()) });
                }
            }
        }
        Ok(())
    }

    pub async fn finish(mut self, lab: &LabContext, api: &dyn Api, journal: &Journal) -> Result<DehydrateReport, String> {
        let touched = std::mem::take(&mut self.touched);
        let mut report = self.report;
        check_agent_identity_gone(lab, api, journal, &mut report).await;
        if report.residuals.iter().all(|r| (r.portal_url.is_some() && r.reason != DEVICE_DELETE_REFUSED) || r.reason.starts_with("Left as is") || r.reason.starts_with("Kept:")) {
            journal.reset_lab(&lab.lab_id)?;
            // The lab's VM is gone: its Defender records, kept for 30 days
            // under the same name, no longer count for the next one.
            journal.set_output(&lab.lab_id, hunting::VM_BUILT_AT, &chrono::Utc::now().to_rfc3339())?;
        } else {
            // Partly undone: each step whose changes are all undone says so,
            // so the plan does not keep showing it as built.
            let open: std::collections::BTreeSet<String> = dehydrate_preview(journal, &lab.lab_id)?.into_iter().map(|e| e.step_id).collect();
            for step in touched.difference(&open) {
                journal.set_step(&lab.lab_id, step, StepState::Pending, "Undone by Dehydrate.")?;
            }
            // What you confirmed was about what Dehydrate has now undone:
            // the next Hydrate asks again (Perception set up, agents approved).
            for (key, _) in journal.outputs(&lab.lab_id)? {
                if key.strip_prefix("attested:").is_some_and(|step| !open.contains(step)) {
                    journal.delete_output(&lab.lab_id, &key)?;
                }
            }
            // With the resource group gone, so is what was built in it (the
            // VM, its disk and network), which has no entry of its own.
            if !open.contains("resource-group") {
                let built = built_steps(journal, &lab.lab_id)?;
                for step in BILLABLE_STEPS.iter().filter(|s| built.iter().any(|b| b == *s) && !open.contains(**s)) {
                    journal.set_step(&lab.lab_id, step, StepState::Pending, "Undone by Dehydrate.")?;
                }
                for key in [secops::VERIFIED_KEY, "defenderPortalWorkspace"] {
                    journal.delete_output(&lab.lab_id, key)?;
                }
                journal.set_output(&lab.lab_id, hunting::VM_BUILT_AT, &chrono::Utc::now().to_rfc3339())?;
            }
        }
        Ok(report)
    }
}

/// Foundry removes an agent's Entra agent identity with the agent. Check it,
/// and point to Entra Agent ID if it is still there.
async fn check_agent_identity_gone(lab: &LabContext, api: &dyn Api, journal: &Journal, report: &mut DehydrateReport) {
    let Ok(Some(id)) = journal.output(&lab.lab_id, "agentIdentityId") else { return };
    // The agent goes with itself, its Foundry account or the resource group.
    if !report.removed.iter().any(|r| r.starts_with("Foundry") || r.starts_with("Resource group")) {
        return;
    }
    if let Ok(Some(_)) = api.get_opt(&format!("{}/beta/servicePrincipals/{id}?$select=id", crate::api::GRAPH)).await {
        report.residuals.push(Residual {
            label: format!("Entra agent identity of {}", foundry::agent_name(&lab.lab_id)),
            reason: "The agent is deleted but its Entra agent identity is still listed. Delete it in Entra > Agent ID if it does not go within an hour.".into(),
            portal_url: Some("https://entra.microsoft.com/#view/Microsoft_AAD_RegisteredApps/AgentIdentitiesBlade".into()),
        });
    }
}

/// Delete Intune EDR policies named for this lab. True when one was deleted.
async fn delete_named_edr_policy(api: &dyn Api, lab_id: &str) -> Result<bool, String> {
    let name = format!("E7 Lab {lab_id} EDR onboarding");
    let policies = api
        .list(&format!("{}/beta/deviceManagement/configurationPolicies?$select=id,name", crate::api::GRAPH))
        .await
        .map_err(|e| e.to_string())?;
    let mut deleted = false;
    for p in policies.iter().filter(|p| p.get("name").and_then(serde_json::Value::as_str) == Some(name.as_str())) {
        let id = p.get("id").and_then(serde_json::Value::as_str).unwrap_or_default();
        api.delete(&format!("{}/beta/deviceManagement/configurationPolicies/{id}", crate::api::GRAPH)).await.map_err(|e| e.to_string())?;
        deleted = true;
    }
    Ok(deleted)
}

#[derive(Debug)]
enum UndoOutcome {
    Removed,
    Drifted(String),
    Manual(String, String),
    /// Azure accepted the delete and is still at it: checked again at the end.
    Deleting(String),
}

fn target_ids(value: &serde_json::Value) -> Vec<String> {
    value
        .get("includeTargets")
        .and_then(serde_json::Value::as_array)
        .map(|t| t.iter().filter_map(|x| x.get("id").and_then(serde_json::Value::as_str).map(str::to_owned)).collect())
        .unwrap_or_default()
}

/// Restores tenant-wide policies without wiping what an admin added later:
/// TAP loses only the lab's target (and is turned off only if nothing else
/// remains); MDM scope goes back to "none" only if no other group is in it.
async fn surgical_restore(api: &dyn Api, url: &str, prior: &serde_json::Value, applied: &serde_json::Value, current: &serde_json::Value) -> Result<Option<UndoOutcome>, String> {
    if applied.get("includeTargets").is_some() {
        let prior_ids = target_ids(prior);
        let added: Vec<String> = target_ids(applied).into_iter().filter(|id| !prior_ids.contains(id)).collect();
        let mut kept: Vec<String> = target_ids(applied).into_iter().filter(|id| !added.contains(id)).collect();
        kept.sort();
        let remaining: Vec<serde_json::Value> = current
            .get("includeTargets")
            .and_then(serde_json::Value::as_array)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|t| !added.iter().any(|id| t.get("id").and_then(serde_json::Value::as_str) == Some(id.as_str())))
            .collect();
        let mut remaining_ids = target_ids(&serde_json::json!({ "includeTargets": remaining.clone() }));
        remaining_ids.sort();
        // Unchanged since the lab set it: put the prior state and targets back.
        // Otherwise an admin changed the targets: keep their targets and the
        // state, and take out only the lab's own.
        let body = if remaining.is_empty() || remaining_ids == kept {
            prior.clone()
        } else {
            serde_json::json!({ "@odata.type": applied.get("@odata.type").cloned().unwrap_or_default(), "includeTargets": remaining })
        };
        api.call(Method::Patch, url, Some(body)).await?;
        return Ok(Some(UndoOutcome::Removed));
    }
    if url.contains("mobileDeviceManagementPolicies") && prior.get("appliesTo").and_then(serde_json::Value::as_str) == Some("none") {
        // GET .../includedGroups answers 404; $expand is the readable form.
        let policy = api.get(&format!("{url}?$expand=includedGroups($select=id)")).await?;
        let groups: Vec<String> = policy
            .get("includedGroups")
            .and_then(serde_json::Value::as_array)
            .map(|g| g.iter().filter_map(|x| x.get("id").and_then(serde_json::Value::as_str).map(str::to_owned)).collect())
            .unwrap_or_default();
        let others = match applied.get("labGroupId").and_then(serde_json::Value::as_str) {
            Some(lab_group) => groups.iter().filter(|g| g.as_str() != lab_group).count(),
            // Entries from before 0.3.17 do not name the lab group.
            None => groups.len().saturating_sub(1),
        };
        if others > 0 {
            return Ok(Some(UndoOutcome::Drifted("Left as is: other groups are in the Intune enrollment scope; only the lab group is removed.".into())));
        }
    }
    Ok(None)
}

/// ARM resources (resource groups, VMs, Foundry accounts, workspaces) are
/// deleted asynchronously: the 202 only means "accepted".
/// Why Microsoft refused to delete the lab desktop's Entra device, and the fix.
pub const DEVICE_DELETE_REFUSED: &str = "Costs nothing, but kept on the list: Microsoft refused to delete the device record. Deleting a device needs the lab app's Directory.AccessAsUser.All permission, added in 1.0.8, and a device admin role (Global Administrator, Intune Administrator, Cloud Device Administrator or Windows 365 Administrator). On Connect, choose Set up this tenant again and sign in as a Global Administrator, then Dehydrate again. Or delete it yourself in Entra > Devices.";
pub const ENTRA_DEVICES: &str = "https://entra.microsoft.com/#view/Microsoft_AAD_Devices/DevicesMenuBlade/~/Devices";

fn device_delete_refused(error: &str) -> bool {
    error.contains("/devices/") && error.contains("403")
}

fn is_arm_resource(url: &str) -> bool {
    let path = url.split('?').next().unwrap_or_default();
    path.starts_with(crate::api::ARM)
        && (is_resource_group(url)
            || ["/Microsoft.Compute/", "/Microsoft.CognitiveServices/", "/Microsoft.OperationalInsights/workspaces/", "/Microsoft.DesktopVirtualization/", "/Microsoft.Network/", "/Microsoft.App/", "/Microsoft.ApiManagement/"]
                .iter()
                .any(|p| path.to_ascii_lowercase().contains(&p.to_ascii_lowercase()))
            // the resource itself, not an extension resource under it
            && path.matches("/providers/").count() == 1)
}

fn is_resource_group(url: &str) -> bool {
    let path = url.split('?').next().unwrap_or_default();
    path.starts_with(crate::api::ARM) && !path.contains("/providers/") && path.split('/').rev().nth(1).is_some_and(|s| s.eq_ignore_ascii_case("resourceGroups"))
}

/// A Foundry data-plane object (agent) lives inside its account: once the
/// account is gone, so is the object.
fn is_foundry_data_plane(url: &str) -> bool {
    crate::api::is_foundry_url(url)
}

/// Whether Azure no longer lists the Foundry account behind an agent URL
/// (https://<account>.services.ai.azure.com/...). A failed read is "not
/// known to be gone".
async fn foundry_account_gone(api: &dyn Api, agent_url: &str) -> bool {
    let Some(account) = agent_url.strip_prefix("https://").and_then(|r| r.split('.').next()) else { return false };
    let query = serde_json::json!({
        "query": format!("resources | where type =~ 'microsoft.cognitiveservices/accounts' and name =~ '{account}' | project id")
    });
    match api.call(crate::api::Method::Post, &format!("{}/providers/Microsoft.ResourceGraph/resources?api-version=2022-10-01", crate::api::ARM), Some(query)).await {
        Ok(result) => result.get("data").and_then(serde_json::Value::as_array).is_some_and(|rows| rows.is_empty()),
        Err(_) => false,
    }
}

/// Poll the resource until it answers 404. Each poll waits `step`.
async fn wait_until_gone(api: &dyn Api, url: &str, polls: u32, step: Duration) -> Result<(), String> {
    let mut deleting = false;
    for _ in 0..polls {
        match api.get_opt(url).await? {
            None => return Ok(()),
            Some(body) => deleting = is_deleting(&body),
        }
        tokio::time::sleep(step).await;
    }
    let name = url.split('?').next().unwrap_or_default().rsplit('/').next().unwrap_or("the resource");
    if deleting {
        // Not a failure: Azure is still at it, and costs stop as it goes.
        // Each sentence its own text, so the window can show it in any language.
        let why = format!("Azure is still deleting {name}; large resource groups can take half an hour.");
        return Err(format!("{STILL_DELETING} {why} {}", "Choose Dehydrate lab again in 15 minutes to confirm it is gone."));
    }
    Err(format!("Azure accepted the delete but {name} still exists. Check it in the Azure portal, then choose Dehydrate lab again."))
}

/// Starts the reason of an item Azure is still deleting.
pub const STILL_DELETING: &str = "Still being deleted:";

/// Azure is removing it: "Deleting", or "ScheduledForDelete" as a Container
/// Apps environment says for its first minutes.
fn is_deleting(body: &Value) -> bool {
    body.pointer("/properties/provisioningState").and_then(Value::as_str).is_some_and(|s| s.eq_ignore_ascii_case("Deleting") || s.eq_ignore_ascii_case("ScheduledForDelete"))
}

/// Resources no later delete waits on, and that take long to go: a resource
/// group, a Container Apps environment (seen taking over 15 minutes) and an
/// API Management service. Their delete runs on while the rest goes, and all
/// of them are checked together at the end, instead of 15 minutes each.
fn can_wait_at_end(url: &str) -> bool {
    let path = url.split('?').next().unwrap_or_default().to_ascii_lowercase();
    is_resource_group(url) || (path.matches("/providers/").count() == 1 && (path.contains("/microsoft.app/managedenvironments/") || path.contains("/microsoft.apimanagement/service/")))
}

/// An Azure delete still running, checked again at the end of the pass.
struct PendingDelete {
    entry_id: i64,
    step_id: String,
    label: String,
    url: String,
}

/// Up to 25 minutes, for all the deletes still running together.
const PENDING_POLLS: u32 = 150;

/// Waits for the Azure deletes still running, all together. Each one gone is
/// removed; each one still there stays on the record, reported as still being
/// deleted (not a failure: costs stop as Azure goes). Returns the ones gone.
async fn settle_deletes<F>(lab_id: &str, api: &dyn Api, journal: &Journal, mut pending: Vec<PendingDelete>, report: &mut DehydrateReport, notify: &mut F, again_later: &str) -> Result<Vec<PendingDelete>, String>
where
    F: FnMut(String) + Send,
{
    let mut gone = vec![];
    for poll in 0..PENDING_POLLS {
        if pending.is_empty() || halt_reason(lab_id, None).is_some() {
            break;
        }
        let mut still = vec![];
        for item in pending {
            match api.get_opt(&item.url).await {
                Ok(None) => {
                    journal.mark_undone(item.entry_id)?;
                    report.removed.push(item.label.clone());
                    gone.push(item);
                }
                // Still there, or a read that failed: asked again next time.
                Ok(Some(_)) | Err(_) => still.push(item),
            }
        }
        pending = still;
        if pending.is_empty() {
            break;
        }
        if poll % 6 == 0 {
            let names: Vec<&str> = pending.iter().map(|p| p.label.as_str()).collect();
            notify(format!("Waiting for Azure to finish deleting {} (this can take up to 25 minutes)…", names.join(", ")));
        }
        tokio::time::sleep(POLL).await;
    }
    for item in pending {
        crate::activitylog::write(lab_id, "warn", &item.step_id, &format!("{} is still being deleted by Azure.", item.label));
        report.residuals.push(Residual {
            label: item.label,
            reason: format!("{STILL_DELETING} {} {again_later}", "Azure is still deleting it; this can take half an hour, and costs stop as it goes."),
            portal_url: None,
        });
    }
    Ok(gone)
}

#[cfg(test)]
const POLL: Duration = Duration::from_millis(1);
#[cfg(not(test))]
const POLL: Duration = Duration::from_secs(10);
#[cfg(test)]
const PURGE_WAIT: Duration = Duration::from_millis(1);
#[cfg(not(test))]
const PURGE_WAIT: Duration = Duration::from_secs(6);

/// Deletes one object the way Dehydrate does (Azure: until it answers 404;
/// recycle bin: purge retried until it takes). Used by the leftover sweep.
/// The user id in a Microsoft Graph user delete address, such as
/// https://graph.microsoft.com/v1.0/users/{id}.
fn graph_user_id(delete_url: &str) -> Option<&str> {
    let id = delete_url.strip_prefix(crate::api::GRAPH)?.strip_prefix("/v1.0/users/").or_else(|| delete_url.strip_prefix(crate::api::GRAPH)?.strip_prefix("/beta/users/"))?;
    (!id.is_empty() && !id.contains('/') && !id.contains('?')).then_some(id)
}

/// A user's persona marker (`employeeType`), if the user exists.
async fn persona_marker(api: &dyn Api, user_id: &str) -> Result<Option<String>, String> {
    match api.get_opt(&format!("{}/v1.0/users/{user_id}?$select=employeeType", crate::api::GRAPH)).await {
        Ok(Some(user)) => Ok(Some(user.get("employeeType").and_then(Value::as_str).unwrap_or_default().to_owned())),
        Ok(None) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// Whether a user carries this lab's persona marker.
async fn persona_is_labs(api: &dyn Api, user_id: &str, lab_id: &str) -> Result<bool, String> {
    Ok(persona_marker(api, user_id).await?.is_some_and(|m| m == sweep::user_marker(lab_id)))
}

/// Takes every directory role off a lab persona (PIM active or direct), so
/// that the persona itself can be deleted. Returns how many were removed.
async fn release_directory_roles(api: &dyn Api, user_id: &str) -> Result<usize, String> {
    let graph = crate::api::GRAPH;
    let list = format!("{graph}/v1.0/roleManagement/directory/roleAssignments?$filter=principalId%20eq%20'{user_id}'");
    let found = api.get(&list).await.map_err(|e| e.to_string())?;
    let mut released = 0;
    for assignment in found.get("value").and_then(Value::as_array).cloned().unwrap_or_default() {
        let role = assignment.get("roleDefinitionId").and_then(Value::as_str).unwrap_or_default();
        let scope = assignment.get("directoryScopeId").and_then(Value::as_str).unwrap_or("/");
        let body = serde_json::json!({
            "action": "adminRemove", "principalId": user_id, "roleDefinitionId": role, "directoryScopeId": scope,
            "justification": "E7 lab dehydration",
        });
        let requests = format!("{graph}/v1.0/roleManagement/directory/roleAssignmentScheduleRequests");
        if api.call(Method::Post, &requests, Some(body)).await.is_err() {
            // Not a PIM assignment: remove it directly.
            let id = assignment.get("id").and_then(Value::as_str).ok_or("Microsoft listed a role assignment without an id.")?;
            match api.delete(&format!("{graph}/v1.0/roleManagement/directory/roleAssignments/{id}")).await {
                Ok(()) | Err(ApiError::NotFound(_)) => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        released += 1;
    }
    Ok(released)
}

pub(crate) async fn remove_object(api: &dyn Api, delete_url: &str, purge_url: Option<&str>) -> Result<(), String> {
    let change = Change::Created { label: String::new(), delete_url: delete_url.to_owned(), purge_url: purge_url.map(str::to_owned) };
    // The leftover search lists only objects that carry the lab's marker.
    undo(api, None, &change, false).await.map(|_| ())
}

/// Remembers which undos failed, so the leftover search and the billing
/// check look for those objects instead of trusting the record.
fn note_undo(journal: &Journal, lab_id: &str, entry_id: i64, failed: bool) -> Result<(), String> {
    let key = sweep::undo_failed_key(entry_id);
    if failed {
        journal.set_output(lab_id, &key, &chrono::Utc::now().to_rfc3339())
    } else {
        journal.delete_output(lab_id, &key)
    }
}

/// `at_end`: a slow Azure delete may come back as [`UndoOutcome::Deleting`],
/// for the caller to check again at the end, instead of waiting 15 minutes.
async fn undo(api: &dyn Api, owner: Option<&str>, change: &Change, at_end: bool) -> Result<UndoOutcome, String> {
    match change {
        Change::Created { delete_url, purge_url, .. } => {
            // 404: already deleted (by the other computer, the leftover search
            // or an earlier run). Then only a copy still in the recycle bin
            // needs purging, and its absence there is final.
            let mut gone_already = false;
            let deleted = match api.send(Method::Delete, delete_url, None).await {
                Ok(r) if r.status == 404 => {
                    gone_already = true;
                    Ok(())
                }
                Ok(r) if r.ok() => Ok(()),
                Ok(r) => crate::api::classify(Method::Delete, delete_url, r).map(|_| ()),
                Err(e) => Err(e),
            };
            if gone_already {
                if let Some(purge) = purge_url {
                    if api.get_opt(purge).await?.is_none() {
                        return Ok(UndoOutcome::Removed);
                    }
                }
            }
            match deleted {
                Ok(()) => {}
                // The account that held this agent is already gone (for
                // example its resource group was deleted): so is the agent.
                Err(ApiError::NotFound(_)) => return Ok(UndoOutcome::Removed),
                // The agent's endpoint refuses (403) or no longer answers. That
                // means the agent is gone only if its Foundry account is gone
                // too, which Azure itself has to say: otherwise it is a real
                // refusal and the agent stays on the list.
                Err(ApiError::Permission(m)) if is_foundry_data_plane(delete_url) => {
                    return if foundry_account_gone(api, delete_url).await { Ok(UndoOutcome::Removed) } else { Err(ApiError::Permission(m).to_string()) };
                }
                Err(ApiError::Failed(m)) if is_foundry_data_plane(delete_url) && m.contains("could not be reached (") => {
                    return if foundry_account_gone(api, delete_url).await { Ok(UndoOutcome::Removed) } else { Err(m) };
                }
                // A persona that still holds an admin role (made active on
                // another computer, so not on this one's record) can only be
                // deleted by a token with more rights: take its roles off,
                // then delete it again.
                Err(ApiError::Permission(m)) if graph_user_id(delete_url).is_some() => {
                    let user = graph_user_id(delete_url).expect("matched above");
                    // This lab's own record names this user. A persona made
                    // before 0.3.24 carries no marker; one that carries another
                    // lab's marker is never stripped of its roles.
                    if let Some(lab_id) = owner {
                        if let Some(other) = persona_marker(api, user).await?.filter(|m| !m.is_empty() && *m != sweep::user_marker(lab_id)) {
                            return Err(format!("{m} The user carries another marker ({other}), so its roles were left as they are."));
                        }
                    }
                    let released = release_directory_roles(api, user).await.map_err(|e| format!("{m} Taking the persona's admin roles off first also failed: {e}"))?;
                    if released == 0 {
                        return Err(ApiError::Permission(m).to_string());
                    }
                    let mut last = m;
                    let mut deleted = false;
                    for _ in 0..5 {
                        tokio::time::sleep(PURGE_WAIT).await;
                        match api.delete(delete_url).await {
                            Ok(()) | Err(ApiError::NotFound(_)) => {
                                deleted = true;
                                break;
                            }
                            Err(e) => last = e.to_string(),
                        }
                    }
                    if !deleted {
                        return Err(format!("{last} Its {released} admin role(s) were taken off; Dehydrate again in a few minutes."));
                    }
                }
                // The delete failed, but the object may already be gone (an
                // Entra device goes with its Intune record): only call it left
                // over if a read of the object itself says it is still there.
                // A reference ($ref) cannot be read back that way.
                Err(e) => {
                    if !delete_url.ends_with("/$ref") && matches!(api.get_opt(delete_url).await, Ok(None)) {
                        return Ok(UndoOutcome::Removed);
                    }
                    return Err(e.to_string());
                }
            }
            if is_arm_resource(delete_url) {
                // ARM accepts the delete (202) and removes it in the
                // background; only a 404 proves it is gone. 15 minutes, or
                // a minute and then on with the rest when it can wait.
                if at_end && purge_url.is_none() && can_wait_at_end(delete_url) {
                    match wait_until_gone(api, delete_url, 6, POLL).await {
                        Ok(()) => {}
                        Err(e) if e.starts_with(STILL_DELETING) => return Ok(UndoOutcome::Deleting(delete_url.clone())),
                        Err(_) => wait_until_gone(api, delete_url, 84, POLL).await?,
                    }
                } else {
                    wait_until_gone(api, delete_url, 90, POLL).await?;
                }
            }
            if let Some(purge) = purge_url {
                // The recycle bin can lag a few seconds behind the delete.
                // The recycle bin can lag behind the delete: a 404 means "not
                // listed yet", so only a 2xx proves the purge.
                let mut purged = false;
                for attempt in 0..20 {
                    match api.send(crate::api::Method::Delete, purge, None).await {
                        Ok(r) if r.ok() => {
                            purged = true;
                            break;
                        }
                        // Not listed yet: the soft delete is still settling.
                        Ok(r) if r.status == 404 && attempt < 19 => tokio::time::sleep(PURGE_WAIT).await,
                        Ok(r) if r.status == 404 => {}
                        // A 429 comes back only after the client's own waits
                        // (a few minutes): try it twice more, not 19 times.
                        Ok(r) if r.status == 429 && attempt < 2 => tokio::time::sleep(PURGE_WAIT).await,
                        Ok(r) if r.status >= 500 && attempt < 19 => tokio::time::sleep(PURGE_WAIT).await,
                        Ok(r) => return Err(format!("Deleted, but could not purge it (HTTP {}). Dehydrate again to purge it.", r.status)),
                        Err(_) if attempt < 19 => tokio::time::sleep(PURGE_WAIT).await,
                        Err(e) => return Err(format!("Deleted, but could not purge from the recycle bin: {e}")),
                    }
                }
                // Two minutes of 404s: nothing left to purge (already purged
                // by an earlier run, or Azure purged it itself).
                if !purged && api.get_opt(purge).await?.is_some() {
                    return Err("Deleted, but it is still in the recycle bin. Dehydrate again to purge it.".into());
                }
            }
            Ok(UndoOutcome::Removed)
        }
        Change::Patched { url, prior, .. } if licenses::is_borrow(change) => licenses::give_back(api, url, prior, true).await,
        Change::Patched { url, restore_method, prior, applied, compare_keys, .. } => {
            let Some(current) = api.get_opt(url).await? else {
                return Ok(UndoOutcome::Drifted("Left as is: this setting no longer exists in the tenant, so there is nothing to put back.".into()));
            };
            // A key that starts with / is a JSON pointer into the setting.
            let at = |value: &'_ serde_json::Value, key: &str| if key.starts_with('/') { value.pointer(key).cloned() } else { value.get(key).cloned() };
            let drifted = compare_keys.iter().any(|k| at(&current, k) != at(applied, k));
            // Already back at the value from before the lab: an earlier run
            // restored it, or the change was recorded but never made.
            if drifted && compare_keys.iter().all(|k| at(&current, k) == at(prior, k)) {
                return Ok(UndoOutcome::Removed);
            }
            if drifted {
                return Ok(UndoOutcome::Drifted(format!(
                    "Left as is: someone changed this setting after the lab did ({}).",
                    compare_keys.join(", ")
                )));
            }
            let method = if restore_method == "PUT" { Method::Put } else { Method::Patch };
            if let Some(restore) = surgical_restore(api, url, prior, applied, &current).await? {
                return Ok(restore);
            }
            api.call(method, url, Some(prior.clone())).await?;
            Ok(UndoOutcome::Removed)
        }
        Change::RoleAssigned { principal_id, role_definition_id, .. } => {
            // The lab's assignment may have ended and someone else given the
            // same role since: that one is not the lab's to remove. Only a
            // clear answer keeps it; when Microsoft cannot say, it is removed.
            if let Some(lab_id) = owner {
                if let Ok(notes) = ledger::given_by(api, principal_id, role_definition_id).await {
                    let lab_note = format!("E7 lab {lab_id} ");
                    if !notes.is_empty() && notes.iter().all(|n| n.as_deref().is_some_and(|n| !n.starts_with(&lab_note))) {
                        return Ok(UndoOutcome::Drifted("Left as is: the lab's assignment has ended and someone else gave this role since.".into()));
                    }
                }
            }
            let body = serde_json::json!({
                "action": "adminRemove",
                "principalId": principal_id,
                "roleDefinitionId": role_definition_id,
                "directoryScopeId": "/",
                "justification": "E7 lab dehydration"
            });
            match api
                .call(Method::Post, &format!("{}/v1.0/roleManagement/directory/roleAssignmentScheduleRequests", crate::api::GRAPH), Some(body))
                .await
            {
                Ok(_) => Ok(UndoOutcome::Removed),
                // Already gone, e.g. the user was deleted first or the grant expired.
                Err(ApiError::NotFound(_)) => Ok(UndoOutcome::Removed),
                Err(ApiError::Failed(m)) if ["RoleAssignmentDoesNotExist", "RoleAssignmentScheduleDoesNotExist", "\"code\":\"NotFound\"", "ResourceNotFound"].iter().any(|code| m.contains(code)) => Ok(UndoOutcome::Removed),
                Err(e) => Err(e.to_string()),
            }
        }
        Change::Manual { undo_hint, portal_url, .. } => Ok(UndoOutcome::Manual(undo_hint.clone(), portal_url.clone())),
        Change::Pending { label, find_url, name_field, name, delete_url, purge_url } => {
            // Find what the interrupted create may have made, by its name.
            let Some(found) = api.get_opt(find_url).await? else { return Ok(UndoOutcome::Removed) };
            let items: Vec<Value> = match found.get("value").and_then(Value::as_array) {
                Some(list) => list.iter().filter(|item| match (name_field, name) {
                    (Some(field), Some(name)) => item.get(field).and_then(Value::as_str) == Some(name.as_str()),
                    _ => true,
                }).cloned().collect(),
                None => vec![found],
            };
            for item in items {
                let id = item.get("id").and_then(Value::as_str).unwrap_or_default();
                if id.is_empty() {
                    return Err(format!("{label}: found it, but without an id. Remove it in the portal."));
                }
                let created = Change::Created { label: label.clone(), delete_url: delete_url.replace("{id}", id), purge_url: purge_url.as_ref().map(|p| p.replace("{id}", id)) };
                // A user found by name only: never another lab's or anyone else's.
                if let (Some(lab_id), Some(user)) = (owner, graph_user_id(&delete_url.replace("{id}", id))) {
                    if !persona_is_labs(api, user, lab_id).await? {
                        return Ok(UndoOutcome::Drifted(format!("Left as is: a user named like {label} exists, but it does not carry this lab's marker, so it is not the lab's.")));
                    }
                }
                Box::pin(undo(api, owner, &created, false)).await?;
            }
            Ok(UndoOutcome::Removed)
        }
    }
}

/// Helper for steps: the first item of a Graph `$filter` query, if any.
pub async fn find_one(api: &dyn Api, url: &str) -> Result<Option<Value>, String> {
    Ok(api.list(url).await?.into_iter().next())
}

#[cfg(test)]
mod tests;
