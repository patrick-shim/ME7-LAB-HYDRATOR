//! Lab option: a weather MCP server behind Azure AI Gateway, used by the lab's
//! Foundry agent and discovered by Agent 365.
//!
//! - The server is `mcp_server.py` (standard library only), run by an Azure
//!   Container App on a Microsoft Python image. It scales to zero and only
//!   answers requests that carry the key the app gave it and the gateway.
//! - Azure AI Gateway registers it as the tool server `weather`, allows only
//!   its one tool, and limits it to [`DAILY_LIMIT`] calls a day so the lab
//!   stays inside the gateway's free monthly requests.
//! - The Foundry agent calls it through the gateway with its own Entra agent
//!   identity (a RemoteTool connection), never with a key.
//! - Agent 365 lists the gateway's MCP servers once a Global Administrator
//!   connects Microsoft Azure under Agents > Settings > Gateways (portal only).
//!
//! Everything Azure lives in the lab resource group, so Dehydrate removes it.

use super::foundry::{account_name, agent_name, project_name, MODEL};
use super::journal::Change;
use super::secops::{attested, attested_key, register_provider};
use super::{Inspection, Reversibility, Step, StepCtx, StepInfo, StepMode};
use crate::api::{ApiError, Method};
use async_trait::async_trait;
use serde_json::{json, Value};

const APP_API: &str = "api-version=2024-03-01";
const GATEWAY_API: &str = "api-version=2026-11-01";
const CONNECTION_API: &str = "api-version=2025-04-01-preview";

/// The server's source, run as `python3 -c`.
pub const SERVER_SOURCE: &str = include_str!("mcp_server.py");
pub const IMAGE: &str = "mcr.microsoft.com/azurelinux/base/python:3.12";
pub const TOOL_SERVER: &str = "weather";
pub const NAMESPACE: &str = "weather";
pub const TOOL: &str = "get_current_weather";
/// The tool's name at the gateway: `<namespace>_<tool>`.
pub const GATEWAY_TOOL: &str = "weather_get_current_weather";
/// Calls a day the gateway lets through to the weather server: at most about
/// 9,300 a month, under the gateway's 10,000 free requests.
pub const DAILY_LIMIT: u32 = 300;
/// Built-in role "AI Gateway Tools User": call the tools of a tool server.
pub const TOOLS_USER: &str = "dce03f8d-857f-4e40-a90d-67770fa6ecd2";
pub const GATEWAY_AUDIENCE: &str = "https://ai.gateway.azure.com";
pub const GATEWAY_PORTAL: &str = "https://ai.gateway.azure.com/";
pub const AGENT365_TOOLS: &str = "https://admin.cloud.microsoft/";
/// Regions where Azure AI Gateway runs (Microsoft's GA list, November 2026).
pub const GATEWAY_REGIONS: &[&str] = &[
    "eastus", "eastus2", "westus", "westus2", "centralus", "northcentralus", "southcentralus", "canadaeast", "westeurope",
    "northeurope", "uksouth", "francecentral", "swedencentral", "australiaeast", "japaneast", "southeastasia",
];

const NOT_CHOSEN: &str = "Not chosen in Lab options.";

pub fn environment_name(lab_id: &str) -> String {
    format!("cae-e7lab-{lab_id}")
}

pub fn app_name(lab_id: &str) -> String {
    format!("e7lab-{lab_id}-weather")
}

pub fn gateway_name(lab_id: &str) -> String {
    format!("aigw-e7lab-{lab_id}")
}

pub fn connection_name(lab_id: &str) -> String {
    format!("e7lab-{lab_id}-weather-mcp")
}

/// The gateway's region: the lab's when AI Gateway runs there, else the
/// nearest region where it does.
pub fn gateway_region(lab_region: &str) -> &'static str {
    let region = lab_region.to_ascii_lowercase();
    if let Some(same) = GATEWAY_REGIONS.iter().find(|r| **r == region) {
        return same;
    }
    match region.as_str() {
        "koreacentral" | "koreasouth" | "japanwest" => "japaneast",
        "eastasia" | "centralindia" | "southindia" | "westindia" | "indonesiacentral" | "malaysiawest" => "southeastasia",
        "australiasoutheast" | "australiacentral" | "newzealandnorth" => "australiaeast",
        "canadacentral" => "canadaeast",
        "ukwest" => "uksouth",
        "francesouth" | "germanywestcentral" | "switzerlandnorth" | "italynorth" | "spaincentral" | "polandcentral" | "norwayeast" => "westeurope",
        "westcentralus" | "westus3" | "mexicocentral" => "westus2",
        _ => "eastus2",
    }
}

