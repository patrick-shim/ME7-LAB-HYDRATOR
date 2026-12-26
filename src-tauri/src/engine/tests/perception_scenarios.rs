//! Perception scenarios: the cloud resources, the Defender plans, the signals and the playbook list.

use super::*;
use crate::engine::scenario_phish;

/// Perception scenarios turned off while the Defender plans the lab turned
/// on are still on: the step says they still bill, and how to turn them off.
#[tokio::test]
async fn turning_scenarios_off_says_the_defender_plans_still_bill() {
    let journal = Journal::in_memory().unwrap();
    let api = FakeApi::lenient();
    let lab = lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: scenarios::PLANS_STEP };
    let evidence = |i: Inspection| match i { Inspection::Done { evidence } => evidence, other => panic!("{other:?}") };
    assert_eq!(evidence(scenarios::ScenarioDefender.inspect(&ctx).await.unwrap()), "Not chosen in Lab options.");
    journal.record("abc123", scenarios::PLANS_STEP, &scenarios::plan_change(SUB, "CloudPosture", "Free").unwrap()).unwrap();
    let text = evidence(scenarios::ScenarioDefender.inspect(&ctx).await.unwrap());
    assert!(text.starts_with("Not chosen") && text.contains("still on for the subscription") && text.contains("Save cost or Dehydrate"), "{text}");
}

fn scenario_lab() -> LabContext {
    let mut lab = lab();
    lab.options.perception_scenarios = true;
    lab
}

fn scenario_steps() -> Vec<Box<dyn Step>> {
    vec![Box::new(scenarios::ScenarioCloud), Box::new(scenarios::ScenarioDefender), Box::new(scenarios::ScenarioSignals)]
}

#[tokio::test]
async fn perception_scenarios_change_nothing_when_not_chosen() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", "resource-group", StepState::Done, "").unwrap();
    hydrate(&lab(), &api, &journal, &scenario_steps(), &[], |_| {}).await.unwrap();
    for id in [scenarios::CLOUD_STEP, scenarios::PLANS_STEP, scenarios::SIGNALS_STEP] {
        assert_eq!(journal.step_state("abc123", id).unwrap(), StepState::Done, "{id}");
    }
    assert!(api.calls.lock().unwrap().iter().all(|(m, u, _)| *m == Method::Get || u.contains("ResourceGraph")));
    assert!(journal.open_entries("abc123").unwrap().is_empty());
}

#[tokio::test]
async fn the_cloud_scenario_gets_its_own_group_and_a_smaller_size_when_azure_has_none() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    for namespace in ["Microsoft.Compute", "Microsoft.Network", "Microsoft.Storage", "Microsoft.KeyVault", "Microsoft.ManagedIdentity", "Microsoft.Security"] {
        api.expect(Method::Get, &format!("/providers/{namespace}?"), 200, json!({"registrationState": "Registered"}));
    }
    api.expect(Method::Put, "resourceGroups/rg-e7lab-abc123-scenario?", 201, json!({}))
        .expect(Method::Get, "deployments/e7lab-scenario", 404, json!({"error": {"code": "DeploymentNotFound", "message": "not found"}}))
        .expect(Method::Put, "deployments/e7lab-scenario", 201, json!({}))
        .expect(Method::Get, "deployments/e7lab-scenario", 200, json!({"properties": {"provisioningState": "Failed", "error": {"code": "DeploymentFailed", "message": "At least one resource deployment operation failed.", "details": [{"code": "SkuNotAvailable", "message": "The requested VM size Standard_B2ats_v2 is not available in eastus2."}]}}}))
        .expect(Method::Put, "deployments/e7lab-scenario", 201, json!({}))
        .expect(Method::Get, "deployments/e7lab-scenario", 200, json!({"properties": {"provisioningState": "Succeeded", "outputs": {"publicIp": {"value": "20.1.2.3"}, "identityClientId": {"value": "client-1"}}}}));
    let lab = scenario_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: scenarios::CLOUD_STEP };
    let message = scenarios::ScenarioCloud.apply(&ctx).await.unwrap();
    assert!(message.contains("rg-e7lab-abc123-scenario") && message.contains("20.1.2.3"), "{message}");
    // Recorded before it was made, so Dehydrate and Save cost delete the group.
    let entries = journal.open_entries("abc123").unwrap();
    assert_eq!(entries.len(), 1);
    assert!(matches!(&entries[0].change, Change::Created { delete_url, .. } if delete_url.contains("/resourceGroups/rg-e7lab-abc123-scenario?")));
    let deploys = api.calls_matching(Method::Put, "deployments/e7lab-scenario");
    let size = |i: usize| deploys[i].as_ref().unwrap().pointer("/properties/parameters/vmSize/value").unwrap().as_str().unwrap().to_owned();
    assert_eq!((size(0), size(1)), ("Standard_B2ats_v2".to_owned(), "Standard_B2ts_v2".to_owned()));
    assert_eq!(journal.output("abc123", "scenarioServerSize").unwrap().as_deref(), Some("Standard_B2ts_v2"));
    // The storage account and vault names are made once and kept with the group.
    let storage = journal.output("abc123", "scenarioStorage").unwrap().unwrap();
    assert!(storage.starts_with("ste7abc123") && storage.len() <= 24 && storage.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()), "{storage}");
    assert_eq!(deploys[0].as_ref().unwrap().pointer("/properties/parameters/storageName/value").unwrap(), &json!(storage));
    assert!(journal.output("abc123", "scenarioVault").unwrap().unwrap().len() <= 24);
    assert_eq!(journal.output("abc123", "scenarioPublicIp").unwrap().as_deref(), Some("20.1.2.3"));
}

fn scenario_providers(api: &FakeApi) {
    for namespace in ["Microsoft.Compute", "Microsoft.Network", "Microsoft.Storage", "Microsoft.KeyVault", "Microsoft.ManagedIdentity", "Microsoft.Security"] {
        api.expect(Method::Get, &format!("/providers/{namespace}?"), 200, json!({"registrationState": "Registered"}));
    }
}

fn built_scenario(storage: &str, vault: &str) -> Value {
    json!({"properties": {"provisioningState": "Succeeded",
        "parameters": {"storageName": {"value": storage}, "vaultName": {"value": vault}, "vmSize": {"value": "Standard_D2als_v6"}},
        "outputs": {"publicIp": {"value": "20.1.2.3"}, "identityClientId": {"value": "client-1"}}}})
}

#[tokio::test]
async fn a_scenario_built_on_another_computer_keeps_its_storage_account_and_vault() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    scenario_providers(&api);
    api.expect(Method::Get, "resourceGroups/rg-e7lab-abc123-scenario?", 200, json!({"tags": {"e7lab": "abc123"}, "properties": {"provisioningState": "Succeeded"}}))
        .expect(Method::Get, "deployments/e7lab-scenario", 200, built_scenario("ste7abc123old00001", "kv-e7lab-abc123-old1"))
        .expect(Method::Get, "vaults/kv-e7lab-abc123-old1?", 200, json!({}))
        .expect(Method::Get, "deployments/e7lab-scenario", 404, json!({"error": {"code": "DeploymentNotFound", "message": "not found"}}))
        .expect(Method::Put, "deployments/e7lab-scenario", 201, json!({}))
        .expect(Method::Get, "deployments/e7lab-scenario", 200, built_scenario("ste7abc123old00001", "kv-e7lab-abc123-old1"));
    let lab = scenario_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: scenarios::CLOUD_STEP };
    scenarios::ScenarioCloud.apply(&ctx).await.unwrap();
    // No second storage account or vault with new names: the ones Azure has stay.
    assert_eq!(journal.output("abc123", "scenarioStorage").unwrap().as_deref(), Some("ste7abc123old00001"));
    assert_eq!(journal.output("abc123", "scenarioVault").unwrap().as_deref(), Some("kv-e7lab-abc123-old1"));
    let put = api.calls_matching(Method::Put, "deployments/e7lab-scenario");
    assert_eq!(put[0].as_ref().unwrap().pointer("/properties/parameters/vaultName/value").unwrap(), &json!("kv-e7lab-abc123-old1"));
    // The group is the lab's now on this computer too, so Dehydrate removes it.
    let entries = journal.open_entries("abc123").unwrap();
    assert!(entries.iter().any(|e| matches!(&e.change, Change::Created { delete_url, .. } if delete_url.contains("/resourceGroups/rg-e7lab-abc123-scenario?"))));
}

#[tokio::test]
async fn a_vault_deleted_by_hand_is_made_again_under_a_new_name() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    scenario_providers(&api);
    journal.set_output("abc123", "scenarioStorage", "ste7abc123old00001").unwrap();
    journal.set_output("abc123", "scenarioVault", "kv-e7lab-abc123-old1").unwrap();
    // The vault GET is not scripted: Azure says it is not there (it sits in the recycle bin under its name).
    let no_deployment = json!({"error": {"code": "DeploymentNotFound", "message": "not found"}});
    api.expect(Method::Get, "resourceGroups/rg-e7lab-abc123-scenario?", 200, json!({"tags": {"e7lab": "abc123"}, "properties": {"provisioningState": "Succeeded"}}))
        // Read to know that nothing is making the vault, then before the build.
        .expect(Method::Get, "deployments/e7lab-scenario", 404, no_deployment.clone())
        .expect(Method::Get, "deployments/e7lab-scenario", 404, no_deployment)
        .expect(Method::Put, "deployments/e7lab-scenario", 201, json!({}))
        .expect(Method::Get, "deployments/e7lab-scenario", 200, built_scenario("ste7abc123old00001", "new"));
    let lab = scenario_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: scenarios::CLOUD_STEP };
    scenarios::ScenarioCloud.apply(&ctx).await.unwrap();
    let vault = journal.output("abc123", "scenarioVault").unwrap().unwrap();
    assert!(vault.starts_with("kv-e7lab-abc123-") && vault != "kv-e7lab-abc123-old1" && vault.len() <= 24, "{vault}");
    assert_eq!(journal.output("abc123", "scenarioStorage").unwrap().as_deref(), Some("ste7abc123old00001"));
}

#[tokio::test]
async fn a_scenario_group_azure_is_still_deleting_waits_instead_of_failing_the_build() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let deleting = json!({"tags": {"e7lab": "abc123"}, "properties": {"provisioningState": "Deleting"}});
    api.expect(Method::Get, "resourceGroups/rg-e7lab-abc123-scenario?", 200, deleting.clone());
    let lab = scenario_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: scenarios::CLOUD_STEP };
    match scenarios::ScenarioCloud.inspect(&ctx).await.unwrap() {
        Inspection::Needed { changes } => assert!(changes[0].contains("finish deleting resource group rg-e7lab-abc123-scenario"), "{changes:?}"),
        other => panic!("{other:?}"),
    }
    scenario_providers(&api);
    api.expect(Method::Get, "resourceGroups/rg-e7lab-abc123-scenario?", 200, deleting);
    let error = scenarios::ScenarioCloud.apply(&ctx).await.unwrap_err();
    assert!(error.contains("still deleting resource group") && error.contains("Continue hydrating"), "{error}");
    assert!(api.calls_matching(Method::Put, "rg-e7lab-abc123-scenario").is_empty(), "nothing is built into a group being deleted");
}

/// A Save cost or Dehydrate that ended while Azure was still deleting the
/// scenario's group leaves the group on record and its step as it was. A
/// run that then finds the group going away does not leave the scenario
/// shown as built: the findings of the build before, a reset asked for it
/// and a set-up left to do on its web server are forgotten with it. Reset
/// the scenario is refused from then on, so the next scenario is built by
/// Hydrate, which shows the monthly cost first.
#[tokio::test]
async fn a_scenario_whose_group_is_being_deleted_is_not_shown_as_built_and_is_not_reset() {
    use crate::engine::scenario_findings as findings;
    let lab = scenario_lab();
    let view = |journal: &Journal| scenario_view::view(journal, "abc123", "sub-1", &lab.options).unwrap();
    let deleting = json!({"tags": {"e7lab": "abc123"}, "properties": {"provisioningState": "Deleting"}});
    let listed = r#"[{"id":"storage-http","text":"The storage account accepts plain HTTP.","state":"present","note":""}]"#;
    let set_up_failed = r#"{"vmId":null,"library":"Azure could not be reached.","data":"Azure could not be reached.","vault":"Azure could not be reached."}"#;
    // What the record holds when the delete starts: a scenario that was
    // built, one whose reset is asked for while the page still shows it,
    // and one whose web server was not set up.
    for (case, kept, was, reset) in [
        ("built", vec![(findings::FINDINGS_KEY, listed)], StepState::Done, false),
        ("reset asked for", vec![(findings::FINDINGS_KEY, listed)], StepState::Done, true),
        ("set-up left to do", vec![(findings::SERVER_KEY, set_up_failed), (findings::BLOCKED_KEY, "{}")], StepState::Failed, false),
    ] {
        let api = FakeApi::lenient();
        let journal = Journal::in_memory().unwrap();
        journal.record("abc123", scenarios::CLOUD_STEP, &Change::Created { label: "Resource group rg-e7lab-abc123-scenario".into(), delete_url: "https://management.azure.com/subscriptions/sub-1/resourceGroups/rg-e7lab-abc123-scenario?api-version=2021-04-01".into(), purge_url: None }).unwrap();
        journal.set_output("abc123", "scenarioStorage", "ste7abc123aaaa").unwrap();
        journal.set_output("abc123", "scenarioSshKey", "ssh-ed25519 AAAA e7lab-no-private-key").unwrap();
        for (key, value) in &kept {
            journal.set_output("abc123", key, value).unwrap();
        }
        journal.set_step("abc123", "resource-group", StepState::Done, "").unwrap();
        journal.set_step("abc123", scenarios::CLOUD_STEP, was.clone(), "").unwrap();
        // Until a run looks, the record still says the scenario is there.
        assert!(crate::scenario_ready(&journal, "abc123", "reset").is_ok() && !view(&journal).resources.is_empty(), "{case}");
        let selected = if reset {
            crate::scenario_prepare(&journal, "abc123", "reset").unwrap();
            vec![scenarios::CLOUD_STEP.to_owned()]
        } else {
            vec![]
        };
        // The run reads the group as it checks the step (with the other built
        // ones first, when it was built, then in its turn) and as it builds.
        if was == StepState::Done {
            api.expect(Method::Get, "resourceGroups/rg-e7lab-abc123-scenario?", 200, deleting.clone());
        }
        api.expect(Method::Get, "resourceGroups/rg-e7lab-abc123-scenario?", 200, deleting.clone()).expect(Method::Get, "resourceGroups/rg-e7lab-abc123-scenario?", 200, deleting.clone());
        scenario_providers(&api);
        let steps: Vec<Box<dyn Step>> = vec![Box::new(scenarios::ScenarioCloud)];
        let error = hydrate(&lab, &api, &journal, &steps, &selected, |_| {}).await.unwrap_err();
        assert!(error.contains("still deleting resource group") && error.contains("Continue hydrating"), "{case}: {error}");
        assert_eq!(journal.step_state("abc123", scenarios::CLOUD_STEP).unwrap(), StepState::Failed, "{case}");
        for key in [findings::FINDINGS_KEY, findings::SERVER_KEY, scenarios::RESET] {
            assert!(journal.output("abc123", key).unwrap().is_none(), "{case}: {key} is forgotten with the group");
        }
        let shown = view(&journal);
        assert!(shown.resources.is_empty() && shown.findings.is_empty() && !shown.reset_unfinished && !shown.set_up_unfinished, "{case}: {shown:?}");
        let refused = crate::scenario_ready(&journal, "abc123", "reset").unwrap_err();
        assert!(refused.contains("is not built") && refused.contains("it shows the monthly cost first"), "{case}: {refused}");
        // Kept for a group the delete leaves behind: the key its web server
        // was made with, and what Azure refused at the build.
        assert!(journal.output("abc123", "scenarioSshKey").unwrap().is_some(), "{case}");
        assert_eq!(journal.output("abc123", findings::BLOCKED_KEY).unwrap().is_some(), kept.iter().any(|(key, _)| *key == findings::BLOCKED_KEY), "{case}");
        assert!(api.calls_matching(Method::Put, "rg-e7lab-abc123-scenario").is_empty(), "{case}: nothing is built into a group being deleted");
    }
}

