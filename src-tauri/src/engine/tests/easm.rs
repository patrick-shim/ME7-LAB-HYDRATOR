//! Defender EASM: region, seeds, what is set aside, and the two steps
//! against a fake API.

use super::*;
use crate::engine::easm::{self, EasmDiscovery, EasmWorkspace};

fn easm_lab() -> LabContext {
    let mut lab = lab();
    lab.options.juice_shop = true;
    lab.options.juice_domain = "contoso.com".into();
    lab.options.juice_host = "juice".into();
    lab.options.easm = true;
    lab
}

#[test]
fn regions_map_to_ones_easm_offers() {
    assert_eq!(easm::region("eastus2"), "eastus");
    assert_eq!(easm::region("koreacentral"), "japaneast");
    assert_eq!(easm::region("EastUS"), "eastus");
    assert_eq!(easm::region("westeurope"), "westeurope");
}

#[test]
fn the_workspace_name_is_letters_and_digits_only() {
    // Azure refuses any other character: "Only alphanumeric characters are allowed."
    let name = easm::workspace_name("20261224-1313");
    assert_eq!(name, "easme7lab202612241313");
    assert!(name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()) && name.len() <= 63);
}

#[test]
fn seeds_are_the_lab_hosts_only() {
    let mut lab = easm_lab();
    assert_eq!(easm::seeds(&lab.options), vec!["juice.contoso.com"]);
    lab.options.juice_waf = true;
    assert_eq!(easm::seeds(&lab.options), vec!["juice.contoso.com", "juice-waf.contoso.com"]);
}

#[test]
fn the_option_needs_juice_shop_and_its_domain_can_come_later() {
    let mut lab = easm_lab();
    assert!(easm::check_options(&lab.options).is_ok());
    lab.options.juice_domain.clear();
    assert!(easm::check_options(&lab.options).is_ok());
    lab.options.juice_shop = false;
    assert!(easm::check_options(&lab.options).is_err());
    lab.options.easm = false;
    assert!(easm::check_options(&lab.options).is_ok());
}

#[tokio::test]
async fn off_means_nothing_to_do() {
    let mut lab = easm_lab();
    lab.options.easm = false;
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "easm-workspace" };
    assert!(matches!(EasmWorkspace.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
    assert!(matches!(EasmDiscovery.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
}

#[tokio::test]
async fn a_new_workspace_is_planned_with_its_cost_in_an_easm_region() {
    let lab = easm_lab();
    let api = FakeApi::lenient();
    api.expect(Method::Get, "Microsoft.Easm/workspaces/easme7lababc123", 404, json!({ "error": { "code": "ResourceNotFound" } }));
    let journal = Journal::in_memory().unwrap();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "easm-workspace" };
    let Inspection::Needed { changes } = EasmWorkspace.inspect(&ctx).await.unwrap() else { panic!("needed") };
    assert!(changes[0].contains("easme7lababc123") && changes[0].contains("eastus)"), "{changes:?}");
    assert!(changes[1].starts_with("Cost: free for the first 30 days"), "{changes:?}");
}

#[tokio::test]
async fn discovery_starts_from_the_hosts_and_sets_aside_the_rest() {
    let lab = easm_lab();
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "easm-discovery" };
    ctx.set_output(easm::ENDPOINT_KEY, "https://eastus.easm.defender.microsoft.com").unwrap();
    api.expect(Method::Get, "/discoGroups/e7lab-abc123?", 200, json!({ "name": "e7lab-abc123", "seeds": [{ "kind": "host", "name": "juice.contoso.com" }] }))
        .expect(Method::Get, "/discoGroups/e7lab-abc123/runs", 200, json!({ "value": [{ "state": "completed", "submittedDate": "2026-12-24T10:00:00Z" }] }))
        .expect(Method::Get, "/assets?filter=", 200, json!({ "value": [
            { "kind": "host", "name": "juice.contoso.com", "asset": { "ipAddresses": [{ "value": "20.1.2.3" }] } },
            { "kind": "domain", "name": "contoso.com" },
            { "kind": "ipAddress", "name": "20.1.2.3" },
        ] }));
    let Inspection::Needed { changes } = EasmDiscovery.inspect(&ctx).await.unwrap() else { panic!("needed") };
    assert!(changes[0].starts_with("Set aside 1 assets") && changes[0].contains("contoso.com"), "{changes:?}");
    api.expect(Method::Get, "/discoGroups/e7lab-abc123?", 200, json!({ "name": "e7lab-abc123", "seeds": [{ "kind": "host", "name": "juice.contoso.com" }] }))
        .expect(Method::Get, "/discoGroups/e7lab-abc123/runs", 200, json!({ "value": [{ "state": "completed", "submittedDate": "2026-12-24T10:00:00Z" }] }))
        .expect(Method::Get, "/assets?filter=", 200, json!({ "value": [{ "kind": "domain", "name": "contoso.com" }] }))
        .expect(Method::Post, "/assets?filter=", 200, json!({ "id": "task-1", "state": "pending" }))
        .expect(Method::Get, "/tasks/task-1?", 200, json!({ "id": "task-1", "state": "running" }))
        .expect(Method::Get, "/tasks/task-1?", 200, json!({ "id": "task-1", "state": "complete" }));
    // What it confirmed is for the page that reads it: nothing here says that it found none.
    assert_eq!(EasmDiscovery.apply(&ctx).await.unwrap(), "Discovery finished: Web app attack and defense shows what EASM found.");
    let dismissed = api.calls_matching(Method::Post, "/assets?filter=");
    assert_eq!(dismissed.len(), 1);
    assert_eq!(dismissed[0].as_ref().unwrap()["state"], "dismissed");
    let urls: Vec<String> = api.calls.lock().unwrap().iter().filter(|(m, u, _)| *m == Method::Post && u.contains("/assets?filter=")).map(|(_, u, _)| u.clone()).collect();
    assert!(urls[0].contains("kind%20%3D%20%22domain%22%20AND%20name%20%3D%20%22contoso.com%22"), "{urls:?}");
    assert!(crate::api::is_easm_url(&urls[0]));
}

#[tokio::test]
async fn a_new_group_is_written_with_host_seeds_and_run() {
    let mut lab = easm_lab();
    lab.options.juice_waf = true;
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "easm-discovery" };
    ctx.set_output(easm::ENDPOINT_KEY, "https://eastus.easm.defender.microsoft.com").unwrap();
    api.expect(Method::Get, "/discoGroups/e7lab-abc123?", 404, json!({ "error": { "code": "NotFound" } }))
        .expect(Method::Put, "/discoGroups/e7lab-abc123?", 200, json!({}))
        // As EASM answers for a group that never ran.
        .expect(Method::Get, "/discoGroups/e7lab-abc123/runs", 200, json!({ "totalElements": 0, "value": null }))
        .expect(Method::Post, "/discoGroups/e7lab-abc123:run", 204, serde_json::Value::Null);
    let said = EasmDiscovery.apply(&ctx).await.unwrap();
    assert!(said.contains("can take a few hours"), "{said}");
    let body = api.calls_matching(Method::Put, "/discoGroups/e7lab-abc123?")[0].clone().unwrap();
    assert_eq!(body["seeds"], json!([{ "kind": "host", "name": "juice.contoso.com" }, { "kind": "host", "name": "juice-waf.contoso.com" }]));
    assert_eq!(body["frequencyMilliseconds"], 604800000u64);
    assert_eq!(api.calls_matching(Method::Post, ":run").len(), 1);
}

