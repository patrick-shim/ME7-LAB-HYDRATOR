//! The lab VM: its resource group, size, desktop type, name and power.

use super::*;

#[tokio::test]
async fn a_resource_group_still_being_deleted_is_waited_for_not_reused() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, "resourcegroups/rg-e7lab", 200, json!({"tags": {"e7lab": "abc123"}, "properties": {"provisioningState": "Deleting"}}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "resource-group" };
    assert!(matches!(steps::ResourceGroup.inspect(&ctx).await.unwrap(), Inspection::Needed { .. }));
}

#[tokio::test]
async fn a_rebuilt_vm_gets_a_host_name_entra_does_not_already_hold() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, "virtualMachines/e7lab-abc123", 404, json!({"error": {"code": "ResourceNotFound"}}))
        .expect(Method::Get, "displayName%20eq%20'e7lab-abc123'", 200, json!({"value": [{"id": "stale"}]}))
        .expect(Method::Get, "displayName%20eq%20'e7lab-abc123-2'", 200, json!({"value": []}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "session-host" };
    assert_eq!(steps::SessionHost::choose_vm_name(&ctx).await.unwrap(), "e7lab-abc123-2");
    assert_eq!(ctx.vm_name().unwrap(), "e7lab-abc123-2");
    // The hunting queries start at this build, so the replaced VM's records don't count.
    let since = crate::engine::hunting::LabVms::of(&journal, "abc123").unwrap().since.expect("build time recorded");
    assert!(crate::engine::hunting::local_agents_check(&crate::engine::hunting::LabVms::of(&journal, "abc123").unwrap()).contains(&format!("datetime({since})")));
}

#[tokio::test]
async fn keeping_the_existing_vm_keeps_its_build_time() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "vmBuiltAt", "2026-12-01T00:00:00+00:00").unwrap();
    api.expect(Method::Get, "virtualMachines/e7lab-abc123", 200, json!({"name": "e7lab-abc123"}))
        .expect(Method::Get, "deployments/", 200, json!({"properties": {"provisioningState": "Failed", "error": {"code": "Other"}}}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "session-host" };
    assert_eq!(steps::SessionHost::choose_vm_name(&ctx).await.unwrap(), "e7lab-abc123");
    assert_eq!(journal.output("abc123", "vmBuiltAt").unwrap().as_deref(), Some("2026-12-01T00:00:00+00:00"));
}

#[test]
fn both_desktop_types_deploy_the_matching_image_and_session_limit() {
    let journal = Journal::in_memory().unwrap();
    let api = FakeApi::new();
    let size = steps::VmSize { name: "Standard_D4s_v5".into(), disk_controller: "SCSI" };
    let mut multi = lab();
    multi.options.include_vm = true;
    let ctx = StepCtx { lab: &multi, api: &api, journal: &journal, step_id: "session-host" };
    let p = steps::SessionHost::parameters(&ctx, "e7lab-abc123", &size);
    assert_eq!(p["imageSku"]["value"], "win11-24h2-avd");
    assert_eq!(p["maxSessionLimit"]["value"], 4);
    let mut single = multi.clone();
    single.options.single_session = true;
    let ctx = StepCtx { lab: &single, api: &api, journal: &journal, step_id: "session-host" };
    let p = steps::SessionHost::parameters(&ctx, "e7lab-abc123", &size);
    assert_eq!(p["imageSku"]["value"], "win11-24h2-ent");
    assert_eq!(p["maxSessionLimit"]["value"], 1);
    // The template takes both parameters.
    let template: serde_json::Value = serde_json::from_str(steps::AVD_TEMPLATE).unwrap();
    assert!(template["parameters"]["maxSessionLimit"].is_object() && template["parameters"]["imageSku"].is_object());
    assert!(steps::AVD_TEMPLATE.contains("\"maxSessionLimit\": \"[parameters('maxSessionLimit')]\""));
}

