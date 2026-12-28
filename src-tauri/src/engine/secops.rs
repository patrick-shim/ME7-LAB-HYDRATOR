//! Security operations recipe (milestone M3): Microsoft Sentinel on the lab
//! workspace, the Defender portal connection (unified SecOps / iSOC),
//! Defender unified RBAC, and Microsoft Perception.
//!
//! Microsoft documents the Defender portal connection, unified RBAC
//! activation and Perception setup as portal-only, so those steps are guided.
//! The portal connection is verified through the Defender XDR data connector it
//! enables; unified RBAC and Perception are confirmed by the operator.

use super::arm::register_provider;
use super::journal::{Change, StepState};
use super::{Inspection, Reversibility, Step, StepCtx, StepInfo, StepMode};
use crate::api::{Api, ApiError, Method, ARM, GRAPH};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::time::Duration;

const SECURITY_INSIGHTS_API: &str = "2025-09-01";
/// Data connector kind of the Microsoft Defender XDR connector.
/// The label of the reminder Hydrate records for Perception: Dehydrate's
/// own line for Perception carries it (the access its agents were given is
/// on other lines).
pub const PERCEPTION_LABEL: &str = "Microsoft Perception set up with pay-as-you-go";

pub const XDR_CONNECTOR_KIND: &str = "MicrosoftThreatProtection";
/// The GA API leaves the Defender XDR connector out of dataConnectors lists.
const DATA_CONNECTORS_API: &str = "2025-07-01-preview";

fn workspace_url(ctx: &StepCtx<'_>) -> String {
    format!("{}/providers/Microsoft.OperationalInsights/workspaces/{}", ctx.lab.rg_url(), ctx.lab.workspace_name())
}

fn onboarding_url(ctx: &StepCtx<'_>) -> String {
    format!(
        "{}/providers/Microsoft.SecurityInsights/onboardingStates/default?api-version={SECURITY_INSIGHTS_API}",
        workspace_url(ctx)
    )
}

pub(super) fn attested_key(step_id: &str) -> String {
    format!("attested:{step_id}")
}

/// Inspection for a step that only the operator can confirm.
pub(super) fn attested(ctx: &StepCtx<'_>, changes: Vec<String>) -> Result<Inspection, String> {
    Ok(match ctx.output(&attested_key(ctx.step_id))? {
        Some(when) => Inspection::Done { evidence: format!("You confirmed this on {when}.") },
        None => Inspection::Needed { changes },
    })
}

/// The same step when the read that would show it failed: your confirmation
/// decides if there is one, else what was known before.
pub(super) fn unread(ctx: &StepCtx<'_>, why: String, changes: Vec<String>) -> Result<Inspection, String> {
    ctx.note(why.clone());
    Ok(match attested(ctx, changes)? {
        Inspection::Needed { changes } => Inspection::Unread { why, otherwise: changes },
        known => known,
    })
}

// ---------------------------------------------------------------- Sentinel

/// What to do about the Defender portal connection once the lab is gone.
pub const DEFENDER_PORTAL_UNDO: &str = "After the lab workspace is deleted, check Defender portal > System > Settings > Microsoft Sentinel > SIEM workspaces: if it still lists the lab workspace, select it and choose Disconnect workspace. The app cannot read or change this connection.";

pub struct SentinelOnboard;

