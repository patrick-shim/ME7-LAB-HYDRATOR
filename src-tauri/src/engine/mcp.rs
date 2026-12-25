//! Lab option: a weather MCP server behind Azure AI Gateway, used by the lab's
//! Foundry agent and discovered by Agent 365.
//!
//! - The server is `mcp_server.py` (standard library only), run by an Azure
//!   Container App on a Microsoft Python image. One copy always runs (a
//!   server woken from zero answers too late for Copilot), and it only
//!   answers requests that carry the key the app gave it and the gateway.
//! - Azure AI Gateway registers it as the tool server `weather`, allows only
//!   its one tool, and limits it to [`CALL_LIMIT`] calls every
//!   [`LIMIT_SECONDS`] seconds. Microsoft refuses windows longer than five
//!   minutes, so the limit slows a runaway caller but does not cap the month.
//! - The Foundry agent calls it through the gateway with its own Entra agent
//!   identity (a RemoteTool connection), never with a key.
//! - Agent 365 lists the gateway's MCP servers once a Global Administrator
//!   connects Microsoft Azure under Agents > Settings > Gateways (portal only).
//!
//! Everything Azure lives in the lab resource group, so Dehydrate removes it.

use super::agentchat::MODEL_SETTLING;
use super::foundry::{account_name, project_name, MODEL};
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
/// Every weather answer of the server ends with this credit; its errors do not.
pub const WEATHER_CREDIT: &str = "Weather data by Open-Meteo.com";
/// What the server says when Open-Meteo could not be asked (its certificate,
/// the network): the tool answered, but without the weather.
pub const UNREACHED: &str = "Open-Meteo could not be reached";
/// The tool's name at the gateway: `<namespace>_<tool>`.
pub const GATEWAY_TOOL: &str = "weather_get_current_weather";
/// Calls the gateway lets through to the weather server in each window of
/// [`LIMIT_SECONDS`]. One question to the agent takes about six (the MCP
/// handshake, the tool list, the call), so this is about ten questions. The
/// gateway's request limits take a window of 1 to 300 seconds only, so
/// nothing here caps a day or a month.
pub const CALL_LIMIT: u32 = 60;
/// The rate limit's window, in seconds: the longest Microsoft allows.
pub const LIMIT_SECONDS: u32 = 300;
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

pub(super) const NOT_CHOSEN: &str = "Not chosen in Lab options.";

/// A short fingerprint of the server (its source and image): a new server
/// is written to a lab built earlier, and checked again.
pub fn server_version() -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in SERVER_SOURCE.bytes().chain(IMAGE.bytes()) {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")[..8].to_owned()
}

/// The weather server's monthly cost: one copy of 0.25 vCPU and 0.5 GiB
/// always on, at Azure's idle rate (US list prices).
pub const MONTHLY_USD: u32 = 6;

/// The container setting that names the server version it runs.
const VERSION_SETTING: &str = "SERVER_VERSION";

/// Whether a Container App runs this version's server, always on (a server
/// written before 1.0.25 has no version setting and scales to zero).
pub fn runs_current_server(app: &Value) -> bool {
    let container = app.pointer("/properties/template/containers/0").cloned().unwrap_or_default();
    let version = container
        .get("env")
        .and_then(Value::as_array)
        .and_then(|env| env.iter().find(|e| text(e, "/name") == VERSION_SETTING))
        .map(|e| text(e, "/value"))
        .unwrap_or_default();
    let always_on = app.pointer("/properties/template/scale/minReplicas").and_then(Value::as_u64) == Some(1);
    text(&container, "/image") == IMAGE && version == server_version() && always_on
}

/// The rate limit a tool server holds, in either of the gateway's spellings.
fn held_limit(tool_server: &Value) -> Option<u64> {
    let policies = tool_server.pointer("/properties/policies")?.as_array()?;
    let limit = policies.iter().find(|p| text(p, "/type") == "requestRateLimit")?;
    limit.get("count").or_else(|| limit.get("callsPerPeriod")).and_then(Value::as_u64)
}

pub fn environment_name(lab_id: &str) -> String {
    super::naming::named(lab_id, format!("cae-me7lab-{lab_id}"))
}

pub fn app_name(lab_id: &str) -> String {
    super::naming::named(lab_id, format!("me7lab-{lab_id}-weather"))
}

/// The AI gateway: its name is unique in all of Azure, and Azure allows it
/// 24 characters at most. A dated lab's name says its date and time in the
/// short form (`aigw-me7-1226-0930`) and ends with the start of its tenant's
/// id (`global_tail`).
pub fn gateway_name(lab_id: &str, tenant_id: &str) -> String {
    if super::dated(lab_id) {
        let me7 = if super::is_me7(lab_id) { "me7" } else { "e7" };
        return format!("aigw-{me7}-{}{}", super::short_id(lab_id), super::global_tail(lab_id, tenant_id));
    }
    format!("aigw-e7lab-{lab_id}")
}

pub fn connection_name(lab_id: &str) -> String {
    super::naming::named(lab_id, format!("me7lab-{lab_id}-weather-mcp"))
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
    format!("{}/providers/Microsoft.ApiManagement/aigateways/{}", ctx.lab.rg_url(), gateway_name(&ctx.lab.lab_id, &ctx.lab.tenant_id))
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
        account_name(&ctx.lab.lab_id, &ctx.lab.tenant_id),
        project_name(&ctx.lab.lab_id),
        connection_name(&ctx.lab.lab_id)
    )
}

/// The lab's agent, under the lab's current name for it.
fn agent_base(ctx: &StepCtx<'_>) -> Result<String, String> {
    Ok(format!(
        "https://{}.services.ai.azure.com/api/projects/{}/agents/{}",
        account_name(&ctx.lab.lab_id, &ctx.lab.tenant_id),
        project_name(&ctx.lab.lab_id),
        ctx.agent_name()?
    ))
}

fn role_url(ctx: &StepCtx<'_>, principal: &str) -> String {
    format!(
        "{}/providers/Microsoft.Authorization/roleAssignments/{}?api-version=2022-04-01",
        tool_server_scope(ctx),
        super::steps::role_assignment_name(&ctx.lab.lab_id, principal, TOOLS_USER)
    )
}

pub(super) fn text(value: &Value, pointer: &str) -> String {
    value.pointer(pointer).and_then(Value::as_str).unwrap_or_default().to_owned()
}

