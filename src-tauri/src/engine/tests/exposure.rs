//! Perception scenarios > External attack surface: the hosts, their last
//! Perception runs, and when the app refuses to start a session.

use super::*;
use crate::engine::exposure;

fn exposure_lab() -> LabContext {
    let mut lab = lab();
    lab.options.juice_shop = true;
    lab.options.juice_domain = "contoso.com".into();
    lab.options.juice_host = "juice".into();
    lab.options.juice_waf = true;
    lab.options.easm = true;
    lab
}

#[tokio::test]
async fn the_hosts_show_their_last_perception_run() {
    let lab = exposure_lab();
    let api = FakeApi::lenient();
    api.expect(Method::Get, "Microsoft.Easm/workspaces/easme7lababc123", 404, json!({ "error": { "code": "ResourceNotFound" } }));
    api.expect(Method::Get, "agenticSecurity/sessions?$top=15", 200, json!({ "value": [
        { "id": "s-old", "displayName": "Run web pen test", "status": "succeeded", "createdDateTime": "2026-12-20T00:00:00Z", "lastModifiedDateTime": "2026-12-20T00:00:04Z" },
        { "id": "s-new", "displayName": "Protect web app", "status": "running", "statusDetail": "inProgress", "createdDateTime": "2026-12-24T00:00:00Z" },
    ]}));
    api.expect(Method::Get, "sessions/s-new/inputs", 200, json!({ "value": [{ "kind": "target", "value": "juice-waf.contoso.com" }] }));
    api.expect(Method::Get, "sessions/s-old/inputs", 200, json!({ "value": [{ "kind": "target", "value": "https://Juice.contoso.com/" }] }));
    api.expect(Method::Get, "sessions/s-old/outputs", 200, json!({ "value": [] }));
    let view = exposure::view(&api, &lab, None).await;
    assert!(!view.workspace);
    let hosts: Vec<&str> = view.hosts.iter().map(|h| h.host.as_str()).collect();
    assert_eq!(hosts, ["juice.contoso.com", "juice-waf.contoso.com"]);
    assert_eq!(view.hosts[0].last_run.as_ref().unwrap().id, "s-old");
    assert!(view.hosts[1].last_run.as_ref().unwrap().running());
    // Finished with no output: Perception did not test.
    assert!(view.hosts[0].last_run.as_ref().unwrap().no_report);
    assert!(!view.hosts[1].last_run.as_ref().unwrap().no_report);
    // No token pasted: the app cannot check the record, Perception does.
    assert!(view.hosts.iter().all(|h| h.owner == "unchecked"));
    assert_eq!(view.hosts[1].record.as_ref().unwrap().fqdn, "_msft-verify.juice-waf.contoso.com");
    let lines = exposure::lines(&view);
    assert!(lines[0].starts_with("EASM NOT SET UP"), "{lines:?}");
    assert!(lines.iter().any(|l| l.contains("juice-waf.contoso.com [juice-waf]") && l.contains("running")), "{lines:?}");
    assert!(lines.iter().any(|l| l.contains("finished with no report")), "{lines:?}");
}

