use super::journal::{Change, Journal, StepState};
use super::steps::{DefenderIntuneConnection, LabGroup, MdeOnboardingPolicy, MdmScope, OperatorRoles, TapPolicy};
use super::*;
use crate::api::{FakeApi, Method};
use serde_json::json;

fn lab() -> LabContext {
    LabContext {
        lab_id: "abc123".into(),
        tenant_id: "11111111-1111-1111-1111-111111111111".into(),
        default_domain: "contoso.onmicrosoft.com".into(),
        operator_id: "op".into(),
        operator_upn: "admin@contoso.onmicrosoft.com".into(),
        subscription_id: "22222222-2222-2222-2222-222222222222".into(),
        options: LabOptions {
            region: "eastus2".into(),
            vm_size: "Standard_D4s_v5".into(),
            license_sku_id: String::new(),
            personas: vec!["lab-user1".into()],
            shutdown_time: "1900".into(),
            time_zone: "Korea Standard Time".into(),
            budget_usd: 300,
            include_vm: false,
        },
        other_labs: vec![],
    }
}

fn catalog() -> Vec<Box<dyn Step>> {
    vec![Box::new(LabGroup), Box::new(TapPolicy)]
}

#[tokio::test]
async fn plan_reads_only_and_marks_dependent_inputs_as_needed() {
    let api = FakeApi::new();
    api.expect(Method::Get, "/groups?$filter", 200, json!({"value": []}));
    let journal = Journal::in_memory().unwrap();
    let planned = plan(&lab(), &api, &journal, &catalog()).await.unwrap();
    assert!(matches!(planned[0].inspection, Inspection::Needed { .. }));
    // TapPolicy needs the group id, which only exists after the group step runs.
    assert!(matches!(planned[1].inspection, Inspection::Needed { .. }));
    assert!(api.calls.lock().unwrap().iter().all(|(m, _, _)| *m == Method::Get));
    assert!(journal.open_entries("abc123").unwrap().is_empty());
}

#[tokio::test]
async fn hydrate_records_changes_then_dehydrate_reverses_newest_first() {
    let api = FakeApi::new();
    // lab-group
    api.expect(Method::Get, "/groups?$filter", 200, json!({"value": []}))
        .expect(Method::Post, "/v1.0/groups", 201, json!({"id": "g1"}))
        .expect(Method::Get, "/groups?$filter", 200, json!({"value": [{"id": "g1"}]}))
        // tap-policy: inspect, apply (get + patch), verify
        .expect(Method::Get, "TemporaryAccessPass", 200, json!({"state": "disabled", "includeTargets": []}))
        .expect(Method::Get, "TemporaryAccessPass", 200, json!({"state": "disabled", "includeTargets": []}))
        .expect(Method::Patch, "TemporaryAccessPass", 204, json!(null))
        .expect(Method::Get, "TemporaryAccessPass", 200, json!({"state": "enabled", "includeTargets": [{"id": "g1"}]}));
    let journal = Journal::in_memory().unwrap();
    let mut updates = Vec::new();
    hydrate(&lab(), &api, &journal, &catalog(), &[], |u| updates.push(u)).await.unwrap();
    assert_eq!(api.remaining(), 0);
    assert_eq!(journal.step_state("abc123", "tap-policy").unwrap(), StepState::Done);
    assert_eq!(journal.output("abc123", "groupId").unwrap().as_deref(), Some("g1"));
    let patch = api.calls_matching(Method::Patch, "TemporaryAccessPass");
    assert_eq!(patch[0].as_ref().unwrap()["includeTargets"][0]["id"], "g1");

    // Dehydrate: restore TAP policy first (unchanged since), then delete + purge the group.
    api.expect(Method::Get, "TemporaryAccessPass", 200, json!({"state": "enabled"}))
        .expect(Method::Patch, "TemporaryAccessPass", 204, json!(null))
        .expect(Method::Delete, "/groups/g1", 204, json!(null))
        .expect(Method::Delete, "/deletedItems/g1", 204, json!(null));
    let report = dehydrate(&lab(), &api, &journal, |_| {}).await.unwrap();
    assert_eq!(api.remaining(), 0);
    assert_eq!(report.removed.len(), 2);
    assert!(report.residuals.is_empty());
    assert!(journal.open_entries("abc123").unwrap().is_empty());
    assert!(journal.steps("abc123").unwrap().is_empty());
    let restored = api.calls_matching(Method::Patch, "TemporaryAccessPass");
    assert_eq!(restored[1].as_ref().unwrap()["state"], "disabled");
}

