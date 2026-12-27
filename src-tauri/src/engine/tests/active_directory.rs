//! Active Directory and Defender for Identity (1.0.40): names, sizes and
//! cost, building the servers, the domain, the sensor, the signals, the
//! scenarios page, Save cost, Remove Active Directory and Dehydrate.

use super::*;
use crate::engine::identity::{self, IdentityDomain, IdentitySensor, IdentityServers, IdentitySignals, Role};
use crate::engine::steps::VmSize;
use crate::engine::{juice, scenarios};
use serde_json::Value;

fn ad_lab() -> LabContext {
    let mut lab = lab();
    lab.options.identity = true;
    lab
}

const RG: &str = "resourceGroups/rg-e7lab-abc123-identity?";
const SENSORS: &str = "identities/sensors";
const CANDIDATES: &str = "identities/sensorCandidates";

fn running_view() -> Value {
    json!({ "statuses": [{ "code": "PowerState/running" }], "vmAgent": { "statuses": [{ "displayStatus": "Ready" }] } })
}

/// Both servers running with their Azure agent ready, `times` looks each.
fn expect_running(api: &FakeApi, times: usize) {
    for _ in 0..times {
        for role in ["dc", "ws"] {
            api.expect(Method::Get, &format!("vm-e7lab-abc123-{role}/instanceView?"), 200, running_view());
        }
    }
}

fn built_vm(id: &str, size: &str) -> Value {
    json!({ "properties": { "provisioningState": "Succeeded", "vmId": id, "hardwareProfile": { "vmSize": size }, "storageProfile": { "diskControllerType": "NVMe" } } })
}

fn expect_built(api: &FakeApi, times: usize) {
    for _ in 0..times {
        api.expect(Method::Get, "virtualMachines/vm-e7lab-abc123-dc?", 200, built_vm("vm-dc-id", "Standard_D2as_v6"))
            .expect(Method::Get, "virtualMachines/vm-e7lab-abc123-ws?", 200, built_vm("vm-ws-id", "Standard_D2als_v6"));
    }
}

/// The run command bodies the app sent for `what` (its name's first word), in order.
fn run_bodies(api: &FakeApi, what: &str) -> Vec<Value> {
    api.calls_matching(Method::Put, &format!("runCommands/e7lab-{what}")).into_iter().flatten().collect()
}

fn named<'a>(list: &'a Value, name: &str) -> Option<&'a str> {
    list.as_array()?.iter().find(|p| p["name"] == name).and_then(|p| p["value"].as_str())
}

fn sensor(id: &str, name: &str, domain: &str, service: &str, created: &str) -> Value {
    json!({ "id": id, "displayName": name, "domainName": domain, "serviceStatus": service, "healthStatus": "healthy", "createdDateTime": created, "openHealthIssuesCount": 0 })
}

// ---------------------------------------------------------------- names, sizes, cost

/// Windows takes 15 characters for a computer and a NetBIOS name, and the
/// lab desktop's queries match names that start with e7lab-<id>.
#[test]
fn the_domain_and_its_servers_have_names_windows_takes() {
    assert_eq!(identity::computer_name("abc123", Role::Dc), "e7dc-abc123");
    assert_eq!(identity::computer_name("abc123", Role::Ws), "e7ws-abc123");
    assert_eq!(identity::vm_name("abc123", Role::Dc), "vm-e7lab-abc123-dc");
    assert_eq!(identity::rg_name("abc123"), "rg-e7lab-abc123-identity");
    assert_eq!(identity::domain_name("ABC123"), "e7lab-abc123.internal");
    assert_eq!(identity::netbios_name("abc123"), "E7LABABC123");
    assert_eq!(identity::ou_path("abc123"), "OU=E7 Lab,DC=e7lab-abc123,DC=internal");
    for id in ["abc123", "LONGLABID1234567", "a-b_c"] {
        for role in [Role::Dc, Role::Ws] {
            let name = identity::computer_name(id, role);
            assert!(name.len() <= 15 && !name.starts_with("e7lab-"), "{name}");
            assert!(name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'), "{name}");
        }
        let netbios = identity::netbios_name(id);
        assert!(netbios.len() <= 15 && netbios.chars().all(|c| c.is_ascii_alphanumeric()), "{netbios}");
    }
}

/// The window and the plan say about US$288 a month, up to US$337: the
/// numbers follow the servers' sizes and the Defender for Servers plan.
#[test]
fn the_cost_follows_the_sizes_built_and_the_defender_plan() {
    assert_eq!(identity::monthly_usd("Standard_D2as_v6", "Standard_D2als_v6", identity::plan_usd(None)), identity::MONTHLY_USD);
    assert_eq!(identity::monthly_usd("Standard_D2ads_v6", "Standard_D2s_v5", identity::plan_usd(Some("Plan 2"))), identity::MOST_USD);
    assert_eq!(identity::plan_usd(Some("Plan 1")), identity::plan_usd(None));
    assert!(identity::plan_usd(Some("Plan 2")) > identity::plan_usd(Some("Plan 1")));
    let journal = Journal::in_memory().unwrap();
    assert_eq!(identity::recorded_usd(&journal, "abc123").unwrap(), identity::MONTHLY_USD, "before a build: each server's first size");
    journal.set_output("abc123", identity::DC_SIZE_KEY, "Standard_D2ads_v6").unwrap();
    journal.set_output("abc123", identity::WS_SIZE_KEY, "Standard_D2s_v5").unwrap();
    journal.set_output("abc123", identity::MDE_KEY, "subscription:Plan 2").unwrap();
    assert_eq!(identity::recorded_usd(&journal, "abc123").unwrap(), identity::MOST_USD);
    journal.set_output("abc123", identity::MDE_KEY, "servers").unwrap();
    assert_eq!(identity::recorded_usd(&journal, "abc123").unwrap(), identity::MOST_USD - 20);

    // Save cost prices the servers as they were built.
    journal.record("abc123", identity::SERVERS_STEP, &Change::Created { label: "Active Directory resource group rg-e7lab-abc123-identity".into(), delete_url: format!("https://management.azure.com/subscriptions/{SUB}/{RG}api-version=2021-04-01"), purge_url: None }).unwrap();
    let preview = billable_preview(&journal, "abc123", &steps::catalog(), 0).unwrap();
    let item = preview.items.iter().find(|i| i.step_id == identity::SERVERS_STEP).expect("Save cost offers the servers");
    assert_eq!(item.monthly_usd, identity::MOST_USD - 20);
}

#[test]
fn each_server_tries_its_sizes_in_order_and_keeps_the_one_it_was_built_as() {
    let dc = identity::sizes_to_try(Role::Dc, None, None, &[]);
    assert_eq!(dc.len(), 9);
    assert_eq!((dc[0].name.as_str(), dc[0].disk_controller), ("Standard_D2as_v6", "NVMe"), "8 GiB first for the sensor");
    assert_eq!(dc.iter().find(|s| s.name == "Standard_D2s_v3").unwrap().disk_controller, "SCSI");
    let ws = identity::sizes_to_try(Role::Ws, Some(VmSize { name: "Standard_D2s_v5".into(), disk_controller: "SCSI" }), None, &[]);
    assert_eq!(ws[0].name, "Standard_D2s_v5", "a server built already keeps its size");
    assert_eq!(ws.iter().filter(|s| s.name == "Standard_D2s_v5").count(), 1);
    assert_eq!(ws[1].name, "Standard_D2als_v6");
    assert!(identity::SIZES.iter().all(|(name, ..)| dc.iter().any(|s| s.name == *name)), "every priced size is one the domain controller may take");

    assert!(crate::engine::deployment::no_room("SkuNotAvailable: The requested size is not available"));
    assert!(!crate::engine::deployment::no_room("InvalidTemplate"));
    let refused = "RequestDisallowedByPolicy: Resource 'vm-e7lab-abc123-dc' was disallowed by policy. Reasons: 'The vmSize Standard_D2as_v6 is not allowed'.";
    assert!(identity::size_refused(refused, "Standard_D2as_v6"));
    assert!(!identity::size_refused("RequestDisallowedByPolicy: Resource 'nsg-e7lab-abc123-identity' was disallowed by policy 'Deny NSG rules'.", "Standard_D2as_v6"), "not about the size: another size will not help");
}

// ---------------------------------------------------------------- the servers

fn expect_build_world(api: &FakeApi) {
    for provider in ["Microsoft.Compute?", "Microsoft.Network?", "Microsoft.Security?"] {
        api.expect(Method::Get, &format!("providers/{provider}"), 200, json!({ "registrationState": "Registered" }));
    }
    api.expect(Method::Put, RG, 201, json!({}));
}

/// Azure Policy may refuse a size: the server moves on to the next one
/// instead of stopping, and the plan's price follows the size built.
#[tokio::test]
async fn a_size_azure_policy_refuses_moves_on_to_the_next_size() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    expect_build_world(&api);
    let refused = json!({ "error": { "code": "RequestDisallowedByPolicy", "message": "Resource 'vm-e7lab-abc123-dc' was disallowed by policy. Reasons: 'The vmSize Standard_D2as_v6 is not allowed'." } });
    // Each deployment: not there, then written, then read until it ends.
    api.expect(Method::Get, "deployments/e7lab-identity-dc?", 404, json!(null))
        .expect(Method::Put, "deployments/e7lab-identity-dc?", 400, refused)
        .expect(Method::Put, "deployments/e7lab-identity-dc?", 201, json!({}))
        .expect(Method::Get, "deployments/e7lab-identity-dc?", 200, json!({ "properties": { "provisioningState": "Succeeded" } }))
        .expect(Method::Get, "deployments/e7lab-identity-ws?", 404, json!(null))
        .expect(Method::Put, "deployments/e7lab-identity-ws?", 201, json!({}))
        .expect(Method::Get, "deployments/e7lab-identity-ws?", 200, json!({ "properties": { "provisioningState": "Succeeded" } }));
    // No Defender for Servers on the subscription: Plan 1 on each server.
    api.expect(Method::Put, "pricings/virtualMachines?", 200, json!({})).expect(Method::Put, "pricings/virtualMachines?", 200, json!({}));
    expect_running(&api, 1);
    let lab = ad_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: identity::SERVERS_STEP };
    let message = IdentityServers.apply(&ctx).await.unwrap();
    assert!(message.contains("Built vm-e7lab-abc123-dc as Standard_D2as_v7"), "{message}");
    assert!(message.contains("Built vm-e7lab-abc123-ws as Standard_D2als_v6"), "{message}");

    let tries: Vec<Value> = api.calls_matching(Method::Put, "deployments/e7lab-identity-dc?").into_iter().flatten().collect();
    let parameter = |body: &Value, name: &str| body["properties"]["parameters"][name]["value"].clone();
    assert_eq!(tries.len(), 2);
    assert_eq!((parameter(&tries[0], "vmSize"), parameter(&tries[1], "vmSize")), (json!("Standard_D2as_v6"), json!("Standard_D2as_v7")));
    assert_eq!(parameter(&tries[1], "computerName"), "e7dc-abc123");
    assert_eq!(parameter(&tries[1], "privateIp"), identity::DC_IP);
    assert_eq!(parameter(&tries[1], "diskControllerType"), "NVMe");
    let (first, second) = (parameter(&tries[0], "adminPassword"), parameter(&tries[1], "adminPassword"));
    assert!(first.as_str().is_some_and(|p| p.len() >= 16) && first != second, "a new random password for each deployment");

    let group = api.calls_matching(Method::Put, RG)[0].clone().unwrap();
    assert_eq!(group["tags"]["e7lab"], "abc123");
    let plans: Vec<Value> = api.calls_matching(Method::Put, "pricings/virtualMachines?").into_iter().flatten().collect();
    assert_eq!(plans.len(), 2);
    assert!(plans.iter().all(|p| p["properties"]["subPlan"] == "P1"), "only Plan 1 is allowed on one server");
    assert!(api.calls_matching(Method::Put, "pricings/VirtualMachines?").is_empty(), "the subscription's plan is not touched");

    assert_eq!(journal.output("abc123", identity::DC_SIZE_KEY).unwrap().as_deref(), Some("Standard_D2as_v7"));
    assert_eq!(journal.output("abc123", identity::WS_SIZE_KEY).unwrap().as_deref(), Some("Standard_D2als_v6"));
    assert_eq!(journal.output("abc123", identity::MDE_KEY).unwrap().as_deref(), Some("servers"));
    assert_eq!(identity::recorded_usd(&journal, "abc123").unwrap(), identity::monthly_usd("Standard_D2as_v7", "Standard_D2als_v6", 5.0));
    let entries = journal.open_entries("abc123").unwrap();
    assert!(
        entries.iter().any(|e| e.step_id == identity::SERVERS_STEP && matches!(&e.change, Change::Created { delete_url, .. } if delete_url.contains("rg-e7lab-abc123-identity"))),
        "Save cost and Dehydrate remove the group"
    );
}