pub(super) fn state(value: &Value) -> String {
    text(value, "/properties/provisioningState")
}

fn chosen(ctx: &StepCtx<'_>) -> bool {
    ctx.lab.options.mcp_gateway
}

/// The header that carries the key.
fn key_header(lab_id: &str) -> String {
    super::naming::named(lab_id, "x-me7lab-key")
}

/// A random key the gateway sends to the weather server. It never leaves Azure:
/// the app reads it back from the Container App's secrets when it needs it.
fn new_key() -> String {
    format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple())
}

pub fn environment_body(lab_id: &str, region: &str) -> Value {
    json!({
        "location": region,
        "tags": { (super::naming::tag(lab_id)): lab_id },
        "properties": { "workloadProfiles": [{ "name": "Consumption", "workloadProfileType": "Consumption" }] }
    })
}

pub fn app_body(lab_id: &str, region: &str, environment_id: &str, key: &str) -> Value {
    json!({
        "location": region,
        "tags": { (super::naming::tag(lab_id)): lab_id },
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
                    "command": ["python3", "-c", super::naming::named(lab_id, SERVER_SOURCE)],
                    "env": [{ "name": "MCP_KEY", "secretRef": "mcp-key" }, { "name": "PORT", "value": "8080" }, { "name": VERSION_SETTING, "value": server_version() }],
                    "resources": { "cpu": 0.25, "memory": "0.5Gi" }
                }],
                "scale": { "minReplicas": 1, "maxReplicas": 1 }
            }
        }
    })
}

pub fn gateway_body(lab_id: &str, region: &str) -> Value {
    json!({
        "type": "Microsoft.ApiManagement/aigateways",
        "location": region,
        "tags": { (super::naming::tag(lab_id)): lab_id },
        "properties": { "publicNetworkAccess": "Enabled" }
    })
}

