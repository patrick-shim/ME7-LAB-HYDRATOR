//! Microsoft Foundry recipe: a Foundry resource and project in the lab
//! resource group, a small pay-per-token model deployment, Foundry User for
//! the lab group and the operator, and a published sample agent. Published
//! Foundry agents get an Entra Agent ID and appear in Agent 365 once Agent 365
//! is activated in the tenant.

use super::journal::Change;
use super::{Inspection, Reversibility, Step, StepCtx, StepInfo, StepMode};
use crate::api::{ApiError, Method, ARM, GRAPH};
use async_trait::async_trait;
use serde_json::{json, Value};

const API: &str = "api-version=2025-06-01";
/// Foundry User, the documented role for building and running agents in a project.
pub const FOUNDRY_USER: &str = "53ca6127-db72-4b80-b1b0-d745d6d5456d";
pub const MODEL: &str = "gpt-5.4-mini";
pub const MODEL_VERSION: &str = "2026-03-17";
const FOUNDRY_PORTAL: &str = "https://ai.azure.com/";

fn s(value: &Value, key: &str) -> String {
    value.get(key).and_then(Value::as_str).unwrap_or_default().to_owned()
}

fn state(value: &Value) -> String {
    value.get("properties").map(|p| s(p, "provisioningState")).unwrap_or_default()
}

pub fn account_name(lab_id: &str) -> String {
    format!("aif-e7lab-{lab_id}")
}

pub fn project_name(lab_id: &str) -> String {
    format!("lab-{lab_id}")
}

fn account_url(ctx: &StepCtx<'_>) -> String {
    format!("{}/providers/Microsoft.CognitiveServices/accounts/{}", ctx.lab.rg_url(), account_name(&ctx.lab.lab_id))
}

fn project_url(ctx: &StepCtx<'_>) -> String {
    format!("{}/projects/{}", account_url(ctx), project_name(&ctx.lab.lab_id))
}

fn deployment_url(ctx: &StepCtx<'_>) -> String {
    format!("{}/deployments/{MODEL}", account_url(ctx))
}

/// Body for the Foundry resource (kind AIServices) with project management on.
pub fn account_body(lab_id: &str, region: &str) -> Value {
    json!({
        "location": region,
        "kind": "AIServices",
        "sku": { "name": "S0" },
        "identity": { "type": "SystemAssigned" },
        "tags": { "e7lab": lab_id },
        "properties": {
            "customSubDomainName": account_name(lab_id),
            "allowProjectManagement": true,
            "publicNetworkAccess": "Enabled"
        }
    })
}

/// Waits for an ARM resource to reach a final provisioning state.
async fn wait_succeeded(ctx: &StepCtx<'_>, url: &str, what: &str) -> Result<(), String> {
    // A new Foundry resource can take 10 to 15 minutes to provision.
    for attempt in 0..120 {
        let current = ctx.api.get(url).await?;
        match state(&current).as_str() {
            "Succeeded" => return Ok(()),
            "Failed" | "Canceled" => return Err(format!("{what} provisioning ended as {}.", state(&current))),
            other => {
                if attempt % 6 == 5 {
                    ctx.note(format!("{what} is still provisioning ({other}); this can take up to 15 minutes."));
                }
                tokio::time::sleep(std::time::Duration::from_secs(10)).await;
            }
        }
    }
    Err(format!("{what} is still provisioning. Hydrate again in a few minutes."))
}

async fn inspect_resource(ctx: &StepCtx<'_>, url: &str, done: &str, create: String) -> Result<Inspection, String> {
    Ok(match ctx.api.get_opt(&format!("{url}?{API}")).await? {
        Some(r) if state(&r) == "Succeeded" => Inspection::Done { evidence: done.into() },
        Some(r) => Inspection::Needed { changes: vec![format!("Wait for provisioning ({})", state(&r))] },
        None => Inspection::Needed { changes: vec![create] },
    })
}

// ------------------------------------------------------------ resource

pub struct FoundryAccount;