/// A policy that refuses something other than the size stops at once and
/// says so: another size would not help.
/// Plan 1 refused on one server only: the other has it, and pays for it,
/// so the result names each.
#[tokio::test]
async fn plan_1_refused_on_one_server_says_which_one_has_it() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    expect_build_world(&api);
    for role in ["dc", "ws"] {
        api.expect(Method::Get, &format!("deployments/e7lab-identity-{role}?"), 404, json!(null))
            .expect(Method::Put, &format!("deployments/e7lab-identity-{role}?"), 201, json!({}))
            .expect(Method::Get, &format!("deployments/e7lab-identity-{role}?"), 200, json!({ "properties": { "provisioningState": "Succeeded" } }));
    }
    api.expect(Method::Put, "pricings/virtualMachines?", 200, json!({}))
        .expect(Method::Put, "pricings/virtualMachines?", 403, json!({ "error": { "code": "RequestDisallowedByPolicy", "message": "Denied on this server." } }));
    expect_running(&api, 1);
    let lab = ad_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: identity::SERVERS_STEP };
    let message = IdentityServers.apply(&ctx).await.unwrap();
    assert!(message.contains("Plan 1 is on for vm-e7lab-abc123-dc") && message.contains("could not be turned on for vm-e7lab-abc123-ws"), "{message}");
    assert!(!message.contains("could not be turned on for the servers"), "{message}");
    assert_eq!(api.calls_matching(Method::Put, "pricings/virtualMachines?").len(), 2, "both servers are asked");
    assert_eq!(journal.output("abc123", identity::MDE_KEY).unwrap().as_deref(), Some("onboarded"));
}

#[tokio::test]
async fn a_policy_refusing_something_else_stops_with_what_it_said() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    expect_build_world(&api);
    api.expect(Method::Put, "deployments/e7lab-identity-dc?", 400, json!({ "error": { "code": "RequestDisallowedByPolicy", "message": "Resource 'nsg-e7lab-abc123-identity' was disallowed by policy 'Deny NSG rules'." } }));
    let lab = ad_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: identity::SERVERS_STEP };
    let error = IdentityServers.apply(&ctx).await.unwrap_err();
    // What Azure said as the window shows it, and what to do still there after it.
    assert_eq!(
        error,
        "An Azure Policy on this subscription refuses a resource of the lab's domain. An Azure Policy of this subscription does not allow it. Microsoft answered 400 (RequestDisallowedByPolicy): Resource 'nsg-e7lab-abc123-identity' was disallowed by policy 'Deny NSG rules'. Ask whoever manages the subscription's policies which one, or turn Active Directory and Defender for Identity off in Lab options."
    );
    assert_eq!(crate::engine::readable_message(&error), error);
    assert_eq!(api.calls_matching(Method::Put, "deployments/e7lab-identity-dc?").len(), 1);
}

/// The subscription's own Defender for Servers plan is on record before
/// the servers are built, so the cost shown during the build (and after a
/// build that stopped) is the one shown once they run: 308, not 288.
#[tokio::test]
async fn the_subscriptions_plan_prices_the_servers_before_they_are_built() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    expect_build_world(&api);
    api.expect(Method::Get, "pricings/VirtualMachines?", 200, json!({ "properties": { "pricingTier": "Standard", "subPlan": "P2" } }));
    api.expect(Method::Put, "deployments/e7lab-identity-dc?", 400, json!({ "error": { "code": "RequestDisallowedByPolicy", "message": "Resource 'nsg-e7lab-abc123-identity' was disallowed by policy 'Deny NSG rules'." } }));
    let lab = ad_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: identity::SERVERS_STEP };
    IdentityServers.apply(&ctx).await.unwrap_err();
    assert_eq!(journal.output("abc123", identity::MDE_KEY).unwrap().as_deref(), Some("subscription:Plan 2"));
    assert_eq!(identity::recorded_usd(&journal, "abc123").unwrap(), identity::MONTHLY_USD + 20, "Plan 2 on both servers, not Plan 1");
}

#[tokio::test]
async fn the_servers_change_nothing_when_the_option_is_off() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let lab = lab();
    for step in steps::catalog().iter().filter(|s| identity::STEPS.contains(&s.info().id)) {
        let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: step.info().id };
        match step.inspect(&ctx).await.unwrap() {
            Inspection::Done { evidence } => assert!(evidence.starts_with("Not chosen in Lab options."), "{evidence}"),
            other => panic!("{} wants changes: {other:?}", step.info().id),
        }
    }
    assert!(api.calls.lock().unwrap().iter().all(|(m, ..)| *m == Method::Get), "only reads");
}

// ---------------------------------------------------------------- the domain

/// The domain: the forest (with its restart), the users, the network's DNS,
/// the join (with its restart) and the weak spots. The join account's
/// password goes only as a protected parameter, the same one to both servers.
#[tokio::test]
async fn the_domain_is_made_the_member_joins_and_the_weak_spots_are_set_up() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    expect_running(&api, 2);
    expect_run(&api, "making", "STATE=RESTART");
    api.expect(Method::Post, "vm-e7lab-abc123-dc/restart?", 200, json!({}));
    expect_run(&api, "waiting", "READY=1");
    expect_run(&api, "adding", "USERS=14");
    api.expect(Method::Get, "virtualNetworks/vnet-e7lab-abc123-identity?", 200, json!({ "etag": "W/\"1\"", "properties": { "provisioningState": "Succeeded", "dhcpOptions": { "dnsServers": [] } } }))
        .expect(Method::Put, "virtualNetworks/vnet-e7lab-abc123-identity?", 200, json!({}))
        .expect(Method::Get, "virtualNetworks/vnet-e7lab-abc123-identity?", 200, json!({ "properties": { "provisioningState": "Succeeded", "dhcpOptions": { "dnsServers": [identity::DC_IP] } } }));
    expect_run(&api, "joining", "JOINED=RESTART");
    api.expect(Method::Post, "vm-e7lab-abc123-ws/restart?", 200, json!({}));
    expect_run(&api, "checking", "JOINED=e7lab-abc123.internal");
    expect_run(&api, "setting", "WEAKNESS=admin-password-never-expires\nWEAKNESS=unused-admin\nWEAKNESS=admin-service-account-spn\nWEAKNESS=unconstrained-delegation");
    // Read once by the step, then by each of the two looks below.
    expect_built(&api, 3);
    let lab = ad_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: identity::DOMAIN_STEP };
    let message = IdentityDomain.apply(&ctx).await.unwrap();
    assert!(message.contains("Made domain e7lab-abc123.internal on e7dc-abc123") && message.contains("Set up 4 weak spots"), "{message}");

    let making = &run_bodies(&api, "making")[0]["properties"]["parameters"];
    assert_eq!((named(making, "DomainName"), named(making, "NetbiosName")), (Some("e7lab-abc123.internal"), Some("E7LABABC123")));
    let vnet = api.calls_matching(Method::Put, "virtualNetworks/")[0].clone().unwrap();
    assert_eq!(vnet["properties"]["dhcpOptions"]["dnsServers"], json!([identity::DC_IP]));
    assert!(vnet.get("etag").is_none());
    let users = &run_bodies(&api, "adding")[0]["properties"];
    let joins = run_bodies(&api, "joining");
    let password = named(&users["protectedParameters"], "JoinPassword").expect("protected").to_owned();
    assert_eq!(named(&joins[0]["properties"]["protectedParameters"], "JoinPassword"), Some(password.as_str()), "the same join password on both servers");
    assert_eq!(named(&joins[0]["properties"]["parameters"], "OuPath"), Some("OU=E7 Lab,DC=e7lab-abc123,DC=internal"));
    let everything = api.calls.lock().unwrap().iter().filter_map(|(_, _, b)| b.as_ref()).map(|b| b["properties"]["parameters"].to_string()).collect::<String>();
    assert!(!everything.contains(&password), "never a plain parameter Azure shows back");
    assert_eq!(api.calls_matching(Method::Post, "/restart?").len(), 2);
    assert_eq!(journal.output("abc123", identity::WEAKNESSES_KEY).unwrap().as_deref(), Some("admin-password-never-expires,unused-admin,admin-service-account-spn,unconstrained-delegation"));
    assert_eq!(journal.output("abc123", identity::DOMAIN_FOR_KEY).unwrap().as_deref(), Some("vm-dc-id|vm-ws-id"));
    // The domain controller carries the mark for another computer.
    let marks = api.calls_matching(Method::Patch, "vm-e7lab-abc123-dc/providers/Microsoft.Resources/tags/default");
    assert_eq!(marks[0].as_ref().unwrap()["properties"]["tags"]["e7lab-domain"], "vm-ws-id|admin-password-never-expires,unused-admin,admin-service-account-spn,unconstrained-delegation");
    assert_eq!(marks[0].as_ref().unwrap()["operation"], "Merge", "the servers' other tags stay");

    // Found made on the same servers; Reset the scenario sets the weak spots up again.
    match IdentityDomain.inspect(&ctx).await.unwrap() {
        Inspection::Done { evidence } => assert!(evidence.contains("4 weak spots"), "{evidence}"),
        other => panic!("{other:?}"),
    }
    crate::scenario_prepare(&journal, "abc123", "identity-reset").unwrap();
    match IdentityDomain.inspect(&ctx).await.unwrap() {
        Inspection::Needed { changes } => assert!(changes[0].contains("up wrong again"), "{changes:?}"),
        other => panic!("{other:?}"),
    }
}

fn marked_dc(mark: &str) -> Value {
    let mut vm = built_vm("vm-dc-id", "Standard_D2as_v6");
    vm["tags"] = json!({ "e7lab": "abc123", "e7lab-domain": mark });
    vm
}

/// Another computer continues the lab: it has no record of the domain, and
/// goes by the mark on the domain controller. It never plans "a new forest"
/// for a domain that runs, nor sets the weak spots up again that have been
/// fixed since. A member server built again is another server: to join.
#[tokio::test]
async fn a_domain_made_from_another_computer_is_seen_as_made() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let lab = ad_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: identity::DOMAIN_STEP };
    let ws = || built_vm("vm-ws-id", "Standard_D2als_v6");
    let see = |dc: Value, ws: Value| {
        api.expect(Method::Get, "virtualMachines/vm-e7lab-abc123-dc?", 200, dc).expect(Method::Get, "virtualMachines/vm-e7lab-abc123-ws?", 200, ws);
    };
    see(marked_dc("vm-ws-id|admin-password-never-expires,unused-admin"), ws());
    let evidence = match IdentityDomain.inspect(&ctx).await.unwrap() {
        Inspection::Done { evidence } => evidence,
        other => panic!("{other:?}"),
    };
    assert!(evidence.contains("Domain e7lab-abc123.internal runs on e7dc-abc123") && evidence.contains("2 weak spots"), "{evidence}");
    // Seen done: this computer keeps the record, and changes nothing in Azure.
    see(marked_dc("vm-ws-id|admin-password-never-expires,unused-admin"), ws());
    IdentityDomain.found_done(&ctx, &evidence).await.unwrap();
    assert_eq!(journal.output("abc123", identity::DOMAIN_FOR_KEY).unwrap().as_deref(), Some("vm-dc-id|vm-ws-id"));
    assert_eq!(journal.output("abc123", identity::WEAKNESSES_KEY).unwrap().as_deref(), Some("admin-password-never-expires,unused-admin"));
    assert!(api.calls.lock().unwrap().iter().all(|(m, ..)| *m == Method::Get), "only looks");

    // The member server was built again since: the domain step has work to do.
    let other = Journal::in_memory().unwrap();
    let ctx = StepCtx { journal: &other, ..ctx };
    see(marked_dc("vm-ws-id|unused-admin"), built_vm("vm-ws-new", "Standard_D2als_v6"));
    assert!(matches!(IdentityDomain.inspect(&ctx).await.unwrap(), Inspection::Needed { .. }));
    // No mark, no record: to make.
    see(built_vm("vm-dc-id", "Standard_D2as_v6"), ws());
    assert!(matches!(IdentityDomain.inspect(&ctx).await.unwrap(), Inspection::Needed { .. }));
    assert!(identity::marked_domain("abc123", &marked_dc("|unused-admin"), "").is_none(), "never by an empty id");
}

/// A domain made before the mark existed gets it the next time its own
/// computer sees it done, so the next computer can go by it.
#[tokio::test]
async fn a_domain_on_record_without_the_mark_gets_it() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", identity::DOMAIN_FOR_KEY, "vm-dc-id|vm-ws-id").unwrap();
    journal.set_output("abc123", identity::WEAKNESSES_KEY, "unused-admin,unconstrained-delegation").unwrap();
    expect_built(&api, 1);
    let lab = ad_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: identity::DOMAIN_STEP };
    IdentityDomain.found_done(&ctx, "").await.unwrap();
    let marks = api.calls_matching(Method::Patch, "vm-e7lab-abc123-dc/providers/Microsoft.Resources/tags/default");
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0].as_ref().unwrap()["properties"]["tags"]["e7lab-domain"], "vm-ws-id|unused-admin,unconstrained-delegation");
    // With the mark there, nothing more is written.
    api.expect(Method::Get, "virtualMachines/vm-e7lab-abc123-dc?", 200, marked_dc("vm-ws-id|unused-admin,unconstrained-delegation"))
        .expect(Method::Get, "virtualMachines/vm-e7lab-abc123-ws?", 200, built_vm("vm-ws-id", "Standard_D2als_v6"));
    IdentityDomain.found_done(&ctx, "").await.unwrap();
    assert_eq!(api.calls_matching(Method::Patch, "tags/default").len(), 1);
}