#[tokio::test]
async fn a_scenario_found_built_keeps_its_names_address_and_size() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, "deployments/e7lab-scenario", 200, built_scenario("ste7abc123old00001", "kv-e7lab-abc123-old1"));
    let lab = scenario_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: scenarios::CLOUD_STEP };
    scenarios::ScenarioCloud.found_done(&ctx, "").await.unwrap();
    let output = |key: &str| journal.output("abc123", key).unwrap();
    assert_eq!(output("scenarioStorage").as_deref(), Some("ste7abc123old00001"));
    assert_eq!(output("scenarioVault").as_deref(), Some("kv-e7lab-abc123-old1"));
    assert_eq!(output("scenarioPublicIp").as_deref(), Some("20.1.2.3"));
    assert_eq!(output("scenarioServerSize").as_deref(), Some("Standard_D2als_v6"));
}

/// A region's size list as Microsoft.Compute/skus gives it, from ccb502's
/// subscription in eastus2 on 2026-12-18: every B size closed to the
/// subscription, the AMD v6 sizes closed in zone 1 only and NVMe-only.
fn scenario_skus() -> Value {
    let closed = |name: &str, family: &str| json!({"resourceType": "virtualMachines", "name": name, "family": family, "restrictions": [{"type": "Location", "reasonCode": "NotAvailableForSubscription"}], "capabilities": [{"name": "vCPUs", "value": "2"}]});
    json!({"value": [
        closed("Standard_B2ats_v2", "standardBasv2Family"), closed("Standard_B2ts_v2", "standardBsv2Family"), closed("Standard_B1s", "standardBSFamily"),
        closed("Standard_B1ms", "standardBSFamily"), closed("Standard_B2als_v2", "standardBasv2Family"), closed("Standard_B2ls_v2", "standardBsv2Family"),
        closed("Standard_B2s", "standardBSFamily"), closed("Standard_B2as_v2", "standardBasv2Family"), closed("Standard_D2as_v5", "standardDASv5Family"),
        {"resourceType": "virtualMachines", "name": "Standard_D2als_v6", "family": "standardDalv6Family", "restrictions": [{"type": "Zone", "reasonCode": "NotAvailableForSubscription", "restrictionInfo": {"zones": ["1"]}}], "capabilities": [{"name": "vCPUs", "value": "2"}, {"name": "DiskControllerTypes", "value": "NVMe"}]},
        {"resourceType": "virtualMachines", "name": "Standard_D2als_v7", "family": "StandardDalsv7Family", "restrictions": [], "capabilities": [{"name": "vCPUs", "value": "2"}, {"name": "DiskControllerTypes", "value": "NVMe"}]},
        {"resourceType": "virtualMachines", "name": "Standard_D2s_v3", "family": "standardDSv3Family", "restrictions": [{"type": "Zone", "reasonCode": "NotAvailableForSubscription", "restrictionInfo": {"zones": ["1", "2", "3"]}}], "capabilities": [{"name": "vCPUs", "value": "2"}]},
    ]})
}

#[test]
fn the_scenario_tries_every_server_size_open_here_cheapest_first() {
    use crate::engine::steps::VmSize;
    let prices: Vec<f64> = scenarios::SIZES.iter().map(|s| s.1).collect();
    assert!(prices.windows(2).all(|p| p[0] <= p[1]), "cheapest first");
    assert_eq!(scenarios::SIZES[0].1, scenarios::SERVER_USD);
    let mut names: Vec<&str> = scenarios::SIZES.iter().map(|s| s.0).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), scenarios::SIZES.len(), "each size once");
    assert_eq!(scenarios::monthly_usd("Standard_B2ats_v2"), scenarios::MONTHLY_USD);
    assert_eq!(scenarios::monthly_usd("Standard_D2als_v6"), 91);
    assert_eq!(scenarios::monthly_usd("Standard_Unknown"), scenarios::MONTHLY_USD);

    let skus = scenario_skus()["value"].as_array().unwrap().clone();
    let names = |sizes: &[VmSize]| sizes.iter().map(|s| format!("{} {}", s.name, s.disk_controller)).collect::<Vec<_>>();
    // Closed sizes are skipped; a zone that is closed is no reason to skip: the server has no zone.
    assert_eq!(names(&scenarios::sizes_to_try(None, Some(&skus), &[])), ["Standard_D2als_v6 NVMe", "Standard_D2als_v7 NVMe", "Standard_D2s_v3 SCSI"]);
    // No free cores in a family: its size is skipped too.
    let usages = [json!({"name": {"value": "standardDalv6Family"}, "currentValue": 10.0, "limit": 10.0})];
    assert_eq!(names(&scenarios::sizes_to_try(None, Some(&skus), &usages))[0], "Standard_D2als_v7 NVMe");
    // A server built already keeps its size, whatever the list says.
    let built = VmSize { name: "Standard_B2ats_v2".into(), disk_controller: "SCSI" };
    assert_eq!(names(&scenarios::sizes_to_try(Some(built), Some(&skus), &[]))[0], "Standard_B2ats_v2 SCSI");
    // Sizes that could not be read: every size, and Azure says which fit.
    let all = scenarios::sizes_to_try(None, None, &[]);
    assert_eq!(all.len(), scenarios::SIZES.len());
    assert_eq!(all.iter().find(|s| s.name == "Standard_D2als_v6").unwrap().disk_controller, "NVMe");
    assert!(crate::engine::deployment::no_room("InvalidTemplateDeployment Details: SkuNotAvailable: The requested VM size for resource 'Following SKUs have failed for Capacity Restrictions: Standard_B2ats_v2' is currently not available"));
    assert!(!crate::engine::deployment::no_room("RequestDisallowedByPolicy: Resource 'vm' was disallowed by policy."));
}

#[tokio::test]
async fn a_size_azure_refuses_before_building_moves_on_to_the_next_and_the_plan_shows_its_cost() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    for namespace in ["Microsoft.Compute", "Microsoft.Network", "Microsoft.Storage", "Microsoft.KeyVault", "Microsoft.ManagedIdentity", "Microsoft.Security"] {
        api.expect(Method::Get, &format!("/providers/{namespace}?"), 200, json!({"registrationState": "Registered"}));
    }
    // As seen on 2026-12-18: the size check refuses the PUT itself with a 400.
    let refused = json!({"error": {"code": "InvalidTemplateDeployment", "message": "The template deployment 'e7lab-scenario' is not valid according to the validation procedure.", "details": [{"code": "SkuNotAvailable", "message": "The requested VM size for resource 'Following SKUs have failed for Capacity Restrictions: Standard_D2als_v6' is currently not available in location 'eastus2'. Please try another size or deploy to a different location or different zone. See https://aka.ms/azureskunotavailable for details."}]}});
    api.expect(Method::Get, "Microsoft.Compute/skus", 200, scenario_skus())
        .expect(Method::Get, "Microsoft.Compute/skus", 200, scenario_skus())
        .expect(Method::Get, "/usages?", 200, json!({"value": []}))
        .expect(Method::Get, "/usages?", 200, json!({"value": []}));
    let lab = scenario_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: scenarios::CLOUD_STEP };
    match scenarios::ScenarioCloud.inspect(&ctx).await.unwrap() {
        Inspection::Needed { changes } => assert!(
            changes.iter().any(|c| c.starts_with("Cost: about US$91 a month while the lab runs, because the smallest server size open to this subscription in eastus2 is Standard_D2als_v6")),
            "{changes:?}"
        ),
        other => panic!("{other:?}"),
    }
    // The run's cost total takes that price, not the usual one.
    let changes = vec!["Make resource group".to_owned(), "Cost: about US$91 a month while the lab runs, because the smallest server size open to this subscription in eastus2 is Standard_D2als_v6; Save cost and Dehydrate remove it".to_owned()];
    let planned = PlannedStep {
        info: scenarios::ScenarioCloud.info(),
        inspection: Inspection::Needed { changes },
        state: StepState::Pending,
        self_attested: false,
        previews: vec![],
        only_checks: false,
        guide: vec![],
        queries: vec![],
        message: String::new(),
        scope: "azure",
        tenant_wide: false,
        effect: Effect::Create,
        records: vec![],
        left_behind: false,
    };
    assert_eq!(crate::engine::remaining_cost(&[planned], &[]), vec![("Build the cloud scenario for Perception".to_owned(), 91)]);
    api.expect(Method::Put, "resourceGroups/rg-e7lab-abc123-scenario?", 201, json!({}))
        .expect(Method::Get, "deployments/e7lab-scenario", 404, json!({"error": {"code": "DeploymentNotFound", "message": "not found"}}))
        .expect(Method::Put, "deployments/e7lab-scenario", 400, refused)
        .expect(Method::Put, "deployments/e7lab-scenario", 201, json!({}))
        .expect(Method::Get, "deployments/e7lab-scenario", 200, json!({"properties": {"provisioningState": "Succeeded", "outputs": {"publicIp": {"value": "20.1.2.3"}, "identityClientId": {"value": "client-1"}}}}));
    scenarios::ScenarioCloud.apply(&ctx).await.unwrap();
    let deploys = api.calls_matching(Method::Put, "deployments/e7lab-scenario");
    let sent = |i: usize, key: &str| deploys[i].as_ref().unwrap().pointer(&format!("/properties/parameters/{key}/value")).unwrap().as_str().unwrap().to_owned();
    assert_eq!((sent(0, "vmSize"), sent(1, "vmSize"), sent(1, "diskControllerType")), ("Standard_D2als_v6".into(), "Standard_D2als_v7".into(), "NVMe".into()));
    assert_eq!(journal.output("abc123", "scenarioServerSize").unwrap().as_deref(), Some("Standard_D2als_v7"));
}

#[test]
fn save_cost_prices_the_scenario_by_the_size_it_was_built_as() {
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", scenarios::CLOUD_STEP, StepState::Done, "").unwrap();
    let group = Change::Created { label: "Perception scenario resource group rg-e7lab-abc123-scenario".into(), delete_url: "https://management.azure.com/subscriptions/s/resourceGroups/rg-e7lab-abc123-scenario?api-version=2021-04-01".into(), purge_url: None };
    journal.record("abc123", scenarios::CLOUD_STEP, &group).unwrap();
    let catalog: Vec<Box<dyn Step>> = vec![Box::new(scenarios::ScenarioCloud)];
    let preview = crate::engine::billable_preview(&journal, "abc123", &catalog, 0).unwrap();
    assert_eq!(preview.monthly_usd, scenarios::MONTHLY_USD);
    journal.set_output("abc123", scenarios::SIZE_KEY, "Standard_D2als_v6").unwrap();
    let preview = crate::engine::billable_preview(&journal, "abc123", &catalog, 0).unwrap();
    assert_eq!(preview.monthly_usd, 91);
}

#[tokio::test]
async fn no_room_for_any_size_says_what_azure_said_last() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    for namespace in ["Microsoft.Compute", "Microsoft.Network", "Microsoft.Storage", "Microsoft.KeyVault", "Microsoft.ManagedIdentity", "Microsoft.Security"] {
        api.expect(Method::Get, &format!("/providers/{namespace}?"), 200, json!({"registrationState": "Registered"}));
    }
    let skus = json!({"value": [{"resourceType": "virtualMachines", "name": "Standard_D2s_v3", "family": "standardDSv3Family", "restrictions": [], "capabilities": [{"name": "vCPUs", "value": "2"}]}]});
    api.expect(Method::Put, "resourceGroups/rg-e7lab-abc123-scenario?", 201, json!({}))
        .expect(Method::Get, "Microsoft.Compute/skus", 200, skus)
        .expect(Method::Get, "deployments/e7lab-scenario", 404, json!({"error": {"code": "DeploymentNotFound", "message": "not found"}}))
        .expect(Method::Put, "deployments/e7lab-scenario", 201, json!({}))
        .expect(Method::Get, "deployments/e7lab-scenario", 200, json!({"properties": {"provisioningState": "Failed", "error": {"code": "AllocationFailed", "message": "Allocation failed. We do not have sufficient capacity for the requested VM size in this region."}}}));
    let lab = scenario_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: scenarios::CLOUD_STEP };
    let error = scenarios::ScenarioCloud.apply(&ctx).await.unwrap_err();
    assert_eq!(
        error,
        "Azure had no room for any of the 1 server sizes the scenario tries in eastus2 right now. Azure said last: Allocation failed. We do not have sufficient capacity for the requested VM size in this region. Try again later with Continue hydrating, choose another region in Lab options, or turn Perception scenarios off."
    );
    assert_eq!(crate::engine::readable_message(&error), error, "shown as it is written");
}