fn environment_url(ctx: &StepCtx<'_>) -> String {
    format!("{}/providers/Microsoft.App/managedEnvironments/{}?{APP_API}", ctx.lab.rg_url(), environment_name(&ctx.lab.lab_id))
}

fn app_base(ctx: &StepCtx<'_>) -> String {
    format!("{}/providers/Microsoft.App/containerApps/{}", ctx.lab.rg_url(), app_name(&ctx.lab.lab_id))
}

fn app_url(ctx: &StepCtx<'_>) -> String {
    format!("{}?{APP_API}", app_base(ctx))
}

fn gateway_base(ctx: &StepCtx<'_>) -> String {
    format!("{}/providers/Microsoft.ApiManagement/aigateways/{}", ctx.lab.rg_url(), gateway_name(&ctx.lab.lab_id))
}

fn gateway_url(ctx: &StepCtx<'_>) -> String {
    format!("{}?{GATEWAY_API}", gateway_base(ctx))
}

/// The tool server's resource path, without api-version: the scope of its role assignments.
fn tool_server_scope(ctx: &StepCtx<'_>) -> String {
    format!("{}/workspaces/default/toolServers/{TOOL_SERVER}", gateway_base(ctx))
}

fn tool_server_url(ctx: &StepCtx<'_>) -> String {
    format!("{}?{GATEWAY_API}", tool_server_scope(ctx))
}

fn connection_url(ctx: &StepCtx<'_>) -> String {
    format!(
        "{}/providers/Microsoft.CognitiveServices/accounts/{}/projects/{}/connections/{}?{CONNECTION_API}",
        ctx.lab.rg_url(),
        account_name(&ctx.lab.lab_id),
        project_name(&ctx.lab.lab_id),
        connection_name(&ctx.lab.lab_id)
    )
}

fn agent_base(ctx: &StepCtx<'_>) -> String {
    format!(
        "https://{}.services.ai.azure.com/api/projects/{}/agents/{}",
        account_name(&ctx.lab.lab_id),
        project_name(&ctx.lab.lab_id),
        agent_name(&ctx.lab.lab_id)
    )
}

fn role_url(ctx: &StepCtx<'_>, principal: &str) -> String {
    format!(
        "{}/providers/Microsoft.Authorization/roleAssignments/{}?api-version=2022-04-01",
        tool_server_scope(ctx),
        super::steps::role_assignment_name(&ctx.lab.lab_id, principal, TOOLS_USER)
    )
}

fn text(value: &Value, pointer: &str) -> String {
    value.pointer(pointer).and_then(Value::as_str).unwrap_or_default().to_owned()
}

fn state(value: &Value) -> String {
    text(value, "/properties/provisioningState")
}

fn chosen(ctx: &StepCtx<'_>) -> bool {
    ctx.lab.options.mcp_gateway
}

/// A random key the gateway sends to the weather server. It never leaves Azure:
/// the app reads it back from the Container App's secrets when it needs it.
fn new_key() -> String {
    format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple())
}

pub fn environment_body(lab_id: &str, region: &str) -> Value {
    json!({
        "location": region,
        "tags": { "e7lab": lab_id },
        "properties": { "workloadProfiles": [{ "name": "Consumption", "workloadProfileType": "Consumption" }] }
    })
}

pub fn app_body(lab_id: &str, region: &str, environment_id: &str, key: &str) -> Value {
    json!({
        "location": region,
        "tags": { "e7lab": lab_id },
        "properties": {
            "environmentId": environment_id,
            "configuration": {
                "activeRevisionsMode": "Single",
                "ingress": { "external": true, "targetPort": 8080, "transport": "auto", "allowInsecure": false },
                "secrets": [{ "name": "mcp-key", "value": key }]
            },
            "template": {
                "containers": [{
                    "name": "weather",
                    "image": IMAGE,
                    "command": ["python3", "-c", SERVER_SOURCE],
                    "env": [{ "name": "MCP_KEY", "secretRef": "mcp-key" }, { "name": "PORT", "value": "8080" }],
                    "resources": { "cpu": 0.25, "memory": "0.5Gi" }
                }],
                "scale": { "minReplicas": 0, "maxReplicas": 1 }
            }
        }
    })
}

pub fn gateway_body(lab_id: &str, region: &str) -> Value {
    json!({
        "type": "Microsoft.ApiManagement/aigateways",
        "location": region,
        "tags": { "e7lab": lab_id },
        "properties": { "publicNetworkAccess": "Enabled" }
    })
}

