//! Devices: Intune enrollment, the Defender connection in Intune and the EDR onboarding policy.

use super::*;

#[tokio::test]
async fn mdm_scope_adds_the_group_instead_of_patching_selected() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "groupId", "g1").unwrap();
    journal.set_step("abc123", "lab-group", StepState::Done, "").unwrap();
    api.expect(Method::Get, "mobileDeviceManagementPolicies", 200, json!({"appliesTo": "none"}))
        .expect(Method::Get, "mobileDeviceManagementPolicies", 200, json!({"appliesTo": "none"}))
        .expect(Method::Post, "includedGroups/$ref", 204, json!(null))
        .expect(Method::Get, "mobileDeviceManagementPolicies", 200, json!({"appliesTo": "selected"}))
        .expect(Method::Get, "$expand=includedGroups", 200, json!({"appliesTo": "selected", "includedGroups": [{"id": "g1"}]}));
    let steps: Vec<Box<dyn Step>> = vec![Box::new(MdmScope)];
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    assert_eq!(api.remaining(), 0);
    assert!(api.calls_matching(Method::Patch, "mobileDeviceManagementPolicies").is_empty());
    let entries = journal.open_entries("abc123").unwrap();
    assert_eq!(entries.len(), 2);
}

#[tokio::test]
async fn mde_onboarding_copies_a_connector_policy_and_assigns_it() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "groupId", "g1").unwrap();
    journal.set_step("abc123", "lab-group", StepState::Done, "").unwrap();
    journal.set_step("abc123", "defender-intune", StepState::Done, "").unwrap();
    let edr = |id: &str, name: &str, group: &str| json!({"id": id, "name": name, "templateReference": {"templateFamily": "endpointSecurityEndpointDetectionAndResponse"},
        "assignments": [{"target": {"@odata.type": "#microsoft.graph.groupAssignmentTarget", "groupId": group}}]});
    let package = |kind: &str| json!({"value": [{"settingInstance": {
        "settingDefinitionId": "device_vendor_msft_windowsadvancedthreatprotection_configurationtype",
        "choiceSettingValue": {"value": format!("device_vendor_msft_windowsadvancedthreatprotection_configurationtype_{kind}")}}}]});
    api.expect(Method::Get, "configurationPolicies", 200, json!({"value": [edr("old", "E7 Lab old EDR onboarding", "gone")]}))
        .expect(Method::Get, "configurationPolicies", 200, json!({"value": []}))
        .expect(Method::Post, "deviceManagement/configurationPolicies", 400, json!({"error": {"message": "rejected"}}))
        .expect(Method::Get, "configurationPolicies", 200, json!({"value": [edr("off", "Offboard all", "gone"), edr("old", "E7 Lab old EDR onboarding", "gone")]}))
        .expect(Method::Get, "configurationPolicies/off/settings", 200, package("offboard"))
        .expect(Method::Get, "configurationPolicies/old/settings", 200, package("autofromconnector"))
        .expect(Method::Post, "configurationPolicies/old/createCopy", 200, json!({"id": "p1"}))
        .expect(Method::Post, "configurationPolicies/p1/assign", 200, json!({}))
        .expect(Method::Get, "configurationPolicies", 200, json!({"value": [edr("p1", "E7 Lab abc123 EDR onboarding", "g1")]}));
    let steps: Vec<Box<dyn Step>> = vec![Box::new(MdeOnboardingPolicy)];
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    assert_eq!(journal.step_state("abc123", "mde-onboarding").unwrap(), StepState::Done);
    let body = &api.calls_matching(Method::Post, "createCopy")[0];
    assert!(body.as_ref().unwrap().to_string().contains("E7 Lab abc123 EDR onboarding"));
}

#[tokio::test]
async fn defender_intune_waits_for_the_portal_only_when_the_partner_is_off() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, "mobileThreatDefenseConnectors", 200, json!({"partnerState": "notSetUp", "windowsEnabled": false}))
        .expect(Method::Get, "mobileThreatDefenseConnectors", 200, json!({"partnerState": "notSetUp", "windowsEnabled": false}));
    let steps: Vec<Box<dyn Step>> = vec![Box::new(DefenderIntuneConnection)];
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    assert_eq!(journal.step_state("abc123", "defender-intune").unwrap(), StepState::WaitingForUser);
    assert!(api.calls_matching(Method::Patch, "mobileThreatDefenseConnectors").is_empty());
}