#[tokio::test]
async fn second_hydrate_creates_no_duplicates() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "groupId", "g1").unwrap();
    api.expect(Method::Get, "/groups?$filter", 200, json!({"value": [{"id": "g1"}]}))
        .expect(Method::Get, "TemporaryAccessPass", 200, json!({"state": "enabled", "includeTargets": [{"id": "all_users"}]}));
    hydrate(&lab(), &api, &journal, &catalog(), &[], |_| {}).await.unwrap();
    assert!(api.calls_matching(Method::Post, "/groups").is_empty());
    assert!(api.calls_matching(Method::Patch, "").is_empty());
}

#[tokio::test]
async fn foreign_group_with_same_name_blocks_instead_of_adopting() {
    let api = FakeApi::new();
    api.expect(Method::Get, "/groups?$filter", 200, json!({"value": [{"id": "someone-elses"}]}));
    let journal = Journal::in_memory().unwrap();
    let result = hydrate(&lab(), &api, &journal, &catalog(), &[], |_| {}).await;
    assert!(result.unwrap_err().contains("not created by this lab"));
    assert_eq!(journal.step_state("abc123", "lab-group").unwrap(), StepState::Failed);
}

#[tokio::test]
async fn drifted_setting_is_left_alone_and_reported() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal
        .record("abc123", "tap-policy", &Change::Patched {
            label: "TAP".into(),
            url: "https://graph.microsoft.com/v1.0/x".into(),
            restore_method: "PATCH".into(),
            prior: json!({"state": "disabled"}),
            applied: json!({"state": "enabled"}),
            compare_keys: vec!["state".into()],
        })
        .unwrap();
    api.expect(Method::Get, "/v1.0/x", 200, json!({"state": "disabled_by_someone"}));
    let report = dehydrate(&lab(), &api, &journal, |_| {}).await.unwrap();
    assert!(report.removed.is_empty());
    assert!(report.residuals[0].reason.starts_with("Left as is"));
    assert!(api.calls_matching(Method::Patch, "").is_empty());
}

#[tokio::test]
async fn failed_undo_keeps_the_entry_for_a_retry() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal
        .record("abc123", "lab-group", &Change::Created { label: "G".into(), delete_url: "https://graph.microsoft.com/v1.0/groups/g".into(), purge_url: None })
        .unwrap();
    api.expect(Method::Delete, "/groups/g", 403, json!({"error": {"code": "Authorization_RequestDenied"}}));
    let report = dehydrate(&lab(), &api, &journal, |_| {}).await.unwrap();
    assert_eq!(report.residuals.len(), 1);
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1);
}

#[tokio::test]
async fn sentinel_registers_provider_onboards_and_undoes() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "workspaceId", "/subscriptions/x/ws").unwrap();
    journal.set_step("abc123", "log-analytics", StepState::Done, "").unwrap();
    let steps: Vec<Box<dyn Step>> = vec![Box::new(secops::SentinelOnboard)];
    api.expect(Method::Get, "onboardingStates/default", 404, json!({"error": {"code": "NotFound"}}))
        .expect(Method::Get, "providers/Microsoft.SecurityInsights?api-version", 200, json!({"registrationState": "NotRegistered"}))
        .expect(Method::Post, "Microsoft.SecurityInsights/register", 200, json!({}))
        .expect(Method::Get, "providers/Microsoft.SecurityInsights?api-version", 200, json!({"registrationState": "Registered"}))
        .expect(Method::Put, "onboardingStates/default", 201, json!({"name": "default"}))
        .expect(Method::Get, "onboardingStates/default", 200, json!({"name": "default"}));
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    assert_eq!(api.remaining(), 0);
    assert_eq!(journal.step_state("abc123", "sentinel").unwrap(), StepState::Done);
    let put = api.calls_matching(Method::Put, "law-e7lab-abc123/providers/Microsoft.SecurityInsights/onboardingStates/default?api-version=2025-09-01");
    assert_eq!(put.len(), 1);

    api.expect(Method::Delete, "onboardingStates/default", 200, json!(null));
    let report = dehydrate(&lab(), &api, &journal, |_| {}).await.unwrap();
    assert_eq!(report.removed.len(), 1);
}