/// A server Azure is updating (a Run Command just ran, or Defender adds its
/// extension) is the same server: the domain made on it stays made. Before
/// this, the step's own check right after its last script found the servers
/// "Updating", never recorded the domain and asked to make it again.
#[tokio::test]
async fn a_server_azure_is_updating_keeps_its_domain() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", identity::DOMAIN_FOR_KEY, "vm-dc-id|vm-ws-id").unwrap();
    journal.set_output("abc123", identity::WEAKNESSES_KEY, "unused-admin").unwrap();
    let mut updating = built_vm("vm-dc-id", "Standard_D2as_v6");
    updating["properties"]["provisioningState"] = json!("Updating");
    let mut ws = built_vm("vm-ws-id", "Standard_D2als_v6");
    ws["properties"]["provisioningState"] = json!("Updating");
    api.expect(Method::Get, "virtualMachines/vm-e7lab-abc123-dc?", 200, updating).expect(Method::Get, "virtualMachines/vm-e7lab-abc123-ws?", 200, ws);
    let lab = ad_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: identity::DOMAIN_STEP };
    match IdentityDomain.inspect(&ctx).await.unwrap() {
        Inspection::Done { evidence } => assert!(evidence.contains("1 weak spots"), "{evidence}"),
        other => panic!("{other:?}"),
    }
}

/// Servers built again (new VM ids) need the domain made again.
#[tokio::test]
async fn servers_built_again_need_the_domain_again() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", identity::DOMAIN_FOR_KEY, "old-dc|old-ws").unwrap();
    expect_built(&api, 1);
    let lab = ad_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: identity::DOMAIN_STEP };
    assert!(matches!(IdentityDomain.inspect(&ctx).await.unwrap(), Inspection::Needed { .. }));
}

// ---------------------------------------------------------------- the sensor

#[test]
fn only_the_lab_domain_controllers_sensor_is_its_own() {
    let list = vec![
        sensor("s-old", "e7dc-abc123", "", "stopped", "2026-12-01T00:00:00Z"),
        sensor("s-new", "e7dc-abc123.e7lab-abc123.internal", "e7lab-abc123.internal", "running", "2026-12-20T00:00:00Z"),
        sensor("s-later", "E7DC-ABC123", "e7lab-abc123.internal", "starting", "2026-12-21T00:00:00Z"),
        sensor("s-other", "e7dc-abc123", "corp.contoso.com", "stopped", "2026-12-22T00:00:00Z"),
        sensor("s-near", "e7dc-abc1234", "", "running", "2026-12-22T00:00:00Z"),
    ];
    let found = identity::find_sensor(&list, "abc123").unwrap();
    assert_eq!(found.id, "s-new", "the running one before a newer one that is not");
    assert_eq!(identity::stale_sensors(&list, "abc123", "s-new"), vec!["s-old".to_owned(), "s-later".to_owned()], "never another domain's, nor another computer's");
    assert!(identity::find_sensor(&list[3..], "abc123").is_none());
}

/// The notes of the wait for Defender for Endpoint name the servers still to
/// onboard: one name, or the two as a list without a word between them.
#[test]
fn the_servers_a_note_names_are_a_plain_list() {
    let both = [identity::vm_name("abc123", Role::Dc), identity::vm_name("abc123", Role::Ws)];
    assert_eq!(identity::listed(&both), format!("{}, {}", both[0], both[1]));
    assert_eq!(identity::listed(&both[..1]), both[0]);
}

fn expect_endpoint_ready(api: &FakeApi) {
    expect_running(api, 1);
    expect_run(api, "checking", "ONBOARDED=1");
    expect_run(api, "checking", "ONBOARDED=1");
}

/// No sensor yet: the app activates the lab domain controller's candidate,
/// waits until it runs, and tidies its own earlier sensor away.
#[tokio::test]
async fn the_sensor_is_activated_on_the_domain_controller_and_waited_for() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    expect_endpoint_ready(&api);
    api.expect(Method::Get, SENSORS, 200, json!({ "value": [] }))
        .expect(Method::Get, CANDIDATES, 200, json!({ "value": [
            { "id": "cand-other", "computerDnsName": "dc01.corp.contoso.com" },
            { "id": "cand-1", "computerDnsName": "E7DC-ABC123.e7lab-abc123.internal" }
        ] }))
        .expect(Method::Post, "sensorCandidates/activate", 200, json!({}))
        .expect(Method::Get, SENSORS, 200, json!({ "value": [
            sensor("s-old", "e7dc-abc123", "e7lab-abc123.internal", "stopped", "2026-12-01T00:00:00Z"),
            sensor("s-new", "e7dc-abc123.e7lab-abc123.internal", "e7lab-abc123.internal", "running", "2026-12-21T00:00:00Z"),
            sensor("s-other", "dc01", "corp.contoso.com", "stopped", "2026-12-01T00:00:00Z")
        ] }));
    let lab = ad_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: identity::SENSOR_STEP };
    let message = IdentitySensor.apply(&ctx).await.unwrap();
    assert!(message.contains("Defender for Endpoint covers e7dc-abc123 and e7ws-abc123") && message.contains("runs on e7dc-abc123 and is healthy"), "{message}");
    assert_eq!(api.calls_matching(Method::Post, "sensorCandidates/activate")[0], Some(json!({ "serverIds": ["cand-1"] })));
    let deleted: Vec<String> = api.calls.lock().unwrap().iter().filter(|(m, ..)| *m == Method::Delete).map(|(_, u, _)| u.clone()).filter(|u| u.contains(SENSORS)).collect();
    assert!(deleted.len() == 1 && deleted[0].ends_with("/sensors/s-old"), "{deleted:?}");
    assert_eq!(journal.output("abc123", identity::SENSOR_ID_KEY).unwrap().as_deref(), Some("s-new"));
}

/// Servers no Defender for Servers plan covers are the app's to onboard.
/// When Defender for Cloud keeps no onboarding package either, nothing will
/// onboard them: the step says so at once and asks for Defender for Servers,
/// instead of waiting an hour and a half for what cannot come.
#[tokio::test]
async fn servers_nothing_onboards_ask_for_defender_for_servers_at_once() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", identity::MDE_KEY, "onboarded").unwrap();
    expect_running(&api, 1);
    expect_run(&api, "checking", "ONBOARDED=0");
    expect_run(&api, "checking", "ONBOARDED=0");
    api.expect(Method::Get, "mdeOnboardings/default", 404, json!({ "error": { "code": "NotFound", "message": "No onboarding package" } }));
    let lab = ad_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: identity::SENSOR_STEP };
    let error = IdentitySensor.apply(&ctx).await.unwrap_err();
    assert!(error.starts_with(NEEDS_PORTAL), "{error}");
    assert!(error.contains("no Defender for Servers plan covers both vm-e7lab-abc123-dc and vm-e7lab-abc123-ws") && error.contains("Defender for Cloud did not give"), "{error}");
    assert!(error.contains("Servers: On, Plan 1 (about US$5 a server a month") && error.contains("Then choose Continue hydrating"), "{error}");
    // Microsoft's own answer is not in it: where the window shows the request, nothing of it is cut.
    assert!(!error.contains("GET /") && !error.contains("returned 404"), "{error}");
    assert_eq!(crate::engine::readable_message(&error), error);
    assert!(run_bodies(&api, "onboarding").is_empty(), "nothing to onboard with");
    assert_eq!(run_bodies(&api, "checking").len(), 2, "one look at each server, no waiting");
}

/// A read of the onboarding package that only failed (a server error, a
/// sign-in that ran out) says nothing about whether there is a package:
/// the step fails as any step does and Continue hydrating tries again. It
/// never asks the user to turn on a paid plan for the whole subscription.
#[tokio::test]
async fn a_package_read_that_only_failed_never_asks_for_a_paid_plan() {
    for (status, body) in [(500, json!({ "error": { "code": "InternalServerError", "message": "Try again." } })), (401, json!({ "error": { "code": "ExpiredAuthenticationToken", "message": "The access token expiry is in the past." } }))] {
        let api = FakeApi::lenient();
        let journal = Journal::in_memory().unwrap();
        journal.set_output("abc123", identity::MDE_KEY, "onboarded").unwrap();
        expect_running(&api, 1);
        expect_run(&api, "checking", "ONBOARDED=0");
        expect_run(&api, "checking", "ONBOARDED=0");
        api.expect(Method::Get, "mdeOnboardings/default", status, body);
        let lab = ad_lab();
        let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: identity::SENSOR_STEP };
        let error = IdentitySensor.apply(&ctx).await.unwrap_err();
        assert!(!error.contains(NEEDS_PORTAL) && !error.contains("Plan 1") && !error.contains("Turn on Defender for Servers"), "{status}: {error}");
        assert!(error.contains(&status.to_string()), "Microsoft's answer is the failure: {error}");
        assert!(journal.open_entries("abc123").unwrap().is_empty(), "no reminder for a plan nobody turned on");
    }
    // The package is refused and whether a plan is on cannot be read: still no request for a paid plan.
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", identity::MDE_KEY, "onboarded").unwrap();
    expect_running(&api, 1);
    expect_run(&api, "checking", "ONBOARDED=0");
    expect_run(&api, "checking", "ONBOARDED=0");
    api.expect(Method::Get, "mdeOnboardings/default", 404, json!({ "error": { "code": "NotFound", "message": "No onboarding package" } }));
    api.expect(Method::Get, "pricings/VirtualMachines", 503, json!({ "error": { "code": "ServiceUnavailable", "message": "Try again." } }));
    let lab = ad_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: identity::SENSOR_STEP };
    let error = IdentitySensor.apply(&ctx).await.unwrap_err();
    assert!(!error.contains(NEEDS_PORTAL) && !error.contains("Plan 1") && error.contains("503"), "{error}");
}