/// The usual no-room case: Azure refuses the request itself, with a 400
/// that names the size. That answer is the API client's wording; it is put
/// as the window shows it before the advice, so the advice (try later,
/// another region, turn the scenario off) is still there where it is shown.
#[tokio::test]
async fn no_room_at_the_request_itself_keeps_what_to_do_where_it_is_shown() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    scenario_providers(&api);
    let skus = json!({"value": [{"resourceType": "virtualMachines", "name": "Standard_D2s_v3", "family": "standardDSv3Family", "restrictions": [], "capabilities": [{"name": "vCPUs", "value": "2"}]}]});
    let refused = json!({"error": {"code": "InvalidTemplateDeployment", "message": "The template deployment 'e7lab-scenario' is not valid according to the validation procedure.", "details": [{"code": "SkuNotAvailable", "message": "The requested VM size for resource 'Following SKUs have failed for Capacity Restrictions: Standard_D2s_v3' is currently not available in location 'eastus2'. Please try another size or deploy to a different location or different zone. See https://aka.ms/azureskunotavailable for details."}]}});
    api.expect(Method::Put, "resourceGroups/rg-e7lab-abc123-scenario?", 201, json!({}))
        .expect(Method::Get, "Microsoft.Compute/skus", 200, skus)
        .expect(Method::Get, "deployments/e7lab-scenario", 404, json!({"error": {"code": "DeploymentNotFound", "message": "not found"}}))
        .expect(Method::Put, "deployments/e7lab-scenario", 400, refused);
    let lab = scenario_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: scenarios::CLOUD_STEP };
    let error = scenarios::ScenarioCloud.apply(&ctx).await.unwrap_err();
    assert!(error.starts_with("Azure had no room for any of the 1 server sizes the scenario tries in eastus2 right now. Azure said last: Azure has no room for this VM size in this region right now. Microsoft answered 400 (InvalidTemplateDeployment): "), "{error}");
    assert!(error.ends_with("Please try another size or deploy to a different location or… Try again later with Continue hydrating, choose another region in Lab options, or turn Perception scenarios off."), "{error}");
    assert!(!error.contains("PUT /") && !error.contains(" returned 400"), "{error}");
    assert_eq!(crate::engine::readable_message(&error), error, "shown as it is written: nothing is cut off");
}

/// The scenario's resources as Azure makes them under a policy like an
/// internal tenant's (ccb502, read 2026-12-18): storage and vault off the
/// internet, no shared keys, no public containers.
fn policy_world(api: &FakeApi, https_only: bool) {
    api.expect(Method::Get, "storageAccounts/ste7abc123aaaa", 200, json!({"properties": {"allowBlobPublicAccess": false, "allowSharedKeyAccess": false, "supportsHttpsTrafficOnly": https_only, "publicNetworkAccess": "Disabled", "networkAcls": {"defaultAction": "Allow"}}}))
        .expect(Method::Get, "vaults/kv-e7lab-abc123-bbbb?", 200, json!({"properties": {"enableRbacAuthorization": false, "publicNetworkAccess": "Disabled"}}))
        .expect(Method::Get, "vaults/kv-e7lab-abc123-bbbb/secrets/payments-db-password", 200, json!({"properties": {"attributes": {"enabled": true}}}))
        .expect(Method::Get, "networkSecurityGroups/nsg-e7lab-abc123-web", 200, json!({"properties": {"securityRules": [{"name": "allow-ssh-from-internet", "properties": {"access": "Allow", "sourceAddressPrefix": "*"}}]}}))
        .expect(Method::Get, "virtualMachines/vm-e7lab-abc123-web?", 200, json!({"properties": {"vmId": "vm-1", "hardwareProfile": {"vmSize": "Standard_B2ats_v2"}}}))
        .expect(Method::Get, "roleAssignments", 200, json!({"value": [{"properties": {"roleDefinitionId": "/subscriptions/s/providers/Microsoft.Authorization/roleDefinitions/b24988ac-6180-42a0-ab88-20f7382dd24c"}}]}));
}

#[tokio::test]
async fn a_role_read_that_failed_is_never_taken_for_a_role_azure_policy_refused() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", crate::engine::scenario_findings::PRINCIPAL_KEY, "p1").unwrap();
    api.expect(Method::Get, "storageAccounts/ste7abc123aaaa", 200, json!({"properties": {"allowBlobPublicAccess": true, "supportsHttpsTrafficOnly": false}}))
        .expect(Method::Get, "vaults/kv-e7lab-abc123-bbbb?", 200, json!({"properties": {}}))
        .expect(Method::Get, "networkSecurityGroups/nsg-e7lab-abc123-web", 200, json!({"properties": {"securityRules": []}}))
        .expect(Method::Get, "virtualMachines/vm-e7lab-abc123-web?", 200, json!({"properties": {"vmId": "vm-1"}}))
        .expect(Method::Get, "roleAssignments", 500, json!({"error": {"code": "InternalServerError", "message": "Encountered an internal server error."}}));
    let lab = scenario_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: scenarios::CLOUD_STEP };
    let names = crate::engine::scenario_findings::Names { lab_id: "abc123", storage: "ste7abc123aaaa", vault: "kv-e7lab-abc123-bbbb" };
    let error = crate::engine::scenario_findings::observe(&ctx, &names).await.unwrap_err();
    assert!(error.contains("internal server error"), "{error}");
    assert!(journal.output("abc123", crate::engine::scenario_findings::BLOCKED_KEY).unwrap().is_none());
}

/// Narrowed instead of removed is fixed too: SSH from one address, or a
/// private container in an account that still allows public ones.
#[tokio::test]
async fn a_narrowed_ssh_rule_and_a_private_container_count_as_fixed() {
    use crate::engine::scenario_findings::{observe, Finding, Names};
    let names = Names { lab_id: "abc123", storage: "ste7abc123aaaa", vault: "kv-e7lab-abc123-bbbb" };
    let lab = scenario_lab();
    for (source, access, open) in [
        (json!({"sourceAddressPrefix": "*"}), "Blob", true),
        (json!({"sourceAddressPrefixes": ["10.0.0.0/8", "Internet"]}), "Container", true),
        (json!({"sourceAddressPrefix": "203.0.113.7/32"}), "None", false),
    ] {
        let api = FakeApi::lenient();
        let journal = Journal::in_memory().unwrap();
        let mut rule = source.clone();
        rule["access"] = json!("Allow");
        api.expect(Method::Get, "storageAccounts/ste7abc123aaaa?", 200, json!({"properties": {"allowBlobPublicAccess": true}}))
            .expect(Method::Get, "containers/customer-exports", 200, json!({"properties": {"publicAccess": access}}))
            .expect(Method::Get, "networkSecurityGroups/nsg-e7lab-abc123-web", 200, json!({"properties": {"securityRules": [{"name": "allow-ssh-from-internet", "properties": rule}]}}));
        let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: scenarios::CLOUD_STEP };
        let seen = observe(&ctx, &names).await.unwrap();
        assert_eq!((seen.present.contains(&Finding::SshOpen), seen.present.contains(&Finding::PublicContainer)), (open, open), "{source} {access}");
    }
}

/// Defender for Cloud scans only machines that run: a web server someone
/// switched off is said, one that runs or has no state yet is not.
#[tokio::test]
async fn a_web_server_that_is_switched_off_is_said() {
    let lab = scenario_lab();
    for (power, off) in [(json!({"statuses": [{"code": "ProvisioningState/succeeded"}, {"code": "PowerState/deallocated"}]}), true), (json!({"statuses": [{"code": "PowerState/running"}]}), false), (Value::Null, false)] {
        let api = FakeApi::lenient();
        let journal = Journal::in_memory().unwrap();
        journal.set_output("abc123", crate::engine::scenario_findings::SERVER_KEY, r#"{"vmId":"vm-1","library":"ok","data":"ok","vault":"ok"}"#).unwrap();
        for (key, value) in [("scenarioStorage", "ste7abc123aaaa"), ("scenarioVault", "kv-e7lab-abc123-bbbb"), (crate::engine::scenario_findings::PRINCIPAL_KEY, "p1")] {
            journal.set_output("abc123", key, value).unwrap();
        }
        api.expect(Method::Get, "resourceGroups/rg-e7lab-abc123-scenario?", 200, json!({"tags": {"e7lab": "abc123"}}))
            .expect(Method::Get, "vaults/kv-e7lab-abc123-bbbb?", 200, json!({}))
            .expect(Method::Get, "deployments/e7lab-scenario", 200, json!({"properties": {"provisioningState": "Succeeded"}}))
            .expect(Method::Get, "virtualMachines/vm-e7lab-abc123-web?$expand=instanceView&", 200, json!({"properties": {"vmId": "vm-1", "instanceView": power}}));
        policy_world(&api, false);
        let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: scenarios::CLOUD_STEP };
        let Inspection::Done { evidence } = scenarios::ScenarioCloud.inspect(&ctx).await.unwrap() else { panic!("built and set up") };
        assert_eq!(evidence.contains("Web server vm-e7lab-abc123-web is switched off."), off, "{evidence}");
    }
}

#[test]
fn a_vault_with_purge_protection_is_not_blamed_on_azure_policy() {
    use crate::engine::scenario_findings::{self as findings, Finding, Observed};
    let journal = Journal::in_memory().unwrap();
    let api = FakeApi::new();
    let lab = scenario_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: scenarios::CLOUD_STEP };
    // Reset keeps the vault, and someone turned purge protection on during a demo.
    let present = Finding::ALL.into_iter().filter(|f| !matches!(f, Finding::VaultNoPurgeProtection | Finding::SharedKey)).collect();
    let seen = Observed { present, purge_protected: true, ..Default::default() };
    let blocked = findings::record_blocked(&ctx, &seen, None).unwrap();
    assert_eq!(blocked[Finding::VaultNoPurgeProtection.id()], findings::PURGE_PROTECTED);
    assert!(blocked[Finding::SharedKey.id()].contains("Azure Policy"));
}

#[test]
fn a_set_up_run_that_said_nothing_readable_is_told_in_whole_sentences() {
    use crate::engine::scenario_findings::{self as findings};
    // The last line the run printed, on one line, in a sentence of its own.
    let reason = findings::nothing_readable("Reading package lists...\nbash: line 3:   jq: command not found\n\n");
    assert_eq!(reason, "The set-up run said nothing the app could read (bash: line 3: jq: command not found).");
    let shown = findings::not_set_up("vm-e7lab-abc123-web", &reason);
    assert_eq!(
        shown,
        "Web server vm-e7lab-abc123-web was not set up for the scenario. The set-up run said nothing the app could read (bash: line 3: jq: command not found). Choose Continue hydrating to try again."
    );
    assert_eq!(crate::engine::readable_message(&shown), shown, "shown as it is written");
    // Nothing printed at all: no empty brackets. A long line is cut at a word.
    assert_eq!(findings::nothing_readable(" \n"), "The set-up run said nothing the app could read.");
    let long = findings::nothing_readable(&"word ".repeat(80));
    assert!(long.ends_with("word…).") && long.chars().count() < 260, "{long}");
}

#[tokio::test]
async fn a_scenario_policy_keeps_private_is_built_within_it_and_says_what_was_not_set_up() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "scenarioStorage", "ste7abc123aaaa").unwrap();
    journal.set_output("abc123", "scenarioVault", "kv-e7lab-abc123-bbbb").unwrap();
    scenario_providers(&api);
    let refused = json!({"properties": {"provisioningState": "Failed", "error": {"code": "DeploymentFailed", "message": "At least one resource deployment operation failed.", "details": [
        {"code": "PublicAccessNotPermitted", "message": "Public access is not permitted on this storage account."},
        {"code": "InvalidParameter", "message": "The value of parameter linuxConfiguration.ssh.publicKeys.keyData is invalid."}]}}});
    let built = json!({"properties": {"provisioningState": "Succeeded", "outputs": {"publicIp": {"value": "20.1.2.3"}, "identityClientId": {"value": "0f1e2d3c-1111-2222-3333-444455556666"}, "identityPrincipalId": {"value": "p1"}}}});
    api.expect(Method::Get, "resourceGroups/rg-e7lab-abc123-scenario?", 200, json!({"tags": {"e7lab": "abc123"}, "properties": {"provisioningState": "Succeeded"}}))
        .expect(Method::Get, "vaults/kv-e7lab-abc123-bbbb?", 200, json!({}))
        .expect(Method::Get, "deployments/e7lab-scenario", 404, json!({"error": {"code": "DeploymentNotFound", "message": "not found"}}))
        .expect(Method::Get, "virtualMachines/vm-e7lab-abc123-web?", 404, json!({"error": {"code": "ResourceNotFound", "message": "not found"}}))
        .expect(Method::Put, "deployments/e7lab-scenario", 201, json!({}))
        .expect(Method::Get, "deployments/e7lab-scenario", 200, refused)
        .expect(Method::Put, "deployments/e7lab-scenario", 201, json!({}))
        .expect(Method::Get, "deployments/e7lab-scenario", 200, built)
        .expect(Method::Get, "virtualMachines/vm-e7lab-abc123-web?", 200, json!({"properties": {"vmId": "vm-1"}}))
        .expect(Method::Get, "vm-e7lab-abc123-web/instanceView", 200, json!({"statuses": [{"code": "PowerState/running"}], "vmAgent": {"statuses": [{"displayStatus": "Ready"}]}}));
    expect_run(&api, "preparing", r#"{"library": "ok", "data": "ok", "vault": "ok"}"#);
    policy_world(&api, false);
    let lab = scenario_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: scenarios::CLOUD_STEP };
    let message = scenarios::ScenarioCloud.apply(&ctx).await.unwrap();
    assert!(message.contains("with 8 findings") && message.contains("Another 4 could not be set up here"), "{message}");
    // Refused a public container: the same size again, with a private one.
    let deploys = api.calls_matching(Method::Put, "deployments/e7lab-scenario");
    let sent = |i: usize, key: &str| deploys[i].as_ref().unwrap().pointer(&format!("/properties/parameters/{key}/value")).unwrap().clone();
    assert_eq!((sent(0, "containerAccess"), sent(1, "containerAccess")), (json!("Blob"), json!("None")));
    assert_eq!(sent(0, "vmSize"), sent(1, "vmSize"));
    assert_eq!(sent(0, "sshPublicKey"), sent(1, "sshPublicKey"), "a server Azure has keeps its key");
    assert!(journal.output("abc123", "scenarioPrivateContainer").unwrap().is_some());
    // The web server was set up with the scenario's own names.
    let script = api.calls_matching(Method::Put, "runCommands/")[0].clone().unwrap()["properties"]["source"]["script"].as_str().unwrap().to_owned();
    assert!(script.contains("STORAGE = \"ste7abc123aaaa\"") && script.contains("0f1e2d3c-1111-2222-3333-444455556666") && !script.contains("@STORAGE@"));
    assert!(script.contains("ade7402a70667a727635d5c4c29495f4ff96f061f12539763f6f123973b465b0"), "the library is checked against its published checksum");
    // The build ran through, so the page lists the scenario already while
    // the check after it runs (and still, should that check fail).
    let view = scenario_view::view(&journal, "abc123", "sub-1", &lab.options).unwrap();
    assert!(!view.findings.is_empty() && !view.resources.is_empty(), "built, though the step is not marked Done yet");
    // The page shows what policy kept out as not set up, never as fixed.
    journal.set_step("abc123", scenarios::CLOUD_STEP, StepState::Done, "").unwrap();
    let view = scenario_view::view(&journal, "abc123", "sub-1", &lab.options).unwrap();
    let state = |id: &str| view.findings.iter().find(|f| f.id == id).map(|f| f.state).unwrap();
    use crate::engine::scenario_findings::FindingState as S;
    assert_eq!((state("ssh-open"), state("vulnerable-library"), state("sensitive-data"), state("storage-http")), (S::Present, S::Present, S::Present, S::Present));
    assert_eq!((state("public-container"), state("storage-open"), state("shared-key"), state("vault-open")), (S::Blocked, S::Blocked, S::Blocked, S::Blocked));
    assert!(view.findings.iter().filter(|f| f.state == S::Blocked).all(|f| f.note.contains("Azure Policy")));
    assert!(scenario_view::view_lines(&view).iter().any(|l| l.starts_with("FINDING  NOT SET UP") && l.contains("reachable from the whole internet")));

    // Later Perception turns HTTPS-only on: that one is fixed; the blocked ones stay blocked.
    api.expect(Method::Get, "resourceGroups/rg-e7lab-abc123-scenario?", 200, json!({"tags": {"e7lab": "abc123"}}))
        .expect(Method::Get, "deployments/e7lab-scenario", 200, json!({"properties": {"provisioningState": "Succeeded"}}));
    policy_world(&api, true);
    match scenarios::ScenarioCloud.inspect(&ctx).await.unwrap() {
        Inspection::Done { evidence } => {
            assert!(evidence.contains("Fixed since it was built (1): Storage account ste7abc123aaaa accepts plain HTTP"), "{evidence}");
            assert!(evidence.contains("Not set up here (4)") && evidence.contains("Reset the scenario"), "{evidence}");
        }
        other => panic!("{other:?}"),
    }
    // Reset sets it up wrong again.
    crate::scenario_prepare(&journal, "abc123", "reset").unwrap();
    api.expect(Method::Get, "resourceGroups/rg-e7lab-abc123-scenario?", 200, json!({"tags": {"e7lab": "abc123"}}))
        .expect(Method::Get, "deployments/e7lab-scenario", 200, json!({"properties": {"provisioningState": "Succeeded"}}));
    policy_world(&api, true);
    match scenarios::ScenarioCloud.inspect(&ctx).await.unwrap() {
        Inspection::Needed { changes } => assert!(changes.iter().any(|c| c.contains("Set up again: Storage account ste7abc123aaaa accepts plain HTTP")), "{changes:?}"),
        other => panic!("{other:?}"),
    }
    // Send the signals again runs the step again, and keeps the last set
    // on record until the new one goes out.
    journal.set_output("abc123", scenarios::SIGNALS_AT, "2026-12-18 18:00").unwrap();
    crate::scenario_prepare(&journal, "abc123", "signals").unwrap();
    assert_eq!(journal.output("abc123", scenarios::SIGNALS_AT).unwrap().as_deref(), Some("2026-12-18 18:00"));
    let signals = StepCtx { step_id: scenarios::SIGNALS_STEP, ..ctx };
    assert!(matches!(scenarios::ScenarioSignals.inspect(&signals).await.unwrap(), Inspection::Needed { .. }));
}

