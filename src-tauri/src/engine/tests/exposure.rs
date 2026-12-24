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
    let view = exposure::view(&api, &lab, None).await;
    assert!(!view.workspace);
    let hosts: Vec<&str> = view.hosts.iter().map(|h| h.host.as_str()).collect();
    assert_eq!(hosts, ["juice.contoso.com", "juice-waf.contoso.com"]);
    assert_eq!(view.hosts[0].last_run.as_ref().unwrap().id, "s-old");
    assert!(view.hosts[1].last_run.as_ref().unwrap().running());
    // Done 4 seconds after it started: Perception did not test.
    assert!(view.hosts[0].last_run.as_ref().unwrap().ended_at_once);
    assert!(!view.hosts[1].last_run.as_ref().unwrap().ended_at_once);
    // No token pasted: the app cannot check the record, Perception does.
    assert!(view.hosts.iter().all(|h| h.owner == "unchecked"));
    assert_eq!(view.hosts[1].record.as_ref().unwrap().fqdn, "_msft-verify.juice-waf.contoso.com");
    let lines = exposure::lines(&view);
    assert!(lines[0].starts_with("EASM NOT SET UP"), "{lines:?}");
    assert!(lines.iter().any(|l| l.contains("juice-waf.contoso.com [juice-waf]") && l.contains("running")), "{lines:?}");
    assert!(lines.iter().any(|l| l.contains("ended within a minute, no report")), "{lines:?}");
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
    let missing = exposure::start(&api, &lab, exposure::PEN_TEST, "juice.contoso.com", None).await.unwrap_err();
    assert!(missing.contains("does not offer the playbook Run web pen test"), "{missing}");
}

#[tokio::test]
async fn a_session_id_is_checked_before_it_goes_in_a_url() {
    let api = FakeApi::new();
    assert!(exposure::session(&api, "../me").await.is_err());
    assert!(exposure::session(&api, "").await.is_err());
}

#[test]
fn the_pen_test_gets_the_inputs_the_defender_portal_sends() {
    let pen = exposure::inputs(exposure::PEN_TEST, "juice.contoso.com");
    let kinds: Vec<&str> = pen.as_array().unwrap().iter().map(|i| i["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["target", "authentication", "attackCategory", "actionApproval", "codeAnalysis"]);
    assert_eq!(pen[2]["value"].as_str().unwrap().split(',').count(), 9, "every test group");
    assert_eq!(pen[3]["value"], "required", "Perception asks before it acts");
    let protect = exposure::inputs(exposure::PROTECT, "juice-waf.contoso.com");
    assert_eq!(protect, json!([{ "kind": "target", "value": "juice-waf.contoso.com" }]));
}