#[async_trait]
impl Step for SentinelOnboard {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "sentinel", stage: "Security operations", title: "Turn on Microsoft Sentinel for the lab workspace",
            why: "Sentinel on the lab workspace gives you a SIEM (a system that collects logs and raises alerts) with the Entra logs already flowing in. It is the workspace you connect to the Defender portal for unified security operations and Perception investigations.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/azure/sentinel/quickstart-onboard",
            portal_url: Some("https://portal.azure.com/#browse/microsoft.securityinsightsarg%2Fsentinel"),
            depends_on: &["log-analytics"], est_monthly_usd: 10,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        ctx.require_output("workspaceId")?;
        Ok(match ctx.get_opt_registered(&onboarding_url(ctx)).await? {
            Some(_) => Inspection::Done { evidence: format!("Sentinel is on for {}.", ctx.lab.workspace_name()) },
            None => {
                let mut changes = vec![
                    "Register the Microsoft.SecurityInsights resource provider on the subscription (if needed)".into(),
                    format!("Onboard workspace {} to Microsoft Sentinel (31-day free trial on new workspaces)", ctx.lab.workspace_name()),
                ];
                changes.extend(super::plan::cost_again(ctx, self.info().est_monthly_usd)?);
                Inspection::Needed { changes }
            }
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        register_provider(ctx, "Microsoft.SecurityInsights").await?;
        ctx.api
            .call(Method::Put, &onboarding_url(ctx), Some(json!({ "properties": { "customerManagedKey": false } })))
            .await?;
        ctx.record(Change::Created {
            label: format!("Microsoft Sentinel on {}", ctx.lab.workspace_name()),
            delete_url: onboarding_url(ctx),
            purge_url: None,
        })?;
        Ok("Sentinel is on.".into())
    }
}

// ---------------------------------------------------------------- Defender portal

/// The workspace's Log Analytics customer ID, which the Defender portal uses.
async fn workspace_customer_id(ctx: &StepCtx<'_>) -> Result<Option<String>, String> {
    let Some(id) = ctx.output("workspaceId")? else { return Ok(None) };
    let record = ctx.api.get_opt(&format!("{ARM}{id}?api-version=2023-09-01")).await?;
    Ok(record.and_then(|r| r.pointer("/properties/customerId").and_then(Value::as_str).map(str::to_owned)))
}

pub struct DefenderPortalConnect;

#[async_trait]
impl Step for DefenderPortalConnect {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "defender-portal", stage: "Security operations", title: "Connect the workspace to the Defender portal (unified SecOps)",
            why: "Connecting Sentinel to the Defender portal brings incidents and hunting into one place and turns on the Defender XDR connector. If the tenant already has a primary workspace, the lab workspace connects as a secondary and the primary is left alone. Microsoft only offers this in the portal.",
            mode: StepMode::Guided, reversibility: Reversibility::Partial,
            learn_url: "https://learn.microsoft.com/en-us/unified-secops/microsoft-sentinel-onboard",
            portal_url: Some("https://security.microsoft.com/sentinelsettings/siem-workspaces"),
            depends_on: &["sentinel"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        ctx.require_output("workspaceId")?;
        let url = format!(
            "{}/providers/Microsoft.SecurityInsights/dataConnectors?api-version={DATA_CONNECTORS_API}",
            workspace_url(ctx)
        );
        // Every page: a workspace with many connectors lists XDR later.
        let connectors = match ctx.api.list(&url).await {
            Ok(all) => all,
            Err(ApiError::NotFound(_)) => vec![],
            // Sentinel is not on yet (the Sentinel step runs first).
            Err(e) if e.to_string().contains("not onboarded to Microsoft Sentinel") => {
                return Ok(Inspection::Needed { changes: vec!["Connect the workspace after Sentinel is on".into()] })
            }
            Err(e) => return Err(e.into()),
        };
        let xdr = connectors
            .iter()
            .any(|c| c.get("kind").and_then(Value::as_str).is_some_and(|k| k.eq_ignore_ascii_case(XDR_CONNECTOR_KIND)));
        // A secondary workspace does not always get the XDR connector; the app's
        // Defender window records the workspace it saw connected in the portal.
        let seen = ctx.output("defenderPortalWorkspace")?;
        // Seen once for this very workspace: the listing has been seen to drop the XDR connector
        // again later while the portal still shows the workspace connected (l4bfe4, 11:21 and 12:36).
        // Stored as "<workspace customerId> <when>" by verify, never here: a plan only reads.
        let verified = ctx.output(VERIFIED_KEY)?;
        let current = if xdr || (seen.is_none() && verified.is_none()) { None } else { workspace_customer_id(ctx).await? };
        let verified_when = verified.as_deref().and_then(|v| v.split_once(' ')).filter(|(cid, _)| current.as_deref() == Some(*cid)).map(|(_, when)| when.to_owned());
        Ok(if xdr {
            Inspection::Done { evidence: XDR_EVIDENCE.into() }
        } else if let Some(when) = verified_when {
            Inspection::Done { evidence: format!("Connected to the Defender portal (the XDR connector was seen on {when}; it is not listed on the workspace right now). To check, open the Defender portal > System > Settings > Microsoft Sentinel (command line: portal --step defender-portal).") }
        } else if seen.is_some() && seen == current {
            Inspection::Done { evidence: "The Defender portal lists the lab workspace as connected (checked in the app's Defender window).".into() }
        } else {
            Inspection::Needed {
                changes: vec![
                    "Sign in with your admin account (Security Administrator, and Owner on the lab subscription)".into(),
                    "Defender portal > System > Settings > Microsoft Sentinel > SIEM workspaces".into(),
                    format!("On {}, choose Connect (keep your existing primary workspace; choose Connect and set as primary only if there is none)", ctx.lab.workspace_name()),
                    "Already shows Connected in the portal? Choose Do it for me: it reads the portal directly. Check now alone waits for the Defender XDR connector, which can take a few minutes to appear on a new workspace".into(),
                ],
            }
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        ctx.record(Change::Manual {
            label: "Sentinel workspace connected to the Defender portal".into(),
            undo_hint: DEFENDER_PORTAL_UNDO.into(),
            portal_url: "https://security.microsoft.com/sentinelsettings/siem-workspaces".into(),
        })?;
        Ok("Waiting for the portal step.".into())
    }

    async fn verify(&self, ctx: &StepCtx<'_>) -> Result<bool, String> {
        let inspection = self.inspect(ctx).await?;
        if let Inspection::Done { evidence } = &inspection {
            self.found_done(ctx, evidence).await?;
        }
        Ok(matches!(inspection, Inspection::Done { .. }))
    }

    /// The listing drops the XDR connector now and then (on a live lab: seen at 17:17,
    /// 17:26 gone): a run that sees it keeps it, so the run's next check and
    /// the Perception steps after it still count the workspace as connected.
    async fn found_done(&self, ctx: &StepCtx<'_>, evidence: &str) -> Result<(), String> {
        if evidence == XDR_EVIDENCE {
            if let Some(cid) = workspace_customer_id(ctx).await? {
                ctx.set_output(VERIFIED_KEY, &format!("{cid} {}", chrono::Local::now().format("%Y-%m-%d %H:%M")))?;
            }
        }
        Ok(())
    }

    fn verify_timeout(&self) -> Duration {
        Duration::from_secs(180)
    }
}

/// Where the Defender portal connection was last seen, for this workspace only.
pub const VERIFIED_KEY: &str = "defenderPortalVerified";
const XDR_EVIDENCE: &str = "The Defender XDR connector is on, so the workspace is connected to the Defender portal.";

// ---------------------------------------------------------------- unified RBAC

pub struct DefenderUrbac;

#[async_trait]
impl Step for DefenderUrbac {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "defender-urbac", stage: "Security operations", title: "Activate Defender unified RBAC",
            why: "Perception setup stops unless Defender unified role-based access control is active for at least one workload. Unified RBAC is also how you give the lab personas scoped Defender permissions.",
            mode: StepMode::Guided, reversibility: Reversibility::Partial,
            learn_url: "https://learn.microsoft.com/en-us/defender-xdr/activate-defender-rbac",
            portal_url: Some("https://security.microsoft.com/mtp_roles"),
            depends_on: &[], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        // Graph shows unified RBAC role definitions, but not whether a
        // workload is activated. Two things prove it: your confirmation, or
        // Perception already set up in the tenant (Perception setup stops
        // unless unified RBAC is active for a workload).
        // Only when the window that saw it was signed in to this lab's tenant (older records carry no tenant and do not count).
        if let Some((tenant, when)) = ctx.output("defenderUrbacActive")?.as_deref().and_then(|v| v.split_once(' ')) {
            if !tenant.is_empty() && tenant.eq_ignore_ascii_case(&ctx.lab.tenant_id) {
                let workloads = workload_names(ctx.output("defenderUrbacWorkloads")?.as_deref().unwrap_or("Mde"));
                return Ok(Inspection::Done { evidence: format!("The Defender portal showed unified RBAC active for {workloads} ({when}).") });
            }
        }
        let changes = vec![
            "Defender portal > System > Permissions > Microsoft Defender XDR > Roles > Workload settings".into(),
            "Activate unified RBAC for every workload listed (Endpoints, Office 365, Identity, Cloud Apps and each Microsoft Sentinel workspace); Perception needs at least one and works best with all".into(),
            format!("Optional: create a lab role for group {} with security operations read and respond permissions", ctx.lab.group_name()),
        ];
        if ctx.output(&attested_key(ctx.step_id))?.is_none() {
            let roles = match ctx.api.call(Method::Get, "https://graph.microsoft.com/beta/roleManagement/defender/roleDefinitions?$select=id", None).await {
                Ok(page) => page.get("value").and_then(Value::as_array).is_some_and(|v| !v.is_empty()),
                Err(e) => return unread(ctx, format!("The app could not read Defender's roles: {e}"), changes),
            };
            if roles {
                match perception_billing(ctx.api).await {
                    Ok(Some(entitlement)) => {
                        return Ok(Inspection::Done {
                            evidence: format!("Unified RBAC is active: Perception is set up in this tenant ({entitlement}), which Microsoft allows only with unified RBAC on."),
                        })
                    }
                    Ok(None) => ctx.note("Unified RBAC roles are readable; confirm the workload shows Active."),
                    Err(e) => return unread(ctx, format!("The app could not check whether Perception is set up: {e}"), changes),
                }
            }
        }
        attested(ctx, changes)
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        ctx.record(Change::Manual {
            label: "Defender unified RBAC activated".into(),
            undo_hint: "Tenant-wide. Usually left on. To revert, deactivate the workload in Permissions > Microsoft Defender XDR > Roles > Workload settings and delete any lab role you created.".into(),
            portal_url: "https://security.microsoft.com/mtp_roles".into(),
        })?;
        Ok("Waiting for you to confirm.".into())
    }

    fn self_attested(&self) -> bool {
        true
    }
}

/// The Defender workloads a unified RBAC record names, in plain words.
pub fn workload_names(codes: &str) -> String {
    let names: Vec<&str> = codes
        .split(',')
        .filter_map(|c| match c.trim() {
            "Mde" => Some("Defender for Endpoint"),
            "Mdo" => Some("Defender for Office 365"),
            "Mdi" => Some("Defender for Identity"),
            "Mda" => Some("Defender for Cloud Apps"),
            _ => None,
        })
        .collect();
    if names.is_empty() { "Defender for Endpoint".into() } else { names.join(", ") }
}

/// Defender workloads with unified RBAC not yet shown active, from the record the Defender window left.
pub fn workloads_missing(codes: &str) -> Vec<&'static str> {
    let have: Vec<&str> = codes.split(',').map(str::trim).collect();
    [("Mde", "Defender for Endpoint"), ("Mdo", "Defender for Office 365"), ("Mdi", "Defender for Identity"), ("Mda", "Defender for Cloud Apps")]
        .into_iter()
        .filter(|(c, _)| !have.contains(c))
        .map(|(_, n)| n)
        .collect()
}

// ---------------------------------------------------------------- Perception

/// Perception's pay-as-you-go entitlement is an Azure resource
/// (Microsoft.Security/serviceEntitlements) in any subscription of the tenant.
/// Returns its resource group and subscription when it is enabled. No
/// permission is "could not check", never "off".
pub async fn perception_billing(api: &dyn Api) -> Result<Option<String>, String> {
    Ok(perception_billing_at(api).await?.map(|(subscription, group)| format!("subscription {subscription}, resource group {group}")))
}

/// Perception lists playbooks: it is on, wherever it bills.
pub fn playbooks_listed(answer: &Value) -> bool {
    answer.get("value").and_then(Value::as_array).is_some_and(|a| !a.is_empty())
}

/// Whether Perception may still bill, as Dehydrate and the readiness check
/// both read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PerceptionBilling {
    /// Pay-as-you-go found, in this subscription and resource group.
    On(String),
    /// Not in a subscription you can read (Resource Graph lists only those),
    /// but Perception still answers with its playbooks: it bills somewhere.
    OutOfView,
    /// Not found, and Perception does not answer in this tenant.
    Off,
}