/// A set-up that did not run through is not this server's set-up: the
/// record keeps why, without the server's id, so the next Continue
/// hydrating plans it again. A stop records nothing at all.
#[tokio::test]
async fn a_set_up_that_did_not_run_through_is_tried_again() {
    use crate::engine::scenario_findings::{self as findings, Names};
    let id = format!("s{}", std::process::id() % 100_000);
    let mut lab = scenario_lab();
    lab.lab_id = id.clone();
    let names = Names { lab_id: &id, storage: "ste7abc123aaaa", vault: "kv-e7lab-abc123-bbbb" };
    let journal = Journal::in_memory().unwrap();
    journal.set_output(&id, findings::CLIENT_KEY, "0f1e2d3c-1111-2222-3333-444455556666").unwrap();
    let running = json!({"statuses": [{"code": "PowerState/running"}], "vmAgent": {"statuses": [{"displayStatus": "Ready"}]}});

    // Run Command ends as failed: said, and not counted as set up.
    let api = FakeApi::lenient();
    api.expect(Method::Get, "/instanceView", 200, running.clone())
        .expect(Method::Put, "runCommands/e7lab-preparing", 201, json!({}))
        .expect(Method::Get, "runCommands/e7lab-preparing", 200, json!({"properties": {"instanceView": {"executionState": "Failed", "exitCode": 1, "error": "pip: no network"}}}));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: scenarios::CLOUD_STEP };
    let run = findings::set_up_server(&ctx, &names, "vm-1").await.unwrap();
    assert!(run.vm_id.is_none() && run.library.contains("Choose Continue hydrating to try again"), "{run:?}");
    assert_eq!(findings::server_run(&ctx).unwrap().unwrap().vm_id, None, "the next run sets it up again");

    // A run that reported counts, with what it could not do.
    let api = FakeApi::lenient();
    api.expect(Method::Get, "/instanceView", 200, running.clone());
    expect_run(&api, "preparing", r#"{"library": "ok", "data": "the storage account refused the upload", "vault": "ok"}"#);
    let ctx = StepCtx { api: &api, ..ctx };
    let run = findings::set_up_server(&ctx, &names, "vm-1").await.unwrap();
    assert_eq!((run.vm_id.as_deref(), run.library.as_str(), run.data.as_str()), (Some("vm-1"), "ok", "the storage account refused the upload"));
    assert_eq!(findings::server_run(&ctx).unwrap().unwrap().vm_id.as_deref(), Some("vm-1"));

    // Stopped while it ran: the step ends there, and the record is as it was.
    journal.delete_output(&id, findings::SERVER_KEY).unwrap();
    let api = FakeApi::lenient();
    api.expect(Method::Get, "/instanceView", 200, running)
        .expect(Method::Put, "runCommands/e7lab-preparing", 201, json!({}))
        .expect(Method::Get, "runCommands/e7lab-preparing", 200, json!({"properties": {"instanceView": {"executionState": "Running"}}}));
    crate::engine::stop::request(&id).unwrap();
    let ctx = StepCtx { api: &api, ..ctx };
    let error = findings::set_up_server(&ctx, &names, "vm-1").await.unwrap_err();
    crate::engine::stop::clear(&id);
    assert!(crate::engine::stop::is_stopped(&error), "{error}");
    assert!(findings::server_run(&ctx).unwrap().is_none(), "nothing recorded for a stop");
}

/// The step itself says so when the set-up did not run through (it used
/// to end as built and then fail on "Microsoft accepted the change but does
/// not show it yet"), and the next run does the set-up alone: nothing is
/// built again, so what was fixed since stays fixed.
#[tokio::test]
async fn a_set_up_that_fails_ends_the_step_with_its_reason_and_runs_alone_next_time() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "scenarioStorage", "ste7abc123aaaa").unwrap();
    journal.set_output("abc123", "scenarioVault", "kv-e7lab-abc123-bbbb").unwrap();
    let group = json!({"tags": {"e7lab": "abc123"}, "properties": {"provisioningState": "Succeeded"}});
    let built = json!({"properties": {"provisioningState": "Succeeded", "outputs": {"publicIp": {"value": "20.1.2.3"}, "identityClientId": {"value": "0f1e2d3c-1111-2222-3333-444455556666"}, "identityPrincipalId": {"value": "p1"}}}});
    let running = json!({"statuses": [{"code": "PowerState/running"}], "vmAgent": {"statuses": [{"displayStatus": "Ready"}]}});
    scenario_providers(&api);
    api.expect(Method::Get, "resourceGroups/rg-e7lab-abc123-scenario?", 200, group.clone())
        .expect(Method::Get, "vaults/kv-e7lab-abc123-bbbb?", 200, json!({}))
        .expect(Method::Get, "deployments/e7lab-scenario", 404, json!({"error": {"code": "DeploymentNotFound", "message": "not found"}}))
        .expect(Method::Get, "virtualMachines/vm-e7lab-abc123-web?", 404, json!({"error": {"code": "ResourceNotFound", "message": "not found"}}))
        .expect(Method::Put, "deployments/e7lab-scenario", 201, json!({}))
        .expect(Method::Get, "deployments/e7lab-scenario", 200, built.clone())
        .expect(Method::Get, "virtualMachines/vm-e7lab-abc123-web?", 200, json!({"properties": {"vmId": "vm-1"}}))
        .expect(Method::Get, "vm-e7lab-abc123-web/instanceView", 200, running.clone())
        .expect(Method::Put, "runCommands/e7lab-preparing", 201, json!({}))
        .expect(Method::Get, "runCommands/e7lab-preparing", 200, json!({"properties": {"instanceView": {"executionState": "Failed", "exitCode": 1, "error": "pip: no network"}}}));
    policy_world(&api, false);
    let lab = scenario_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: scenarios::CLOUD_STEP };
    let error = scenarios::ScenarioCloud.apply(&ctx).await.unwrap_err();
    assert_eq!(
        error,
        "Web server vm-e7lab-abc123-web was not set up for the scenario. Ended on vm-e7lab-abc123-web with Failed (exit code 1): preparing the scenario's web server. It said: pip: no network. Choose Continue hydrating to try again."
    );
    assert_eq!(crate::engine::readable_message(&error), error, "shown as it is written");
    // What was built is on record with why the server's two findings are not there.
    use crate::engine::scenario_findings::{self as findings, FindingState as S};
    let blocked = findings::blocked(&ctx).unwrap();
    assert!(blocked["vulnerable-library"].contains("pip: no network") && blocked["sensitive-data"].contains("pip: no network"), "{blocked:?}");
    assert_eq!(api.calls_matching(Method::Put, "deployments/e7lab-scenario").len(), 1);
    // The scenario is built and billing, so the page keeps showing it and
    // says what is left; a reset is not refused as "not built".
    journal.set_step("abc123", scenarios::CLOUD_STEP, StepState::Failed, &error).unwrap();
    let shown = scenario_view::view(&journal, "abc123", "sub-1", &lab.options).unwrap();
    assert!(shown.set_up_unfinished && !shown.reset_unfinished && !shown.resources.is_empty() && !shown.findings.is_empty(), "{shown:?}");
    assert!(scenario_view::view_lines(&shown).iter().any(|l| l.starts_with("SERVER   NOT SET UP")));
    assert!(crate::scenario_ready(&journal, "abc123", "reset").is_ok());
    // While the set-up runs again the scenario is shown, with nothing said about it yet.
    journal.set_step("abc123", scenarios::CLOUD_STEP, StepState::Running, "").unwrap();
    let shown = scenario_view::view(&journal, "abc123", "sub-1", &lab.options).unwrap();
    assert!(!shown.set_up_unfinished && !shown.resources.is_empty());

    // Perception turns HTTPS-only on, then Continue hydrating: the set-up alone.
    scenario_providers(&api);
    api.expect(Method::Get, "resourceGroups/rg-e7lab-abc123-scenario?", 200, group)
        .expect(Method::Get, "vaults/kv-e7lab-abc123-bbbb?", 200, json!({}))
        .expect(Method::Get, "deployments/e7lab-scenario", 200, built);
    policy_world(&api, true);
    api.expect(Method::Get, "virtualMachines/vm-e7lab-abc123-web?", 200, json!({"properties": {"vmId": "vm-1"}})).expect(Method::Get, "vm-e7lab-abc123-web/instanceView", 200, running);
    expect_run(&api, "preparing", r#"{"library": "ok", "data": "ok", "vault": "ok"}"#);
    policy_world(&api, true);
    let message = scenarios::ScenarioCloud.apply(&ctx).await.unwrap();
    assert!(message.starts_with("Set up web server vm-e7lab-abc123-web of the scenario in rg-e7lab-abc123-scenario: 7 findings"), "{message}");
    assert_eq!(api.calls_matching(Method::Put, "deployments/e7lab-scenario").len(), 1, "nothing is built again");
    journal.set_step("abc123", scenarios::CLOUD_STEP, StepState::Done, "").unwrap();
    let view = scenario_view::view(&journal, "abc123", "sub-1", &lab.options).unwrap();
    assert!(!view.set_up_unfinished);
    let state = |id: &str| view.findings.iter().find(|f| f.id == id).map(|f| f.state).unwrap();
    assert_eq!((state("vulnerable-library"), state("sensitive-data")), (S::Present, S::Present));
    assert_eq!(state("storage-http"), S::Fixed, "fixed since, not refused by Azure Policy");
    assert_eq!((state("public-container"), state("shared-key")), (S::Blocked, S::Blocked));
}

/// A set-up alone goes by the build's own record of what Azure refused. A
/// run cut off before that was written (the set-up failed and the read
/// after it failed too) builds again instead: a set-up alone would call
/// every finding Azure Policy refused "fixed since it was built".
#[tokio::test]
async fn a_set_up_alone_needs_the_builds_record_of_what_azure_refused() {
    use crate::engine::scenario_findings::{self as findings, FindingState as S};
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "scenarioStorage", "ste7abc123aaaa").unwrap();
    journal.set_output("abc123", "scenarioVault", "kv-e7lab-abc123-bbbb").unwrap();
    journal.set_output("abc123", findings::SERVER_KEY, r#"{"vmId":null,"library":"Azure could not be reached.","data":"Azure could not be reached.","vault":"Azure could not be reached."}"#).unwrap();
    let group = json!({"tags": {"e7lab": "abc123"}, "properties": {"provisioningState": "Succeeded"}});
    let built = json!({"properties": {"provisioningState": "Succeeded", "outputs": {"publicIp": {"value": "20.1.2.3"}, "identityClientId": {"value": "0f1e2d3c-1111-2222-3333-444455556666"}, "identityPrincipalId": {"value": "p1"}}}});
    let running = json!({"statuses": [{"code": "PowerState/running"}], "vmAgent": {"statuses": [{"displayStatus": "Ready"}]}});
    scenario_providers(&api);
    api.expect(Method::Get, "resourceGroups/rg-e7lab-abc123-scenario?", 200, group)
        .expect(Method::Get, "vaults/kv-e7lab-abc123-bbbb?", 200, json!({}))
        .expect(Method::Get, "deployments/e7lab-scenario", 200, built.clone())
        .expect(Method::Get, "virtualMachines/vm-e7lab-abc123-web?", 200, json!({"properties": {"vmId": "vm-1"}}))
        .expect(Method::Put, "deployments/e7lab-scenario", 201, json!({}))
        .expect(Method::Get, "deployments/e7lab-scenario", 200, built)
        .expect(Method::Get, "virtualMachines/vm-e7lab-abc123-web?", 200, json!({"properties": {"vmId": "vm-1"}}))
        .expect(Method::Get, "vm-e7lab-abc123-web/instanceView", 200, running);
    expect_run(&api, "preparing", r#"{"library": "ok", "data": "ok", "vault": "ok"}"#);
    policy_world(&api, false);
    let lab = scenario_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: scenarios::CLOUD_STEP };
    let message = scenarios::ScenarioCloud.apply(&ctx).await.unwrap();
    assert!(message.starts_with("Built the scenario in rg-e7lab-abc123-scenario"), "{message}");
    assert_eq!(api.calls_matching(Method::Put, "deployments/e7lab-scenario").len(), 1, "built again, so what Azure refused is judged again");
    journal.set_step("abc123", scenarios::CLOUD_STEP, StepState::Done, "").unwrap();
    let view = scenario_view::view(&journal, "abc123", "sub-1", &lab.options).unwrap();
    let state = |id: &str| view.findings.iter().find(|f| f.id == id).map(|f| f.state).unwrap();
    assert_eq!((state("public-container"), state("shared-key")), (S::Blocked, S::Blocked), "refused by Azure Policy, not fixed by someone");
}

