//! Web app attack and defense: the hosts, their last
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

/// A time for a session that must count as recent, or as left behind.
fn hours_ago(hours: i64) -> String {
    (chrono::Utc::now() - chrono::TimeDelta::hours(hours)).to_rfc3339()
}

/// A lab of its own for a test that starts a run: the app keeps two starts
/// on one lab's host apart, also across tests.
fn starting_lab() -> LabContext {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let mut lab = exposure_lab();
    lab.lab_id = format!("start{}", NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst));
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
    api.expect(Method::Get, "sessions/s-old/outputs", 200, json!({ "value": [{ "id": "c3VtbWFyeQ", "kind": "summary" }] }));
    let view = exposure::view(&api, &lab, None).await;
    assert!(!view.workspace);
    let hosts: Vec<&str> = view.hosts.iter().map(|h| h.host.as_str()).collect();
    assert_eq!(hosts, ["juice.contoso.com", "juice-waf.contoso.com"]);
    assert_eq!(view.hosts[0].last_run.as_ref().unwrap().id, "s-old");
    assert!(view.hosts[1].last_run.as_ref().unwrap().running());
    // Finished with nothing but Perception's own summary: it did not test.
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

/// Seen 2026-12-26: Perception called a Protect web app run succeeded that
/// proposed no WAF change, and nothing said so.
#[tokio::test]
async fn a_protect_run_that_left_the_waf_as_it_was_says_so() {
    let lab = exposure_lab();
    let policy = |mode: &str, rules: Value| json!({ "properties": { "policySettings": { "mode": mode }, "customRules": { "rules": rules }, "managedRules": { "managedRuleSets": [{}] } } });
    let read = async |name: &str, output: &str, policy: Value| {
        let api = FakeApi::lenient();
        api.expect(Method::Get, "agenticSecurity/sessions?$top=15", 200, json!({ "value": [{ "id": "s-1", "displayName": name, "status": "succeeded", "createdDateTime": "2026-12-26T10:25:37Z" }] }));
        api.expect(Method::Get, "sessions/s-1/inputs", 200, json!({ "value": [{ "kind": "target", "value": "juice-waf.contoso.com" }] }));
        api.expect(Method::Get, "sessions/s-1/outputs", 200, json!({ "value": [{ "id": "a", "kind": output }] }));
        api.expect(Method::Get, "FrontDoorWebApplicationFirewallPolicies", 200, policy);
        exposure::view(&api, &lab, None).await
    };
    let unchanged = read("Protect web app - juice-waf.contoso.com", "artifact", policy("Detection", json!([]))).await;
    assert!(unchanged.hosts[1].waf_unchanged && !unchanged.hosts[0].waf_unchanged, "{:?}", unchanged.hosts);
    assert!(exposure::lines(&unchanged).iter().any(|l| l.starts_with("WAF UNCHANGED juice-waf.contoso.com")));
    for other in [
        read("Protect web app - juice-waf.contoso.com", "artifact", policy("Detection", json!([{ "name": "r1" }]))).await,
        read("Protect web app - juice-waf.contoso.com", "artifact", policy("Prevention", json!([]))).await,
        read("Protect web app - juice-waf.contoso.com", "summary", policy("Detection", json!([]))).await,
        read("Run web pen test - juice-waf.contoso.com", "artifact", policy("Detection", json!([]))).await,
    ] {
        assert!(!other.hosts[1].waf_unchanged, "{:?}", other.hosts[1]);
    }
}