pub async fn perception_billing_state(api: &dyn Api) -> Result<PerceptionBilling, String> {
    if let Some(where_) = perception_billing(api).await? {
        return Ok(PerceptionBilling::On(where_));
    }
    Ok(if perception_answers(api).await? { PerceptionBilling::OutOfView } else { PerceptionBilling::Off })
}

/// Whether Perception is on in the tenant, as it answers with its playbooks.
/// Microsoft refuses a tenant without it, and a lab app without the
/// permission to read it: that refusal, like any other failure, is an error,
/// since nothing says that Perception is off. So is a list of playbooks that
/// is not there: Microsoft moved it, and Perception may still bill.
pub async fn perception_answers(api: &dyn Api) -> Result<bool, ApiError> {
    match api.get_opt(&format!("{GRAPH}/beta/security/agenticSecurity/playbookDefinitions")).await {
        Ok(Some(answer)) if answer.get("value").is_some_and(Value::is_array) => Ok(playbooks_listed(&answer)),
        Ok(Some(_)) => Err(ApiError::failed(crate::api::UNREADABLE_LIST)),
        Ok(None) => Err(ApiError::failed(super::errors::MOVED)),
        Err(e) if e.status() == Some(403) && api.has_scope(r"Perception.Read.All").await != Some(false) => Ok(false),
        Err(e) => Err(e),
    }
}