#[test]
fn labs_saved_before_the_desktop_choice_stay_multi_session() {
    let old = json!({"region": "eastus2", "vmSize": "Standard_D4s_v5", "licenseSkuId": "", "personas": [], "shutdownTime": "1900", "timeZone": "UTC", "budgetUsd": 300, "includeVm": true});
    let options: LabOptions = serde_json::from_value(old).unwrap();
    assert!(!options.single_session);
}

#[test]
fn new_labs_get_the_single_session_desktop() {
    let options = crate::initial_options();
    assert!(options.single_session);
    assert_eq!(options.image_sku(), "win11-24h2-ent");
    assert_eq!(options.max_sessions(), 1);
}

#[tokio::test]
async fn switching_the_desktop_type_rebuilds_the_vm() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let mut single = lab();
    single.options.include_vm = true;
    single.options.single_session = true;
    journal.set_output("abc123", "vmName", "e7lab-abc123").unwrap();
    api.expect(Method::Get, "deployments/", 200, json!({"properties": {"provisioningState": "Succeeded"}}))
        .expect(Method::Get, "hostPools/", 200, json!({"properties": {"hostPoolType": "Pooled", "maxSessionLimit": 4}}));
    let ctx = StepCtx { lab: &single, api: &api, journal: &journal, step_id: "session-host" };
    let inspection = steps::SessionHost.inspect(&ctx).await.unwrap();
    assert!(matches!(&inspection, Inspection::Needed { changes } if changes[0].starts_with("Rebuild") && changes[1].contains("single-session")), "{inspection:?}");
}

#[tokio::test]
async fn a_vm_switched_off_by_its_daily_shutdown_is_built_not_rebuilt() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let mut with_vm = lab();
    with_vm.options.include_vm = true;
    // Built on another computer under a new name: the deployment knows it.
    api.expect(Method::Get, "deployments/", 200, json!({"properties": {"provisioningState": "Succeeded", "parameters": {"vmName": {"type": "String", "value": "e7lab-abc123-2"}}}}))
        .expect(Method::Get, "hostPools/", 200, json!({"properties": {"hostPoolType": "Pooled", "maxSessionLimit": 4}}))
        .expect(Method::Get, "sessionHosts", 200, json!({"value": [{"properties": {"status": "Unavailable"}}]}))
        .expect(Method::Get, "virtualMachines/e7lab-abc123-2/instanceView", 200, json!({"statuses": [{"code": "ProvisioningState/succeeded"}, {"code": "PowerState/deallocated"}]}))
        .expect(Method::Get, "schedules/shutdown-computevm-e7lab-abc123-2", 200, json!({"properties": {"dailyRecurrence": {"time": "1900"}, "timeZoneId": "Korea Standard Time"}}));
    let ctx = StepCtx { lab: &with_vm, api: &api, journal: &journal, step_id: "session-host" };
    let inspection = steps::SessionHost.inspect(&ctx).await.unwrap();
    assert!(matches!(&inspection, Inspection::Done { evidence } if evidence.contains("e7lab-abc123-2 is built and switched off") && evidence.contains("19:00")), "{inspection:?}");
    assert_eq!(journal.output("abc123", "vmName").unwrap().as_deref(), Some("e7lab-abc123-2"));
    assert_eq!(api.remaining(), 0);

    // Lab options now ask for 22:00: only the schedule changes, the VM stays.
    with_vm.options.shutdown_time = "2200".into();
    let built = || {
        api.expect(Method::Get, "deployments/", 200, json!({"properties": {"provisioningState": "Succeeded", "parameters": {"vmName": {"value": "e7lab-abc123-2"}}}}))
            .expect(Method::Get, "hostPools/", 200, json!({"properties": {"hostPoolType": "Pooled"}}))
            .expect(Method::Get, "sessionHosts", 200, json!({"value": [{"properties": {"status": "Available"}}]}));
    };
    built();
    api.expect(Method::Get, "schedules/shutdown-computevm-e7lab-abc123-2", 200, json!({"properties": {"dailyRecurrence": {"time": "1900"}, "timeZoneId": "Korea Standard Time"}}));
    let ctx = StepCtx { lab: &with_vm, api: &api, journal: &journal, step_id: "session-host" };
    let inspection = steps::SessionHost.inspect(&ctx).await.unwrap();
    assert!(matches!(&inspection, Inspection::Needed { changes } if changes[0] == "Change the daily shutdown from 19:00 (Korea Standard Time) to 22:00 (Korea Standard Time)"), "{inspection:?}");
    built();
    api.expect(Method::Get, "schedules/shutdown-computevm-e7lab-abc123-2", 200, json!({"location": "eastus2", "properties": {"status": "Enabled", "dailyRecurrence": {"time": "1900"}, "timeZoneId": "Korea Standard Time"}}))
        .expect(Method::Put, "schedules/shutdown-computevm-e7lab-abc123-2", 200, json!({}));
    let message = steps::SessionHost.apply(&ctx).await.unwrap();
    assert!(message.contains("22:00"), "{message}");
    let put = api.calls_matching(Method::Put, "schedules/").pop().flatten().unwrap();
    assert_eq!(put["properties"]["dailyRecurrence"]["time"], "2200");
    assert_eq!(put["properties"]["status"], "Enabled");
    assert!(api.calls_matching(Method::Put, "deployments/").is_empty(), "the VM is never deployed again");
    assert_eq!(api.remaining(), 0);
}