#[tokio::test]
async fn defender_intune_turns_on_windows_when_the_partner_is_on() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, "mobileThreatDefenseConnectors", 200, json!({"partnerState": "enabled", "windowsEnabled": false}))
        .expect(Method::Get, "mobileThreatDefenseConnectors", 200, json!({"partnerState": "enabled", "windowsEnabled": false}))
        .expect(Method::Patch, "mobileThreatDefenseConnectors", 200, json!({}))
        .expect(Method::Get, "mobileThreatDefenseConnectors", 200, json!({"partnerState": "enabled", "windowsEnabled": true}));
    let steps: Vec<Box<dyn Step>> = vec![Box::new(DefenderIntuneConnection)];
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    assert_eq!(journal.step_state("abc123", "defender-intune").unwrap(), StepState::Done);
}

#[test]
fn an_edr_policy_from_another_lab_does_not_onboard_this_one() {
    let theirs = json!({"assignments": [{"target": {"@odata.type": "#microsoft.graph.groupAssignmentTarget", "groupId": "old-lab-group"}}]});
    let ours = json!({"assignments": [{"target": {"@odata.type": "#microsoft.graph.groupAssignmentTarget", "groupId": "g1"}}]});
    let unassigned = json!({"assignments": []});
    assert!(!steps::edr_targets_lab(&theirs, "g1"));
    assert!(steps::edr_targets_lab(&ours, "g1"));
    assert!(!steps::edr_targets_lab(&unassigned, "g1"));
}

#[tokio::test]
async fn mde_onboarding_creates_the_connector_policy_by_api_first() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "groupId", "g1").unwrap();
    journal.set_step("abc123", "lab-group", StepState::Done, "").unwrap();
    journal.set_step("abc123", "defender-intune", StepState::Done, "").unwrap();
    api.expect(Method::Get, "configurationPolicies", 200, json!({"value": []}))
        .expect(Method::Get, "configurationPolicies", 200, json!({"value": []}))
        .expect(Method::Post, "deviceManagement/configurationPolicies", 201, json!({"id": "p1"}))
        .expect(Method::Post, "configurationPolicies/p1/assign", 200, json!({}))
        .expect(Method::Get, "configurationPolicies", 200, json!({"value": [{"id": "p1", "name": "E7 Lab abc123 EDR onboarding",
            "templateReference": {"templateFamily": "endpointSecurityEndpointDetectionAndResponse"},
            "assignments": [{"target": {"@odata.type": "#microsoft.graph.groupAssignmentTarget", "groupId": "g1"}}]}]}));
    let steps: Vec<Box<dyn Step>> = vec![Box::new(MdeOnboardingPolicy)];
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    assert_eq!(journal.step_state("abc123", "mde-onboarding").unwrap(), StepState::Done);
    assert!(api.calls_matching(Method::Post, "createCopy").is_empty());
    let body = api.calls_matching(Method::Post, "deviceManagement/configurationPolicies")[0].clone().unwrap().to_string();
    assert!(body.contains("configurationtype_autofromconnector"));
    assert!(body.contains("onboarding_fromconnector") && body.contains("notEncrypted"), "the required connector child is sent");
    assert!(!body.contains("telemetryreportingfrequency"));
}

#[tokio::test]
async fn mde_onboarding_retry_assigns_the_existing_lab_policy_instead_of_creating_another() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "groupId", "g1").unwrap();
    journal.set_step("abc123", "lab-group", StepState::Done, "").unwrap();
    journal.set_step("abc123", "defender-intune", StepState::Done, "").unwrap();
    let named = json!({"id": "p1", "name": "E7 Lab abc123 EDR onboarding", "templateReference": {"templateFamily": "endpointSecurityEndpointDetectionAndResponse"}});
    api.expect(Method::Get, "configurationPolicies", 200, json!({"value": [named.clone()]}))
        .expect(Method::Get, "configurationPolicies", 200, json!({"value": [named.clone()]}))
        .expect(Method::Post, "configurationPolicies/p1/assign", 200, json!({}))
        .expect(Method::Get, "configurationPolicies", 200, json!({"value": [{"id": "p1", "name": "E7 Lab abc123 EDR onboarding",
            "templateReference": {"templateFamily": "endpointSecurityEndpointDetectionAndResponse"},
            "assignments": [{"target": {"@odata.type": "#microsoft.graph.groupAssignmentTarget", "groupId": "g1"}}]}]}));
    // An earlier run asked for the policy in the portal.
    journal
        .record("abc123", "mde-onboarding", &Change::Manual { label: "Intune EDR onboarding policy".into(), undo_hint: "Delete it".into(), portal_url: "https://intune".into() })
        .unwrap();
    let steps: Vec<Box<dyn Step>> = vec![Box::new(MdeOnboardingPolicy)];
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    assert_eq!(journal.step_state("abc123", "mde-onboarding").unwrap(), StepState::Done);
    assert!(api.calls_matching(Method::Post, "createCopy").is_empty());
    assert_eq!(api.calls_matching(Method::Post, "configurationPolicies").len(), 1, "only the assign");
    // Dehydrate deletes the adopted policy; no portal reminder is left for it.
    let open = journal.open_entries("abc123").unwrap();
    assert_eq!(open.len(), 1, "{open:?}");
    assert!(matches!(&open[0].change, Change::Created { .. }), "{open:?}");
}