/// The user turned Defender for Servers on for the subscription, as the
/// step asked. The app's own way still has no package: the step waits for
/// Defender for Servers to onboard the servers instead of asking again.
#[tokio::test]
async fn once_the_subscription_has_defender_for_servers_the_step_waits_instead_of_asking_again() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", identity::MDE_KEY, "onboarded").unwrap();
    expect_running(&api, 1);
    expect_run(&api, "checking", "ONBOARDED=0");
    expect_run(&api, "checking", "ONBOARDED=0");
    api.expect(Method::Get, "mdeOnboardings/default", 403, json!({ "error": { "code": "AuthorizationFailed", "message": "The client does not have authorization." } }));
    api.expect(Method::Get, "pricings/VirtualMachines", 200, json!({ "properties": { "pricingTier": "Standard", "subPlan": "P1" } }));
    // Defender for Servers has onboarded both by the next look.
    expect_run(&api, "checking", "ONBOARDED=1");
    expect_run(&api, "checking", "ONBOARDED=1");
    api.expect(Method::Get, SENSORS, 200, json!({ "value": [sensor("s-new", "e7dc-abc123", "e7lab-abc123.internal", "running", "2026-12-21T00:00:00Z")] }));
    let lab = ad_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: identity::SENSOR_STEP };
    let message = IdentitySensor.apply(&ctx).await.unwrap();
    assert!(message.contains("Defender for Endpoint covers e7dc-abc123 and e7ws-abc123"), "{message}");
    assert_eq!(journal.output("abc123", identity::MDE_KEY).unwrap().as_deref(), Some("subscription:Plan 1"));
    assert!(run_bodies(&api, "onboarding").is_empty(), "the app had no package to onboard with");
    // The plan bills every server in the subscription and nothing of the lab
    // turns it off: the lab's record keeps a reminder, once, for the day the
    // lab goes (Dehydrate, Save cost and Remove Active Directory list it).
    let reminders = |journal: &Journal| -> Vec<crate::engine::journal::Entry> {
        journal.open_entries("abc123").unwrap().into_iter().filter(|e| e.step_id == identity::SENSOR_STEP && e.change.label() == identity::PLAN_REMINDER).collect()
    };
    assert_eq!(reminders(&journal).len(), 1);
    assert!(matches!(&reminders(&journal)[0].change, Change::Manual { undo_hint, portal_url, .. } if undo_hint.contains("Servers: Off") && portal_url.starts_with("https://portal.azure.com/")));
    // Save cost removes the servers, reads the plan and says that it was
    // left on: a line that costs money, never "nothing billable is left".
    // The reminder stays on the record.
    use crate::engine::ResidualKind;
    let servers = |journal: &Journal| journal.record("abc123", identity::SERVERS_STEP, &Change::Created { label: identity::group_label("abc123"), delete_url: identity::group_url(&lab.subscription_id, "abc123"), purge_url: None }).unwrap();
    let on = json!({ "properties": { "pricingTier": "Standard", "subPlan": "P1" } });
    let left_on = |report: &crate::engine::DehydrateReport| {
        let line = report.residuals.iter().find(|r| r.label == identity::PLAN_REMINDER).expect("the plan left on is said");
        assert_eq!((line.reason.as_str(), line.kind()), (identity::PLAN_LEFT_ON, ResidualKind::LeftOn), "{line:?}");
        assert!(line.portal_url.as_deref().is_some_and(|url| url.starts_with("https://portal.azure.com/")), "{line:?}");
        assert_eq!(report.residuals.iter().filter(|r| r.label == identity::PLAN_REMINDER).count(), 1, "said once");
    };
    servers(&journal);
    api.expect(Method::Get, "pricings/VirtualMachines", 200, on.clone());
    let report = crate::engine::remove_billable(&lab, &api, &journal, &[], |_| {}).await.unwrap();
    left_on(&report);
    assert_eq!(reminders(&journal).len(), 1, "kept for Dehydrate");
    // Save cost again, with nothing of Active Directory left to remove: said
    // again while the plan is on.
    api.expect(Method::Get, "pricings/VirtualMachines", 200, on.clone());
    left_on(&crate::engine::remove_billable(&lab, &api, &journal, &[], |_| {}).await.unwrap());
    // Remove Active Directory says it too, and keeps it for the Dehydrate
    // that ends the lab. A plan that cannot be read is taken as recorded: on.
    api.expect(Method::Get, "pricings/VirtualMachines", 503, json!({ "error": { "code": "ServiceUnavailable", "message": "Try again." } }));
    left_on(&crate::engine::remove_identity(&lab, &api, &journal, |_| {}).await.unwrap());
    assert_eq!(reminders(&journal).len(), 1, "kept for Dehydrate");
    // Built again on the plan that is on: no second reminder.
    journal.set_output("abc123", identity::MDE_KEY, "onboarded").unwrap();
    expect_running(&api, 1);
    expect_run(&api, "checking", "ONBOARDED=0");
    expect_run(&api, "checking", "ONBOARDED=0");
    api.expect(Method::Get, "mdeOnboardings/default", 403, json!({ "error": { "code": "AuthorizationFailed", "message": "The client does not have authorization." } }));
    api.expect(Method::Get, "pricings/VirtualMachines", 200, on.clone());
    expect_run(&api, "checking", "ONBOARDED=1");
    expect_run(&api, "checking", "ONBOARDED=1");
    api.expect(Method::Get, SENSORS, 200, json!({ "value": [sensor("s-new", "e7dc-abc123", "e7lab-abc123.internal", "running", "2026-12-21T00:00:00Z")] }));
    IdentitySensor.apply(&ctx).await.unwrap();
    assert_eq!(reminders(&journal).len(), 1);

    // A Dehydrate that does not end clean (the servers go, another delete is
    // refused) says it and keeps the reminder, so the Dehydrate that ends
    // clean says it again. Only that one closes it.
    servers(&journal);
    journal.set_step("abc123", identity::SENSOR_STEP, StepState::Done, "").unwrap();
    let other = "https://management.azure.com/subscriptions/22222222-2222-2222-2222-222222222222/resourceGroups/rg-e7lab-abc123?api-version=2021-04-01";
    journal.record("abc123", "resource-group", &Change::Created { label: "Resource group rg-e7lab-abc123".into(), delete_url: other.into(), purge_url: None }).unwrap();
    let api = FakeApi::lenient();
    api.expect(Method::Delete, "resourceGroups/rg-e7lab-abc123?", 403, json!({"error": {"code": "AuthorizationFailed", "message": "no access"}}))
        .expect(Method::Get, "resourceGroups/rg-e7lab-abc123?", 200, json!({"name": "rg-e7lab-abc123"}))
        .expect(Method::Get, "pricings/VirtualMachines", 200, on.clone());
    let report = dehydrate(&lab, &api, &journal, &[], |_| {}).await.unwrap();
    left_on(&report);
    assert_eq!(crate::engine::not_removed(&report), 1, "{:?}", report.residuals);
    assert_eq!(reminders(&journal).len(), 1, "not closed by a Dehydrate that is not clean");
    assert!(!journal.steps("abc123").unwrap().iter().any(|s| s.step_id == identity::SENSOR_STEP && s.message == "Undone by Dehydrate."), "the reminder is not something Dehydrate undid");
    let api = FakeApi::lenient();
    api.expect(Method::Get, "pricings/VirtualMachines", 200, on.clone());
    let report = dehydrate(&lab, &api, &journal, &[], |_| {}).await.unwrap();
    left_on(&report);
    assert_eq!(crate::engine::not_removed(&report), 0, "{:?}", report.residuals);
    assert!(journal.open_entries("abc123").unwrap().is_empty(), "the Dehydrate that ends the lab closes it");

    // Turned off since, as the line said: the next cleanup reads that,
    // says nothing and closes the reminder.
    let journal = Journal::in_memory().unwrap();
    journal.record("abc123", identity::SENSOR_STEP, &Change::Manual { label: identity::PLAN_REMINDER.into(), undo_hint: identity::PLAN_REMINDER_HINT.into(), portal_url: "https://portal.azure.com/".into() }).unwrap();
    let api = FakeApi::lenient();
    api.expect(Method::Get, "pricings/VirtualMachines", 200, json!({ "properties": { "pricingTier": "Free" } }));
    let report = dehydrate(&lab, &api, &journal, &[], |_| {}).await.unwrap();
    assert!(report.residuals.is_empty(), "{:?}", report.residuals);
    assert!(journal.open_entries("abc123").unwrap().is_empty());
    // While the lab's servers are still on record, they need the plan:
    // nothing is said, and the plan is not even read.
    let journal = Journal::in_memory().unwrap();
    journal.record("abc123", identity::SENSOR_STEP, &Change::Manual { label: identity::PLAN_REMINDER.into(), undo_hint: identity::PLAN_REMINDER_HINT.into(), portal_url: "https://portal.azure.com/".into() }).unwrap();
    servers(&journal);
    let api = FakeApi::lenient();
    assert!(identity::plan_left_on(&api, &journal, "abc123", &lab.subscription_id).await.unwrap().is_none());
    assert!(api.calls_matching(Method::Get, "pricings/VirtualMachines").is_empty());
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 2);
}

/// The check for what still costs money, which follows Save cost and
/// Dehydrate, writes one line to the lab's activity log for each thing it
/// says. With Defender for Servers left on for the subscription one of them
/// says so, as the result does, and none reads that nothing of the lab is
/// left that costs money.
#[tokio::test]
async fn the_billing_checks_log_line_names_defender_for_servers_left_on() {
    use crate::commands::dehydrate::billing_check;
    const NOTHING: &str = "Checked: nothing of this lab is left that costs money (deletions still in progress aside).";
    let lab = ad_lab();
    // What the check reads: the lab's Azure resources, then where Perception bills.
    let finds = |resources: Value| {
        let api = FakeApi::lenient();
        api.expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({ "data": resources })).expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({ "data": [] }));
        api
    };
    // Save cost with nothing of Active Directory left to remove, the plan still on.
    let journal = Journal::in_memory().unwrap();
    journal.record("abc123", identity::SENSOR_STEP, &Change::Manual { label: identity::PLAN_REMINDER.into(), undo_hint: identity::PLAN_REMINDER_HINT.into(), portal_url: "https://portal.azure.com/".into() }).unwrap();
    let api = FakeApi::lenient();
    api.expect(Method::Get, "pricings/VirtualMachines", 200, json!({ "properties": { "pricingTier": "Standard", "subPlan": "P1" } }));
    let mut report = crate::engine::remove_billable(&lab, &api, &journal, &[], |_| {}).await.unwrap();
    assert!(report.residuals.iter().any(|r| r.kind() == crate::engine::ResidualKind::LeftOn), "{:?}", report.residuals);
    let said = report.residuals.len();
    // Nothing of the lab is found: the one line is the reminder, not "nothing is left".
    let lines = billing_check(&lab, &finds(json!([])), &journal, &mut report, false).await;
    assert_eq!(lines, [identity::PLAN_LEFT_ON]);
    assert!(!lines.iter().any(|line| line.contains("nothing of this lab is left that costs money")), "{lines:?}");
    assert_eq!(report.residuals.len(), said, "the check found nothing to add: {:?}", report.residuals);
    // Something of the lab still costs money as well: a line for each, never the two joined into one.
    let group = json!([{ "id": format!("/subscriptions/{}/resourceGroups/rg-e7lab-abc123", lab.subscription_id), "name": "rg-e7lab-abc123", "type": "microsoft.resources/subscriptions/resourcegroups", "state": "Succeeded", "lab": "abc123" }]);
    let api = finds(group);
    api.expect(Method::Get, "resourceGroups/rg-e7lab-abc123?", 200, json!({ "properties": { "provisioningState": "Succeeded" } }));
    let lines = billing_check(&lab, &api, &journal, &mut report, false).await;
    assert_eq!(lines, ["Still costs money: Azure resource group (and everything in it) rg-e7lab-abc123", identity::PLAN_LEFT_ON]);
    // Each of them is an entry of its own in the lab's activity log: what follows Save cost and Dehydrate writes them one by one, never joined.
    let source = include_str!("../../commands/dehydrate.rs");
    let writes = &source[source.find("pub(crate) async fn nothing_billable_left(").expect("nothing_billable_left is in commands/dehydrate.rs")..];
    let writes = &writes[..writes.find("\n}").expect("the end of nothing_billable_left")];
    assert!(writes.contains("for line in billing_check(lab, api, journal, report, licenses_kept).await {") && writes.contains("activitylog::write(&lab.lab_id, \"undo\", \"\", &line);") && !writes.contains("join("), "each line of the billing check is written by itself: {writes}");
    // Without the reminder the same check says that nothing is left.
    let mut report = crate::engine::DehydrateReport { removed: vec![], residuals: vec![] };
    assert_eq!(billing_check(&lab, &finds(json!([])), &Journal::in_memory().unwrap(), &mut report, false).await, [NOTHING]);
    assert!(report.residuals.is_empty(), "{:?}", report.residuals);
}

/// With the subscription's package, the app onboards the servers that are
/// its own to onboard on the first look, and goes on once both are covered.
#[tokio::test]
async fn servers_the_app_onboards_itself_get_the_subscriptions_package() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", identity::MDE_KEY, "onboarded").unwrap();
    expect_running(&api, 1);
    expect_run(&api, "checking", "ONBOARDED=1");
    expect_run(&api, "checking", "ONBOARDED=0");
    api.expect(Method::Get, "mdeOnboardings/default", 200, json!({ "properties": { "onboardingPackageWindows": "UEsDBA==" } }));
    expect_run(&api, "onboarding", "ONBOARDED=1");
    expect_run(&api, "checking", "ONBOARDED=1");
    expect_run(&api, "checking", "ONBOARDED=1");
    api.expect(Method::Get, SENSORS, 200, json!({ "value": [sensor("s-new", "e7dc-abc123", "e7lab-abc123.internal", "running", "2026-12-21T00:00:00Z")] }));
    let lab = ad_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: identity::SENSOR_STEP };
    let message = IdentitySensor.apply(&ctx).await.unwrap();
    assert!(message.contains("Defender for Endpoint covers e7dc-abc123 and e7ws-abc123"), "{message}");
    let onboarded = run_bodies(&api, "onboarding");
    assert_eq!(onboarded.len(), 1, "only the server that was not covered");
    let sent = serde_json::to_string(&onboarded[0]).unwrap();
    assert!(sent.contains("UEsDBA=="), "{sent}");
}

/// Defender for Servers has 30 minutes from when the servers were built, not
/// from when the step starts: servers built longer ago are onboarded at the
/// first look, newer ones are waited for.
#[tokio::test]
async fn servers_built_a_while_ago_are_onboarded_without_waiting_again() {
    for (age, onboarded_by_app) in [(45, true), (5, false)] {
        let api = FakeApi::lenient();
        let journal = Journal::in_memory().unwrap();
        journal.set_output("abc123", identity::MDE_KEY, "servers").unwrap();
        expect_running(&api, 1);
        for role in ["dc", "ws"] {
            let mut vm = built_vm(role, "Standard_D2as_v6");
            vm["properties"]["timeCreated"] = json!((chrono::Utc::now() - chrono::Duration::minutes(age)).to_rfc3339());
            api.expect(Method::Get, &format!("virtualMachines/vm-e7lab-abc123-{role}?"), 200, vm);
        }
        expect_run(&api, "checking", "ONBOARDED=0");
        expect_run(&api, "checking", "ONBOARDED=1");
        api.expect(Method::Get, "mdeOnboardings/default", 200, json!({ "properties": { "onboardingPackageWindows": "UEsDBA==" } }));
        expect_run(&api, "onboarding", "ONBOARDED=1");
        expect_run(&api, "checking", "ONBOARDED=1");
        expect_run(&api, "checking", "ONBOARDED=1");
        api.expect(Method::Get, SENSORS, 200, json!({ "value": [sensor("s-new", "e7dc-abc123", "e7lab-abc123.internal", "running", "2026-12-21T00:00:00Z")] }));
        let lab = ad_lab();
        let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: identity::SENSOR_STEP };
        IdentitySensor.apply(&ctx).await.unwrap();
        assert_eq!(!run_bodies(&api, "onboarding").is_empty(), onboarded_by_app, "built {age} minutes ago");
    }
}