/// The tool server. `legacy_limit` writes the rate limit in the older
/// callsPerPeriod/periodSeconds form, for a gateway that refuses count/period.
pub fn tool_server_body(lab_id: &str, server_url: &str, key: &str, legacy_limit: bool) -> Value {
    let limit = if legacy_limit {
        json!({ "type": "requestRateLimit", "scope": "resource", "callsPerPeriod": DAILY_LIMIT, "periodSeconds": 86400, "counterKey": [] })
    } else {
        json!({ "type": "requestRateLimit", "count": DAILY_LIMIT, "period": "day", "counterKey": [] })
    };
    json!({
        "properties": {
            "toolServerType": "mcp",
            "displayName": format!("E7 Lab {lab_id} weather"),
            "description": format!("Current weather from Open-Meteo. E7 Lab {lab_id}, managed by E7 Lab Hydrator."),
            "allowList": [GATEWAY_TOOL],
            "endpoints": [{
                "kind": "mcp",
                "namespace": NAMESPACE,
                "mode": "failClosed",
                "mcp": { "endpoint": { "url": server_url }, "transport": "streamableHttp" },
                "authentication": { "headers": [{ "name": "x-e7lab-key", "value": key }] }
            }],
            "policies": [limit]
        }
    })
}

pub fn connection_body(mcp_endpoint: &str) -> Value {
    json!({ "properties": {
        "authType": "AgenticIdentityToken",
        "category": "RemoteTool",
        "target": mcp_endpoint,
        "audience": GATEWAY_AUDIENCE
    }})
}

pub const AGENT_INSTRUCTIONS: &str = "You are the IT helpdesk agent for a security lab. Answer questions about signing in, devices and Microsoft 365 briefly. For questions about the weather, use the weather tool and name Open-Meteo as the source. Never ask for passwords or one-time codes.";

/// A new version of the lab agent with the gateway's weather tool.
pub fn agent_version_body(lab_id: &str, mcp_endpoint: &str) -> Value {
    json!({
        "description": format!("E7 Lab {lab_id} sample IT helpdesk agent, with the lab's weather MCP server through Azure AI Gateway. Managed by E7 Lab Hydrator."),
        "definition": {
            "kind": "prompt",
            "model": MODEL,
            "instructions": AGENT_INSTRUCTIONS,
            "tools": [{
                "type": "mcp",
                "server_label": TOOL_SERVER,
                "server_url": mcp_endpoint,
                "require_approval": "never",
                "project_connection_id": connection_name(lab_id)
            }]
        }
    })
}

/// Whether an agent (or one of its versions) already has the weather tool at this endpoint.
pub fn agent_has_tool(agent: &Value, mcp_endpoint: &str) -> bool {
    ["/versions/latest/definition/tools", "/definition/tools"].iter().any(|pointer| {
        agent.pointer(pointer).and_then(Value::as_array).is_some_and(|tools| {
            tools.iter().any(|t| text(t, "/type") == "mcp" && text(t, "/server_url").eq_ignore_ascii_case(mcp_endpoint))
        })
    })
}

/// The MCP address clients use: the tool server's own, else the gateway's URL plus the documented path.
pub fn mcp_endpoint(gateway: &Value, tool_server: &Value) -> Option<String> {
    let own = text(tool_server, "/properties/mcpEndpointUrl");
    if !own.is_empty() {
        return Some(own);
    }
    let mut base = text(gateway, "/properties/gatewayUrl");
    if base.is_empty() {
        let host = text(gateway, "/properties/frontend/defaultHostname");
        if host.is_empty() {
            return None;
        }
        base = format!("https://{host}");
    }
    Some(format!("{}/default/toolservers/{TOOL_SERVER}/mcp", base.trim_end_matches('/')))
}

/// Polls an ARM resource until it is ready.
async fn wait_ready(ctx: &StepCtx<'_>, url: &str, what: &str, minutes: u64) -> Result<Value, String> {
    let polls = minutes * 6;
    for attempt in 0..polls {
        let current = ctx.api.get(url).await?;
        match state(&current).as_str() {
            "Succeeded" | "Active" => return Ok(current),
            "Failed" | "Canceled" => return Err(format!("{what} ended as {}. Hydrate again to retry.", state(&current))),
            other => {
                if attempt % 6 == 5 {
                    ctx.note(format!("{what} is still being created ({other})."));
                }
                super::stop::pause(&ctx.lab.lab_id, super::POLL).await?;
            }
        }
    }
    Err(format!("{what} is still being created. Hydrate again in a few minutes."))
}