/// Microsoft Graph gives the sessions and what they left in pages of its own
/// size: a report on a later page is a report.
#[tokio::test]
async fn sessions_and_their_outputs_are_read_past_the_first_page() {
    let api = FakeApi::lenient();
    let more = |to: &str| format!("https://graph.microsoft.com/beta/{to}");
    api.expect(Method::Get, "agenticSecurity/sessions?$top=15", 200, json!({ "value": [], "@odata.nextLink": more("sessions-2") }));
    api.expect(Method::Get, "beta/sessions-2", 200, json!({ "value": [{ "id": "s-1", "displayName": "Run web pen test - juice.contoso.com", "status": "succeeded", "createdDateTime": "2026-12-26T10:25:37Z" }] }));
    api.expect(Method::Get, "sessions/s-1/inputs", 200, json!({ "value": [{ "kind": "target", "value": "juice.contoso.com" }] }));
    api.expect(Method::Get, "sessions/s-1/outputs", 200, json!({ "value": [{ "id": "a", "kind": "summary" }], "@odata.nextLink": more("outputs-2") }));
    api.expect(Method::Get, "beta/outputs-2", 200, json!({ "value": [{ "id": "b", "kind": "artifact" }] }));
    let view = exposure::view(&api, &exposure_lab(), None).await;
    let run = view.hosts[0].last_run.as_ref().expect("the run on the second page");
    assert!(run.status == "succeeded" && !run.no_report, "{run:?}");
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
    // Its runs were not read: neither "no run yet" nor "not proven" is known.
    let said = exposure::lines(&view);
    for host in said.iter().filter(|line| line.starts_with("HOST ")) {
        assert!(host.contains("owner:unchecked last run: could not be read now"), "{host}");
    }
    let view = exposure::view(&Silent(scripted(), "agentRuns"), &lab, None).await;
    assert!(view.perception_problem.is_none() && view.hosts[0].last_run.as_ref().unwrap().running(), "the session's own state shows");
    let view = exposure::view(&Silent(scripted(), "FrontDoorWebApplicationFirewallPolicies"), &lab, None).await;
    assert_eq!(view.hosts[1].waf.as_deref(), Some("Could not be read"), "an unread policy is not the same as no WAF");
}

/// As Perception left the runs of 28 December 2026: refused, "running" for
/// hours, and changed by nobody.
#[tokio::test]
async fn a_run_whose_agent_never_began_is_told_from_one_at_work() {
    let read = |status: &str, hours: i64, agent: Value| {
        let api = FakeApi::new();
        api.expect(Method::Get, "sessions/s-1", 200, json!({ "id": "s-1", "status": status, "createdDateTime": hours_ago(hours) }));
        api.expect(Method::Get, "sessions/s-1/agentRuns", 200, json!({ "value": [agent] }));
        async move { exposure::session(&api, "s-1").await.unwrap() }
    };
    let made = "2026-12-28T05:03:29.9Z";
    let untouched = || json!({ "status": "running", "createdDateTime": made, "lastModifiedDateTime": made });
    let dead = read("running", 1, untouched()).await;
    assert!(dead.no_work && dead.holds, "the host is not free until it is stopped");
    assert!(read("failed", 1, json!({ "status": "failed", "createdDateTime": made, "lastModifiedDateTime": made })).await.no_work);
    // It has only just started.
    assert!(!read("running", 0, untouched()).await.no_work);
    assert!(!read("running", 1, json!({ "status": "running", "createdDateTime": made, "lastModifiedDateTime": "2026-12-28T05:03:31Z" })).await.no_work);
}

/// One session Perception does not answer for does not hide the others.
#[tokio::test(start_paused = true)]
async fn the_sessions_read_in_time_show_when_another_is_not() {
    let api = FakeApi::lenient();
    let one = |id: &str, hours| json!({ "id": id, "displayName": "Run web pen test", "status": "failed", "createdDateTime": hours_ago(hours) });
    api.expect(Method::Get, "agenticSecurity/sessions?$top=15", 200, json!({ "value": [one("s-2", 1), one("s-1", 2)] }));
    api.expect(Method::Get, "sessions/s-2/inputs", 200, json!({ "value": [{ "kind": "target", "value": "juice.contoso.com" }] }));
    let view = exposure::view(&Silent(api, "sessions/s-1/"), &exposure_lab(), None).await;
    assert_eq!(view.hosts[0].last_run.as_ref().unwrap().id, "s-2");
    assert!(view.perception_problem.as_deref().unwrap().contains("a run may be missing here"), "{:?}", view.perception_problem);
}