#[async_trait]
impl Step for FoundryAccount {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "foundry-account", stage: "Microsoft Foundry", title: "Create the Foundry resource",
            why: "Microsoft Foundry is where the lab builds AI agents. Agents published here get an Entra Agent ID, show up in Agent 365, and are covered by Defender and Purview, so the lab has a real agent to govern and protect.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/azure/ai-foundry/how-to/create-resource-template",
            portal_url: Some(FOUNDRY_PORTAL),
            depends_on: &["resource-group"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        inspect_resource(ctx, &account_url(ctx), "Foundry resource is provisioned.", format!(
            "Create Foundry resource {} in {} (no charge until a model is used)", account_name(&ctx.lab.lab_id), ctx.lab.options.region
        ))
        .await
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let url = format!("{}?{API}", account_url(ctx));
        ctx.api.call(Method::Put, &url, Some(account_body(&ctx.lab.lab_id, &ctx.lab.options.region))).await?;
        ctx.record(Change::Created {
            label: format!("Foundry resource {}", account_name(&ctx.lab.lab_id)),
            delete_url: url.clone(),
            // Deleted Foundry resources stay soft-deleted for 48 hours; purge frees the name.
            purge_url: Some(format!(
                "{ARM}/subscriptions/{}/providers/Microsoft.CognitiveServices/locations/{}/resourceGroups/rg-e7lab-{}/deletedAccounts/{}?{API}",
                ctx.lab.subscription_id, ctx.lab.options.region, ctx.lab.lab_id, account_name(&ctx.lab.lab_id)
            )),
        })?;
        wait_succeeded(ctx, &url, "The Foundry resource").await?;
        Ok(format!("Created Foundry resource {}.", account_name(&ctx.lab.lab_id)))
    }
}

// ------------------------------------------------------------ project

pub struct FoundryProject;

#[async_trait]
impl Step for FoundryProject {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "foundry-project", stage: "Microsoft Foundry", title: "Create the lab's Foundry project",
            why: "A project is the workspace for agents, their threads and evaluations. Lab users get access to this project only.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/azure/ai-foundry/how-to/create-projects",
            portal_url: Some(FOUNDRY_PORTAL),
            depends_on: &["foundry-account"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        inspect_resource(ctx, &project_url(ctx), "Foundry project is provisioned.", format!("Create project {}", project_name(&ctx.lab.lab_id))).await
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let url = format!("{}?{API}", project_url(ctx));
        ctx.api
            .call(Method::Put, &url, Some(json!({
                "location": ctx.lab.options.region,
                "identity": { "type": "SystemAssigned" },
                "tags": { "e7lab": ctx.lab.lab_id },
                "properties": {
                    "displayName": format!("E7 Lab {}", ctx.lab.lab_id),
                    "description": "Hands-on lab project. Managed by E7 Lab Hydrator."
                }
            })))
            .await?;
        ctx.record(Change::Created { label: format!("Foundry project {}", project_name(&ctx.lab.lab_id)), delete_url: url.clone(), purge_url: None })?;
        wait_succeeded(ctx, &url, "The Foundry project").await?;
        Ok(format!("Created project {}.", project_name(&ctx.lab.lab_id)))
    }
}

// ------------------------------------------------------------ model

pub struct FoundryModel;

#[async_trait]
impl Step for FoundryModel {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "foundry-model", stage: "Microsoft Foundry", title: "Deploy a small model for agents",
            why: "Agents need a model. A Global Standard deployment of a small model is billed per token only, with no standing charge, so an idle lab costs nothing.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/azure/ai-foundry/foundry-models/concepts/deployment-types",
            portal_url: Some(FOUNDRY_PORTAL),
            depends_on: &["foundry-account"], est_monthly_usd: 1,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        inspect_resource(ctx, &deployment_url(ctx), &format!("Model {MODEL} is deployed."), format!(
            "Deploy {MODEL} (Global Standard, 10K tokens per minute; billed per token, no standing charge)"
        ))
        .await
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let url = format!("{}?{API}", deployment_url(ctx));
        ctx.api
            .call(Method::Put, &url, Some(json!({
                "sku": { "name": "GlobalStandard", "capacity": 10 },
                "properties": { "model": { "format": "OpenAI", "name": MODEL, "version": MODEL_VERSION } }
            })))
            .await?;
        ctx.record(Change::Created { label: format!("Model deployment {MODEL}"), delete_url: url.clone(), purge_url: None })?;
        wait_succeeded(ctx, &url, "The model deployment").await?;
        Ok(format!("Deployed {MODEL} (billed per token)."))
    }
}