#[tokio::test]
async fn self_attested_step_waits_then_is_done_after_confirmation() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    // Without RoleManagement.Read.Defender the step falls back to the user's confirmation.
    for _ in 0..4 {
        api.expect(Method::Get, "roleManagement/defender", 403, json!({"error": {"code": "Forbidden"}}));
    }
    let steps: Vec<Box<dyn Step>> = vec![Box::new(secops::DefenderUrbac)];
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    assert_eq!(journal.step_state("abc123", "defender-urbac").unwrap(), StepState::WaitingForUser);
    assert!(confirm_guided(&lab(), &api, &journal, steps[0].as_ref()).await.unwrap());
    assert_eq!(journal.step_state("abc123", "defender-urbac").unwrap(), StepState::Done);
    let planned = plan(&lab(), &api, &journal, &steps).await.unwrap();
    assert!(matches!(planned[0].inspection, Inspection::Done { .. }));
    // The portal change can only be undone by the user, so dehydrate lists it.
    let report = dehydrate(&lab(), &api, &journal, |_| {}).await.unwrap();
    assert_eq!(report.residuals.len(), 1);
    assert!(api.calls.lock().unwrap().iter().all(|(_, u, _)| u.contains("roleManagement/defender")));
}

#[tokio::test]
async fn defender_urbac_is_verified_when_role_definitions_are_readable() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, "roleManagement/defender", 200, json!({"value": [{"id": "r1"}]}));
    let steps: Vec<Box<dyn Step>> = vec![Box::new(secops::DefenderUrbac)];
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    assert_eq!(journal.step_state("abc123", "defender-urbac").unwrap(), StepState::Done);
}

#[tokio::test]
async fn defender_portal_step_verifies_through_xdr_connector() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "workspaceId", "/subscriptions/x/ws").unwrap();
    let step = secops::DefenderPortalConnect;
    api.expect(Method::Get, "dataConnectors", 200, json!({"value": [{"kind": "AzureActiveDirectory"}]}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "defender-portal" };
    assert!(matches!(step.inspect(&ctx).await.unwrap(), Inspection::Needed { .. }));
    api.expect(Method::Get, "dataConnectors", 200, json!({"value": [{"kind": "MicrosoftThreatProtection"}]}));
    assert!(matches!(step.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
}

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
    api.expect(Method::Get, "configurationPolicies", 200, json!({"value": [edr("old", "E7 Lab old EDR onboarding", "gone")]}))
        .expect(Method::Get, "configurationPolicies", 200, json!({"value": []}))
        .expect(Method::Post, "deviceManagement/configurationPolicies", 400, json!({"error": {"message": "rejected"}}))
        .expect(Method::Get, "configurationPolicies", 200, json!({"value": [edr("old", "E7 Lab old EDR onboarding", "gone")]}))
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
fn every_step_that_can_wait_for_the_user_has_a_portal_guide() {
    for id in ["defender-intune", "mde-onboarding", "defender-portal", "defender-urbac", "perception"] {
        let guide = guides::for_step(id);
        assert!(guide.len() >= 3, "{id} needs a guide");
        assert!(guide[0].url.is_some(), "{id}: the first item opens the page");
    }
}

#[tokio::test]
async fn perception_is_verified_through_its_azure_entitlement() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", "defender-urbac", StepState::Done, "").unwrap();
    journal.set_step("abc123", "defender-portal", StepState::Done, "").unwrap();
    api.expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": [{"subscriptionId": "s1", "resourceGroup": "rg1"}]}));
    let steps: Vec<Box<dyn Step>> = vec![Box::new(secops::Perception)];
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    assert_eq!(journal.step_state("abc123", "perception").unwrap(), StepState::Done);
    assert!(journal.open_entries("abc123").unwrap().is_empty(), "a pre-existing entitlement is never journaled");
}

/// Tenant-wide configuration that already exists is reused: inspect finds it,
/// apply never runs, nothing is journaled, so dehydrate never removes it.
#[tokio::test]
async fn pre_existing_tenant_configuration_is_reused_and_never_journaled() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "workspaceId", "/subscriptions/x/ws").unwrap();
    for step in ["lab-group", "sentinel"] {
        journal.set_step("abc123", step, StepState::Done, "").unwrap();
    }
    api.expect(Method::Get, "mobileThreatDefenseConnectors", 200, json!({"partnerState": "enabled", "windowsEnabled": true}))
        .expect(Method::Get, "configurationPolicies", 200, json!({"value": [{"id": "theirs", "name": "Company EDR", "templateReference": {"templateFamily": "endpointSecurityEndpointDetectionAndResponse"}, "assignments": [{"target": {"@odata.type": "#microsoft.graph.allDevicesAssignmentTarget"}}]}]}))
        .expect(Method::Get, "dataConnectors", 200, json!({"value": [{"kind": "MicrosoftThreatProtection"}]}))
        .expect(Method::Get, "roleManagement/defender", 200, json!({"value": [{"id": "r1"}]}))
        .expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": [{"subscriptionId": "s", "resourceGroup": "rg"}]}));
    let steps: Vec<Box<dyn Step>> = vec![
        Box::new(DefenderIntuneConnection),
        Box::new(MdeOnboardingPolicy),
        Box::new(secops::DefenderPortalConnect),
        Box::new(secops::DefenderUrbac),
        Box::new(secops::Perception),
    ];
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    for id in ["defender-intune", "mde-onboarding", "defender-portal", "defender-urbac", "perception"] {
        assert_eq!(journal.step_state("abc123", id).unwrap(), StepState::Done, "{id}");
    }
    assert!(journal.open_entries("abc123").unwrap().is_empty(), "nothing pre-existing may be journaled");
    for method in [Method::Post, Method::Patch, Method::Put, Method::Delete] {
        assert!(api.calls.lock().unwrap().iter().all(|(m, u, _)| *m != method || u.contains("ResourceGraph")), "no writes for reused config");
    }
    let report = dehydrate(&lab(), &api, &journal, |_| {}).await.unwrap();
    assert!(report.residuals.is_empty());
}