/// A newer session that could not be read may be the host's last run, and a
/// done session whose agents could not be read may still work.
#[tokio::test]
async fn an_unread_session_is_said_and_nothing_starts_on_top_of_it() {
    let listed = |ids: &[(&str, &str)]| json!({ "value": ids.iter().enumerate().map(|(i, (id, status))| json!({ "id": id, "displayName": "Run web pen test", "status": status, "createdDateTime": hours_ago(1 + i as i64) })).collect::<Vec<_>>() });
    let juice = json!({ "value": [{ "kind": "target", "value": "juice.contoso.com" }] });
    let unread = || {
        let api = FakeApi::lenient();
        api.expect(Method::Get, "agenticSecurity/sessions?$top=15", 200, listed(&[("s-2", "running"), ("s-1", "failed")]));
        api.expect(Method::Get, "sessions/s-2/inputs", 429, json!({ "error": { "message": "slow down" } }));
        api.expect(Method::Get, "sessions/s-1/inputs", 200, juice.clone());
        api
    };
    let agents_unread = || {
        let api = FakeApi::lenient();
        api.expect(Method::Get, "agenticSecurity/sessions?$top=15", 200, listed(&[("s-1", "succeeded")]));
        api.expect(Method::Get, "sessions/s-1/inputs", 200, juice.clone());
        api.expect(Method::Get, "sessions/s-1/agentRuns", 503, json!({ "error": { "message": "busy" } }));
        api
    };
    for api in [unread(), agents_unread()] {
        let view = exposure::view(&api, &exposure_lab(), None).await;
        assert!(view.perception_problem.as_deref().unwrap_or_default().contains("a run may be missing here"), "{:?}", view.perception_problem);
        assert_eq!(view.hosts[0].last_run.as_ref().unwrap().id, "s-1");
    }
    for api in [unread(), agents_unread()] {
        let refused = exposure::start(&api, &starting_lab(), exposure::PEN_TEST, "juice.contoso.com", None).await.unwrap_err();
        assert!(refused.contains("could not read whether Perception already works on juice.contoso.com"), "{refused}");
        assert!(api.calls_matching(Method::Post, crate::api::PERCEPTION_MCP).is_empty());
    }
}

/// Each run is billed: a second one does not start next to one that runs.
#[tokio::test(start_paused = true)]
async fn a_host_perception_works_on_gets_no_second_run() {
    let api = FakeApi::new();
    api.expect(Method::Get, "agenticSecurity/sessions?$top=15", 200, json!({ "value": [{ "id": "s-1", "displayName": "Run web pen test", "status": "running", "createdDateTime": hours_ago(2) }] }));
    api.expect(Method::Get, "sessions/s-1/inputs", 200, json!({ "value": [{ "kind": "target", "value": "juice.contoso.com" }] }));
    let refused = exposure::start(&api, &starting_lab(), exposure::PEN_TEST, "juice.contoso.com", None).await.unwrap_err();
    assert!(refused.contains("Perception still works on juice.contoso.com"), "{refused}");
    // A start that has not answered yet keeps the next one out, whoever asks.
    let lab = starting_lab();
    let slow = Silent(FakeApi::lenient(), "agenticSecurity");
    let first = exposure::start(&slow, &lab, exposure::PEN_TEST, "juice.contoso.com", None);
    let second = async {
        tokio::task::yield_now().await;
        exposure::start(&slow, &lab, exposure::PEN_TEST, "juice.contoso.com", None).await
    };
    let (first, second) = tokio::join!(first, second);
    assert!(second.unwrap_err().contains("already starting a Perception run on juice.contoso.com"));
    assert!(first.unwrap_err().contains("could not read whether"));
}