/// The tool server. `legacy_limit` writes the rate limit in the older
/// callsPerPeriod/periodSeconds form, for a gateway that refuses count/period.
/// The window is an ISO 8601 duration (`PT300S`); "hour" and "day" are refused.
pub fn tool_server_body(lab_id: &str, server_url: &str, key: &str, legacy_limit: bool) -> Value {
    let limit = if legacy_limit {
        json!({ "type": "requestRateLimit", "scope": "resource", "callsPerPeriod": CALL_LIMIT, "periodSeconds": LIMIT_SECONDS, "counterKey": [] })
    } else {
        json!({ "type": "requestRateLimit", "count": CALL_LIMIT, "period": format!("PT{LIMIT_SECONDS}S"), "counterKey": [] })
    };
    json!({
        "properties": {
            "toolServerType": "mcp",
            "displayName": super::naming::named(lab_id, format!("ME7 Lab {lab_id} weather")),
            "description": super::naming::named(lab_id, format!("Current weather from Open-Meteo. ME7 Lab {lab_id}, managed by Microsoft ME7 Lab Hydrator.")),
            "allowList": [GATEWAY_TOOL],
            "endpoints": [{
                "kind": "mcp",
                "namespace": NAMESPACE,
                "mode": "failClosed",
                "mcp": { "endpoint": { "url": server_url }, "transport": "streamableHttp" },
                "authentication": { "headers": [{ "name": key_header(lab_id), "value": key }] }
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
        "description": super::naming::named(lab_id, format!("ME7 Lab {lab_id} sample IT helpdesk agent, with the lab's weather MCP server through Azure AI Gateway. Managed by Microsoft ME7 Lab Hydrator.")),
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

/// Whether an agent (or one of its versions) already has the weather tool
/// at this endpoint, set to run without asking as the lab sets it. A tool
/// someone switched to ask for approval counts as not there, so the step
/// writes it again (Agent chat says to choose Continue hydrating).
pub fn agent_has_tool(agent: &Value, mcp_endpoint: &str) -> bool {
    let asks = |tool: &Value| text(tool, "/require_approval") == "always" || tool.pointer("/require_approval/always").is_some();
    ["/versions/latest/definition/tools", "/definition/tools"].iter().any(|pointer| {
        agent.pointer(pointer).and_then(Value::as_array).is_some_and(|tools| {
            tools.iter().any(|t| text(t, "/type") == "mcp" && text(t, "/server_url").eq_ignore_ascii_case(mcp_endpoint) && !asks(t))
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
/// Azure is deleting it, or will shortly: Container Apps marks an
/// environment ScheduledForDelete before Deleting.
pub(super) fn deleting(resource: &Value) -> bool {
    matches!(state(resource).as_str(), "Deleting" | "ScheduledForDelete")
}

pub(super) async fn wait_ready(ctx: &StepCtx<'_>, url: &str, what: &str, minutes: u64) -> Result<Value, String> {
    let polls = minutes * 6;
    for attempt in 0..polls {
        let current = match ctx.api.get_opt(url).await? {
            Some(current) => current,
            // Gone while waiting: Azure was deleting it (Container Apps first
            // marks an environment ScheduledForDelete).
            None => return Err(format!("{what} was deleted by Azure while the app waited for it. Choose Continue hydrating in a few minutes: the app then makes it again.")),
        };
        match state(&current).as_str() {
            "Succeeded" | "Active" => return Ok(current),
            "Deleting" | "ScheduledForDelete" => {
                return Err(format!("{what} is being deleted. Choose Continue hydrating in a few minutes: the app then makes it again."));
            }
            "Failed" | "Canceled" => {
                // Only a reason Azure gave is known not to clear by itself.
                return Err(match failure_reason(ctx, url, &current).await {
                    Some(reason) => format!(
                        "{what} ended as {}: {reason}. Choose Continue hydrating to create it again; if the same reason comes back, it will not clear by itself.",
                        state(&current)
                    ),
                    None => format!("{what} ended as {} and Azure gave no reason. Choose Continue hydrating to create it again.", state(&current)),
                });
            }
            other => {
                if attempt % 6 == 5 {
                    ctx.note(format!("{what} is still being created ({other})."));
                }
                super::stop::pause(&ctx.lab.lab_id, super::POLL).await?;
            }
        }
    }
    Err(format!("{what} is still being created. Choose Continue hydrating in a few minutes."))
}

/// Why Azure could not build a resource, where it says: a container app's
/// latest revision (image pull, crash on start), or the resource's own error.
async fn failure_reason(ctx: &StepCtx<'_>, url: &str, current: &Value) -> Option<String> {
    let mut parts = Vec::new();
    for key in ["/properties/provisioningError", "/properties/error/message", "/properties/statusMessage"] {
        if let Some(text) = current.pointer(key).and_then(Value::as_str).filter(|t| !t.trim().is_empty()) {
            parts.push(text.trim().to_owned());
        }
    }
    let revision = text(current, "/properties/latestRevisionName");
    if url.contains("/containerApps/") && !revision.is_empty() {
        let (path, query) = url.split_once('?').unwrap_or((url, ""));
        if let Ok(Some(rev)) = ctx.api.get_opt(&format!("{path}/revisions/{revision}?{query}")).await {
            for key in ["/properties/provisioningError", "/properties/runningStateDetails"] {
                if let Some(text) = rev.pointer(key).and_then(Value::as_str).filter(|t| !t.trim().is_empty()) {
                    parts.push(text.trim().to_owned());
                }
            }
        }
    }
    parts.dedup();
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// The plan line for a resource that exists but is not built.
pub(super) fn finish_or_again(what: &str, resource: &Value) -> String {
    match state(resource).as_str() {
        failed @ ("Failed" | "Canceled") => format!("Create {what} again (the last try ended as {failed})"),
        other => format!("Wait for Azure to finish {what} (now {other})"),
    }
}

/// Whether an ARM resource must be written: it is missing, or its last
/// create ended as Failed or Canceled (writing it again retries).
pub(super) fn needs_put(existing: Option<&Value>) -> bool {
    match existing {
        None => true,
        Some(v) => matches!(state(v).as_str(), "Failed" | "Canceled"),
    }
}

fn same_url(a: &str, b: &str) -> bool {
    a.trim_end_matches('/').eq_ignore_ascii_case(b.trim_end_matches('/'))
}

/// Inspection while the option is off: nothing to do, but say so when an
/// earlier run built this part and it is still there.
pub(super) fn not_chosen(ctx: &StepCtx<'_>, url: &str, what: &str) -> Result<Inspection, String> {
    Ok(Inspection::Done {
        evidence: if ctx.recorded(url)? {
            // Written out in full (not after NOT_CHOSEN) so the window finds it to translate.
            format!("Not chosen in Lab options. {what} from an earlier run is still in the lab: Dehydrate removes it, or choose the option again to use it.")
        } else {
            NOT_CHOSEN.into()
        },
    })
}

async fn read_key(ctx: &StepCtx<'_>) -> Result<String, String> {
    held_key(ctx).await?.ok_or_else(|| format!("The weather server {} has no key. Choose Continue hydrating: the app sets a new one.", app_name(&ctx.lab.lab_id)))
}

/// The server's key, or None when it has none.
async fn held_key(ctx: &StepCtx<'_>) -> Result<Option<String>, String> {
    let secrets = ctx.api.call(Method::Post, &format!("{}/listSecrets?{APP_API}", app_base(ctx)), None).await?;
    Ok(secrets
        .get("value")
        .and_then(Value::as_array)
        .and_then(|list| list.iter().find(|s| text(s, "/name") == "mcp-key"))
        .map(|s| text(s, "/value"))
        .filter(|k| !k.is_empty())
        .inspect(|k| crate::activitylog::hide(k)))
}

/// Where the lab keeps a fingerprint of the key it gave the gateway, to notice
/// when the server's key changed. The key itself is never stored.
const KEY_PRINT: &str = "mcpGatewayKeyPrint";

fn fingerprint(key: &str) -> String {
    uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, key.as_bytes()).simple().to_string()[..12].to_owned()
}

/// The weather server's MCP address, read from its Container App (so it is
/// known on any computer), or None while it has none.
async fn server_address(ctx: &StepCtx<'_>) -> Result<Option<String>, String> {
    Ok(ctx
        .api
        .get_opt(&app_url(ctx))
        .await?
        .map(|app| text(&app, "/properties/configuration/ingress/fqdn"))
        .filter(|fqdn| !fqdn.is_empty())
        .map(|fqdn| format!("https://{fqdn}/mcp")))
}

/// The address the gateway's tool server sends calls to.
fn held_url(tool_server: &Value) -> String {
    text(tool_server, "/properties/endpoints/0/mcp/endpoint/url")
}

/// The gateway's MCP address for the weather tool, read from the gateway and
/// its tool server, or None while either is missing.
async fn gateway_endpoint(ctx: &StepCtx<'_>) -> Result<Option<String>, String> {
    let Some(gateway) = ctx.api.get_opt(&gateway_url(ctx)).await? else { return Ok(None) };
    let Some(tool_server) = ctx.api.get_opt(&tool_server_url(ctx)).await? else { return Ok(None) };
    Ok(mcp_endpoint(&gateway, &tool_server))
}

/// The subscription's other AI gateways. Microsoft counts the free monthly
/// requests across all of them, so the lab says when there are others.
async fn other_gateways(ctx: &StepCtx<'_>) -> Vec<String> {
    let url = format!("{}/subscriptions/{}/providers/Microsoft.ApiManagement/aigateways?{GATEWAY_API}", crate::api::ARM, ctx.lab.subscription_id);
    let own = gateway_name(&ctx.lab.lab_id, &ctx.lab.tenant_id);
    match ctx.api.get_opt(&url).await {
        Ok(Some(list)) => list
            .get("value")
            .and_then(Value::as_array)
            .map(|all| all.iter().map(|g| text(g, "/name")).filter(|n| !n.is_empty() && !n.eq_ignore_ascii_case(&own)).collect())
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn shared_allowance(others: &[String]) -> Option<String> {
    (!others.is_empty()).then(|| {
        format!(
            "This subscription already has {} other AI gateway(s) ({}). Microsoft counts the 10,000 free requests a month across all of them, so their requests count too.",
            others.len(),
            others.join(", ")
        )
    })
}

/// Asks the weather server for its tools, the way the gateway will.
#[cfg(not(test))]
async fn probe(lab_id: &str, url: &str, key: &str) -> Result<(), String> {
    // No redirects: the key goes to the server's own address only.
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(60))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| e.to_string())?;
    let reply = client
        .post(url)
        .header(key_header(lab_id), key)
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
async fn probe(_lab_id: &str, _url: &str, _key: &str) -> Result<(), String> {
    Ok(())
}

// ------------------------------------------------------------ server

pub struct McpServer;

#[async_trait]
impl Step for McpServer {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "mcp-server", stage: "AI agents", title: "Run the lab's weather MCP server",
            why: "A small MCP server with one tool, current weather from Open-Meteo, gives the lab a real tool to govern: Azure AI Gateway publishes it, the lab agent calls it, and Agent 365 lists it. It runs in an Azure Container App with one copy always on, about US$6 a month: a server that has to start first answers too late for Microsoft 365 Copilot and Teams.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/azure/container-apps/overview",
            portal_url: None,
            depends_on: &["resource-group"], est_monthly_usd: MONTHLY_USD,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if !chosen(ctx) {
            return not_chosen(ctx, &app_url(ctx), "The weather MCP server");
        }
        let name = app_name(&ctx.lab.lab_id);
        Ok(match ctx.get_opt_registered(&app_url(ctx)).await? {
            Some(app) if state(&app) == "Succeeded" && !runs_current_server(&app) => Inspection::Needed {
                changes: vec![format!("Update weather MCP server {name} to this version's server, always on so the agent answers at once (about US${MONTHLY_USD} a month; same address and key, so the gateway keeps working)")],
            },
            Some(app) if state(&app) == "Succeeded" && !text(&app, "/properties/configuration/ingress/fqdn").is_empty() => Inspection::Done {
                evidence: format!("Weather MCP server {name} runs at https://{}/mcp.", text(&app, "/properties/configuration/ingress/fqdn")),
            },
            Some(app) => Inspection::Needed { changes: vec![finish_or_again(&format!("weather MCP server {name}"), &app)] },
            None => Inspection::Needed {
                changes: vec![
                    format!("Create Container Apps environment {} in {}", environment_name(&ctx.lab.lab_id), ctx.lab.options.region),
                    format!("Run weather MCP server {name} there (always on, about US${MONTHLY_USD} a month)"),
                ],
            },
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let id = ctx.lab.lab_id.clone();
        let region = ctx.lab.options.region.clone();
        register_provider(ctx, "Microsoft.App").await?;

        let env_url = environment_url(ctx);
        let env = match ctx.api.get_opt(&env_url).await? {
            Some(env) if state(&env) == "Succeeded" => env,
            existing => {
                if needs_put(existing.as_ref()) {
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
                }
                wait_ready(ctx, &env_url, "The Container Apps environment", 20).await?
            }
        };
        let env_id = text(&env, "/id");

        let url = app_url(ctx);
        let app = match ctx.api.get_opt(&url).await? {
            Some(app) if state(&app) == "Succeeded" && runs_current_server(&app) => app,
            existing => {
                // Missing, failed, or running an earlier version's server: write it.
                let outdated = existing.as_ref().is_some_and(|a| state(a) == "Succeeded");
                if outdated {
                    ctx.note(format!("Updating weather MCP server {} to this version's server…", app_name(&id)));
                }
                if needs_put(existing.as_ref()) || outdated {
                    let entry = if existing.is_none() && !ctx.recorded(&url)? {
                        Some(ctx.record_first(&Change::Created { label: format!("Weather MCP server {}", app_name(&id)), delete_url: url.clone(), purge_url: None })?)
                    } else {
                        None
                    };
                    // A server written again keeps its key, so the gateway's copy stays valid.
                    let held = match existing {
                        Some(_) if outdated => held_key(ctx).await?,
                        // One that failed may never have had a key.
                        Some(_) => held_key(ctx).await.unwrap_or_default(),
                        None => None,
                    };
                    if held.is_none() {
                        // No longer what the gateway holds, if there is one:
                        // its step gives it the new one.
                        ctx.set_output(KEY_PRINT, "")?;
                    }
                    let key = held.unwrap_or_else(new_key);
                    // Never in a log line, even when Microsoft quotes the request back.
                    crate::activitylog::hide(&key);
                    if let Err(e) = ctx.api.call(Method::Put, &url, Some(app_body(&id, &region, &env_id, &key))).await {
                        if let Some(entry) = entry {
                            ctx.abandon(entry, &e)?;
                        }
                        return Err(e.to_string());
                    }
                }
                wait_ready(ctx, &url, "The weather MCP server", 15).await?
            }
        };
        let fqdn = text(&app, "/properties/configuration/ingress/fqdn");
        if fqdn.is_empty() {
            return Err("The weather MCP server has no public address yet. Choose Continue hydrating in a minute.".into());
        }
        let server = format!("https://{fqdn}/mcp");
        ctx.set_output("mcpServerUrl", &server)?;

        // A new or updated server can take a minute to answer.
        let key = read_key(ctx).await?;
        let mut last = String::new();
        for _ in 0..12 {
            match probe(&ctx.lab.lab_id, &server, &key).await {
                Ok(()) => return Ok(format!("Weather MCP server {} answers at {server} with its {TOOL} tool.", app_name(&id))),
                Err(why) => {
                    last = why;
                    ctx.note("Waiting for the weather MCP server to start (it starts on the first request)…");
                    super::stop::pause(&id, super::POLL).await?;
                }
            }
        }
        Err(format!("The weather MCP server at {server} did not answer: {last}. Choose Continue hydrating in a few minutes."))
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
            why: "Azure AI Gateway puts the MCP server behind one governed address: only its weather tool is allowed, callers sign in with Microsoft Entra ID, calls are limited to 60 every 5 minutes, and Agent 365 can discover and block it. Microsoft's pricing gives 10,000 free requests a month per subscription, counted across all its AI gateways, and from 1 January 2027 a gateway that passes 10,000 requests in a month costs US$500 that month. The limit slows a runaway caller but does not cap the month, so remove the gateway with Dehydrate or Save cost when you are not using it. The app tells you when the subscription has other gateways.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/azure/ai-gateway/",
            portal_url: Some(GATEWAY_PORTAL),
            depends_on: &["mcp-server", "lab-group"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if !chosen(ctx) {
            return not_chosen(ctx, &gateway_url(ctx), "The Azure AI Gateway");
        }
        let region = gateway_region(&ctx.lab.options.region);
        let gateway = match ctx.get_opt_registered(&gateway_url(ctx)).await? {
            Some(g) if matches!(state(&g).as_str(), "Succeeded" | "Active") => g,
            Some(g) => return Ok(Inspection::Needed { changes: vec![finish_or_again(&format!("gateway {}", gateway_name(&ctx.lab.lab_id, &ctx.lab.tenant_id)), &g)] }),
            None => {
                let mut changes = vec![
                    format!("Create Azure AI Gateway {} in {region} (free up to 10,000 requests a month per subscription)", gateway_name(&ctx.lab.lab_id, &ctx.lab.tenant_id)),
                    format!("Register the weather server as tool server '{TOOL_SERVER}': only {GATEWAY_TOOL}, at most {CALL_LIMIT} calls every {} minutes", LIMIT_SECONDS / 60),
                    format!("AI Gateway Tools User on it for {} and you", ctx.lab.group_name()),
                ];
                changes.extend(shared_allowance(&other_gateways(ctx).await));
                return Ok(Inspection::Needed { changes });
            }
        };
        let Some(tool_server) = ctx.api.get_opt(&tool_server_url(ctx)).await? else {
            return Ok(Inspection::Needed { changes: vec![format!("Register the weather server as tool server '{TOOL_SERVER}' ({GATEWAY_TOOL} only, {CALL_LIMIT} calls every {} minutes)", LIMIT_SECONDS / 60)] });
        };
        let mut needed = Vec::new();
        if matches!(state(&tool_server).as_str(), "Failed" | "Canceled") {
            needed.push(format!("Register tool server '{TOOL_SERVER}' again (now {})", state(&tool_server)));
        }
        if let Some(held) = held_limit(&tool_server).filter(|&n| n != u64::from(CALL_LIMIT)) {
            needed.push(format!(
                "Allow {CALL_LIMIT} calls every {} minutes on tool server '{TOOL_SERVER}' (now {held}; one question to the agent takes about six)",
                LIMIT_SECONDS / 60
            ));
        }
        let held = held_url(&tool_server);
        if let Some(server) = server_address(ctx).await? {
            if !held.is_empty() && !same_url(&held, &server) {
                needed.push(format!("Point tool server '{TOOL_SERVER}' at the weather server's current address {server}"));
            }
            if let Some(print) = ctx.output(KEY_PRINT)? {
                if print != fingerprint(&read_key(ctx).await?) {
                    needed.push(format!("Give tool server '{TOOL_SERVER}' the weather server's current key"));
                }
            }
        }
        for (id, _, label) in Self::callers(ctx).await? {
            if ctx.api.get_opt(&role_url(ctx, &id)).await?.is_none() {
                needed.push(format!("AI Gateway Tools User on '{TOOL_SERVER}' → {label}"));
            }
        }
        if !needed.is_empty() {
            return Ok(Inspection::Needed { changes: needed });
        }
        let endpoint = mcp_endpoint(&gateway, &tool_server).unwrap_or_default();
        Ok(Inspection::Done { evidence: format!("Azure AI Gateway {} publishes the weather tool at {endpoint}.", gateway_name(&ctx.lab.lab_id, &ctx.lab.tenant_id)) })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let id = ctx.lab.lab_id.clone();
        register_provider(ctx, "Microsoft.ApiManagement").await?;

        let url = gateway_url(ctx);
        let region = gateway_region(&ctx.lab.options.region);
        let gateway = match ctx.api.get_opt(&url).await? {
            Some(g) if matches!(state(&g).as_str(), "Succeeded" | "Active") => g,
            existing => {
                if needs_put(existing.as_ref()) {
                    if existing.is_none() {
                        if let Some(shared) = shared_allowance(&other_gateways(ctx).await) {
                            ctx.note(shared);
                        }
                    }
                    let entry = if existing.is_none() && !ctx.recorded(&url)? {
                        Some(ctx.record_first(&Change::Created { label: format!("Azure AI Gateway {}", gateway_name(&id, &ctx.lab.tenant_id)), delete_url: url.clone(), purge_url: None })?)
                    } else {
                        None
                    };
                    if let Err(e) = ctx.api.call(Method::Put, &url, Some(gateway_body(&id, region))).await {
                        if let Some(entry) = entry {
                            ctx.abandon(entry, &e)?;
                        }
                        return Err(e.to_string());
                    }
                }
                ctx.note(format!("Creating Azure AI Gateway {} in {region}; this usually takes a few minutes.", gateway_name(&id, &ctx.lab.tenant_id)));
                wait_ready(ctx, &url, "The AI Gateway", 30).await?
            }
        };

        // The tool server is written when it is missing, failed, or holds an
        // old address, key or limit; otherwise it is left as it is.
        let server = server_address(ctx)
            .await?
            .ok_or_else(|| format!("Weather MCP server {} has no address yet. Choose Continue hydrating: its step runs first.", app_name(&id)))?;
        let key = read_key(ctx).await?;
        let print = fingerprint(&key);
        let server_url = tool_server_url(ctx);
        let existing = ctx.api.get_opt(&server_url).await?;
        // A computer without a record of the key cannot tell which one the
        // gateway holds: it gives it the server's.
        let same_key = ctx.output(KEY_PRINT)?.is_some_and(|p| p == print);
        let current = existing.as_ref().is_some_and(|t| {
            !matches!(state(t).as_str(), "Failed" | "Canceled")
                && (held_url(t).is_empty() || same_url(&held_url(t), &server))
                && held_limit(t).is_none_or(|n| n == u64::from(CALL_LIMIT))
        }) && same_key;
        let tool_server = match existing {
            Some(t) if current => t,
            existing => {
                let entry = if existing.is_none() && !ctx.recorded(&server_url)? {
                    Some(ctx.record_first(&Change::Created { label: format!("AI Gateway tool server '{TOOL_SERVER}'"), delete_url: server_url.clone(), purge_url: None })?)
                } else {
                    None
                };
                let written = match ctx.api.call(Method::Put, &server_url, Some(tool_server_body(&id, &server, &key, false))).await {
                    Ok(v) => Ok(v),
                    // An older gateway API spells the rate limit differently.
                    Err(ApiError::Failed(first)) if first.contains(" 400") => ctx
                        .api
                        .call(Method::Put, &server_url, Some(tool_server_body(&id, &server, &key, true)))
                        .await
                        .map_err(|e| (e, Some(first))),
                    Err(e) => Err((e, None)),
                };
                let written = match written {
                    Ok(v) => v,
                    Err((e, first)) => {
                        if let Some(entry) = entry {
                            ctx.abandon(entry, &e)?;
                        }
                        let message = match first {
                            Some(first) => format!("{first} (the older rate-limit form was refused too: {e})"),
                            None => e.to_string(),
                        };
                        // Never let an error that quotes the request carry the key into the log.
                        return Err(message.replace(&key, "(the server key)"));
                    }
                };
                if state(&written).is_empty() || matches!(state(&written).as_str(), "Succeeded" | "Active") {
                    ctx.api.get_opt(&server_url).await?.unwrap_or(written)
                } else {
                    wait_ready(ctx, &server_url, "The AI Gateway tool server", 10).await?
                }
            }
        };
        ctx.set_output(KEY_PRINT, &print)?;
        let endpoint = mcp_endpoint(&gateway, &tool_server).ok_or("The AI Gateway did not return its address. Choose Continue hydrating in a few minutes.")?;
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
        Ok(format!("Azure AI Gateway {} publishes {GATEWAY_TOOL} at {endpoint} ({CALL_LIMIT} calls every {} minutes; {granted} new caller role(s)).", gateway_name(&id, &ctx.lab.tenant_id), LIMIT_SECONDS / 60))
    }
}

// ------------------------------------------------------------ agent tool

pub struct McpAgentTool;

/// The agent's Entra agent identity, read from the agent itself.
fn agent_identity(agent: &Value) -> Option<String> {
    agent.pointer("/instance_identity/principal_id").and_then(Value::as_str).filter(|id| !id.is_empty()).map(str::to_owned)
}

#[async_trait]
impl Step for McpAgentTool {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "mcp-agent-tool", stage: "AI agents", title: "Give the lab agent the weather tool through the gateway",
            why: "The lab's Foundry agent calls the weather tool through Azure AI Gateway with its own Entra agent identity, not a key. So every call is tied to the agent, limited by the gateway, and visible to Agent 365. At the end the app asks the agent about the weather once, to prove the whole chain works. The model's tokens are the only cost, as before.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/azure/foundry/agents/how-to/tools/governance",
            portal_url: Some("https://ai.azure.com/"),
            depends_on: &["mcp-gateway", "foundry-agent"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if !chosen(ctx) {
            return not_chosen(ctx, &connection_url(ctx), "The lab agent's connection to the gateway");
        }
        let Some(endpoint) = gateway_endpoint(ctx).await? else {
            return Ok(Inspection::Needed { changes: vec!["Connect the lab agent to the gateway's weather tool".into()] });
        };
        let mut needed = Vec::new();
        match ctx.api.get_opt(&connection_url(ctx)).await? {
            None => needed.push(format!("Create Foundry connection {} to the gateway, signed in as the agent", connection_name(&ctx.lab.lab_id))),
            Some(c) if !same_url(&text(&c, "/properties/target"), &endpoint) => {
                needed.push(format!("Point Foundry connection {} at the gateway's address {endpoint}", connection_name(&ctx.lab.lab_id)))
            }
            Some(_) => {}
        }
        let agent_name = ctx.agent_name()?;
        let add_tool = format!("Add the weather tool to agent {agent_name}");
        let mut identity = None;
        match ctx.api.get_opt(&format!("{}?api-version=v1", agent_base(ctx)?)).await {
            Ok(Some(agent)) => {
                identity = agent_identity(&agent);
                match &identity {
                    Some(identity) => {
                        if ctx.api.get_opt(&role_url(ctx, identity)).await?.is_none() {
                            needed.push(format!("AI Gateway Tools User on '{TOOL_SERVER}' → the agent's Entra agent identity"));
                        }
                    }
                    None => needed.push(format!("AI Gateway Tools User on '{TOOL_SERVER}' → the agent's Entra agent identity, once Foundry has made it")),
                }
                if !agent_has_tool(&agent, &endpoint) {
                    needed.push(add_tool);
                }
            }
            // The agent step creates the agent and reports Foundry permission problems itself.
            Ok(None) | Err(ApiError::Permission(_)) => needed.push(add_tool),
            Err(e) => return Err(e.to_string()),
        }
        if needed.is_empty() {
            let checked = ctx.output(CHECK_KEY)?.unwrap_or_default();
            let mark = check_mark(&endpoint, identity.as_deref().unwrap_or_default());
            if checked == format!("passed|{mark}") {
                return Ok(Inspection::Done { evidence: format!("Agent {agent_name} calls {GATEWAY_TOOL} through the gateway with its own identity; the weather check passed.") });
            }
            // A check that could not ask the agent (1.0.30 kept "skipped|…") is asked again: only a passed check counts.
            needed.push(format!("Ask agent {agent_name} about the weather once, to check the agent, the gateway and the weather server work together (a fraction of a cent in model tokens)"));
        }
        Ok(Inspection::Needed { changes: needed })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let id = ctx.lab.lab_id.clone();
        let endpoint = gateway_endpoint(ctx)
            .await?
            .ok_or_else(|| format!("Azure AI Gateway {} is not ready yet. Choose Continue hydrating: its step runs first.", gateway_name(&id, &ctx.lab.tenant_id)))?;
        ctx.set_output("mcpEndpoint", &endpoint)?;

        let connection = connection_url(ctx);
        let existing = ctx.api.get_opt(&connection).await?;
        if existing.as_ref().is_none_or(|c| !same_url(&text(c, "/properties/target"), &endpoint)) {
            let entry = if existing.is_none() && !ctx.recorded(&connection)? {
                Some(ctx.record_first(&Change::Created { label: format!("Foundry connection {}", connection_name(&id)), delete_url: connection.clone(), purge_url: None })?)
            } else {
                None
            };
            if let Err(e) = ctx.api.call(Method::Put, &connection, Some(connection_body(&endpoint))).await {
                if let Some(entry) = entry {
                    ctx.abandon(entry, &e)?;
                }
                return Err(e.to_string());
            }
        }

        let agent_name = ctx.agent_name()?;
        let agent = ctx
            .api
            .get_opt(&format!("{}?api-version=v1", agent_base(ctx)?))
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("Agent {agent_name} is not there yet. Choose Continue hydrating: its step creates it first."))?;
        let identity = agent_identity(&agent).ok_or_else(|| {
            format!("Agent {agent_name} has no Entra agent identity yet. Foundry makes it a few minutes after the agent; choose Continue hydrating then.")
        })?;
        let role = role_url(ctx, &identity);
        if ctx.api.get_opt(&role).await?.is_none() {
            ctx.api
                .call(Method::Put, &role, Some(json!({ "properties": {
                    "roleDefinitionId": format!("/subscriptions/{}/providers/Microsoft.Authorization/roleDefinitions/{TOOLS_USER}", ctx.lab.subscription_id),
                    "principalId": identity, "principalType": "ServicePrincipal"
                }})))
                .await?;
            ctx.record(Change::Created { label: format!("AI Gateway Tools User for agent {agent_name}"), delete_url: role, purge_url: None })?;
        }

        if !agent_has_tool(&agent, &endpoint) {
            add_tool_version(ctx, &endpoint).await?;
        }
        let check = weather_check(ctx, &check_mark(&endpoint, &identity)).await?;
        Ok(format!("Agent {agent_name} calls {GATEWAY_TOOL} through the gateway with its own Entra agent identity. {check}"))
    }
}

/// Adds the weather tool as a new agent version; Dehydrate removes the agent
/// with all its versions. Refused with 409 "The project workspace identity
/// changed during version creation" (seen live, again on every try): the
/// agent was made for an earlier Foundry project of the same name. It is
/// marked, and the next run replaces it.
async fn add_tool_version(ctx: &StepCtx<'_>, endpoint: &str) -> Result<(), String> {
    let lab = &ctx.lab.lab_id;
    match ctx.api.call(Method::Post, &format!("{}/versions?api-version=v1", agent_base(ctx)?), Some(agent_version_body(lab, endpoint))).await {
        Ok(_) => Ok(()),
        Err(e) if e.status() == Some(409) && e.to_string().to_ascii_lowercase().contains("identity changed") => {
            let name = ctx.agent_name()?;
            ctx.set_output(super::foundry::LEFT_BEHIND_KEY, &name)?;
            Err(format!(
                "Foundry refuses changes to agent {name}: it was made for an earlier Foundry project with the same name. Choose Continue hydrating: the app makes the agent again, under a new name if Foundry cannot delete the old one, and publishes it again. {e}"
            ))
        }
        Err(e) => Err(e.to_string()),
    }
}

/// Where the weather check's result is kept: passed|<mark>.
const CHECK_KEY: &str = "mcpWeatherCheck";
/// About six minutes in all: a new role on the gateway takes a few minutes to work.
const CHECK_TRIES: u32 = 7;

/// What the check was run against: a new gateway address, agent identity or
/// server checks again.
fn check_mark(endpoint: &str, identity: &str) -> String {
    format!("{endpoint}|{identity}|{}", server_version())
}

/// Asks the agent about the weather once, through its own endpoint, to prove
/// the agent, the gateway and the weather server work together. A tool that
/// is refused or not called, or a role or model deployment still settling, is
/// asked again for a few minutes; if it still settles, the run asks again at
/// its end (see SETTLING). Anything else fails the step at once. The step is
/// done only once the check has passed.
async fn weather_check(ctx: &StepCtx<'_>, mark: &str) -> Result<String, String> {
    let lab = &ctx.lab.lab_id;
    let name = ctx.agent_name()?;
    let agent = super::agentchat::LabAgent { lab_id: lab, tenant_id: &ctx.lab.tenant_id, name: &name };
    let mut last = String::new();
    // Whether the last answer was one that waiting can fix (see still_settling).
    let mut settling = false;
    for attempt in 1..=CHECK_TRIES {
        ctx.note(format!("Weather check: asking agent {name} about the weather ({attempt} of {CHECK_TRIES})…"));
        match super::agentchat::chat(ctx.api, agent, None, super::agentchat::WEATHER_QUESTION).await {
            Ok(reply) if reply.weather_answered() => {
                ctx.set_output(CHECK_KEY, &format!("passed|{mark}"))?;
                let answer: String = reply.text.chars().take(200).collect();
                return Ok(format!("Weather check passed: asked about the weather in Seattle, the agent called {GATEWAY_TOOL} through the gateway and answered \"{answer}\""));
            }
            Ok(reply) => {
                let said: String = reply.text.chars().take(160).collect();
                last = reply.weather_problem().unwrap_or_else(|| format!("the agent answered without calling the weather tool (\"{said}\")"));
                settling = still_settling(&last);
            }
            Err(e) if e.settling => {
                last = e.message;
                settling = true;
            }
            Err(e) => {
                return Err(format!(
                    "The weather tool is set up, but the weather check could not ask agent {name}: {} Choose Continue hydrating to check again, or ask the agent about the weather on Agent chat.",
                    e.message
                ))
            }
        }
        if attempt < CHECK_TRIES {
            ctx.note(format!("Weather check not passed yet: {last}. {} Asking again in a minute.", check_wait(&last)));
            super::stop::pause(lab, super::POLL * 6).await?;
        }
    }
    // A role or model deployment still settling: the run asks again at its end,
    // and says so itself (and what to choose once it has given up), so these
    // words name no button. Anything else (a weather server that fails, an
    // agent that never calls the tool) fails the step now: waiting longer
    // would not change it.
    Err(if settling {
        format!("{}{} {} {ASK_IT_YOURSELF}", super::SETTLING, not_passed(&last), check_hint(&last))
    } else {
        format!(
            "The weather tool is set up, but the weather check did not pass: {last}. {} Choose Continue hydrating in a few minutes to check again, or ask the agent about the weather on Agent chat.",
            check_hint(&last)
        )
    })
}

/// Said after a check that Microsoft may still settle: the user can try the agent meanwhile.
const ASK_IT_YOURSELF: &str = "You can also ask the agent about the weather yourself on Agent chat.";

fn not_passed(last: &str) -> String {
    format!("The weather tool is set up, but the weather check has not passed yet: {last}.")
}

/// Whether a weather check that did not pass may pass once Microsoft settles
/// what the run made: the gateway refusing the agent (its new role does not
/// work yet) or Foundry not serving the new model deployment yet.
fn still_settling(problem: &str) -> bool {
    if problem.contains(UNREACHED) {
        return false;
    }
    let lower = problem.to_ascii_lowercase();
    problem.contains(MODEL_SETTLING) || ["401", "403", "unauthorized", "forbidden", "permission"].iter().any(|word| lower.contains(word))
}

/// While the check waits: what is most likely still settling.
fn check_wait(problem: &str) -> &'static str {
    if problem.contains(UNREACHED) {
        "The weather server could not reach Open-Meteo; that is often brief."
    } else if problem.contains(MODEL_SETTLING) {
        "Foundry can take a few minutes to serve a new model deployment."
    } else {
        "A new role on the gateway takes a few minutes to work."
    }
}

/// After the last try: what to look at.
fn check_hint(problem: &str) -> &'static str {
    if problem.contains(MODEL_SETTLING) {
        "Foundry still does not serve the lab's model deployment: the Foundry portal shows it under the lab project's Models + endpoints."
    } else if problem.contains(UNREACHED) {
        "The agent and the gateway work, but the weather server could not reach Open-Meteo (api.open-meteo.com); its log in the Azure portal (Container App > Monitoring > Log stream) shows why."
    } else {
        "The agent's AI Gateway Tools User role can take up to 30 minutes to work."
    }
}

// ------------------------------------------------------------ Agent 365

pub struct McpAgent365;

#[async_trait]
impl Step for McpAgent365 {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "mcp-agent365", stage: "AI agents", title: "Let Agent 365 discover the gateway's MCP servers",
            why: "Once Microsoft Azure is connected as a gateway in Agent 365, the weather server appears under Agents > Tools with source AI Gateway, and an admin can block the server or its tool there; the gateway enforces it on every call. Connecting is a one-time consent for the tenant that only a Global Administrator can give, in the Microsoft 365 admin center, and Microsoft offers no API for it. Microsoft marks this connection as preview.",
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
            super::naming::named(&ctx.lab.lab_id, format!("After a few minutes, Agents > Tools > MCP servers lists \"ME7 Lab {} weather\", with source AI Gateway and the lab's gateway as publisher", ctx.lab.lab_id)),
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
    fn the_server_runs_the_python_source_on_a_microsoft_image_with_one_copy_always_on() {
        let body = app_body("abc123", "koreacentral", "/env", "k");
        let container = &body["properties"]["template"]["containers"][0];
        assert_eq!(container["image"], IMAGE);
        assert_eq!(container["command"][0], "python3");
        assert_eq!(container["command"][2], super::super::naming::named("abc123", SERVER_SOURCE));
        assert_eq!(body["properties"]["template"]["scale"]["minReplicas"], 1);
        assert_eq!(body["properties"]["template"]["scale"]["maxReplicas"], 1);
        assert_eq!(body["properties"]["configuration"]["secrets"][0]["value"], "k");
        assert_eq!(container["env"][0]["secretRef"], "mcp-key");
        assert!(SERVER_SOURCE.contains("x-me7lab-key") && SERVER_SOURCE.contains(TOOL));
        // Answers carry the credit the weather check looks for; failures say they could not reach Open-Meteo.
        assert!(SERVER_SOURCE.contains(&format!("\"source\": \"{WEATHER_CREDIT} (CC BY 4.0)\"")));
        assert!(SERVER_SOURCE.contains(&format!("f\"{UNREACHED}: {{error}}\"")));
        // The image trusts only Microsoft's and DigiCert's roots: Open-Meteo's needs the public list.
        assert!(SERVER_SOURCE.contains("context=TLS") && SERVER_SOURCE.contains("\"_vendor\", \"certifi\", \"cacert.pem\""));
        assert!(SERVER_SOURCE.contains("load_verify_locations(cadata=ISRG_ROOT_X1)"));
        // "Seoul Korea" finds Seoul: the search is also tried with the city alone.
        assert!(SERVER_SOURCE.contains("for name in names(city):"));
    }

    #[test]
    fn a_lab_built_earlier_gets_this_versions_server() {
        assert!(runs_current_server(&app_body("abc123", "eastus2", "/env", "k")));
        // What 1.0.24 wrote: the same image and settings, without the version, scaling to zero.
        let mut earlier = app_body("abc123", "eastus2", "/env", "k");
        earlier["properties"]["template"]["containers"][0]["env"].as_array_mut().unwrap().truncate(2);
        assert!(!runs_current_server(&earlier));
        let mut asleep = app_body("abc123", "eastus2", "/env", "k");
        asleep["properties"]["template"]["scale"]["minReplicas"] = json!(0);
        assert!(!runs_current_server(&asleep), "a server that sleeps answers Copilot too late");
        assert!(!runs_current_server(&json!({})));
        assert_eq!(server_version().len(), 8);
        assert!(check_mark("https://gw/mcp", "id").ends_with(&format!("|{}", server_version())), "a new server runs the weather check again");
    }

    #[test]
    fn the_tool_server_allows_one_tool_keeps_the_key_in_a_header_and_limits_calls_per_five_minutes() {
        let body = tool_server_body("abc123", "https://srv/mcp", "k", false);
        let p = &body["properties"];
        assert_eq!(p["toolServerType"], "mcp");
        assert_eq!(p["allowList"], json!([GATEWAY_TOOL]));
        assert_eq!(GATEWAY_TOOL, format!("{NAMESPACE}_{TOOL}"));
        assert_eq!(p["endpoints"][0]["mcp"]["endpoint"]["url"], "https://srv/mcp");
        assert_eq!(p["endpoints"][0]["mcp"]["transport"], "streamableHttp");
        assert_eq!(p["endpoints"][0]["authentication"]["headers"][0], json!({ "name": "x-e7lab-key", "value": "k" }));
        assert_eq!(p["policies"][0], json!({ "type": "requestRateLimit", "count": 60, "period": "PT300S", "counterKey": [] }));
        let legacy = tool_server_body("abc123", "https://srv/mcp", "k", true);
        assert_eq!(legacy["properties"]["policies"][0]["periodSeconds"], 300);
        assert_eq!(legacy["properties"]["policies"][0]["callsPerPeriod"], 60);
        assert_eq!(held_limit(&body), Some(60));
        assert_eq!(held_limit(&legacy), Some(60));
        assert_eq!(held_limit(&json!({})), None);
        // Microsoft takes windows of 1 to 300 seconds only: "hour" and "day" are refused.
        const { assert!(LIMIT_SECONDS >= 1 && LIMIT_SECONDS <= 300) };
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
        assert!(!agent_has_tool(&json!({ "versions": { "latest": version.clone() } }), "https://other/mcp"));
        // Switched to ask for approval in the portal: written again, as Agent chat promises.
        for approval in [json!("always"), json!({ "always": { "tool_names": ["get_weather"] } })] {
            let mut asks = version.clone();
            asks["definition"]["tools"][0]["require_approval"] = approval;
            assert!(!agent_has_tool(&json!({ "versions": { "latest": asks } }), "https://gw/mcp"));
        }
        // A reply that leaves the setting out is taken as the lab's own.
        let mut silent = version;
        silent["definition"]["tools"][0].as_object_mut().unwrap().remove("require_approval");
        assert!(agent_has_tool(&json!({ "versions": { "latest": silent } }), "https://gw/mcp"));
    }
}