/// A server whose Defender service is still starting refuses the onboarding
/// script (exit code 15): the step tries again instead of ending the run, and
/// a run that continues it does not wait for Defender for Servers again.
#[tokio::test]
async fn an_onboarding_script_that_fails_is_tried_again() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", identity::MDE_KEY, "subscription:Plan 2").unwrap();
    journal.set_output("abc123", identity::MDE_OWN_KEY, "1").unwrap();
    expect_running(&api, 1);
    api.expect(Method::Get, "mdeOnboardings/default", 200, json!({ "properties": { "onboardingPackageWindows": "UEsDBA==" } }));
    expect_run(&api, "checking", "ONBOARDED=1");
    expect_run(&api, "checking", "ONBOARDED=0");
    expect_run(&api, "onboarding", "SCRIPT=15\nSENSE=StartPending\nONBOARDED=0");
    expect_run(&api, "checking", "ONBOARDED=1");
    expect_run(&api, "checking", "ONBOARDED=1");
    api.expect(Method::Get, SENSORS, 200, json!({ "value": [sensor("s-new", "e7dc-abc123", "e7lab-abc123.internal", "running", "2026-12-21T00:00:00Z")] }));
    let lab = ad_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: identity::SENSOR_STEP };
    let message = IdentitySensor.apply(&ctx).await.unwrap();
    assert!(message.contains("Defender for Endpoint covers e7dc-abc123 and e7ws-abc123"), "{message}");
    assert_eq!(run_bodies(&api, "onboarding").len(), 1);
}

/// Without the sensor permission, the step asks for Set up this tenant again
/// (or the portal) instead of failing.
#[tokio::test]
async fn without_the_sensor_permission_the_step_says_how_to_add_it() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    expect_endpoint_ready(&api);
    api.expect(Method::Get, SENSORS, 403, json!({ "error": { "code": "Forbidden", "message": "Missing scope" } }));
    let lab = ad_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: identity::SENSOR_STEP };
    let error = IdentitySensor.apply(&ctx).await.unwrap_err();
    assert!(error.starts_with(NEEDS_PORTAL) && error.contains("Set up this tenant again") && error.contains("e7dc-abc123"), "{error}");
    assert!(api.calls_matching(Method::Post, "activate").is_empty());

    // Before the domain is made, or without the permission, it waits rather than fails.
    let api = FakeApi::lenient();
    assert!(matches!(IdentitySensor.inspect(&StepCtx { api: &api, ..ctx }).await.unwrap(), Inspection::Needed { .. }));
    journal.set_step("abc123", identity::DOMAIN_STEP, StepState::Done, "").unwrap();
    api.expect(Method::Get, SENSORS, 403, json!({ "error": { "code": "Forbidden", "message": "Missing scope" } }));
    assert!(matches!(IdentitySensor.inspect(&StepCtx { api: &api, ..ctx }).await.unwrap().settled(false), Ok(Inspection::Needed { .. })));
    api.expect(Method::Get, SENSORS, 200, json!({ "value": [sensor("s-new", "e7dc-abc123", "e7lab-abc123.internal", "running", "2026-12-21T00:00:00Z")] }));
    match IdentitySensor.inspect(&StepCtx { api: &api, ..ctx }).await.unwrap() {
        Inspection::Done { evidence } => assert_eq!(evidence, "Defender for Identity's sensor runs on e7dc-abc123 and is healthy."),
        other => panic!("{other:?}"),
    }
}

const REFUSED: u16 = 401;
const SENSOR_SCOPE: &str = "SecurityIdentitiesSensors.ReadWrite.All";

fn refused() -> Value {
    json!({ "error": { "code": "UnknownError", "message": "" } })
}

/// The domain controller as Azure shows it, with the time it was made.
fn expect_dc_made(api: &FakeApi) {
    let mut vm = built_vm("vm-dc-id", "Standard_D2as_v6");
    vm["properties"]["timeCreated"] = json!("2026-12-21T14:03:10.1234567+09:00");
    api.expect(Method::Get, "virtualMachines/vm-e7lab-abc123-dc?", 200, vm);
}

fn expect_activity(api: &FakeApi, count: i64) {
    api.expect(Method::Post, "security/runHuntingQuery", 200, json!({ "results": [{ "Count": count, "Last": "2026-12-21T06:40:00Z" }] }));
}

/// Graph refuses Defender for Identity's sensor API in some tenants although
/// the lab app has the permission (seen live: 401 to every endpoint). The
/// step asks for Activate in the portal, and sees the sensor run from the
/// activity Defender for Identity records on the domain controller.
#[tokio::test]
async fn when_graph_refuses_the_sensor_api_the_portal_activates_and_the_activity_tells() {
    let api = FakeApi::lenient();
    api.grant(SENSOR_SCOPE);
    let journal = Journal::in_memory().unwrap();
    expect_endpoint_ready(&api);
    api.expect(Method::Get, SENSORS, REFUSED, refused());
    expect_dc_made(&api);
    expect_activity(&api, 0);
    let lab = ad_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: identity::SENSOR_STEP };
    let error = IdentitySensor.apply(&ctx).await.unwrap_err();
    assert!(error.starts_with(NEEDS_PORTAL) && error.contains("refuses") && error.contains("select e7dc-abc123 and choose Activate"), "{error}");
    assert!(!error.contains("Set up this tenant again"), "the permission is there: {error}");
    assert!(api.calls_matching(Method::Post, "activate").is_empty());
    let query = api.calls_matching(Method::Post, "runHuntingQuery")[0].clone().unwrap()["Query"].as_str().unwrap().to_owned();
    assert!(query.contains("Timestamp > datetime(2026-12-21T05:03:10Z)"), "only since this domain controller was made: {query}");
    assert!(query.contains("startswith \"e7dc-abc123\""), "{query}");
    assert!(journal.output("abc123", identity::SENSOR_ID_KEY).unwrap().is_none());

    // Activated in the portal: the activity shows it runs.
    let api = FakeApi::lenient();
    expect_endpoint_ready(&api);
    api.expect(Method::Get, SENSORS, REFUSED, refused());
    expect_dc_made(&api);
    expect_activity(&api, 12);
    let message = IdentitySensor.apply(&StepCtx { api: &api, ..ctx }).await.unwrap();
    assert!(message.contains("Defender for Identity records activity on e7dc-abc123, so its sensor runs"), "{message}");
    assert_eq!(journal.output("abc123", identity::SENSOR_ID_KEY).unwrap().as_deref(), Some(identity::SENSOR_SEEN_BY_ACTIVITY));
}

/// Check now: with the API refused, the activity says whether the sensor runs.
#[tokio::test]
async fn check_now_sees_the_sensor_from_its_activity_when_graph_refuses() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", identity::DOMAIN_STEP, StepState::Done, "").unwrap();
    let lab = ad_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: identity::SENSOR_STEP };
    api.expect(Method::Get, SENSORS, REFUSED, refused());
    expect_dc_made(&api);
    expect_activity(&api, 0);
    assert!(matches!(IdentitySensor.inspect(&ctx).await.unwrap().settled(false), Ok(Inspection::Needed { .. })));

    let api = FakeApi::lenient();
    api.expect(Method::Get, SENSORS, REFUSED, refused());
    expect_dc_made(&api);
    // Advanced hunting gives numbers as text too.
    api.expect(Method::Post, "security/runHuntingQuery", 200, json!({ "results": [{ "Count": "3", "Last": "2026-12-21T06:40:00Z" }] }));
    let ctx = StepCtx { api: &api, ..ctx };
    match IdentitySensor.inspect(&ctx).await.unwrap() {
        Inspection::Done { evidence } => assert!(evidence.contains("records activity on e7dc-abc123") && evidence.contains("Settings > Identities > Sensors"), "{evidence}"),
        other => panic!("{other:?}"),
    }
    api.expect(Method::Get, SENSORS, REFUSED, refused());
    IdentitySensor.found_done(&ctx, "").await.unwrap();
    assert_eq!(journal.output("abc123", identity::SENSOR_ID_KEY).unwrap().as_deref(), Some(identity::SENSOR_SEEN_BY_ACTIVITY));

    // Hunting refused too: it waits rather than fails.
    let api = FakeApi::lenient();
    api.expect(Method::Get, SENSORS, REFUSED, refused());
    api.expect(Method::Post, "security/runHuntingQuery", 403, json!({ "error": { "code": "Forbidden", "message": "" } }));
    let found = IdentitySensor.inspect(&StepCtx { api: &api, ..ctx }).await.unwrap();
    assert!(matches!(found.clone().settled(false), Ok(Inspection::Needed { .. })));
    // Built before, it stays built: nothing could be read, and nothing says it changed.
    assert!(found.settled(true).unwrap_err().contains("Settings > Identities > Sensors"));
}

/// The sensor as Graph listed it on a real lab while its server was off: a
/// step done before stays done, and nothing asks to start the server.
#[tokio::test]
async fn a_domain_controller_that_is_switched_off_is_not_a_changed_sensor() {
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", identity::DOMAIN_STEP, StepState::Done, "").unwrap();
    let lab = ad_lab();
    let silent = |service: &str| {
        let mut s = sensor("s1", "e7dc-abc123", "e7lab-abc123.internal", service, "2026-12-25T00:00:00Z");
        s["deploymentStatus"] = json!("disconnected");
        s["healthStatus"] = json!("notHealthyMedium");
        json!({ "value": [s] })
    };
    let look = |sensors: Option<Value>, power: &str| {
        let api = FakeApi::lenient();
        match sensors {
            Some(sensors) => {
                api.expect(Method::Get, SENSORS, 200, sensors);
            }
            None => {
                api.expect(Method::Get, SENSORS, REFUSED, refused());
                expect_dc_made(&api);
                expect_activity(&api, 0);
            }
        }
        api.expect(Method::Get, "vm-e7lab-abc123-dc/instanceView?", 200, json!({ "statuses": [{ "code": "ProvisioningState/succeeded" }, { "code": format!("PowerState/{power}") }] }));
        api
    };
    let inspect = |api: FakeApi| {
        let (lab, journal) = (&lab, &journal);
        async move { IdentitySensor.inspect(&StepCtx { lab, api: &api, journal, step_id: identity::SENSOR_STEP }).await.unwrap() }
    };
    // Never done: still to do, whatever the server is doing.
    assert!(matches!(inspect(look(Some(silent("unknown")), "deallocated")).await.settled(false), Ok(Inspection::Needed { .. })));

    journal.set_step("abc123", identity::SENSOR_STEP, StepState::Done, "").unwrap();
    for sensors in [Some(silent("unknown")), Some(silent("stopped")), None] {
        for power in ["deallocated", "stopped", "deallocating"] {
            match inspect(look(sensors.clone(), power)).await {
                Inspection::Done { evidence } => assert!(evidence.contains("vm-e7lab-abc123-dc is switched off now") && evidence.contains("Azure portal"), "{evidence}"),
                other => panic!("{power}: {other:?}"),
            }
        }
    }
    // Just started: the sensor has not reported yet, which is not a change either.
    assert!(inspect(look(Some(silent("unknown")), "running")).await.settled(true).unwrap_err().contains("e7dc-abc123"));
    // The server runs and the sensor does not, or no sensor is there: that is a change.
    assert!(matches!(inspect(look(Some(silent("stopped")), "running")).await, Inspection::Needed { .. }));
    assert!(matches!(inspect(look(Some(json!({ "value": [] })), "deallocated")).await, Inspection::Needed { .. }));
}

// ---------------------------------------------------------------- the signals

const SIGNALS_OUTPUT: &str = "DONE=account-enumeration 20\nDONE=samr\nDONE=ldap 4\nSKIPPED=password-spray: lockout threshold 3\nDONE=honeytoken-sign-in";

#[test]
fn the_signals_scripts_lines_become_whole_sentences() {
    assert_eq!(identity::signal_sentences("SKIPPED=samr: Access is denied. (net user /domain answered 2)").1, vec!["The SAMR queries did not reach the domain controller: the activity log says why."]);
    let (went, skipped) = identity::signal_sentences(SIGNALS_OUTPUT);
    assert_eq!(went.len(), 4);
    assert!(went.iter().all(|s| s.ends_with('.')));
    assert_eq!(skipped, vec!["The password spray was skipped: the domain's account lockout threshold could not be read as safe."]);
    assert_eq!(identity::signal_sentences("DONE=something-new\nSKIPPED=other: why").1, vec!["One identity signal did not run: the activity log says which and why."]);
}

