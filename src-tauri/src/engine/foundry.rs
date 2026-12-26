//! Microsoft Foundry recipe: a Foundry resource and project in the lab
//! resource group, a small pay-per-token model deployment, Foundry User for
//! the lab group and the operator, and a published sample agent. Published
//! Foundry agents get an Entra Agent ID and appear in Agent 365 once Agent 365
//! is activated in the tenant.

use super::OrNoted;
use super::answers::field;
use super::arm::{state, wait_ready};
use super::journal::Change;
use super::{Inspection, Reversibility, Step, StepCtx, StepInfo, StepMode};
use crate::api::{ApiError, Method, ARM, GRAPH};
use async_trait::async_trait;
use base64::engine::{general_purpose::STANDARD as BASE64, Engine as _};
use serde_json::{json, Value};

const API: &str = "api-version=2025-06-01";
/// Foundry User, the documented role for building and running agents in a project.
pub const FOUNDRY_USER: &str = "53ca6127-db72-4b80-b1b0-d745d6d5456d";
pub const READER: &str = "acdd72a7-3385-48ef-bd42-f606fba81ae7";
pub const MODEL: &str = "gpt-5.4-mini";
pub const MODEL_VERSION: &str = "2026-03-17";
/// When Microsoft retires that version, from its list of model retirements.
/// Change it together with the version.
const MODEL_RETIRES: (i32, u32, u32) = (2027, 9, 21);
/// How long before, in days, the first step of a run says so.
const MODEL_NOTICE_DAYS: i64 = 90;

/// The note for the first step once the model's end is near or past.
pub fn model_ends(today: chrono::NaiveDate) -> Option<String> {
    let (year, month, day) = MODEL_RETIRES;
    let ends = chrono::NaiveDate::from_ymd_opt(year, month, day)?;
    let left = (ends - today).num_days();
    if left > MODEL_NOTICE_DAYS {
        return None;
    }
    Some(if left > 0 {
        format!("Microsoft retires the model of the lab's agent, {MODEL} version {MODEL_VERSION}, on {ends}. Before then, choose Check for updates on App settings: a newer version of the app deploys a current model.")
    } else {
        format!("Microsoft retired the model of the lab's agent, {MODEL} version {MODEL_VERSION}, on {ends}, so the agent may not answer. On App settings, choose Check for updates: a newer version of the app deploys a current model.")
    })
}
const FOUNDRY_PORTAL: &str = "https://ai.azure.com/";

/// The Foundry resource: its name is also its address
/// (`<name>.services.ai.azure.com`), unique in all of Azure, so a dated
/// lab's name ends with the start of its tenant's id (`global_tail`).
pub fn account_name(lab_id: &str, tenant_id: &str) -> String {
    super::naming::named(lab_id, format!("aif-me7lab-{lab_id}{}", super::global_tail(lab_id, tenant_id)))
}

pub fn project_name(lab_id: &str) -> String {
    format!("lab-{lab_id}")
}

fn account_url(ctx: &StepCtx<'_>) -> String {
    format!("{}/providers/Microsoft.CognitiveServices/accounts/{}", ctx.lab.rg_url(), account_name(&ctx.lab.lab_id, &ctx.lab.tenant_id))
}

/// Where to read the lab's Foundry resource.
pub fn lab_account_url(lab: &super::LabContext) -> String {
    format!("{}/providers/Microsoft.CognitiveServices/accounts/{}?{API}", lab.rg_url(), account_name(&lab.lab_id, &lab.tenant_id))
}

pub fn deleted_account_url(ctx: &StepCtx<'_>) -> String {
    format!(
        "{ARM}/subscriptions/{}/providers/Microsoft.CognitiveServices/locations/{}/resourceGroups/{}/deletedAccounts/{}?{API}",
        ctx.lab.subscription_id, ctx.lab.options.region, ctx.lab.resource_group(), account_name(&ctx.lab.lab_id, &ctx.lab.tenant_id)
    )
}

fn project_url(ctx: &StepCtx<'_>) -> String {
    format!("{}/projects/{}", account_url(ctx), project_name(&ctx.lab.lab_id))
}

fn deployment_url(ctx: &StepCtx<'_>) -> String {
    format!("{}/deployments/{MODEL}", account_url(ctx))
}

/// Body for the Foundry resource (kind AIServices) with project management on.
pub fn account_body(lab_id: &str, tenant_id: &str, region: &str) -> Value {
    json!({
        "location": region,
        "kind": "AIServices",
        "sku": { "name": "S0" },
        "identity": { "type": "SystemAssigned" },
        "tags": { (super::naming::tag(lab_id)): lab_id },
        "properties": {
            "customSubDomainName": account_name(lab_id, tenant_id),
            "allowProjectManagement": true,
            "publicNetworkAccess": "Enabled",
            // The app and the agent sign in with Entra only; no API keys.
            "disableLocalAuth": true
        }
    })
}

async fn inspect_resource(ctx: &StepCtx<'_>, url: &str, done: &str, create: String) -> Result<Inspection, String> {
    let found = match ctx.api.get_opt(&format!("{url}?{API}")).await {
        Ok(found) => found,
        // A subscription that never used Foundry: the step registers it first.
        Err(e) if e.to_string().contains("MissingSubscriptionRegistration") => None,
        Err(e) => return Err(e.to_string()),
    };
    Ok(match found {
        Some(r) if state(&r) == "Succeeded" => Inspection::Done { evidence: done.into() },
        Some(r) if matches!(state(&r).as_str(), "Failed" | "Canceled") => Inspection::Needed { changes: vec![format!("{create} again (the last try ended as {})", state(&r))] },
        Some(r) if super::arm::deleting(&r) => Inspection::Needed { changes: vec![format!("Wait for Azure to finish deleting it, then: {create}")] },
        Some(r) => Inspection::Needed { changes: vec![format!("Wait for Azure to finish creating it ({})", state(&r))] },
        None => Inspection::Needed { changes: vec![create] },
    })
}