/// A reset that failed or was stopped leaves its step not done while what
/// it resets is still there: the page keeps showing it and says the reset
/// is not finished, and the same reset again is not refused as "not built".
/// A flag left from before the thing was removed does not count.
#[test]
fn a_reset_that_did_not_finish_is_not_taken_for_a_scenario_that_is_not_built() {
    use crate::engine::identity;
    let journal = Journal::in_memory().unwrap();
    let lab = scenario_lab();
    let view = |journal: &Journal| scenario_view::view(journal, "abc123", "sub-1", &lab.options).unwrap();
    let entry = journal.record("abc123", scenarios::CLOUD_STEP, &Change::Created { label: "Resource group rg-e7lab-abc123-scenario".into(), delete_url: "https://management.azure.com/subscriptions/sub-1/resourceGroups/rg-e7lab-abc123-scenario?api-version=2021-04-01".into(), purge_url: None }).unwrap();
    journal.set_output("abc123", "scenarioStorage", "ste7abc123aaaa").unwrap();
    journal.set_step("abc123", scenarios::CLOUD_STEP, StepState::Done, "").unwrap();
    assert!(crate::scenario_ready(&journal, "abc123", "reset").is_ok() && !view(&journal).reset_unfinished);
    crate::scenario_prepare(&journal, "abc123", "reset").unwrap();
    journal.set_step("abc123", scenarios::CLOUD_STEP, StepState::Failed, "The scenario's deployment failed.").unwrap();
    assert!(crate::scenario_ready(&journal, "abc123", "reset").is_ok());
    let shown = view(&journal);
    assert!(shown.reset_unfinished && !shown.resources.is_empty(), "the scenario is still shown");
    assert!(scenario_view::view_lines(&shown).iter().any(|l| l.starts_with("RESET    NOT FINISHED | The last scenario-reset did not finish: run scenario-reset again")));
    // While the reset runs (in this window or on the command line) the
    // scenario is shown, and nothing says it did not finish.
    journal.set_step("abc123", scenarios::CLOUD_STEP, StepState::Running, "").unwrap();
    let shown = view(&journal);
    assert!(!shown.reset_unfinished && !shown.resources.is_empty(), "running is not unfinished");
    // A reset that ran through (its flag is gone and the findings are
    // listed) whose check afterwards failed or was cut off: the scenario
    // is built, reset and billing. It stays shown, and Reset can run again.
    journal.delete_output("abc123", scenarios::RESET).unwrap();
    journal.set_output("abc123", crate::engine::scenario_findings::FINDINGS_KEY, "[]").unwrap();
    journal.set_step("abc123", scenarios::CLOUD_STEP, StepState::Failed, "Azure could not be read.").unwrap();
    let shown = view(&journal);
    assert!(!shown.reset_unfinished && !shown.set_up_unfinished && !shown.resources.is_empty(), "{shown:?}");
    assert!(crate::scenario_ready(&journal, "abc123", "reset").is_ok());
    crate::scenario_prepare(&journal, "abc123", "reset").unwrap();
    // Removed since (Save cost, Dehydrate): neither the flag nor the old
    // findings build anything, and the flag goes with what it was about.
    journal.mark_undone(entry).unwrap();
    let refused = crate::scenario_ready(&journal, "abc123", "reset").unwrap_err();
    assert!(refused.contains("is not built"), "{refused}");
    assert!(!view(&journal).reset_unfinished && view(&journal).resources.is_empty());
    scenarios::forget_resets(&journal, "abc123").unwrap();
    assert!(journal.output("abc123", scenarios::RESET).unwrap().is_none(), "forgotten with the scenario");
    // The next Hydrate builds a new group and is cut off: that is a build
    // that did not finish, not a reset, and Reset builds nothing. (A new
    // group forgets the old one's findings before it is recorded.)
    journal.delete_output("abc123", crate::engine::scenario_findings::FINDINGS_KEY).unwrap();
    journal.record("abc123", scenarios::CLOUD_STEP, &Change::Created { label: "Resource group rg-e7lab-abc123-scenario".into(), delete_url: "https://management.azure.com/subscriptions/sub-1/resourceGroups/rg-e7lab-abc123-scenario?api-version=2021-04-01".into(), purge_url: None }).unwrap();
    let shown = view(&journal);
    assert!(!shown.reset_unfinished && !shown.set_up_unfinished && shown.resources.is_empty(), "{shown:?}");
    assert!(crate::scenario_ready(&journal, "abc123", "reset").is_err());

    // The option left out of the last run: its steps are done, but there is no domain.
    for step in [identity::SERVERS_STEP, identity::DOMAIN_STEP, identity::SENSOR_STEP] {
        journal.set_step("abc123", step, StepState::Done, "Not chosen in Lab options.").unwrap();
    }
    let shown = identity::view(&journal, "abc123").unwrap();
    assert!(!shown.built && !shown.domain_ready && !shown.domain_there && !shown.watched, "{shown:?}");

    // The domain's set-up of the weak spots: its servers are another step's.
    for step in [identity::SERVERS_STEP, identity::DOMAIN_STEP] {
        journal.set_step("abc123", step, StepState::Done, "").unwrap();
    }
    crate::scenario_prepare(&journal, "abc123", "identity-reset").unwrap();
    journal.set_step("abc123", identity::DOMAIN_STEP, StepState::Pending, "").unwrap();
    assert!(crate::scenario_ready(&journal, "abc123", "identity-reset").is_ok());
    let shown = identity::view(&journal, "abc123").unwrap();
    assert!(shown.reset_unfinished && shown.domain_there && !shown.domain_ready);
    assert!(identity::view_lines(&shown).iter().any(|l| l.starts_with("DOMAIN   RESET NOT FINISHED")));
    journal.set_step("abc123", identity::DOMAIN_STEP, StepState::Running, "").unwrap();
    let shown = identity::view(&journal, "abc123").unwrap();
    assert!(!shown.reset_unfinished && shown.domain_there, "running is not unfinished, and the domain is there");
    journal.set_step("abc123", identity::SERVERS_STEP, StepState::Pending, "Removed to save cost.").unwrap();
    assert!(crate::scenario_ready(&journal, "abc123", "identity-reset").is_err());
}

#[tokio::test]
async fn a_web_server_built_again_is_set_up_again() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "scenarioStorage", "ste7abc123aaaa").unwrap();
    journal.set_output("abc123", "scenarioVault", "kv-e7lab-abc123-bbbb").unwrap();
    journal.set_output("abc123", "scenarioIdentityPrincipalId", "p1").unwrap();
    journal.set_output("abc123", "scenarioServer", r#"{"vmId": "vm-old", "library": "ok", "data": "ok", "vault": "ok"}"#).unwrap();
    api.expect(Method::Get, "resourceGroups/rg-e7lab-abc123-scenario?", 200, json!({"tags": {"e7lab": "abc123"}}))
        .expect(Method::Get, "deployments/e7lab-scenario", 200, json!({"properties": {"provisioningState": "Succeeded"}}));
    policy_world(&api, false);
    let lab = scenario_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: scenarios::CLOUD_STEP };
    match scenarios::ScenarioCloud.inspect(&ctx).await.unwrap() {
        Inspection::Needed { changes } => assert!(changes[0].starts_with("Put the vulnerable library"), "{changes:?}"),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn defender_plans_are_recorded_with_what_was_there_and_put_back() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, "/providers/Microsoft.Security?", 200, json!({"registrationState": "Registered"}))
        .expect(Method::Get, "pricings/CloudPosture", 200, json!({"properties": {"pricingTier": "Free"}}))
        .expect(Method::Put, "pricings/CloudPosture", 200, json!({}))
        .expect(Method::Get, "pricings/KeyVaults", 200, json!({"properties": {"pricingTier": "Standard"}}));
    let lab = scenario_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: scenarios::PLANS_STEP };
    let message = scenarios::ScenarioDefender.apply(&ctx).await.unwrap();
    assert!(message.starts_with("Turned on Defender CSPM for subscription"), "{message}");
    let put = api.calls_matching(Method::Put, "pricings/CloudPosture")[0].clone().unwrap();
    assert_eq!(put.pointer("/properties/extensions/0/name"), Some(&json!("AgentlessVmScanning")));
    // A plan that was on already is not the lab's: nothing recorded for Key Vault.
    let entries = journal.open_entries("abc123").unwrap();
    assert_eq!(entries.len(), 1);
    // Dehydrate asks about it, and turns it off unless you keep it: it bills.
    let items = tenant_wide_items(&journal, "abc123", &steps::catalog()).unwrap();
    assert!(items.iter().any(|i| i.step_id == scenarios::PLANS_STEP && i.billing && i.default_undo), "{items:?}");
    // Undo: Azure answers with more than the lab set; only the tier counts.
    api.expect(Method::Get, "pricings/CloudPosture", 200, json!({"properties": {"pricingTier": "Standard", "freeTrialRemainingTime": "P29D", "extensions": []}}))
        .expect(Method::Put, "pricings/CloudPosture", 200, json!({}));
    assert!(matches!(super::undo(&api, Some("abc123"), &entries[0].change, false).await.unwrap(), UndoOutcome::Removed));
    let restored = api.calls_matching(Method::Put, "pricings/CloudPosture").last().cloned().unwrap().unwrap();
    assert_eq!(restored, json!({"properties": {"pricingTier": "Free"}}));
    // Someone turned it off already: nothing to put back.
    api.expect(Method::Get, "pricings/CloudPosture", 200, json!({"properties": {"pricingTier": "Free"}}));
    assert!(matches!(super::undo(&api, Some("abc123"), &entries[0].change, false).await.unwrap(), UndoOutcome::Removed));
    assert_eq!(api.calls_matching(Method::Put, "pricings/CloudPosture").len(), 2);
}