/// The signals run on the member server as the lab employee, with a
/// password made for that run and changed again right after.
#[tokio::test]
async fn the_signals_run_as_the_employee_with_a_password_used_once() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    crate::scenario_prepare(&journal, "abc123", "identity-signals").unwrap();
    expect_running(&api, 1);
    expect_run(&api, "preparing", "");
    expect_run(&api, "sending", SIGNALS_OUTPUT);
    expect_run(&api, "preparing", "");
    let lab = ad_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: identity::SIGNALS_STEP };
    let message = IdentitySignals.apply(&ctx).await.unwrap();
    assert!(message.contains("SAMR") && message.contains("Recommended test mode"), "{message}");

    let passwords: Vec<String> = run_bodies(&api, "preparing").iter().map(|b| named(&b["properties"]["protectedParameters"], "NewPassword").unwrap().to_owned()).collect();
    assert!(passwords.len() == 2 && passwords[0] != passwords[1], "changed again after the run");
    let sending = &run_bodies(&api, "sending")[0]["properties"];
    assert_eq!(sending["runAsUser"], r"E7LABABC123\e7lab-employee");
    assert_eq!(sending["runAsPassword"], passwords[0].as_str());
    assert_eq!(named(&sending["parameters"], "DcName"), Some("e7dc-abc123.e7lab-abc123.internal"));
    assert_eq!(named(&sending["parameters"], "Spray").map(|s| s.split(',').count()), Some(10));
    assert!(!sending["parameters"].to_string().contains(&passwords[0]));
    // Every call to the domain controller names the employee: Azure's run-as process may have no network sign-in.
    assert_eq!(named(&sending["parameters"], "Employee"), Some(r"E7LABABC123\e7lab-employee"));
    assert_eq!(named(&sending["protectedParameters"], "EmployeePassword"), Some(passwords[0].as_str()));

    let output = |key: &str| journal.output("abc123", key).unwrap();
    assert!(output(identity::SIGNALS_SENT).is_some_and(|s| s.contains("decoy account (a honeytoken)")));
    assert_eq!(output(identity::SIGNALS_PROBLEMS).as_deref(), Some("The password spray was skipped: the domain's account lockout threshold could not be read as safe."));
    assert!(output(identity::SIGNALS_AT).is_some() && output(identity::SEND_AGAIN).is_none());
    for key in [identity::SIGNALS_SENT, identity::SIGNALS_PROBLEMS] {
        assert!(passwords.iter().all(|p| !output(key).unwrap_or_default().contains(p.as_str())));
    }
    match IdentitySignals.inspect(&ctx).await.unwrap() {
        Inspection::Done { evidence } => assert!(evidence.contains("Part of that set did not go out"), "{evidence}"),
        other => panic!("{other:?}"),
    }
}

/// Azure could not run the script as the employee: it runs as SYSTEM, with
/// the employee's account given to the LDAP queries as a protected parameter.
#[tokio::test]
async fn signals_azure_cannot_run_as_the_employee_run_as_system() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    expect_running(&api, 1);
    expect_run(&api, "preparing", "");
    api.expect(Method::Put, "runCommands/e7lab-sending", 201, json!({}))
        .expect(Method::Get, "runCommands/e7lab-sending", 200, json!({ "properties": { "instanceView": { "executionState": "Failed", "exitCode": 1, "output": "", "error": "The user name or password is incorrect." } } }))
        .expect(Method::Put, "runCommands/e7lab-sending", 201, json!({}))
        .expect(Method::Get, "runCommands/e7lab-sending", 200, run_result("DONE=samr"));
    expect_run(&api, "preparing", "");
    let lab = ad_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: identity::SIGNALS_STEP };
    IdentitySignals.apply(&ctx).await.unwrap();
    let tries = run_bodies(&api, "sending");
    assert_eq!(tries.len(), 2);
    let second = &tries[1]["properties"];
    assert!(second.get("runAsUser").is_none());
    assert_eq!(named(&second["parameters"], "Employee"), Some(r"E7LABABC123\e7lab-employee"));
    assert_eq!(named(&second["protectedParameters"], "EmployeePassword"), tries[0]["properties"]["runAsPassword"].as_str());
    assert!(journal.output("abc123", identity::SIGNALS_PROBLEMS).unwrap().is_none());
}

// ---------------------------------------------------------------- the scenarios page

fn watched(journal: &Journal) {
    for step in ["perception-agents", identity::SERVERS_STEP, identity::DOMAIN_STEP, identity::SENSOR_STEP] {
        journal.set_step("abc123", step, StepState::Done, "").unwrap();
    }
}

/// With the lab's Active Directory on, the alert, posture and identity
/// playbooks take what it gives, with or without the cloud scenario.
#[test]
fn the_playbooks_take_what_the_lab_domain_gives() {
    let journal = Journal::in_memory().unwrap();
    let options = ad_lab().options;
    let get = |v: &scenario_view::ScenarioView, name: &str| v.playbooks.iter().find(|p| p.name == name).cloned().unwrap();
    journal.set_step("abc123", "perception-agents", StepState::Done, "").unwrap();
    let view = scenario_view::view(&journal, "abc123", "sub-1", &options).unwrap();
    let paths = get(&view, scenario_view::IDENTITY_PATHS);
    assert_eq!(paths.state, "waiting");
    assert!(paths.how.starts_with("Waits for Active Directory and Defender for Identity on Hydrate"), "{}", paths.how);
    assert!(get(&view, scenario_view::TRIAGE).how.starts_with("Waits for Active Directory and Defender for Identity on Hydrate"));
    assert!(view.identity.as_ref().is_some_and(|i| !i.watched && i.domain == "e7lab-abc123.internal"));

    watched(&journal);
    let view = scenario_view::view(&journal, "abc123", "sub-1", &options).unwrap();
    assert_eq!(get(&view, scenario_view::IDENTITY_PATHS).state, "ready");
    assert!(get(&view, scenario_view::IDENTITY_PATHS).how.contains("member server e7ws-abc123 trusted for unconstrained delegation"));
    assert_eq!(get(&view, scenario_view::POSTURE).state, "ready");
    assert!(get(&view, scenario_view::EXPOSURES).how.starts_with("Choose recommendations about domain e7lab-abc123.internal"));
    assert_eq!(get(&view, scenario_view::TRIAGE).state, "waiting", "no alert before the signals");

    journal.set_output("abc123", identity::SIGNALS_AT, "2026-12-21 13:00").unwrap();
    journal.set_output("abc123", identity::SIGNALS_SENT, "Listed the domain's users.").unwrap();
    let view = scenario_view::view(&journal, "abc123", "sub-1", &options).unwrap();
    let triage = get(&view, scenario_view::TRIAGE);
    assert_eq!(triage.state, "ready");
    assert!(triage.how.starts_with("Choose an alert Defender for Identity raised about domain e7lab-abc123.internal"), "{}", triage.how);
    assert!(get(&view, scenario_view::INVESTIGATE).how.starts_with("Choose the incident Defender made from an alert Defender for Identity raised"));
    assert!(view.playbooks.iter().all(|p| p.how.ends_with('.')), "whole sentences the window translates");
    let lines = scenario_view::view_lines(&view);
    assert!(lines.iter().any(|l| l.starts_with("IDENTITY domain e7lab-abc123.internal (E7LABABC123)")), "{lines:?}");
    assert!(lines.iter().any(|l| l.starts_with("SENSOR   DONE")));
    assert!(view.identity.as_ref().unwrap().queries.iter().any(|q| q.text.contains("Microsoft Defender for Identity")));

    // With the cloud scenario's alerts too, both are offered.
    let mut both = options.clone();
    both.perception_scenarios = true;
    journal.set_output("abc123", scenarios::SIGNALS_AT, "2026-12-21 12:00").unwrap();
    let view = scenario_view::view(&journal, "abc123", "sub-1", &both).unwrap();
    assert!(get(&view, scenario_view::TRIAGE).how.contains("Or choose an alert Defender for Identity raised about domain e7lab-abc123.internal"));

    // Off: the page has no Active Directory part, and the playbook says how to get one.
    let view = scenario_view::view(&journal, "abc123", "sub-1", &lab().options).unwrap();
    assert!(view.identity.is_none());
    assert!(get(&view, scenario_view::IDENTITY_PATHS).how.starts_with("Turn on Active Directory and Defender for Identity in Lab options"));
}

#[test]
fn the_domain_actions_need_the_option_and_run_their_own_steps() {
    assert!(crate::scenario_allowed(Some(&lab().options), "identity-signals").is_err());
    assert!(crate::scenario_allowed(Some(&lab().options), "identity-reset").is_err());
    assert!(crate::scenario_allowed(Some(&ad_lab().options), "identity-signals").is_ok());
    assert!(crate::scenario_allowed(Some(&ad_lab().options), "signals").is_err(), "the cloud scenario's still need Perception scenarios");
    assert_eq!(crate::scenario_step("identity-signals").unwrap(), identity::SIGNALS_STEP);
    assert_eq!(crate::scenario_step("identity-reset").unwrap(), identity::DOMAIN_STEP);
    let journal = Journal::in_memory().unwrap();
    crate::scenario_prepare(&journal, "abc123", "identity-signals").unwrap();
    crate::scenario_prepare(&journal, "abc123", "identity-reset").unwrap();
    assert!(journal.output("abc123", identity::SEND_AGAIN).unwrap().is_some() && journal.output("abc123", identity::RESET).unwrap().is_some());
    assert!(journal.output("abc123", scenarios::SEND_AGAIN).unwrap().is_none(), "not the cloud scenario's");
}

// ---------------------------------------------------------------- Save cost and Dehydrate

fn record_built(journal: &Journal) {
    let url = format!("https://management.azure.com/subscriptions/{SUB}/{RG}api-version=2021-04-01");
    journal.record("abc123", identity::SERVERS_STEP, &Change::Created { label: "Active Directory resource group rg-e7lab-abc123-identity".into(), delete_url: url, purge_url: None }).unwrap();
    for step in identity::STEPS {
        journal.set_step("abc123", step, StepState::Done, "").unwrap();
    }
    journal.set_output("abc123", identity::SENSOR_ID_KEY, "sensor-1").unwrap();
    journal.set_output("abc123", identity::DOMAIN_FOR_KEY, "vm-dc-id|vm-ws-id").unwrap();
    journal.set_output("abc123", identity::SIGNALS_AT, "2026-12-21 13:00").unwrap();
    journal.set_output("abc123", identity::WEAKNESSES_KEY, "unused-admin").unwrap();
}

/// Dehydrate deletes the group with both servers, then Defender for
/// Identity's record of the sensor, and names the device records Defender
/// for Endpoint keeps.
#[tokio::test]
async fn dehydrate_removes_the_domain_and_the_sensor_record() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    record_built(&journal);
    let report = dehydrate(&ad_lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(api.calls_matching(Method::Delete, RG).len(), 1);
    assert_eq!(api.calls_matching(Method::Delete, "identities/sensors/sensor-1").len(), 1);
    assert!(report.removed.iter().any(|r| r == "Defender for Identity sensor record of e7dc-abc123"), "{:?}", report.removed);
    let devices = report.residuals.iter().find(|r| r.label.starts_with("Defender for Endpoint device records of e7dc-abc123")).expect("named");
    assert_eq!(devices.kind(), super::ResidualKind::Note, "costs nothing, not a failure");
    assert!(journal.open_entries("abc123").unwrap().is_empty());
    assert!(journal.output("abc123", identity::SENSOR_ID_KEY).unwrap().is_none());
}