/// Creates an ARM resource and waits until Azure has built it. One that an
/// earlier, cut-off run is still building is waited for, not sent again
/// (Azure refuses a second write while the first is running).
async fn create_and_wait(ctx: &StepCtx<'_>, url: &str, body: Value, label: String, purge_url: Option<String>, what: &str) -> Result<(), String> {
    let existing = ctx.api.get_opt(url).await?;
    if super::arm::needs_put(existing.as_ref()) {
        let entry = if ctx.recorded(url)? { None } else { Some(ctx.record_first(&Change::Created { label, delete_url: url.to_owned(), purge_url })?) };
        if let Err(e) = ctx.api.call(Method::Put, url, Some(body)).await {
            if let Some(entry) = entry {
                ctx.abandon(entry, &e)?;
            }
            return Err(e.to_string());
        }
    } else {
        ctx.adopt(&label, url, purge_url.as_deref())?;
        if state(existing.as_ref().expect("needs_put is false only when it exists")) != "Succeeded" {
            ctx.note(format!("{what} is still being built by an earlier run; waiting for it instead of starting again."));
        }
    }
    // A new Foundry resource can take 10 to 15 minutes.
    wait_ready(ctx, url, what, 20).await.map(|_| ())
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
            "Create Foundry resource {} in {} (no charge until a model is used)", account_name(&ctx.lab.lab_id, &ctx.lab.tenant_id), ctx.lab.options.region
        ))
        .await
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let url = format!("{}?{API}", account_url(ctx));
        // Off on a subscription that never used Foundry (409 MissingSubscriptionRegistration).
        super::arm::register_provider(ctx, "Microsoft.CognitiveServices").await?;
        // A Foundry resource deleted earlier stays soft-deleted for 48 hours
        // and blocks the name (409 FlagMustBeSetForRestore): purge it first.
        let deleted = deleted_account_url(ctx);
        if ctx.api.get_opt(&url).await?.is_none() && ctx.api.get_opt(&deleted).await?.is_some() {
            ctx.note(format!("Purging the earlier, soft-deleted {} first…", account_name(&ctx.lab.lab_id, &ctx.lab.tenant_id)));
            ctx.api.delete(&deleted).await?;
            let mut purged = false;
            for _ in 0..60 {
                if ctx.api.get_opt(&deleted).await?.is_none() {
                    purged = true;
                    break;
                }
                super::stop::pause(&ctx.lab.lab_id, super::POLL).await?;
            }
            if !purged {
                return Err(format!(
                    "Azure is still permanently deleting the earlier {} (a deleted Foundry resource is kept for 48 hours unless purged). Choose Continue hydrating in a few minutes.",
                    account_name(&ctx.lab.lab_id, &ctx.lab.tenant_id)
                ));
            }
        }
        // Deleted Foundry resources stay soft-deleted for 48 hours; purge frees the name.
        let label = format!("Foundry resource {}", account_name(&ctx.lab.lab_id, &ctx.lab.tenant_id));
        create_and_wait(ctx, &url, account_body(&ctx.lab.lab_id, &ctx.lab.tenant_id, &ctx.lab.options.region), label, Some(deleted), "The Foundry resource").await?;
        Ok(format!("Created Foundry resource {}.", account_name(&ctx.lab.lab_id, &ctx.lab.tenant_id)))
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
        let body = json!({
            "location": ctx.lab.options.region,
            "identity": { "type": "SystemAssigned" },
            "tags": { (super::naming::tag(&ctx.lab.lab_id)): ctx.lab.lab_id },
            "properties": {
                "displayName": super::naming::named(&ctx.lab.lab_id, format!("ME7 Lab {}", ctx.lab.lab_id)),
                "description": super::naming::named(&ctx.lab.lab_id, "Hands-on lab project. Managed by Microsoft ME7 Lab Hydrator.")
            }
        });
        create_and_wait(ctx, &url, body, format!("Foundry project {}", project_name(&ctx.lab.lab_id)), None, "The Foundry project").await?;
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
        let body = json!({
            "sku": { "name": "GlobalStandard", "capacity": 10 },
            "properties": { "model": { "format": "OpenAI", "name": MODEL, "version": MODEL_VERSION } }
        });
        create_and_wait(ctx, &url, body, format!("Model deployment {MODEL}"), None, "The model deployment").await.map_err(|e| model_refusal(&e))?;
        Ok(format!("Deployed {MODEL} (billed per token)."))
    }
}

/// A model deployment Azure refuses for quota or because the region does not
/// offer the model: the same failure on every Continue, so say what changes it.
/// Every agent step waits for this one. Each sentence is a text of its own,
/// so the window can show every one of them in the user's language.
fn model_refusal(error: &str) -> String {
    let said = format!("{}.", crate::engine::readable_message(error).trim_end_matches('.'));
    let names = |codes: &[&str]| codes.iter().any(|code| error.contains(code));
    let advice = if names(&["InsufficientQuota", "QuotaExceeded"]) {
        vec![format!("Ask for more quota for {MODEL} (Global Standard) for this subscription on the Foundry portal's Quota page, then choose Continue hydrating.")]
    } else if names(&["ServiceModelDeprecated", "ModelDeprecated"]) {
        vec![
            format!("Microsoft no longer deploys {MODEL} version {MODEL_VERSION}."),
            "Update the app (App settings > Check for updates): a newer version deploys a current model.".to_owned(),
            "Then choose Continue hydrating.".to_owned(),
        ]
    } else if names(&["DeploymentModelNotSupported", "ModelNotSupported"]) {
        vec![
            format!("This subscription does not get {MODEL} as a Global Standard deployment in the region of the lab's Foundry resource."),
            "To use another region, Dehydrate this lab, choose the region in Lab options and hydrate again.".to_owned(),
        ]
    } else {
        return error.to_owned();
    };
    let waits = "The agent steps wait for this model; the rest of the lab does not.".to_owned();
    std::iter::once(said).chain(advice).chain(std::iter::once(waits)).collect::<Vec<_>>().join(" ")
}

// ------------------------------------------------------------ access

pub struct FoundryAccess;

impl FoundryAccess {
    fn url(ctx: &StepCtx<'_>, scope: &str, principal: &str, name_key: &str) -> String {
        format!(
            "{scope}/providers/Microsoft.Authorization/roleAssignments/{}?api-version=2022-04-01",
            super::steps::role_assignment_name(&ctx.lab.lab_id, principal, name_key)
        )
    }

    /// (principal, type, label, role, role name, scope, assignment name key).
    /// The key is the role id, except for a second assignment of the same role
    /// to the same principal at another scope: Azure needs its own name.
    async fn grants(ctx: &StepCtx<'_>) -> Result<Vec<Grant>, String> {
        let group = ctx.require_output("groupId")?;
        let operator = super::steps::operator_id(ctx).await?;
        Ok(vec![
            (group.clone(), "Group", ctx.lab.group_name(), FOUNDRY_USER, "Foundry User", project_url(ctx), FOUNDRY_USER.to_owned()),
            (group, "Group", ctx.lab.group_name(), READER, "Reader on the Foundry resource", account_url(ctx), READER.to_owned()),
            (operator.clone(), "User", "you (operator)".into(), FOUNDRY_USER, "Foundry User", project_url(ctx), FOUNDRY_USER.to_owned()),
            // Creating an agent was refused live with only the project-scope
            // role (403 on accounts/AIServices/agents/write), though Microsoft
            // documents that role as enough. The lab's Foundry resource holds
            // only the lab's project, so this widens nothing beyond the lab.
            (operator, "User", "you (operator)".into(), FOUNDRY_USER, "Foundry User on the Foundry resource", account_url(ctx), format!("{FOUNDRY_USER}|account")),
        ])
    }
}