#[tokio::test]
async fn a_region_without_free_cores_is_named_before_the_first_build() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let mut with_vm = lab();
    with_vm.options.include_vm = true;
    let sku = json!({"value": [{"resourceType": "virtualMachines", "name": with_vm.options.vm_size, "family": "standardDSv5Family", "restrictions": [], "capabilities": []}]});
    api.expect(Method::Get, "deployments/e7lab-session-host", 404, json!(null))
        .expect(Method::Get, "Microsoft.Compute/skus", 200, sku.clone())
        .expect(Method::Get, "Microsoft.Compute/locations/", 200, json!({"value": [
            {"name": {"value": "cores"}, "currentValue": 8, "limit": 10},
            {"name": {"value": "standardDSv5Family"}, "currentValue": 0, "limit": 10}
        ]}));
    let ctx = StepCtx { lab: &with_vm, api: &api, journal: &journal, step_id: "session-host" };
    let inspection = steps::SessionHost.inspect(&ctx).await.unwrap();
    assert!(matches!(&inspection, Inspection::Blocked { reason } if reason.contains("too few free cores") && reason.contains("Lab options > VM size")), "{inspection:?}");
    // Room for it: the build is planned as usual.
    let api = FakeApi::new();
    api.expect(Method::Get, "deployments/e7lab-session-host", 404, json!(null))
        .expect(Method::Get, "Microsoft.Compute/skus", 200, sku)
        .expect(Method::Get, "Microsoft.Compute/locations/", 200, json!({"value": [{"name": {"value": "cores"}, "currentValue": 0, "limit": 10}]}));
    let ctx = StepCtx { lab: &with_vm, api: &api, journal: &journal, step_id: "session-host" };
    assert!(matches!(steps::SessionHost.inspect(&ctx).await.unwrap(), Inspection::Needed { .. }));
}