#[tokio::test]
async fn the_entra_device_is_journaled_even_before_intune_links_it() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let mut with_vm = lab();
    with_vm.options.include_vm = true;
    journal.set_output("abc123", "vmName", "e7lab-abc123").unwrap();
    api.expect(Method::Get, "virtualMachines/e7lab-abc123/instanceView", 200, json!({"statuses": [{"code": "PowerState/running"}]}))
        .expect(Method::Get, "managedDevices", 200, json!({"value": [{"id": "m1", "deviceName": "e7lab-abc123", "azureADDeviceId": ""}]}))
        .expect(Method::Get, "devices?$filter=displayName", 200, json!({"value": [{"id": "d1", "displayName": "e7lab-abc123"}]}));
    let ctx = StepCtx { lab: &with_vm, api: &api, journal: &journal, step_id: "intune-enrollment" };
    let err = steps::IntuneEnrollment.apply(&ctx).await.unwrap_err();
    assert!(err.contains("not visible yet"));
    let urls: Vec<String> = journal.open_entries("abc123").unwrap().into_iter().filter_map(|e| match e.change { Change::Created { delete_url, .. } => Some(delete_url), _ => None }).collect();
    assert!(urls.iter().any(|u| u.ends_with("/devices/d1")), "{urls:?}");
}

#[tokio::test]
async fn a_stale_intune_record_with_the_same_name_does_not_shadow_the_rebuilt_vm() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let mut with_vm = lab();
    with_vm.options.include_vm = true;
    journal.set_output("abc123", "vmName", "e7lab-abc123").unwrap();
    journal.set_output("abc123", "groupId", "g1").unwrap();
    api.expect(Method::Get, "managedDevices", 200, json!({"value": [
            {"id": "old", "deviceName": "e7lab-abc123", "azureADDeviceId": "gone", "lastSyncDateTime": "2026-12-12T00:00:00Z"},
            {"id": "new", "deviceName": "e7lab-abc123", "azureADDeviceId": "live", "lastSyncDateTime": "2026-12-01T00:00:00Z"}]}))
        .expect(Method::Get, "deviceId%20eq%20'gone'", 200, json!({"value": []}))
        .expect(Method::Get, "deviceId%20eq%20'live'", 200, json!({"value": [{"id": "d2"}]}));
    let ctx = StepCtx { lab: &with_vm, api: &api, journal: &journal, step_id: "intune-enrollment" };
    let inspection = steps::IntuneEnrollment.inspect(&ctx).await.unwrap();
    assert!(matches!(inspection, Inspection::Needed { .. }), "the recorded id is not yet set: {inspection:?}");
    assert_eq!(api.calls_matching(Method::Get, "deviceId%20eq%20'live'").len(), 1, "the live record was preferred");
}

/// No answer to the create is no refusal: the policy may be there, so it is
/// neither copied nor asked of you, and the next run finds it.
#[tokio::test]
async fn an_edr_policy_whose_create_got_no_clear_answer_is_not_made_a_second_way() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "groupId", "g1").unwrap();
    api.expect(Method::Get, "configurationPolicies", 200, json!({"value": []}))
        .expect(Method::Post, "deviceManagement/configurationPolicies", 504, json!({"error": {"code": "GatewayTimeout", "message": "The gateway timed out."}}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "mde-onboarding" };
    let error = MdeOnboardingPolicy.apply(&ctx).await.unwrap_err();
    assert!(error.contains("504") && !error.starts_with(NEEDS_PORTAL), "{error}");
    assert_eq!(api.calls_matching(Method::Get, "configurationPolicies").len(), 1, "no copy is looked for");
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1, "what may be there stays on record");
}
