//! Perception's own MCP server, which starts a playbook the way the Defender
//! portal does. Microsoft Graph can make a Run web pen test or Protect web app
//! session too, but has no way to say it is started by hand, and the pen test
//! agent of such a session ends within seconds without testing.
//!
//! The app calls four of its tools: `list_playbooks` (what a playbook takes),
//! `list_sessions`, `list_agent_runs` and `start_session`. It signs in as you, with
//! Perception.Operate.All.

use super::exposure;
use super::arm::text;
use crate::api::{Api, ApiError, Method, MCP_VERSION, PERCEPTION_MCP};
use serde_json::{json, Value};

/// The checks of the Web App Pen Test Agent; a playbook definition that lists its
/// own values wins.
const ALL_TESTS: [&str; 9] = ["injection", "client-side", "access-control", "auth-session", "server-side", "cloud", "logic-timing", "crypto-encoding", "protocol"];

/// The most sessions Perception lists in one answer, newest first.
pub const SESSIONS_AT_ONCE: usize = 100;

/// A conversation with Perception's MCP server.
pub struct Perception<'a> {
    api: &'a dyn Api,
    /// The id of the last request.
    asked: u32,
}

impl<'a> Perception<'a> {
    /// Opens the conversation, as MCP asks before any tool call.
    pub async fn connect(api: &'a dyn Api) -> Result<Perception<'a>, ApiError> {
        let mut perception = Perception { api, asked: 0 };
        let hello = json!({
            "protocolVersion": MCP_VERSION,
            "capabilities": {},
            "clientInfo": { "name": "me7-lab-hydrator", "version": env!("CARGO_PKG_VERSION") },
        });
        perception.request("initialize", hello).await?;
        api.call(Method::Post, PERCEPTION_MCP, Some(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))).await?;
        Ok(perception)
    }

    async fn request(&mut self, method: &str, params: Value) -> Result<Value, ApiError> {
        self.asked += 1;
        let answer = self.api.call(Method::Post, PERCEPTION_MCP, Some(json!({ "jsonrpc": "2.0", "id": self.asked, "method": method, "params": params }))).await?;
        if let Some(error) = answer.get("error") {
            return Err(ApiError::failed(format!("Perception answered: {}", crate::api::clip(&plain(&text(error, "/message")), 400))));
        }
        answer.get("result").cloned().ok_or_else(|| ApiError::Failed("Perception's answer held no result.".into()))
    }

    async fn tool(&mut self, name: &str, arguments: Value) -> Result<Value, ApiError> {
        let result = self.request("tools/call", json!({ "name": name, "arguments": arguments })).await?;
        let said = text(&result, "/content/0/text");
        if result.get("isError").and_then(Value::as_bool) == Some(true) {
            return Err(ApiError::failed(format!("Perception answered: {}", crate::api::clip(&plain(&said), 400))));
        }
        match result.get("structuredContent").filter(|v| v.is_object()) {
            Some(body) => Ok(body.clone()),
            None => serde_json::from_str(&said).map_err(|_| ApiError::Failed("Perception's answer could not be read.".into())),
        }
    }

    /// The playbook with this unique name; `title` is what people call it.
    pub async fn playbook(&mut self, unique: &str, title: &str) -> Result<Value, String> {
        let playbooks = self.tool("list_playbooks", json!({})).await?;
        let found = playbooks.get("value").and_then(Value::as_array).ok_or(crate::api::UNREADABLE_LIST)?.iter().find(|p| text(p, "/uniqueName") == unique).cloned();
        found.ok_or_else(|| format!("Perception does not offer the playbook {title} in this tenant. Check Perception > Playbooks in the Defender portal."))
    }

    /// The tenant's newest sessions, up to [`SESSIONS_AT_ONCE`].
    pub async fn sessions(&mut self) -> Result<Vec<Value>, ApiError> {
        let page = self.tool("list_sessions", json!({ "pageSize": SESSIONS_AT_ONCE })).await?;
        page.get("value").and_then(Value::as_array).cloned().ok_or_else(|| ApiError::Failed("Perception's answer held no list of sessions.".into()))
    }

    /// The agents' runs in one session.
    pub async fn agent_runs(&mut self, session: &str) -> Result<Vec<Value>, ApiError> {
        let mut runs: Vec<Value> = Vec::new();
        let mut next = String::new();
        // Read to the end: an agent that is missing would read as one that did not run.
        for _ in 0..50 {
            let mut ask = json!({ "sessionId": session });
            if !next.is_empty() {
                ask["continuationToken"] = next.clone().into();
            }
            let page = self.tool("list_agent_runs", ask).await?;
            let more = page.get("value").and_then(Value::as_array).ok_or_else(|| ApiError::Failed("Perception's answer held no list of agent runs.".into()))?;
            runs.extend(more.iter().cloned());
            let token = text(&page, "/continuationToken");
            if token.is_empty() {
                return Ok(runs);
            }
            // The same token twice would go round for ever.
            if token == next {
                break;
            }
            next = token;
        }
        Err(ApiError::Failed("Perception's list of agent runs could not be read to its end.".into()))
    }

    /// Starts the playbook and returns Perception's session. Billed.
    pub async fn start(&mut self, playbook: &Value, inputs: Vec<Value>) -> Result<Value, String> {
        let session = self
            .tool("start_session", json!({ "playbookId": text(playbook, "/id"), "inputs": inputs, "method": "manual" }))
            .await
            .map_err(|e| if exposure::may_have_started(&e) { exposure::MAYBE_STARTED.to_owned() } else { e.to_string() })?;
        if text(&session, "/id").is_empty() {
            return Err("Perception did not say which session it started. Check Perception > Sessions in the Defender portal before you start it again.".into());
        }
        Ok(session)
    }
}

/// Perception's sentence out of an answer that wraps it in JSON, such as
/// `HTTP request failed with status code BadRequest: {"ErrorMessage":"…"}`.
fn plain(said: &str) -> String {
    let inner = said.find('{').and_then(|at| serde_json::from_str::<Value>(&said[at..]).ok()).unwrap_or_default();
    ["/ErrorMessage", "/error/message", "/message"].iter().map(|at| text(&inner, at)).find(|text| !text.is_empty()).unwrap_or_else(|| said.to_owned())
}

/// Said when a playbook needs an input the app does not know.
pub(super) fn asks_for_more(input: &Value) -> String {
    format!("Perception's playbook now also asks for {}, which the app does not know. Start it in the Defender portal.", text(input, "/displayName"))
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
                return Err(asks_for_more(input));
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
    let mut perception = Perception::connect(api).await?;
    let playbook = perception.playbook(unique, title).await?;
    perception.start(&playbook, session_inputs(&playbook, host)?).await
}
