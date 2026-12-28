//! Starting a Perception playbook from the app: what it is given, that a
//! second run does not start next to a running one, and how a run is told.

use super::*;
use crate::api::PERCEPTION_MCP;
use crate::engine::playbooks::{find, offer, offer_lines, run_line, runs, start, Offer, Takes, STARTABLE};
use crate::engine::scenario_view::{ASSESS_IDENTITY, ATTACK_PATHS, DETECT_EMERGING, EXPOSURES, EXTRACT_TI, INVESTIGATE, PLAYBOOK_AGENTS, POSTURE, PROTECT_WEB, TRIAGE, WEB_PEN_TEST};
use crate::engine::threat_articles::Article;

/// Perception's MCP server, with one tool answer per call after the hello.
fn perception(answers: Vec<Value>) -> FakeApi {
    let api = FakeApi::new();
    api.expect(Method::Post, PERCEPTION_MCP, 200, json!({ "id": 1, "result": {} })).expect(Method::Post, PERCEPTION_MCP, 200, Value::Null);
    for answer in answers {
        api.expect(Method::Post, PERCEPTION_MCP, 200, json!({ "id": 2, "result": { "structuredContent": answer } }));
    }
    api
}

fn called(api: &FakeApi, tool: &str) -> Vec<Value> {
    api.calls_matching(Method::Post, PERCEPTION_MCP).into_iter().flatten().filter(|c| c.pointer("/params/name").and_then(Value::as_str) == Some(tool)).map(|c| c["params"]["arguments"].clone()).collect()
}

/// A playbook definition as Perception lists it.
fn definition(unique: &str, inputs: &[(&str, &[&str])]) -> Value {
    let inputs: Vec<Value> = inputs.iter().map(|(key, types)| json!({ "key": key, "displayName": key, "required": true, "acceptedInputTypes": types })).collect();
    json!({ "value": [{ "id": "pb-1", "uniqueName": unique, "triggers": [{ "inputs": inputs }] }] })
}

fn session(id: &str, unique: &str, status: &str, created: &str) -> Value {
    json!({ "id": id, "status": status, "statusDetail": "x", "createdAt": created, "updatedAt": created, "tags": ["method:Manual", format!("playbookId={unique}")] })
}

fn just_now() -> String {
    chrono::Utc::now().to_rfc3339()
}

#[test]
fn every_playbook_but_the_two_perception_offers_no_start_for_can_start() {
    let left: Vec<&str> = PLAYBOOK_AGENTS.iter().map(|(name, _, _)| *name).filter(|name| find(name).is_err()).collect();
    assert_eq!(left, [DETECT_EMERGING, EXPOSURES]);
    assert!(find(EXPOSURES).unwrap_err().contains("Start it in the Defender portal"));
    assert!(STARTABLE.iter().all(|p| PLAYBOOK_AGENTS.iter().any(|(name, _, _)| *name == p.name)), "named as in the portal");
    assert!(STARTABLE.iter().all(|p| p.usd.0 < p.usd.1 && p.minutes > 0));
}

#[tokio::test]
async fn the_identity_playbook_gets_the_subscription_and_the_scenarios_identity() {
    let lab = lab();
    let playbook = find(ASSESS_IDENTITY).unwrap();
    let offer = offer(&FakeApi::new(), &lab, playbook, &[], false).await.unwrap();
    assert_eq!(offer.targets[0].label, "id-e7lab-abc123-web");
    let api = perception(vec![
        definition(playbook.unique, &[("subscription", &["azureSubscriptionId"]), ("identity", &["azureIdentityId"])]),
        json!({ "value": [session("s-0", playbook.unique, "succeeded", "2026-12-20T00:00:00Z")] }),
        json!({ "id": "s-1", "status": "notStarted", "createdAt": just_now() }),
    ]);
    let run = start(&api, &lab, playbook, &offer, "").await.unwrap();
    assert_eq!((run.playbook.as_str(), run.run.id.as_str(), run.run.running()), (ASSESS_IDENTITY, "s-1", true));
    let sent = &called(&api, "start_session")[0];
    assert_eq!(sent["method"], "manual");
    assert_eq!(sent["inputs"][0]["values"][0], lab.subscription_id.as_str());
    let identity = format!("/subscriptions/{}/resourceGroups/rg-e7lab-abc123-scenario/providers/Microsoft.ManagedIdentity/userAssignedIdentities/id-e7lab-abc123-web", lab.subscription_id);
    assert_eq!(sent["inputs"][1], json!({ "key": "identity", "type": "azureIdentityId", "values": [identity], "displayName": "id-e7lab-abc123-web" }));
}