#[tokio::test]
async fn signals_ask_for_sample_alerts_of_the_plans_that_are_on_and_are_sent_once() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, "Microsoft.Security/pricings?", 200, json!({"value": [
            {"name": "CloudPosture", "properties": {"pricingTier": "Standard"}},
            {"name": "KeyVaults", "properties": {"pricingTier": "Standard"}},
            {"name": "VirtualMachines", "properties": {"pricingTier": "Free"}}
        ]}))
        .expect(Method::Get, "Microsoft.Security/locations?", 200, json!({"value": [{"name": "centralus"}]}))
        .expect(Method::Post, "locations/centralus/alerts/default/simulate", 202, json!(null))
        .expect(Method::Post, "/v1.0/me/sendMail", 202, json!(null));
    let lab = scenario_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: scenarios::SIGNALS_STEP };
    match scenarios::ScenarioSignals.inspect(&ctx).await.unwrap() {
        Inspection::Needed { changes } => assert!(changes.iter().any(|c| c.starts_with("Mail a harmless test phish to admin@contoso.onmicrosoft.com")), "{changes:?}"),
        other => panic!("{other:?}"),
    }
    let message = scenarios::ScenarioSignals.apply(&ctx).await.unwrap();
    assert!(message.contains("Asked Defender for Cloud for sample alerts (KeyVaults, StorageAccounts)."), "{message}");
    assert!(message.contains("Mailed a harmless test phish to admin@contoso.onmicrosoft.com") && !message.contains("Partly sent"), "{message}");
    assert_eq!(journal.output("abc123", scenarios::SIGNAL_KINDS).unwrap().as_deref(), Some("cloud,phish"));
    assert!(journal.output("abc123", scenarios::SIGNALS_PROBLEMS).unwrap().is_none());
    // The lure goes to your own mailbox only, says what it is, and links to example.com.
    let mail = api.calls_matching(Method::Post, "sendMail")[0].clone().unwrap();
    assert_eq!(mail.pointer("/message/toRecipients/0/emailAddress/address"), Some(&json!("admin@contoso.onmicrosoft.com")));
    assert_eq!(mail.pointer("/message/toRecipients").and_then(|v| v.as_array()).map(Vec::len), Some(1));
    let body = mail.pointer("/message/body/content").and_then(|v| v.as_str()).unwrap();
    assert!(body.contains("https://www.example.com/") && body.contains("ME7 Lab test message") && body.contains("harmless"), "{body}");
    assert!(!body.contains("<script"), "{body}");
    let body = api.calls_matching(Method::Post, "simulate")[0].clone().unwrap();
    assert_eq!(body, json!({"properties": {"kind": "Bundles", "bundles": ["KeyVaults", "StorageAccounts"]}}));
    match scenarios::ScenarioSignals.inspect(&ctx).await.unwrap() {
        Inspection::Done { evidence } => assert!(evidence.starts_with("Signals last sent on ") && evidence.contains("Send the signals again"), "{evidence}"),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn sample_alerts_go_where_azure_takes_them_when_the_home_location_does_not() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    // Seen on a lab subscription on 2026-12-18.
    let refused = json!({"error": {"code": "NoRegisteredProviderFound", "message": "No registered resource provider found for location 'westcentralus' and API version '2022-01-01' for type 'locations/alerts'. The supported api-versions are '2015-06-01-preview, 2022-01-01'. The supported locations are 'westeurope, centralus'."}});
    api.expect(Method::Get, "Microsoft.Security/pricings?", 200, json!({"value": []}))
        .expect(Method::Get, "Microsoft.Security/locations?", 200, json!({"value": [{"name": "westcentralus"}]}))
        .expect(Method::Post, "locations/westcentralus/alerts/default/simulate", 400, refused)
        .expect(Method::Post, "locations/centralus/alerts/default/simulate", 202, json!(null))
        .expect(Method::Post, "/v1.0/me/sendMail", 202, json!(null));
    let lab = scenario_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: scenarios::SIGNALS_STEP };
    let message = scenarios::ScenarioSignals.apply(&ctx).await.unwrap();
    assert!(message.contains("Asked Defender for Cloud for sample alerts (StorageAccounts).") && !message.contains("Partly"), "{message}");
    // The US location before the European one, for a lab in eastus2; never westeurope once one took it.
    assert!(api.calls_matching(Method::Post, "locations/westeurope").is_empty());
    assert_eq!(journal.output("abc123", scenarios::ALERT_LOCATION).unwrap().as_deref(), Some("centralus"));
    // The next set (Send the signals again) asks where it was taken last time, first.
    crate::scenario_prepare(&journal, "abc123", "signals").unwrap();
    api.expect(Method::Get, "Microsoft.Security/pricings?", 200, json!({"value": []}))
        .expect(Method::Get, "Microsoft.Security/locations?", 200, json!({"value": [{"name": "westcentralus"}]}))
        .expect(Method::Post, "locations/centralus/alerts/default/simulate", 202, json!(null))
        .expect(Method::Post, "/v1.0/me/sendMail", 202, json!(null));
    let again = scenarios::ScenarioSignals.apply(&ctx).await.unwrap();
    assert!(again.contains("Asked Defender for Cloud for sample alerts (StorageAccounts).") && !again.contains("Partly"), "{again}");
    assert!(journal.output("abc123", scenarios::SEND_AGAIN).unwrap().is_none(), "the new set is the one on record");
    assert!(matches!(scenarios::ScenarioSignals.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
    assert_eq!(api.calls_matching(Method::Post, "locations/westcentralus").len(), 1, "the refused location is not asked again");
    assert_eq!(journal.output("abc123", scenarios::ALERT_LOCATION).unwrap().as_deref(), Some("centralus"), "forgetting a set keeps it");
    assert_eq!(scenarios::alert_locations("NoRegisteredProviderFound: The supported locations are 'centralus, westeurope'.", "westeurope"), vec!["westeurope", "centralus"]);
    assert_eq!(scenarios::alert_locations("NoRegisteredProviderFound: The supported locations are 'West Europe, Central US'.", "koreacentral"), vec!["westeurope", "centralus"]);
    assert_eq!(scenarios::alert_locations("NoRegisteredProviderFound: The supported locations are 'westeurope, centralus'.", "eastus2"), vec!["centralus", "westeurope"]);
    assert!(scenarios::alert_locations("BadRequest: The supported locations are 'centralus'.", "eastus2").is_empty(), "only a location refusal moves the request");
}

#[tokio::test]
async fn sample_alerts_are_asked_first_where_azure_says_it_takes_them() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    // The Security provider's own list (seen 2026-12-19), in display names.
    let provider = json!({"namespace": "Microsoft.Security", "resourceTypes": [
        {"resourceType": "pricings", "locations": []},
        {"resourceType": "locations/alerts", "locations": ["West Europe", "Central US"]}]});
    api.expect(Method::Get, "Microsoft.Security/pricings?", 200, json!({"value": []}))
        .expect(Method::Get, "Microsoft.Security/locations?", 200, json!({"value": [{"name": "westcentralus"}]}))
        .expect(Method::Get, "providers/Microsoft.Security?api-version", 200, provider.clone())
        .expect(Method::Post, "locations/centralus/alerts/default/simulate", 202, json!(null))
        .expect(Method::Post, "/v1.0/me/sendMail", 202, json!(null));
    let lab = scenario_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: scenarios::SIGNALS_STEP };
    let message = scenarios::ScenarioSignals.apply(&ctx).await.unwrap();
    assert!(message.contains("Asked Defender for Cloud for sample alerts") && !message.contains("Partly"), "{message}");
    assert!(api.calls_matching(Method::Post, "locations/westcentralus").is_empty(), "the home location Azure does not offer is not asked");
    assert_eq!(scenarios::alert_types_locations(&provider, "eastus2"), vec!["centralus", "westeurope"]);
    assert_eq!(scenarios::alert_types_locations(&provider, "swedencentral"), vec!["westeurope", "centralus"]);
    assert!(scenarios::alert_types_locations(&json!({"resourceTypes": []}), "eastus2").is_empty());
}

#[tokio::test]
async fn signals_that_partly_go_out_say_so_and_keep_what_did_not_for_the_page() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let refused = json!({"error": {"code": "NoRegisteredProviderFound", "message": "No registered resource provider found for location 'westcentralus'. The supported locations are 'westcentralus'."}});
    api.expect(Method::Get, "Microsoft.Security/pricings?", 200, json!({"value": []}))
        .expect(Method::Get, "Microsoft.Security/locations?", 200, json!({"value": [{"name": "westcentralus"}]}))
        .expect(Method::Post, "locations/westcentralus/alerts/default/simulate", 400, refused)
        .expect(Method::Post, "/v1.0/me/sendMail", 202, json!(null));
    let lab = scenario_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: scenarios::SIGNALS_STEP };
    let message = scenarios::ScenarioSignals.apply(&ctx).await.unwrap();
    assert!(message.starts_with("Partly sent. Mailed a harmless test phish"), "{message}");
    assert!(message.contains("Defender for Cloud did not take the request for sample alerts. Azure does not offer this in the location the app asked for."), "{message}");
    assert!(!message.contains("/subscriptions/"), "no raw request in what the window shows: {message}");
    let problems = journal.output("abc123", scenarios::SIGNALS_PROBLEMS).unwrap().unwrap();
    assert!(problems.starts_with("Defender for Cloud did not take the request"), "{problems}");
    assert_eq!(journal.output("abc123", scenarios::SIGNAL_KINDS).unwrap().as_deref(), Some("phish"));
    match scenarios::ScenarioSignals.inspect(&ctx).await.unwrap() {
        // Later runs name that set's problems as history and leave the details to the page.
        Inspection::Done { evidence } => assert!(evidence.contains("Part of that set did not go out") && !evidence.contains("did not take the request") && evidence.ends_with("Send the signals again on Threat signals."), "{evidence}"),
        other => panic!("{other:?}"),
    }
    // The page and the command line show what did not go.
    let mut options = lab.options.clone();
    options.include_vm = false;
    journal.set_step("abc123", "perception-agents", StepState::Done, "").unwrap();
    let view = scenario_view::view(&journal, "abc123", "sub-1", &options).unwrap();
    assert_eq!(view.signal_problems.as_deref(), Some(problems.as_str()));
    assert!(scenario_view::view_lines(&view).iter().any(|l| l.starts_with("SIGNALS  NOT ALL SENT | Defender for Cloud did not take")));
    // Only the phish went: triage starts from the reported phish.
    let triage = view.playbooks.iter().find(|p| p.name == "Triage alert").unwrap();
    assert!(triage.how.starts_with("In Outlook as admin@contoso.onmicrosoft.com, open the test phish \"Action needed: confirm your payroll details"), "{}", triage.how);
    assert!(triage.how.contains("Report > Report phishing") && triage.how.contains("Choose that alert.") && !triage.how.contains("Defender for Cloud"), "{}", triage.how);
    let investigate = view.playbooks.iter().find(|p| p.name == "Investigate attack").unwrap();
    assert_eq!(investigate.how, "Choose the incident Defender makes from the test phish once you report it.");
    // A later set where everything went clears the problems.
    api.expect(Method::Get, "Microsoft.Security/pricings?", 200, json!({"value": []}))
        .expect(Method::Get, "Microsoft.Security/locations?", 200, json!({"value": [{"name": "centralus"}]}))
        .expect(Method::Post, "locations/centralus/alerts/default/simulate", 202, json!(null))
        .expect(Method::Post, "/v1.0/me/sendMail", 202, json!(null));
    scenarios::ScenarioSignals.apply(&ctx).await.unwrap();
    assert!(journal.output("abc123", scenarios::SIGNALS_PROBLEMS).unwrap().is_none());
}

fn vm_signals_lab() -> LabContext {
    let mut lab = scenario_lab();
    lab.options.include_vm = true;
    lab
}

/// The detection test through the VM's Run Command action: Azure accepts
/// it, runs it, and answers with what it printed.
fn expect_action(api: &FakeApi, output: &str) {
    let follow = "https://management.azure.com/subscriptions/sub-1/providers/Microsoft.Compute/locations/eastus2/operations/op-1?api-version=2024-07-01";
    api.expect_accepted(Method::Post, "virtualMachines/e7lab-abc123/runCommand?", follow)
        .expect(Method::Get, "operations/op-1", 200, json!({"status": "InProgress"}))
        .expect(Method::Get, "operations/op-1", 200, json!({"status": "Succeeded", "properties": {"output": {"value": [
            {"code": "ComponentStatus/StdOut/succeeded", "level": "Info", "message": output},
            {"code": "ComponentStatus/StdErr/succeeded", "level": "Info", "message": ""}]}}}));
}

fn expect_cloud_and_phish(api: &FakeApi) {
    api.expect(Method::Get, "Microsoft.Security/pricings?", 200, json!({"value": []}))
        .expect(Method::Get, "Microsoft.Security/locations?", 200, json!({"value": [{"name": "centralus"}]}))
        .expect(Method::Post, "locations/centralus/alerts/default/simulate", 202, json!(null))
        .expect(Method::Post, "/v1.0/me/sendMail", 202, json!(null));
}

/// A new VM's first records reach Defender minutes after it boots, and a
/// detection test run before then raises no alert (seen 2026-12-19): the
/// test waits until Defender has heard from the VM for ten minutes, and runs
/// after the other signals.
#[tokio::test]
async fn the_detection_test_waits_until_defender_has_heard_from_the_vm() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", "session-host", StepState::Done, "").unwrap();
    expect_cloud_and_phish(&api);
    let just_now = (chrono::Utc::now() - chrono::Duration::minutes(3)).to_rfc3339();
    let a_while_ago = (chrono::Utc::now() - chrono::Duration::minutes(25)).to_rfc3339();
    api.expect(Method::Post, "security/runHuntingQuery", 200, json!({"results": [{"First": null}]}))
        .expect(Method::Post, "security/runHuntingQuery", 200, json!({"results": [{"First": just_now}]}))
        .expect(Method::Post, "security/runHuntingQuery", 200, json!({"results": [{"First": a_while_ago}]}))
        .expect(Method::Get, "virtualMachines/e7lab-abc123/instanceView", 200, json!({"statuses": [{"code": "PowerState/running"}], "vmAgent": {"statuses": [{"displayStatus": "Ready"}]}}));
    expect_action(&api, "SENSE=Running");
    let lab = vm_signals_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: scenarios::SIGNALS_STEP };
    let message = scenarios::ScenarioSignals.apply(&ctx).await.unwrap();
    assert!(message.contains("Ran Defender for Endpoint's detection test on e7lab-abc123.") && !message.contains("Partly"), "{message}");
    assert_eq!(journal.output("abc123", scenarios::SIGNAL_KINDS).unwrap().as_deref(), Some("cloud,phish,endpoint"));
    assert_eq!(api.calls_matching(Method::Post, "runHuntingQuery").len(), 3);
    let query = api.calls_matching(Method::Post, "runHuntingQuery")[0].clone().unwrap()["Query"].as_str().unwrap().to_owned();
    assert!(query.contains("DeviceName startswith \"e7lab-abc123\"") && query.contains("min(Timestamp)"), "{query}");
    // The EDR test Learn gives for Windows clients, through the Run Command
    // action: through a managed run command it raised no alert.
    assert!(api.calls_matching(Method::Put, "runCommands/").is_empty());
    let run = api.calls_matching(Method::Post, "e7lab-abc123/runCommand?")[0].clone().unwrap();
    assert_eq!(run["commandId"], "RunPowerShellScript");
    let script: Vec<&str> = run["script"].as_array().unwrap().iter().filter_map(|l| l.as_str()).collect();
    assert!(script.iter().any(|l| l.contains("test-WDATP-test")) && script.last() == Some(&"\"SENSE=$sense\""), "{script:?}");
    assert_eq!(api.remaining(), 0);
}

#[tokio::test]
async fn a_vm_defender_has_not_heard_from_keeps_its_test_and_says_to_send_again() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", "session-host", StepState::Done, "").unwrap();
    expect_cloud_and_phish(&api);
    for _ in 0..40 {
        api.expect(Method::Post, "security/runHuntingQuery", 200, json!({"results": [{"First": null}]}));
    }
    let lab = vm_signals_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: scenarios::SIGNALS_STEP };
    let message = scenarios::ScenarioSignals.apply(&ctx).await.unwrap();
    assert!(message.starts_with("Partly sent.") && message.contains("Defender has not heard from e7lab-abc123 yet, so its detection test waits"), "{message}");
    assert!(api.calls_matching(Method::Post, "runCommand?").is_empty(), "no test that would raise nothing");
    assert_eq!(api.calls_matching(Method::Post, "runHuntingQuery").len(), 31, "asked for about 30 minutes, then gave up");
    assert_eq!(journal.output("abc123", scenarios::SIGNAL_KINDS).unwrap().as_deref(), Some("cloud,phish"));
}

#[tokio::test]
async fn a_lab_app_that_may_not_hunt_runs_the_detection_test_as_before() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", "session-host", StepState::Done, "").unwrap();
    expect_cloud_and_phish(&api);
    api.expect(Method::Post, "security/runHuntingQuery", 403, json!({"error": {"code": "Forbidden", "message": "Missing role permissions on the request. ThreatHunting.Read.All"}}))
        .expect(Method::Get, "virtualMachines/e7lab-abc123/instanceView", 200, json!({"statuses": [{"code": "PowerState/running"}], "vmAgent": {"statuses": [{"displayStatus": "Ready"}]}}));
    expect_action(&api, "SENSE=Stopped");
    let lab = vm_signals_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: scenarios::SIGNALS_STEP };
    let message = scenarios::ScenarioSignals.apply(&ctx).await.unwrap();
    assert!(message.contains("Ran Defender for Endpoint's detection test on e7lab-abc123.") && message.contains("sensor is not running on e7lab-abc123 yet"), "{message}");
    assert_eq!(journal.output("abc123", scenarios::SIGNAL_KINDS).unwrap().as_deref(), Some("cloud,phish"));
}