/// Where Perception pay-as-you-go is enabled: (subscription, resource group).
pub async fn perception_billing_at(api: &dyn Api) -> Result<Option<(String, String)>, String> {
    Ok(perception_entitlement_at(api).await?.map(|e| (e.subscription, e.resource_group)))
}

/// The resource that turns on Perception pay-as-you-go, as Azure Resource Graph sees it.
#[derive(Clone, Debug, PartialEq)]
pub struct PerceptionEntitlement {
    pub id: String,
    pub subscription: String,
    pub resource_group: String,
}

/// Perception's pay-as-you-go entitlement, if any subscription you can read has it on.
pub async fn perception_entitlement_at(api: &dyn Api) -> Result<Option<PerceptionEntitlement>, String> {
    let body = json!({
        "query": "resources | where type =~ 'microsoft.security/serviceentitlements' | where properties.serviceType =~ 'Perception' and properties.state =~ 'Enabled' | project id, subscriptionId, resourceGroup | limit 1"
    });
    let text = |row: &Value, key: &str| row.get(key).and_then(Value::as_str).unwrap_or("?").to_owned();
    match api.call(Method::Post, &format!("{ARM}/providers/Microsoft.ResourceGraph/resources?api-version=2022-10-01"), Some(body)).await {
        Ok(result) => Ok(result.get("data").and_then(Value::as_array).ok_or("Azure Resource Graph's answer held no list.")?.first().map(|row| PerceptionEntitlement {
            id: row.get("id").and_then(Value::as_str).unwrap_or_default().to_owned(),
            subscription: text(row, "subscriptionId"),
            resource_group: text(row, "resourceGroup"),
        })),
        Err(e) => Err(e.to_string()),
    }
}