/// The host is held by any run of the last day that has not ended, not only by
/// its newest one, and not for ever by one that was left behind.
#[tokio::test]
async fn every_run_of_the_last_day_holds_its_host() {
    let on_juice = json!({ "value": [{ "kind": "target", "value": "juice.contoso.com" }] });
    let start = |sessions: Value, agents: Value| {
        let api = FakeApi::lenient();
        api.expect(Method::Get, "agenticSecurity/sessions?$top=15", 200, json!({ "value": sessions }));
        for id in ["s-1", "s-2"] {
            api.expect(Method::Get, &format!("sessions/{id}/inputs"), 200, on_juice.clone());
        }
        api.expect(Method::Get, "sessions/s-1/agentRuns", 200, json!({ "value": agents }));
        async move { exposure::start(&api, &starting_lab(), exposure::PEN_TEST, "juice.contoso.com", None).await.map(|run| run.id).unwrap_or_else(|why| why) }
    };
    let session = |id: &str, status: &str, hours: i64| json!({ "id": id, "displayName": "Run web pen test", "status": status, "createdDateTime": hours_ago(hours) });
    let held = "Perception still works on juice.contoso.com";
    assert!(start(json!([session("s-1", "notStarted", 0)]), json!([])).await.contains(held), "a queued run is billed too");
    assert!(start(json!([session("s-2", "failed", 1), session("s-1", "running", 2)]), json!([])).await.contains(held), "an older run still works");
    assert!(start(json!([session("s-1", "succeeded", 2)]), json!([{ "status": "running" }])).await.contains(held), "one of its agents still works");
    for (sessions, agents) in [
        (json!([session("s-1", "running", 30)]), json!([])),
        (json!([session("s-1", "succeeded", 30)]), json!([{ "status": "notStarted" }])),
        (json!([session("s-1", "succeeded", 2)]), json!([{ "status": "succeeded" }])),
    ] {
        let said = start(sessions, agents).await;
        assert!(!said.contains(held) && !said.contains("could not read whether"), "{said}");
    }
}

/// Seen 2026-12-26: the run whose pen test never began left summary.md, and
/// showed as done.
#[tokio::test]
async fn a_summary_alone_is_no_test_report() {
    let (summary, report) = (json!({ "id": "a", "kind": "summary" }), json!({ "id": "b", "kind": "artifact" }));
    for (left, none) in [(json!([]), true), (json!([summary]), true), (json!([report]), false), (json!([summary, report]), false)] {
        let api = FakeApi::new();
        api.expect(Method::Get, "sessions/s-1/outputs", 200, json!({ "value": left }));
        assert_eq!(exposure::without_report(&api, "s-1").await.unwrap(), none, "{left}");
    }
}

