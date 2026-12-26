//! The Azure landing zone: the lab's resource group, its Log Analytics
//! workspace, Entra logs sent there, and the budget alert.

use super::field;
use crate::api::{Method, ARM};
use crate::engine::journal::Change;
use crate::engine::naming::{lab_of, named, tag};
use crate::engine::{Inspection, Reversibility, Step, StepCtx, StepInfo, StepMode};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::time::Duration;

pub struct ResourceGroup;

#[async_trait]
impl Step for ResourceGroup {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "resource-group", stage: "Azure", title: "Create the lab resource group",
            why: "All Azure resources for this lab live in one resource group, so pausing, costing and deleting the lab is one boundary.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/azure/azure-resource-manager/management/manage-resource-groups-portal",
            portal_url: Some("https://portal.azure.com/#browse/resourcegroups"),
            depends_on: &[], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        let url = format!("{}?api-version=2021-04-01", ctx.lab.rg_url());
        Ok(match ctx.api.get_opt(&url).await? {
            Some(rg) if rg.pointer("/properties/provisioningState").and_then(Value::as_str) == Some("Deleting") => Inspection::Needed {
                changes: vec![format!("Wait for the earlier {} to finish deleting, then create it again", ctx.lab.resource_group())],
            },
            Some(rg) => {
                let owned = lab_of(&rg) == ctx.lab.lab_id;
                if owned && !ctx.recorded(&url)? {
                    Inspection::Needed { changes: vec![format!("Continue with {}, already made for this lab (by an earlier run that was cut off, or on another computer)", ctx.lab.resource_group())] }
                } else if owned {
                    Inspection::Done { evidence: format!("{} exists in {}.", ctx.lab.resource_group(), field(&rg, "location")) }
                } else {
                    Inspection::Blocked { reason: format!("{} exists but is not tagged for this lab.", ctx.lab.resource_group()) }
                }
            }
            None => Inspection::Needed { changes: vec![format!("Create {} in {}", ctx.lab.resource_group(), ctx.lab.options.region)] },
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let url = format!("{}?api-version=2021-04-01", ctx.lab.rg_url());
        // A cost cleanup or dehydrate may still be deleting the old group.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30 * 60);
        while let Some(rg) = ctx.api.get_opt(&url).await? {
            if rg.pointer("/properties/provisioningState").and_then(Value::as_str) != Some("Deleting") {
                if lab_of(&rg) != ctx.lab.lab_id {
                    return Err(format!("{} exists but is not tagged for this lab.", ctx.lab.resource_group()));
                }
                // Made for this lab on another computer: everything in it is the lab's.
                ctx.adopt(&format!("Resource group {}", ctx.lab.resource_group()), &url, None)?;
                return Ok(format!("Continuing with {}, already made for this lab.", ctx.lab.resource_group()));
            }
            if tokio::time::Instant::now() > deadline {
                return Err(format!("{} is still being deleted after 30 minutes. Choose Continue hydrating later.", ctx.lab.resource_group()));
            }
            ctx.note(format!("Azure is still deleting the old {}. Next check in 20 s.", ctx.lab.resource_group()));
            crate::engine::stop::pause(&ctx.lab.lab_id, Duration::from_secs(20)).await?;
        }
        let entry = ctx.record_first(&Change::Created { label: format!("Resource group {}", ctx.lab.resource_group()), delete_url: url.clone(), purge_url: None })?;
        if let Err(e) = ctx
            .api
            .call(Method::Put, &url, Some(json!({
                "location": ctx.lab.options.region,
                "tags": { (tag(&ctx.lab.lab_id)): ctx.lab.lab_id, (named(&ctx.lab.lab_id, "me7lab-owner")): ctx.lab.operator_upn, "managed-by": named(&ctx.lab.lab_id, "Microsoft ME7 Lab Hydrator") }
            })))
            .await
        {
            ctx.abandon(entry, &e)?;
            return Err(e.to_string());
        }
        Ok(format!("Created {}.", ctx.lab.resource_group()))
    }
}

pub struct LogAnalytics;

impl LogAnalytics {
    fn url(ctx: &StepCtx<'_>) -> String {
        format!(
            "{}/providers/Microsoft.OperationalInsights/workspaces/{}?api-version=2023-09-01",
            ctx.lab.rg_url(),
            ctx.lab.workspace_name()
        )
    }
}

#[async_trait]
impl Step for LogAnalytics {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "log-analytics", stage: "Azure", title: "Create the Log Analytics workspace",
            why: "Entra sign-in and audit logs land here, and it is the workspace Sentinel or iSOC attaches to for hunting across identity and endpoint signals.",
            mode: StepMode::Auto, reversibility: Reversibility::Partial,
            learn_url: "https://learn.microsoft.com/en-us/azure/azure-monitor/logs/log-analytics-workspace-overview",
            portal_url: Some("https://portal.azure.com/#browse/Microsoft.OperationalInsights%2Fworkspaces"),
            depends_on: &["resource-group"], est_monthly_usd: 10,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        Ok(match ctx.get_opt_registered(&Self::url(ctx)).await? {
            Some(ws) if field(ws.get("properties").unwrap_or(&Value::Null), "provisioningState") == "Succeeded" => {
                ctx.set_output("workspaceId", &field(&ws, "id"))?;
                Inspection::Done { evidence: "Workspace is provisioned.".into() }
            }
            Some(_) => Inspection::Needed { changes: vec!["Wait for the workspace to finish provisioning".into()] },
            None => {
                let mut changes = vec![format!("Create workspace {} (30-day retention)", ctx.lab.workspace_name())];
                changes.extend(crate::engine::plan::cost_again(ctx, self.info().est_monthly_usd)?);
                Inspection::Needed { changes }
            }
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let body = json!({
            "location": ctx.lab.options.region,
            "tags": { (tag(&ctx.lab.lab_id)): ctx.lab.lab_id },
            "properties": { "sku": { "name": "PerGB2018" }, "retentionInDays": 30 }
        });
        let ws = match ctx.api.call(Method::Put, &Self::url(ctx), Some(body.clone())).await {
            // A subscription that never had a workspace: register, then again.
            Err(e) if e.to_string().contains("MissingSubscriptionRegistration") => {
                crate::engine::arm::register_provider(ctx, "Microsoft.OperationalInsights").await?;
                ctx.api.call(Method::Put, &Self::url(ctx), Some(body)).await?
            }
            other => other?,
        };
        ctx.set_output("workspaceId", &field(&ws, "id"))?;
        ctx.record(Change::Created {
            label: format!("Log Analytics workspace {}", ctx.lab.workspace_name()),
            // force=true skips the 14-day soft-delete so the name is reusable.
            delete_url: Self::url(ctx).replace("?api-version", "?force=true&api-version"),
            purge_url: None,
        })?;
        Ok("Workspace created with 30-day retention.".into())
    }
}

pub struct EntraDiagnostics;

impl EntraDiagnostics {
    fn url(ctx: &StepCtx<'_>) -> String {
        format!("{ARM}/providers/microsoft.aadiam/diagnosticSettings/{}?api-version=2017-04-01", named(&ctx.lab.lab_id, format!("me7lab-{}", ctx.lab.lab_id)))
    }
}

fn on(log: &Value) -> bool {
    log.get("enabled").and_then(Value::as_bool) == Some(true)
}

impl EntraDiagnostics {
    /// The lab's logs the setting does not send.
    fn not_sent(setting: &Value) -> Vec<&'static str> {
        let logs = setting.pointer("/properties/logs").and_then(Value::as_array).cloned().unwrap_or_default();
        if logs.iter().any(|l| on(l) && field(l, "categoryGroup").eq_ignore_ascii_case("allLogs")) {
            return vec![];
        }
        ENTRA_LOG_CATEGORIES.iter().copied().filter(|c| !logs.iter().any(|l| on(l) && field(l, "category").eq_ignore_ascii_case(c))).collect()
    }
}

const ENTRA_LOG_CATEGORIES: &[&str] = &["AuditLogs", "SignInLogs", "NonInteractiveUserSignInLogs", "ServicePrincipalSignInLogs"];

#[async_trait]
impl Step for EntraDiagnostics {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "entra-diagnostics", stage: "Azure", title: "Send Entra ID logs to the workspace",
            why: "Sign-in and audit logs are the identity half of every investigation; streaming them into the workspace lets Sentinel, iSOC and Perception correlate them with endpoint alerts.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/entra/identity/monitoring-health/howto-configure-diagnostic-settings",
            portal_url: Some("https://entra.microsoft.com/#view/Microsoft_AAD_IAM/DiagnosticSettingsMenuBlade/~/General"),
            depends_on: &["log-analytics"], est_monthly_usd: 2,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        Ok(match ctx.api.get_opt(&Self::url(ctx)).await? {
            Some(_) if !ctx.recorded(&Self::url(ctx))? => Inspection::Needed { changes: vec!["Continue with the Entra diagnostic setting, already made for this lab (by an earlier run that was cut off, or on another computer)".into()] },
            Some(setting) => {
                let mut changes = vec![];
                let off = Self::not_sent(&setting);
                if !off.is_empty() {
                    changes.push(format!("Stream {} to the lab workspace again: the diagnostic setting no longer sends them", off.join(", ")));
                }
                let sent_to = setting.pointer("/properties/workspaceId").and_then(Value::as_str).unwrap_or_default();
                if ctx.output("workspaceId")?.is_some_and(|lab| !sent_to.trim_end_matches('/').eq_ignore_ascii_case(lab.trim_end_matches('/'))) {
                    changes.push("Point the Entra diagnostic setting at the lab workspace: it sends the logs elsewhere".into());
                }
                if changes.is_empty() { Inspection::Done { evidence: "Entra ID logs stream to the lab workspace.".into() } } else { Inspection::Needed { changes } }
            }
            None => Inspection::Needed { changes: vec![format!("Stream {} to the lab workspace", ENTRA_LOG_CATEGORIES.join(", "))] },
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let workspace = ctx.require_output("workspaceId")?;
        let lab = || ENTRA_LOG_CATEGORIES.iter().map(|c| json!({ "category": c, "enabled": true }));
        // The setting is written whole: other logs you turned on in it stay on.
        // Azure refuses a group such as allLogs next to single logs, and
        // allLogs holds the lab's: then it stays alone.
        let logs: Vec<Value> = match ctx.api.get_opt(&Self::url(ctx)).await? {
            Some(setting) => {
                let yours: Vec<Value> = setting.pointer("/properties/logs").and_then(Value::as_array).into_iter().flatten().filter(|l| on(l)).cloned().collect();
                if Self::not_sent(&setting).is_empty() {
                    yours
                } else {
                    lab().chain(yours.into_iter().filter(|l| !field(l, "category").is_empty() && !ENTRA_LOG_CATEGORIES.contains(&field(l, "category").as_str()))).collect()
                }
            }
            None => lab().collect(),
        };
        ctx.api
            .call(Method::Put, &Self::url(ctx), Some(json!({ "properties": { "workspaceId": workspace, "logs": logs } })))
            .await?;
        if !ctx.recorded(&Self::url(ctx))? {
            ctx.record(Change::Created { label: "Entra ID diagnostic setting".into(), delete_url: Self::url(ctx), purge_url: None })?;
        }
        Ok("Entra ID logs now stream to the lab workspace.".into())
    }
}

pub struct Budget;

impl Budget {
    fn url(ctx: &StepCtx<'_>) -> String {
        format!("{}/providers/Microsoft.Consumption/budgets/{}?api-version=2023-05-01", ctx.lab.rg_url(), named(&ctx.lab.lab_id, format!("me7lab-{}", ctx.lab.lab_id)))
    }
}

#[async_trait]
impl Step for Budget {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "budget", stage: "Azure", title: "Set a monthly budget alert",
            why: "Azure emails you at 50, 80 and 100 percent of the lab budget. It is an alert, not a hard cap, so the VM shutdown schedule does the actual saving.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/azure/cost-management-billing/costs/tutorial-acm-create-budgets",
            portal_url: Some("https://portal.azure.com/#view/Microsoft_Azure_CostManagement/Menu/~/budgets"),
            depends_on: &["resource-group"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        Ok(match ctx.api.get_opt(&Self::url(ctx)).await? {
            // Lab options changed after the build: the alert follows them.
            Some(budget) => match budget.pointer("/properties/amount").and_then(Value::as_f64) {
                Some(amount) if (amount - f64::from(ctx.lab.options.budget_usd)).abs() >= 0.5 => Inspection::Needed {
                    changes: vec![format!("Change the budget alert from US${amount:.0} to US${} a month", ctx.lab.options.budget_usd)],
                },
                _ => Inspection::Done { evidence: format!("Budget alert of US${} a month exists.", ctx.lab.options.budget_usd) },
            },
            None => Inspection::Needed { changes: vec![format!("Budget of US${} per month, alerts to {}", ctx.lab.options.budget_usd, ctx.lab.operator_upn)] },
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        // An existing budget keeps its period: Azure does not let it move.
        let existing = ctx.api.get_opt(&Self::url(ctx)).await?;
        let period = existing
            .as_ref()
            .and_then(|b| b.pointer("/properties/timePeriod").cloned())
            .unwrap_or_else(|| json!({ "startDate": chrono::Utc::now().format("%Y-%m-01T00:00:00Z").to_string() }));
        let notification = |threshold: u32| json!({
            "enabled": true, "operator": "GreaterThan", "threshold": threshold,
            "contactEmails": [ctx.lab.operator_upn], "thresholdType": "Actual"
        });
        ctx.api
            .call(Method::Put, &Self::url(ctx), Some(json!({
                "properties": {
                    "category": "Cost",
                    "amount": ctx.lab.options.budget_usd,
                    "timeGrain": "Monthly",
                    "timePeriod": period,
                    "notifications": { "actual50": notification(50), "actual80": notification(80), "actual100": notification(100) }
                }
            })))
            .await?;
        if !ctx.recorded(&Self::url(ctx))? {
            ctx.record(Change::Created { label: "Budget alert".into(), delete_url: Self::url(ctx), purge_url: None })?;
        }
        Ok(format!("Budget alert set at US${} a month.", ctx.lab.options.budget_usd))
    }
}
