//! Talking to the lab's sample agent: one message in, the agent's answer and
//! the tools it called out. Lab overview's Try the agent, `cli agent-chat`
//! and the weather check at the end of the weather-tool step all use it.
//!
//! The agent answers on its own endpoint
//! (`{project}/agents/<name>/endpoint/protocols/openai`), as Microsoft's
//! prompt-agent quickstart calls it. A project that does not serve that route
//! is asked through the project's Responses endpoint with an agent reference.

use super::foundry::{account_name, project_name};
use crate::api::{Api, ApiError, Method};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// The longest message the app sends; the agent is a lab sample, not a document reader.
pub const MAX_MESSAGE: usize = 2000;

/// The lab project's address.
pub fn project_endpoint(lab_id: &str, tenant_id: &str) -> String {
    format!("https://{}.services.ai.azure.com/api/projects/{}", account_name(lab_id, tenant_id), project_name(lab_id))
}

/// The lab's sample agent: its lab, and its name there (the usual one
/// unless Hydrate moved the lab to another: `foundry::lab_agent_name`).
#[derive(Clone, Copy, Debug)]
pub struct LabAgent<'a> {
    pub lab_id: &'a str,
    /// The lab's tenant: a dated lab's Foundry address ends with its start.
    pub tenant_id: &'a str,
    pub name: &'a str,
}

impl LabAgent<'_> {
    /// The agent itself, in the lab project.
    fn url(&self) -> String {
        format!("{}/agents/{}?api-version=v1", project_endpoint(self.lab_id, self.tenant_id), self.name)
    }

    /// The agent's own OpenAI-compatible endpoint (conversations and responses).
    pub fn endpoint(&self) -> String {
        format!("{}/agents/{}/endpoint/protocols/openai", project_endpoint(self.lab_id, self.tenant_id), self.name)
    }

    fn conversations_url(&self, route: Route) -> String {
        match route {
            Route::Agent => format!("{}/conversations?api-version=v1", self.endpoint()),
            Route::Project => format!("{}/openai/v1/conversations", project_endpoint(self.lab_id, self.tenant_id)),
        }
    }

    fn responses_url(&self, route: Route) -> String {
        match route {
            Route::Agent => format!("{}/responses?api-version=v1", self.endpoint()),
            Route::Project => format!("{}/openai/v1/responses", project_endpoint(self.lab_id, self.tenant_id)),
        }
    }
}

/// One tool call the agent made while answering.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ToolUse {
    /// The tool server's label in the agent (the lab's is "weather").
    pub server: String,
    pub tool: String,
    pub arguments: String,
    /// What the tool answered, cut to a readable length.
    pub output: String,
    /// Why the call failed; empty when it worked.
    pub error: String,
}

/// The agent's answer to one message.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct AgentReply {
    pub agent: String,
    /// Pass it back with the next message to keep the conversation going.
    pub conversation: String,
    pub text: String,
    pub tools: Vec<ToolUse>,
    /// What went wrong around the answer: a tool list that could not be read,
    /// an approval the agent asked for, an answer cut short.
    pub problems: Vec<String>,
}

impl AgentReply {
    /// The agent called the weather tool and it answered with the weather:
    /// the server ends every weather answer with Open-Meteo's credit, and
    /// nothing else it says (a place it cannot find, Open-Meteo out of reach).
    pub fn weather_answered(&self) -> bool {
        self.tools.iter().any(|t| t.tool.contains(super::mcp::TOOL) && t.error.is_empty() && t.output.contains(super::mcp::WEATHER_CREDIT))
    }