#[tokio::test]
async fn removing_billable_resources_keeps_tenant_configuration() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let created = |label: &str, url: &str| Change::Created { label: label.into(), delete_url: url.into(), purge_url: None };
    journal.record("abc123", "lab-group", &created("Group LAB-E7-abc123", "https://graph.microsoft.com/v1.0/groups/g1")).unwrap();
    journal.record("abc123", "resource-group", &created("Resource group rg-e7lab-abc123", "https://management.azure.com/subscriptions/s/resourceGroups/rg")).unwrap();
    journal.record("abc123", "session-host", &created("VM e7lab-abc123", "https://management.azure.com/subscriptions/s/resourceGroups/rg/providers/Microsoft.Compute/virtualMachines/vm")).unwrap();
    journal.set_step("abc123", "session-host", StepState::Done, "").unwrap();
    journal.set_step("abc123", "lab-group", StepState::Done, "").unwrap();

    let preview = billable_preview(&journal, "abc123", &steps::catalog(), 0).unwrap();
    assert_eq!(preview.items.len(), 2);
    assert!(preview.monthly_usd >= 60, "the VM's saving is shown");
    assert_eq!(preview.items[0].label, "VM e7lab-abc123", "newest first");

    api.expect(Method::Delete, "virtualMachines/vm", 204, json!(null)).expect(Method::Delete, "resourceGroups/rg", 202, json!(null))
        // 202 is only accepted: the group counts as removed once a GET returns 404.
        .expect(Method::Get, "resourceGroups/rg", 404, json!({"error": {"code": "ResourceGroupNotFound"}}));
    let report = remove_billable(&lab(), &api, &journal, &["u1".to_string()], |_| {}).await.unwrap();
    assert_eq!(report.residuals.len(), 0, "{:?}", report.residuals);
    assert!(api.calls_matching(Method::Delete, "groups/g1").is_empty(), "the group stays");
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1);
    assert_eq!(journal.step_state("abc123", "session-host").unwrap(), StepState::Pending);
    assert_eq!(journal.step_state("abc123", "lab-group").unwrap(), StepState::Done);
}