// ------------------------------------------------- Perception readiness

const SECURITY_ADMIN: &str = "194ae4cb-b126-40b2-bd5b-6091b380977d";
const GLOBAL_ADMIN: &str = "62e90394-69f5-4237-9190-012177145e10";

/// How the line of a prerequisite that holds the check back opens.
const MISSING: &str = "Still missing";
/// And that of one that costs money, which never holds it back.
const CHOICE: &str = "Your choice";

/// The lines of the prerequisites that open with `mark`.
fn opening(lines: &[String], mark: &str) -> Vec<String> {
    lines.iter().filter(|line| line.starts_with(mark)).cloned().collect()
}

/// What the prerequisites step asks: what is missing, then what costs money.
fn prerequisites_missing(lines: &[String]) -> String {
    let asked = format!("Perception is not ready yet. {} This step turns done by itself once that is put right.", opening(lines, MISSING).join(" | "));
    let choices = opening(lines, CHOICE);
    if choices.is_empty() {
        return asked;
    }
    [asked, format!("Costs you decide on (not needed to go on): {}.", choices.join(" | "))].join(" ")
}

/// One prerequisite of Perception and whether the tenant has it.
#[derive(Clone, Debug, PartialEq)]
pub struct Prerequisite {
    pub name: &'static str,
    pub ok: Option<bool>,
    /// What was found, or what to do (with the cost, when it costs money).
    pub detail: String,
}

impl Prerequisite {
    /// Costs money, so it is your choice: never a blocker.
    fn optional(&self) -> bool {
        matches!(self.name, "Perception pay-as-you-go" | "Defender CSPM plan" | "Defender for Servers Plan 2")
    }

    fn line(&self) -> String {
        // A sentence of its own for each, so that the window can translate it.
        match self.ok {
            Some(true) => format!("Already done: {}. {}", self.name, self.detail),
            Some(false) if self.optional() => format!("Your choice: {}. {}", self.name, self.detail),
            Some(false) => format!("Still missing: {}. {}", self.name, self.detail),
            None => format!("Check yourself: {}. {}", self.name, self.detail),
        }
    }
}