// ------------------------------------------------------------ access

pub struct FoundryAccess;

impl FoundryAccess {
    fn url(ctx: &StepCtx<'_>, principal: &str) -> String {
        format!(
            "{}/providers/Microsoft.Authorization/roleAssignments/{}?api-version=2022-04-01",
            project_url(ctx),
            super::steps::role_assignment_name(&ctx.lab.lab_id, principal, FOUNDRY_USER)
        )
    }

    async fn principals(ctx: &StepCtx<'_>) -> Result<Vec<(String, &'static str, String)>, String> {
        Ok(vec![
            (ctx.require_output("groupId")?, "Group", ctx.lab.group_name()),
            (super::steps::operator_id(ctx).await?, "User", "you (operator)".into()),
        ])
    }
}

#[async_trait]
impl Step for FoundryAccess {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "foundry-access", stage: "Microsoft Foundry", title: "Give the lab access to the Foundry project",
            why: "Foundry User on the project lets lab users and you build, run and publish agents there, and nothing else in the subscription.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/azure/ai-foundry/concepts/rbac-azure-ai-foundry",
            portal_url: None,
            depends_on: &["foundry-project", "lab-group"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        let mut needed = Vec::new();
        for (id, _, label) in Self::principals(ctx).await? {
            if ctx.api.get_opt(&Self::url(ctx, &id)).await?.is_none() {
                needed.push(format!("Foundry User → {label}"));
            }
        }
        Ok(if needed.is_empty() { Inspection::Done { evidence: "Lab group and you have Foundry User on the project.".into() } } else { Inspection::Needed { changes: needed } })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let mut count = 0;
        for (id, kind, label) in Self::principals(ctx).await? {
            let url = Self::url(ctx, &id);
            if ctx.api.get_opt(&url).await?.is_some() {
                continue;
            }
            ctx.api
                .call(Method::Put, &url, Some(json!({ "properties": {
                    "roleDefinitionId": format!("/subscriptions/{}/providers/Microsoft.Authorization/roleDefinitions/{FOUNDRY_USER}", ctx.lab.subscription_id),
                    "principalId": id, "principalType": kind
                }})))
                .await?;
            ctx.record(Change::Created { label: format!("Foundry User for {label}"), delete_url: url, purge_url: None })?;
            count += 1;
        }
        Ok(format!("Created {count} Foundry role assignment(s)."))
    }
}

// ------------------------------------------------------------ agent

pub fn agent_name(lab_id: &str) -> String {
    format!("e7lab-{lab_id}-helpdesk")
}

fn agent_url(ctx: &StepCtx<'_>) -> String {
    format!(
        "https://{}.services.ai.azure.com/api/projects/{}/agents/{}?api-version=v1",
        account_name(&ctx.lab.lab_id),
        project_name(&ctx.lab.lab_id),
        agent_name(&ctx.lab.lab_id)
    )
}

/// A prompt agent on the lab model. Foundry gives it an Entra agent identity.
pub fn agent_body(lab_id: &str) -> Value {
    json!({
        "name": agent_name(lab_id),
        "description": format!("E7 Lab {lab_id} sample IT helpdesk agent. Managed by E7 Lab Hydrator."),
        "definition": {
            "kind": "prompt",
            "model": MODEL,
            "instructions": "You are the IT helpdesk agent for a security lab. Answer questions about signing in, devices and Microsoft 365 briefly. Never ask for passwords or one-time codes."
        }
    })
}