async fn read_key(ctx: &StepCtx<'_>) -> Result<String, String> {
    let secrets = ctx.api.call(Method::Post, &format!("{}/listSecrets?{APP_API}", app_base(ctx)), None).await?;
    secrets
        .get("value")
        .and_then(Value::as_array)
        .and_then(|list| list.iter().find(|s| text(s, "/name") == "mcp-key"))
        .map(|s| text(s, "/value"))
        .filter(|k| !k.is_empty())
        .ok_or_else(|| format!("The weather server {} has no key. Hydrate again: the app sets a new one.", app_name(&ctx.lab.lab_id)))
}

/// Asks the weather server for its tools, the way the gateway will.
#[cfg(not(test))]
async fn probe(url: &str, key: &str) -> Result<(), String> {
    let client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(60)).build().map_err(|e| e.to_string())?;
    let reply = client
        .post(url)
        .header("x-e7lab-key", key)
        .header("Accept", "application/json, text/event-stream")
        .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }))
        .send()
        .await
        .map_err(|e| format!("could not reach it ({e})"))?;
    let status = reply.status();
    let body: Value = reply.json().await.map_err(|e| format!("answered {status} without JSON ({e})"))?;
    let tools: Vec<String> = body.pointer("/result/tools").and_then(Value::as_array).map(|t| t.iter().map(|t| text(t, "/name")).collect()).unwrap_or_default();
    if tools.iter().any(|t| t == TOOL) {
        Ok(())
    } else {
        Err(format!("answered {status} without the {TOOL} tool"))
    }
}

#[cfg(test)]
async fn probe(_url: &str, _key: &str) -> Result<(), String> {
    Ok(())
}

// ------------------------------------------------------------ server

pub struct McpServer;

