//! Perception's own MCP server, which starts a playbook the way the Defender
//! portal does. Microsoft Graph can make a Run web pen test session too, but
//! has no way to say it is started by hand, and that session never runs.
//!
//! The app calls two of its tools: `list_playbooks` (what a playbook takes)
//! and `start_session`. It signs in as you, with Perception.Operate.All.

use super::exposure;
use super::mcp::text;
use crate::api::{Api, ApiError, Method, MCP_VERSION, PERCEPTION_MCP};
use serde_json::{json, Value};

/// The checks Run web pen test offers; a playbook definition that lists its
/// own values wins.
const ALL_TESTS: [&str; 9] = ["injection", "client-side", "access-control", "auth-session", "server-side", "cloud", "logic-timing", "crypto-encoding", "protocol"];

async fn request(api: &dyn Api, id: u32, method: &str, params: Value) -> Result<Value, ApiError> {
    let answer = api.call(Method::Post, PERCEPTION_MCP, Some(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))).await?;
    if let Some(error) = answer.get("error") {
        return Err(ApiError::Failed(format!("Perception answered: {}", crate::api::clip(&text(error, "/message"), 400))));
    }
    answer.get("result").cloned().ok_or_else(|| ApiError::Failed("Perception's answer held no result.".into()))
}

/// Opens the conversation, as MCP asks before any tool call.
async fn connect(api: &dyn Api) -> Result<(), ApiError> {
    let hello = json!({
        "protocolVersion": MCP_VERSION,
        "capabilities": {},
        "clientInfo": { "name": "e7-lab-hydrator", "version": env!("CARGO_PKG_VERSION") },
    });
    request(api, 1, "initialize", hello).await?;
    api.call(Method::Post, PERCEPTION_MCP, Some(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))).await?;
    Ok(())
}

async fn tool(api: &dyn Api, id: u32, name: &str, arguments: Value) -> Result<Value, ApiError> {
    let result = request(api, id, "tools/call", json!({ "name": name, "arguments": arguments })).await?;
    let said = text(&result, "/content/0/text");
    if result.get("isError").and_then(Value::as_bool) == Some(true) {
        return Err(ApiError::Failed(format!("Perception answered: {}", crate::api::clip(&said, 400))));
    }
    match result.get("structuredContent").filter(|v| v.is_object()) {
        Some(body) => Ok(body.clone()),
        None => serde_json::from_str(&said).map_err(|_| ApiError::Failed("Perception's answer could not be read.".into())),
    }
}

/// What the playbook is given: the host, every kind of test, and approval by
/// you before it tests (it shows its plan first). Built from the playbook's own definition, so an
/// input it does not take is never sent.
pub fn session_inputs(playbook: &Value, host: &str) -> Result<Vec<Value>, String> {
    let empty = Vec::new();
    let mut inputs = Vec::new();
    for input in playbook.pointer("/triggers/0/inputs").and_then(Value::as_array).unwrap_or(&empty) {
        let key = text(input, "/key");
        let allowed: Vec<String> = input.get("allowedValues").and_then(Value::as_array).unwrap_or(&empty).iter().map(|v| text(v, "/value")).filter(|v| !v.is_empty()).collect();
        let values: Vec<String> = match key.as_str() {
            "target" => vec![host.to_owned()],
            "attack-category" if allowed.is_empty() => ALL_TESTS.iter().map(|t| (*t).to_owned()).collect(),
            "attack-category" => allowed,
            "action-approval" => vec!["required".to_owned()],
            _ if input.get("required").and_then(Value::as_bool) == Some(true) => {
                return Err(format!("Perception's playbook now also asks for {}, which the app does not know. Start it in the Defender portal.", text(input, "/displayName")));
            }
            _ => continue,
        };
        let kind = text(input, "/acceptedInputTypes/0");
        let mut one = json!({ "key": key, "type": if kind.is_empty() { key.clone() } else { kind }, "values": values });
        if input.get("displayNameRequired").and_then(Value::as_bool) == Some(true) {
            one["displayName"] = json!(host);
        }
        inputs.push(one);
    }
    if !inputs.iter().any(|i| i["key"] == "target") {
        return Err("Perception's playbook no longer takes a target from the app. Start it in the Defender portal.".into());
    }
    Ok(inputs)
}

/// Starts the playbook on one host and returns Perception's session.
pub async fn start(api: &dyn Api, unique: &str, title: &str, host: &str) -> Result<Value, String> {
    connect(api).await?;
    let playbooks = tool(api, 2, "list_playbooks", json!({})).await?;
    let playbook = playbooks
        .get("value")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|p| text(p, "/uniqueName") == unique)
        .ok_or_else(|| format!("Perception does not offer the playbook {title} in this tenant. Check Perception > Playbooks in the Defender portal."))?;
    let inputs = session_inputs(playbook, host)?;
    let session = tool(api, 3, "start_session", json!({ "playbookId": text(playbook, "/id"), "inputs": inputs, "method": "manual" }))
        .await
        .map_err(|e| if exposure::may_have_started(&e) { exposure::MAYBE_STARTED.to_owned() } else { e.to_string() })?;
    if text(&session, "/id").is_empty() {
        return Err("Perception did not say which session it started. Check Perception > Sessions in the Defender portal before you start it again.".into());
    }
    Ok(session)
}