#[tokio::test]
async fn a_running_vm_the_desktop_service_does_not_show_yet_is_built_not_rebuilt() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let mut with_vm = lab();
    with_vm.options.include_vm = true;
    api.expect(Method::Get, "deployments/", 200, json!({"properties": {"provisioningState": "Succeeded", "parameters": {"vmName": {"value": "e7lab-abc123"}}}}))
        .expect(Method::Get, "hostPools/", 200, json!({"properties": {"hostPoolType": "Pooled", "maxSessionLimit": 4}}))
        .expect(Method::Get, "sessionHosts", 200, json!({"value": [{"name": "hp-e7lab-abc123/e7lab-abc123.contoso.com", "properties": {"status": "Upgrading"}}]}))
        .expect(Method::Get, "virtualMachines/e7lab-abc123/instanceView", 200, json!({"statuses": [{"code": "PowerState/running"}]}))
        .expect(Method::Get, "schedules/shutdown-computevm-e7lab-abc123", 200, json!({"properties": {"dailyRecurrence": {"time": "1900"}, "timeZoneId": "Korea Standard Time"}}));
    let ctx = StepCtx { lab: &with_vm, api: &api, journal: &journal, step_id: "session-host" };
    let inspection = steps::SessionHost.inspect(&ctx).await.unwrap();
    assert!(matches!(&inspection, Inspection::Done { evidence } if evidence.contains("reports it as Upgrading")), "{inspection:?}");
    // A failure is not said to clear by itself.
    api.expect(Method::Get, "deployments/", 200, json!({"properties": {"provisioningState": "Succeeded", "parameters": {"vmName": {"value": "e7lab-abc123"}}}}))
        .expect(Method::Get, "hostPools/", 200, json!({"properties": {"hostPoolType": "Pooled", "maxSessionLimit": 4}}))
        .expect(Method::Get, "sessionHosts", 200, json!({"value": [{"name": "hp-e7lab-abc123/e7lab-abc123.contoso.com", "properties": {"status": "UpgradeFailed"}}]}))
        .expect(Method::Get, "virtualMachines/e7lab-abc123/instanceView", 200, json!({"statuses": [{"code": "PowerState/running"}]}))
        .expect(Method::Get, "schedules/shutdown-computevm-e7lab-abc123", 200, json!({"properties": {"dailyRecurrence": {"time": "1900"}, "timeZoneId": "Korea Standard Time"}}));
    let inspection = steps::SessionHost.inspect(&ctx).await.unwrap();
    assert!(matches!(&inspection, Inspection::Done { evidence } if evidence.contains("nobody can sign in") && evidence.contains("UpgradeFailed")), "{inspection:?}");
    // Another computer's VM in the pool does not count as this one's.
    api.expect(Method::Get, "deployments/", 200, json!({"properties": {"provisioningState": "Succeeded", "parameters": {"vmName": {"value": "e7lab-abc123"}}}}))
        .expect(Method::Get, "hostPools/", 200, json!({"properties": {"hostPoolType": "Pooled", "maxSessionLimit": 4}}))
        .expect(Method::Get, "sessionHosts", 200, json!({"value": [{"name": "hp-e7lab-abc123/e7lab-abc123-2.contoso.com", "properties": {"status": "Unavailable"}}]}))
        .expect(Method::Get, "virtualMachines/e7lab-abc123/instanceView", 200, json!({"statuses": [{"code": "PowerState/running"}]}));
    let inspection = steps::SessionHost.inspect(&ctx).await.unwrap();
    assert!(matches!(&inspection, Inspection::Needed { .. }), "{inspection:?}");
}

#[tokio::test]
async fn a_failed_build_keeps_the_existing_vms_size_and_names_the_deployed_size() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, "virtualMachines/e7lab-abc123", 200, json!({"properties": {"hardwareProfile": {"vmSize": "Standard_D4as_v5"}, "storageProfile": {"diskControllerType": "SCSI"}}}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "session-host" };
    let size = steps::SessionHost::existing_size(&ctx).await.unwrap().expect("the VM's size");
    assert_eq!(size, steps::VmSize { name: "Standard_D4as_v5".into(), disk_controller: "SCSI" });
    api.expect(Method::Get, "virtualMachines/e7lab-abc123", 404, json!(null));
    assert_eq!(steps::SessionHost::existing_size(&ctx).await.unwrap(), None);
    // The advice names the size that was deployed, and why it differs.
    journal.set_output("abc123", "vmSize", "Standard_D4as_v5").unwrap();
    let advice = steps::deployment_next_step("QuotaExceeded", "Operation could not be completed as it results in exceeding approved quota.", &ctx, &[]);
    assert!(advice.contains("Standard_D4as_v5 (the app chose it because Standard_D4s_v5 had no free cores)"), "{advice}");
    // Chosen in this build because Azure had no room for the first size: said as that.
    let advice = steps::deployment_next_step("QuotaExceeded", "Operation could not be completed as it results in exceeding approved quota.", &ctx, &["Standard_D4s_v5".into()]);
    assert!(advice.contains("Standard_D4as_v5 (the app chose it because Azure had no room for Standard_D4s_v5)") && !advice.contains("free cores)"), "{advice}");
}