#[async_trait]
impl Step for McpServer {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "mcp-server", stage: "AI agents", title: "Run the lab's weather MCP server",
            why: "A small MCP server with one tool, current weather from Open-Meteo, gives the lab a real tool to govern: Azure AI Gateway publishes it, the lab agent calls it, and Agent 365 lists it. It runs in an Azure Container App that scales to zero, so it costs nothing while idle and stays within Azure's free monthly Container Apps allowance at lab use.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/azure/container-apps/overview",
            portal_url: None,
            depends_on: &["resource-group"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if !chosen(ctx) {
            return Ok(Inspection::Done { evidence: NOT_CHOSEN.into() });
        }
        let name = app_name(&ctx.lab.lab_id);
        Ok(match ctx.api.get_opt(&app_url(ctx)).await? {
            Some(app) if state(&app) == "Succeeded" && !text(&app, "/properties/configuration/ingress/fqdn").is_empty() => Inspection::Done {
                evidence: format!("Weather MCP server {name} runs at https://{}/mcp.", text(&app, "/properties/configuration/ingress/fqdn")),
            },
            Some(app) => Inspection::Needed { changes: vec![format!("Finish weather MCP server {name} (now {})", state(&app))] },
            None => Inspection::Needed {
                changes: vec![
                    format!("Create Container Apps environment {} in {}", environment_name(&ctx.lab.lab_id), ctx.lab.options.region),
                    format!("Run weather MCP server {name} there (scales to zero, about US$0 a month)"),
                ],
            },
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let id = ctx.lab.lab_id.clone();
        let region = ctx.lab.options.region.clone();
        register_provider(ctx.api, &ctx.lab.subscription_id, "Microsoft.App").await?;

        let env_url = environment_url(ctx);
        let env = match ctx.api.get_opt(&env_url).await? {
            Some(env) if state(&env) == "Succeeded" => env,
            existing => {
                let entry = if existing.is_none() && !ctx.recorded(&env_url)? {
                    Some(ctx.record_first(&Change::Created { label: format!("Container Apps environment {}", environment_name(&id)), delete_url: env_url.clone(), purge_url: None })?)
                } else {
                    None
                };
                if let Err(e) = ctx.api.call(Method::Put, &env_url, Some(environment_body(&id, &region))).await {
                    if let Some(entry) = entry {
                        ctx.abandon(entry, &e)?;
                    }
                    return Err(e.to_string());
                }
                wait_ready(ctx, &env_url, "The Container Apps environment", 20).await?
            }
        };
        let env_id = text(&env, "/id");

        let url = app_url(ctx);
        let app = match ctx.api.get_opt(&url).await? {
            Some(app) if state(&app) == "Succeeded" => app,
            existing => {
                let entry = if existing.is_none() && !ctx.recorded(&url)? {
                    Some(ctx.record_first(&Change::Created { label: format!("Weather MCP server {}", app_name(&id)), delete_url: url.clone(), purge_url: None })?)
                } else {
                    None
                };
                if let Err(e) = ctx.api.call(Method::Put, &url, Some(app_body(&id, &region, &env_id, &new_key()))).await {
                    if let Some(entry) = entry {
                        ctx.abandon(entry, &e)?;
                    }
                    return Err(e.to_string());
                }
                wait_ready(ctx, &url, "The weather MCP server", 15).await?
            }
        };
        let fqdn = text(&app, "/properties/configuration/ingress/fqdn");
        if fqdn.is_empty() {
            return Err("The weather MCP server has no public address yet. Hydrate again in a minute.".into());
        }
        let server = format!("https://{fqdn}/mcp");
        ctx.set_output("mcpServerUrl", &server)?;

        // The first request starts the container (it scales to zero), which can take a minute.
        let key = read_key(ctx).await?;
        let mut last = String::new();
        for _ in 0..12 {
            match probe(&server, &key).await {
                Ok(()) => return Ok(format!("Weather MCP server {} answers at {server} with its {TOOL} tool.", app_name(&id))),
                Err(why) => {
                    last = why;
                    ctx.note("Waiting for the weather MCP server to start (it starts on the first request)…");
                    super::stop::pause(&id, super::POLL).await?;
                }
            }
        }
        Err(format!("The weather MCP server at {server} did not answer: {last}. Hydrate again in a few minutes."))
    }
}

// ------------------------------------------------------------ gateway

pub struct McpGateway;

impl McpGateway {
    /// (principal, principal type, label)
    async fn callers(ctx: &StepCtx<'_>) -> Result<Vec<(String, &'static str, String)>, String> {
        Ok(vec![
            (ctx.require_output("groupId")?, "Group", ctx.lab.group_name()),
            (super::steps::operator_id(ctx).await?, "User", "you (operator)".into()),
        ])
    }
}

#[async_trait]
impl Step for McpGateway {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "mcp-gateway", stage: "AI agents", title: "Publish the weather server through Azure AI Gateway",
            why: "Azure AI Gateway puts the MCP server behind one governed address: only its weather tool is allowed, callers sign in with Microsoft Entra ID, calls are limited to 300 a day, and Agent 365 can discover and block it. The gateway is free up to 10,000 requests a month (Microsoft's pricing note counts them per subscription, across all its gateways); the daily limit keeps the lab under that. From 1 January 2027 a gateway that passes 10,000 requests in a month costs US$500 that month.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/azure/ai-gateway/",
            portal_url: Some(GATEWAY_PORTAL),
            depends_on: &["mcp-server", "lab-group"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if !chosen(ctx) {
            return Ok(Inspection::Done { evidence: NOT_CHOSEN.into() });
        }
        let region = gateway_region(&ctx.lab.options.region);
        let gateway = match ctx.api.get_opt(&gateway_url(ctx)).await? {
            Some(g) if matches!(state(&g).as_str(), "Succeeded" | "Active") => g,
            Some(g) => return Ok(Inspection::Needed { changes: vec![format!("Finish gateway {} (now {})", gateway_name(&ctx.lab.lab_id), state(&g))] }),
            None => {
                return Ok(Inspection::Needed {
                    changes: vec![
                        format!("Create Azure AI Gateway {} in {region} (free up to 10,000 requests a month)", gateway_name(&ctx.lab.lab_id)),
                        format!("Register the weather server as tool server '{TOOL_SERVER}': only {GATEWAY_TOOL}, at most {DAILY_LIMIT} calls a day"),
                        format!("AI Gateway Tools User on it for {} and you", ctx.lab.group_name()),
                    ],
                })
            }
        };
        let Some(server) = ctx.api.get_opt(&tool_server_url(ctx)).await? else {
            return Ok(Inspection::Needed { changes: vec![format!("Register the weather server as tool server '{TOOL_SERVER}' ({GATEWAY_TOOL} only, {DAILY_LIMIT} calls a day)")] });
        };
        let mut missing = Vec::new();
        for (id, _, label) in Self::callers(ctx).await? {
            if ctx.api.get_opt(&role_url(ctx, &id)).await?.is_none() {
                missing.push(format!("AI Gateway Tools User on '{TOOL_SERVER}' → {label}"));
            }
        }
        if !missing.is_empty() {
            return Ok(Inspection::Needed { changes: missing });
        }
        let endpoint = mcp_endpoint(&gateway, &server).unwrap_or_default();
        Ok(Inspection::Done { evidence: format!("Azure AI Gateway {} publishes the weather tool at {endpoint}.", gateway_name(&ctx.lab.lab_id)) })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let id = ctx.lab.lab_id.clone();
        register_provider(ctx.api, &ctx.lab.subscription_id, "Microsoft.ApiManagement").await?;

        let url = gateway_url(ctx);
        let region = gateway_region(&ctx.lab.options.region);
        let gateway = match ctx.api.get_opt(&url).await? {
            Some(g) if matches!(state(&g).as_str(), "Succeeded" | "Active") => g,
            existing => {
                let entry = if existing.is_none() && !ctx.recorded(&url)? {
                    Some(ctx.record_first(&Change::Created { label: format!("Azure AI Gateway {}", gateway_name(&id)), delete_url: url.clone(), purge_url: None })?)
                } else {
                    None
                };
                if existing.is_none() {
                    if let Err(e) = ctx.api.call(Method::Put, &url, Some(gateway_body(&id, region))).await {
                        if let Some(entry) = entry {
                            ctx.abandon(entry, &e)?;
                        }
                        return Err(e.to_string());
                    }
                }
                ctx.note(format!("Creating Azure AI Gateway {} in {region}; this usually takes a few minutes.", gateway_name(&id)));
                wait_ready(ctx, &url, "The AI Gateway", 30).await?
            }
        };

        // The tool server is written every time, so it always carries the server's current address and key.
        let server = ctx.require_output("mcpServerUrl")?;
        let key = read_key(ctx).await?;
        let server_url = tool_server_url(ctx);
        if !ctx.recorded(&server_url)? {
            ctx.record(Change::Created { label: format!("AI Gateway tool server '{TOOL_SERVER}'"), delete_url: server_url.clone(), purge_url: None })?;
        }
        let written = match ctx.api.call(Method::Put, &server_url, Some(tool_server_body(&id, &server, &key, false))).await {
            Ok(v) => v,
            // An older gateway API spells the rate limit differently.
            Err(ApiError::Failed(m)) if m.contains(" 400") => ctx.api.call(Method::Put, &server_url, Some(tool_server_body(&id, &server, &key, true))).await.map_err(|e| e.to_string())?,
            Err(e) => return Err(e.to_string()),
        };
        let tool_server = if state(&written).is_empty() || matches!(state(&written).as_str(), "Succeeded" | "Active") {
            match ctx.api.get_opt(&server_url).await? {
                Some(t) => t,
                None => written,
            }
        } else {
            wait_ready(ctx, &server_url, "The AI Gateway tool server", 10).await?
        };
        let endpoint = mcp_endpoint(&gateway, &tool_server).ok_or("The AI Gateway did not return its address. Hydrate again in a few minutes.")?;
        ctx.set_output("mcpEndpoint", &endpoint)?;

        let mut granted = 0;
        for (principal, kind, label) in Self::callers(ctx).await? {
            let role = role_url(ctx, &principal);
            if ctx.api.get_opt(&role).await?.is_some() {
                continue;
            }
            ctx.api
                .call(Method::Put, &role, Some(json!({ "properties": {
                    "roleDefinitionId": format!("/subscriptions/{}/providers/Microsoft.Authorization/roleDefinitions/{TOOLS_USER}", ctx.lab.subscription_id),
                    "principalId": principal, "principalType": kind
                }})))
                .await?;
            ctx.record(Change::Created { label: format!("AI Gateway Tools User for {label}"), delete_url: role, purge_url: None })?;
            granted += 1;
        }
        Ok(format!("Azure AI Gateway {} publishes {GATEWAY_TOOL} at {endpoint} ({DAILY_LIMIT} calls a day; {granted} new caller role(s)).", gateway_name(&id)))
    }
}

// ------------------------------------------------------------ agent tool

pub struct McpAgentTool;

#[async_trait]
impl Step for McpAgentTool {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "mcp-agent-tool", stage: "AI agents", title: "Give the lab agent the weather tool through the gateway",
            why: "The lab's Foundry agent calls the weather tool through Azure AI Gateway with its own Entra agent identity, not a key. So every call is tied to the agent, limited by the gateway, and visible to Agent 365. The model's tokens are the only cost, as before.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/azure/foundry/agents/how-to/tools/governance",
            portal_url: Some("https://ai.azure.com/"),
            depends_on: &["mcp-gateway", "foundry-agent"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if !chosen(ctx) {
            return Ok(Inspection::Done { evidence: NOT_CHOSEN.into() });
        }
        let Some(endpoint) = ctx.output("mcpEndpoint")? else {
            return Ok(Inspection::Needed { changes: vec!["Connect the lab agent to the gateway's weather tool".into()] });
        };
        let mut needed = Vec::new();
        if ctx.api.get_opt(&connection_url(ctx)).await?.is_none() {
            needed.push(format!("Create Foundry connection {} to the gateway, signed in as the agent", connection_name(&ctx.lab.lab_id)));
        }
        if let Some(identity) = ctx.output("agentIdentityId")? {
            if ctx.api.get_opt(&role_url(ctx, &identity)).await?.is_none() {
                needed.push(format!("AI Gateway Tools User on '{TOOL_SERVER}' → the agent's Entra agent identity"));
            }
        }
        match ctx.api.get_opt(&format!("{}?api-version=v1", agent_base(ctx))).await {
            Ok(Some(agent)) if agent_has_tool(&agent, &endpoint) => {}
            Ok(_) => needed.push(format!("Add the weather tool to agent {}", agent_name(&ctx.lab.lab_id))),
            // The agent step reports Foundry permission problems itself.
            Err(ApiError::Permission(_)) => needed.push(format!("Add the weather tool to agent {}", agent_name(&ctx.lab.lab_id))),
            Err(e) => return Err(e.to_string()),
        }
        Ok(if needed.is_empty() {
            Inspection::Done { evidence: format!("Agent {} calls {GATEWAY_TOOL} through the gateway with its own identity.", agent_name(&ctx.lab.lab_id)) }
        } else {
            Inspection::Needed { changes: needed }
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let id = ctx.lab.lab_id.clone();
        let endpoint = ctx.require_output("mcpEndpoint")?;

        let connection = connection_url(ctx);
        if ctx.api.get_opt(&connection).await?.is_none() {
            ctx.api.call(Method::Put, &connection, Some(connection_body(&endpoint))).await?;
            ctx.record(Change::Created { label: format!("Foundry connection {}", connection_name(&id)), delete_url: connection, purge_url: None })?;
        }

        let identity = ctx.require_output("agentIdentityId")?;
        let role = role_url(ctx, &identity);
        if ctx.api.get_opt(&role).await?.is_none() {
            ctx.api
                .call(Method::Put, &role, Some(json!({ "properties": {
                    "roleDefinitionId": format!("/subscriptions/{}/providers/Microsoft.Authorization/roleDefinitions/{TOOLS_USER}", ctx.lab.subscription_id),
                    "principalId": identity, "principalType": "ServicePrincipal"
                }})))
                .await?;
            ctx.record(Change::Created { label: format!("AI Gateway Tools User for agent {}", agent_name(&id)), delete_url: role, purge_url: None })?;
        }

        let agent = ctx.api.get_opt(&format!("{}?api-version=v1", agent_base(ctx))).await.map_err(|e| e.to_string())?;
        if !agent.as_ref().is_some_and(|a| agent_has_tool(a, &endpoint)) {
            // A new agent version; Dehydrate removes the agent with all its versions.
            ctx.api.call(Method::Post, &format!("{}/versions?api-version=v1", agent_base(ctx)), Some(agent_version_body(&id, &endpoint))).await.map_err(|e| e.to_string())?;
        }
        Ok(format!("Agent {} calls {GATEWAY_TOOL} through the gateway with its own Entra agent identity.", agent_name(&id)))
    }
}

// ------------------------------------------------------------ Agent 365

pub struct McpAgent365;

#[async_trait]
impl Step for McpAgent365 {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "mcp-agent365", stage: "AI agents", title: "Let Agent 365 discover the gateway's MCP servers",
            why: "Once Microsoft Azure is connected as a gateway in Agent 365, the weather server appears under Agents > Tools with publisher AI Gateway, and an admin can block the server or its tool there; the gateway enforces it on every call. Connecting is a one-time consent for the tenant that only a Global Administrator can give, in the Microsoft 365 admin center, and Microsoft offers no API for it. Microsoft marks this connection as preview.",
            mode: StepMode::Guided, reversibility: Reversibility::Partial,
            learn_url: "https://learn.microsoft.com/en-us/microsoft-agent-365/admin/manage-tools-gateway",
            portal_url: Some(AGENT365_TOOLS),
            depends_on: &["mcp-gateway", "agent365"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if !chosen(ctx) {
            return Ok(Inspection::Done { evidence: NOT_CHOSEN.into() });
        }
        attested(ctx, vec![
            "Microsoft 365 admin center > Agents > Settings > Gateways: turn on Microsoft Azure and accept the permissions (Global Administrator)".into(),
            format!("After a few minutes, Agents > Tools lists the weather server of lab {} with publisher AI Gateway", ctx.lab.lab_id),
        ])
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        if ctx.output(&attested_key(ctx.step_id))?.is_none() {
            ctx.record(Change::Manual {
                label: "Agent 365 connected to Azure AI Gateway".into(),
                undo_hint: "Tenant-wide; usually left on. The lab's weather server leaves Agents > Tools when Dehydrate removes the gateway. To disconnect, turn off Microsoft Azure under Agents > Settings > Gateways.".into(),
                portal_url: AGENT365_TOOLS.into(),
            })?;
        }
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
    fn the_gateway_goes_to_the_nearest_region_that_has_it() {
        assert_eq!(gateway_region("eastus2"), "eastus2");
        assert_eq!(gateway_region("japaneast"), "japaneast");
        assert_eq!(gateway_region("koreacentral"), "japaneast");
        assert_eq!(gateway_region("eastasia"), "southeastasia");
        assert_eq!(gateway_region("germanywestcentral"), "westeurope");
        assert_eq!(gateway_region("somewherenew"), "eastus2");
    }

    #[test]
    fn the_server_runs_the_python_source_on_a_microsoft_image_and_scales_to_zero() {
        let body = app_body("abc123", "koreacentral", "/env", "k");
        let container = &body["properties"]["template"]["containers"][0];
        assert_eq!(container["image"], IMAGE);
        assert_eq!(container["command"][0], "python3");
        assert_eq!(container["command"][2], SERVER_SOURCE);
        assert_eq!(body["properties"]["template"]["scale"]["minReplicas"], 0);
        assert_eq!(body["properties"]["configuration"]["secrets"][0]["value"], "k");
        assert_eq!(container["env"][0]["secretRef"], "mcp-key");
        assert!(SERVER_SOURCE.contains("x-e7lab-key") && SERVER_SOURCE.contains(TOOL));
    }

    #[test]
    fn the_tool_server_allows_one_tool_keeps_the_key_in_a_header_and_limits_calls_a_day() {
        let body = tool_server_body("abc123", "https://srv/mcp", "k", false);
        let p = &body["properties"];
        assert_eq!(p["toolServerType"], "mcp");
        assert_eq!(p["allowList"], json!([GATEWAY_TOOL]));
        assert_eq!(GATEWAY_TOOL, format!("{NAMESPACE}_{TOOL}"));
        assert_eq!(p["endpoints"][0]["mcp"]["endpoint"]["url"], "https://srv/mcp");
        assert_eq!(p["endpoints"][0]["mcp"]["transport"], "streamableHttp");
        assert_eq!(p["endpoints"][0]["authentication"]["headers"][0], json!({ "name": "x-e7lab-key", "value": "k" }));
        assert_eq!(p["policies"][0], json!({ "type": "requestRateLimit", "count": DAILY_LIMIT, "period": "day", "counterKey": [] }));
        let legacy = tool_server_body("abc123", "https://srv/mcp", "k", true);
        assert_eq!(legacy["properties"]["policies"][0]["periodSeconds"], 86400);
        const { assert!(DAILY_LIMIT * 31 < 10_000, "a month of calls stays under the free allowance") };
    }

    #[test]
    fn the_endpoint_comes_from_the_tool_server_else_from_the_gateway() {
        let gateway = json!({ "properties": { "gatewayUrl": "https://gw.example/" } });
        assert_eq!(mcp_endpoint(&gateway, &json!({ "properties": { "mcpEndpointUrl": "https://own/mcp" } })).unwrap(), "https://own/mcp");
        assert_eq!(mcp_endpoint(&gateway, &json!({})).unwrap(), "https://gw.example/default/toolservers/weather/mcp");
        let host = json!({ "properties": { "frontend": { "defaultHostname": "h.example" } } });
        assert_eq!(mcp_endpoint(&host, &json!({})).unwrap(), "https://h.example/default/toolservers/weather/mcp");
        assert!(mcp_endpoint(&json!({}), &json!({})).is_none());
    }

    #[test]
    fn the_agent_calls_the_gateway_with_its_own_identity() {
        let connection = connection_body("https://gw/mcp");
        assert_eq!(connection["properties"]["authType"], "AgenticIdentityToken");
        assert_eq!(connection["properties"]["category"], "RemoteTool");
        assert_eq!(connection["properties"]["audience"], GATEWAY_AUDIENCE);
        let version = agent_version_body("abc123", "https://gw/mcp");
        let tool = &version["definition"]["tools"][0];
        assert_eq!(tool["type"], "mcp");
        assert_eq!(tool["project_connection_id"], connection_name("abc123"));
        assert!(agent_has_tool(&json!({ "versions": { "latest": version.clone() } }), "https://gw/mcp"));
        assert!(!agent_has_tool(&json!({ "versions": { "latest": version } }), "https://other/mcp"));
    }
}