    /// Why the weather tool did not answer, if the agent tried it or could not list it.
    pub fn weather_problem(&self) -> Option<String> {
        let calls = || self.tools.iter().filter(|t| t.tool.contains(super::mcp::TOOL));
        if let Some(failed) = calls().find(|t| !t.error.is_empty()) {
            return Some(format!("the {} call failed: {}", failed.tool, failed.error));
        }
        if let Some(said) = calls().find(|t| !t.output.contains(super::mcp::WEATHER_CREDIT)) {
            return Some(format!("the {} call answered without the weather: {}", said.tool, shorten(&said.output, 300)));
        }
        self.problems.first().cloned()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    /// `{project}/agents/<name>/endpoint/protocols/openai/...?api-version=v1`
    Agent,
    /// `{project}/openai/v1/...` with an agent reference in the body.
    Project,
}

/// The body that asks agent `agent` one thing in a conversation.
pub fn response_body(agent: &str, conversation: &str, message: &str, by_reference: bool) -> Value {
    let mut body = json!({
        "conversation": conversation,
        "input": [{ "role": "user", "content": message }]
    });
    if by_reference {
        body["agent_reference"] = json!({ "name": agent, "type": "agent_reference" });
    }
    body
}

/// A value read as text: a string as is, anything else as JSON.
fn as_text(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Object(o)) => o.get("message").and_then(Value::as_str).map(str::to_owned).unwrap_or_else(|| Value::Object(o.clone()).to_string()),
        Some(other) => other.to_string(),
    }
}

fn shorten(text: &str, limit: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    format!("{}…", text.chars().take(limit).collect::<String>())
}

/// Reads agent `agent`'s answer, its tool calls and anything that went wrong.
pub fn read_reply(agent: &str, conversation: &str, response: &Value) -> AgentReply {
    let mut reply = AgentReply { agent: agent.to_owned(), conversation: conversation.to_owned(), ..Default::default() };
    let mut parts = Vec::new();
    for item in response.get("output").and_then(Value::as_array).into_iter().flatten() {
        let kind = item.get("type").and_then(Value::as_str).unwrap_or_default();
        match kind {
            "message" => {
                for content in item.get("content").and_then(Value::as_array).into_iter().flatten() {
                    if matches!(content.get("type").and_then(Value::as_str), Some("output_text" | "text")) {
                        if let Some(text) = content.get("text").and_then(Value::as_str) {
                            parts.push(text.to_owned());
                        }
                    }
                }
            }
            "mcp_call" => reply.tools.push(ToolUse {
                server: as_text(item.get("server_label")),
                tool: as_text(item.get("name")),
                arguments: shorten(&as_text(item.get("arguments")), 300),
                output: shorten(&as_text(item.get("output")), 1200),
                error: shorten(&as_text(item.get("error")), 500),
            }),
            "mcp_list_tools" => {
                let error = as_text(item.get("error"));
                if !error.is_empty() {
                    reply.problems.push(format!("The agent could not read the tools of '{}': {}", as_text(item.get("server_label")), shorten(&error, 500)));
                }
            }
            "mcp_approval_request" => reply.problems.push(format!(
                "The agent asked for approval to call {}. The lab sets the weather tool to run without asking: choose Continue hydrating to update the agent.",
                as_text(item.get("name"))
            )),
            _ => {}
        }
    }
    reply.text = match response.get("output_text").and_then(Value::as_str).filter(|t| !t.trim().is_empty()) {
        Some(text) => text.trim().to_owned(),
        None => parts.join("\n").trim().to_owned(),
    };
    match response.get("status").and_then(Value::as_str) {
        Some("failed") => reply.problems.push(format!("Foundry could not finish the answer: {}", shorten(&as_text(response.get("error")), 500))),
        Some("incomplete") => reply.problems.push(format!(
            "The answer was cut short ({}).",
            response.pointer("/incomplete_details/reason").and_then(Value::as_str).unwrap_or("no reason given")
        )),
        _ => {}
    }
    if reply.text.is_empty() && reply.problems.is_empty() {
        reply.problems.push("The agent answered with no text.".into());
    }
    reply
}