#[tokio::test]
async fn operator_roles_keep_what_you_hold_and_record_only_what_the_app_adds() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let role = |id: &str| json!({"value": [{"id": id}]});
    let none = json!({"value": []});
    // inspect
    api.expect(Method::Get, "/me", 200, json!({"id": "me1"}))
        .expect(Method::Get, "Billing+Administrator", 200, role("billing"))
        .expect(Method::Get, "roleAssignmentSchedules", 200, role("held"))
        .expect(Method::Get, "Security+Administrator", 200, role("sec"))
        .expect(Method::Get, "roleAssignmentSchedules", 200, none.clone())
        .expect(Method::Get, "'AI+Administrator", 200, none.clone())
        .expect(Method::Get, "Agent+ID+Administrator", 200, role("agent"))
        .expect(Method::Get, "roleAssignmentSchedules", 200, role("held"))
        .expect(Method::Get, "roleAssignments", 200, json!({"value": [{"properties": {"roleDefinitionId": "/providers/x/roleDefinitions/8e3af657-a8ff-443c-a75c-2fe8c4bcb635"}}]}));
    // apply
    api.expect(Method::Get, "/me", 200, json!({"id": "me1"}))
        .expect(Method::Get, "Billing+Administrator", 200, role("billing"))
        .expect(Method::Get, "roleAssignmentSchedules", 200, role("held"))
        .expect(Method::Get, "Security+Administrator", 200, role("sec"))
        .expect(Method::Get, "roleAssignmentSchedules", 200, none.clone())
        .expect(Method::Post, "roleAssignmentScheduleRequests", 201, json!({}))
        .expect(Method::Get, "'AI+Administrator", 200, none.clone())
        .expect(Method::Get, "Agent+ID+Administrator", 200, role("agent"))
        .expect(Method::Get, "roleAssignmentSchedules", 200, role("held"))
        .expect(Method::Get, "roleAssignments", 200, json!({"value": [{"properties": {"roleDefinitionId": "/providers/x/roleDefinitions/8e3af657-a8ff-443c-a75c-2fe8c4bcb635"}}]}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "operator-roles" };
    let needed = OperatorRoles.inspect(&ctx).await.unwrap();
    assert!(matches!(&needed, Inspection::Needed { changes } if changes == &vec!["Assign Security Administrator to you".to_string()]), "{needed:?}");
    let message = OperatorRoles.apply(&ctx).await.unwrap();
    assert!(message.contains("Security Administrator: assigned for 365 days") && message.contains("AI Administrator: not offered") && message.contains("Owner on the subscription: already held"), "{message}");
    let entries = journal.open_entries("abc123").unwrap();
    assert_eq!(entries.len(), 1, "only the role the app added is recorded");
}

#[tokio::test]
async fn a_resource_group_still_being_deleted_is_waited_for_not_reused() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, "resourcegroups/rg-e7lab", 200, json!({"tags": {"e7lab": "abc123"}, "properties": {"provisioningState": "Deleting"}}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "resource-group" };
    assert!(matches!(steps::ResourceGroup.inspect(&ctx).await.unwrap(), Inspection::Needed { .. }));
}

#[tokio::test]
async fn a_secondary_workspace_seen_in_the_portal_counts_as_connected() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "workspaceId", "/subscriptions/x/ws").unwrap();
    journal.set_output("abc123", "defenderPortalWorkspace", "c1").unwrap();
    api.expect(Method::Get, "dataConnectors", 200, json!({"value": []}))
        .expect(Method::Get, "/subscriptions/x/ws?", 200, json!({"properties": {"customerId": "c1"}}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "defender-portal" };
    assert!(matches!(secops::DefenderPortalConnect.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
    // A rebuilt workspace has a new customer ID, so the old record does not count.
    api.expect(Method::Get, "dataConnectors", 200, json!({"value": []}))
        .expect(Method::Get, "/subscriptions/x/ws?", 200, json!({"properties": {"customerId": "c2"}}));
    assert!(matches!(secops::DefenderPortalConnect.inspect(&ctx).await.unwrap(), Inspection::Needed { .. }));
}

#[tokio::test]
async fn defender_portal_is_to_do_while_sentinel_is_not_on_yet() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "workspaceId", "/subscriptions/x/ws").unwrap();
    api.expect(Method::Get, "dataConnectors", 400, json!({"error": {"code": "BadRequest", "message": "Workspace 'w' is not onboarded to Microsoft Sentinel."}}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "defender-portal" };
    assert!(matches!(secops::DefenderPortalConnect.inspect(&ctx).await.unwrap(), Inspection::Needed { .. }));
}

#[tokio::test]
async fn the_plan_reports_each_step_as_it_is_read() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let catalog = steps::catalog();
    let seen = std::sync::Mutex::new(Vec::new());
    let plan = crate::engine::plan_with_progress(&lab(), &api, &journal, &catalog, |n, total, _| seen.lock().unwrap().push((n, total))).await.unwrap();
    let seen = seen.into_inner().unwrap();
    assert_eq!(plan.len(), catalog.len());
    assert_eq!(seen.len(), catalog.len());
    assert_eq!(seen.last(), Some(&(catalog.len(), catalog.len())));
}