const NEEDS_FOUNDRY_CONSENT: &str = "The lab app needs permission to create Foundry agents. On Connect, choose Set up this tenant again and sign in as a Global Administrator, then hydrate again.";

pub struct FoundryAgent;

impl FoundryAgent {
    /// The agent's Entra agent identity, if Foundry has created it.
    async fn identity(ctx: &StepCtx<'_>, agent: &Value) -> Result<Option<String>, String> {
        let Some(id) = agent.pointer("/instance_identity/principal_id").and_then(Value::as_str) else { return Ok(None) };
        Ok(ctx.api.get_opt(&format!("{GRAPH}/beta/servicePrincipals/{id}?$select=id,displayName")).await?.map(|sp| s(&sp, "displayName")))
    }
}

#[async_trait]
impl Step for FoundryAgent {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "foundry-agent", stage: "Microsoft Foundry", title: "Create a sample agent with its own Entra Agent ID",
            why: "A Foundry agent gets its own Entra agent identity, so you can see, govern and protect it like a user: in Entra Agent ID, and in Agent 365, Defender and Purview once Agent 365 is activated in the tenant.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/azure/ai-foundry/agents/concepts/agent-identity",
            portal_url: Some(FOUNDRY_PORTAL),
            depends_on: &["foundry-model", "foundry-access"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        match ctx.api.get_opt(&agent_url(ctx)).await {
            Ok(Some(agent)) => Ok(match Self::identity(ctx, &agent).await? {
                Some(name) => Inspection::Done { evidence: format!("Agent {} exists; its Entra agent identity is '{name}'.", agent_name(&ctx.lab.lab_id)) },
                None => Inspection::Needed { changes: vec!["Wait for the agent's Entra agent identity".into()] },
            }),
            Ok(None) => Ok(Inspection::Needed { changes: vec![format!("Create agent {} on {MODEL}, with an Entra agent identity", agent_name(&ctx.lab.lab_id))] }),
            Err(ApiError::Permission(_)) => Ok(Inspection::Blocked { reason: NEEDS_FOUNDRY_CONSENT.into() }),
            Err(e) => Err(e.to_string()),
        }
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let url = agent_url(ctx);
        let base = url.replace(&format!("/{}?", agent_name(&ctx.lab.lab_id)), "?");
        let agent = match ctx.api.call(Method::Post, &base, Some(agent_body(&ctx.lab.lab_id))).await {
            Ok(agent) => agent,
            Err(ApiError::Permission(_)) => return Err(NEEDS_FOUNDRY_CONSENT.into()),
            Err(e) => return Err(e.to_string()),
        };
        // Deleting the agent also removes its agent identity and blueprint.
        ctx.record(Change::Created { label: format!("Foundry agent {}", agent_name(&ctx.lab.lab_id)), delete_url: url, purge_url: None })?;
        for _ in 0..12 {
            if let Some(name) = Self::identity(ctx, &agent).await? {
                return Ok(format!("Created agent {} with Entra agent identity '{name}'.", agent_name(&ctx.lab.lab_id)));
            }
            tokio::time::sleep(std::time::Duration::from_secs(10)).await;
        }
        Ok(format!("Created agent {}; its Entra agent identity is still being created.", agent_name(&ctx.lab.lab_id)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_body_enables_projects_with_a_unique_subdomain() {
        let body = account_body("abc123", "eastus2");
        assert_eq!(body["kind"], "AIServices");
        assert_eq!(body["properties"]["allowProjectManagement"], true);
        assert_eq!(body["properties"]["customSubDomainName"], "aif-e7lab-abc123");
        assert_eq!(body["location"], "eastus2");
    }

    #[test]
    fn agent_is_a_prompt_agent_on_the_lab_model() {
        let body = agent_body("abc123");
        assert_eq!(body["name"], "e7lab-abc123-helpdesk");
        assert_eq!(body["definition"]["kind"], "prompt");
        assert_eq!(body["definition"]["model"], MODEL);
    }
}