/// A busy region often has no room for one size: the build goes on with
/// the next size by itself, and says so, instead of failing for the user
/// to choose a size.
#[tokio::test]
async fn a_size_azure_has_no_room_for_is_followed_by_the_next_size_in_the_same_build() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let mut with_vm = lab();
    with_vm.options.include_vm = true;
    let sku = |name: &str| json!({"resourceType": "virtualMachines", "name": name, "family": "standardDSv5Family", "restrictions": [], "capabilities": []});
    let skus = json!({"value": [sku("Standard_D4s_v5"), sku("Standard_D4ds_v5")]});
    let no_room = json!({"properties": {"provisioningState": "Failed", "error": {"code": "DeploymentFailed", "details": [{"code": "ZonalAllocationFailed", "message": "Allocation failed. We do not have sufficient capacity for the requested VM size in this zone."}]}}});
    // The deployment: not there (asked twice before the build), fails for room, is read again, then succeeds.
    api.expect(Method::Get, "deployments/e7lab-session-host?", 404, json!(null))
        .expect(Method::Get, "deployments/e7lab-session-host?", 404, json!(null))
        .expect(Method::Get, "deployments/e7lab-session-host?", 200, no_room.clone())
        .expect(Method::Get, "deployments/e7lab-session-host?", 200, no_room)
        .expect(Method::Get, "deployments/e7lab-session-host?", 200, json!({"properties": {"provisioningState": "Succeeded"}}));
    api.expect(Method::Get, "Microsoft.Compute/skus", 200, skus.clone()).expect(Method::Get, "Microsoft.Compute/skus", 200, skus);
    // No device in Entra holds the VM's name.
    api.expect(Method::Get, "/v1.0/devices", 200, json!({"value": []})).expect(Method::Get, "/v1.0/devices", 200, json!({"value": []}));
    api.expect(Method::Put, "deployments/e7lab-session-host?", 201, json!({})).expect(Method::Put, "deployments/e7lab-session-host?", 201, json!({}));
    let ctx = StepCtx { lab: &with_vm, api: &api, journal: &journal, step_id: "session-host" };
    let message = steps::SessionHost.apply(&ctx).await.unwrap();
    assert!(message.contains("deployed"), "{message}");
    let sizes: Vec<Value> = api.calls_matching(Method::Put, "deployments/e7lab-session-host?").into_iter().flatten().map(|body| body["properties"]["parameters"]["vmSize"]["value"].clone()).collect();
    assert_eq!(sizes, vec![json!("Standard_D4s_v5"), json!("Standard_D4ds_v5")]);
    assert_eq!(journal.output("abc123", "vmSize").unwrap().as_deref(), Some("Standard_D4ds_v5"));
}

