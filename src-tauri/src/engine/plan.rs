//! The plan: every step read without changing anything, what a run would do
//! to each one, and what the steps still to build cost.

use super::errors::{closed, readable_message, summarize_error};
use super::journal::{Journal, StepState};
use super::runner::mark_interrupted;
use super::tenant_wide::TENANT_WIDE_STEPS;
use super::{dns, exposure_graph, guides, hunting, identity, juice, juice_waf, preflight, scenarios, web_addresses, Inspection, LabContext, Step, StepCtx, StepInfo, StepMode};
use crate::api::Api;
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedStep {
    pub info: StepInfo,
    pub inspection: Inspection,
    pub state: StepState,
    /// The operator's confirmation is the verification (no API can see it).
    pub self_attested: bool,
    /// The step changes nothing itself: Check now is all it takes once what
    /// it found is put right.
    pub only_checks: bool,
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
    pub records: Vec<dns::DnsRecord>,
    /// Off in Lab options, while what an earlier run built for it is still
    /// in the lab: the evidence says what stays and how to remove it.
    pub left_behind: bool,
    /// The Microsoft preview features the step uses, by name: Microsoft can
    /// change them without notice.
    pub previews: Vec<&'static str>,
    /// When Do it for me can do this step (ms since 1970), where Microsoft
    /// makes it wait: 0 for every other step.
    pub opens_at: i64,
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
    "mcp-server", "mcp-gateway", "mcp-agent-tool", "juice-shop", "juice-dns", "juice-domain", "juice-waf", "juice-waf-dns", "juice-waf-domain",
    "scenario-cloud", "scenario-defender", "scenario-signals",
    "identity-servers", "identity-domain", "identity-sensor", "identity-signals",
    "targets-dns", "targets-network", "dvwa", "webgoat",
    "easm-workspace", "easm-discovery", "easm-ip-block", "easm-lab-domain",
];

/// Evidence of a step that Lab options turned off.
pub fn skipped_by_options(evidence: &str) -> bool {
    evidence.contains("skipped by choice") || evidence.starts_with("Not chosen")
}

/// Evidence of a step that Lab options turned off while what an earlier run
/// built for it is still in the lab (and may still cost money).
pub fn left_behind(evidence: &str) -> bool {
    skipped_by_options(evidence) && evidence.contains("earlier run")
}

/// The steps done by building something: done, and not because the lab's
/// options left them out.
pub(super) fn built_steps(journal: &Journal, lab_id: &str) -> Result<Vec<String>, String> {
    Ok(journal.steps(lab_id)?.into_iter().filter(|r| r.state == StepState::Done && !skipped_by_options(&r.message)).map(|r| r.step_id).collect())
}

/// Whether lab `lab_id` has what `step` builds: the step is done by
/// building it, or the option is off now and what an earlier run built is
/// still there. A step done only because Lab options left it out built
/// nothing, so that lab does not use what the step shares with other labs.
pub fn has_built(journal: &Journal, lab_id: &str, step: &str) -> Result<bool, String> {
    Ok(journal.steps(lab_id)?.into_iter().any(|r| r.step_id == step && r.state == StepState::Done && (!skipped_by_options(&r.message) || left_behind(&r.message))))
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
        Inspection::Needed { .. } | Inspection::Unread { .. } => Effect::Create,
    }
}