#[tokio::test]
async fn a_test_phish_the_lab_app_may_not_send_says_how_to_allow_it() {
    let journal = Journal::in_memory().unwrap();
    let lab = scenario_lab();
    let refused = FakeApi::new();
    refused.expect(Method::Post, "/v1.0/me/sendMail", 403, json!({"error": {"code": "ErrorAccessDenied", "message": "Access is denied. Check credentials and try again."}}));
    let ctx = StepCtx { lab: &lab, api: &refused, journal: &journal, step_id: scenarios::SIGNALS_STEP };
    let error = scenario_phish::send(&ctx).await.unwrap_err();
    assert!(error.contains("Mail.Send, added in 1.0.29") && error.contains("Set up this tenant again"), "{error}");
    let no_mailbox = FakeApi::new();
    no_mailbox.expect(Method::Post, "/v1.0/me/sendMail", 404, json!({"error": {"code": "MailboxNotEnabledForRESTAPI", "message": "The mailbox is either inactive, soft-deleted, or is hosted on-premise."}}));
    let ctx = StepCtx { lab: &lab, api: &no_mailbox, journal: &journal, step_id: scenarios::SIGNALS_STEP };
    let error = scenario_phish::send(&ctx).await.unwrap_err();
    assert!(error.contains("has no Exchange Online mailbox"), "{error}");
    assert!(journal.output("abc123", scenario_phish::PHISH_SUBJECT_KEY).unwrap().is_none(), "nothing recorded when nothing was sent");
}

#[test]
fn signals_sent_to_a_removed_scenario_are_sent_again_after_the_next_build() {
    let journal = Journal::in_memory().unwrap();
    for step in [scenarios::CLOUD_STEP, "session-host", scenarios::SIGNALS_STEP] {
        journal.set_step("abc123", step, StepState::Done, "").unwrap();
    }
    let set = [
        (scenarios::SIGNALS_AT, "2026-12-18 18:00"),
        (scenarios::SIGNALS_SENT, "Ran Defender for Endpoint's detection test on vm-e7lab-abc123."),
        (scenarios::SIGNALS_PROBLEMS, "The test phish was not sent."),
        (scenarios::SIGNAL_KINDS, "endpoint"),
        (scenario_phish::PHISH_TO, "admin@contoso.com"),
        (scenario_phish::PHISH_SUBJECT_KEY, "Your parcel"),
        (scenario_phish::PHISH_AT, "2026-12-18 18:00"),
    ];
    for (key, value) in set {
        journal.set_output("abc123", key, value).unwrap();
    }
    scenarios::forget_signals(&journal, "abc123").unwrap();
    assert_eq!(journal.step_state("abc123", scenarios::SIGNALS_STEP).unwrap(), StepState::Done, "nothing was removed");
    // Save cost removed the scenario's resource group.
    journal.set_step("abc123", scenarios::CLOUD_STEP, StepState::Pending, "").unwrap();
    scenarios::forget_signals(&journal, "abc123").unwrap();
    assert_eq!(journal.step_state("abc123", scenarios::SIGNALS_STEP).unwrap(), StepState::Pending);
    // Nothing describes the set that is history: no 'not sent yet' next to its sentences.
    for (key, _) in set {
        assert!(journal.output("abc123", key).unwrap().is_none(), "{key} forgotten");
    }
    let view = scenario_view::view(&journal, "abc123", "sub-1", &scenario_lab().options).unwrap();
    assert_eq!((view.signals_at, view.signals, view.signal_problems), (None, None, None));
}

/// A run with an option off marks its steps done with nothing built. Turned
/// on and saved, the option builds only with the next Hydrate: until then
/// the page names no scenario and no address to test.
#[test]
fn what_lab_options_left_out_is_not_shown_as_built() {
    let journal = Journal::in_memory().unwrap();
    let mut options = scenario_lab().options;
    options.juice_shop = true;
    (options.juice_domain, options.juice_host) = ("contoso.com".into(), "juice".into());
    let steps = [scenarios::CLOUD_STEP, scenarios::PLANS_STEP, "juice-domain"];
    for step in ["perception-agents", "personas"].iter().chain(&steps) {
        journal.set_step("abc123", step, StepState::Done, "").unwrap();
    }
    let pen_test = |options: &LabOptions| {
        let view = scenario_view::view(&journal, "abc123", "sub-1", options).unwrap();
        let state = view.playbooks.iter().find(|p| p.name == "Run web pen test").unwrap().state;
        (view.resources.is_empty(), view.defender_plans, state)
    };
    assert_eq!(pen_test(&options), (false, true, "ready"));
    let off = LabOptions { juice_shop: false, ..options.clone() };
    assert_eq!(pen_test(&off), (false, true, "waiting"), "the host name is still filled in, but nothing serves it");
    for step in steps {
        journal.set_step("abc123", step, StepState::Done, "Not chosen in Lab options.").unwrap();
    }
    assert_eq!(pen_test(&options), (true, false, "waiting"));
}

#[test]
fn a_set_that_raised_no_alert_leaves_the_alert_playbooks_waiting() {
    let journal = Journal::in_memory().unwrap();
    for step in ["perception-agents", "personas", scenarios::CLOUD_STEP, scenarios::PLANS_STEP, scenarios::SIGNALS_STEP] {
        journal.set_step("abc123", step, StepState::Done, "").unwrap();
    }
    // The detection test ran before the sensor did, and the rest did not go.
    journal.set_output("abc123", scenarios::SIGNALS_AT, "2026-12-18 18:00").unwrap();
    journal.set_output("abc123", scenarios::SIGNALS_SENT, "Ran Defender for Endpoint's detection test on vm-e7lab-abc123.").unwrap();
    journal.set_output("abc123", scenarios::SIGNALS_PROBLEMS, "The test phish was not sent.").unwrap();
    journal.set_output("abc123", scenarios::SIGNAL_KINDS, "").unwrap();
    let view = scenario_view::view(&journal, "abc123", "sub-1", &scenario_lab().options).unwrap();
    for name in ["Triage alert", "Investigate attack"] {
        let playbook = view.playbooks.iter().find(|p| p.name == name).unwrap();
        assert_eq!(playbook.state, "waiting", "{name}");
        assert!(playbook.how.starts_with("Nothing in the last set raises an alert"), "{}", playbook.how);
    }
    assert!(view.signal_problems.is_some(), "what did not go out still shows");
    // A set from before 1.0.29 named no kinds and counts as the test alert and sample alerts.
    journal.delete_output("abc123", scenarios::SIGNAL_KINDS).unwrap();
    let view = scenario_view::view(&journal, "abc123", "sub-1", &scenario_lab().options).unwrap();
    assert_eq!(view.playbooks.iter().find(|p| p.name == "Triage alert").unwrap().state, "ready");
}

#[test]
fn the_playbook_list_says_what_the_lab_gives_each_playbook() {
    let journal = Journal::in_memory().unwrap();
    let mut options = scenario_lab().options;
    for step in ["perception-agents", "personas", scenarios::CLOUD_STEP, scenarios::PLANS_STEP] {
        journal.set_step("abc123", step, StepState::Done, "").unwrap();
    }
    journal.set_output("abc123", scenarios::SIGNALS_AT, "2026-12-18 18:00").unwrap();
    let view = scenario_view::view(&journal, "abc123", "sub-1", &options).unwrap();
    assert_eq!(view.playbooks.len(), 13);
    let get = |v: &scenario_view::ScenarioView, name: &str| v.playbooks.iter().find(|p| p.name == name).cloned().unwrap();
    assert_eq!(get(&view, "Identify attack paths").state, "ready");
    assert_eq!(get(&view, "Identify attack paths").value, "sub-1");
    assert_eq!(get(&view, "Assess identity risks").value, "sub-1 / id-e7lab-abc123-web");
    assert_eq!(get(&view, "Triage alert").state, "ready");
    // Without the lab's Active Directory, the identity paths playbook waits for that Lab option.
    let paths = get(&view, "Close identity attack paths used in your environment");
    assert_eq!((paths.state, paths.source), ("waiting", "identity"));
    assert!(paths.how.contains("Turn on Active Directory and Defender for Identity in Lab options"), "{}", paths.how);
    assert_eq!(get(&view, "Run web pen test").state, "waiting");
    // With Juice Shop on your domain, the web playbooks get its address.
    options.juice_shop = true;
    options.juice_domain = "contoso.com".into();
    options.juice_host = "juice".into();
    journal.set_step("abc123", "juice-domain", StepState::Done, "").unwrap();
    let view = scenario_view::view(&journal, "abc123", "sub-1", &options).unwrap();
    assert_eq!((get(&view, "Run web pen test").state, get(&view, "Run web pen test").value.as_str()), ("ready", "juice.contoso.com"));
    assert_eq!(get(&view, "Protect web app").state, "partly");
    // Before Perception is set up, everything the lab could give waits for it.
    journal.set_step("abc123", "perception-agents", StepState::Pending, "").unwrap();
    let view = scenario_view::view(&journal, "abc123", "sub-1", &options).unwrap();
    assert!(view.playbooks.iter().all(|p| p.state == "waiting" || p.state == "unavailable"));
    // Every line reads as whole sentences the window can translate.
    assert!(view.playbooks.iter().all(|p| p.how.ends_with('.')));
}

/// A policy of the organization can close a finding soon after the build
/// (the subscription's governance app removed the SSH rule, 2026-12-19): the
/// playbook texts stop offering what is no longer there.
#[test]
fn playbook_texts_follow_the_findings_the_scenario_still_shows() {
    use crate::engine::scenario_findings::{FindingState, FindingView, FINDINGS_KEY};
    let journal = Journal::in_memory().unwrap();
    let options = scenario_lab().options;
    for step in ["perception-agents", scenarios::CLOUD_STEP, scenarios::PLANS_STEP] {
        journal.set_step("abc123", step, StepState::Done, "").unwrap();
    }
    let get = |v: &scenario_view::ScenarioView, name: &str| v.playbooks.iter().find(|p| p.name == name).cloned().unwrap().how;
    let finding = |id: &str, state: FindingState| FindingView { id: id.into(), text: String::new(), state, note: String::new(), resource: String::new(), short: String::new(), playbooks: vec![] };
    let keep = |list: Vec<FindingView>| journal.set_output("abc123", FINDINGS_KEY, &serde_json::to_string(&list).unwrap()).unwrap();
    // As built.
    let identity = |state| finding("over-privileged-identity", state);
    keep(vec![finding("ssh-open", FindingState::Present), identity(FindingState::Present), finding("storage-http", FindingState::Present)]);
    let view = scenario_view::view(&journal, "abc123", "sub-1", &options).unwrap();
    assert!(get(&view, "Reduce exposures risk").ends_with("such as the open SSH port or the storage account that accepts plain HTTP."));
    // SSH closed since.
    keep(vec![finding("ssh-open", FindingState::Fixed), identity(FindingState::Present), finding("storage-http", FindingState::Present)]);
    let view = scenario_view::view(&journal, "abc123", "sub-1", &options).unwrap();
    // The Recon Agent needs no open port: the path runs through the identity.
    let state = |v: &scenario_view::ScenarioView| v.playbooks.iter().find(|p| p.name == "Identify attack paths").unwrap().state;
    assert!(get(&view, "Identify attack paths").contains("No port needs to be open for this."));
    assert_eq!(state(&view), "ready");
    assert!(get(&view, "Reduce exposures risk").ends_with("such as the storage account that accepts plain HTTP."));
    // Nothing of the examples left.
    keep(vec![finding("ssh-open", FindingState::Blocked), identity(FindingState::Fixed), finding("storage-http", FindingState::Fixed)]);
    let view = scenario_view::view(&journal, "abc123", "sub-1", &options).unwrap();
    assert!(get(&view, "Reduce exposures risk").ends_with("that the scenario's findings list as present."));
    assert_eq!(state(&view), "partly");
    assert!(get(&view, "Identify attack paths").contains("may report a shorter path or none"));
}

#[test]
fn the_scenario_tree_names_what_was_built_and_which_playbooks_and_agents_use_it() {
    use crate::engine::scenario_findings::{self as findings, FindingState, FindingView};
    let journal = Journal::in_memory().unwrap();
    for step in ["perception-agents", "personas", scenarios::CLOUD_STEP, scenarios::PLANS_STEP, scenarios::SIGNALS_STEP] {
        journal.set_step("abc123", step, StepState::Done, "").unwrap();
    }
    for (key, value) in [("scenarioStorage", "ste7abc123x"), ("scenarioVault", "kv-e7lab-abc123-1a2b"), ("scenarioPublicIp", "20.1.2.3"), (scenarios::SIGNALS_AT, "2026-12-18 18:00"), (scenarios::SIGNAL_KINDS, "endpoint,phish")] {
        journal.set_output("abc123", key, value).unwrap();
    }
    // Findings kept before 1.0.30 have only their text: they are placed when read.
    let old = [("ssh-open", FindingState::Present), ("over-privileged-identity", FindingState::Present), ("vault-open", FindingState::Blocked)]
        .map(|(id, state)| FindingView { id: id.into(), text: "t.".into(), state, note: String::new(), resource: String::new(), short: String::new(), playbooks: vec![] });
    let stored = serde_json::to_value(&old).unwrap();
    let stored: Vec<serde_json::Value> = stored.as_array().unwrap().iter().map(|f| serde_json::json!({"id": f["id"], "text": f["text"], "state": f["state"], "note": ""})).collect();
    journal.set_output("abc123", findings::FINDINGS_KEY, &serde_json::to_string(&stored).unwrap()).unwrap();

    let view = scenario_view::view(&journal, "abc123", "sub-1", &scenario_lab().options).unwrap();
    let kinds: Vec<(&str, &str, &str)> = view.resources.iter().map(|r| (r.kind, r.name.as_str(), r.address.as_str())).collect();
    assert_eq!(kinds, [("web-server", "vm-e7lab-abc123-web", "20.1.2.3"), ("identity", "id-e7lab-abc123-web", ""), ("vault", "kv-e7lab-abc123-1a2b", ""), ("storage", "ste7abc123x", "")]);
    assert!(view.defender_plans);
    assert_eq!(view.signal_kinds, ["endpoint", "phish"]);
    let ssh = view.findings.iter().find(|f| f.id == "ssh-open").unwrap();
    assert_eq!((ssh.resource.as_str(), ssh.short.as_str()), ("web-server", "SSH (port 22) is open to the internet."));
    assert_eq!(ssh.playbooks, ["Identify attack paths", "Reduce exposures risk"]);
    assert_eq!(view.findings.iter().find(|f| f.id == "over-privileged-identity").unwrap().playbooks, ["Assess identity risks", "Identify attack paths"]);
    assert_eq!(view.findings.iter().find(|f| f.id == "vault-open").unwrap().resource, "vault");

    // Every finding sits on a resource the view names, and every playbook it
    // names is one of the 13, with its agents and the part of the lab it uses.
    let names: Vec<&str> = view.playbooks.iter().map(|p| p.name).collect();
    for f in findings::Finding::ALL {
        assert!(["web-server", "identity", "vault", "storage"].contains(&f.resource()));
        assert!(f.short().ends_with('.'), "a whole sentence the window can translate: {}", f.short());
        assert!(f.playbooks().iter().all(|p| names.contains(p)), "{:?}", f.playbooks());
    }
    for p in &view.playbooks {
        assert!(!p.agents.is_empty() && p.agents.iter().all(|a| a.ends_with("Agent")), "{}: {:?}", p.name, p.agents);
        assert_eq!(p.teams.len(), p.agents.len(), "{}", p.name);
        assert!(["scenario", "signals", "personas", "juice", "threat-intelligence", "identity", "none"].contains(&p.source), "{}", p.source);
    }
    let triage = view.playbooks.iter().find(|p| p.name == "Triage alert").unwrap();
    assert_eq!((triage.agents, triage.source), (&["Triage Agent"][..], "signals"));
    assert_eq!(view.playbooks.iter().find(|p| p.name == "Protect web app").unwrap().agents, ["Web App Pen Test Agent", "Web App Risk Reduction Agent"]);

    // The command line prints the same tree.
    let lines = scenario_view::view_lines(&view);
    assert!(lines.contains(&"RESOURCE web-server  vm-e7lab-abc123-web 20.1.2.3".to_owned()), "{lines:#?}");
    let ssh = lines.iter().position(|l| l.starts_with("FINDING  PRESENT") && l.contains("t.")).unwrap();
    assert_eq!(lines[ssh + 1], "  USED BY Identify attack paths, Reduce exposures risk");
    let blocked = lines.iter().position(|l| l.starts_with("FINDING  NOT SET UP")).unwrap();
    assert!(!lines[blocked + 1].starts_with("  USED BY"), "only a finding there to find names its playbooks");
    let triage = lines.iter().position(|l| l.starts_with("PLAYBOOK") && l.contains("Triage alert")).unwrap();
    assert_eq!(lines[triage + 1], "  AGENTS  Triage Agent (blue team)");

    // Before the scenario is built, it names no resources.
    journal.set_step("abc123", scenarios::CLOUD_STEP, StepState::Pending, "").unwrap();
    assert!(scenario_view::view(&journal, "abc123", "sub-1", &scenario_lab().options).unwrap().resources.is_empty());
}