/// What to tell the person when Foundry refuses or cannot be reached.
pub fn readable(lab_id: &str, tenant_id: &str, e: &ApiError) -> String {
    match e {
        ApiError::Permission(m) if crate::auth::renewal_refused(m) => m.clone(),
        e if super::foundry::is_unauthorized(e) => super::foundry::NEEDS_FOUNDRY_CONSENT.into(),
        ApiError::Permission(m) => format!(
            "Foundry refused you as a user of project {}: talking to its agents needs Foundry User there, which Hydrate gives you (step 'Give the lab access to the Foundry project'). A new role can take up to 30 minutes to work. ({m})",
            project_name(lab_id)
        ),
        e if model_settling(e) => format!(
            "The lab's model deployment in project {} is not answering yet: Foundry can take a few minutes after a new deployment before agents can use it. ({e})",
            project_name(lab_id)
        ),
        e if super::foundry::host_not_ready(e) => format!(
            "The lab's Foundry resource {}.services.ai.azure.com does not answer: Hydrate has not built it yet, Dehydrate removed it, or its new address is still reaching your network. Check the Foundry steps on the Hydrate page.",
            account_name(lab_id, tenant_id)
        ),
        e => e.to_string(),
    }
}

/// Whether Foundry is still giving a new role its effect (403 on the agent).
pub fn role_propagating(e: &ApiError) -> bool {
    matches!(e, ApiError::Permission(m) if !crate::auth::renewal_refused(m)) && !super::foundry::is_unauthorized(e)
}

/// Foundry's error code for a model deployment it does not serve (yet); [`readable`] keeps it.
pub const MODEL_SETTLING: &str = "DeploymentNotFound";

/// Whether the agent's model deployment is new and not served yet: Foundry
/// answers 404 DeploymentNotFound for a few minutes after it is made (seen live
/// on a rebuilt lab, five minutes after the deployment).
pub fn model_settling(e: &ApiError) -> bool {
    matches!(e, ApiError::NotFound(m) | ApiError::Failed(m) if m.contains(MODEL_SETTLING))
}

/// Why chatting failed, and whether waiting a few minutes may fix it.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatError {
    pub message: String,
    /// A new role, model deployment or address that is still settling, or an answer that took too long: asking again in a few minutes may work.
    pub settling: bool,
}

impl From<ChatError> for String {
    fn from(e: ChatError) -> Self {
        e.message
    }
}

fn chat_error(agent: LabAgent<'_>, e: &ApiError) -> ChatError {
    // The first answer of a new agent can be slow.
    if matches!(e, ApiError::Failed(m) if m.contains(r"could not be reached (timed out)")) {
        let message = "The agent took longer than the app waits for an answer. It may still have worked on your message: wait a minute, then ask again.";
        return ChatError { message: message.into(), settling: true };
    }
    ChatError { message: readable(agent.lab_id, agent.tenant_id, e), settling: role_propagating(e) || model_settling(e) || super::foundry::host_not_ready(e) }
}

async fn no_agent_left(api: &dyn Api, agent: LabAgent<'_>) -> Result<bool, ChatError> {
    match api.get_opt(&agent.url()).await {
        Ok(found) => Ok(found.is_none()),
        Err(e) => Err(chat_error(agent, &e)),
    }
}

fn no_agent(agent: LabAgent<'_>) -> ChatError {
    ChatError {
        message: format!(
            "Project {} has no agent {}: Hydrate makes it (step 'Create a sample agent with its own Entra Agent ID'), and Dehydrate removes it.",
            project_name(agent.lab_id),
            agent.name
        ),
        settling: false,
    }
}

/// Starts a conversation with the agent, on the agent's endpoint when the
/// project serves it, else on the project's.
async fn new_conversation(api: &dyn Api, agent: LabAgent<'_>) -> Result<(String, Route), ChatError> {
    let mut last = None;
    for route in [Route::Agent, Route::Project] {
        match api.call(Method::Post, &agent.conversations_url(route), Some(json!({}))).await {
            Ok(answer) => {
                let id = answer.get("id").and_then(Value::as_str).unwrap_or_default().to_owned();
                if id.is_empty() {
                    return Err(ChatError { message: "Foundry started a conversation but gave no id for it. Try again.".into(), settling: false });
                }
                return Ok((id, route));
            }
            Err(ApiError::NotFound(m)) if route == Route::Agent => {
                if no_agent_left(api, agent).await? {
                    return Err(no_agent(agent));
                }
                last = Some(ApiError::NotFound(m));
            }
            Err(e) => return Err(chat_error(agent, &e)),
        }
    }
    Err(chat_error(agent, &last.expect("the agent route was tried")))
}

