//! Security operations recipe (milestone M3): Microsoft Sentinel on the lab
//! workspace, the Defender portal connection (unified SecOps / ISOC),
//! Defender unified RBAC, and Microsoft Perception.
//!
//! Microsoft documents the Defender portal connection, unified RBAC
//! activation and Perception setup as portal-only, so those steps are guided.
//! The portal connection is verified through the Defender XDR data connector it
//! enables; unified RBAC and Perception are confirmed by the operator.

use super::journal::Change;
use super::{Inspection, Reversibility, Step, StepCtx, StepInfo, StepMode};
use crate::api::{Api, ApiError, Method, ARM};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::time::Duration;

const SECURITY_INSIGHTS_API: &str = "2025-09-01";
/// Data connector kind of the Microsoft Defender XDR connector.
pub const XDR_CONNECTOR_KIND: &str = "MicrosoftThreatProtection";
/// The GA API leaves the Defender XDR connector out of dataConnectors lists.
const DATA_CONNECTORS_API: &str = "2025-07-01-preview";

fn workspace_url(ctx: &StepCtx<'_>) -> String {
    format!("{}/providers/Microsoft.OperationalInsights/workspaces/law-e7lab-{}", ctx.lab.rg_url(), ctx.lab.lab_id)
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

// ---------------------------------------------------------------- Sentinel

/// What to do about the Defender portal connection once the lab is gone.
pub const DEFENDER_PORTAL_UNDO: &str = "After the lab workspace is deleted, check Defender portal > Settings > Microsoft Sentinel > Workspaces: if it still lists the lab workspace, select it and choose Disconnect workspace. The app cannot read or change this connection.";

pub struct SentinelOnboard;

#[async_trait]
impl Step for SentinelOnboard {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "sentinel", stage: "Security operations", title: "Turn on Microsoft Sentinel for the lab workspace",
            why: "Sentinel on the lab workspace gives you a SIEM with the Entra logs already flowing in. It is the workspace you connect to the Defender portal for unified security operations and Perception investigations.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/azure/sentinel/quickstart-onboard",
            portal_url: Some("https://portal.azure.com/#browse/microsoft.securityinsightsarg%2Fsentinel"),
            depends_on: &["log-analytics"], est_monthly_usd: 10,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        ctx.require_output("workspaceId")?;
        Ok(match ctx.api.get_opt(&onboarding_url(ctx)).await? {
            Some(_) => Inspection::Done { evidence: format!("Sentinel is on for law-e7lab-{}.", ctx.lab.lab_id) },
            None => Inspection::Needed {
                changes: vec![
                    "Register the Microsoft.SecurityInsights resource provider on the subscription (if needed)".into(),
                    format!("Onboard workspace law-e7lab-{} to Microsoft Sentinel (31-day free trial on new workspaces)", ctx.lab.lab_id),
                ],
            },
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        register_provider(ctx.api, &ctx.lab.subscription_id, "Microsoft.SecurityInsights").await?;
        ctx.api
            .call(Method::Put, &onboarding_url(ctx), Some(json!({ "properties": { "customerManagedKey": false } })))
            .await?;
        ctx.record(Change::Created {
            label: format!("Microsoft Sentinel on law-e7lab-{}", ctx.lab.lab_id),
            delete_url: onboarding_url(ctx),
            purge_url: None,
        })?;
        Ok("Sentinel is on.".into())
    }
}

/// Registers a resource provider and waits until Azure reports it registered.
/// Registration is subscription-wide and harmless, so it is not undone.
pub async fn register_provider(api: &dyn Api, subscription_id: &str, namespace: &str) -> Result<(), String> {
    let url = format!("{ARM}/subscriptions/{subscription_id}/providers/{namespace}?api-version=2021-04-01");
    let state = |v: &Value| v.get("registrationState").and_then(Value::as_str).unwrap_or_default().to_owned();
    if state(&api.get(&url).await?) == "Registered" {
        return Ok(());
    }
    api.call(Method::Post, &url.replace("?api-version", "/register?api-version"), None).await?;
    for _ in 0..30 {
        if state(&api.get(&url).await?) == "Registered" {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_secs(10)).await;
    }
    Err(format!("Azure is still registering {namespace}. Try again in a few minutes."))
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
            portal_url: Some("https://security.microsoft.com/securitysettings/sentinel"),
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
            Inspection::Done { evidence: format!("Connected to the Defender portal (the XDR connector was seen on {when}; it is not listed on the workspace right now). Choose Do it for me to read the portal directly.") }
        } else if seen.is_some() && seen == current {
            Inspection::Done { evidence: "The Defender portal lists the lab workspace as connected (checked in the app's Defender window).".into() }
        } else {
            Inspection::Needed {
                changes: vec![
                    format!("Sign in as a Security Administrator with Owner on the subscription (you, or lab-secadmin@{})", ctx.lab.default_domain),
                    "Defender portal > System > Settings > Microsoft Sentinel > Connect a workspace".into(),
                    format!("On law-e7lab-{}, choose Connect (keep your existing primary workspace; choose Connect and set as primary only if there is none)", ctx.lab.lab_id),
                    "Already shows Connected in the portal? Choose Do it for me: it reads the portal directly. Check now alone waits for the Defender XDR connector, which can take a few minutes to appear on a new workspace".into(),
                ],
            }
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        ctx.record(Change::Manual {
            label: "Sentinel workspace connected to the Defender portal".into(),
            undo_hint: DEFENDER_PORTAL_UNDO.into(),
            portal_url: "https://security.microsoft.com/securitysettings/sentinel".into(),
        })?;
        Ok("Waiting for the portal step.".into())
    }

    async fn verify(&self, ctx: &StepCtx<'_>) -> Result<bool, String> {
        let inspection = self.inspect(ctx).await?;
        if let Inspection::Done { evidence } = &inspection {
            if evidence == XDR_EVIDENCE {
                if let Some(cid) = workspace_customer_id(ctx).await? {
                    ctx.set_output(VERIFIED_KEY, &format!("{cid} {}", chrono::Local::now().format("%Y-%m-%d %H:%M")))?;
                }
            }
        }
        Ok(matches!(inspection, Inspection::Done { .. }))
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
                return Ok(Inspection::Done { evidence: format!("The Defender portal showed unified RBAC active for Endpoints ({when}).") });
            }
        }
        if ctx.output(&attested_key(ctx.step_id))?.is_none() {
            if let Ok(page) = ctx.api.call(Method::Get, "https://graph.microsoft.com/beta/roleManagement/defender/roleDefinitions?$select=id", None).await {
                if page.get("value").and_then(Value::as_array).is_some_and(|v| !v.is_empty()) {
                    if let Ok(Some(entitlement)) = perception_entitlement(ctx.api).await {
                        return Ok(Inspection::Done {
                            evidence: format!("Unified RBAC is active: Perception is set up in this tenant ({entitlement}), which Microsoft allows only with unified RBAC on."),
                        });
                    }
                    ctx.note("Unified RBAC roles are readable; confirm the workload shows Active.");
                }
            }
        }
        attested(ctx, vec![
            "Defender portal > System > Permissions > Microsoft Defender XDR > Roles > Workload settings".into(),
            "Activate unified RBAC for at least one workload (Endpoints is a good start)".into(),
            format!("Optional: create a lab role for group LAB-E7-{} with security operations read and respond permissions", ctx.lab.lab_id),
        ])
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

// ---------------------------------------------------------------- Perception

/// Perception's pay-as-you-go entitlement is an Azure resource
/// (Microsoft.Security/serviceEntitlements) in any subscription of the tenant.
/// Returns its resource group and subscription when it is enabled.
pub async fn perception_entitlement(api: &dyn Api) -> Result<Option<String>, String> {
    match perception_billing(api).await {
        // Without Reader on the subscription that holds it, fall back to the user's confirmation.
        Err(e) if e.starts_with("Permission required") => Ok(None),
        other => other,
    }
}

/// The same read for money checks: no permission is "could not check", never "off".
pub async fn perception_billing(api: &dyn Api) -> Result<Option<String>, String> {
    let body = json!({
        "query": "resources | where type =~ 'microsoft.security/serviceentitlements' | where properties.serviceType =~ 'Perception' and properties.state =~ 'Enabled' | project subscriptionId, resourceGroup | limit 1"
    });
    match api.call(Method::Post, &format!("{ARM}/providers/Microsoft.ResourceGraph/resources?api-version=2022-10-01"), Some(body)).await {
        Ok(result) => Ok(result
            .get("data")
            .and_then(Value::as_array)
            .and_then(|rows| rows.first())
            .map(|row| format!("subscription {}, resource group {}", row.get("subscriptionId").and_then(Value::as_str).unwrap_or("?"), row.get("resourceGroup").and_then(Value::as_str).unwrap_or("?")))),
        Err(e) => Err(e.to_string()),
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
            depends_on: &["defender-urbac", "defender-portal"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if let Some(entitlement) = perception_entitlement(ctx.api).await? {
            return Ok(Inspection::Done {
                evidence: format!("Perception pay-as-you-go is enabled ({}).", entitlement),
            });
        }
        attested(ctx, vec![
            "Defender portal > Perception > Set up Perception (needs Security Administrator)".into(),
            format!("Step 1: review Estimate costs, then Enable pay as you go. When it asks where to bill, pick this lab's subscription and resource group rg-e7lab-{}. Billed per agent outcome; budgets only notify, so pick few agents for a lab", ctx.lab.lab_id),
            "Step 2: confirm Defender RBAC shows Active".into(),
            "Step 3: pick the agents, set run/view access (lab-analyst for run/view), Set up agents > Start Perception".into(),
            "Do not let Conditional Access or lifecycle policies disable the agent identities Perception creates".into(),
        ])
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        ctx.record(Change::Manual {
            label: "Microsoft Perception set up with pay-as-you-go".into(),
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