#[tokio::test]
async fn a_session_is_done_when_its_last_agent_is() {
    let session = json!({ "id": "s-1", "displayName": "Protect web app", "status": "succeeded", "statusDetail": "completed", "createdDateTime": "2026-12-24T16:38:33Z", "lastModifiedDateTime": "2026-12-24T17:11:26.2217873Z" });
    let tested = json!({ "status": "succeeded", "completedDateTime": "2026-12-24T17:09:35Z" });
    let read = |last: Value| {
        let api = FakeApi::new();
        api.expect(Method::Get, "sessions/s-1", 200, session.clone());
        api.expect(Method::Get, "sessions/s-1/agentRuns", 200, json!({ "value": [tested.clone(), last] }));
        api.expect(Method::Get, "sessions/s-1/outputs", 200, json!({ "value": [{ "id": "a", "kind": "artifact" }] }));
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
    api.expect(Method::Get, "agenticSecurity/sessions?$top=15", 200, json!({ "value": [] }));
    for body in hello().into_iter().chain([json!({ "id": 2, "result": { "structuredContent": { "value": [] } } })]) {
        api.expect(Method::Post, crate::api::PERCEPTION_MCP, 200, body);
    }
    let missing = exposure::start(&api, &lab, exposure::PROTECT, "juice-waf.contoso.com", None).await.unwrap_err();
    assert!(missing.contains("does not offer the playbook Protect web app"), "{missing}");
}

#[tokio::test]
async fn a_session_id_is_checked_before_it_goes_in_a_url() {
    let api = FakeApi::new();
    assert!(exposure::session(&api, "../me").await.is_err());
    assert!(exposure::session(&api, "").await.is_err());
}

/// One MCP answer per call, in the order the app makes them.
fn mcp_api(answers: Vec<Value>) -> FakeApi {
    let api = FakeApi::new();
    // No run yet on the host.
    api.expect(Method::Get, "agenticSecurity/sessions?$top=15", 200, json!({ "value": [] }));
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

/// Protect web app takes its target and nothing else.
fn protect_playbook() -> Value {
    json!({ "id": "pb-2", "uniqueName": exposure::PROTECT, "triggers": [{ "inputs": [
        { "key": "target", "required": true, "acceptedInputTypes": ["target"], "minItems": 1, "maxItems": 1, "displayNameRequired": false },
    ]}]})
}

/// Starts the playbook as the page does, and returns what Perception's MCP
/// server was given for it.
async fn started(playbook: Value, host: &str) -> Value {
    let [first, second] = hello();
    let unique = playbook["uniqueName"].as_str().unwrap().to_owned();
    let api = mcp_api(vec![
        first,
        second,
        json!({ "id": 2, "result": { "structuredContent": { "value": [playbook] } } }),
        // An answer without structuredContent carries the same JSON as text.
        json!({ "id": 3, "result": { "content": [{ "type": "text", "text": "{\"id\":\"s-9\",\"status\":\"running\",\"createdAt\":\"2026-12-25T00:00:00Z\"}" }] } }),
    ]);
    let run = exposure::start(&api, &starting_lab(), &unique, host, None).await.unwrap();
    assert_eq!((run.id.as_str(), run.created.as_str()), ("s-9", "2026-12-25T00:00:00Z"));
    assert!(run.running());
    let sent = api.calls_matching(Method::Post, crate::api::PERCEPTION_MCP);
    assert_eq!(sent.len(), 4);
    assert!(api.calls_matching(Method::Post, "agenticSecurity").is_empty(), "a session Graph makes never tests");
    let start = &sent[3].as_ref().unwrap()["params"];
    assert_eq!(start["name"], "start_session");
    start["arguments"].clone()
}

#[tokio::test]
async fn the_pen_test_starts_with_every_kind_of_test() {
    let given = started(pen_test_playbook(), "juice.contoso.com").await;
    assert_eq!(given, json!({ "playbookId": "pb-1", "method": "manual", "inputs": [
        { "key": "target", "type": "target", "values": ["juice.contoso.com"], "displayName": "juice.contoso.com" },
        { "key": "attack-category", "type": "attackCategory", "values": ["injection", "cloud"] },
        { "key": "action-approval", "type": "actionApproval", "values": ["required"] },
    ]}));
}

/// Seen 2026-12-24 and 2026-12-26: a Protect web app session made through
/// Graph ended within seconds, before its pen test began.
#[tokio::test]
async fn protect_web_app_starts_the_same_way_as_the_pen_test() {
    let given = started(protect_playbook(), "juice-waf.contoso.com").await;
    assert_eq!(given, json!({ "playbookId": "pb-2", "method": "manual", "inputs": [{ "key": "target", "type": "target", "values": ["juice-waf.contoso.com"] }] }));
}

#[tokio::test]
async fn a_refused_pen_test_says_what_perception_said() {
    let [first, second] = hello();
    let api = mcp_api(vec![
        first,
        second,
        json!({ "id": 2, "result": { "structuredContent": { "value": [pen_test_playbook()] } } }),
        json!({ "id": 3, "result": { "isError": true, "content": [{ "type": "text", "text": "HTTP request failed with status code BadRequest: {\"ErrorCategory\":\"Client\",\"ErrorCode\":\"McpInvalidArgument\",\"ErrorMessage\":\"The playbook is paused.\",\"Details\":{\"x-ms-request-id\":\"1\"}}" }] } }),
    ]);
    let refused = exposure::start(&api, &starting_lab(), exposure::PEN_TEST, "juice.contoso.com", None).await.unwrap_err();
    assert_eq!(refused, "Perception answered: The playbook is paused.");
}

/// Seen 2026-12-26: a pen test of DVWA before its host was verified showed
/// Perception's JSON and no way on.
#[tokio::test]
async fn a_host_perception_has_not_verified_says_what_to_do() {
    let [first, second] = hello();
    let api = mcp_api(vec![
        first,
        second,
        json!({ "id": 2, "result": { "structuredContent": { "value": [pen_test_playbook()] } } }),
        json!({ "id": 3, "result": { "isError": true, "content": [{ "type": "text", "text": "HTTP request failed with status code BadRequest: {\"ErrorCode\":\"McpInvalidArgument\",\"ErrorMessage\":\"A playbook target is not a verified authorized domain.\"}" }] } }),
    ]);
    api.expect(Method::Get, "agenticSecurity/sessions?$top=15", 200, json!({ "value": [] }));
    let refused = exposure::start(&api, &starting_lab(), exposure::PEN_TEST, "juice.contoso.com", None).await.unwrap_err();
    assert!(refused.starts_with("Perception does not show juice.contoso.com as Verified yet") && refused.contains("Approved targets, add juice.contoso.com if it is not there, choose Verify") && !refused.contains('{'), "{refused}");
}

/// 28 December 2026: "forbidden", and a session that then ran for 18 hours without an agent.
#[tokio::test]
async fn a_refused_start_names_the_run_it_left() {
    let refused = |left: Value| {
        let [first, second] = hello();
        let api = mcp_api(vec![
            first,
            second,
            json!({ "id": 2, "result": { "structuredContent": { "value": [pen_test_playbook()] } } }),
            json!({ "id": 3, "result": { "isError": true, "content": [{ "type": "text", "text": "Perception request was forbidden." }] } }),
        ]);
        api.expect(Method::Get, "agenticSecurity/sessions?$top=15", 200, json!({ "value": left }));
        api.expect(Method::Get, "sessions/s-9/inputs", 200, json!({ "value": [{ "kind": "target", "value": "juice.contoso.com" }] }));
        async move { exposure::start(&api, &starting_lab(), exposure::PEN_TEST, "juice.contoso.com", None).await.unwrap_err() }
    };
    let left = refused(json!([{ "id": "s-9", "displayName": "Run web pen test", "status": "running", "createdDateTime": hours_ago(0) }])).await;
    assert!(left.contains("session s-9") && left.contains("First stop it") && left.contains("as Verified"), "{left}");
    let none = refused(json!([])).await;
    assert!(none.contains("was forbidden") && none.contains("show juice.contoso.com as Verified"), "{none}");
}

#[tokio::test]
async fn a_start_whose_answer_was_lost_is_not_told_to_run_again() {
    for (status, lost) in [(503, true), (400, false), (409, false), (429, false)] {
        let [first, second] = hello();
        let api = mcp_api(vec![first, second, json!({ "id": 2, "result": { "structuredContent": { "value": [pen_test_playbook()] } } })]);
        api.expect(Method::Post, crate::api::PERCEPTION_MCP, status, json!({ "error": { "message": "no" } }));
        let said = exposure::start(&api, &starting_lab(), exposure::PEN_TEST, "juice.contoso.com", None).await.unwrap_err();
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

/// Each run is billed: every way to start one from the command line asks for
/// --yes with the same words, here and through the open window.
#[test]
fn both_ways_from_the_command_line_ask_before_a_billed_session() {
    assert!(["pen-test", "protect"].iter().all(|action| exposure::starts_a_session(action)));
    assert!(!["discover", "set-aside", "session"].iter().any(|action| exposure::starts_a_session(action)));
    for source in [include_str!("../../cli/pages.rs"), include_str!("../../commands/mod.rs")] {
        assert!(source.contains("exposure::starts_a_session(") && source.contains("exposure::needs_yes("));
    }
}