#[tokio::test]
async fn an_alert_is_chosen_from_what_defender_raised_on_the_lab() {
    let lab = lab();
    let raised = json!({ "results": [
        { "AlertId": "fa1", "Title": "Email reported by user as malware or phish", "Timestamp": "2026-12-25T08:00:00Z" },
        { "AlertId": "da2_1", "Title": "Suspicious RunCommandExtension.exe behavior detected", "Timestamp": "2026-12-25T07:44:59Z" },
    ] });
    for (name, key, kind) in [(TRIAGE, "triage-alert", "defenderTriageAlertId"), (INVESTIGATE, "incidentOrAlert", "defenderAlertId")] {
        let playbook = find(name).unwrap();
        let hunting = FakeApi::new();
        hunting.expect(Method::Post, "security/runHuntingQuery", 200, raised.clone());
        let offer = offer(&hunting, &lab, playbook, &[], false).await.unwrap();
        assert_eq!(offer.targets.iter().map(|t| t.value.as_str()).collect::<Vec<_>>(), ["fa1", "da2_1"]);
        let asked = &hunting.calls_matching(Method::Post, "runHuntingQuery")[0].clone().unwrap()["Query"];
        assert!(["e7lab-abc123", "e7dc-abc123", "e7ws-abc123"].iter().all(|name| asked.as_str().unwrap().contains(&format!("DeviceName startswith \"{name}\""))), "{asked}");

        // With a choice to make, none is made for you, and nothing else can be named.
        for (wrong, said) in [("", "Choose what"), ("da9_1", "no longer offered")] {
            assert!(start(&FakeApi::new(), &lab, playbook, &offer, wrong).await.unwrap_err().contains(said));
        }
        let types: &[&str] = if name == INVESTIGATE { &["defenderIncidentId", "defenderAlertId"] } else { &["defenderTriageAlertId"] };
        let api = perception(vec![definition(playbook.unique, &[(key, types)]), json!({ "value": [] }), json!({ "id": "s-1" })]);
        start(&api, &lab, playbook, &offer, "da2_1").await.unwrap();
        assert_eq!(called(&api, "start_session")[0]["inputs"], json!([{ "key": key, "type": kind, "values": ["da2_1"], "displayName": "Suspicious RunCommandExtension.exe behavior detected" }]));
    }
    let none = FakeApi::new();
    none.expect(Method::Post, "security/runHuntingQuery", 200, json!({ "results": [] }));
    assert!(offer(&none, &lab, find(TRIAGE).unwrap(), &[], true).await.unwrap_err().contains("Send the signals again"));
}

#[tokio::test]
async fn an_article_is_given_by_its_link() {
    let lab = lab();
    let playbook = find(EXTRACT_TI).unwrap();
    let article = Article { title: "What attackers reveal".into(), link: "https://www.microsoft.com/en-us/security/blog/x/".into(), published: chrono::Utc::now() };
    let offer = offer(&FakeApi::new(), &lab, playbook, &[article], false).await.unwrap();
    let api = perception(vec![definition(playbook.unique, &[("article", &["defenderThreatIntelligenceId"])]), json!({ "value": [] }), json!({ "id": "s-1" })]);
    start(&api, &lab, playbook, &offer, "").await.unwrap();
    assert_eq!(called(&api, "start_session")[0]["inputs"], json!([{ "key": "article", "type": "defenderThreatIntelligenceId", "values": ["https://www.microsoft.com/en-us/security/blog/x/"] }]));
}