/// Every size the app can try had no room: the build ends with what Azure
/// said and the sizes it tried. Nothing is kept for the next build, which
/// starts with the size from Lab options again: room may be back.
#[tokio::test]
async fn when_no_size_has_room_the_build_says_which_it_tried() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let mut with_vm = lab();
    with_vm.options.include_vm = true;
    let sku = |name: &str| json!({"resourceType": "virtualMachines", "name": name, "family": "standardDSv5Family", "restrictions": [], "capabilities": []});
    let skus = json!({"value": [sku("Standard_D4s_v5"), sku("Standard_D4ds_v5")]});
    let no_room = json!({"properties": {"provisioningState": "Failed", "error": {"code": "DeploymentFailed", "details": [{"code": "AllocationFailed", "message": "No capacity."}]}}});
    api.expect(Method::Get, "deployments/e7lab-session-host?", 404, json!(null)).expect(Method::Get, "deployments/e7lab-session-host?", 404, json!(null));
    for _ in 0..5 {
        api.expect(Method::Get, "deployments/e7lab-session-host?", 200, no_room.clone());
        api.expect(Method::Get, "Microsoft.Compute/skus", 200, skus.clone());
        api.expect(Method::Get, "/v1.0/devices", 200, json!({"value": []}));
        api.expect(Method::Put, "deployments/e7lab-session-host?", 201, json!({}));
    }
    let ctx = StepCtx { lab: &with_vm, api: &api, journal: &journal, step_id: "session-host" };
    let error = steps::SessionHost.apply(&ctx).await.unwrap_err();
    assert_eq!(api.calls_matching(Method::Put, "deployments/e7lab-session-host?").len(), 2, "each size once");
    assert_eq!(
        error,
        "VM deployment failed (AllocationFailed): No capacity. Azure has no capacity for Standard_D4ds_v5 in eastus2 right now. The app also tried Standard_D4s_v5. Try again later with Continue hydrating, or choose another size in Lab options (on the command line: options --vm-size <size>)."
    );
    // As the window shows it: nothing of the next step is cut off.
    assert_eq!(crate::engine::readable_message(&error), error);
}

/// Azure's own no-room message ends in a link with no full stop. It is
/// closed before the app's sentences follow, so each stays a sentence of
/// its own (and can be shown in Korean and Japanese). The size without room
/// is the failed deployment's own, also when this run only joined a
/// deployment that was already running and this computer's record has no size.
#[tokio::test]
async fn azures_no_room_message_is_closed_and_the_size_is_the_deployments_own() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let mut with_vm = lab();
    with_vm.options.include_vm = true;
    let sku = |name: &str| json!({"resourceType": "virtualMachines", "name": name, "family": "standardDSv5Family", "restrictions": [], "capabilities": []});
    let skus = json!({"value": [sku("Standard_D4s_v5"), sku("Standard_D4ds_v5")]});
    let said = "Allocation failed. We do not have sufficient capacity for the requested VM size in this region. Read more about improving likelihood of allocation success at http://aka.ms/allocation-guidance";
    let no_room = |size: &str| json!({"properties": {"provisioningState": "Failed", "parameters": {"vmSize": {"value": size}}, "error": {"code": "DeploymentFailed", "details": [{"code": "AllocationFailed", "message": said}]}}});
    // Not built (the plan's look), then already running: this run joins it.
    api.expect(Method::Get, "deployments/e7lab-session-host?", 404, json!(null))
        .expect(Method::Get, "deployments/e7lab-session-host?", 200, json!({"properties": {"provisioningState": "Running"}}))
        .expect(Method::Get, "deployments/e7lab-session-host?", 200, no_room("Standard_D4s_v5"))
        .expect(Method::Get, "deployments/e7lab-session-host?", 200, no_room("Standard_D4s_v5"))
        .expect(Method::Get, "deployments/e7lab-session-host?", 200, no_room("Standard_D4ds_v5"))
        .expect(Method::Get, "deployments/e7lab-session-host?", 200, no_room("Standard_D4ds_v5"));
    for _ in 0..3 {
        api.expect(Method::Get, "Microsoft.Compute/skus", 200, skus.clone());
        api.expect(Method::Get, "/v1.0/devices", 200, json!({"value": []}));
        api.expect(Method::Put, "deployments/e7lab-session-host?", 201, json!({}));
    }
    let ctx = StepCtx { lab: &with_vm, api: &api, journal: &journal, step_id: "session-host" };
    assert_eq!(journal.output("abc123", "vmSize").unwrap(), None, "no size on this computer's record");
    let error = steps::SessionHost.apply(&ctx).await.unwrap_err();
    let sizes: Vec<Value> = api.calls_matching(Method::Put, "deployments/e7lab-session-host?").into_iter().flatten().map(|body| body["properties"]["parameters"]["vmSize"]["value"].clone()).collect();
    assert_eq!(sizes, vec![json!("Standard_D4ds_v5")], "the size that just failed is not deployed again");
    assert_eq!(
        error,
        format!("VM deployment failed (AllocationFailed): {said}. Azure has no capacity for Standard_D4ds_v5 in eastus2 right now. The app also tried Standard_D4s_v5. Try again later with Continue hydrating, or choose another size in Lab options (on the command line: options --vm-size <size>).")
    );
    assert_eq!(crate::engine::readable_message(&error), error);
}