/// Reads every prerequisite of Perception. Never changes anything: what costs
/// money is listed with its cost for you to turn on.
pub async fn perception_prerequisites(ctx: &StepCtx<'_>) -> Result<Vec<Prerequisite>, String> {
    let mut list = Vec::new();
    let sub = &ctx.lab.subscription_id;

    // Setup needs Security Administrator (Global Administrator includes it).
    let roles = ctx.api.list(&format!("{GRAPH}/v1.0/me/transitiveMemberOf/microsoft.graph.directoryRole?$select=roleTemplateId")).await;
    list.push(match roles {
        Ok(roles) => {
            let has = roles.iter().any(|r| matches!(r.get("roleTemplateId").and_then(Value::as_str), Some(SECURITY_ADMIN | GLOBAL_ADMIN)));
            Prerequisite {
                name: "Security Administrator for your admin account",
                ok: Some(has),
                detail: if has { "Active.".into() } else { "Activate it (the step 'Give your admin account the roles the lab needs' grants it), then check again.".into() },
            }
        }
        Err(e) => Prerequisite { name: "Security Administrator for your admin account", ok: None, detail: format!("Could not read your roles: {e}") },
    });

    // Unified RBAC on every Defender workload: no API shows the workload switches.
    let urbac = ctx.journal.step_state(&ctx.lab.lab_id, "defender-urbac")? == StepState::Done;
    let seen = ctx.output("defenderUrbacWorkloads")?;
    list.push(Prerequisite {
        name: "Defender unified RBAC on all workloads",
        ok: if urbac { Some(true) } else { Some(false) },
        detail: if urbac {
            match seen.as_deref().filter(|s| !s.is_empty()) {
                Some(codes) => {
                    let missing = workloads_missing(codes);
                    if missing.is_empty() {
                        format!("Active for {}. Check each Microsoft Sentinel workspace in Workload settings too.", workload_names(codes))
                    } else {
                        format!("Active for {}; not active for {} (usually not in this tenant's licence; Perception's agents for it then have less to read). Do it for me in 'Activate Defender unified RBAC' tries again.", workload_names(codes), missing.join(", "))
                    }
                }
                None => "Confirmed in the step 'Activate Defender unified RBAC'. Perception works best with every workload Active: Do it for me there activates the rest.".into(),
            }
        } else {
            "Finish the step 'Activate Defender unified RBAC' and activate every workload.".into()
        },
    });

    // The Sentinel workspace in the Defender portal; the data lake needs it Primary.
    let portal = ctx.journal.step_state(&ctx.lab.lab_id, "defender-portal")? == StepState::Done;
    list.push(Prerequisite {
        name: "Lab workspace connected to the Defender portal",
        ok: Some(portal),
        detail: if portal { "Connected.".into() } else { "Finish the step 'Connect the workspace to the Defender portal'.".into() },
    });
    list.push(Prerequisite {
        name: "Lab workspace is the Primary workspace (for the Sentinel data lake)",
        ok: None,
        detail: "Defender portal > System > Settings > Microsoft Sentinel > SIEM workspaces: the lab workspace must show Primary. If another workspace is Primary, Perception still runs, but agents that read the data lake use that workspace.".into(),
    });

    // Granting the agents their Azure roles needs roleAssignments/write on the subscription.
    if !sub.is_empty() {
        let url = format!("{ARM}/subscriptions/{sub}/providers/Microsoft.Authorization/permissions?api-version=2022-04-01");
        list.push(match ctx.api.list(&url).await {
            Ok(perms) => {
                let can = may_do(&perms, "Microsoft.Authorization/roleAssignments/write");
                Prerequisite {
                    name: "Right to grant the agents Azure roles on the lab subscription",
                    ok: Some(can),
                    detail: if can {
                        "You can assign roles (Owner, User Access Administrator or Role Based Access Control Administrator).".into()
                    } else {
                        "You cannot assign roles there (Contributor and Reader cannot). Ask a subscription Owner for Owner or Role Based Access Control Administrator: the Recon agent needs Reader, Key Vault Reader, Log Analytics Reader and Security Reader there.".into()
                    },
                }
            }
            Err(e) => Prerequisite { name: "Right to grant the agents Azure roles on the lab subscription", ok: None, detail: format!("Could not read your permissions: {e}") },
        });

        // Defender for Cloud plans some agents read from. They cost money: listed, never switched on here.
        for (plan, want_sub, name, cost) in [
            ("CloudPosture", None, "Defender CSPM plan", "about US$5 per billable resource a month"),
            ("VirtualMachines", Some("P2"), "Defender for Servers Plan 2", "about US$15 per server a month"),
        ] {
            let url = format!("{ARM}/subscriptions/{sub}/providers/Microsoft.Security/pricings/{plan}?api-version=2024-01-01");
            list.push(match ctx.api.get(&url).await {
                Ok(p) => {
                    let props = p.get("properties").cloned().unwrap_or_default();
                    let tier = props.get("pricingTier").and_then(Value::as_str).unwrap_or_default();
                    let sub_plan = props.get("subPlan").and_then(Value::as_str).unwrap_or_default();
                    let on = tier.eq_ignore_ascii_case("Standard") && want_sub.is_none_or(|w| sub_plan.eq_ignore_ascii_case(w));
                    Prerequisite {
                        name,
                        ok: Some(on),
                        detail: if on {
                            "On.".into()
                        } else {
                            format!("Off. Costs {cost}. Turn it on in Defender for Cloud > Environment settings > the lab subscription > Defender plans if you want the agents that use it.")
                        },
                    }
                }
                Err(e) => Prerequisite { name, ok: None, detail: format!("Could not read the plan: {e}") },
            });
        }
    }

    // The Perception API answers once Perception.Read.All is granted (Tenant setup).
    list.push(match ctx.api.get(&format!("{GRAPH}/beta/security/agenticSecurity/playbookDefinitions")).await {
        Ok(_) => Prerequisite { name: "Perception API readable", ok: Some(true), detail: "Readable.".into() },
        Err(ApiError::Permission(_)) | Err(ApiError::NotFound(_)) => Prerequisite {
            name: "Perception API readable",
            ok: None,
            detail: "Not readable yet: on Connect, choose Set up this tenant again so the app is granted Perception.Read.All, or Perception is not offered in this tenant yet.".into(),
        },
        Err(e) => Prerequisite { name: "Perception API readable", ok: None, detail: format!("Could not read it: {e}") },
    });

    // Pay-as-you-go: shown, never enabled by the app.
    list.push(match perception_billing(ctx.api).await {
        Ok(Some(where_)) => Prerequisite { name: "Perception pay-as-you-go", ok: Some(true), detail: format!("Enabled ({where_}). Charges follow agent use.") },
        Ok(None) => Prerequisite {
            name: "Perception pay-as-you-go",
            ok: Some(false),
            detail: "Not found in a subscription you can read. If Perception is not set up yet, you enable it in the Perception setup wizard after reviewing Estimate costs; it bills per agent outcome. If a colleague set it up with billing in their own subscription, it is on and the final Perception check confirms it. The app never turns it on.".into(),
        },
        Err(e) => Prerequisite { name: "Perception pay-as-you-go", ok: None, detail: format!("Could not check: {e}") },
    });
    Ok(list)
}

