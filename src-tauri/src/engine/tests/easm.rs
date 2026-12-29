//! Defender EASM: region, seeds, what is set aside, and the two steps
//! against a fake API.

use super::*;
use crate::engine::easm::{self, EasmDiscovery, EasmWorkspace};
use crate::engine::easm_seeds::{self, EasmIpBlock, EasmLabDomain};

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

const EASM: &str = "https://eastus.easm.defender.microsoft.com";

fn easm_ctx<'a>(lab: &'a LabContext, api: &'a FakeApi, journal: &'a Journal, step_id: &'static str) -> StepCtx<'a> {
    let ctx = StepCtx { lab, api, journal, step_id };
    ctx.set_output(easm::ENDPOINT_KEY, EASM).unwrap();
    ctx
}

const SERVER_IP: &str = "publicIPAddresses/pip-e7lab-abc123-web";

/// The block is the server's one address, in a group of its own; a server
/// built again has a new one.
#[tokio::test]
async fn the_ip_block_is_the_scenario_servers_address() {
    let mut lab = easm_lab();
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let ctx = easm_ctx(&lab, &api, &journal, easm_seeds::BLOCK_STEP);
    assert_eq!(EasmIpBlock.inspect(&ctx).await.unwrap(), Inspection::Done { evidence: "Not chosen in Lab options.".into() });
    lab.options.perception_scenarios = true;
    let ctx = easm_ctx(&lab, &api, &journal, easm_seeds::BLOCK_STEP);
    // Not built yet.
    api.expect(Method::Get, SERVER_IP, 404, json!({ "error": { "code": "ResourceNotFound" } }));
    let error = EasmIpBlock.apply(&ctx).await.unwrap_err();
    assert!(error.contains("no public address yet"), "{error}");
    let address = json!({ "properties": { "provisioningState": "Succeeded", "ipAddress": "20.1.2.3" } });
    api.expect(Method::Get, SERVER_IP, 200, address.clone())
        .expect(Method::Get, "/discoGroups/e7lab-abc123-ip?", 200, json!({ "seeds": [{ "kind": "ipBlock", "name": "20.9.9.9/32" }] }))
        .expect(Method::Put, "/discoGroups/e7lab-abc123-ip?", 200, json!({}))
        .expect(Method::Get, "/discoGroups/e7lab-abc123-ip/runs", 200, json!({ "value": [{ "state": "completed", "submittedDate": "2026-12-24T10:00:00Z" }] }))
        .expect(Method::Post, "/discoGroups/e7lab-abc123-ip:run", 204, serde_json::Value::Null);
    let said = EasmIpBlock.apply(&ctx).await.unwrap();
    assert!(said.contains("started from 20.1.2.3/32"), "{said}");
    assert_eq!(api.calls_matching(Method::Put, "/discoGroups/")[0].as_ref().unwrap()["seeds"], json!([{ "kind": "ipBlock", "name": "20.1.2.3/32" }]));
    api.expect(Method::Get, SERVER_IP, 200, address)
        .expect(Method::Get, "/discoGroups/e7lab-abc123-ip?", 200, json!({ "seeds": [{ "kind": "ipBlock", "name": "20.1.2.3/32" }] }))
        .expect(Method::Get, "/discoGroups/e7lab-abc123-ip/runs", 200, json!({ "value": [{ "state": "running", "submittedDate": "2026-12-24T10:00:00Z" }] }));
    assert!(matches!(EasmIpBlock.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
}

/// EASM takes a WHOIS organization only as this attribute, to the letter
/// (its own answer, 2026-12-28).
#[tokio::test]
async fn the_labs_own_domain_is_given_whole_and_taken_back() {
    let mut lab = easm_lab();
    // The web apps' own domain, when only the lab uses it.
    lab.options.lab_domain = "Contoso.com".into();
    lab.options.lab_domain_email = "admin@contoso.com".into();
    lab.options.lab_domain_org = "Contoso Lab Ltd.".into();
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let ctx = easm_ctx(&lab, &api, &journal, easm_seeds::DOMAIN_STEP);
    api.expect(Method::Get, "/discoGroups/e7lab-abc123-domain?", 404, json!({ "error": { "code": "NotFound" } }))
        .expect(Method::Put, "/discoGroups/e7lab-abc123-domain?", 200, json!({}))
        .expect(Method::Get, "/discoGroups/e7lab-abc123-domain/runs", 200, json!({ "value": null }))
        .expect(Method::Post, "/discoGroups/e7lab-abc123-domain:run", 204, serde_json::Value::Null);
    let said = EasmLabDomain.apply(&ctx).await.unwrap();
    assert!(said.contains("contoso.com and admin@contoso.com and Contoso Lab Ltd."), "{said}");
    let seeds = json!([{ "kind": "domain", "name": "contoso.com" }, { "kind": "contact", "name": "admin@contoso.com" }, { "kind": "attribute", "name": "WhoisOrganization:Contoso Lab Ltd." }]);
    assert_eq!(api.calls_matching(Method::Put, "/discoGroups/")[0].as_ref().unwrap()["seeds"], seeds);
    api.expect(Method::Get, "/discoGroups/e7lab-abc123-domain?", 200, json!({ "seeds": seeds }))
        .expect(Method::Get, "/discoGroups/e7lab-abc123-domain/runs", 200, json!({ "value": [{ "state": "completed", "submittedDate": "2026-12-24T10:00:00Z" }] }));
    assert!(matches!(EasmLabDomain.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));

    // Taken out of Lab options: EASM must not go on with it.
    for field in [&mut lab.options.lab_domain, &mut lab.options.lab_domain_email, &mut lab.options.lab_domain_org] {
        field.clear();
    }
    let ctx = easm_ctx(&lab, &api, &journal, easm_seeds::DOMAIN_STEP);
    for _ in 0..2 {
        api.expect(Method::Get, "/discoGroups/e7lab-abc123-domain?", 200, json!({ "seeds": seeds }));
    }
    api.expect(Method::Delete, "/discoGroups/e7lab-abc123-domain?", 204, serde_json::Value::Null);
    assert!(matches!(EasmLabDomain.inspect(&ctx).await.unwrap(), Inspection::Needed { .. }));
    EasmLabDomain.apply(&ctx).await.unwrap();
    assert_eq!(api.calls_matching(Method::Delete, "/discoGroups/").len(), 1);
    assert!(matches!(EasmLabDomain.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
}

/// What the page shows: which seed leads to a host, what EASM read, and that
/// the lab's own address and domain are not set aside.
#[tokio::test]
async fn the_discovery_names_its_seeds_and_keeps_the_labs_own() {
    let mut lab = easm_lab();
    lab.options.perception_scenarios = true;
    lab.options.lab_domain = "contoso-lab.net".into();
    let api = FakeApi::lenient();
    api.expect(Method::Get, "/discoGroups?", 200, json!({ "value": [
            { "name": "e7lab-abc123", "seeds": [{ "kind": "host", "name": "juice.contoso.com" }] },
            { "name": "e7lab-abc123-ip", "seeds": [{ "kind": "ipBlock", "name": "20.1.2.3/32" }] },
            { "name": "e7lab-abc123-domain", "seeds": [{ "kind": "domain", "name": "contoso-lab.net" }] },
            { "name": "someone-elses", "seeds": [{ "kind": "domain", "name": "fabrikam.com" }] },
        ] }))
        .expect(Method::Get, SERVER_IP, 200, json!({ "properties": { "ipAddress": "20.1.2.3" } }))
        .expect(Method::Get, "/assets?filter=", 200, json!({ "value": [
            { "kind": "host", "name": "juice.contoso.com", "createdDate": "2026-12-28T09:00:00Z", "asset": { "ipAddresses": [{ "value": "20.5.5.5" }], "asns": [{ "value": 8075 }] } },
            { "kind": "host", "name": "www.contoso-lab.net", "asset": {} },
            { "kind": "host", "name": "www.fabrikam.com", "asset": {} },
            { "kind": "domain", "name": "contoso-lab.net", "asset": { "registrantOrgs": [{ "value": "Contoso Lab" }] } },
            { "kind": "domain", "name": "contoso.com", "asset": {} },
            { "kind": "ipAddress", "name": "20.1.2.3", "asset": { "asns": [{ "value": 8075 }] } },
            { "kind": "ipAddress", "name": "20.5.5.5", "asset": {} },
            { "kind": "ipAddress", "name": "20.7.7.7", "asset": {} },
            // Not billed, so nothing to set aside.
            { "kind": "ipBlock", "name": "20.0.0.0/8", "asset": { "registrantOrgs": [{ "value": "Microsoft Corporation" }] } },
        ] }));
    let d = easm::discovery(&api, &lab, EASM).await.unwrap();
    assert_eq!(d.seeds.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["juice.contoso.com", "20.1.2.3/32", "contoso-lab.net"]);
    assert_eq!(d.outside.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["www.fabrikam.com", "contoso.com", "20.7.7.7"]);
    assert_eq!((d.addresses.clone(), d.networks.clone(), d.organizations.clone()), (vec!["20.1.2.3".into()], vec!["8075".to_owned()], vec!["Contoso Lab".to_owned(), "Microsoft Corporation".into()]));
    assert_eq!(d.leads_to("juice.contoso.com").as_deref(), Some("juice.contoso.com"));
    assert_eq!(d.leads_to("www.contoso-lab.net").as_deref(), Some("contoso-lab.net"));
    assert_eq!(d.leads_to("dvwa.lab.contoso.com"), None);
}

/// Without the server's address, the lab's own could be taken for someone
/// else's: nothing is set aside then.
#[tokio::test]
async fn nothing_is_set_aside_while_the_labs_address_cannot_be_read() {
    let mut lab = easm_lab();
    lab.options.perception_scenarios = true;
    let api = FakeApi::lenient();
    api.expect(Method::Get, SERVER_IP, 403, json!({ "error": { "code": "AuthorizationFailed" } }));
    assert!(easm::set_aside_outside(&api, &lab, EASM).await.is_err());
    assert!(api.calls_matching(Method::Post, "/assets").is_empty());
}

#[test]
fn the_portal_gets_the_labs_own_workspace_to_connect() {
    use crate::engine::{exposure_graph, journal::StepState, scenario_view};
    let journal = Journal::in_memory().unwrap();
    let mut options = easm_lab().options;
    options.region = "eastus2".into();
    let view = |options: &LabOptions| scenario_view::view(&journal, "261228-1540", "sub-1", options).unwrap();
    let before = view(&options).easm.unwrap();
    assert!(!before.built && exposure_graph::lines(&before)[0].contains("NOT BUILT"));
    assert!(!view(&options).hunting.iter().find(|case| case.id == "external").unwrap().ready);

    journal.set_step("261228-1540", easm::WORKSPACE_STEP, StepState::Done, "").unwrap();
    journal.set_output("261228-1540", "scenarioPublicIp", "20.1.2.3").unwrap();
    options.perception_scenarios = true;
    options.lab_domain = "contoso-lab.com".into();
    let after = view(&options).easm.unwrap();
    // The names the resource itself has, in a region EASM offers.
    assert_eq!((after.resource_name.as_str(), after.resource_group.as_str(), after.region), ("easmme7lab2612281540", "rg-me7lab-261228-1540", "eastus"));
    assert!(exposure_graph::lines(&after).iter().any(|line| line == "EASM     Subscription ID | sub-1"));
    let case = view(&options).hunting.into_iter().find(|case| case.id == "external").unwrap();
    assert!(case.ready && case.queries[1].text.contains("has_any (\"juice.contoso.com\", \"contoso-lab.com\", \"20.1.2.3\")"), "{}", case.queries[1].text);

    options.easm = false;
    assert!(view(&options).easm.is_none() && view(&options).hunting.iter().all(|case| case.id != "external"));
}

/// The app's Defender window saw this very workspace connected, or you said
/// so. Save cost deletes the workspace: Hydrate then asks again.
#[tokio::test]
async fn the_connection_to_exposure_management_counts_for_the_workspace_it_was_seen_with() {
    use crate::engine::exposure_graph::{self, EasmExposure};
    let mut lab = easm_lab();
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.set_step(&lab.lab_id, easm::WORKSPACE_STEP, StepState::Done, "").unwrap();
    let connection = |lab: &LabContext| exposure_graph::connection(&journal, &lab.lab_id, &lab.subscription_id, &lab.options).unwrap().unwrap();
    let inspect = |lab: LabContext| {
        let (api, journal) = (&api, &journal);
        async move { EasmExposure.inspect(&StepCtx { lab: &lab, api, journal, step_id: exposure_graph::STEP }).await.unwrap() }
    };
    assert!(matches!(inspect(lab.clone()).await, Inspection::Needed { .. }) && !connection(&lab).connected);
    assert!(connection(&lab).id().ends_with(&format!("/{}/easme7lababc123/eastus", lab.resource_group())), "{}", connection(&lab).id());
    let guide = EasmExposure.guide(&lab, &Inspection::Needed { changes: vec![] });
    assert!(guide.iter().any(|item| item.control == Some("Region") && item.value == Some("eastus")));

    connection(&lab).keep_seen(&journal, &lab.lab_id).unwrap();
    assert!(matches!(inspect(lab.clone()).await, Inspection::Done { .. }) && connection(&lab).connected);
    // In another region it is another workspace.
    let elsewhere = { let mut other = lab.clone(); other.options.region = "westeurope".into(); other };
    assert!(matches!(inspect(elsewhere).await, Inspection::Needed { .. }));

    journal.set_step(&lab.lab_id, exposure_graph::STEP, StepState::Done, "Confirmed by you.").unwrap();
    journal.record(&lab.lab_id, easm::WORKSPACE_STEP, &Change::Created { label: "Defender EASM workspace".into(), delete_url: easm::workspace_url(&lab), purge_url: None }).unwrap();
    api.expect(Method::Delete, "Microsoft.Easm/workspaces", 200, json!(null)).expect(Method::Get, "Microsoft.Easm/workspaces", 404, json!(null));
    remove_billable(&lab, &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(journal.step_state(&lab.lab_id, exposure_graph::STEP).unwrap(), StepState::Pending);
    assert!(!connection(&lab).connected);

    lab.options.easm = false;
    assert_eq!(inspect(lab).await, Inspection::Done { evidence: "Not chosen in Lab options.".into() });
}

/// Defender does not let a removed lab's workspace go for a day: the plan says
/// which one, since when and from when on, whatever a later run left as the
/// message, and nothing of it is left once this lab's is connected.
#[tokio::test]
async fn a_connection_defender_still_holds_is_said_with_its_times() {
    use crate::engine::exposure_graph::{self, EasmExposure, Held};
    let lab = easm_lab();
    let journal = Journal::in_memory().unwrap();
    journal.set_step(&lab.lab_id, easm::WORKSPACE_STEP, StepState::Done, "").unwrap();
    journal.set_step(&lab.lab_id, exposure_graph::STEP, StepState::WaitingForUser, "Choose Do it for me.").unwrap();
    let catalog: Vec<Box<dyn Step>> = vec![Box::new(EasmExposure)];
    let since = (chrono::Utc::now().timestamp_millis() - 3_600_000) / 60_000 * 60_000;
    let held = Held { name: "easmme7lab0".into(), since: since + 24, opens: since + 24 + 86_400_000 };
    held.keep(&journal, &lab.lab_id).unwrap();
    assert_eq!(exposure_graph::held(&journal, &lab.lab_id).unwrap(), Some(held.clone()));
    let api = FakeApi::lenient();
    let step = crate::engine::plan(&lab, &api, &journal, &catalog).await.unwrap().remove(0);
    let local = |ms: i64| chrono::DateTime::from_timestamp_millis(ms).unwrap().with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string();
    // The next whole minute: never a time at which it is still closed.
    assert_eq!(step.opens_at, since + 86_460_000);
    assert!(step.message.contains("easmme7lab0") && step.message.contains(&format!("made on {}, and Defender lets you change it 24 hours later", local(since))), "{}", step.message);
    assert!(step.message.contains(&format!("From {} on", local(step.opens_at))), "{}", step.message);
    assert!(held.text(step.opens_at).starts_with("Defender now lets you replace easmme7lab0"));

    let connection = exposure_graph::connection(&journal, &lab.lab_id, &lab.subscription_id, &lab.options).unwrap().unwrap();
    connection.keep_seen(&journal, &lab.lab_id).unwrap();
    assert_eq!(exposure_graph::held(&journal, &lab.lab_id).unwrap(), None);
}

/// Only a workspace of the lab's own subscription that Azure says is not
/// there counts as gone.
#[tokio::test]
async fn a_connected_workspace_is_replaced_only_when_azure_no_longer_has_it() {
    use crate::engine::exposure_graph::gone;
    let lab = easm_lab();
    let api = FakeApi::lenient();
    let old = format!("{}/rg-me7lab-261201-0900/easmme7lab2612010900/eastus", lab.subscription_id);
    for (status, expected) in [(404, true), (200, false), (403, false)] {
        api.expect(Method::Get, "/resourceGroups/rg-me7lab-261201-0900/providers/Microsoft.Easm/workspaces/easmme7lab2612010900?", status, json!({ "error": { "code": "X" } }));
        assert_eq!(gone(&api, &lab, &old).await, expected, "{status}");
    }
    let asked = api.calls_matching(Method::Get, "").len();
    for id in ["", "a/b/c", "other-subscription/rg/name/eastus", &format!("{}/rg?x=1/name/eastus", lab.subscription_id)] {
        assert!(!gone(&api, &lab, id).await, "{id}");
    }
    assert_eq!(api.calls_matching(Method::Get, "").len(), asked, "nothing is read for them");
}