/// With one size without room, a size over the subscription's core quota is
/// no way on: it would end in a quota error for a size nobody chose.
#[tokio::test]
async fn a_size_over_the_quota_is_not_tried_after_one_without_room() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let mut with_vm = lab();
    with_vm.options.include_vm = true;
    let sku = |name: &str, family: &str| json!({"resourceType": "virtualMachines", "name": name, "family": family, "restrictions": [], "capabilities": [{"name": "vCPUs", "value": "4"}]});
    let skus = json!({"value": [sku("Standard_D4s_v5", "standardDSv5Family"), sku("Standard_D4as_v5", "standardDASv5Family")]});
    // Cores for the DSv5 family only.
    let usages = json!({"value": [
        {"name": {"value": "cores"}, "currentValue": 0, "limit": 100},
        {"name": {"value": "standardDSv5Family"}, "currentValue": 0, "limit": 8},
        {"name": {"value": "standardDASv5Family"}, "currentValue": 0, "limit": 0},
    ]});
    let no_room = json!({"properties": {"provisioningState": "Failed", "error": {"code": "DeploymentFailed", "details": [{"code": "AllocationFailed", "message": "No capacity."}]}}});
    api.expect(Method::Get, "deployments/e7lab-session-host?", 404, json!(null)).expect(Method::Get, "deployments/e7lab-session-host?", 404, json!(null));
    for _ in 0..3 {
        api.expect(Method::Get, "deployments/e7lab-session-host?", 200, no_room.clone());
        api.expect(Method::Get, "Microsoft.Compute/skus", 200, skus.clone());
        api.expect(Method::Get, "Microsoft.Compute/locations/", 200, usages.clone());
        api.expect(Method::Get, "/v1.0/devices", 200, json!({"value": []}));
        api.expect(Method::Put, "deployments/e7lab-session-host?", 201, json!({}));
    }
    let ctx = StepCtx { lab: &with_vm, api: &api, journal: &journal, step_id: "session-host" };
    let error = steps::SessionHost.apply(&ctx).await.unwrap_err();
    let sizes: Vec<Value> = api.calls_matching(Method::Put, "deployments/e7lab-session-host?").into_iter().flatten().map(|body| body["properties"]["parameters"]["vmSize"]["value"].clone()).collect();
    assert_eq!(sizes, vec![json!("Standard_D4s_v5")], "the size over the quota is not deployed");
    // The other size was left out for the quota: said, with ways on that work.
    assert!(
        error.ends_with("Azure has no capacity for Standard_D4s_v5 in eastus2 right now. The other sizes the app can try need more free cores than this subscription has in eastus2. Try again later with Continue hydrating, or free cores or request more in the Azure portal (Quotas)."),
        "{error}"
    );
    assert!(!error.contains("also tried") && !error.contains("choose another size"), "{error}");
}