#[tokio::test]
async fn a_playbook_that_still_runs_is_not_started_again() {
    let lab = lab();
    let playbook = find(POSTURE).unwrap();
    let offer = offer(&FakeApi::new(), &lab, playbook, &[], false).await.unwrap();
    assert_eq!((offer.targets.len(), playbook.takes), (0, Takes::Tenant));
    // Perception calls the session finished while an agent still works.
    for status in ["running", "succeeded"] {
        let agents = json!({ "value": [{ "status": "running", "agent": { "displayName": "Posture Prioritization Agent" } }] });
        let api = perception(vec![definition(playbook.unique, &[]), json!({ "value": [session("s-1", playbook.unique, status, &just_now())] }), agents]);
        assert!(start(&api, &lab, playbook, &offer, "").await.unwrap_err().contains("still running"), "{status}");
        assert!(called(&api, "start_session").is_empty());
    }
    // One that started later and failed does not hide it.
    let earlier = (chrono::Utc::now() - chrono::TimeDelta::hours(1)).to_rfc3339();
    let both = json!({ "value": [session("s-1", playbook.unique, "running", &earlier), session("s-2", playbook.unique, "failed", &just_now())] });
    let api = perception(vec![definition(playbook.unique, &[]), both, json!({ "value": [] })]);
    assert!(start(&api, &lab, playbook, &offer, "").await.unwrap_err().contains("still running"));
    // Whether one runs could not be read: nothing starts, because each run is billed.
    let api = perception(vec![definition(playbook.unique, &[]), json!({ "value": [session("s-1", playbook.unique, "running", &just_now())] }), json!({ "unexpected": 1 })]);
    assert!(start(&api, &lab, playbook, &offer, "").await.unwrap_err().contains("started nothing"));
}

#[tokio::test]
async fn a_playbook_that_asks_for_something_new_is_left_to_the_portal() {
    let lab = lab();
    let playbook = find(ATTACK_PATHS).unwrap();
    let offer = offer(&FakeApi::new(), &lab, playbook, &[], false).await.unwrap();
    let api = perception(vec![definition(playbook.unique, &[("subscription", &["azureSubscriptionId"]), ("depth", &["depth"])])]);
    assert!(start(&api, &lab, playbook, &offer, "").await.unwrap_err().contains("now also asks for depth"));
}

#[tokio::test]
async fn protect_web_app_takes_only_the_host_behind_the_waf() {
    let mut lab = lab();
    assert!(offer(&FakeApi::new(), &lab, find(WEB_PEN_TEST).unwrap(), &[], true).await.unwrap_err().contains("no host name"));
    (lab.options.juice_shop, lab.options.juice_waf) = (true, true);
    (lab.options.juice_domain, lab.options.juice_host, lab.options.juice_waf_host) = ("contoso.com".into(), "juice".into(), "juice-waf".into());
    let hosts = |offer: Offer| offer.targets.into_iter().map(|t| t.value).collect::<Vec<_>>();
    assert_eq!(hosts(offer(&FakeApi::new(), &lab, find(WEB_PEN_TEST).unwrap(), &[], true).await.unwrap()), ["juice.contoso.com", "juice-waf.contoso.com"]);
    // Front Door is not built yet: only the host without it, and nothing for Protect web app.
    assert_eq!(hosts(offer(&FakeApi::new(), &lab, find(WEB_PEN_TEST).unwrap(), &[], false).await.unwrap()), ["juice.contoso.com"]);
    assert!(offer(&FakeApi::new(), &lab, find(PROTECT_WEB).unwrap(), &[], false).await.unwrap_err().contains("behind Azure WAF"));
    // One pen test at a time from this page, also on another host.
    let playbook = find(WEB_PEN_TEST).unwrap();
    let running = session("s-1", playbook.unique, "running", &just_now());
    let api = perception(vec![json!({ "value": [running] }), json!({ "value": [] })]);
    let both = offer(&FakeApi::new(), &lab, playbook, &[], true).await.unwrap();
    assert!(start(&api, &lab, playbook, &both, "juice-waf.contoso.com").await.unwrap_err().contains("still running"));
    assert_eq!(hosts(offer(&FakeApi::new(), &lab, find(PROTECT_WEB).unwrap(), &[], true).await.unwrap()), ["juice-waf.contoso.com"]);
}