/// Ready for Perception when nothing required is missing. Pay-as-you-go and
/// the paid plans are your decision, so their absence does not hold it back.
pub fn perception_ready(list: &[Prerequisite]) -> bool {
    list.iter().all(|p| p.ok != Some(false) || p.optional())
}

pub struct PerceptionReadiness;

#[async_trait]
impl Step for PerceptionReadiness {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "perception-readiness", stage: "Security operations", title: "Check Perception's prerequisites",
            why: "Perception needs Security Administrator, unified RBAC on every Defender workload, the lab workspace in the Defender portal and the right to grant its agents roles. This step reads each one and lists what is done and what is missing, with costs, before you open the setup wizard.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/security/agentic-security/agentic-security-get-started",
            portal_url: Some("https://security.microsoft.com/"),
            depends_on: &["defender-urbac", "defender-portal"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        let list = perception_prerequisites(ctx).await?;
        Ok(if perception_ready(&list) {
            let lines: Vec<String> = list.iter().map(Prerequisite::line).collect();
            Inspection::Done { evidence: format!("Ready for Perception. {}", lines.join(" | ")) }
        } else {
            // What is in place already needs nothing from you.
            Inspection::Needed { changes: list.iter().filter(|item| item.ok != Some(true)).map(Prerequisite::line).collect() }
        })
    }

    fn only_checks(&self) -> bool {
        true
    }

    fn asks(&self, found: &Inspection) -> Option<String> {
        let Inspection::Needed { changes } = found else { return None };
        Some(prerequisites_missing(changes))
    }

    /// The clicks for what is missing: a paid plan that is off is a choice.
    fn guide(&self, _lab: &super::LabContext, found: &Inspection) -> Vec<super::guides::GuideItem> {
        let Inspection::Needed { changes } = found else { return Vec::new() };
        super::guides::for_findings(self.info().id, &opening(changes, MISSING))
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        // Nothing here is changed by the app: what is missing is yours to do.
        let list = perception_prerequisites(ctx).await?;
        let lines: Vec<String> = list.iter().map(Prerequisite::line).collect();
        Err([super::NEEDS_PORTAL, &prerequisites_missing(&lines)].join(" "))
    }
}

pub struct Perception;