#[test]
fn api_errors_become_one_readable_sentence() {
    let raw = r#"GET /subscriptions/x/dataConnectors returned 400 (BadRequest): {"error":{"code":"BadRequest","message":"Workspace 'law' is not onboarded to Microsoft Sentinel. Please onboard through the portal (https://learn.microsoft.com/x)"}}"#;
    assert_eq!(crate::engine::summarize_error(raw), "Microsoft answered 400: Workspace 'law' is not onboarded to Microsoft Sentinel.");
    assert_eq!(crate::engine::summarize_error("Choose a subscription first."), "Choose a subscription first.");
}

#[tokio::test]
async fn a_step_whose_prerequisite_is_still_to_do_is_never_your_turn() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", "defender-portal", StepState::WaitingForUser, "Finish this step in the portal").unwrap();
    let catalog = steps::catalog();
    let plan = crate::engine::plan(&lab(), &api, &journal, &catalog).await.unwrap();
    let step = plan.iter().find(|p| p.info.id == "defender-portal").unwrap();
    assert_eq!(step.state, StepState::Pending);
    match &step.inspection {
        Inspection::Needed { changes } => assert!(changes[0].starts_with("Runs after"), "{changes:?}"),
        other => panic!("expected Needed, got {other:?}"),
    }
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
}

#[test]
fn a_stored_vm_join_failure_reads_as_a_next_step() {
    let raw = "VM deployment failed: ... 'AAD Join failed ... The hostname is already used by another device in this tenant, please change the VM name to redeploy the extension.'";
    assert!(crate::engine::readable_message(raw).contains("Choose Try again"));
}

#[tokio::test]
async fn dehydrate_hands_tenant_wide_settings_to_another_lab_but_deletes_its_own_objects() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let created = |label: &str, url: &str| Change::Created { label: label.into(), delete_url: url.into(), purge_url: None };
    journal.record("abc123", "personas", &created("User lab-user1", "https://graph.microsoft.com/v1.0/users/u1")).unwrap();
    journal.record("abc123", "tap-policy", &Change::Patched {
        label: "Temporary Access Pass policy".into(), url: "https://graph.microsoft.com/v1.0/policies/tap".into(), restore_method: "PATCH".into(),
        prior: json!({"state": "disabled"}), applied: json!({"state": "enabled"}), compare_keys: vec!["state".into()],
    }).unwrap();
    journal.set_step("xyz789", "personas", StepState::Done, "").unwrap();
    journal.set_step("xyz789", "tap-policy", StepState::Done, "").unwrap();
    api.expect(Method::Delete, "users/u1", 204, json!(null));
    let mut ctx = lab();
    ctx.other_labs = vec!["xyz789".into()];

    let report = dehydrate(&ctx, &api, &journal, |_| {}).await.unwrap();
    assert_eq!(api.calls_matching(Method::Delete, "users/u1").len(), 1, "this lab's persona is its own, whatever the other lab did");
    assert!(api.calls_matching(Method::Patch, "policies/tap").is_empty(), "the shared tenant setting stays");
    assert!(report.residuals.iter().any(|r| r.reason.starts_with("Kept: still used by lab xyz789")));
    assert_eq!(journal.open_entries("xyz789").unwrap().len(), 1, "the other lab now restores it");
}