#[tokio::test]
async fn each_playbook_shows_its_newest_run_and_its_agents() {
    let (triage, posture) = (find(TRIAGE).unwrap(), find(POSTURE).unwrap());
    let api = perception(vec![
        json!({ "value": [
            session("s-old", triage.unique, "failed", "2026-12-20T00:00:00Z"),
            session("s-new", triage.unique, "running", &just_now()),
            session("s-done", posture.unique, "succeeded", "2026-12-20T00:00:00Z"),
            session("s-other", "hunt-threat-activity", "running", &just_now()),
        ] }),
        json!({ "value": [
            { "status": "running", "statusDetail": "pendingInput", "createdAt": "2026-12-25T10:05:00Z", "agent": { "displayName": "Second Agent" } },
            { "status": "succeeded", "createdAt": "2026-12-25T10:00:00Z", "agent": { "displayName": "Triage Agent" } },
        ] }),
    ]);
    let runs = runs(&api).await.unwrap();
    assert_eq!(runs.iter().map(|r| (r.playbook.as_str(), r.run.id.as_str())).collect::<Vec<_>>(), [(TRIAGE, "s-new"), (POSTURE, "s-done")]);
    assert_eq!(called(&api, "list_agent_runs"), [json!({ "sessionId": "s-new" })], "an old run's agents are not read");
    assert_eq!(runs[0].run.status_detail, "waitingForInput");
    assert_eq!(runs[0].agents.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Triage Agent", "Second Agent"]);
    assert!(run_line(&runs[0]).contains("Triage Agent succeeded, Second Agent running"), "{}", run_line(&runs[0]));
    let sent = serde_json::to_value(&runs[0]).unwrap();
    assert!(sent["id"] == "s-new" && sent["playbook"] == TRIAGE, "the window reads the run's fields beside the playbook's: {sent}");
}

#[tokio::test]
async fn a_second_run_that_goes_on_is_not_hidden_by_the_newest() {
    let pen = find(WEB_PEN_TEST).unwrap();
    let earlier = (chrono::Utc::now() - chrono::TimeDelta::hours(1)).to_rfc3339();
    let waits = json!({ "value": [{ "status": "running", "statusDetail": "pendingInput", "createdAt": earlier, "agent": { "displayName": "Web App Pen Test Agent" } }] });
    let api = perception(vec![
        json!({ "value": [session("s-1", pen.unique, "running", &earlier), session("s-2", pen.unique, "running", &just_now()), session("s-0", pen.unique, "succeeded", &earlier)] }),
        json!({ "value": [] }),
        waits,
    ]);
    let runs = runs(&api).await.unwrap();
    assert_eq!(runs.iter().map(|r| r.run.id.as_str()).collect::<Vec<_>>(), ["s-2", "s-1"]);
    assert_eq!(runs[1].run.status_detail, "waitingForInput");
}

#[tokio::test]
async fn a_web_test_that_left_no_report_is_not_shown_as_done() {
    let protect = find(PROTECT_WEB).unwrap();
    let api = perception(vec![json!({ "value": [session("s-1", protect.unique, "succeeded", "2026-12-20T00:00:00Z")] })]);
    api.expect(Method::Get, "sessions/s-1/outputs", 200, json!({ "value": [{ "id": "a", "kind": "summary" }] }));
    let runs = runs(&api).await.unwrap();
    assert!(runs[0].run.no_report && run_line(&runs[0]).starts_with("RUN Protect web app | ended without a test report"), "{}", run_line(&runs[0]));
}

#[test]
fn an_offer_names_the_cost_before_the_start() {
    let offer = Offer { playbook: POSTURE.into(), targets: vec![], usd_from: 2, usd_to: 10, minutes: 20 };
    let lines = offer_lines(&offer);
    assert!(lines[0].contains("roughly US$2 to US$10") && lines[1].contains("--yes"), "{lines:?}");
}

#[tokio::test]
async fn the_agents_of_a_run_are_read_to_the_end_of_the_list() {
    use crate::engine::perception_mcp::Perception;
    let api = perception(vec![json!({ "value": [{ "id": "a" }], "continuationToken": "t1" }), json!({ "value": [{ "id": "b" }] })]);
    let runs = Perception::connect(&api).await.unwrap().agent_runs("s-1").await.unwrap();
    assert_eq!(runs.len(), 2);
    assert_eq!(called(&api, "list_agent_runs"), [json!({ "sessionId": "s-1" }), json!({ "sessionId": "s-1", "continuationToken": "t1" })]);
    // A list that goes round is not taken as whole.
    let page = || json!({ "value": [{ "id": "a" }], "continuationToken": "t1" });
    let api = perception(vec![page(), page()]);
    assert!(Perception::connect(&api).await.unwrap().agent_runs("s-1").await.is_err());
}