type Grant = (String, &'static str, String, &'static str, &'static str, String, String);

#[async_trait]
impl Step for FoundryAccess {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "foundry-access", stage: "Microsoft Foundry", title: "Give the lab access to the Foundry project",
            why: "Foundry User on the project lets lab users and you build and run agents there; Reader on the Foundry resource lets lab users find the project. You also get Foundry User on the lab's Foundry resource, so the app can create the sample agent and publish it to Teams and Microsoft 365 Copilot through Foundry's API. The Publish button in the Foundry portal asks for Foundry Project Manager, which the lab does not grant.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/azure/ai-foundry/concepts/rbac-azure-ai-foundry",
            portal_url: None,
            depends_on: &["foundry-project", "lab-group"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        let mut needed = Vec::new();
        for (id, _, label, _, role_name, scope, key) in Self::grants(ctx).await? {
            if ctx.api.get_opt(&Self::url(ctx, &scope, &id, &key)).await?.is_none() {
                needed.push(format!("{role_name} → {label}"));
            }
        }
        Ok(if needed.is_empty() {
            Inspection::Done { evidence: "Lab group and you have Foundry User on the project, and you on the Foundry resource; the lab group can see the Foundry resource.".into() }
        } else {
            Inspection::Needed { changes: needed }
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let mut count = 0;
        for (id, kind, label, role, role_name, scope, key) in Self::grants(ctx).await? {
            let url = Self::url(ctx, &scope, &id, &key);
            if ctx.api.get_opt(&url).await?.is_some() {
                continue;
            }
            ctx.api
                .call(Method::Put, &url, Some(json!({ "properties": {
                    "roleDefinitionId": format!("/subscriptions/{}/providers/Microsoft.Authorization/roleDefinitions/{role}", ctx.lab.subscription_id),
                    "principalId": id, "principalType": kind
                }})))
                .await?;
            ctx.record(Change::Created { label: format!("{role_name} for {label}"), delete_url: url, purge_url: None })?;
            count += 1;
        }
        Ok(format!("Created {count} Foundry role assignment(s)."))
    }
}

// ------------------------------------------------------------ agent

/// The lab agent's usual name.
pub fn agent_name(lab_id: &str) -> String {
    super::naming::named(lab_id, format!("me7lab-{lab_id}-helpdesk"))
}

/// Where the lab keeps its agent's name once it moved off the usual one.
pub(crate) const AGENT_NAME_KEY: &str = "agentName";

/// The lab's agent: the usual name, unless Hydrate moved the lab to another
/// because Foundry kept an agent under the usual name that it cannot delete.
pub fn lab_agent_name(journal: &super::journal::Journal, lab_id: &str) -> Result<String, String> {
    Ok(journal.output(lab_id, AGENT_NAME_KEY)?.unwrap_or_else(|| agent_name(lab_id)))
}

/// The name the lab's agent moves to: the usual name with the time the lab's
/// Foundry project was made (UTC, yymmddHHMM), so every computer that
/// continues the lab arrives at the same one.
pub fn new_agent_name(lab_id: &str, project_made: chrono::DateTime<chrono::Utc>) -> String {
    format!("{}-{}", agent_name(lab_id), project_made.format("%y%m%d%H%M"))
}

fn host(ctx: &StepCtx<'_>) -> String {
    format!("{}.services.ai.azure.com", account_name(&ctx.lab.lab_id, &ctx.lab.tenant_id))
}

/// Polls for the lab Foundry resource's new address; each poll already
/// rides out a minute of connection retries.
const HOST_WAITS: u32 = 5;

/// The lab's own Foundry address does not answer: a new resource's name
/// takes a few minutes to reach every DNS server. Not a lost network, and
/// not an address that took the request and did not answer in time.
pub(crate) fn host_not_ready(e: &ApiError) -> bool {
    matches!(e, ApiError::Failed(m) if m.contains(r"could not be reached (could not connect)") && m.contains(".services.ai.azure.com"))
}

fn host_not_ready_message(ctx: &StepCtx<'_>) -> String {
    format!(
        "The new Foundry resource's address {} does not answer yet: a new address can take a few minutes to reach your network's name servers (DNS). Choose Continue hydrating in a few minutes. If it still fails while other sites work, your network may block *.services.ai.azure.com.",
        host(ctx)
    )
}

/// The lab's agent, under the lab's current name for it.
fn agent_url(ctx: &StepCtx<'_>) -> Result<String, String> {
    Ok(format!("{}/agents/{}?api-version=v1", super::agentchat::project_endpoint(&ctx.lab.lab_id, &ctx.lab.tenant_id), ctx.agent_name()?))
}

/// The lab's Foundry project, if Azure lists it.
async fn read_project(ctx: &StepCtx<'_>) -> Option<Value> {
    ctx.api.get_opt(&format!("{}?{API}", project_url(ctx))).await.or_noted(&ctx.lab.lab_id, ctx.step_id, r"the lab's Foundry project; its age is taken as not known").flatten()
}

/// When Azure made the project.
fn project_made(project: &Value) -> Option<chrono::DateTime<chrono::Utc>> {
    project
        .pointer("/systemData/createdAt")
        .and_then(Value::as_str)
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .map(|t| t.with_timezone(&chrono::Utc))
}

/// A prompt agent on the lab model, named `name`. Foundry gives it an Entra agent identity.
pub fn agent_body(lab_id: &str, name: &str) -> Value {
    json!({
        "name": name,
        "description": super::naming::named(lab_id, format!("ME7 Lab {lab_id} sample IT helpdesk agent. Managed by Microsoft ME7 Lab Hydrator.")),
        "definition": {
            "kind": "prompt",
            "model": MODEL,
            "instructions": "You are the IT helpdesk agent for a security lab. Answer questions about signing in, devices and Microsoft 365 briefly. Never ask for passwords or one-time codes."
        }
    })
}

pub(crate) const NEEDS_FOUNDRY_CONSENT: &str = "The lab app needs permission to create Foundry agents. On Connect, choose Set up this tenant again and sign in as a Global Administrator, then choose Continue hydrating.";
const ROLE_PROPAGATING: &str = "Waiting for your Foundry User role to take effect (Azure can take up to 30 minutes). The app checks again by itself.";
/// Checks every POLL (10 s) for up to 30 minutes.
const ROLE_POLLS: u32 = 180;
/// A new project reaches the agent service within a minute or two: wait up to 5 minutes.
const PROJECT_WAITS: u32 = 30;

fn project_not_ready_message(ctx: &StepCtx<'_>) -> String {
    format!(
        "The new Foundry project {} is not ready for agents yet: Foundry can take a few minutes to make a new project known to its agent service. Choose Continue hydrating in a few minutes.",
        project_name(&ctx.lab.lab_id)
    )
}

/// 401 means the token lacks the Foundry consent; 403 means the Foundry User
/// role on the project has not reached the data plane yet.
pub(crate) fn is_unauthorized(e: &ApiError) -> bool {
    matches!(e, ApiError::Permission(_)) && e.status() == Some(401)
}

pub struct FoundryAgent;

/// Set to the agent's name when Foundry refused a change to it because it
/// belongs to an earlier project of the same name (see
/// [`FoundryAgent::left_behind`]): the next run replaces the agent.
pub(crate) const LEFT_BEHIND_KEY: &str = "agentLeftBehind";

/// Polls, every POLL, for a deleted agent to be gone before it is made again.
const GONE_POLLS: u32 = 18;

/// Deletes of a left-behind agent, POLL apart, that Foundry answers for an
/// address it no longer maps, before the agent is taken as one it cannot delete.
const STUCK_TRIES: u32 = 6;

impl FoundryAgent {
    /// When the agent's newest version was made, in Unix seconds.
    fn made_at(agent: &Value) -> Option<i64> {
        ["/versions/latest/created_at", "/created_at"].iter().filter_map(|p| agent.pointer(p).and_then(Value::as_i64)).max()
    }

    /// The agent was made for an earlier Foundry project of the same name.
    /// Seen live: Dehydrate deleted the Foundry resource and Hydrate made it
    /// and its project again, yet Foundry still had the agent, tied to the
    /// old project's identity. It refuses every change to such an agent (409
    /// "The project workspace identity changed during version creation"),
    /// so the agent is replaced.
    async fn left_behind(ctx: &StepCtx<'_>, agent: &Value, project: Option<&Value>) -> Result<bool, String> {
        if ctx.output(LEFT_BEHIND_KEY)? == Some(ctx.agent_name()?) {
            return Ok(true);
        }
        let Some(made) = Self::made_at(agent) else { return Ok(false) };
        let project = match project {
            Some(project) => project_made(project),
            None => read_project(ctx).await.as_ref().and_then(project_made),
        };
        Ok(project.is_some_and(|project| made < project.timestamp()))
    }

    /// Replaces the agent left from an earlier project: deletes it, or when
    /// Foundry cannot, moves the lab to a new agent name. Returns the agent
    /// now under the lab's name: none, or one a try before made under the
    /// new name.
    async fn replace_left_behind(ctx: &StepCtx<'_>) -> Result<Option<Value>, String> {
        if Self::delete_left_behind(ctx).await? {
            return Ok(None);
        }
        Self::move_to_new_name(ctx).await?;
        ctx.api.get_opt(&agent_url(ctx)?).await.map_err(|e| e.to_string())
    }

    /// Deletes the agent left from an earlier project and waits until
    /// Foundry no longer lists it, so a new one can take its name. False when
    /// Foundry cannot delete it. Seen live: it answered every delete with
    /// 404 "Subdomain does not map to a resource", since the agent's address
    /// still pointed at the Foundry resource deleted earlier, and went on
    /// listing the agent.
    async fn delete_left_behind(ctx: &StepCtx<'_>) -> Result<bool, String> {
        let lab = &ctx.lab.lab_id;
        let (name, url) = (ctx.agent_name()?, agent_url(ctx)?);
        ctx.note(format!("Deleting agent {name}: it was made for an earlier Foundry project with the same name, and Foundry refuses changes to it. The app makes it again."));
        let mut tries = 0;
        loop {
            let answer = ctx.api.send(Method::Delete, &url, None).await.map_err(|e| e.to_string())?;
            if answer.ok() || (answer.not_there() && !crate::api::foundry_not_reached(&url, &answer.body.to_string())) {
                break;
            }
            if answer.status != 404 {
                return Err(crate::api::classify(Method::Delete, &url, answer).err().map(|e| e.to_string()).unwrap_or_default());
            }
            tries += 1;
            if tries >= STUCK_TRIES {
                return Ok(false);
            }
            super::stop::pause(lab, super::POLL).await?;
        }
        for _ in 0..GONE_POLLS {
            if ctx.api.get_opt(&url).await.map_err(|e| e.to_string())?.is_none() {
                return Ok(true);
            }
            super::stop::pause(lab, super::POLL).await?;
        }
        Err(format!("Foundry still lists agent {name} three minutes after the app deleted it. Choose Continue hydrating in a few minutes."))
    }

    /// Moves the lab to a new agent name and leaves the agent Foundry cannot
    /// delete where it is: it costs nothing. Its record is closed, so
    /// Dehydrate does not try to delete it again and again.
    async fn move_to_new_name(ctx: &StepCtx<'_>) -> Result<(), String> {
        let lab = &ctx.lab.lab_id;
        let (old, old_url) = (ctx.agent_name()?, agent_url(ctx)?);
        let made = read_project(ctx).await.as_ref().and_then(project_made).unwrap_or_else(chrono::Utc::now);
        let mut name = new_agent_name(lab, made);
        if name == old {
            name = format!("{name}-{}", chrono::Utc::now().format("%H%M%S"));
        }
        for entry in ctx.journal.open_entries(lab)? {
            if matches!(&entry.change, Change::Created { delete_url, .. } if delete_url.eq_ignore_ascii_case(&old_url)) {
                ctx.journal.mark_undone(entry.id)?;
            }
        }
        ctx.set_output(AGENT_NAME_KEY, &name)?;
        ctx.journal.delete_output(lab, LEFT_BEHIND_KEY)?;
        ctx.note(format!(
            "Foundry cannot delete agent {old}: its address still points at a Foundry resource deleted earlier. The lab uses agent {name} from now on; {old} stays listed in the Foundry project and costs nothing."
        ));
        Ok(())
    }

    /// The agent's Entra agent identity, if Foundry has created it.
    async fn identity(ctx: &StepCtx<'_>, agent: &Value) -> Result<Option<String>, String> {
        let Some(id) = agent.pointer("/instance_identity/principal_id").and_then(Value::as_str) else { return Ok(None) };
        Ok(ctx.api.get_opt(&format!("{GRAPH}/v1.0/servicePrincipals/{id}?$select=id,displayName")).await?.map(|sp| field(&sp, "displayName")))
    }

    /// GET the agent, retrying while the data-plane role propagates.
    async fn read(ctx: &StepCtx<'_>, wait: bool) -> Result<Option<Value>, String> {
        let polls = if wait { ROLE_POLLS } else { 1 };
        let url = agent_url(ctx)?;
        let mut host_waits = 0;
        for poll in 0..polls {
            match ctx.api.get_opt(&url).await {
                Ok(agent) => return Ok(agent),
                // Renewing access was refused: nothing reached Foundry, so no role is propagating.
                Err(ApiError::Permission(m)) if crate::auth::renewal_refused(&m) => return Err(m.to_string()),
                Err(e) if is_unauthorized(&e) => return Err(NEEDS_FOUNDRY_CONSENT.into()),
                Err(e) if host_not_ready(&e) => {
                    host_waits += 1;
                    if !wait || host_waits > HOST_WAITS {
                        return Err(host_not_ready_message(ctx));
                    }
                    ctx.note(format!("Waiting for the new Foundry resource's address {} to answer…", host(ctx)));
                    super::stop::pause(&ctx.lab.lab_id, super::POLL).await?;
                }
                Err(ApiError::Permission(_)) if poll + 1 < polls => {
                    ctx.note(ROLE_PROPAGATING);
                    super::stop::pause(&ctx.lab.lab_id, super::POLL).await?;
                }
                Err(ApiError::Permission(m)) => return Err(format!("{ROLE_PROPAGATING} Still refused: {m}")),
                Err(e) => return Err(e.to_string()),
            }
        }
        // The last read was still waiting for the address.
        Err(host_not_ready_message(ctx))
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

    fn verify_timeout(&self) -> std::time::Duration {
        std::time::Duration::from_secs(300)
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        // The agent lives on the Foundry resource's own address, which exists
        // only once the resource does: never ask it before then.
        let (name, url) = (ctx.agent_name()?, agent_url(ctx)?);
        let project = ctx.get_opt_registered(&format!("{}?{API}", project_url(ctx))).await?;
        if project.as_ref().is_none_or(|p| state(p) != "Succeeded") {
            return Ok(Inspection::Needed { changes: vec![format!("Create agent {name} on {MODEL}, with an Entra agent identity, once the Foundry project is ready")] });
        }
        let agent = ctx.api.get_opt(&url).await;
        if let Ok(Some(agent)) = &agent {
            if Self::left_behind(ctx, agent, project.as_ref()).await? {
                return Ok(Inspection::Needed {
                    changes: vec![format!("Make agent {name} again: the one there was made for an earlier Foundry project with the same name, and Foundry refuses changes to it")],
                });
            }
        }
        match agent {
            Err(e) if host_not_ready(&e) => Ok(Inspection::Unread { why: host_not_ready_message(ctx), otherwise: vec![host_not_ready_message(ctx)] }),
            // Made by a run that was cut off, or on another computer: take it
            // over, so Dehydrate here removes it and checks its identity went.
            Ok(Some(_)) if !ctx.recorded(&url)? => Ok(Inspection::Needed {
                changes: vec![format!("Continue with agent {name}, already made for this lab (by an earlier run that was cut off, or on another computer)")],
            }),
            Ok(Some(agent)) => Ok(match Self::identity(ctx, &agent).await? {
                Some(identity) => Inspection::Done { evidence: format!("Agent {name} exists; its Entra agent identity is '{identity}'. Agent 365 lists it too when Agent 365 is active in the tenant.") },
                None => Inspection::Needed { changes: vec!["Wait for the agent's Entra agent identity".into()] },
            }),
            Ok(None) => Ok(Inspection::Needed { changes: vec![format!("Create agent {name} on {MODEL}, with an Entra agent identity")] }),
            Err(ApiError::Permission(m)) if crate::auth::renewal_refused(&m) => Err(m.to_string()),
            Err(e) if is_unauthorized(&e) => Ok(Inspection::Blocked { reason: NEEDS_FOUNDRY_CONSENT.into() }),
            // 403: the role is still propagating; apply waits for it.
            Err(ApiError::Permission(_)) => Ok(Inspection::Unread { why: ROLE_PROPAGATING.into(), otherwise: vec![ROLE_PROPAGATING.into()] }),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Seen with its Entra agent identity: keep the identity. Foundry can
    /// finish it after this step's own wait, and another computer can have
    /// made the agent; without it the publish step takes the agent for
    /// another one and publishes it again on every run, and Dehydrate
    /// cannot check that the identity went with the agent.
    async fn found_done(&self, ctx: &StepCtx<'_>, _evidence: &str) -> Result<(), String> {
        let Ok(Some(agent)) = ctx.api.get_opt(&agent_url(ctx)?).await else { return Ok(()) };
        if let Some(id) = agent.pointer("/instance_identity/principal_id").and_then(Value::as_str).filter(|id| !id.is_empty()) {
            if ctx.output("agentIdentityId")?.as_deref() != Some(id) {
                ctx.set_output("agentIdentityId", id)?;
            }
        }
        Ok(())
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let mut existing = Self::read(ctx, true).await?;
        if let Some(agent) = &existing {
            if Self::left_behind(ctx, agent, None).await? {
                existing = Self::replace_left_behind(ctx).await?;
            }
        }
        let (mut name, mut url) = (ctx.agent_name()?, agent_url(ctx)?);
        // An agent from an earlier try is reused: never POST it twice.
        if existing.is_some() {
            ctx.adopt(&format!("Foundry agent {name}"), &url, None)?;
        } else {
            // Reading an agent that is not there answers 404, which does not
            // show that the role works yet: a 403 on creating it waits for the
            // role like a 403 on reading does.
            let polls = ROLE_POLLS;
            let mut project_waits = 0;
            let mut replaced = false;
            for poll in 0..polls {
                let base = url.replace(&format!("/{name}?"), "?");
                match ctx.api.call(Method::Post, &base, Some(agent_body(&ctx.lab.lab_id, &name))).await {
                    Ok(_) => break,
                    // The name is this lab's own, in this lab's project: an
                    // earlier try made it, and it is ours. Seen live, after a
                    // 404 "Project not found" from a project minutes old: an
                    // agent left from an earlier project of the same name,
                    // which is replaced.
                    Err(e) if e.status() == Some(409) && e.to_string().to_ascii_lowercase().contains("already exists") => {
                        match ctx.api.get_opt(&url).await.map_err(|e| e.to_string())? {
                            Some(agent) if !replaced && Self::left_behind(ctx, &agent, None).await? => {
                                replaced = true;
                                let made_before = Self::replace_left_behind(ctx).await?.is_some();
                                (name, url) = (ctx.agent_name()?, agent_url(ctx)?);
                                if made_before {
                                    ctx.note(format!("Agent {name} was made by the try before: continuing with it."));
                                    break;
                                }
                            }
                            _ => {
                                ctx.note(format!("Agent {name} was made by the try before: continuing with it."));
                                break;
                            }
                        }
                    }
                    // Renewing access was refused: nothing reached Foundry, so no role is propagating.
                    Err(ApiError::Permission(m)) if crate::auth::renewal_refused(&m) => return Err(m.to_string()),
                    Err(e) if is_unauthorized(&e) => return Err(NEEDS_FOUNDRY_CONSENT.into()),
                    Err(e) if host_not_ready(&e) => return Err(host_not_ready_message(ctx)),
                    // A project made seconds ago can answer "Project not found"
                    // to the agent service for a minute or two: wait for it.
                    Err(ApiError::NotFound(m)) => {
                        project_waits += 1;
                        if project_waits > PROJECT_WAITS || poll + 1 >= polls {
                            return Err(format!("{} {} {m}", project_not_ready_message(ctx), "Foundry still answers:"));
                        }
                        ctx.note(format!("Waiting for Foundry's agent service to see the new project {}…", project_name(&ctx.lab.lab_id)));
                        super::stop::pause(&ctx.lab.lab_id, super::POLL).await?;
                    }
                    Err(ApiError::Permission(_)) if poll + 1 < polls => {
                        ctx.note(ROLE_PROPAGATING);
                        super::stop::pause(&ctx.lab.lab_id, super::POLL).await?;
                    }
                    Err(ApiError::Permission(m)) => return Err(format!("{ROLE_PROPAGATING} Still refused: {m}")),
                    Err(e) => return Err(e.to_string()),
                }
            }
            // Dehydrate deletes the agent, then checks its agent identity went
            // too. An agent made again keeps the one entry.
            if !ctx.recorded(&url)? {
                ctx.record(Change::Created { label: format!("Foundry agent {name}"), delete_url: url, purge_url: None })?;
            }
            ctx.journal.delete_output(&ctx.lab.lab_id, LEFT_BEHIND_KEY)?;
        }
        for _ in 0..30 {
            if let Some(agent) = Self::read(ctx, false).await? {
                if let Some(identity) = Self::identity(ctx, &agent).await? {
                    // Kept so dehydrate can check the identity went with the agent.
                    if let Some(id) = agent.pointer("/instance_identity/principal_id").and_then(Value::as_str) {
                        ctx.set_output("agentIdentityId", id)?;
                    }
                    return Ok(format!("Agent {name} has Entra agent identity '{identity}'."));
                }
            }
            ctx.note("Waiting for Foundry to create the agent's Entra agent identity…");
            super::stop::pause(&ctx.lab.lab_id, super::POLL).await?;
        }
        Ok(format!("Created agent {name}; its Entra agent identity is still being created."))
    }
}

// ------------------------------------------------------------ publish

/// Microsoft 365 Copilot, where Agents > Your agents lists an agent published for you.
pub const COPILOT_URL: &str = "https://m365.cloud.microsoft/chat";
/// Microsoft 365 admin center > Agents > Requests: agents waiting for an admin's approval.
pub const AGENT_REQUESTS_URL: &str = "https://admin.cloud.microsoft/?#/agents/all/requested";
/// Microsoft 365 admin center > Agents > All agents.
pub const ALL_AGENTS_URL: &str = "https://admin.cloud.microsoft/?#/agents/all";
const REPO_URL: &str = "https://github.com/patrick-shim/ME7-LAB-HYDRATOR";
/// What was published: scope|agent identity|title id|app version.
pub const PUBLISHED_KEY: &str = "agentPublished";
/// Set once the published app carries the lab's icons (see [`publish_body`]):
/// an agent published before without them is published again once.
pub const ICON_KEY: &str = "agentPublishedIcon";
/// Only recorded, never shown. It stays as it is when the icon is drawn anew,
/// so an agent that has the lab's icon is not published again for it.
pub const ICON_MARK: &str = "e7";
/// The Teams app's icons: 192x192 in color, full square (Teams rounds it),
/// and a 32x32 white outline on transparent. Sources in icons/agent/*.svg.
const COLOR_ICON: &[u8] = include_bytes!("../../icons/agent/color.png");
const OUTLINE_ICON: &[u8] = include_bytes!("../../icons/agent/outline.png");

/// The agent's name in Teams and Microsoft 365 Copilot (Teams allows 30 characters).
pub fn published_name(lab_id: &str) -> String {
    super::naming::named(lab_id, format!("ME7 Lab helpdesk {lab_id}"))
}

/// Shared: only you, under Your agents, with no approval. Tenant: everyone in
/// the organization, once an admin approves it in the Microsoft 365 admin center.
pub fn publish_scope(options: &super::LabOptions) -> &'static str {
    if options.agent_org_share { "Tenant" } else { "Shared" }
}

fn audience(scope: &str) -> &'static str {
    if scope == "Tenant" { "for everyone in your organization, once you approve it" } else { "for you" }
}

/// Microsoft refuses an app version it has seen before: one per publish,
/// from the time (1.YYYYMMDD.HHMMSS, without leading zeros).
pub fn app_version(at: chrono::DateTime<chrono::Utc>) -> String {
    format!("1.{}.{}", at.format("%Y%m%d"), at.format("%H%M%S").to_string().parse::<u32>().unwrap_or(0))
}

pub fn publish_body(lab_id: &str, scope: &str, version: &str) -> Value {
    json!({
        "agentDisplayName": published_name(lab_id),
        "performBotRegistration": true,
        "publishScope": scope,
        "publishAsAutopilot": false,
        "appVersion": version,
        "shortDescription": super::naming::named(lab_id, format!("Sample IT helpdesk agent of ME7 lab {lab_id}.")),
        "fullDescription": super::naming::named(lab_id, format!("The sample IT helpdesk agent of ME7 lab {lab_id}, a Microsoft Foundry prompt agent on {MODEL}. It answers questions about signing in, devices and Microsoft 365, and the weather when the lab has its weather MCP server. Made by Microsoft ME7 Lab Hydrator; Dehydrate deletes it.")),
        "developerName": super::naming::named(lab_id, "Microsoft ME7 Lab Hydrator"),
        "developerWebsiteUrl": REPO_URL,
        "privacyUrl": format!("{REPO_URL}#safety-and-privacy"),
        "termsOfUseUrl": format!("{REPO_URL}/blob/main/LICENSE"),
        "colorIconBase64": BASE64.encode(COLOR_ICON),
        "outlineIconBase64": BASE64.encode(OUTLINE_ICON),
    })
}

fn publish_url(lab_id: &str, tenant_id: &str, agent: &str) -> String {
    format!("{}/agents/{agent}/microsoft365/publish?api-version=v1", super::agentchat::project_endpoint(lab_id, tenant_id))
}

/// Where to publish by hand when Microsoft refuses the app.
fn by_hand(lab_id: &str, agent: &str) -> String {
    format!(
        "To publish it by hand (the Foundry portal asks for Foundry Project Manager on the Foundry resource): ai.azure.com > project {} > Agents > {agent} > Publish > Microsoft 365 Copilot and Teams.",
        project_name(lab_id)
    )
}

fn remove_hint(scope: &str, lab_id: &str) -> String {
    let name = published_name(lab_id);
    if scope == "Tenant" {
        format!("Dehydrate deletes the agent, so '{name}' stops answering, and its copies in your organization's Teams apps. Microsoft 365 Copilot can list it for a while longer: to take it out of your organization's list, Microsoft 365 admin center > Agents > All agents > '{name}' > Remove (or Block).")
    } else {
        format!("Dehydrate takes '{name}' out of Teams and Microsoft 365 Copilot, then deletes the agent. If it is still in your own list: Microsoft 365 Copilot > Agents > '{name}' > Remove, and in Teams: Apps > Manage your apps > '{name}' > Remove.")
    }
}

/// Takes back what the publish step published for you alone: Microsoft does
/// this for a publication of yours, not for one of the whole organization.
/// `Ok(false)`: not published for you, so there is nothing to take back.
/// Also an error when the agent is gone already: its entry can still be in your list.
pub async fn unpublish(api: &dyn crate::api::Api, lab: &super::LabContext, journal: &super::journal::Journal) -> Result<bool, ApiError> {
    let published = journal.output(&lab.lab_id, PUBLISHED_KEY).ok().flatten().unwrap_or_default();
    if !published.starts_with("Shared|") {
        return Ok(false);
    }
    let agent = lab_agent_name(journal, &lab.lab_id).unwrap_or_else(|_| agent_name(&lab.lab_id));
    api.call(Method::Post, &publish_url(&lab.lab_id, &lab.tenant_id, &agent).replace("/microsoft365/publish?", "/microsoft365/unpublish?"), None).await?;
    // Should the rest of the Dehydrate stop here, the next Hydrate publishes again.
    for key in [PUBLISHED_KEY, ICON_KEY] {
        if let Err(e) = journal.delete_output(&lab.lab_id, key) {
            crate::activitylog::note(&lab.lab_id, "agent-publish", &e);
        }
    }
    Ok(true)
}

/// The label of the publish step's reminder for an agent published for you alone.
pub(super) fn published_for_you(label: &str) -> bool {
    label.ends_with("(you)")
}

/// What to do by hand when Microsoft did not take the publication back.
pub(super) fn unpublish_hint(lab_id: &str) -> String {
    remove_hint("Shared", lab_id)
}

fn with_note(message: String, note: String) -> String {
    if note.is_empty() { message } else { format!("{message} {note}") }
}

pub struct AgentPublish;

#[async_trait]
impl Step for AgentPublish {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "agent-publish", stage: "AI agents", title: "Publish the sample agent to Teams and Microsoft 365 Copilot",
            why: "So you can chat with the lab's Foundry agent where people work: it appears under Agents > Your agents in Microsoft 365 Copilot and as an app in Teams, only for you and with no approval. With Share the sample agent with your organization in Lab options it goes to everyone instead, once you approve it in the Microsoft 365 admin center. Answers use the same agent, model and tools as in Foundry. When the lab's agent is made again, this step also deletes the Teams copy and Entra agent blueprint of the one before; Dehydrate deletes them all.",
            mode: StepMode::Auto, reversibility: Reversibility::Partial,
            learn_url: "https://learn.microsoft.com/en-us/azure/foundry/agents/how-to/publish-copilot",
            portal_url: Some(COPILOT_URL),
            depends_on: &["foundry-agent"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        let lab = &ctx.lab.lab_id;
        let scope = publish_scope(&ctx.lab.options);
        let publish = format!("Publish agent {} to Teams and Microsoft 365 Copilot as '{}', {}", ctx.agent_name()?, published_name(lab), audience(scope));
        let Some(published) = ctx.output(PUBLISHED_KEY)? else { return Ok(Inspection::Needed { changes: vec![publish] }) };
        let parts: Vec<&str> = published.splitn(4, '|').collect();
        if parts.first() != Some(&scope) {
            return Ok(Inspection::Needed { changes: vec![format!("{publish} (Lab options changed who it is for)")] });
        }
        let identity = ctx.output("agentIdentityId")?.unwrap_or_default();
        if parts.get(1).copied().unwrap_or_default() != identity {
            return Ok(Inspection::Needed { changes: vec![format!("{publish} (the agent was made again since it was published)")] });
        }
        if ctx.output(ICON_KEY)?.as_deref() != Some(ICON_MARK) {
            let name = ctx.agent_name()?;
            return Ok(Inspection::Needed {
                changes: vec![if scope == "Tenant" {
                    format!("Publish agent {name} again as '{}' with the lab's icon instead of Microsoft's default one: a new app version, which waits for your approval again", published_name(lab))
                } else {
                    format!("Publish agent {name} again as '{}' with the lab's icon instead of Microsoft's default one", published_name(lab))
                }],
            });
        }
        let version = parts.get(3).copied().unwrap_or("?");
        let approved = ctx.output(&super::secops::attested_key(APPROVAL_STEP))?.is_some();
        let evidence = if scope == "Tenant" && approved {
            format!("'{}' is published for your organization (app version {version}) and approved: everyone finds it in Microsoft 365 Copilot under Agents > Built by your org.", published_name(lab))
        } else if scope == "Tenant" {
            format!("'{}' is published for your organization (app version {version}). Once you approve it, everyone finds it in Microsoft 365 Copilot under Agents > Built by your org.", published_name(lab))
        } else {
            format!("'{}' is published for you (app version {version}): Microsoft 365 Copilot > Agents > Your agents, and Teams > Apps. A new agent can take up to an hour to show there.", published_name(lab))
        };
        let left = super::published::leftovers(ctx.api, lab, &ctx.lab.tenant_id, &identity, version).await;
        let tried = super::published::tried(ctx, &left).await?;
        if left.deletable() && tried.is_none() {
            return Ok(Inspection::Needed { changes: left.changes(lab) });
        }
        Ok(Inspection::Done { evidence: with_note(evidence, super::published::note(lab, &left, version, tried.as_deref())) })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let lab = ctx.lab.lab_id.clone();
        let name = ctx.agent_name()?;
        let scope = publish_scope(&ctx.lab.options);
        if let Some((identity, version)) = still_published(ctx)? {
            // Published as it is: only what earlier agents left is to delete.
            let left = super::published::leftovers(ctx.api, &lab, &ctx.lab.tenant_id, &identity, &version).await;
            let note = super::published::tidy(ctx, &left, &version).await?;
            return Ok(with_note(format!("'{}' is published (app version {version}).", published_name(&lab)), note));
        }
        let agent = ctx
            .api
            .get_opt(&agent_url(ctx)?)
            .await
            .map_err(|e| super::agentchat::readable(&lab, &ctx.lab.tenant_id, &e))?
            .ok_or_else(|| format!("Agent {name} is not there yet. Choose Continue hydrating: its step creates it first."))?;
        let identity = agent.pointer("/instance_identity/principal_id").and_then(Value::as_str).unwrap_or_default().to_owned();
        let now = chrono::Utc::now();
        let mut answer = None;
        let mut icons = true;
        for (attempt, version) in [app_version(now), app_version(now + chrono::Duration::seconds(1)), app_version(now + chrono::Duration::seconds(2))].into_iter().enumerate() {
            let mut body = publish_body(&lab, scope, &version);
            if !icons {
                if let Some(fields) = body.as_object_mut() {
                    fields.remove("colorIconBase64");
                    fields.remove("outlineIconBase64");
                }
            }
            match ctx.api.call(Method::Post, &publish_url(&lab, &ctx.lab.tenant_id, &name), Some(body)).await {
                Ok(a) => {
                    answer = Some((a, version));
                    break;
                }
                // Published a moment ago with this version (a retried run): take the next.
                Err(e) if attempt < 2 && e.to_string().to_ascii_lowercase().contains("already exists") => continue,
                // Microsoft refused the icons themselves: publish without them
                // rather than not at all; the step says so.
                Err(e) if icons && e.status() == Some(400) && e.to_string().to_ascii_lowercase().contains("icon") => {
                    icons = false;
                    continue;
                }
                Err(e) if is_unauthorized(&e) => return Err(NEEDS_FOUNDRY_CONSENT.into()),
                Err(ApiError::Permission(m)) if !crate::auth::renewal_refused(&m) => {
                    return Err(format!(
                        "Foundry refused publishing the agent. It needs your Foundry User role on project {}, which the step 'Give the lab access to the Foundry project' gives (a new role can take up to 30 minutes to work); choose Continue hydrating later. {} ({m})",
                        project_name(&lab),
                        by_hand(&lab, &name)
                    ))
                }
                Err(e) => return Err(format!("{} {}", super::agentchat::readable(&lab, &ctx.lab.tenant_id, &e), by_hand(&lab, &name))),
            }
        }
        let (answer, version) = answer.ok_or_else(|| format!("Microsoft refused every new app version the step sent. Choose Continue hydrating. {}", by_hand(&lab, &name)))?;
        let title = answer.get("titleId").and_then(Value::as_str).unwrap_or_default();
        ctx.record(Change::Manual {
            label: format!("Agent '{}' in Teams and Microsoft 365 Copilot ({})", published_name(&lab), if scope == "Tenant" { "your organization" } else { "you" }),
            undo_hint: remove_hint(scope, &lab),
            portal_url: if scope == "Tenant" { ALL_AGENTS_URL.into() } else { COPILOT_URL.into() },
        })?;
        ctx.set_output(PUBLISHED_KEY, &format!("{scope}|{identity}|{title}|{version}"))?;
        // Without the icons too: publishing again would not change Microsoft's answer.
        ctx.set_output(ICON_KEY, ICON_MARK)?;
        if scope == "Tenant" {
            // Each app version waits for its own approval in the admin center:
            // the approval you confirmed was for the one before.
            ctx.journal.delete_output(&lab, &super::secops::attested_key(APPROVAL_STEP))?;
        }
        let done = if scope == "Tenant" {
            format!("Sent '{}' to your organization's agent list (app version {version}). It waits for an admin's approval: the next step shows where.", published_name(&lab))
        } else {
            format!("Published '{}' for you (app version {version}). Find it in Microsoft 365 Copilot under Agents > Your agents, or in Teams under Apps; a new agent can take up to an hour to show there.", published_name(&lab))
        };
        let done = if icons { done } else { with_note(done, "Microsoft refused the lab's icon, so the app shows Microsoft's default icon.".into()) };
        // A new agent leaves a new set behind: try it.
        ctx.journal.delete_output(&lab, super::published::TIDY_KEY)?;
        let left = super::published::leftovers(ctx.api, &lab, &ctx.lab.tenant_id, &identity, &version).await;
        Ok(with_note(done, super::published::tidy(ctx, &left, &version).await?))
    }
}

/// The identity and app version of the last publish, when it still stands:
/// for the same audience and the same agent (as `inspect` checks).
fn still_published(ctx: &StepCtx<'_>) -> Result<Option<(String, String)>, String> {
    let Some(published) = ctx.output(PUBLISHED_KEY)? else { return Ok(None) };
    let parts: Vec<&str> = published.splitn(4, '|').collect();
    let identity = ctx.output("agentIdentityId")?.unwrap_or_default();
    let version = parts.get(3).copied().unwrap_or_default();
    let icons = ctx.output(ICON_KEY)?.as_deref() == Some(ICON_MARK);
    Ok((parts.first() == Some(&publish_scope(&ctx.lab.options)) && parts.get(1).copied().unwrap_or_default() == identity && !version.is_empty() && icons).then(|| (identity, version.to_owned())))
}

const APPROVAL_STEP: &str = "agent-approval";

/// The app version the last publish sent ("scope|identity|title|version").
fn published_version(ctx: &StepCtx<'_>) -> Result<Option<String>, String> {
    Ok(ctx.output(PUBLISHED_KEY)?.and_then(|p| p.splitn(4, '|').nth(3).map(str::to_owned)).filter(|v| !v.is_empty()))
}

pub struct AgentApproval;

#[async_trait]
impl Step for AgentApproval {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: APPROVAL_STEP, stage: "AI agents", title: "Approve the sample agent for your organization",
            why: "An agent shared with the whole organization waits for an admin's approval in the Microsoft 365 admin center. Once approved, everyone in the tenant finds it in Microsoft 365 Copilot under Agents > Built by your org. Microsoft offers no API for the approval.",
            mode: StepMode::Guided, reversibility: Reversibility::Partial,
            learn_url: "https://learn.microsoft.com/en-us/azure/foundry/agents/how-to/publish-copilot",
            portal_url: Some(AGENT_REQUESTS_URL),
            depends_on: &["agent-publish"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if !ctx.lab.options.agent_org_share {
            return Ok(Inspection::Done { evidence: "Not chosen in Lab options: the sample agent is published only for you, with no approval.".into() });
        }
        super::secops::attested(ctx, vec![
            match published_version(ctx)? {
                Some(version) => format!("Microsoft 365 admin center > Agents > Requests: approve '{}' version {version}, the newest (Global Administrator or AI Administrator)", published_name(&ctx.lab.lab_id)),
                None => format!("Microsoft 365 admin center > Agents > Requests: approve '{}' (Global Administrator or AI Administrator)", published_name(&ctx.lab.lab_id)),
            },
            "Once approved, everyone in the tenant finds it in Microsoft 365 Copilot under Agents > Built by your org; that can take up to an hour".into(),
        ])
    }

    async fn apply(&self, _ctx: &StepCtx<'_>) -> Result<String, String> {
        Ok("Waiting for you to confirm.".into())
    }

    fn self_attested(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_models_end_is_said_ninety_days_ahead_and_after() {
        let (year, month, day) = MODEL_RETIRES;
        let ends = chrono::NaiveDate::from_ymd_opt(year, month, day).unwrap();
        let said = |days: i64| model_ends(ends + chrono::Duration::days(days));
        assert_eq!(said(-MODEL_NOTICE_DAYS - 1), None);
        assert!(said(-MODEL_NOTICE_DAYS).unwrap().contains("retires the model"));
        assert!(said(0).unwrap().contains("retired the model"));
    }


    #[test]
    fn account_body_enables_projects_with_a_unique_subdomain() {
        let body = account_body("abc123", "tenant-1", "eastus2");
        assert_eq!(body["kind"], "AIServices");
        assert_eq!(body["properties"]["allowProjectManagement"], true);
        assert_eq!(body["properties"]["customSubDomainName"], "aif-e7lab-abc123");
        assert_eq!(body["location"], "eastus2");
        assert_eq!(body["properties"]["disableLocalAuth"], true, "Entra sign-in only");
    }

    #[test]
    fn agent_is_a_prompt_agent_on_the_lab_model() {
        let body = agent_body("abc123", &agent_name("abc123"));
        assert_eq!(body["name"], "e7lab-abc123-helpdesk");
        assert_eq!(body["definition"]["kind"], "prompt");
        assert_eq!(body["definition"]["model"], MODEL);
    }

    #[test]
    fn a_new_agent_name_carries_when_the_project_was_made() {
        use chrono::TimeZone;
        let made = chrono::Utc.with_ymd_and_hms(2026, 12, 18, 23, 40, 12).unwrap();
        assert_eq!(new_agent_name("abc123", made), "e7lab-abc123-helpdesk-2612182340");
        assert!(new_agent_name("abc123", made).len() <= 63, "Foundry agent names stay within 63 characters");
    }

    #[test]
    fn each_publish_gets_a_new_app_version_and_says_who_sees_it() {
        use chrono::TimeZone;
        let at = chrono::Utc.with_ymd_and_hms(2026, 12, 18, 3, 5, 9).unwrap();
        assert_eq!(app_version(at), "1.20261218.30509");
        assert_eq!(app_version(at + chrono::Duration::seconds(1)), "1.20261218.30510");
        let body = publish_body("abc123", "Shared", "1.2.3");
        assert_eq!(body["publishScope"], "Shared");
        assert_eq!(body["performBotRegistration"], true);
        assert_eq!(body["agentDisplayName"], "E7 Lab helpdesk abc123");
        assert!(published_name("abc123").len() <= 30, "Teams shows at most 30 characters");
        assert!(body["shortDescription"].as_str().unwrap().len() <= 80);
    }
}