#[tokio::test]
async fn saving_cost_keeps_licenses_only_for_users_another_lab_recorded() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_step("xyz789", "licenses", StepState::Done, "").unwrap();
    let mut ctx = lab();
    ctx.options.license_sku_id = "sku".into();
    ctx.other_labs = vec!["xyz789".into()];
    // The other lab's personas are different users: this lab's licenses go back.
    journal.set_output("xyz789", "user:lab-user1", "u9").unwrap();
    api.expect(Method::Post, "users/u1/assignLicense", 200, json!({}));
    remove_billable(&ctx, &api, &journal, &["u1".to_string()], |_| {}).await.unwrap();
    assert_eq!(api.calls_matching(Method::Post, "assignLicense").len(), 1);
    // Same user recorded by the other lab: kept.
    let api = FakeApi::new();
    journal.set_output("xyz789", "user:lab-user1", "u1").unwrap();
    let report = remove_billable(&ctx, &api, &journal, &["u1".to_string()], |_| {}).await.unwrap();
    assert!(api.calls_matching(Method::Post, "assignLicense").is_empty());
    assert!(report.residuals.iter().any(|r| r.label == "Persona licenses"));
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
async fn dehydrate_deletes_the_edr_policy_named_for_the_lab_even_when_made_in_the_portal() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal
        .record("abc123", "mde-onboarding", &Change::Manual { label: "Intune EDR onboarding policy".into(), undo_hint: "Delete it".into(), portal_url: "https://intune".into() })
        .unwrap();
    api.expect(Method::Get, "configurationPolicies", 200, json!({"value": [
            {"id": "p1", "name": "E7 Lab abc123 EDR onboarding"},
            {"id": "p2", "name": "Company EDR"}
        ]}))
        .expect(Method::Delete, "configurationPolicies/p1", 204, json!(null));
    let report = dehydrate(&lab(), &api, &journal, |_| {}).await.unwrap();
    assert_eq!(report.removed, vec!["Intune EDR onboarding policy".to_string()]);
    assert!(api.calls_matching(Method::Delete, "configurationPolicies/p2").is_empty(), "never someone else's policy");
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
async fn a_failed_edr_policy_delete_keeps_the_entry_for_a_retry() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal
        .record("abc123", "mde-onboarding", &Change::Manual { label: "Intune EDR onboarding policy".into(), undo_hint: "Delete it".into(), portal_url: "https://intune".into() })
        .unwrap();
    for _ in 0..8 {
        api.expect(Method::Get, "configurationPolicies", 500, json!({"error": {"code": "InternalServerError"}}));
    }
    let report = dehydrate(&lab(), &api, &journal, |_| {}).await.unwrap();
    assert!(report.removed.is_empty());
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1, "the next dehydrate retries");
    assert!(report.residuals.iter().all(|r| r.portal_url.is_none()));
}

#[tokio::test]
async fn a_pim_policy_rejection_is_not_treated_as_removed() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal
        .record("abc123", "operator-roles", &Change::RoleAssigned { label: "Security Administrator for you (operator)".into(), principal_id: "u1".into(), role_definition_id: "r1".into() })
        .unwrap();
    api.expect(Method::Post, "roleAssignmentScheduleRequests", 400, json!({"error": {"code": "RoleAssignmentRequestPolicyValidationFailed"}}));
    let report = dehydrate(&lab(), &api, &journal, |_| {}).await.unwrap();
    assert!(report.removed.is_empty());
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1);
}

#[tokio::test]
async fn verify_keeps_the_steps_own_instruction() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", "defender-urbac", StepState::WaitingForUser, "Ask a subscription Owner to grant you Owner.").unwrap();
    for _ in 0..4 {
        api.expect(Method::Get, "roleManagement/defender", 403, json!({"error": {"code": "Forbidden"}}));
    }
    struct NeverVisible;
    #[async_trait::async_trait]
    impl Step for NeverVisible {
        fn info(&self) -> StepInfo { secops::DefenderUrbac.info() }
        async fn inspect(&self, _: &StepCtx<'_>) -> Result<Inspection, String> { Ok(Inspection::Needed { changes: vec![] }) }
        async fn apply(&self, _: &StepCtx<'_>) -> Result<String, String> { Ok(String::new()) }
    }
    assert!(!confirm_guided(&lab(), &api, &journal, &NeverVisible).await.unwrap());
    let row = journal.steps("abc123").unwrap().into_iter().find(|r| r.step_id == "defender-urbac").unwrap();
    assert_eq!(row.message, "Ask a subscription Owner to grant you Owner.");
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
    let steps: Vec<Box<dyn Step>> = vec![Box::new(MdeOnboardingPolicy)];
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    assert_eq!(journal.step_state("abc123", "mde-onboarding").unwrap(), StepState::Done);
    assert!(api.calls_matching(Method::Post, "createCopy").is_empty());
    assert_eq!(api.calls_matching(Method::Post, "configurationPolicies").len(), 1, "only the assign");
}

#[test]
fn engine_strings_name_real_buttons() {
    for src in [include_str!("mod.rs"), include_str!("steps.rs"), include_str!("secops.rs"), include_str!("gsa.rs"), include_str!("foundry.rs")] {
        assert!(!src.contains("choose Verify"), "the button is Check now");
        assert!(!src.contains("Workloads settings"), "the portal label is Workload settings");
    }
}

#[tokio::test]
async fn gsa_client_is_blocked_on_a_multi_session_desktop() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", "gsa-profiles", StepState::Done, "").unwrap();
    journal.set_step("abc123", "intune-enrollment", StepState::Done, "").unwrap();
    let steps: Vec<Box<dyn Step>> = vec![Box::new(super::gsa::GsaClient)];
    let mut with_vm = lab();
    with_vm.options.include_vm = true;
    let planned = plan(&with_vm, &api, &journal, &steps).await.unwrap();
    assert!(matches!(&planned[0].inspection, Inspection::Blocked { reason } if reason.contains("multi-session")), "{:?}", planned[0].inspection);
}