/// Sends one message to the lab's agent and reads its answer. Without a
/// conversation, starts one; one that Foundry no longer has (they are kept
/// 60 days) is replaced by a new one.
pub async fn chat(api: &dyn Api, agent: LabAgent<'_>, conversation: Option<&str>, message: &str) -> Result<AgentReply, ChatError> {
    let message = message.trim();
    if message.is_empty() {
        return Err(ChatError { message: "Type a message for the agent first.".into(), settling: false });
    }
    if message.chars().count() > MAX_MESSAGE {
        return Err(ChatError { message: format!("Keep the message under {MAX_MESSAGE} characters."), settling: false });
    }
    let given = conversation.map(str::trim).filter(|c| !c.is_empty()).map(str::to_owned);
    let (mut conversation, mut routes) = match given.clone() {
        Some(id) => (id, vec![Route::Agent, Route::Project]),
        None => {
            let (id, route) = new_conversation(api, agent).await?;
            (id, vec![route])
        }
    };
    let mut restarted = false;
    loop {
        let mut last = None;
        for route in routes.clone() {
            let body = response_body(agent.name, &conversation, message, route == Route::Project);
            match api.call(Method::Post, &agent.responses_url(route), Some(body)).await {
                Ok(answer) => {
                    let mut reply = read_reply(agent.name, &conversation, &answer);
                    if restarted {
                        reply.problems.insert(0, "The earlier conversation had ended (Foundry keeps them 60 days), so this is a new one.".into());
                    }
                    return Ok(reply);
                }
                Err(ApiError::NotFound(m)) => last = Some(ApiError::NotFound(m)),
                Err(e) => return Err(chat_error(agent, &e)),
            }
        }
        // Not found on every route: the agent is gone, or the conversation is.
        if no_agent_left(api, agent).await? {
            return Err(no_agent(agent));
        }
        if given.is_none() || restarted {
            return Err(chat_error(agent, &last.expect("a route was tried")));
        }
        let (id, route) = new_conversation(api, agent).await?;
        conversation = id;
        routes = vec![route];
        restarted = true;
    }
}