#[async_trait]
impl Step for Perception {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "perception", stage: "Security operations", title: "Set up Microsoft Perception",
            why: "Perception runs security agents that investigate alerts in the Defender portal. Setup turns on pay-as-you-go billing, checks unified RBAC, and creates Entra agent identities for the agents you pick.",
            mode: StepMode::Guided, reversibility: Reversibility::Partial,
            learn_url: "https://learn.microsoft.com/en-us/security/agentic-security/agentic-security-get-started",
            portal_url: Some("https://security.microsoft.com/"),
            depends_on: &["perception-readiness"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        let changes = vec![
            "Defender portal > Perception > Set up Perception (needs Security Administrator)".into(),
            format!("Step 1: review Estimate costs, then Enable pay as you go. When it asks where to bill, pick this lab's subscription and resource group {}. Billed per agent outcome; budgets only notify, so pick few agents for a lab", ctx.lab.resource_group()),
            "Step 2: confirm Defender RBAC shows Active".into(),
            "Step 3: pick the agents, set run/view access (lab-analyst for run/view), Set up agents > Start Perception".into(),
            "Then Perception > Agents > Set up on each agent listed as ready for setup: the Recon Agent, and the Incident Remediation Agent and the Threat Hunting Agent (both in preview) when your tenant offers them".into(),
            "Do not let Conditional Access or lifecycle policies disable the agent identities Perception creates".into(),
        ];
        match perception_billing(ctx.api).await {
            Ok(Some(entitlement)) => Ok(Inspection::Done { evidence: format!("Perception pay-as-you-go is enabled ({entitlement}).") }),
            Ok(None) => attested(ctx, changes),
            // Without Reader on the subscription that holds it, your confirmation decides.
            Err(e) if e.starts_with("Permission required") => unread(ctx, format!("The app could not check whether Perception is set up: {e}"), changes),
            Err(e) => Err(e),
        }
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        ctx.record(Change::Manual {
            label: PERCEPTION_LABEL.into(),
            undo_hint: "Defender portal > Perception > Agents: pause or remove each agent, then turn off pay as you go in Perception settings (billing placed in the lab resource group also ends when that group is deleted). Check Entra ID > Agent identities for leftovers. Charges continue while agents run.".into(),
            portal_url: "https://security.microsoft.com/".into(),
        })?;
        Ok("Waiting for you to confirm.".into())
    }

    fn self_attested(&self) -> bool {
        true
    }
}

pub fn attest(ctx: &StepCtx<'_>) -> Result<(), String> {
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    ctx.set_output(&attested_key(ctx.step_id), &today)
}

/// Whether an Azure action pattern covers an action: case-insensitive, and
/// `*` stands for any run of characters (`Microsoft.Authorization/*/Write`
/// covers `roleAssignments/write`).
pub fn action_matches(pattern: &str, action: &str) -> bool {
    fn go(p: &[u8], a: &[u8]) -> bool {
        match p.split_first() {
            None => a.is_empty(),
            Some((b'*', rest)) => (0..=a.len()).any(|i| go(rest, &a[i..])),
            Some((c, rest)) => a.split_first().is_some_and(|(x, tail)| x.eq_ignore_ascii_case(c) && go(rest, tail)),
        }
    }
    go(pattern.as_bytes(), action.as_bytes())
}

/// Whether the permissions Azure lists for the caller allow an action: some
/// entry's actions cover it and that entry's notActions do not.
pub fn may_do(permissions: &[Value], action: &str) -> bool {
    let covers = |p: &Value, key: &str| p.get(key).and_then(Value::as_array).is_some_and(|a| a.iter().filter_map(Value::as_str).any(|x| action_matches(x, action)));
    permissions.iter().any(|p| covers(p, "actions") && !covers(p, "notActions"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn azure_action_wildcards_match_like_azure_does() {
        let write = "Microsoft.Authorization/roleAssignments/write";
        assert!(action_matches("*", write));
        assert!(action_matches("Microsoft.Authorization/*", write));
        assert!(action_matches("microsoft.authorization/*/WRITE", write));
        assert!(!action_matches("Microsoft.Authorization/*/read", write));
        assert!(!action_matches("Microsoft.Compute/*", write));
        let owner = [json!({"actions": ["*"], "notActions": []})];
        let contributor = [json!({"actions": ["*"], "notActions": ["Microsoft.Authorization/*/Delete", "Microsoft.Authorization/*/Write", "Microsoft.Authorization/elevateAccess/Action"]})];
        let rbac_admin = [json!({"actions": ["Microsoft.Authorization/roleAssignments/write", "*/read"], "notActions": []})];
        assert!(may_do(&owner, write));
        assert!(!may_do(&contributor, write));
        assert!(may_do(&rbac_admin, write));
        // Contributor beside a separate role administrator assignment.
        assert!(may_do(&[contributor[0].clone(), rbac_admin[0].clone()], write));
    }
}