/// A Hydrate that stopped between writing the group and starting it.
#[tokio::test]
async fn a_group_that_never_ran_is_started() {
    let lab = easm_lab();
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "easm-discovery" };
    ctx.set_output(easm::ENDPOINT_KEY, "https://eastus.easm.defender.microsoft.com").unwrap();
    for _ in 0..2 {
        api.expect(Method::Get, "/discoGroups/e7lab-abc123?", 200, json!({ "name": "e7lab-abc123", "latestRun": null, "seeds": [{ "kind": "host", "name": "juice.contoso.com" }] }))
            .expect(Method::Get, "/discoGroups/e7lab-abc123/runs", 200, json!({ "totalElements": 0, "value": null }));
    }
    api.expect(Method::Post, "/discoGroups/e7lab-abc123:run", 204, serde_json::Value::Null);
    let Inspection::Needed { .. } = EasmDiscovery.inspect(&ctx).await.unwrap() else { panic!("needed") };
    EasmDiscovery.apply(&ctx).await.unwrap();
    assert_eq!(api.calls_matching(Method::Post, ":run").len(), 1);
    assert!(api.calls_matching(Method::Put, "/discoGroups/").is_empty(), "the group is there already");
}

/// Seen 2026-12-27: a rebuilt lab reached this step while the DNS records
/// were still to be added.
#[test]
fn the_discovery_waits_for_the_names_it_starts_from() {
    let needs = EasmDiscovery.info().depends_on;
    for step in ["juice-dns", "juice-domain", "juice-waf-domain"] {
        assert!(needs.contains(&step), "{step}");
    }
    let hosts = ["juice.contoso.com".to_owned(), "dvwa.lab.contoso.com".to_owned(), "webgoat.lab.contoso.com".to_owned()];
    let there = dns::parse_answer(&json!({ "Status": 0, "Answer": [{ "type": 5, "data": "x.azurecontainerapps.io." }, { "type": 1, "data": "20.1.2.3" }] }));
    let missing = dns::parse_answer(&json!({ "Status": 3 }));
    // One that could not be asked about does not hold it up.
    assert_eq!(dns::unanswered(&hosts, &[Some(there), Some(missing), None]), ["dvwa.lab.contoso.com"]);
}

/// EASM accepts the request and does the work later: a task that failed is
/// not reported as set aside.
#[tokio::test]
async fn an_asset_easm_could_not_set_aside_is_an_error() {
    let lab = easm_lab();
    let api = FakeApi::lenient();
    api.expect(Method::Get, "/assets?filter=", 200, json!({ "value": [{ "kind": "domain", "name": "contoso.com" }] }))
        .expect(Method::Post, "/assets?filter=", 200, json!({ "id": "task-1", "state": "pending" }))
        .expect(Method::Get, "/tasks/task-1?", 200, json!({ "id": "task-1", "state": "failed", "reason": "Busy" }));
    let error = easm::set_aside_outside(&api, &lab, "https://eastus.easm.defender.microsoft.com").await.unwrap_err();
    assert_eq!(error, "EASM did not set aside contoso.com (Busy). Try again in a few minutes.");
}
