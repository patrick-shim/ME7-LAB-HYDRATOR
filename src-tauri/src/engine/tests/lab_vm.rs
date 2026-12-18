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
    let advice = steps::deployment_next_step("AllocationFailed", "", &ctx);
    assert!(advice.contains("Standard_D4as_v5 (the app chose it because Standard_D4s_v5 had no free cores)"), "{advice}");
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