/// The summary before a run, for the command line (the window draws its own
/// from the same `effect` of each step).
pub fn change_summary(plan: &[PlannedStep]) -> Vec<String> {
    let count = |scope: &str, effect: Effect| plan.iter().filter(|p| p.scope == scope && p.effect == effect).count();
    let mut lines = Vec::new();
    for (scope, name) in [("tenant", "Microsoft 365 tenant"), ("azure", "Azure subscription")] {
        // Raw: the parts that open with their count are said on the command
        // line only, inside a CHANGES row, so not texts the window lists.
        let mut parts = vec![format!(r"{} new for the lab", count(scope, Effect::Create))];
        let wide = count(scope, Effect::TenantWide);
        if wide > 0 {
            parts.push(format!(r"{wide} tenant-wide setting(s) changed"));
        }
        let you = count(scope, Effect::You);
        if you > 0 {
            parts.push(format!(r"{you} portal task(s) for you"));
        }
        parts.push(format!(r"{} already there, used as is", count(scope, Effect::Reused) + count(scope, Effect::Built)));
        let skipped = count(scope, Effect::Skipped);
        if skipped > 0 {
            parts.push(format!(r"{skipped} off in Lab options"));
        }
        let left = plan.iter().filter(|p| p.scope == scope && p.left_behind).count();
        if left > 0 {
            parts.push(format!(r"{left} of them still in the lab"));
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
    // Turning an option off removes nothing: say what stays, by name.
    let left: Vec<&str> = plan.iter().filter(|p| p.left_behind).map(|p| p.info.title).collect();
    if !left.is_empty() {
        lines.push(format!("CHANGES off in Lab options but still in the lab: {}. A run leaves them as they are; each step's line says how to remove it.", left.join(", ")));
    }
    lines.push("CHANGES deleted: nothing that was there before the lab".into());
    lines
}

/// What a step says that was not read in time.
pub(super) fn unfinished_read(limit: std::time::Duration) -> String {
    format!(
        "Reading this step did not finish within {} seconds (Microsoft throttling a busy tenant, a slow network or a slow PowerShell module). Choose Re-check; Continue hydrating also reads it again.",
        limit.as_secs()
    )
}

/// What was read, or why a notice has the step wait.
fn held(step_id: &str, read: Result<(Inspection, Vec<dns::DnsRecord>), String>) -> Result<(Inspection, Vec<dns::DnsRecord>), String> {
    let (inspection, records) = match read {
        Ok((inspection, records)) => (Ok(inspection), records),
        Err(e) => (Err(e), Vec::new()),
    };
    Ok((crate::notices::hold(step_id, inspection)?, records))
}

/// Inspect every step without changing anything.
pub async fn plan(lab: &LabContext, api: &dyn Api, journal: &Journal, catalog: &[Box<dyn Step>]) -> Result<Vec<PlannedStep>, String> {
    plan_with_progress(lab, api, journal, catalog, |_, _, _| {}).await
}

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
            let read = async {
                let done_before = journal.step_state(&lab.lab_id, info.id)? == StepState::Done;
                if web_addresses::waits(&ctx)? {
                    return Ok((Inspection::Needed { changes: web_addresses::waiting_plan(&lab.options, info.id) }, Vec::new()));
                }
                Ok((step.inspect(&ctx).await?.settled(done_before)?, step.records(&ctx).await?))
            };
            let result = tokio::time::timeout(limit, read).await.unwrap_or_else(|_| Err(unfinished_read(limit)));
            let result = held(info.id, result);
            let n = checked.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            progress(n, total, info.title);
            result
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
    for (step, read) in catalog.iter().zip(reads) {
        let info = step.info();
        let mut state = journal.step_state(&lab.lab_id, info.id)?;
        let deps: Vec<&PlannedStep> = info.depends_on.iter().filter_map(|dep| planned.iter().find(|p| p.info.id == *dep)).collect();
        let blocked_dep = deps.iter().find(|p| matches!(p.inspection, Inspection::Blocked { .. }) && !unread.contains(&p.info.id));
        let pending_dep = deps.iter().find(|p| !matches!(p.inspection, Inspection::Done { .. }));
        let (read, records) = match read {
            Ok(read) => read,
            // A step whose inputs come from an earlier step can't be
            // inspected until that step has run; show it as needed.
            Err(e) if e.starts_with("Missing lab value") => (Inspection::Needed { changes: vec![info.title.to_owned()] }, Vec::new()),
            // Read while planning: the button beside a blocked step is Re-check.
            Err(e) => {
                let why = summarize_error(&e).replace("choose Continue hydrating", "choose Re-check");
                // Built before: it stays built, as in a run.
                if state == StepState::Done {
                    (Inspection::Done { evidence: super::unchecked(&why) }, Vec::new())
                } else {
                    unread.push(info.id);
                    (Inspection::Blocked { reason: why }, Vec::new())
                }
            }
        };
        // What its own read says it costs, also while it waits for another step.
        let stated = planned_cost(&read);
        let inspection = match (blocked_dep, pending_dep, read) {
            (_, _, done @ Inspection::Done { .. }) => done,
            (Some(dep), _, _) => Inspection::Blocked { reason: format!("Waits for '{}'.", dep.info.title) },
            // An earlier step still has to run: this one is simply next in line,
            // never "your turn" and never an error yet.
            (None, Some(dep), read) => {
                if matches!(state, StepState::WaitingForUser | StepState::Failed) {
                    state = StepState::Pending;
                }
                let mut changes = vec![format!("Runs after '{}'", dep.info.title)];
                // The price for this tenant and these options is known already,
                // and the run that builds the earlier step starts it too.
                if let Inspection::Needed { changes: own } = read {
                    changes.extend(own.into_iter().filter(|line| line.starts_with(COST)));
                }
                Inspection::Needed { changes }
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
        let guide = step.guide(lab, &inspection);
        let mut queries = hunting::for_step(info.id, vms.as_ref());
        if lab.options.identity {
            queries.extend(super::identity::step_queries(info.id, &lab.lab_id));
        }
        // Built once, but the tenant no longer matches: show it as to do
        // again, with what changed, instead of a stale "done".
        let changed = state == StepState::Done && matches!(inspection, Inspection::Needed { .. });
        if changed {
            state = StepState::Pending;
        }
        let asks = if state == StepState::WaitingForUser { step.asks(&inspection) } else { None };
        let message = match state {
            StepState::WaitingForUser if asks.is_some() => asks.unwrap_or_default(),
            StepState::Failed | StepState::WaitingForUser | StepState::Running => readable_message(journal_messages.get(info.id).map(String::as_str).unwrap_or_default()),
            StepState::Pending if changed => match &inspection {
                Inspection::Needed { changes } if CHECK_STEPS.contains(&info.id) => changed_check(changes),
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
        if let Some(cost) = stated {
            info.est_monthly_usd = cost;
        } else if info.id == scenarios::CLOUD_STEP {
            if let Some(size) = journal.output(&lab.lab_id, scenarios::SIZE_KEY)? {
                info.est_monthly_usd = scenarios::monthly_usd(&size);
            }
        } else if info.id == juice_waf::STEP {
            if let Some(tier) = journal.output(&lab.lab_id, juice_waf::TIER_KEY)? {
                info.est_monthly_usd = juice_waf::front_door_usd(&tier) + juice::MONTHLY_USD;
            }
        } else if info.id == identity::SERVERS_STEP {
            info.est_monthly_usd = identity::recorded_usd(journal, &lab.lab_id)?;
        }
        let left_behind = matches!(&inspection, Inspection::Done { evidence } if left_behind(evidence));
        let previews = super::previews::of_step(info.id);
        // Said by its time, whatever a later run left as the message.
        let held = if info.id == exposure_graph::STEP && state == StepState::WaitingForUser { exposure_graph::held(journal, &lab.lab_id)? } else { None };
        let message = held.as_ref().map_or(message, |held| held.text(chrono::Utc::now().timestamp_millis()));
        let opens_at = held.map_or(0, |held| held.opens_at());
        planned.push(PlannedStep { info, inspection, state, self_attested: step.self_attested(), only_checks: step.only_checks(), guide, queries, message, scope, tenant_wide, effect, records, left_behind, previews, opens_at });
    }
    Ok(planned)
}

/// How the plan's message opens for a step that was built and no longer
/// matches Lab options or the tenant. The window looks for the same words.
const CHANGED: &str = r"Changed since it was built";

/// Steps that only read and report: a run changes nothing there, and each
/// line of their plan is whole sentences that say where the person fixes
/// what it names.
const CHECK_STEPS: &[&str] = &["perception-ready"];

/// The plan's message for a check (`CHECK_STEPS`) that passed before and
/// does not now. It opens with the `CHANGED` words like every changed
/// step's, then gives the check's lines as the sentences they are. A run
/// puts nothing right here: it checks again, and the message says so.
fn changed_check(lines: &[String]) -> String {
    let lines: Vec<String> = lines.iter().map(|line| closed(line)).collect();
    ["Changed since it was built.", &lines.join(" "), "Continue hydrating checks it again."].join(" ")
}

/// Steps still to build that cost money every month, as (title, US$):
/// everything not done, also a step that waits for a blocked one: the run
/// looks again, and builds both when what was in the way is gone. A plan
/// line "Cost: about US$<n> a month ..." gives the price for this tenant
/// (the Perception scenario's server size); else the step's estimate.
/// A step built before and only changed since (a role still to give, a new
/// shutdown time) already bills, so it adds nothing, unless its plan states
/// a price: then the change builds something billable (Front Door made
/// again as Premium). The window counts the same way.
pub fn remaining_cost(plan: &[PlannedStep], only: &[String]) -> Vec<(String, u32)> {
    plan.iter()
        .filter(|p| only.is_empty() || only.iter().any(|o| o == p.info.id))
        .filter(|p| p.info.est_monthly_usd > 0)
        .filter(|p| !p.message.starts_with(CHANGED) || planned_cost(&p.inspection).is_some())
        .filter(|p| match &p.inspection {
            Inspection::Done { .. } => false,
            // Built before: it bills already.
            Inspection::Blocked { .. } => p.state != StepState::Done,
            Inspection::Needed { .. } | Inspection::Unread { .. } => true,
        })
        .map(|p| (p.info.title.to_owned(), planned_cost(&p.inspection).unwrap_or(p.info.est_monthly_usd)))
        .collect()
}

/// How the plan line that states a price opens.
const COST: &str = r"Cost:";

/// The price line of a step built before whose resource is not there any
/// more (Save cost on another computer, a delete in the portal): the run
/// builds it again, so it bills again. None for a step not built yet, whose
/// own estimate counts.
pub(super) fn cost_again(ctx: &StepCtx<'_>, usd: u32) -> Result<Option<String>, String> {
    let built = ctx.journal.step_state(&ctx.lab.lab_id, ctx.step_id)? == StepState::Done;
    Ok(built.then(|| format!("Cost: about US${usd} a month again, because what this step built is not there any more")))
}

/// The monthly price a plan line states ("Cost: about US$75 a month…").
fn planned_cost(inspection: &Inspection) -> Option<u32> {
    let Inspection::Needed { changes } = inspection else { return None };
    changes.iter().find_map(|c| {
        let rest = c.strip_prefix(COST)?.trim_start().strip_prefix("about US$")?;
        rest.split(|ch: char| !ch.is_ascii_digit()).next()?.parse::<u32>().ok().filter(|_| rest.contains(" a month"))
    })
}