#[test]
fn the_scenario_server_key_has_no_private_key_and_is_a_valid_ed25519_key() {
    use base64::Engine as _;
    let key = scenarios::unusable_ssh_key();
    let parts: Vec<&str> = key.split(' ').collect();
    assert_eq!(parts[0], "ssh-ed25519");
    let blob = base64::engine::general_purpose::STANDARD.decode(parts[1]).unwrap();
    assert_eq!(&blob[..4], &11u32.to_be_bytes());
    assert_eq!(&blob[4..15], b"ssh-ed25519");
    assert_eq!(&blob[15..19], &32u32.to_be_bytes());
    assert_eq!(blob.len(), 51);
    assert_ne!(key, scenarios::unusable_ssh_key(), "random each time");
    // A real point on the curve: Azure refuses 32 random bytes (seen 2026-12-18:
    // "The value of parameter linuxConfiguration.ssh.publicKeys.keyData is invalid").
    let point: [u8; 32] = blob[19..51].try_into().unwrap();
    assert!(ed25519_dalek::VerifyingKey::from_bytes(&point).is_ok());
    for _ in 0..50 {
        let again = base64::engine::general_purpose::STANDARD.decode(scenarios::unusable_ssh_key().split(' ').nth(1).unwrap()).unwrap();
        assert!(ed25519_dalek::VerifyingKey::from_bytes(&again[19..51].try_into().unwrap()).is_ok());
    }
}

#[test]
fn the_scenario_template_takes_exactly_the_parameters_the_app_sends() {
    let template: serde_json::Value = serde_json::from_str(scenarios::TEMPLATE).unwrap();
    let mut wanted: Vec<String> = template["parameters"].as_object().unwrap().keys().cloned().collect();
    let size = crate::engine::steps::VmSize { name: "Standard_D2als_v6".into(), disk_controller: "NVMe" };
    let key = scenarios::unusable_ssh_key();
    let build = scenarios::Build { size: &size, storage: "ste7abc123aaaa", vault: "kv-e7lab-abc123-bbbb", ssh_key: &key, public_container: false };
    let sent = scenarios::parameters("abc123", "eastus2", &build);
    assert_eq!(sent["containerAccess"]["value"], "None");
    assert_eq!(sent["sshPublicKey"]["value"], json!(key));
    assert_eq!((sent["vmSize"]["value"].as_str(), sent["diskControllerType"]["value"].as_str()), (Some("Standard_D2als_v6"), Some("NVMe")));
    let mut given: Vec<String> = sent.as_object().unwrap().keys().cloned().collect();
    wanted.sort();
    given.sort();
    assert_eq!(wanted, given);
    // Nothing in it is a secret anyone needs: the vault's value is made up.
    assert!(sent["fakeSecret"]["value"].as_str().unwrap().starts_with("NotARealPassword-"));
}

/// Seen live on 1.0.31-12: Send the signals again stopped halfway (the
/// window was closed) and the earlier set's record was gone, so the alerts
/// it had raised were no longer counted. The record stays until a new set
/// goes out, and Continue hydrating sends the new set.
#[tokio::test]
async fn a_new_set_that_does_not_go_out_leaves_the_last_set_on_record() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let lab = scenario_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: scenarios::SIGNALS_STEP };
    for (key, value) in [(scenarios::SIGNALS_AT, "2026-12-19 16:21"), (scenarios::SIGNAL_KINDS, "cloud,phish"), (scenarios::SIGNALS_SENT, "Asked Defender for Cloud for sample alerts (StorageAccounts).")] {
        journal.set_output("abc123", key, value).unwrap();
    }
    crate::scenario_prepare(&journal, "abc123", "signals").unwrap();
    // Nothing answers: no sample alerts, no mail.
    assert!(scenarios::ScenarioSignals.apply(&ctx).await.is_err());
    assert_eq!(journal.output("abc123", scenarios::SIGNALS_AT).unwrap().as_deref(), Some("2026-12-19 16:21"));
    assert_eq!(journal.output("abc123", scenarios::SIGNAL_KINDS).unwrap().as_deref(), Some("cloud,phish"));
    assert!(matches!(scenarios::ScenarioSignals.inspect(&ctx).await.unwrap(), Inspection::Needed { .. }), "the new set is still to send");
    // Dehydrate forgets the set and the request together.
    scenarios::forget_signal_set(&journal, "abc123").unwrap();
    assert!(journal.output("abc123", scenarios::SEND_AGAIN).unwrap().is_none());
}

/// Every Perception agent the app names has its team, so the window can draw
/// it in the team's colour: red attacks, blue detects, green fixes.
#[test]
fn every_perception_agent_has_its_team() {
    use crate::engine::perception::{agent_team, PERCEPTION_AGENTS};
    for agent in PERCEPTION_AGENTS {
        assert!(agent_team(agent).is_some(), "{agent} has no team");
    }
    for (playbook, agents, _) in scenario_view::PLAYBOOK_AGENTS {
        for agent in *agents {
            assert!(agent_team(agent).is_some(), "{playbook}: {agent} has no team");
        }
    }
    assert_eq!(agent_team("Recon Agent"), Some("red"));
    assert_eq!(agent_team("WebAppPenTestAgent"), Some("red"), "the agent identity's name, without spaces");
    assert_eq!(agent_team("Triage Agent"), Some("blue"));
    assert_eq!(agent_team("Detection Authoring Agent"), Some("blue"));
    assert_eq!(agent_team("Identity Risk Reduction Agent"), Some("green"));
    assert_eq!(agent_team("Web App Risk Reduction Agent"), Some("green"));
    assert_eq!(agent_team("Threat Hunting Agent"), Some("blue"), "as the portal colours its tile");
    assert_eq!(agent_team("Incident Remediation Agent"), Some("green"), "as the portal colours its tile");
    assert_eq!(PERCEPTION_AGENTS.len(), 12);
    assert_eq!(agent_team("Triage Agent (Security Copilot)"), None, "not Perception's agent");
}

/// A run that was cut short left Azure building the scenario: the vault is
/// not there yet, and the one being made is the lab's.
#[tokio::test]
async fn a_vault_azure_is_still_making_keeps_its_name() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    scenario_providers(&api);
    journal.set_output("abc123", "scenarioStorage", "ste7abc123old00001").unwrap();
    journal.set_output("abc123", "scenarioVault", "kv-e7lab-abc123-old1").unwrap();
    let running = json!({"properties": {"provisioningState": "Running"}});
    api.expect(Method::Get, "resourceGroups/rg-e7lab-abc123-scenario?", 200, json!({"tags": {"e7lab": "abc123"}, "properties": {"provisioningState": "Succeeded"}}))
        .expect(Method::Get, "deployments/e7lab-scenario", 200, running.clone())
        .expect(Method::Get, "deployments/e7lab-scenario", 200, running)
        .expect(Method::Get, "deployments/e7lab-scenario", 200, built_scenario("ste7abc123old00001", "kv-e7lab-abc123-old1"));
    let lab = scenario_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: scenarios::CLOUD_STEP };
    scenarios::ScenarioCloud.apply(&ctx).await.unwrap();
    assert_eq!(journal.output("abc123", "scenarioVault").unwrap().as_deref(), Some("kv-e7lab-abc123-old1"));
    assert!(api.calls_matching(Method::Put, "deployments/e7lab-scenario").is_empty(), "waited for, not sent again");
}

/// A run cut short after some signals went out sends only the others next
/// time: no second set of sample alerts, no second test phish.
#[tokio::test]
async fn a_set_of_signals_cut_short_goes_on_with_the_ones_left() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", scenarios::SENT_SO_FAR, r#"{"at":"2026-12-24 09:00","sent":[["cloud","Asked Defender for Cloud for sample alerts (KeyVaults)."]]}"#).unwrap();
    api.expect(Method::Post, "/v1.0/me/sendMail", 202, json!(null));
    let lab = scenario_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: scenarios::SIGNALS_STEP };
    let message = scenarios::ScenarioSignals.apply(&ctx).await.unwrap();
    assert!(message.starts_with("Asked Defender for Cloud for sample alerts (KeyVaults). Mailed a harmless test phish"), "{message}");
    assert!(api.calls_matching(Method::Post, "simulate").is_empty(), "the sample alerts were asked for already");
    assert_eq!(journal.output("abc123", scenarios::SIGNAL_KINDS).unwrap().as_deref(), Some("cloud,phish"));
    assert_eq!(journal.output("abc123", scenarios::SIGNALS_AT).unwrap().as_deref(), Some("2026-12-24 09:00"), "its alerts are looked for from the first signal on");
    assert!(journal.output("abc123", scenarios::SENT_SO_FAR).unwrap().is_none(), "the next set starts from nothing");

    // Send the signals again asks for a whole new set.
    journal.set_output("abc123", scenarios::SENT_SO_FAR, "{}").unwrap();
    crate::commands::scenarios::scenario_prepare(&journal, "abc123", "signals").unwrap();
    assert!(journal.output("abc123", scenarios::SENT_SO_FAR).unwrap().is_none());

    // So does Save cost, which removed what the first ones were sent to.
    journal.set_output("abc123", scenarios::SENT_SO_FAR, "{}").unwrap();
    journal.set_step("abc123", scenarios::SIGNALS_STEP, StepState::Pending, "").unwrap();
    scenarios::forget_signals(&journal, "abc123").unwrap();
    assert!(journal.output("abc123", scenarios::SENT_SO_FAR).unwrap().is_none());
}

/// Azure can turn a plan on and still fail its extension, inside a 200: the
/// step does not call that done, and sends the lab's own plan again.
#[tokio::test]
async fn a_plan_whose_extension_failed_is_not_done() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let lab = scenario_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: scenarios::PLANS_STEP };
    let half = json!({"properties": {"pricingTier": "Standard", "extensions": [{"name": "AgentlessVmScanning", "isEnabled": "True", "operationStatus": {"code": "Failed", "message": "No permission"}}]}});
    let good = json!({"properties": {"pricingTier": "Standard", "extensions": [{"name": "AgentlessVmScanning", "isEnabled": "True", "operationStatus": {"code": "Succeeded"}}]}});
    let vaults = json!({"properties": {"pricingTier": "Standard"}});
    api.expect(Method::Get, "/providers/Microsoft.Security?", 200, json!({"registrationState": "Registered"}))
        .expect(Method::Get, "pricings/CloudPosture", 200, json!({"properties": {"pricingTier": "Free"}}))
        .expect(Method::Put, "pricings/CloudPosture", 200, half.clone());
    let error = scenarios::ScenarioDefender.apply(&ctx).await.unwrap_err();
    assert!(error.contains("AgentlessVmScanning: No permission"), "{error}");
    api.expect(Method::Get, "pricings/CloudPosture", 200, half.clone()).expect(Method::Get, "pricings/KeyVaults", 200, vaults.clone());
    let Inspection::Needed { changes } = scenarios::ScenarioDefender.inspect(&ctx).await.unwrap() else { panic!("half on") };
    assert!(changes[0].contains("agentless scanning for machines again"), "{changes:?}");
    api.expect(Method::Get, "/providers/Microsoft.Security?", 200, json!({"registrationState": "Registered"}))
        .expect(Method::Get, "pricings/CloudPosture", 200, half.clone())
        .expect(Method::Put, "pricings/CloudPosture", 200, good)
        .expect(Method::Get, "pricings/KeyVaults", 200, vaults.clone());
    scenarios::ScenarioDefender.apply(&ctx).await.unwrap();
    assert_eq!(api.calls_matching(Method::Put, "pricings/CloudPosture").len(), 2);
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1, "recorded once, with what was there before the lab");
    // A plan that was yours is only reported, never sent.
    let journal = Journal::in_memory().unwrap();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: scenarios::PLANS_STEP };
    api.expect(Method::Get, "pricings/CloudPosture", 200, half).expect(Method::Get, "pricings/KeyVaults", 200, vaults);
    let Inspection::Done { evidence } = scenarios::ScenarioDefender.inspect(&ctx).await.unwrap() else { panic!("yours") };
    assert!(evidence.contains("could not turn on all of Defender CSPM"), "{evidence}");
}