/// Servers this computer's record does not hold (the lab was continued
/// here) are not gone because the record is empty: while Azure still has
/// their group, Save cost leaves the running domain controller's sensor.
#[tokio::test]
async fn the_sensor_record_stays_while_the_servers_are_still_in_azure() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    for step in identity::STEPS {
        journal.set_step("abc123", step, StepState::Done, "").unwrap();
    }
    journal.set_output("abc123", identity::SENSOR_ID_KEY, "sensor-1").unwrap();
    // The group could not be recorded beforehand (not read), and it is still there.
    api.expect(Method::Get, RG, 200, json!({"tags": {"e7lab": "abc123"}, "properties": {"provisioningState": "Succeeded"}}));
    let report = crate::engine::remove_billable(&ad_lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert!(api.calls_matching(Method::Delete, "identities/sensors").is_empty(), "the domain controller still runs");
    assert_eq!(journal.output("abc123", identity::SENSOR_ID_KEY).unwrap().as_deref(), Some("sensor-1"));
    // Said, with Save cost's own button: servers that still run are not passed over in silence.
    let left = report.residuals.iter().find(|r| r.label == "Active Directory resource group rg-e7lab-abc123-identity").expect("named");
    assert_eq!(left.kind(), super::ResidualKind::Failed, "{left:?}");
    assert!(left.reason.starts_with("Not removed: it is still in Azure") && left.reason.ends_with("Choose Save cost again."), "{}", left.reason);
    // Once Azure no longer has the group, the record goes.
    crate::engine::remove_billable(&ad_lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(api.calls_matching(Method::Delete, "identities/sensors/sensor-1").len(), 1);
}

/// The group's own delete went through, but Azure cannot be read right after
/// it: the sensor record is not deleted on a guess, the result says the group
/// was not read, and the Dehydrate is not Clean, so the note of the sensor is
/// still there for the next one.
#[tokio::test]
async fn a_group_that_cannot_be_read_after_its_delete_leaves_the_dehydrate_not_confirmed_clean() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    for step in identity::STEPS {
        journal.set_step("abc123", step, StepState::Done, "").unwrap();
    }
    journal.set_output("abc123", identity::SENSOR_ID_KEY, "sensor-1").unwrap();
    let mut report = super::DehydrateReport { removed: vec![], residuals: vec![] };
    api.expect(Method::Get, RG, 503, json!({"error": {"code": "ServiceUnavailable", "message": "The service is unavailable."}}));
    teardown::identity_gone(&ad_lab(), &api, &journal, &mut report, "Choose Dehydrate lab again.").await.unwrap();
    assert!(api.calls_matching(Method::Delete, "identities/sensors").is_empty(), "not deleted on a guess");
    let unread = report.residuals.iter().find(|r| r.label == "Could not check: Active Directory resource group rg-e7lab-abc123-identity").expect("named");
    assert_eq!(unread.kind(), super::ResidualKind::Unknown);
    assert!(unread.reason.starts_with("Not read (") && unread.reason.ends_with("Choose Dehydrate lab again."), "{}", unread.reason);
    assert_eq!(super::not_searched(&report), 1, "a place that was not read: Not confirmed clean");
    assert_eq!(super::not_removed(&report), 1, "Remove tenant setup waits for it");
    assert_eq!(journal.output("abc123", identity::SENSOR_ID_KEY).unwrap().as_deref(), Some("sensor-1"), "kept for the next Dehydrate");
    // The servers may still be in Azure, so the command line does not end as if nothing billable were left.
    let said = crate::cli::headlines("dehydrate", &serde_json::to_value(&report).unwrap()).unwrap_err();
    assert_eq!(said, "Could not check whether anything still costs money. Could not search every place that may hold the lab's objects.");

    // A line about the group that is already there (its delete failed) is not said twice.
    let mut report = super::DehydrateReport { removed: vec![], residuals: vec![super::Residual { label: "Active Directory resource group rg-e7lab-abc123-identity".into(), reason: "Azure refused the delete.".into(), portal_url: None }] };
    api.expect(Method::Get, RG, 200, json!({"properties": {"provisioningState": "Succeeded"}}));
    teardown::identity_gone(&ad_lab(), &api, &journal, &mut report, "Choose Dehydrate lab again.").await.unwrap();
    assert_eq!(report.residuals.len(), 1, "{:?}", report.residuals);

    // Advice that comes with Azure's answer names the running cleanup's
    // button, as the line's last sentence does: never Continue hydrating,
    // which would build again what the cleanup removes.
    for (again, button) in [("Choose Dehydrate lab again.", "Dehydrate lab again"), ("Choose Save cost again.", "Save cost again"), ("Choose Remove Active Directory again.", "Remove Active Directory again")] {
        let mut report = super::DehydrateReport { removed: vec![], residuals: vec![] };
        api.expect(Method::Get, RG, 429, json!({"error": {"code": "TooManyRequests", "message": "Too many requests."}}));
        teardown::identity_gone(&ad_lab(), &api, &journal, &mut report, again).await.unwrap();
        assert_eq!(report.residuals.len(), 1, "{:?}", report.residuals);
        assert_eq!(
            report.residuals[0].reason,
            format!("Not read (Microsoft is throttling requests to this tenant (429): wait a few minutes, then choose {button}), so the app did not delete Defender for Identity's record of the sensor: it stays while the lab's servers may still be in Azure. {again}")
        );
        assert!(!report.residuals[0].reason.contains("Continue hydrating"));
    }
    assert!(api.calls_matching(Method::Delete, "identities/sensors").is_empty(), "still not deleted on a guess");

    // Read, and gone: the sensor record is deleted as before.
    let mut report = super::DehydrateReport { removed: vec![], residuals: vec![] };
    teardown::identity_gone(&ad_lab(), &api, &journal, &mut report, "Choose Dehydrate lab again.").await.unwrap();
    assert_eq!(api.calls_matching(Method::Delete, "identities/sensors/sensor-1").len(), 1);
}

/// A sensor record Graph would not delete is a portal to-do, not a failure.
#[tokio::test]
async fn a_sensor_record_graph_keeps_is_left_to_the_portal() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    record_built(&journal);
    api.expect(Method::Delete, "identities/sensors/sensor-1", 400, json!({ "error": { "code": "BadRequest", "message": "Sensor is busy" } }));
    let report = dehydrate(&ad_lab(), &api, &journal, &[], |_| {}).await.unwrap();
    let left = report.residuals.iter().find(|r| r.label == "Defender for Identity sensor record of e7dc-abc123").expect("named");
    assert_eq!(left.kind(), super::ResidualKind::Portal);
    assert_eq!(left.portal_url.as_deref(), Some(identity::SENSORS_PORTAL));
}

/// A sensor Graph never showed: Dehydrate looks for it once more, and
/// otherwise names its record as a portal to-do.
#[tokio::test]
async fn a_sensor_graph_never_showed_is_looked_up_or_left_to_the_portal() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    record_built(&journal);
    journal.set_output("abc123", identity::SENSOR_ID_KEY, identity::SENSOR_SEEN_BY_ACTIVITY).unwrap();
    api.expect(Method::Get, SENSORS, REFUSED, refused());
    let report = dehydrate(&ad_lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert!(api.calls_matching(Method::Delete, SENSORS).is_empty());
    let left = report.residuals.iter().find(|r| r.label == "Defender for Identity sensor record of e7dc-abc123").expect("named");
    assert_eq!(left.kind(), super::ResidualKind::Portal);
    assert!(report.residuals.iter().any(|r| r.label.starts_with("Defender for Endpoint device records of e7dc-abc123")));
    assert!(journal.output("abc123", identity::SENSOR_ID_KEY).unwrap().is_none());

    // Graph shows it by now: deleted as usual.
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    record_built(&journal);
    journal.set_output("abc123", identity::SENSOR_ID_KEY, identity::SENSOR_SEEN_BY_ACTIVITY).unwrap();
    api.expect(Method::Get, SENSORS, 200, json!({ "value": [sensor("s-7", "e7dc-abc123", "e7lab-abc123.internal", "disconnected", "2026-12-21T00:00:00Z")] }));
    let report = dehydrate(&ad_lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(api.calls_matching(Method::Delete, "identities/sensors/s-7").len(), 1);
    assert!(report.removed.iter().any(|r| r == "Defender for Identity sensor record of e7dc-abc123"), "{:?}", report.removed);
}

/// While the servers stay (Dehydrate stopped before them), their sensor stays too.
#[tokio::test]
async fn the_sensor_record_stays_while_the_servers_do() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    record_built(&journal);
    let (removed, left) = identity::after_dehydrate(&api, &journal, "abc123", "Choose Dehydrate lab again.").await.unwrap();
    assert!(removed.is_empty() && left.is_empty());
    assert!(api.calls.lock().unwrap().is_empty());
}

/// Save cost removes the servers; the domain, the sensor and the signals are
/// done again on the next Hydrate.
#[tokio::test]
async fn save_cost_removes_the_servers_and_the_domain_is_made_again_later() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    record_built(&journal);
    let report = remove_billable(&ad_lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(api.calls_matching(Method::Delete, RG).len(), 1);
    assert!(report.removed.iter().any(|r| r == "Defender for Identity sensor record of e7dc-abc123"), "{:?}", report.removed);
    for step in identity::STEPS {
        assert_eq!(journal.step_state("abc123", step).unwrap(), StepState::Pending, "{step}");
    }
    for key in [identity::DOMAIN_FOR_KEY, identity::SIGNALS_AT, identity::WEAKNESSES_KEY, identity::SENSOR_ID_KEY] {
        assert!(journal.output("abc123", key).unwrap().is_none(), "{key}");
    }
}

/// Remove Active Directory deletes the domain's group and the sensor
/// record, and nothing else of the lab: the lab's own group, its VM and the
/// steps built for it stay. Every Active Directory step starts over.
#[tokio::test]
async fn remove_active_directory_deletes_only_the_domain() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    record_built(&journal);
    let lab_rg = format!("https://management.azure.com/subscriptions/{SUB}/resourcegroups/rg-e7lab-abc123?api-version=2021-04-01");
    journal.record("abc123", "resource-group", &Change::Created { label: "Resource group rg-e7lab-abc123".into(), delete_url: lab_rg, purge_url: None }).unwrap();
    journal.set_step("abc123", "session-host", StepState::Done, "Built.").unwrap();
    journal.set_step("abc123", identity::SENSOR_STEP, StepState::WaitingForUser, "Activate it in the portal.").unwrap();
    let mut progress = vec![];
    let report = crate::engine::remove_identity(&ad_lab(), &api, &journal, |m| progress.push(m)).await.unwrap();
    assert_eq!(api.calls_matching(Method::Delete, RG).len(), 1);
    assert_eq!(api.calls_matching(Method::Delete, "identities/sensors/sensor-1").len(), 1);
    assert_eq!(api.calls_matching(Method::Delete, "").len(), 2, "nothing else is deleted");
    assert!(report.removed.iter().any(|r| r == "Active Directory resource group rg-e7lab-abc123-identity"), "{:?}", report.removed);
    assert!(report.removed.iter().any(|r| r == "Defender for Identity sensor record of e7dc-abc123"), "{:?}", report.removed);
    assert!(progress.iter().any(|m| m.starts_with("Removing Active Directory resource group")), "{progress:?}");
    // The rest of the lab is as it was.
    let open: Vec<String> = journal.open_entries("abc123").unwrap().into_iter().map(|e| e.step_id).collect();
    assert_eq!(open, vec!["resource-group".to_string()]);
    assert_eq!(journal.step_state("abc123", "session-host").unwrap(), StepState::Done);
    for step in identity::STEPS {
        assert_eq!(journal.step_state("abc123", step).unwrap(), StepState::Pending, "{step}");
    }
    for key in [identity::DOMAIN_FOR_KEY, identity::SIGNALS_AT, identity::WEAKNESSES_KEY, identity::SENSOR_ID_KEY] {
        assert!(journal.output("abc123", key).unwrap().is_none(), "{key}");
    }
    // Nothing of it left to remove.
    assert_eq!(identity::removal(&journal, "abc123").unwrap(), None);
}

/// Built on another computer: Remove Active Directory finds the domain's
/// group by its name and the lab's tag, and leaves a group that only shares
/// the name.
#[tokio::test]
async fn remove_active_directory_finds_the_group_built_elsewhere() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, RG, 200, json!({ "name": "rg-e7lab-abc123-identity", "tags": { "e7lab": "abc123", "e7lab-identity": "lab" } }));
    let report = crate::engine::remove_identity(&ad_lab(), &api, &journal, |_| {}).await.unwrap();
    assert_eq!(api.calls_matching(Method::Delete, RG).len(), 1);
    assert!(report.removed.iter().any(|r| r == "Active Directory resource group rg-e7lab-abc123-identity"), "{:?}", report.removed);
    assert!(journal.open_entries("abc123").unwrap().is_empty());

    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, RG, 200, json!({ "name": "rg-e7lab-abc123-identity", "tags": { "e7lab": "zzz999" } }));
    let report = crate::engine::remove_identity(&ad_lab(), &api, &journal, |_| {}).await.unwrap();
    assert!(api.calls_matching(Method::Delete, "").is_empty());
    let left = report.residuals.iter().find(|r| r.label == "Active Directory resource group rg-e7lab-abc123-identity").expect("named");
    assert_eq!(left.kind(), super::ResidualKind::Note);

    // Nothing there at all: nothing to do, and nothing failed.
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let report = crate::engine::remove_identity(&ad_lab(), &api, &journal, |_| {}).await.unwrap();
    assert!(report.removed.is_empty() && report.residuals.is_empty(), "{report:?}");

    // The group cannot be read: the way on names this button, as it reads after "choose".
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, RG, 429, json!({ "error": { "code": "TooManyRequests", "message": "Too many requests." } }));
    let report = crate::engine::remove_identity(&ad_lab(), &api, &journal, |_| {}).await.unwrap();
    let left = report.residuals.iter().find(|r| r.label == "Active Directory resource group rg-e7lab-abc123-identity").expect("named");
    assert!(left.reason.ends_with("wait a few minutes, then choose Remove Active Directory again."), "{}", left.reason);
}

/// Built on another computer, which also set the sensor up: this computer
/// never noted the sensor, so it looks it up by the domain controller's
/// name once the domain is removed, deletes its record and names the
/// device records, as the computer that built it would.
#[tokio::test]
async fn a_domain_built_elsewhere_has_its_sensor_record_removed_too() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, RG, 200, json!({ "name": "rg-e7lab-abc123-identity", "tags": { "e7lab": "abc123", "e7lab-identity": "lab" } }));
    api.expect(Method::Get, SENSORS, 200, json!({ "value": [sensor("sensor-7", "e7dc-abc123", "e7lab-abc123.internal", "running", "2026-12-21T10:00:00Z")] }));
    let report = crate::engine::remove_identity(&ad_lab(), &api, &journal, |_| {}).await.unwrap();
    assert_eq!(api.calls_matching(Method::Delete, "identities/sensors/sensor-7").len(), 1);
    assert!(report.removed.iter().any(|r| r == "Defender for Identity sensor record of e7dc-abc123"), "{:?}", report.removed);
    assert!(report.residuals.iter().any(|r| r.label.starts_with("Defender for Endpoint device records of e7dc-abc123")), "{:?}", report.residuals);
    assert!(journal.output("abc123", identity::SENSOR_ID_KEY).unwrap().is_none());

    // Graph does not show the sensors: said as something to look at, not as a record that is there.
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, RG, 200, json!({ "name": "rg-e7lab-abc123-identity", "tags": { "e7lab": "abc123", "e7lab-identity": "lab" } }));
    api.expect(Method::Get, SENSORS, REFUSED, refused());
    let report = crate::engine::remove_identity(&ad_lab(), &api, &journal, |_| {}).await.unwrap();
    let left = report.residuals.iter().find(|r| r.label == "Defender for Identity sensor record of e7dc-abc123").expect("named");
    assert!(left.reason.contains("cannot tell whether e7dc-abc123 has a sensor record"), "{}", left.reason);
    assert_eq!(left.kind(), super::ResidualKind::Portal);
    assert!(journal.output("abc123", identity::SENSOR_ID_KEY).unwrap().is_none());
}