/// Azure can refuse the size before it builds anything. What to do then is
/// still there where the window shows the failure.
#[tokio::test]
async fn a_deployment_azure_refuses_at_once_keeps_its_next_step_where_it_is_shown() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let mut with_vm = lab();
    with_vm.options.include_vm = true;
    let sku = |name: &str| json!({"resourceType": "virtualMachines", "name": name, "family": "standardDSv5Family", "restrictions": [], "capabilities": []});
    let skus = json!({"value": [sku("Standard_D4s_v5")]});
    let refused = |code: &str, message: &str| json!({"error": {"code": "InvalidTemplateDeployment", "message": "The template deployment 'e7lab-session-host' is not valid according to the validation procedure. See inner errors for details.", "details": [{"code": code, "message": message}]}});
    // A policy: said with Microsoft's reason and what to do.
    api.expect(Method::Get, "Microsoft.Compute/skus", 200, skus.clone());
    // No device in Entra holds the VM's name.
    api.expect(Method::Get, "/v1.0/devices", 200, json!({"value": []})).expect(Method::Get, "/v1.0/devices", 200, json!({"value": []}));
    api.expect(Method::Put, "deployments/e7lab-session-host?", 400, refused("RequestDisallowedByPolicy", "Resource 'vm' was disallowed by policy 'Allowed VM sizes'."));
    let ctx = StepCtx { lab: &with_vm, api: &api, journal: &journal, step_id: "session-host" };
    let error = steps::SessionHost.apply(&ctx).await.unwrap_err();
    let shown = crate::engine::readable_message(&error);
    assert!(shown.contains("ask the subscription owner for an exemption for the lab resource group, then choose Continue hydrating."), "{shown}");
    assert!(shown.contains("Allowed VM sizes"), "{shown}");
    assert!(!shown.contains("PUT /"), "{shown}");
    // No room, and no other size: the last word names the size and the way on.
    api.expect(Method::Get, "Microsoft.Compute/skus", 200, skus.clone()).expect(Method::Get, "Microsoft.Compute/skus", 200, skus);
    api.expect(Method::Put, "deployments/e7lab-session-host?", 400, refused("SkuNotAvailable", "The requested VM size is currently not available in location 'eastus2'."));
    let error = steps::SessionHost.apply(&ctx).await.unwrap_err();
    assert_eq!(
        crate::engine::readable_message(&error),
        "Azure refused the VM deployment (SkuNotAvailable). Azure has no capacity for Standard_D4s_v5 in eastus2 right now. Try again later with Continue hydrating, or choose another size in Lab options (on the command line: options --vm-size <size>)."
    );
}

#[tokio::test]
async fn the_desktop_card_reads_a_vm_being_deleted_and_a_vm_shut_down_inside_windows() {
    let api = FakeApi::new();
    api.expect(Method::Get, "virtualMachines/e7lab-abc123/instanceView", 200, json!({"statuses": [{"code": "ProvisioningState/deleting"}, {"code": "PowerState/running"}]}));
    let access = steps::desktop_access(&api, &lab(), "e7lab-abc123").await.unwrap();
    assert_eq!(access.power, "deleting");
    assert_eq!(api.remaining(), 0, "no session host read for a VM being deleted");
    api.expect(Method::Get, "virtualMachines/e7lab-abc123/instanceView", 200, json!({"statuses": [{"code": "ProvisioningState/succeeded"}, {"code": "PowerState/stopped"}]}))
        .expect(Method::Get, "sessionHosts/", 200, json!({"properties": {"status": "Unavailable"}}));
    assert_eq!(steps::desktop_access(&api, &lab(), "e7lab-abc123").await.unwrap().power, "stopped", "still allocated, still billing");
}

/// A lab continued on another computer after its VM's deployment failed: the
/// VM's own name is taken from the deployment, so no second VM is built.
#[tokio::test]
async fn a_failed_deployment_still_names_the_vm_on_another_computer() {
    let failed = json!({"properties": {"provisioningState": "Failed", "parameters": {"vmName": {"value": "e7lab-abc123-2"}}}});
    let mut lab = lab();
    lab.options.include_vm = true;
    for (recorded, name) in [(None, "e7lab-abc123-2"), (Some("e7lab-abc123-3"), "e7lab-abc123-3")] {
        let api = FakeApi::lenient();
        let journal = Journal::in_memory().unwrap();
        if let Some(recorded) = recorded {
            journal.set_output("abc123", "vmName", recorded).unwrap();
        }
        api.expect(Method::Get, "deployments/e7lab-session-host", 200, failed.clone());
        let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "session-host" };
        let _ = steps::SessionHost.inspect(&ctx).await.unwrap();
        assert_eq!(journal.output("abc123", "vmName").unwrap().as_deref(), Some(name), "a rebuild's newer name stays");
    }
}