#[tokio::test]
async fn gsa_activation_reports_its_real_states() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, "tenantStatus", 200, json!({"onboardingStatus": "onboardingInProgress"}))
        .expect(Method::Get, "tenantStatus", 200, json!({"onboardingStatus": "onboardingErrorOccurred", "onboardingErrorMessage": "License missing"}));
    let steps: Vec<Box<dyn Step>> = vec![Box::new(super::gsa::GsaTenant)];
    let first = plan(&lab(), &api, &journal, &steps).await.unwrap();
    assert!(matches!(&first[0].inspection, Inspection::Needed { changes } if changes[0].contains("Wait")));
    let second = plan(&lab(), &api, &journal, &steps).await.unwrap();
    assert!(matches!(&second[0].inspection, Inspection::Blocked { reason } if reason.contains("License missing")));
}

#[tokio::test]
async fn tap_undo_removes_only_the_lab_target_and_keeps_what_an_admin_added() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.record("abc123", "tap-policy", &Change::Patched {
        label: "Temporary Access Pass policy".into(), url: "https://graph.microsoft.com/v1.0/policies/tap".into(), restore_method: "PATCH".into(),
        prior: json!({"state": "disabled", "includeTargets": [{"id": "all_users"}]}),
        applied: json!({"state": "enabled", "includeTargets": [{"id": "g1"}]}),
        compare_keys: vec!["state".into()],
    }).unwrap();
    api.expect(Method::Get, "policies/tap", 200, json!({"state": "enabled", "includeTargets": [{"id": "g1"}, {"id": "helpdesk"}]}))
        .expect(Method::Patch, "policies/tap", 204, json!(null));
    dehydrate(&lab(), &api, &journal, |_| {}).await.unwrap();
    let body = api.calls_matching(Method::Patch, "policies/tap")[0].clone().unwrap().to_string();
    assert!(body.contains("helpdesk") && !body.contains("\"g1\"") && !body.contains("all_users"), "{body}");
}

#[tokio::test]
async fn tap_undo_puts_the_prior_policy_back_when_nothing_else_was_added() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.record("abc123", "tap-policy", &Change::Patched {
        label: "Temporary Access Pass policy".into(), url: "https://graph.microsoft.com/v1.0/policies/tap".into(), restore_method: "PATCH".into(),
        prior: json!({"state": "disabled", "includeTargets": [{"id": "all_users"}]}),
        applied: json!({"state": "enabled", "includeTargets": [{"id": "g1"}]}),
        compare_keys: vec!["state".into()],
    }).unwrap();
    api.expect(Method::Get, "policies/tap", 200, json!({"state": "enabled", "includeTargets": [{"id": "g1"}]}))
        .expect(Method::Patch, "policies/tap", 204, json!(null));
    dehydrate(&lab(), &api, &journal, |_| {}).await.unwrap();
    let body = api.calls_matching(Method::Patch, "policies/tap")[0].clone().unwrap().to_string();
    assert!(body.contains("disabled") && body.contains("all_users"), "{body}");
}