/// What Remove Active Directory lists before it runs, and the servers step's
/// word while the option is off and the domain is still there.
#[tokio::test]
async fn remove_active_directory_says_what_it_removes() {
    let journal = Journal::in_memory().unwrap();
    assert_eq!(identity::removal(&journal, "abc123").unwrap(), None);
    record_built(&journal);
    journal.set_output("abc123", identity::DC_SIZE_KEY, "Standard_D2as_v6").unwrap();
    journal.set_output("abc123", identity::WS_SIZE_KEY, "Standard_D2als_v6").unwrap();
    let removal = identity::removal(&journal, "abc123").unwrap().expect("built");
    assert_eq!(removal.resource_group, "rg-e7lab-abc123-identity");
    assert_eq!((removal.domain_controller.as_str(), removal.member_server.as_str()), ("e7dc-abc123", "e7ws-abc123"));
    assert_eq!(removal.monthly_usd, identity::recorded_usd(&journal, "abc123").unwrap());
    let lines = identity::removal_lines(&removal);
    assert!(lines[0].starts_with("WOULD REMOVE resource group rg-e7lab-abc123-identity") && lines[2].starts_with("WOULD TURN OFF"), "{lines:?}");

    let api = FakeApi::lenient();
    let lab = lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: identity::SERVERS_STEP };
    match IdentityServers.inspect(&ctx).await.unwrap() {
        Inspection::Done { evidence } => {
            assert!(evidence.starts_with("Not chosen in Lab options.") && evidence.contains("Remove Active Directory on the Dehydrate page"), "{evidence}")
        }
        other => panic!("{other:?}"),
    }
}

/// Built on another computer: the sweep finds the domain's group by its
/// name and the lab's tag, and deletes the group rather than each server.
#[tokio::test]
async fn the_sweep_deletes_the_lab_domains_group_built_elsewhere() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": [
        {"id": "/subscriptions/s/resourceGroups/rg-e7lab-abc123-identity", "name": "rg-e7lab-abc123-identity", "type": "microsoft.resources/subscriptions/resourcegroups", "resourceGroup": "rg-e7lab-abc123-identity", "lab": "abc123"},
        {"id": "/subscriptions/s/resourceGroups/rg-e7lab-abc123-identity/providers/Microsoft.Compute/virtualMachines/vm-e7lab-abc123-dc", "name": "vm-e7lab-abc123-dc", "type": "microsoft.compute/virtualmachines", "resourceGroup": "rg-e7lab-abc123-identity", "lab": "abc123"}
    ]}));
    let found = super::sweep::find(&lab(), &api, &journal).await.unwrap();
    assert_eq!(found.leftovers.len(), 1, "{:?}", found.leftovers);
    assert!(found.leftovers[0].delete_url.as_deref().is_some_and(|u| u.contains("/resourceGroups/rg-e7lab-abc123-identity?")), "{:?}", found.leftovers);
}

// ---------------------------------------------------------------- the Juice home's empty group

fn record_home(journal: &Journal) {
    let base = format!("https://management.azure.com/subscriptions/{SUB}/");
    journal
        .record("abc123", juice::HOME_STEP, &Change::Created { label: juice::Home::open_to("abc123", "")[0].label(), delete_url: format!("{base}resourceGroups/rg-e7lab-shared/providers/Microsoft.App/managedEnvironments/cae-e7lab-juice-home?api-version=2024-03-01"), purge_url: None })
        .unwrap();
}

const SHARED: &str = "resourceGroups/rg-e7lab-shared?";

/// Removing Juice Shop's home leaves its group empty: Dehydrate deletes the
/// group too, but only when the app made it and nothing else is in it.
#[tokio::test]
async fn removing_the_juice_home_deletes_its_empty_group() {
    let ours = json!({ "tags": { "e7lab-home": "juice-shop" }, "properties": { "provisioningState": "Succeeded" } });
    // Empty but for the home Azure still lists for a moment: deleted.
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    record_home(&journal);
    api.expect(Method::Get, SHARED, 200, ours.clone())
        .expect(Method::Get, "rg-e7lab-shared/resources?", 200, json!({ "value": [{ "id": "/subscriptions/s/resourceGroups/rg-e7lab-shared/providers/Microsoft.App/managedEnvironments/cae-e7lab-juice-home" }] }));
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(api.calls_matching(Method::Delete, SHARED).len(), 1);
    assert!(report.removed.iter().any(|r| r == "Resource group rg-e7lab-shared"), "{:?}", report.removed);

    // Something else in it: left as is, said so.
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    record_home(&journal);
    api.expect(Method::Get, SHARED, 200, ours.clone())
        .expect(Method::Get, "rg-e7lab-shared/resources?", 200, json!({ "value": [{ "id": "/subscriptions/s/resourceGroups/rg-e7lab-shared/providers/Microsoft.Storage/storageAccounts/mine" }] }));
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert!(api.calls_matching(Method::Delete, SHARED).is_empty());
    let left = report.residuals.iter().find(|r| r.label == "Resource group rg-e7lab-shared").expect("named");
    assert_eq!(left.kind(), super::ResidualKind::Note);

    // A group the app did not make: never deleted.
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    record_home(&journal);
    api.expect(Method::Get, SHARED, 200, json!({ "tags": {}, "properties": { "provisioningState": "Succeeded" } }));
    dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert!(api.calls_matching(Method::Delete, SHARED).is_empty());

    // The home kept: its group is not even looked at.
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    record_home(&journal);
    dehydrate(&lab(), &api, &journal, &[juice::HOME_STEP.to_owned()], |_| {}).await.unwrap();
    assert!(api.calls_matching(Method::Get, SHARED).is_empty() && api.calls_matching(Method::Delete, SHARED).is_empty());
}

/// A sensor Defender for Identity already lists, stopped, is activated too
/// when its server is offered for it.
#[tokio::test]
async fn a_listed_sensor_that_does_not_run_is_activated() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    expect_endpoint_ready(&api);
    let listed = |service: &str| json!({ "value": [sensor("s-1", "e7dc-abc123", "e7lab-abc123.internal", service, "2026-12-21T00:00:00Z")] });
    api.expect(Method::Get, SENSORS, 200, listed("stopped"))
        .expect(Method::Get, CANDIDATES, 200, json!({ "value": [{ "id": "cand-1", "computerDnsName": "e7dc-abc123.e7lab-abc123.internal" }] }))
        .expect(Method::Post, "sensorCandidates/activate", 200, json!({}))
        .expect(Method::Get, SENSORS, 200, listed("stopped"))
        .expect(Method::Get, SENSORS, 200, listed("running"));
    let lab = ad_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: identity::SENSOR_STEP };
    IdentitySensor.apply(&ctx).await.unwrap();
    assert_eq!(api.calls_matching(Method::Post, "sensorCandidates/activate").len(), 1, "once");
}

/// A server whose first build Azure had no room for keeps its size, so it is
/// removed before the next size, also when a stopped run began it. One that
/// was built before may hold the domain: it is never removed.
#[tokio::test]
async fn only_a_server_this_build_started_is_removed_before_the_next_size() {
    let failed = json!({ "properties": { "provisioningState": "Failed", "hardwareProfile": { "vmSize": "Standard_D2as_v6" }, "storageProfile": { "diskControllerType": "NVMe" } } });
    for (there_before, unfinished, domain, removed) in [(false, false, "", true), (true, false, "", false), (true, true, "", true), (true, true, "ws-1", false)] {
        let mut failed = failed.clone();
        failed["tags"] = json!({ "e7lab-domain": domain });
        let api = FakeApi::lenient();
        let journal = Journal::in_memory().unwrap();
        if unfinished {
            journal.set_output("abc123", "identityDcUnfinished", "yes").unwrap();
        }
        expect_build_world(&api);
        api.expect(Method::Get, "virtualMachines/vm-e7lab-abc123-dc?", if there_before { 200 } else { 404 }, failed.clone())
            .expect(Method::Get, "deployments/e7lab-identity-dc?", 404, json!(null))
            .expect(Method::Put, "deployments/e7lab-identity-dc?", 201, json!({}))
            .expect(Method::Get, "deployments/e7lab-identity-dc?", 200, json!({ "properties": { "provisioningState": "Failed", "error": { "code": "AllocationFailed", "message": "No room." } } }))
            .expect(Method::Put, "deployments/e7lab-identity-dc?", 400, json!({ "error": { "code": "InvalidTemplate", "message": "Stop here." } }));
        if !there_before || unfinished {
            api.expect(Method::Get, "virtualMachines/vm-e7lab-abc123-dc?", 200, failed.clone());
        }
        let lab = ad_lab();
        let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: identity::SERVERS_STEP };
        IdentityServers.apply(&ctx).await.unwrap_err();
        let calls: Vec<String> = api.calls.lock().unwrap().iter().filter(|(m, u, _)| (*m == Method::Delete && u.contains("virtualMachines/")) || (*m == Method::Put && u.contains("deployments/"))).map(|(m, ..)| format!("{m:?}")).collect();
        assert_eq!(calls, if removed { vec!["Put", "Delete", "Put"] } else { vec!["Put", "Put"] }, "{:?}", api.calls.lock().unwrap());
    }
}

/// A sensor that is listed and starting by itself: a refused activation is
/// no reason to stop waiting for it.
#[tokio::test]
async fn a_refused_activation_of_a_listed_sensor_goes_on_waiting() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    expect_endpoint_ready(&api);
    let listed = |service: &str| json!({ "value": [sensor("s-1", "e7dc-abc123", "e7lab-abc123.internal", service, "2026-12-21T00:00:00Z")] });
    api.expect(Method::Get, SENSORS, 200, listed("starting"))
        .expect(Method::Get, CANDIDATES, 200, json!({ "value": [{ "id": "cand-1", "computerDnsName": "e7dc-abc123.e7lab-abc123.internal" }] }))
        .expect(Method::Post, "sensorCandidates/activate", 400, json!({ "error": { "code": "BadRequest", "message": "Already activated." } }))
        .expect(Method::Get, SENSORS, 200, listed("running"));
    let lab = ad_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: identity::SENSOR_STEP };
    IdentitySensor.apply(&ctx).await.unwrap();
}

/// Built from another computer, with the option off here: still said to
/// cost money, as Azure shows the lab's group.
#[tokio::test]
async fn a_domain_built_elsewhere_is_said_to_cost_money_when_the_option_is_off() {
    let journal = Journal::in_memory().unwrap();
    let lab = lab();
    for (owner, costs) in [("abc123", true), ("other1", false)] {
        let api = FakeApi::lenient();
        api.expect(Method::Get, RG, 200, json!({ "tags": { "e7lab": owner }, "properties": { "provisioningState": "Succeeded" } }));
        let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: identity::SERVERS_STEP };
        let Inspection::Done { evidence } = IdentityServers.inspect(&ctx).await.unwrap() else { panic!("expected Done") };
        assert_eq!(evidence.contains("costs money"), costs, "{evidence}");
    }
}

/// Microsoft did not answer: the sensor's id stays noted, so the next
/// Dehydrate deletes the record, and the line says to choose it again.
#[tokio::test]
async fn a_sensor_record_microsoft_did_not_delete_yet_is_deleted_the_next_time() {
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", identity::SENSOR_ID_KEY, "s-1").unwrap();
    let api = FakeApi::lenient();
    api.expect(Method::Delete, "identities/sensors/s-1", 503, json!({ "error": { "code": "ServiceUnavailable", "message": "Try again later." } }));
    let (removed, left) = identity::after_dehydrate(&api, &journal, "abc123", "Choose Dehydrate lab again.").await.unwrap();
    assert!(removed.is_empty());
    assert!(left[0].1.starts_with("Not deleted yet (") && left[0].1.ends_with("Choose Dehydrate lab again."), "{left:?}");
    assert_eq!(journal.output("abc123", identity::SENSOR_ID_KEY).unwrap().as_deref(), Some("s-1"));
    let (removed, _) = identity::after_dehydrate(&FakeApi::lenient(), &journal, "abc123", "Choose Dehydrate lab again.").await.unwrap();
    assert_eq!(removed, ["Defender for Identity sensor record of e7dc-abc123"]);
    assert!(journal.output("abc123", identity::SENSOR_ID_KEY).unwrap().is_none());
}

/// While the server is not offered for activation, the wait says why.
#[tokio::test]
async fn a_server_not_offered_for_the_sensor_says_what_microsoft_asks_of_it() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    expect_endpoint_ready(&api);
    for _ in 0..4000 {
        api.expect(Method::Get, SENSORS, 200, json!({ "value": [] })).expect(Method::Get, CANDIDATES, 200, json!({ "value": [] }));
    }
    let lab = ad_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: identity::SENSOR_STEP };
    let error = IdentitySensor.apply(&ctx).await.unwrap_err();
    assert!(error.contains("does not offer e7dc-abc123 for activation yet") && error.contains("September 2026"), "{error}");
}