/// The question the weather check asks.
pub const WEATHER_QUESTION: &str = "What is the current weather in Seattle? Use the weather tool.";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::FakeApi;

    const AGENT: LabAgent<'static> = LabAgent { lab_id: "abc123", tenant_id: "tenant-1", name: "e7lab-abc123-helpdesk" };

    #[test]
    fn the_agent_is_asked_on_its_own_endpoint() {
        assert_eq!(
            AGENT.responses_url(Route::Agent),
            "https://aif-e7lab-abc123.services.ai.azure.com/api/projects/lab-abc123/agents/e7lab-abc123-helpdesk/endpoint/protocols/openai/responses?api-version=v1"
        );
        let body = response_body(AGENT.name, "conv_1", "hello", false);
        assert_eq!(body["conversation"], "conv_1");
        assert_eq!(body["input"][0]["content"], "hello");
        assert!(body.get("agent_reference").is_none(), "the URL names the agent");
        assert_eq!(response_body(AGENT.name, "conv_1", "hello", true)["agent_reference"]["name"], "e7lab-abc123-helpdesk");
    }

    #[test]
    fn the_reply_shows_the_text_and_the_weather_call() {
        let answer = json!({
            "status": "completed",
            "output": [
                { "type": "mcp_list_tools", "server_label": "weather", "tools": [{ "name": "weather_get_current_weather" }] },
                { "type": "mcp_call", "server_label": "weather", "name": "weather_get_current_weather", "arguments": "{\"city\":\"Redmond\"}", "output": "Redmond, Washington, United States at 2026-12-18T10:00 local time: overcast, 7.1 °C, humidity 88%, wind 9.4 km/h. Weather data by Open-Meteo.com (CC BY 4.0).", "error": null },
                { "type": "message", "content": [{ "type": "output_text", "text": "It is 7 °C in Redmond (Open-Meteo)." }] }
            ]
        });
        let reply = read_reply(AGENT.name, "conv_1", &answer);
        assert_eq!(reply.text, "It is 7 °C in Redmond (Open-Meteo).");
        assert_eq!(reply.tools.len(), 1);
        assert!(reply.weather_answered());
        assert!(reply.problems.is_empty());
        assert_eq!(reply.agent, "e7lab-abc123-helpdesk");
    }

    #[test]
    fn a_refused_tool_is_a_problem_not_an_answer() {
        let answer = json!({ "output": [
            { "type": "mcp_list_tools", "server_label": "weather", "error": { "message": "401 Unauthorized" } },
            { "type": "message", "content": [{ "type": "output_text", "text": "I can't reach the weather tool." }] }
        ]});
        let reply = read_reply(AGENT.name, "conv_1", &answer);
        assert!(!reply.weather_answered());
        assert!(reply.weather_problem().unwrap().contains("401 Unauthorized"));
        let failed = json!({ "output": [{ "type": "mcp_call", "name": "weather_get_current_weather", "error": "403 Forbidden" }] });
        let reply = read_reply(AGENT.name, "conv_1", &failed);
        assert!(reply.weather_problem().unwrap().contains("403 Forbidden"));
    }

    #[test]
    fn a_weather_tool_that_could_not_reach_open_meteo_did_not_answer() {
        // What 1.0.24's server said on Azure Linux, whose image did not trust
        // Open-Meteo's certificate: an answer, but not the weather.
        let unreached = format!("{}: <urlopen error [SSL: CERTIFICATE_VERIFY_FAILED] certificate verify failed: unable to get local issuer certificate (_ssl.c:1006)>", super::super::mcp::UNREACHED);
        let answer = json!({ "output": [
            { "type": "mcp_call", "server_label": "weather", "name": "weather_get_current_weather", "arguments": "{\"city\":\"Seattle\"}", "output": unreached, "error": null },
            { "type": "message", "content": [{ "type": "output_text", "text": "I couldn't retrieve the current weather for Seattle right now." }] }
        ]});
        let reply = read_reply(AGENT.name, "conv_1", &answer);
        assert!(!reply.weather_answered());
        let problem = reply.weather_problem().unwrap();
        assert!(problem.contains("answered without the weather") && problem.contains("CERTIFICATE_VERIFY_FAILED"), "{problem}");
    }

    #[tokio::test]
    async fn a_new_conversation_then_the_answer() {
        let api = FakeApi::new();
        api.expect(Method::Post, "/endpoint/protocols/openai/conversations?api-version=v1", 200, json!({ "id": "conv_9" }));
        api.expect(Method::Post, "/endpoint/protocols/openai/responses?api-version=v1", 200, json!({ "output_text": "Hello." }));
        let reply = chat(&api, AGENT, None, " hi ").await.unwrap();
        assert_eq!((reply.conversation.as_str(), reply.text.as_str()), ("conv_9", "Hello."));
        assert_eq!(api.calls_matching(Method::Post, "/responses")[0].as_ref().unwrap()["conversation"], "conv_9");
    }

    #[tokio::test]
    async fn a_project_without_the_agent_route_is_asked_by_reference() {
        let api = FakeApi::new();
        api.expect(Method::Post, "/endpoint/protocols/openai/conversations", 404, json!({ "error": { "code": "NotFound" } }));
        api.expect(Method::Get, "/agents/e7lab-abc123-helpdesk?api-version=v1", 200, json!({ "name": "e7lab-abc123-helpdesk" }));
        api.expect(Method::Post, "/openai/v1/conversations", 200, json!({ "id": "conv_2" }));
        api.expect(Method::Post, "/openai/v1/responses", 200, json!({ "output_text": "Hi." }));
        let reply = chat(&api, AGENT, None, "hi").await.unwrap();
        assert_eq!(reply.text, "Hi.");
        assert_eq!(api.calls_matching(Method::Post, "/openai/v1/responses")[0].as_ref().unwrap()["agent_reference"]["type"], "agent_reference");
    }

    #[tokio::test]
    async fn an_agent_under_a_new_name_is_asked_by_that_name() {
        let moved = LabAgent { lab_id: "abc123", tenant_id: "tenant-1", name: "e7lab-abc123-helpdesk-2612182340" };
        let api = FakeApi::new();
        api.expect(Method::Post, "/agents/e7lab-abc123-helpdesk-2612182340/endpoint/protocols/openai/conversations", 404, json!({}));
        api.expect(Method::Get, "/agents/e7lab-abc123-helpdesk-2612182340?api-version=v1", 200, json!({}));
        api.expect(Method::Post, "/openai/v1/conversations", 200, json!({ "id": "conv_3" }));
        api.expect(Method::Post, "/openai/v1/responses", 200, json!({ "output_text": "Hi." }));
        let reply = chat(&api, moved, None, "hi").await.unwrap();
        assert_eq!(reply.agent, moved.name);
        assert_eq!(api.calls_matching(Method::Post, "/openai/v1/responses")[0].as_ref().unwrap()["agent_reference"]["name"], moved.name);
    }

    #[tokio::test]
    async fn no_agent_says_hydrate_makes_it() {
        let api = FakeApi::new();
        api.expect(Method::Post, "/conversations", 404, json!({}));
        api.expect(Method::Get, "/agents/e7lab-abc123-helpdesk?api-version=v1", 404, json!({}));
        let e = chat(&api, AGENT, None, "hi").await.unwrap_err();
        assert!(e.message.contains("Hydrate makes it"), "{}", e.message);
    }

    #[tokio::test]
    async fn an_ended_conversation_is_replaced() {
        let api = FakeApi::new();
        api.expect(Method::Post, "/endpoint/protocols/openai/responses", 404, json!({}));
        api.expect(Method::Post, "/openai/v1/responses", 404, json!({}));
        api.expect(Method::Get, "/agents/e7lab-abc123-helpdesk?api-version=v1", 200, json!({}));
        api.expect(Method::Post, "/endpoint/protocols/openai/conversations", 200, json!({ "id": "conv_new" }));
        api.expect(Method::Post, "/endpoint/protocols/openai/responses", 200, json!({ "output_text": "Back." }));
        let reply = chat(&api, AGENT, Some("conv_old"), "hi").await.unwrap();
        assert_eq!(reply.conversation, "conv_new");
        assert!(reply.problems[0].contains("new one"));
    }

    #[tokio::test]
    async fn a_refusal_names_the_role_and_says_whether_waiting_helps() {
        let api = FakeApi::new();
        api.expect(Method::Post, "/conversations", 403, json!({ "error": { "code": "PermissionDenied" } }));
        let e = chat(&api, AGENT, None, "hi").await.unwrap_err();
        assert!(e.settling && e.message.contains("Foundry User"), "{e:?}");
        assert!(chat(&api, AGENT, None, "  ").await.unwrap_err().message.contains("Type a message"));
    }

    #[test]
    fn a_slow_answer_is_asked_again_and_is_not_an_agent_that_is_missing() {
        let slow = ApiError::Failed("POST https://e7lab.services.ai.azure.com/x could not be reached (timed out).".into());
        let e = chat_error(AGENT, &slow);
        assert!(e.settling && e.message.starts_with("The agent took longer"), "{e:?}");
        // Publishing the agent is no chat: its own words stay.
        assert_eq!(readable("abc123", "t", &slow), slow.to_string());
    }
}