/// Answers what is scripted, and never answers an address that holds `silent`.
struct Silent(FakeApi, &'static str);

#[async_trait::async_trait]
impl Api for Silent {
    async fn send(&self, method: Method, url: &str, body: Option<Value>) -> Result<crate::api::ApiResponse, crate::api::ApiError> {
        if url.contains(self.1) {
            std::future::pending::<()>().await;
        }
        self.0.send(method, url, body).await
    }
}

/// A service that never answers does not keep the panel from showing the rest.
#[tokio::test(start_paused = true)]
async fn a_service_that_does_not_answer_is_named_and_the_rest_shows() {
    let lab = exposure_lab();
    let sessions = json!({ "value": [{ "id": "s-1", "displayName": "Run web pen test", "status": "running", "statusDetail": "inProgress", "createdDateTime": "2026-12-24T19:47:07Z" }] });
    let scripted = || {
        let api = FakeApi::lenient();
        api.expect(Method::Get, "agenticSecurity/sessions?$top=15", 200, sessions.clone());
        api.expect(Method::Get, "sessions/s-1/inputs", 200, json!({ "value": [{ "kind": "target", "value": "juice.contoso.com" }] }));
        api
    };
    let view = exposure::view(&Silent(scripted(), "easm"), &lab, Some("https://eastus.easm.defender.microsoft.com".into())).await;
    assert!(view.easm_problem.as_deref().unwrap().contains("did not answer in time"), "{:?}", view.easm_problem);
    assert!(view.workspace, "it must not ask to make a workspace it could not read");
    assert!(view.hosts[0].last_run.as_ref().unwrap().running(), "Perception's part still shows");
    let view = exposure::view(&Silent(scripted(), "agenticSecurity"), &lab, None).await;
    assert!(view.perception_problem.as_deref().unwrap().contains("did not answer in time"), "{:?}", view.perception_problem);
    assert_eq!(view.hosts.len(), 2);
    let view = exposure::view(&Silent(scripted(), "agentRuns"), &lab, None).await;
    assert!(view.perception_problem.is_none() && view.hosts[0].last_run.as_ref().unwrap().running(), "the session's own state shows");
}

#[tokio::test]
async fn a_session_is_done_when_its_last_agent_is() {
    let session = json!({ "id": "s-1", "displayName": "Protect web app", "status": "succeeded", "statusDetail": "completed", "createdDateTime": "2026-12-24T16:38:33Z", "lastModifiedDateTime": "2026-12-24T17:11:26.2217873Z" });
    let tested = json!({ "status": "succeeded", "completedDateTime": "2026-12-24T17:09:35Z" });
    let read = |last: Value| {
        let api = FakeApi::new();
        api.expect(Method::Get, "sessions/s-1", 200, session.clone());
        api.expect(Method::Get, "sessions/s-1/agentRuns", 200, json!({ "value": [tested.clone(), last] }));
        api
    };
    let api = read(json!({ "status": "succeeded", "completedDateTime": "2026-12-24T18:17:04.1Z" }));
    let done = exposure::session(&api, "s-1").await.unwrap();
    assert_eq!((done.status.as_str(), done.modified.as_str()), ("succeeded", "2026-12-24T18:17:04.1Z"));
    let api = read(json!({ "status": "running", "statusDetail": "inProgress" }));
    assert!(exposure::session(&api, "s-1").await.unwrap().running(), "an agent still works");
    let api = read(json!({ "status": "running", "statusDetail": "pendingInput" }));
    assert_eq!(exposure::session(&api, "s-1").await.unwrap().status_detail, "waitingForInput");
}

#[tokio::test]
async fn sessions_start_only_on_the_labs_hosts_once_owned() {
    let lab = exposure_lab();
    let api = FakeApi::new();
    let other = exposure::start(&api, &lab, exposure::PEN_TEST, "example.org", None).await.unwrap_err();
    assert!(other.contains("not one of the lab's host names"), "{other}");
    let protect = exposure::start(&api, &lab, exposure::PROTECT, "juice.contoso.com", None).await.unwrap_err();
    assert!(protect.contains("not behind the lab's Front Door"), "{protect}");
    let wrong = exposure::start(&api, &lab, "red-everything", "juice.contoso.com", None).await.unwrap_err();
    assert!(wrong.contains("pen-test or protect"), "{wrong}");
    assert!(api.calls.lock().unwrap().is_empty(), "nothing is asked of Perception before the checks pass");
    // No token pasted: the app leaves the ownership check to Perception and goes on.
    api.expect(Method::Get, "agenticSecurity/playbookDefinitions", 200, json!({ "value": [] }));
    let missing = exposure::start(&api, &lab, exposure::PROTECT, "juice-waf.contoso.com", None).await.unwrap_err();
    assert!(missing.contains("does not offer the playbook Protect web app"), "{missing}");
}

#[tokio::test]
async fn a_session_id_is_checked_before_it_goes_in_a_url() {
    let api = FakeApi::new();
    assert!(exposure::session(&api, "../me").await.is_err());
    assert!(exposure::session(&api, "").await.is_err());
}

#[test]
fn protect_web_app_gets_the_target_only() {
    assert_eq!(exposure::inputs("juice-waf.contoso.com"), json!([{ "kind": "target", "value": "juice-waf.contoso.com" }]));
}

/// One MCP answer per call, in the order the app makes them.
fn mcp_api(answers: Vec<Value>) -> FakeApi {
    let api = FakeApi::new();
    for body in answers {
        api.expect(Method::Post, crate::api::PERCEPTION_MCP, 200, body);
    }
    api
}

fn hello() -> [Value; 2] {
    [json!({ "jsonrpc": "2.0", "id": 1, "result": { "protocolVersion": "2025-06-18" } }), Value::Null]
}

fn pen_test_playbook() -> Value {
    json!({ "id": "pb-1", "uniqueName": exposure::PEN_TEST, "triggers": [{ "inputs": [
        { "key": "target", "required": true, "acceptedInputTypes": ["target"], "displayNameRequired": true },
        { "key": "target-exclusions", "required": false, "acceptedInputTypes": ["targetExclusions"] },
        { "key": "attack-category", "required": false, "acceptedInputTypes": ["attackCategory"], "allowedValues": [{ "value": "injection" }, { "value": "cloud" }] },
        { "key": "action-approval", "required": false, "acceptedInputTypes": ["actionApproval"], "allowedValues": [{ "value": "required" }, { "value": "not-required" }] },
    ]}]})
}

#[tokio::test]
async fn the_pen_test_starts_through_perceptions_mcp_server() {
    let [first, second] = hello();
    let api = mcp_api(vec![
        first,
        second,
        json!({ "id": 2, "result": { "structuredContent": { "value": [pen_test_playbook()] } } }),
        // An answer without structuredContent carries the same JSON as text.
        json!({ "id": 3, "result": { "content": [{ "type": "text", "text": "{\"id\":\"s-9\",\"status\":\"running\",\"createdAt\":\"2026-12-25T00:00:00Z\"}" }] } }),
    ]);
    let run = exposure::start(&api, &exposure_lab(), exposure::PEN_TEST, "juice.contoso.com", None).await.unwrap();
    assert_eq!((run.id.as_str(), run.created.as_str()), ("s-9", "2026-12-25T00:00:00Z"));
    assert!(run.running());
    let sent = api.calls_matching(Method::Post, crate::api::PERCEPTION_MCP);
    assert_eq!(sent.len(), 4);
    let start = &sent[3].as_ref().unwrap()["params"];
    assert_eq!(start["name"], "start_session");
    assert_eq!(start["arguments"], json!({ "playbookId": "pb-1", "method": "manual", "inputs": [
        { "key": "target", "type": "target", "values": ["juice.contoso.com"], "displayName": "juice.contoso.com" },
        { "key": "attack-category", "type": "attackCategory", "values": ["injection", "cloud"] },
        { "key": "action-approval", "type": "actionApproval", "values": ["required"] },
    ]}));
}

#[tokio::test]
async fn a_refused_pen_test_says_what_perception_said() {
    let [first, second] = hello();
    let api = mcp_api(vec![
        first,
        second,
        json!({ "id": 2, "result": { "structuredContent": { "value": [pen_test_playbook()] } } }),
        json!({ "id": 3, "result": { "isError": true, "content": [{ "type": "text", "text": "Target ownership is not verified." }] } }),
    ]);
    let refused = exposure::start(&api, &exposure_lab(), exposure::PEN_TEST, "juice.contoso.com", None).await.unwrap_err();
    assert!(refused.contains("Target ownership is not verified."), "{refused}");
}

#[tokio::test]
async fn a_start_whose_answer_was_lost_is_not_told_to_run_again() {
    for (status, lost) in [(503, true), (400, false), (429, false)] {
        let [first, second] = hello();
        let api = mcp_api(vec![first, second, json!({ "id": 2, "result": { "structuredContent": { "value": [pen_test_playbook()] } } })]);
        api.expect(Method::Post, crate::api::PERCEPTION_MCP, status, json!({ "error": { "message": "no" } }));
        let said = exposure::start(&api, &exposure_lab(), exposure::PEN_TEST, "juice.contoso.com", None).await.unwrap_err();
        assert_eq!(said.contains("may be under way"), lost, "{status}: {said}");
    }
}

#[test]
fn an_input_the_app_does_not_know_stops_the_start() {
    let playbook = json!({ "triggers": [{ "inputs": [
        { "key": "target", "required": true, "acceptedInputTypes": ["target"] },
        { "key": "budget", "displayName": "Budget", "required": true, "acceptedInputTypes": ["text"] },
    ]}]});
    let refused = crate::engine::perception_mcp::session_inputs(&playbook, "juice.contoso.com").unwrap_err();
    assert!(refused.contains("asks for Budget"), "{refused}");
}
