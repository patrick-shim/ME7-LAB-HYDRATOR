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
            single_session: false,
            mcp_gateway: false,
            vm_agents: false,
            juice_shop: false,
            juice_domain: String::new(),
            juice_host: String::new(),
            juice_token: String::new(),
            license_lenders: vec![],
            agent_org_share: false,
            perception_scenarios: false,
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
    // lab-group: inspect, apply (look again, create), verify
    api.expect(Method::Get, "/groups?$filter", 200, json!({"value": []}))
        .expect(Method::Get, "/groups?$filter", 200, json!({"value": []}))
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
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(api.remaining(), 0);
    assert_eq!(report.removed.len(), 2);
    assert!(report.residuals.is_empty());
    assert!(journal.open_entries("abc123").unwrap().is_empty());
    assert!(journal.steps("abc123").unwrap().is_empty());
    assert_eq!(journal.output("abc123", "groupId").unwrap(), None);
    // The removed VM's Defender records no longer count for the lab's next VM.
    assert!(crate::engine::hunting::LabVms::of(&journal, "abc123").unwrap().since.is_some());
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
    // Blocked for you to sort out (rename or remove it), not taken over and not a failure.
    hydrate(&lab(), &api, &journal, &catalog(), &["lab-group".to_owned()], |_| {}).await.unwrap();
    assert_eq!(journal.step_state("abc123", "lab-group").unwrap(), StepState::Pending);
    let blocked = super::blocked_steps(&journal, "abc123").unwrap();
    assert!(blocked.len() == 1 && blocked[0].0 == "lab-group" && blocked[0].1.contains("not created by this lab"), "{blocked:?}");
    assert!(api.calls_matching(Method::Post, "/groups").is_empty());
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
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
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
    api.expect(Method::Get, "/groups/g", 200, json!({"id": "g"}));
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(report.residuals.len(), 1);
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1);
}

#[tokio::test]
async fn a_refused_device_delete_names_the_permission_and_stays_open_for_a_retry() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal
        .record("abc123", "session-host", &Change::Created { label: "Entra device vm-e7lab".into(), delete_url: "https://graph.microsoft.com/v1.0/devices/d1".into(), purge_url: None })
        .unwrap();
    api.expect(Method::Delete, "/devices/d1", 403, json!({"error": {"code": "Authorization_RequestDenied", "message": "Insufficient privileges to complete the operation."}}));
    api.expect(Method::Get, "/devices/d1", 200, json!({"id": "d1"}));
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(report.residuals.len(), 1);
    assert_eq!(report.residuals[0].reason, super::DEVICE_DELETE_REFUSED);
    assert!(report.residuals[0].reason.contains("Directory.AccessAsUser.All") && report.residuals[0].reason.contains("Set up this tenant again"));
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1, "kept, so the next Dehydrate retries it");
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
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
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
    assert!(!confirm_guided(&lab(), &api, &journal, steps[0].as_ref(), false).await.unwrap(), "Check now never takes your word for it");
    assert!(confirm_guided(&lab(), &api, &journal, steps[0].as_ref(), true).await.unwrap());
    assert_eq!(journal.step_state("abc123", "defender-urbac").unwrap(), StepState::Done);
    assert!(confirm_guided(&lab(), &api, &journal, steps[0].as_ref(), true).await.is_err(), "no longer waiting");
    let planned = plan(&lab(), &api, &journal, &steps).await.unwrap();
    assert!(matches!(planned[0].inspection, Inspection::Done { .. }));
    // The portal change can only be undone by the user, so dehydrate lists it.
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(report.residuals.len(), 1);
    assert!(api.calls.lock().unwrap().iter().all(|(_, u, _)| u.contains("roleManagement/defender")));
}

#[tokio::test]
async fn readable_rbac_roles_do_not_prove_unified_rbac_is_active() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    // Readable role definitions: a hint only. The step waits for you.
    api.expect(Method::Get, "roleManagement/defender", 200, json!({"value": [{"id": "r1"}]}))
        .expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": []}))
        .expect(Method::Get, "roleManagement/defender", 200, json!({"value": [{"id": "r1"}]}))
        .expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": []}));
    let steps: Vec<Box<dyn Step>> = vec![Box::new(secops::DefenderUrbac)];
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    assert_eq!(journal.step_state("abc123", "defender-urbac").unwrap(), StepState::WaitingForUser);
}

#[tokio::test]
async fn unified_rbac_is_done_when_the_defender_window_saw_it_active() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "defenderUrbacActive", "11111111-1111-1111-1111-111111111111 2026-12-13 11:40").unwrap();
    let steps: Vec<Box<dyn Step>> = vec![Box::new(secops::DefenderUrbac)];
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    assert_eq!(journal.step_state("abc123", "defender-urbac").unwrap(), StepState::Done);
}

#[tokio::test]
async fn unified_rbac_seen_in_another_tenant_does_not_count() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "defenderUrbacActive", "99999999-9999-9999-9999-999999999999 2026-12-13 11:40").unwrap();
    let steps: Vec<Box<dyn Step>> = vec![Box::new(secops::DefenderUrbac)];
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    assert_ne!(journal.step_state("abc123", "defender-urbac").unwrap(), StepState::Done);
}

#[tokio::test]
async fn unified_rbac_is_done_by_itself_when_perception_is_already_set_up() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, "roleManagement/defender", 200, json!({"value": [{"id": "r1"}]}))
        .expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": [{"subscriptionId": "s1", "resourceGroup": "rg1"}]}));
    let steps: Vec<Box<dyn Step>> = vec![Box::new(secops::DefenderUrbac)];
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    assert_eq!(journal.step_state("abc123", "defender-urbac").unwrap(), StepState::Done);
    // Nothing was written, and you were not asked.
    assert!(api.calls.lock().unwrap().iter().all(|(m, u, _)| *m == Method::Get || u.contains("ResourceGraph")));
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
    // A plan only reads: seeing the connector there writes nothing.
    api.expect(Method::Get, "dataConnectors", 200, json!({"value": [{"kind": "MicrosoftThreatProtection"}]}));
    assert!(matches!(step.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
    assert!(journal.output("abc123", secops::VERIFIED_KEY).unwrap().is_none());
    // Verify records it, for this workspace.
    api.expect(Method::Get, "dataConnectors", 200, json!({"value": [{"kind": "MicrosoftThreatProtection"}]}))
        .expect(Method::Get, "/subscriptions/x/ws", 200, json!({"properties": {"customerId": "cid-1"}}));
    assert!(step.verify(&ctx).await.unwrap());
    // Microsoft later drops the connector from the listing: once seen, the step stays connected.
    api.expect(Method::Get, "dataConnectors", 200, json!({"value": []}))
        .expect(Method::Get, "/subscriptions/x/ws", 200, json!({"properties": {"customerId": "cid-1"}}));
    assert!(matches!(step.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
    // A rebuilt workspace (new customerId) must be connected again.
    api.expect(Method::Get, "dataConnectors", 200, json!({"value": []}))
        .expect(Method::Get, "/subscriptions/x/ws", 200, json!({"properties": {"customerId": "cid-2"}}));
    assert!(matches!(step.inspect(&ctx).await.unwrap(), Inspection::Needed { .. }));
}

#[tokio::test]
async fn a_built_step_that_no_longer_matches_shows_as_changed() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "groupId", "g1").unwrap();
    journal.set_step("abc123", "lab-group", StepState::Done, "Verified.").unwrap();
    api.expect(Method::Get, "/groups?$filter", 200, json!({"value": []}));
    let steps: Vec<Box<dyn Step>> = vec![Box::new(LabGroup)];
    let planned = plan(&lab(), &api, &journal, &steps).await.unwrap();
    assert_eq!(planned[0].state, StepState::Pending);
    assert!(planned[0].message.starts_with("Changed since it was built"), "{}", planned[0].message);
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
fn every_step_that_can_wait_for_the_user_has_a_portal_guide() {
    // Every step that can hand over to the user: Guided ones, and those whose
    // source sends NEEDS_PORTAL.
    let sources = [include_str!("steps.rs"), include_str!("secops.rs"), include_str!("gsa.rs"), include_str!("ai_agents.rs"), include_str!("foundry.rs")].concat();
    let mut ids: Vec<&str> = steps::catalog().iter().filter(|s| s.info().mode == StepMode::Guided).map(|s| s.info().id).collect();
    ids.extend(["defender-intune", "mde-onboarding", "defender-portal", "gsa-tenant", "operator-roles", "perception-readiness"]);
    assert!(sources.matches("{NEEDS_PORTAL}").count() <= ids.len() + 2, "a new NEEDS_PORTAL emitter needs its id listed here and a guide");
    for id in ids {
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
    journal.set_step("abc123", "perception-readiness", StepState::Done, "").unwrap();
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
    // Unified RBAC was confirmed earlier: only a confirmation proves it.
    journal.set_output("abc123", "attested:defender-urbac", "2026-12-01").unwrap();
    for step in ["lab-group", "sentinel", "perception-readiness"] {
        journal.set_step("abc123", step, StepState::Done, "").unwrap();
    }
    api.expect(Method::Get, "mobileThreatDefenseConnectors", 200, json!({"partnerState": "enabled", "windowsEnabled": true}))
        .expect(Method::Get, "configurationPolicies", 200, json!({"value": [{"id": "theirs", "name": "Company EDR", "templateReference": {"templateFamily": "endpointSecurityEndpointDetectionAndResponse"}, "assignments": [{"target": {"@odata.type": "#microsoft.graph.allDevicesAssignmentTarget"}}]}]}))
        .expect(Method::Get, "configurationPolicies/theirs/settings", 200, json!({"value": [{"settingInstance": {
            "settingDefinitionId": "device_vendor_msft_windowsadvancedthreatprotection_configurationtype",
            "choiceSettingValue": {"value": "device_vendor_msft_windowsadvancedthreatprotection_configurationtype_onboard"}}}]}))
        .expect(Method::Get, "dataConnectors", 200, json!({"value": [{"kind": "MicrosoftThreatProtection"}]}))
        // Seen connected: kept for later checks (an output, not a change).
        .expect(Method::Get, "/subscriptions/x/ws", 200, json!({"properties": {"customerId": "c1"}}))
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
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert!(report.residuals.is_empty());
}

#[tokio::test]
async fn removing_billable_resources_keeps_tenant_configuration() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let created = |label: &str, url: &str| Change::Created { label: label.into(), delete_url: url.into(), purge_url: None };
    journal.record("abc123", "lab-group", &created("Group LAB-E7-abc123", "https://graph.microsoft.com/v1.0/groups/g1")).unwrap();
    // The URLs the steps really record (rg_url writes "resourcegroups").
    let rg = format!("{}?api-version=2021-04-01", lab().rg_url());
    let vm = format!("{}/providers/Microsoft.Compute/virtualMachines/vm?api-version=2024-07-01", lab().rg_url());
    journal.record("abc123", "resource-group", &created("Resource group rg-e7lab-abc123", &rg)).unwrap();
    journal.record("abc123", "session-host", &created("VM e7lab-abc123", &vm)).unwrap();
    journal.set_step("abc123", "session-host", StepState::Done, "").unwrap();
    journal.set_step("abc123", "lab-group", StepState::Done, "").unwrap();

    let preview = billable_preview(&journal, "abc123", &steps::catalog(), 0).unwrap();
    assert_eq!(preview.items.len(), 2);
    assert!(preview.monthly_usd >= 60, "the VM's saving is shown");
    assert_eq!(preview.items[0].label, "VM e7lab-abc123", "newest first");

    api.expect(Method::Delete, "virtualMachines/vm", 202, json!(null))
        .expect(Method::Get, "virtualMachines/vm", 200, json!({"properties": {"provisioningState": "Deleting"}}))
        .expect(Method::Get, "virtualMachines/vm", 404, json!(null))
        .expect(Method::Delete, "resourcegroups/rg-e7lab-abc123?", 202, json!(null))
        // 202 is only accepted: the group counts as removed once a GET returns 404.
        .expect(Method::Get, "resourcegroups/rg-e7lab-abc123?", 200, json!({"properties": {"provisioningState": "Deleting"}}))
        .expect(Method::Get, "resourcegroups/rg-e7lab-abc123?", 404, json!({"error": {"code": "ResourceGroupNotFound"}}));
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
        .expect(Method::Get, "roleAssignments", 200, json!({"value": [{"properties": {"scope": "/subscriptions/22222222-2222-2222-2222-222222222222", "roleDefinitionId": "/providers/x/roleDefinitions/8e3af657-a8ff-443c-a75c-2fe8c4bcb635"}}]}));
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
        .expect(Method::Get, "roleAssignments", 200, json!({"value": [{"properties": {"scope": "/subscriptions/22222222-2222-2222-2222-222222222222", "roleDefinitionId": "/providers/x/roleDefinitions/8e3af657-a8ff-443c-a75c-2fe8c4bcb635"}}]}));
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
async fn a_run_that_sees_the_xdr_connector_keeps_the_workspace_connected_when_the_listing_drops_it() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "workspaceId", "/subscriptions/x/ws").unwrap();
    journal.set_step("abc123", "sentinel", StepState::Done, "").unwrap();
    let steps: Vec<Box<dyn Step>> = vec![Box::new(secops::DefenderPortalConnect)];
    // First pass: the connector is listed.
    api.expect(Method::Get, "dataConnectors", 200, json!({"value": [{"kind": "MicrosoftThreatProtection"}]}))
        .expect(Method::Get, "/subscriptions/x/ws", 200, json!({"properties": {"customerId": "cid-1"}}));
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    assert_eq!(journal.step_state("abc123", "defender-portal").unwrap(), StepState::Done);
    // Second pass, minutes later: the listing has dropped it, as seen on a live lab.
    api.expect(Method::Get, "dataConnectors", 200, json!({"value": []}))
        .expect(Method::Get, "/subscriptions/x/ws", 200, json!({"properties": {"customerId": "cid-1"}}));
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    assert_eq!(journal.step_state("abc123", "defender-portal").unwrap(), StepState::Done);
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

#[test]
fn a_proxy_page_and_intune_json_read_as_plain_sentences() {
    use crate::api::{classify, ApiError, ApiResponse};
    // A proxy's own 403 page: the network, not a missing permission.
    let blocked = ApiResponse { status: 403, body: json!({"error": {"code": crate::api::NOT_FROM_MICROSOFT, "message": "The answer came from this network, not from Microsoft (a web page without Microsoft's request id): a proxy, firewall or TLS inspection may be blocking https://management.azure.com. Try another network, or ask IT to allow it, then run it again."}}) };
    let error = classify(Method::Put, "https://management.azure.com/subscriptions/s/resourcegroups/rg", blocked).unwrap_err();
    assert!(matches!(error, ApiError::Failed(_)), "{error:?}");
    let text = crate::engine::readable_message(&error.to_string());
    assert!(text.contains("proxy, firewall or TLS inspection") && !text.contains("Set up this tenant again") && !text.contains("refused"), "{text}");

    // Intune's JSON inside the message: its words and Activity ID, no JSON, no internal URL.
    let intune = ApiResponse { status: 400, body: json!({"error": {"code": "BadRequest", "message": "{\r\n  \"_version\": 3,\r\n  \"Message\": \"An error has occurred - Operation ID (for customer support): 00000000-0000-0000-0000-000000000000 - Activity ID: 1111 - Url: https://fef.msua06.manage.microsoft.com/x - CustomApiErrorPhrase: \"\r\n}"}}) };
    let error = classify(Method::Post, "https://graph.microsoft.com/beta/deviceManagement/configurationPolicies", intune).unwrap_err().to_string();
    assert!(error.contains("Activity ID: 1111") && !error.contains("fef.msua06") && !error.contains("_version"), "{error}");
}

#[test]
fn todays_api_errors_read_as_a_sentence_with_the_next_action() {
    use crate::engine::{readable_message, summarize_error};
    let refused = "Permission required: DELETE /v1.0/devices/abc returned 403 (Authorization_RequestDenied): Insufficient privileges to complete the operation.";
    let text = readable_message(refused);
    assert!(text.starts_with("Microsoft refused this (403): Insufficient privileges to complete the operation."), "{text}");
    assert!(text.contains("Set up this tenant again"), "{text}");
    assert!(!text.contains("/v1.0/") && !text.contains("DELETE"), "{text}");

    let missing = "Could not read the lab group: Not found: GET /v1.0/groups/x returned 404 (Request_ResourceNotFound): Resource 'x' does not exist. Check the id.";
    assert_eq!(summarize_error(missing), "Could not read the lab group Microsoft answered 404: Resource 'x' does not exist.");

    let throttled = "GET /v1.0/users returned 429 (TooManyRequests): Too many requests. Microsoft is throttling requests to this tenant: wait a few minutes, then choose Continue hydrating.";
    assert_eq!(summarize_error(throttled), "Microsoft is throttling requests to this tenant (429): wait a few minutes, then choose Continue hydrating.");

    let expired = "Permission required: GET /v1.0/me returned 401 (InvalidAuthenticationToken): Access token has expired or is not yet valid.";
    assert!(summarize_error(expired).starts_with("Microsoft refused the sign-in (401): Access token has expired or is not yet valid. Choose Sign in again on Connect"));

    let arm = "PUT /subscriptions/s/resourcegroups/rg/providers/Microsoft.Resources/deployments/vm returned 400 (InvalidTemplateDeployment): The template deployment failed. Details: SkuNotAvailable: Standard_D4s_v5 is not available in eastus2";
    assert_eq!(summarize_error(arm), "Microsoft answered 400: The template deployment failed. Details: SkuNotAvailable: Standard_D4s_v5 is not available in eastus2.");

    // A 403 that is not a missing permission keeps Microsoft's reason and Details.
    let policy = "PUT /subscriptions/s/resourcegroups/rg returned 403 (RequestDisallowedByPolicy): Resource 'rg' was disallowed by policy. Details: Policy 'Allowed locations' denies eastus2";
    let text = summarize_error(policy);
    assert!(text.starts_with("Microsoft refused this (403, RequestDisallowedByPolicy): Resource 'rg' was disallowed by policy."), "{text}");
    assert!(text.contains("Allowed locations") && !text.contains("Set up this tenant again"), "{text}");
    let bare = "PUT /subscriptions/s/resourcegroups/rg returned 403 (RequestDisallowedByPolicy)";
    assert_eq!(summarize_error(bare), "Microsoft refused this (403, RequestDisallowedByPolicy).");
    // The app's own words, with their next step, stay whole.
    let own = "Microsoft could not be reached (timed out) at https://graph.microsoft.com. Check the network connection (Wi-Fi, VPN or proxy), then run it again.";
    assert_eq!(summarize_error(own), own);
    // The license message reads in order, without stray brackets.
    let license = format!("No free license left for a@contoso.com (0 persona(s) licensed so far). {} Free up licenses, then choose Continue hydrating.", summarize_error("POST /v1.0/users/u/assignLicense returned 400 (Request_BadRequest): License assignment failed because service plans are not available. Details: x"));
    assert_eq!(readable_message(&license), license);
    assert!(!license.contains("(POST") && !license.contains(".."), "{license}");

    // Plain messages are left as they are.
    assert_eq!(readable_message("Intune returned 0 devices so far."), "Intune returned 0 devices so far.");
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
fn a_stored_vm_join_failure_reads_as_a_next_step() {
    let raw = "VM deployment failed: ... 'AAD Join failed ... The hostname is already used by another device in this tenant, please change the VM name to redeploy the extension.'";
    assert!(crate::engine::readable_message(raw).contains("Choose Continue hydrating"));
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

    let report = dehydrate(&ctx, &api, &journal, &[], |_| {}).await.unwrap();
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
    api.expect(Method::Get, "users/u1?$select=userPrincipalName,assignedLicenses", 200, json!({"userPrincipalName": "lab-user1@contoso.onmicrosoft.com", "assignedLicenses": [{"skuId": "SKU"}]}))
        .expect(Method::Post, "users/u1/assignLicense", 200, json!({}));
    let report = remove_billable(&ctx, &api, &journal, &["u1".to_string()], |_| {}).await.unwrap();
    assert_eq!(api.calls_matching(Method::Post, "assignLicense").len(), 1);
    assert!(report.removed.iter().any(|r| r == "License of lab-user1@contoso.onmicrosoft.com"), "{report:?}");
    // Asked again: the persona no longer holds it, so nothing is posted.
    let api = FakeApi::new();
    api.expect(Method::Get, "users/u1?$select=userPrincipalName,assignedLicenses", 200, json!({"userPrincipalName": "lab-user1@contoso.onmicrosoft.com", "assignedLicenses": []}));
    remove_billable(&ctx, &api, &journal, &["u1".to_string()], |_| {}).await.unwrap();
    assert!(api.calls_matching(Method::Post, "assignLicense").is_empty());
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
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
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
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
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
    api.expect(Method::Get, "roleAssignmentSchedules", 200, json!({"value": [{"id": "s1", "createdUsing": "req1"}]}))
        .expect(Method::Get, "roleAssignmentScheduleRequests/req1", 200, json!({"id": "req1", "justification": "E7 lab abc123 operator"}))
        .expect(Method::Post, "roleAssignmentScheduleRequests", 400, json!({"error": {"code": "RoleAssignmentRequestPolicyValidationFailed"}}));
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert!(report.removed.is_empty());
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1);
}

#[test]
fn a_change_recorded_after_the_offer_is_unasked_even_with_the_same_label() {
    let journal = Journal::in_memory().unwrap();
    let owner = |principal: &str| Change::RoleAssigned { label: "Security Administrator for you (operator)".into(), principal_id: principal.into(), role_definition_id: "r1".into() };
    journal.record("abc123", "operator-roles", &owner("me1")).unwrap();
    let offered = super::tenant_wide_entries(&journal, "abc123").unwrap();
    assert!(super::unasked(&journal, "abc123", &offered).unwrap().is_empty());
    journal.record("abc123", "operator-roles", &owner("other-admin")).unwrap();
    assert_eq!(super::unasked(&journal, "abc123", &offered).unwrap(), vec!["Security Administrator for you (operator)"]);
}

#[tokio::test]
async fn a_role_someone_else_gave_after_the_labs_ended_is_left_as_is() {
    let change = Change::RoleAssigned { label: "Security Administrator for you (operator)".into(), principal_id: "u1".into(), role_definition_id: "r1".into() };
    // The lab's assignment ended; a colleague gave the role since.
    let api = FakeApi::new();
    api.expect(Method::Get, "roleAssignmentSchedules?$filter=principalId%20eq%20'u1'%20and%20roleDefinitionId%20eq%20'r1'", 200, json!({"value": [{"id": "s2", "createdUsing": "req-it"}]}))
        .expect(Method::Get, "roleAssignmentScheduleRequests/req-it", 200, json!({"id": "req-it", "justification": "Given by IT"}));
    match super::undo(&api, Some("abc123"), &change, false).await {
        Ok(super::UndoOutcome::Drifted(reason)) => assert!(reason.starts_with("Left as is"), "{reason}"),
        other => panic!("expected Left as is, got {:?}", other.map(|_| ())),
    }
    assert!(api.calls_matching(Method::Post, "roleAssignmentScheduleRequests").is_empty(), "nothing removed");
    // When Microsoft no longer says who gave it, the lab's record wins: removed.
    let api = FakeApi::new();
    api.expect(Method::Get, "roleAssignmentSchedules", 200, json!({"value": [{"id": "s3", "createdUsing": "req-old"}]}))
        .expect(Method::Get, "roleAssignmentScheduleRequests/req-old", 404, json!({"error": {"code": "NotFound"}}))
        .expect(Method::Post, "roleAssignmentScheduleRequests", 201, json!({"id": "rm1"}));
    assert!(matches!(super::undo(&api, Some("abc123"), &change, false).await, Ok(super::UndoOutcome::Removed)));
    // A role no longer held is simply gone.
    let api = FakeApi::new();
    api.expect(Method::Get, "roleAssignmentSchedules", 200, json!({"value": []}))
        .expect(Method::Post, "roleAssignmentScheduleRequests", 400, json!({"error": {"code": "RoleAssignmentDoesNotExist"}}));
    assert!(matches!(super::undo(&api, Some("abc123"), &change, false).await, Ok(super::UndoOutcome::Removed)));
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
    assert!(!confirm_guided(&lab(), &api, &journal, &NeverVisible, false).await.unwrap());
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

#[test]
fn engine_strings_name_real_buttons() {
    for src in [include_str!("mod.rs"), include_str!("steps.rs"), include_str!("secops.rs"), include_str!("gsa.rs"), include_str!("foundry.rs"), include_str!("ai_agents.rs"), include_str!("guides.rs"), include_str!("../lib.rs"), include_str!("../cli.rs")] {
        assert!(!src.contains("choose Verify"), "the button is Check now");
        assert!(!src.contains("verify again"), "the button is Check now");
        assert!(!src.contains("I've done it, verify"), "the button is I've done it");
        assert!(!src.contains("Workloads settings"), "the portal label is Workload settings");
    }
}

#[tokio::test]
async fn gsa_client_is_skipped_not_fatal_on_a_multi_session_desktop() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", "gsa-profiles", StepState::Done, "").unwrap();
    journal.set_step("abc123", "intune-enrollment", StepState::Done, "").unwrap();
    let steps: Vec<Box<dyn Step>> = vec![Box::new(super::gsa::GsaClient)];
    let mut with_vm = lab();
    with_vm.options.include_vm = true;
    let planned = plan(&with_vm, &api, &journal, &steps).await.unwrap();
    assert!(matches!(&planned[0].inspection, Inspection::Done { evidence } if evidence.starts_with("Not chosen") && evidence.contains("multi-session")), "{:?}", planned[0].inspection);
    // A full run passes over it and reaches the steps after it.
    let steps: Vec<Box<dyn Step>> = vec![Box::new(super::gsa::GsaClient), Box::new(super::ai_agents::DefenderAiProtection)];
    journal.set_output("abc123", "groupId", "g1").unwrap();
    api.expect(Method::Get, "configurationPolicies", 200, json!({"value": [{"id": "p1", "name": "E7 Lab abc123 AI agent protection", "assignments": [{"target": {"groupId": "g1"}}]}]}));
    journal.set_step("abc123", "lab-group", StepState::Done, "").unwrap();
    journal.set_step("abc123", "defender-intune", StepState::Done, "").unwrap();
    let _ = hydrate(&with_vm, &api, &journal, &steps, &[], |_| {}).await;
    assert_eq!(journal.step_state("abc123", "gsa-client").unwrap(), StepState::Done);
    assert_eq!(journal.step_state("abc123", "defender-ai-protection").unwrap(), StepState::Done, "the run went past gsa-client");
    assert!(!api.calls_matching(Method::Get, "configurationPolicies").is_empty(), "defender-ai-protection was inspected");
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
    dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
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
    dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    let body = api.calls_matching(Method::Patch, "policies/tap")[0].clone().unwrap().to_string();
    assert!(body.contains("disabled") && body.contains("all_users"), "{body}");
}

#[tokio::test]
async fn owner_on_one_resource_group_is_not_owner_of_the_subscription() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let owner = "/providers/x/roleDefinitions/8e3af657-a8ff-443c-a75c-2fe8c4bcb635";
    api.expect(Method::Get, "roleAssignments", 200, json!({"value": [{"properties": {"scope": "/subscriptions/22222222-2222-2222-2222-222222222222/resourceGroups/rg-other", "roleDefinitionId": owner}}]}))
        .expect(Method::Get, "roleAssignments", 200, json!({"value": [{"properties": {"scope": "/providers/Microsoft.Management/managementGroups/root", "roleDefinitionId": owner}}]}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "operator-roles" };
    assert!(!steps::OperatorRoles::owns_subscription(&ctx, "me1").await.unwrap());
    assert!(steps::OperatorRoles::owns_subscription(&ctx, "me1").await.unwrap(), "a management group above counts");
}

fn tap_entry(journal: &Journal) {
    journal.record("abc123", "tap-policy", &Change::Patched {
        label: "Temporary Access Pass policy".into(), url: "https://graph.microsoft.com/v1.0/policies/tap".into(), restore_method: "PATCH".into(),
        prior: json!({"state": "disabled", "includeTargets": [{"id": "all_users"}]}),
        applied: json!({"state": "enabled", "includeTargets": [{"id": "g1"}]}),
        compare_keys: vec!["state".into()],
    }).unwrap();
}

#[tokio::test]
async fn tap_undo_keeps_a_policy_an_admin_later_enabled_for_all_users() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    tap_entry(&journal);
    api.expect(Method::Get, "policies/tap", 200, json!({"state": "enabled", "includeTargets": [{"id": "g1"}, {"id": "all_users"}]}))
        .expect(Method::Patch, "policies/tap", 204, json!(null));
    dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    let body = api.calls_matching(Method::Patch, "policies/tap")[0].clone().unwrap().to_string();
    assert!(body.contains("all_users") && !body.contains("\"g1\"") && !body.contains("disabled"), "the admin's all-users policy stays on: {body}");
}

#[tokio::test]
async fn tap_handed_to_another_lab_loses_this_labs_group() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    tap_entry(&journal);
    journal.set_output("abc123", "groupId", "g1").unwrap();
    journal.set_step("xyz789", "tap-policy", StepState::Done, "").unwrap();
    api.expect(Method::Get, "policies/tap", 200, json!({"state": "enabled", "includeTargets": [{"id": "g1"}, {"id": "g2"}]}))
        .expect(Method::Patch, "policies/tap", 204, json!(null));
    let mut ctx = lab();
    ctx.other_labs = vec!["xyz789".into()];
    dehydrate(&ctx, &api, &journal, &[], |_| {}).await.unwrap();
    let body = api.calls_matching(Method::Patch, "policies/tap")[0].clone().unwrap().to_string();
    assert!(body.contains("g2") && !body.contains("\"g1\""), "{body}");
    assert_eq!(journal.open_entries("xyz789").unwrap().len(), 1);
}

#[tokio::test]
async fn a_labs_portal_made_edr_policy_is_never_handed_to_another_lab() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.record("abc123", "mde-onboarding", &Change::Manual { label: "EDR policy".into(), undo_hint: "Delete it".into(), portal_url: "https://intune.microsoft.com".into() }).unwrap();
    journal.set_step("xyz789", "mde-onboarding", StepState::Done, "").unwrap();
    api.expect(Method::Get, "configurationPolicies", 200, json!({"value": [{"id": "p1", "name": "E7 Lab abc123 EDR onboarding"}]}))
        .expect(Method::Delete, "configurationPolicies/p1", 204, json!(null));
    let mut ctx = lab();
    ctx.other_labs = vec!["xyz789".into()];
    let report = dehydrate(&ctx, &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(report.removed.len(), 1, "{report:?}");
    assert!(journal.open_entries("xyz789").unwrap().is_empty());
}

#[tokio::test]
async fn the_operators_subscription_owner_stays_while_another_lab_uses_it() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let url = "https://management.azure.com/subscriptions/22222222-2222-2222-2222-222222222222/providers/Microsoft.Authorization/roleAssignments/ra1?api-version=2022-04-01";
    journal.record("abc123", "operator-roles", &Change::Created { label: "Owner on the lab subscription for you (operator)".into(), delete_url: url.into(), purge_url: None }).unwrap();
    journal.set_step("xyz789", "operator-roles", StepState::Done, "").unwrap();
    let mut ctx = lab();
    ctx.other_labs = vec!["xyz789".into()];
    dehydrate(&ctx, &api, &journal, &[], |_| {}).await.unwrap();
    assert!(api.calls_matching(Method::Delete, "roleAssignments").is_empty());
}

#[tokio::test]
async fn mdm_scope_undo_reads_groups_by_expand_and_keeps_an_admin_group() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let url = "https://graph.microsoft.com/beta/policies/mobileDeviceManagementPolicies/0000000a-0000-0000-c000-000000000000";
    journal.record("abc123", "mdm-scope", &Change::Patched {
        label: "Intune automatic enrollment scope".into(), url: url.into(), restore_method: "PATCH".into(),
        prior: json!({"appliesTo": "none"}), applied: json!({"appliesTo": "selected", "labGroupId": "g1"}), compare_keys: vec!["appliesTo".into()],
    }).unwrap();
    // The lab group is already gone; one admin group remains: leave it on.
    api.expect(Method::Get, "mobileDeviceManagementPolicies", 200, json!({"appliesTo": "selected"}))
        .expect(Method::Get, "$expand=includedGroups", 200, json!({"appliesTo": "selected", "includedGroups": [{"id": "admins"}]}));
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert!(api.calls_matching(Method::Patch, "mobileDeviceManagementPolicies").is_empty());
    assert!(report.residuals[0].reason.starts_with("Left as is"));
}

#[tokio::test]
async fn a_foundry_agent_whose_account_is_gone_counts_as_removed() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let url = "https://aif-e7lab-abc123.services.ai.azure.com/api/projects/lab-abc123/agents/e7lab-abc123-helpdesk?api-version=v1";
    journal.record("abc123", "foundry-agent", &Change::Created { label: "Foundry agent e7lab-abc123-helpdesk".into(), delete_url: url.into(), purge_url: None }).unwrap();
    api.expect(Method::Delete, "agents/e7lab-abc123-helpdesk", 403, json!({"error": {"code": "Forbidden"}}))
        .expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": []}));
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(report.removed.len(), 1, "{report:?}");
    assert!(journal.open_entries("abc123").unwrap().is_empty());
}

#[tokio::test]
async fn a_foundry_agent_refused_while_its_account_exists_stays_on_the_list() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let url = "https://aif-e7lab-abc123.services.ai.azure.com/api/projects/lab-abc123/agents/e7lab-abc123-helpdesk?api-version=v1";
    journal.record("abc123", "foundry-agent", &Change::Created { label: "Foundry agent e7lab-abc123-helpdesk".into(), delete_url: url.into(), purge_url: None }).unwrap();
    api.expect(Method::Delete, "agents/e7lab-abc123-helpdesk", 403, json!({"error": {"code": "Forbidden"}}))
        .expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": [{"id": "/subscriptions/s/resourceGroups/rg/providers/Microsoft.CognitiveServices/accounts/aif-e7lab-abc123"}]}));
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert!(report.removed.is_empty(), "{report:?}");
    assert_eq!(report.residuals.len(), 1);
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1);
}

#[tokio::test]
async fn saving_cost_removes_foundry_and_rechecks_perception() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let rg = lab().rg_url();
    let account = format!("{rg}/providers/Microsoft.CognitiveServices/accounts/aif-e7lab-abc123?api-version=2025-06-01");
    let deleted = "https://management.azure.com/subscriptions/22222222-2222-2222-2222-222222222222/providers/Microsoft.CognitiveServices/locations/eastus2/resourceGroups/rg-e7lab-abc123/deletedAccounts/aif-e7lab-abc123?api-version=2025-06-01";
    journal.record("abc123", "foundry-account", &Change::Created { label: "Foundry resource aif-e7lab-abc123".into(), delete_url: account.clone(), purge_url: Some(deleted.into()) }).unwrap();
    journal.record("abc123", "defender-portal", &Change::Manual { label: "Workspace in the Defender portal".into(), undo_hint: "Disconnect workspace first".into(), portal_url: "https://security.microsoft.com".into() }).unwrap();
    journal.set_step("abc123", "foundry-account", StepState::Done, "").unwrap();
    journal.set_step("abc123", "perception", StepState::Done, "").unwrap();
    journal.set_output("abc123", "attested:perception", "2026-12-01").unwrap();
    let preview = billable_preview(&journal, "abc123", &steps::catalog(), 0).unwrap();
    assert!(preview.items.iter().any(|i| i.step_id == "foundry-account"));
    api.expect(Method::Delete, "accounts/aif-e7lab-abc123", 202, json!(null))
        .expect(Method::Get, "accounts/aif-e7lab-abc123", 404, json!(null))
        .expect(Method::Delete, "deletedAccounts/aif-e7lab-abc123", 404, json!(null))
        .expect(Method::Delete, "deletedAccounts/aif-e7lab-abc123", 202, json!(null));
    let report = remove_billable(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert!(report.residuals.iter().any(|r| r.reason.contains("Disconnect")), "the portal reminder is shown: {report:?}");
    assert!(report.removed.iter().any(|r| r.contains("Foundry resource")), "{report:?}");
    assert_eq!(journal.step_state("abc123", "foundry-account").unwrap(), StepState::Pending);
    assert_eq!(journal.step_state("abc123", "perception").unwrap(), StepState::Pending);
    assert!(journal.output("abc123", "attested:perception").unwrap().is_none());
}

#[tokio::test]
async fn saving_cost_removes_the_weather_server_and_its_gateway_so_hydrate_rebuilds_them() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let rg = lab().rg_url();
    let created = |label: &str, url: String| Change::Created { label: label.into(), delete_url: url, purge_url: None };
    let server = format!("{rg}/providers/Microsoft.App/containerApps/{}?api-version=2024-03-01", mcp::app_name("abc123"));
    let gateway = format!("{rg}/providers/Microsoft.ApiManagement/aigateways/{}?api-version=2026-11-01", mcp::gateway_name("abc123"));
    journal.record("abc123", "mcp-server", &created("Weather MCP server", server)).unwrap();
    journal.record("abc123", "mcp-gateway", &created("Azure AI Gateway", gateway)).unwrap();
    journal.record("abc123", "mcp-agent365", &Change::Manual { label: "Agent 365 gateway connection".into(), undo_hint: "Turn it off".into(), portal_url: "https://admin.microsoft.com".into() }).unwrap();
    for step in ["mcp-server", "mcp-gateway", "mcp-agent365"] {
        journal.set_step("abc123", step, StepState::Done, "").unwrap();
    }
    let preview = billable_preview(&journal, "abc123", &steps::catalog(), 0).unwrap();
    assert!(preview.items.iter().any(|i| i.label == "Azure AI Gateway"), "Save cost names the gateway: {preview:?}");
    remove_billable(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert!(!api.calls_matching(Method::Delete, "aigateways/").is_empty(), "the gateway is deleted");
    assert!(!api.calls_matching(Method::Delete, "containerApps/").is_empty(), "the server is deleted");
    assert_eq!(journal.step_state("abc123", "mcp-gateway").unwrap(), StepState::Pending);
    assert_eq!(journal.step_state("abc123", "mcp-server").unwrap(), StepState::Pending);
    assert_eq!(journal.step_state("abc123", "mcp-agent365").unwrap(), StepState::Done, "the tenant-wide Agent 365 link stays");
}

#[tokio::test]
async fn cli_and_window_count_the_same_remaining_cost() {
    let journal = Journal::in_memory().unwrap();
    let api = FakeApi::lenient();
    let mut ctx = lab();
    ctx.options.include_vm = true;
    let plan = plan(&ctx, &api, &journal, &steps::catalog()).await.unwrap();
    let cost = remaining_cost(&plan, &[]);
    assert!(cost.iter().any(|(t, usd)| *usd == 1 && t.contains("model")), "the Foundry model is priced: {cost:?}");
    assert!(remaining_cost(&plan, &["lab-group".to_string()]).is_empty());
}

#[tokio::test]
async fn a_foundry_agent_from_an_earlier_try_is_reused_not_posted_again() {
    use super::foundry::FoundryAgent;
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let agent = json!({"name": "e7lab-abc123-helpdesk", "instance_identity": {"principal_id": "sp1"}});
    api.expect(Method::Get, "agents/e7lab-abc123-helpdesk", 200, agent.clone())
        .expect(Method::Get, "agents/e7lab-abc123-helpdesk", 200, agent)
        .expect(Method::Get, "servicePrincipals/sp1", 200, json!({"id": "sp1", "displayName": "helpdesk identity"}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "foundry-agent" };
    let message = FoundryAgent.apply(&ctx).await.unwrap();
    assert!(api.calls_matching(Method::Post, "agents").is_empty(), "no second POST");
    assert!(message.contains("helpdesk identity"));
    assert_eq!(journal.output("abc123", "agentIdentityId").unwrap().as_deref(), Some("sp1"));
}

#[tokio::test]
async fn creating_the_foundry_agent_waits_while_the_role_can_read_but_not_yet_write() {
    use super::foundry::FoundryAgent;
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let agent = json!({"name": "e7lab-abc123-helpdesk", "instance_identity": {"principal_id": "sp1"}});
    api.expect(Method::Get, "agents/e7lab-abc123-helpdesk", 404, json!({"error": {"code": "NotFound"}}))
        // Reading already works; creating is still refused for a while.
        .expect(Method::Post, "agents?", 403, json!({"error": {"code": "UserError", "message": "does not have permissions for Microsoft.CognitiveServices/accounts/AIServices/agents/write actions"}}))
        .expect(Method::Post, "agents?", 201, json!({"name": "e7lab-abc123-helpdesk"}))
        .expect(Method::Get, "agents/e7lab-abc123-helpdesk", 200, agent)
        .expect(Method::Get, "servicePrincipals/sp1", 200, json!({"id": "sp1", "displayName": "helpdesk identity"}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "foundry-agent" };
    let message = FoundryAgent.apply(&ctx).await.unwrap();
    assert_eq!(api.calls_matching(Method::Post, "agents?").len(), 2, "the refused create is sent again");
    assert!(message.contains("helpdesk identity"), "{message}");
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1, "the agent is recorded once");
}

#[tokio::test]
async fn a_foundry_403_waits_for_the_role_and_only_401_asks_for_consent() {
    use super::foundry::FoundryAgent;
    let journal = Journal::in_memory().unwrap();
    let api = FakeApi::new();
    let built = json!({"properties": {"provisioningState": "Succeeded"}});
    api.expect(Method::Get, "projects/lab-abc123?api-version=2025", 200, built.clone())
        .expect(Method::Get, "agents/", 403, json!({"error": {"code": "PermissionDenied"}}))
        .expect(Method::Get, "projects/lab-abc123?api-version=2025", 200, built)
        .expect(Method::Get, "agents/", 401, json!({"error": {"code": "Unauthorized"}}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "foundry-agent" };
    assert!(matches!(FoundryAgent.inspect(&ctx).await.unwrap(), Inspection::Needed { changes } if changes[0].contains("take effect")));
    assert!(matches!(FoundryAgent.inspect(&ctx).await.unwrap(), Inspection::Blocked { reason } if reason.contains("Set up this tenant again")));
}

#[tokio::test]
async fn the_agent_step_waits_for_its_foundry_resource_and_its_new_address() {
    use super::foundry::FoundryAgent;
    let journal = Journal::in_memory().unwrap();
    let api = FakeApi::new();
    // No Foundry project yet: the resource's own address is never asked.
    api.expect(Method::Get, "projects/lab-abc123?api-version=2025", 404, json!(null))
        .expect(Method::Get, "projects/lab-abc123?api-version=2025", 200, json!({"properties": {"provisioningState": "Succeeded"}}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "foundry-agent" };
    assert!(matches!(FoundryAgent.inspect(&ctx).await.unwrap(), Inspection::Needed { changes } if changes[0].contains("once the Foundry project is ready")));
    assert!(api.calls_matching(Method::Get, "services.ai.azure.com").is_empty());
    // Built, but its new name has not reached DNS: a wait, not a lost network.
    struct NoDns<'a>(&'a FakeApi);
    #[async_trait::async_trait]
    impl crate::api::Api for NoDns<'_> {
        async fn send(&self, method: Method, url: &str, body: Option<serde_json::Value>) -> Result<crate::api::ApiResponse, crate::api::ApiError> {
            if url.contains("services.ai.azure.com") {
                return Err(crate::api::ApiError::Failed(format!("Microsoft could not be reached (could not connect) at {}.", "https://aif-e7lab-abc123.services.ai.azure.com")));
            }
            self.0.send(method, url, body).await
        }
    }
    let no_dns = NoDns(&api);
    let ctx = StepCtx { lab: &lab(), api: &no_dns, journal: &journal, step_id: "foundry-agent" };
    let Inspection::Needed { changes } = FoundryAgent.inspect(&ctx).await.unwrap() else { panic!("a wait") };
    assert!(changes[0].contains("does not answer yet") && !changes[0].contains("Microsoft could not be reached"), "{changes:?}");
}

#[tokio::test]
async fn a_soft_deleted_foundry_resource_is_purged_before_it_is_created_again() {
    use super::foundry::FoundryAccount;
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, "providers/Microsoft.CognitiveServices?", 200, json!({"registrationState": "NotRegistered"}))
        .expect(Method::Post, "providers/Microsoft.CognitiveServices/register", 200, json!({}))
        .expect(Method::Get, "providers/Microsoft.CognitiveServices?", 200, json!({"registrationState": "Registered"}))
        .expect(Method::Get, "accounts/aif-e7lab-abc123", 404, json!(null))
        .expect(Method::Get, "deletedAccounts/aif-e7lab-abc123", 200, json!({"id": "x"}))
        .expect(Method::Delete, "deletedAccounts/aif-e7lab-abc123", 202, json!(null))
        .expect(Method::Get, "deletedAccounts/aif-e7lab-abc123", 404, json!(null))
        .expect(Method::Get, "accounts/aif-e7lab-abc123", 404, json!(null))
        .expect(Method::Put, "accounts/aif-e7lab-abc123", 201, json!({}))
        .expect(Method::Get, "accounts/aif-e7lab-abc123", 200, json!({"properties": {"provisioningState": "Succeeded"}}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "foundry-account" };
    FoundryAccount.apply(&ctx).await.unwrap();
    assert_eq!(api.calls_matching(Method::Delete, "deletedAccounts").len(), 1);
    assert_eq!(api.remaining(), 0);
}

#[tokio::test]
async fn a_foundry_resource_an_interrupted_run_is_still_building_is_waited_for_not_sent_again() {
    use super::foundry::FoundryAccount;
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, "providers/Microsoft.CognitiveServices?", 200, json!({"registrationState": "Registered"}))
        .expect(Method::Get, "accounts/aif-e7lab-abc123", 200, json!({"properties": {"provisioningState": "Creating"}}))
        .expect(Method::Get, "accounts/aif-e7lab-abc123", 200, json!({"properties": {"provisioningState": "Creating"}}))
        .expect(Method::Get, "accounts/aif-e7lab-abc123", 200, json!({"properties": {"provisioningState": "Succeeded"}}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "foundry-account" };
    FoundryAccount.apply(&ctx).await.unwrap();
    assert!(api.calls_matching(Method::Put, "accounts").is_empty(), "no second create while Azure builds the first");
    // On the record once, so Dehydrate removes it.
    let entries = journal.open_entries("abc123").unwrap();
    assert_eq!(entries.len(), 1);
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

#[tokio::test]
async fn a_new_user_not_yet_in_pim_is_waited_for_not_failed() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let mut lab = lab();
    lab.options.personas = vec!["lab-secadmin".into()];
    journal.set_output("abc123", "user:lab-secadmin", "u-sec").unwrap();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "directory-roles" };
    let missing = json!({"error": {"code": "RoleAssignmentDoesNotExist", "message": "The Role assignment does not exist."}});
    api.expect(Method::Get, "Security+Administrator", 200, json!({"value": [{"id": "sec", "displayName": "Security Administrator"}]}))
        .expect(Method::Get, "roleAssignmentSchedules", 200, json!({"value": []}))
        .expect(Method::Post, "roleAssignmentScheduleRequests", 404, missing.clone())
        .expect(Method::Post, "roleAssignmentScheduleRequests", 404, missing)
        .expect(Method::Post, "roleAssignmentScheduleRequests", 201, json!({}));
    let message = steps::DirectoryRoles.apply(&ctx).await.unwrap();
    assert!(message.starts_with("Granted 1 role assignment"), "{message}");
    let entries = journal.open_entries("abc123").unwrap();
    assert_eq!(entries.len(), 1);
    assert!(matches!(&entries[0].change, Change::RoleAssigned { principal_id, .. } if principal_id == "u-sec"));
    assert_eq!(api.calls_matching(Method::Post, "roleAssignmentScheduleRequests").len(), 3);
}

#[tokio::test]
async fn a_refused_delete_of_an_object_already_gone_is_not_a_leftover() {
    let api = FakeApi::new();
    let change = Change::Created { label: "Entra device e7lab-abc123".into(), delete_url: "https://graph.microsoft.com/v1.0/devices/d1".into(), purge_url: None };
    api.expect(Method::Delete, "/devices/d1", 403, json!({"error": {"code": "Authorization_RequestDenied"}}));
    api.expect(Method::Get, "/devices/d1", 404, json!({}));
    assert!(matches!(super::undo(&api, None, &change, false).await, Ok(super::UndoOutcome::Removed)));
    // Still there: the refusal is reported.
    api.expect(Method::Delete, "/devices/d1", 403, json!({"error": {"code": "Authorization_RequestDenied"}}));
    api.expect(Method::Get, "/devices/d1", 200, json!({"id": "d1"}));
    assert!(super::undo(&api, None, &change, false).await.is_err());
}

#[test]
fn new_labs_get_the_single_session_desktop() {
    let options = crate::initial_options();
    assert!(options.single_session);
    assert_eq!(options.image_sku(), "win11-24h2-ent");
    assert_eq!(options.max_sessions(), 1);
}

#[tokio::test]
async fn gsa_client_installs_on_a_single_session_desktop() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", "gsa-profiles", StepState::Done, "").unwrap();
    journal.set_step("abc123", "intune-enrollment", StepState::Done, "").unwrap();
    api.expect(Method::Get, "deviceManagementScripts", 200, json!({"value": []}));
    let mut single = lab();
    single.options.include_vm = true;
    single.options.single_session = true;
    let steps: Vec<Box<dyn Step>> = vec![Box::new(super::gsa::GsaClient)];
    let planned = plan(&single, &api, &journal, &steps).await.unwrap();
    assert!(matches!(&planned[0].inspection, Inspection::Needed { changes } if changes[0].contains("platform script")), "{:?}", planned[0].inspection);
}

#[tokio::test]
async fn an_assigned_gsa_script_is_done_before_the_vm_has_run_it() {
    // Intune runs it at the VM's next check-in, up to an hour later: the run must not fail on that.
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "groupId", "g1").unwrap();
    journal.set_output("abc123", "vmName", "e7lab-abc123").unwrap();
    api.expect(Method::Get, "deviceManagementScripts?", 200, json!({"value": [{"id": "s1", "displayName": "E7 Lab abc123 Global Secure Access client", "assignments": [{"target": {"groupId": "g1"}}]}]}))
        .expect(Method::Get, "deviceRunStates", 200, json!({"value": []}));
    let mut single = lab();
    single.options.include_vm = true;
    single.options.single_session = true;
    let ctx = StepCtx { lab: &single, api: &api, journal: &journal, step_id: "gsa-client" };
    let inspection = super::gsa::GsaClient.inspect(&ctx).await.unwrap();
    assert!(matches!(&inspection, Inspection::Done { evidence } if evidence.contains("next check-in") && evidence.contains("not reported yet")), "{inspection:?}");
}

#[tokio::test]
async fn a_failed_gsa_script_is_installed_with_run_command_instead_of_blocking() {
    // Intune does not run a failed script again: the app installs the client itself.
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "groupId", "g1").unwrap();
    journal.set_output("abc123", "vmName", "e7lab-abc123").unwrap();
    journal.set_output("abc123", "vmBuiltAt", "2026-12-18T10:00:00+00:00").unwrap();
    let script = json!({"value": [{"id": "s1", "displayName": "E7 Lab abc123 Global Secure Access client", "assignments": [{"target": {"groupId": "g1"}}]}]});
    let failed = json!({"value": [{"runState": "fail", "managedDevice": {"deviceName": "E7LAB-ABC123"}}]});
    let mut single = lab();
    single.options.include_vm = true;
    single.options.single_session = true;
    let ctx = StepCtx { lab: &single, api: &api, journal: &journal, step_id: "gsa-client" };
    api.expect(Method::Get, "deviceManagementScripts?", 200, script.clone()).expect(Method::Get, "s1/deviceRunStates", 200, failed.clone());
    let inspection = super::gsa::GsaClient.inspect(&ctx).await.unwrap();
    assert!(matches!(&inspection, Inspection::Needed { changes } if changes[0].contains("Run Command")), "{inspection:?}");
    api.expect(Method::Get, "deviceManagementScripts?$select=id,displayName", 200, script.clone())
        .expect(Method::Post, "s1/assign", 200, json!({}))
        .expect(Method::Get, "s1/deviceRunStates", 200, failed.clone())
        .expect(Method::Get, "virtualMachines/e7lab-abc123/instanceView", 200, json!({"statuses": [{"code": "PowerState/running"}], "vmAgent": {"statuses": [{"displayStatus": "Ready"}]}}));
    expect_run(&api, "installing", "Global Secure Access client installed");
    let message = super::gsa::GsaClient.apply(&ctx).await.unwrap();
    assert!(message.contains("Run Command") && message.contains("client installed"), "{message}");
    assert!(api.calls_matching(Method::Put, "runCommands/")[0].clone().unwrap()["properties"]["source"]["script"].as_str().unwrap().contains("GlobalSecureAccessEngineService"));
    // Intune still says failed; the app's own install counts for this VM build.
    api.expect(Method::Get, "deviceManagementScripts?", 200, script.clone()).expect(Method::Get, "s1/deviceRunStates", 200, failed.clone());
    assert!(matches!(super::gsa::GsaClient.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
    // A VM built again needs the client again.
    journal.set_output("abc123", "vmBuiltAt", "2026-12-19T10:00:00+00:00").unwrap();
    api.expect(Method::Get, "deviceManagementScripts?", 200, script).expect(Method::Get, "s1/deviceRunStates", 200, failed);
    assert!(matches!(super::gsa::GsaClient.inspect(&ctx).await.unwrap(), Inspection::Needed { .. }));
    assert_eq!(api.remaining(), 0);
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

#[test]
fn uninstalling_with_delete_app_data_removes_the_labs_folder() {
    let nsi = include_str!("../../installer/installer.nsi");
    let folder = crate::profiles::data_dir();
    let name = folder.file_name().unwrap().to_string_lossy().to_string();
    assert!(nsi.contains(&format!("RmDir /r \"$LOCALAPPDATA\\{name}\"")), "installer.nsi must remove {name}");
}

#[tokio::test]
async fn agent365_and_dspm_wait_for_you_and_are_kept_for_other_labs() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", "foundry-agent", StepState::Done, "").unwrap();
    let steps: Vec<Box<dyn Step>> = vec![Box::new(governance::Agent365), Box::new(governance::PurviewDspm)];
    for id in ["agent365", "purview-dspm"] {
        hydrate(&lab(), &api, &journal, &steps, &[id.to_string()], |_| {}).await.unwrap();
        assert_eq!(journal.step_state("abc123", id).unwrap(), StepState::WaitingForUser, "{id}");
        assert!(!guides::for_step(id).is_empty(), "{id} has a guide");
    }
    assert!(api.calls.lock().unwrap().iter().all(|(m, _, _)| *m == Method::Get), "no writes and no billing");
    let catalog = steps::catalog();
    let ids: Vec<&str> = catalog.iter().map(|s| s.info().id).collect();
    let at = |id: &str| ids.iter().position(|x| *x == id).unwrap();
    assert!(at("foundry-agent") < at("agent365") && at("agent365") < at("local-agents"));
    assert!(catalog.iter().filter(|s| ["agent365", "purview-dspm"].contains(&s.info().id)).all(|s| s.info().est_monthly_usd == 0));
}

#[tokio::test]
async fn agent365_is_verified_when_the_catalog_lists_the_lab_agent() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, "copilot/admin/catalog/packages", 200, json!({"value": [{"displayName": "e7lab-abc123-helpdesk"}]}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "agent365" };
    assert!(matches!(governance::Agent365.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
    // Not listed yet: your confirmation is still asked for.
    api.expect(Method::Get, "copilot/admin/catalog/packages", 200, json!({"value": []}));
    assert!(matches!(governance::Agent365.inspect(&ctx).await.unwrap(), Inspection::Needed { .. }));
    // Refused (permission not consented yet): fall back to your confirmation.
    api.expect(Method::Get, "copilot/admin/catalog/packages", 403, json!({}));
    journal.set_output("abc123", "attested:agent365", "2026-12-13").unwrap();
    assert!(matches!(governance::Agent365.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
    // A preview catalog that answers with an error leaves your confirmation in charge.
    api.expect(Method::Get, "copilot/admin/catalog/packages", 400, json!({"error": {"code": "BadRequest", "message": "Resource not found for the segment 'catalog'."}}));
    assert!(matches!(governance::Agent365.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
    api.expect(Method::Get, "copilot/admin/catalog/packages", 500, json!({}));
    journal.delete_output("abc123", "attested:agent365").unwrap();
    assert!(matches!(governance::Agent365.inspect(&ctx).await.unwrap(), Inspection::Needed { .. }));
}

#[tokio::test]
async fn dspm_says_what_is_still_missing_and_reads_only() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "purview-dspm" };
    api.expect(Method::Get, "ps://purview/read?org=", 200, json!({"audit": false, "policies": [{"name": "DSPM for AI: Detect sensitive info added to AI sites", "enabled": true}]}));
    match governance::PurviewDspm.inspect(&ctx).await.unwrap() {
        Inspection::Needed { changes } => {
            assert_eq!(changes.len(), 2, "{changes:?}");
            assert!(changes[0].contains("auditing") && changes[1].contains("Capture interactions"));
        }
        other => panic!("{other:?}"),
    }
    let all_on = json!({"audit": true, "policies": governance::DSPM_POLICIES.iter().map(|n| json!({"name": n, "enabled": true})).collect::<Vec<_>>()});
    api.expect(Method::Get, "ps://purview/read", 200, all_on);
    assert!(matches!(governance::PurviewDspm.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
    // Security & Compliance refused the token: the read cannot tell, so you confirm.
    api.expect(Method::Get, "ps://purview/read", 200, json!({"audit": true, "complianceError": "UnAuthorized"}));
    assert!(matches!(governance::PurviewDspm.inspect(&ctx).await.unwrap(), Inspection::Needed { .. }));
    assert!(governance::dspm_missing(&json!({"moduleMissing": true})).is_none());
    // DLP policies were read but the collection policies were not: unknown, not missing.
    assert!(governance::dspm_missing(&json!({"audit": true, "policies": [{"name": "Seoul Tourist DLP", "enabled": true}], "featureError": "FeatureScenario is required"})).is_none());
    assert!(crate::purview::SCRIPT.contains("Get-FeatureConfiguration -FeatureScenario KnowYourData"));
    assert!(api.calls.lock().unwrap().iter().all(|(m, _, _)| *m == Method::Get));
    // When a policy is missing, the policies for AI that Purview does list are named (a renamed one shows up).
    let renamed = json!({"audit": true, "policies": [{"name": "Seoul Tourist DLP", "enabled": true}, {"name": "DSPM for AI - Capture interactions for Copilot experiences (new)", "enabled": true}, {"name": "DSPM for AI: Detect sensitive info added to AI sites", "enabled": false}]});
    assert_eq!(
        governance::ai_policies_seen(&renamed),
        "Policies for AI that Purview lists: \"DSPM for AI - Capture interactions for Copilot experiences (new)\", \"DSPM for AI: Detect sensitive info added to AI sites\" (off)."
    );
    assert_eq!(governance::ai_policies_seen(&json!({"policies": []})), "Purview lists no policy for AI yet.");
}

#[tokio::test]
async fn the_sweep_lists_only_unrecorded_lab_objects_and_never_others_accounts() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    // The lab's record knows group g1, so it is not a leftover.
    journal
        .record("abc123", "lab-group", &Change::Created { label: "Group".into(), delete_url: "https://graph.microsoft.com/v1.0/groups/g1".into(), purge_url: None })
        .unwrap();
    api.expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": [
            {"id": "/subscriptions/s/resourceGroups/rg-e7lab-abc123", "name": "rg-e7lab-abc123", "type": "microsoft.resources/subscriptions/resourcegroups", "resourceGroup": "rg-e7lab-abc123"},
            {"id": "/subscriptions/s/resourceGroups/rg-e7lab-abc123/providers/Microsoft.Compute/virtualMachines/vm", "name": "vm", "type": "microsoft.compute/virtualmachines", "resourceGroup": "rg-e7lab-abc123"}
        ]}))
        .expect(Method::Get, "deletedAccounts", 200, json!({"value": [{"id": "/subscriptions/s/providers/Microsoft.CognitiveServices/locations/eastus2/resourceGroups/rg/deletedAccounts/aif-e7lab-abc123", "name": "aif-e7lab-abc123"}]}))
        .expect(Method::Get, "groups?$filter", 200, json!({"value": [{"id": "g1", "displayName": "LAB-E7-abc123"}]}))
        // Someone else's lab-user1 (no marker) is never touched.
        .expect(Method::Get, "users/lab-user1@", 200, json!({"id": "u-other", "employeeType": ""}))
        .expect(Method::Get, "users/lab-user2@", 200, json!({"id": "u2", "employeeType": "E7 Lab abc123", "assignedLicenses": [{"skuId": "x"}]}))
        .expect(Method::Get, "deviceManagementScripts", 200, json!({"value": [{"id": "sc1", "displayName": "E7 Lab abc123 Global Secure Access client"}, {"id": "sc2", "displayName": "Company script"}]}));
    let found = super::sweep::find(&lab(), &api, &journal).await.unwrap().leftovers;
    let names: Vec<&str> = found.iter().map(|l| l.name.as_str()).collect();
    assert!(names.contains(&"rg-e7lab-abc123"));
    assert!(!names.contains(&"vm"), "inside the group, removed with it");
    assert!(names.contains(&"aif-e7lab-abc123"));
    assert!(!names.contains(&"LAB-E7-abc123"), "recorded, so Dehydrate handles it");
    assert!(names.contains(&"lab-user2@contoso.onmicrosoft.com"));
    assert!(!names.contains(&"lab-user1@contoso.onmicrosoft.com"), "not marked as the lab's");
    assert!(names.contains(&"E7 Lab abc123 Global Secure Access client"));
    assert!(!names.contains(&"Company script"));
    assert!(found.iter().any(|l| l.billable && l.name.starts_with("lab-user2")), "a licensed user costs money");
    // Finding only reads.
    assert!(api.calls.lock().unwrap().iter().all(|(m, u, _)| *m == Method::Get || u.contains("ResourceGraph")));
}

/// A test step: fixed id and dependencies, a fixed inspection, and an
/// optional verify error.
struct Probe {
    id: &'static str,
    deps: &'static [&'static str],
    mode: StepMode,
    done: bool,
    verify_error: bool,
}

#[async_trait::async_trait]
impl Step for Probe {
    fn info(&self) -> StepInfo {
        StepInfo { id: self.id, mode: self.mode, depends_on: self.deps, ..secops::DefenderUrbac.info() }
    }
    async fn inspect(&self, _: &StepCtx<'_>) -> Result<Inspection, String> {
        Ok(if self.done { Inspection::Done { evidence: "built".into() } } else { Inspection::Needed { changes: vec![] } })
    }
    async fn apply(&self, _: &StepCtx<'_>) -> Result<String, String> {
        Ok("Applied.".into())
    }
    async fn verify(&self, _: &StepCtx<'_>) -> Result<bool, String> {
        if self.verify_error { Err("verify blew up".into()) } else { Ok(true) }
    }
}

#[tokio::test]
async fn a_done_dependent_of_a_waiting_step_stays_done() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", "later", StepState::Done, "built earlier").unwrap();
    let steps: Vec<Box<dyn Step>> = vec![
        Box::new(Probe { id: "first", deps: &[], mode: StepMode::Guided, done: false, verify_error: false }),
        Box::new(Probe { id: "later", deps: &["first"], mode: StepMode::Auto, done: true, verify_error: false }),
        Box::new(Probe { id: "fresh", deps: &["first"], mode: StepMode::Auto, done: false, verify_error: false }),
    ];
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    assert_eq!(journal.step_state("abc123", "first").unwrap(), StepState::WaitingForUser);
    assert_eq!(journal.step_state("abc123", "later").unwrap(), StepState::Done, "a built step is never downgraded");
    assert_eq!(journal.step_state("abc123", "fresh").unwrap(), StepState::Pending);
}

#[tokio::test]
async fn a_verify_error_marks_the_step_failed_not_left_running() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let steps: Vec<Box<dyn Step>> = vec![Box::new(Probe { id: "x", deps: &[], mode: StepMode::Auto, done: false, verify_error: true })];
    assert!(hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.is_err());
    assert_eq!(journal.step_state("abc123", "x").unwrap(), StepState::Failed);
}

#[tokio::test]
async fn i_have_done_it_is_refused_on_automatic_steps_and_steps_not_waiting() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let auto = Probe { id: "auto", deps: &[], mode: StepMode::Auto, done: false, verify_error: false };
    assert!(confirm_guided(&lab(), &api, &journal, &auto, true).await.is_err());
    let guided = Probe { id: "guided", deps: &[], mode: StepMode::Guided, done: false, verify_error: false };
    assert!(confirm_guided(&lab(), &api, &journal, &guided, true).await.is_err(), "never asked of the user yet");
    assert!(journal.output("abc123", "attested:guided").unwrap().is_none());
    assert!(api.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_kept_tenant_wide_change_is_left_alone_and_lab_objects_still_go() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.record("abc123", "lab-group", &Change::Created { label: "Group LAB-E7-abc123".into(), delete_url: "https://graph.microsoft.com/v1.0/groups/g1".into(), purge_url: None }).unwrap();
    journal
        .record("abc123", "tap-policy", &Change::Patched {
            label: "TAP policy".into(), url: "https://graph.microsoft.com/beta/policies/authenticationMethodsPolicy/authenticationMethodConfigurations/TemporaryAccessPass".into(),
            restore_method: "PATCH".into(), prior: json!({"state": "disabled"}), applied: json!({"state": "enabled"}), compare_keys: vec!["state".into()],
        })
        .unwrap();
    journal.record("abc123", "perception", &Change::Manual { label: "Perception billing".into(), undo_hint: "Turn it off.".into(), portal_url: "https://x".into() }).unwrap();
    let items = tenant_wide_items(&journal, "abc123", &steps::catalog()).unwrap();
    assert_eq!(items.iter().map(|i| i.step_id.as_str()).collect::<Vec<_>>(), ["tap-policy", "perception"]);
    assert!(items.iter().all(|i| !i.affects.is_empty()));
    // Defaults: billing is undone, the rest kept; an explicit choice wins.
    assert_eq!(kept_steps(&items, None), ["tap-policy"]);
    assert_eq!(kept_steps(&items, Some(&["tap-policy".to_owned()])), ["perception"]);

    // Keep the TAP policy: no call touches it; the group is still deleted, and
    // Perception is read last (off now), after the lab's own objects are gone.
    api.expect(Method::Delete, "/groups/g1", 204, json!(null))
        .expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": []}))
        .expect(Method::Get, "agenticSecurity/playbookDefinitions", 404, json!(null));
    let report = dehydrate(&lab(), &api, &journal, &["tap-policy".to_owned()], |_| {}).await.unwrap();
    assert!(api.calls_matching(Method::Patch, "TemporaryAccessPass").is_empty());
    assert!(api.calls_matching(Method::Get, "TemporaryAccessPass").is_empty());
    assert!(report.residuals.iter().any(|r| r.label == "TAP policy" && r.reason.starts_with("Kept: you chose")));
    assert!(report.removed.iter().any(|r| r.contains("LAB-E7")));
    // Kept, not closed: it can still be undone later, and it does not stop the lab being forgotten.
    let open: Vec<String> = journal.open_entries("abc123").unwrap().into_iter().map(|e| e.step_id).collect();
    assert_eq!(open, ["tap-policy"]);
    assert!(super::only_kept_left(&journal, "abc123").unwrap());
}

#[tokio::test]
async fn perception_agents_access_is_offered_as_undo_or_leave() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let role = "https://management.azure.com/subscriptions/sub-1/providers/Microsoft.Authorization/roleAssignments/r1?api-version=2022-04-01";
    journal.record("abc123", "perception-agents", &Change::Created { label: "Reader for Perception's Recon Agent".into(), delete_url: role.into(), purge_url: None }).unwrap();
    journal
        .record("abc123", "perception-agents", &Change::Pending {
            label: "SecurityEvents.Read.All for Perception's Recon Agent".into(),
            find_url: "https://graph.microsoft.com/v1.0/servicePrincipals/sp1/appRoleAssignments".into(),
            name_field: Some("appRoleId".into()),
            name: Some("role-1".into()),
            delete_url: "https://graph.microsoft.com/v1.0/servicePrincipals/sp1/appRoleAssignments/{id}".into(),
            purge_url: None,
        })
        .unwrap();
    let items = tenant_wide_items(&journal, "abc123", &steps::catalog()).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].step_id, "perception-agents");
    assert_eq!(items[0].changes.len(), 2);
    // Leave as is: the agents keep their access, and nothing is deleted.
    let report = dehydrate(&lab(), &api, &journal, &["perception-agents".to_owned()], |_| {}).await.unwrap();
    assert!(api.calls_matching(Method::Delete, "roleAssignments").is_empty());
    assert!(api.calls_matching(Method::Delete, "appRoleAssignments").is_empty());
    assert_eq!(report.residuals.iter().filter(|r| r.reason.starts_with("Kept: you chose")).count(), 2);
}

#[tokio::test]
async fn perception_still_enabled_keeps_its_reminder_open_after_dehydrate() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.record("abc123", "perception", &Change::Manual { label: "Perception billing".into(), undo_hint: "Turn it off.".into(), portal_url: "https://x".into() }).unwrap();
    api.expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": [{"subscriptionId": "s", "resourceGroup": "rg-p"}]}));
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert!(report.residuals.iter().any(|r| r.reason.starts_with("Still costs money: Perception")), "{report:?}");
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1, "the reminder stays while it bills");
    assert!(!super::only_kept_left(&journal, "abc123").unwrap(), "the lab cannot be forgotten while Perception may bill");
}

#[tokio::test]
async fn a_kept_perception_reminder_closes_once_pay_as_you_go_is_off() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.record("abc123", "perception", &Change::Manual { label: "Perception billing".into(), undo_hint: "Turn it off.".into(), portal_url: "https://x".into() }).unwrap();
    let keep = vec!["perception".to_string()];
    // Still on: the reminder stays.
    api.expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": [{"subscriptionId": "s", "resourceGroup": "rg-p"}]}));
    let report = dehydrate(&lab(), &api, &journal, &keep, |_| {}).await.unwrap();
    assert!(report.residuals.iter().any(|r| r.reason.starts_with("Kept:")), "{report:?}");
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1);
    // Billing out of view (a subscription you cannot read) while Perception
    // still answers: the reminder stays, and says why.
    api.expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": []}))
        .expect(Method::Get, "agenticSecurity/playbookDefinitions", 200, json!({"value": [{"id": "p1"}]}));
    let report = dehydrate(&lab(), &api, &journal, &keep, |_| {}).await.unwrap();
    assert!(report.residuals.iter().any(|r| r.reason.starts_with("Could not find where Perception pay-as-you-go bills")), "{report:?}");
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1);
    // Turned off in the portal since: the next Dehydrate closes it.
    api.expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": []}))
        .expect(Method::Get, "agenticSecurity/playbookDefinitions", 200, json!({"value": []}));
    let report = dehydrate(&lab(), &api, &journal, &keep, |_| {}).await.unwrap();
    assert!(report.removed.iter().any(|r| r.starts_with("Perception pay-as-you-go is no longer billed")), "{report:?}");
    assert!(journal.open_entries("abc123").unwrap().is_empty());
}

#[tokio::test]
async fn after_dehydrate_a_group_being_deleted_is_not_still_billing_but_a_licensed_user_is() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": [
            {"id": "/subscriptions/s/resourceGroups/rg-e7lab-abc123", "name": "rg-e7lab-abc123", "type": "microsoft.resources/subscriptions/resourcegroups", "resourceGroup": "rg-e7lab-abc123", "state": "Deleting"}
        ]}))
        .expect(Method::Get, "users/lab-user2@", 200, json!({"id": "u2", "employeeType": "E7 Lab abc123", "assignedLicenses": [{"skuId": "x"}]}))
        .expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": []}));
    let left = super::sweep::still_billing(&lab(), &api, &journal).await.unwrap();
    let labels: Vec<String> = left.leftovers.iter().map(|l| format!("{} {}", l.kind, l.name)).collect();
    assert_eq!(labels, ["Entra user (holds a license) lab-user2@contoso.onmicrosoft.com"]);
    assert!(left.unchecked.is_empty(), "{:?}", left.unchecked);

    // A place that costs nothing (Intune) unread: the bill is still answered.
    api.expect(Method::Get, "deviceManagement/configurationPolicies", 429, json!({"error": {"code": "TooManyRequests"}}))
        .expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": []}))
        .expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": []}));
    let left = super::sweep::still_billing(&lab(), &api, &journal).await.unwrap();
    assert!(left.unchecked.is_empty(), "{:?}", left.unchecked);
}

#[tokio::test]
async fn the_sweep_deletes_a_resource_group_only_when_both_its_name_and_tag_are_the_labs() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": [
        {"id": "/subscriptions/s/resourceGroups/rg-prod", "name": "rg-prod", "type": "microsoft.resources/subscriptions/resourcegroups", "resourceGroup": "rg-prod", "lab": "abc123"},
        {"id": "/subscriptions/s/resourceGroups/rg-e7lab-abc123", "name": "rg-e7lab-abc123", "type": "microsoft.resources/subscriptions/resourcegroups", "resourceGroup": "rg-e7lab-abc123", "lab": ""}
    ]}));
    let found = super::sweep::find(&lab(), &api, &journal).await.unwrap().leftovers;
    assert_eq!(found.len(), 2, "both are listed: {found:?}");
    assert!(found.iter().all(|l| l.delete_url.is_none()), "neither is deleted: {found:?}");
}

#[tokio::test]
async fn the_sweep_deletes_the_labs_scenario_group_and_reads_an_unregistered_provider_as_empty() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    // Built on another computer: this one has no record of it.
    api.expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": [
        {"id": "/subscriptions/s/resourceGroups/rg-e7lab-abc123-scenario", "name": "rg-e7lab-abc123-scenario", "type": "microsoft.resources/subscriptions/resourcegroups", "resourceGroup": "rg-e7lab-abc123-scenario", "lab": "abc123"},
        {"id": "/subscriptions/s/resourceGroups/rg-e7lab-abc123-scenario/providers/Microsoft.Compute/virtualMachines/vm-e7lab-abc123-web", "name": "vm-e7lab-abc123-web", "type": "microsoft.compute/virtualmachines", "resourceGroup": "rg-e7lab-abc123-scenario", "lab": "abc123"}
    ]}))
    // A subscription that never registered Foundry's provider holds no deleted account.
    .expect(Method::Get, "deletedAccounts", 409, json!({"error": {"code": "MissingSubscriptionRegistration", "message": "The subscription is not registered to use namespace 'Microsoft.CognitiveServices'."}}));
    let found = super::sweep::find(&lab(), &api, &journal).await.unwrap();
    assert_eq!(found.leftovers.len(), 1, "the group, not each resource in it: {:?}", found.leftovers);
    assert!(found.leftovers[0].delete_url.as_deref().is_some_and(|u| u.contains("/resourceGroups/rg-e7lab-abc123-scenario?")), "{:?}", found.leftovers);
    assert!(found.unchecked.is_empty(), "{:?}", found.unchecked);
}

#[tokio::test]
async fn the_sweep_matches_recorded_objects_across_graph_versions_and_leaves_a_live_labs_devices() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    // Recorded under v1.0, listed under beta: the same object.
    journal.record("abc123", "gsa-client", &Change::Created { label: "Script".into(), delete_url: "https://graph.microsoft.com/v1.0/deviceManagement/deviceManagementScripts/sc1".into(), purge_url: None }).unwrap();
    journal.record("abc123", "lab-group", &Change::Created { label: "Group".into(), delete_url: "https://graph.microsoft.com/v1.0/groups/g1".into(), purge_url: None }).unwrap();
    api.expect(Method::Get, "deviceManagementScripts", 200, json!({"value": [{"id": "sc1", "displayName": "E7 Lab abc123 Global Secure Access client"}]}))
        .expect(Method::Get, "managedDevices", 200, json!({"value": [{"id": "d1", "deviceName": "e7lab-abc123"}]}))
        .expect(Method::Get, "v1.0/devices", 200, json!({"value": [{"id": "e1", "displayName": "e7lab-abc123"}]}));
    let found = super::sweep::find(&lab(), &api, &journal).await.unwrap().leftovers;
    assert!(found.is_empty(), "the live lab's objects are not leftovers: {found:?}");
    assert!(api.calls_matching(Method::Get, "managedDevices").is_empty(), "device records are not even listed while the lab is live");
}

#[tokio::test]
async fn an_object_whose_undo_failed_is_searched_again_and_still_bills() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let rg = "https://management.azure.com/subscriptions/s/resourceGroups/rg-e7lab-abc123?api-version=2021-04-01";
    let id = journal.record("abc123", "resource-group", &Change::Created { label: "RG".into(), delete_url: rg.into(), purge_url: None }).unwrap();
    journal.set_output("abc123", &super::sweep::undo_failed_key(id), "now").unwrap();
    api.expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": [
        {"id": "/subscriptions/s/resourceGroups/rg-e7lab-abc123", "name": "rg-e7lab-abc123", "type": "microsoft.resources/subscriptions/resourcegroups", "resourceGroup": "rg-e7lab-abc123", "lab": "abc123"}
    ]}));
    let found = super::sweep::find(&lab(), &api, &journal).await.unwrap().leftovers;
    assert!(found.iter().any(|l| l.name == "rg-e7lab-abc123" && l.delete_url.is_some()), "{found:?}");
}

#[tokio::test]
async fn a_source_that_cannot_be_read_is_named_never_taken_as_clean() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Post, "Microsoft.ResourceGraph", 403, json!({"error": {"message": "no access"}}))
        .expect(Method::Get, "deviceManagementScripts", 403, json!({"error": {"message": "Forbidden"}}))
        .expect(Method::Post, "Microsoft.ResourceGraph", 403, json!({"error": {"message": "no access"}}));
    let found = super::sweep::find(&lab(), &api, &journal).await.unwrap();
    assert!(found.unchecked.iter().any(|u| u.starts_with("Azure resources")), "{:?}", found.unchecked);
    assert!(found.unchecked.iter().any(|u| u.starts_with("Intune scripts")), "{:?}", found.unchecked);
    let billing = super::sweep::still_billing(&lab(), &api, &journal).await.unwrap();
    assert!(billing.unchecked.iter().any(|u| u.starts_with("Perception billing")), "no permission is not 'off': {:?}", billing.unchecked);
}

#[tokio::test]
async fn deleted_lab_users_are_listed_so_their_names_can_be_freed() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, "deletedItems/microsoft.graph.user", 200, json!({"value": [
        {"id": "du1", "userPrincipalName": "1a2blab-user1@contoso.onmicrosoft.com", "employeeType": "E7 Lab abc123"},
        {"id": "du2", "userPrincipalName": "someone@contoso.onmicrosoft.com", "employeeType": ""}
    ]}));
    let found = super::sweep::find(&lab(), &api, &journal).await.unwrap().leftovers;
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].delete_url.as_deref().is_some_and(|u| u.ends_with("deletedItems/du1")));
}

#[tokio::test]
async fn perception_still_enabled_is_still_billing() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": []}))
        .expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": [{"subscriptionId": "s", "resourceGroup": "rg-e7lab-abc123"}]}));
    let billing = super::sweep::still_billing(&lab(), &api, &journal).await.unwrap();
    assert!(billing.leftovers.iter().any(|l| l.kind.contains("Perception") && l.billable), "{billing:?}");
}

#[tokio::test]
async fn perception_billed_outside_the_lab_is_a_note_not_the_labs_bill() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": []}))
        .expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": [{"subscriptionId": "s", "resourceGroup": "rg-perception"}]}));
    let billing = super::sweep::still_billing(&lab(), &api, &journal).await.unwrap();
    assert!(billing.leftovers.is_empty(), "{billing:?}");
    assert!(billing.notes.iter().any(|(label, reason)| label.contains("Perception") && reason.starts_with("Left as is:") && reason.contains("rg-perception")), "{billing:?}");
}

#[tokio::test]
async fn removing_leftovers_waits_for_azure_and_lists_what_it_could_not_remove() {
    let api = FakeApi::new();
    let rg = "https://management.azure.com/subscriptions/s/resourceGroups/rg-e7lab-abc123?api-version=2021-04-01";
    // Azure accepts (202), still there once, then gone.
    api.expect(Method::Delete, "rg-e7lab-abc123", 202, json!(null))
        .expect(Method::Get, "rg-e7lab-abc123", 200, json!({}))
        .expect(Method::Get, "rg-e7lab-abc123", 404, json!(null))
        // A group: deleted, the recycle bin is not ready once, then purged.
        .expect(Method::Delete, "groups/g1", 204, json!(null))
        .expect(Method::Delete, "deletedItems/g1", 404, json!(null))
        .expect(Method::Delete, "deletedItems/g1", 204, json!(null))
        // A device record needs a role the operator lacks.
        .expect(Method::Delete, "devices/e1", 403, json!({"error": {"message": "Insufficient privileges"}}))
        .expect(Method::Get, "devices/e1", 200, json!({"id": "e1"}));
    let items = vec![
        super::sweep::Leftover { kind: "Azure resource group".into(), name: "rg-e7lab-abc123".into(), delete_url: Some(rg.into()), purge_url: None, billable: true, held: false },
        super::sweep::Leftover { kind: "Entra group".into(), name: "LAB-E7-abc123".into(), delete_url: Some("https://graph.microsoft.com/v1.0/groups/g1".into()), purge_url: Some("https://graph.microsoft.com/v1.0/directory/deletedItems/g1".into()), billable: false, held: false },
        super::sweep::Leftover { kind: "Entra device".into(), name: "e7lab-abc123".into(), delete_url: Some("https://graph.microsoft.com/v1.0/devices/e1".into()), purge_url: None, billable: false, held: false },
    ];
    let report = super::sweep::remove(&api, "abc123", &items, "Remove leftovers again", |_| {}).await;
    assert_eq!(report.removed.len(), 2, "{report:?}");
    assert_eq!(report.left.len(), 1, "{report:?}");
    assert!(report.left[0].0.contains("e7lab-abc123"));
    assert_eq!(api.remaining(), 0);
}

#[tokio::test]
async fn a_tenant_change_is_recorded_before_it_is_made_and_dropped_when_it_fails() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "groupId", "g1").unwrap();
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "tap-policy" };
    api.expect(Method::Get, "TemporaryAccessPass", 200, json!({"state": "disabled", "includeTargets": []}))
        .expect(Method::Patch, "TemporaryAccessPass", 400, json!({"error": {"message": "Bad request"}}));
    assert!(TapPolicy.apply(&ctx).await.is_err());
    // The change was not made: nothing is left to undo.
    assert!(journal.open_entries("abc123").unwrap().is_empty());
}

#[tokio::test]
async fn a_setting_already_back_at_its_old_value_counts_as_restored() {
    let api = FakeApi::new();
    let change = Change::Patched {
        label: "Temporary Access Pass policy".into(),
        url: "https://graph.microsoft.com/beta/policies/authenticationMethodsPolicy/authenticationMethodConfigurations/TemporaryAccessPass".into(),
        restore_method: "PATCH".into(),
        prior: json!({"state": "disabled"}),
        applied: json!({"state": "enabled"}),
        compare_keys: vec!["state".into()],
    };
    api.expect(Method::Get, "TemporaryAccessPass", 200, json!({"state": "disabled"}));
    assert!(matches!(super::undo(&api, None, &change, false).await, Ok(super::UndoOutcome::Removed)));
    assert!(api.calls_matching(Method::Patch, "TemporaryAccessPass").is_empty());
}

#[tokio::test]
async fn a_refused_reference_delete_is_never_taken_as_removed() {
    let api = FakeApi::new();
    let change = Change::Created { label: "Lab group in the Intune enrollment scope".into(), delete_url: "https://graph.microsoft.com/beta/policies/mobileDeviceManagementPolicies/0000000a-0000-0000-c000-000000000000/includedGroups/g1/$ref".into(), purge_url: None };
    api.expect(Method::Delete, "includedGroups/g1/$ref", 403, json!({"error": {"code": "Forbidden"}}));
    assert!(super::undo(&api, None, &change, false).await.is_err());
    assert_eq!(api.remaining(), 0);
}

#[tokio::test]
async fn a_step_left_running_by_a_stopped_app_is_shown_as_interrupted() {
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", "lab-group", StepState::Running, "Applying…").unwrap();
    super::mark_interrupted(&journal, "abc123").unwrap();
    assert_eq!(journal.step_state("abc123", "lab-group").unwrap(), StepState::Failed);
    assert!(journal.steps("abc123").unwrap()[0].message.starts_with("Interrupted"));
}

#[tokio::test]
async fn a_create_whose_answer_was_lost_is_found_by_name_and_removed() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "lab-group" };
    api.expect(Method::Get, "/groups?$filter", 200, json!({"value": []}))
        .expect(Method::Post, "/v1.0/groups", 500, json!({"error": {"code": "InternalServerError"}}));
    assert!(LabGroup.apply(&ctx).await.is_err());
    // The group may exist: the record keeps looking for it by name.
    let open = journal.open_entries("abc123").unwrap();
    assert!(matches!(&open[0].change, Change::Pending { .. }), "{open:?}");
    api.expect(Method::Get, "/groups?$filter", 200, json!({"value": [{"id": "g9", "displayName": "LAB-E7-abc123"}]}))
        .expect(Method::Delete, "/groups/g9", 204, json!(null))
        .expect(Method::Delete, "deletedItems/g9", 204, json!(null));
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(report.removed.len(), 1, "{report:?}");
    assert!(journal.open_entries("abc123").unwrap().is_empty());
}

#[tokio::test]
async fn a_refused_create_leaves_nothing_to_undo() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "lab-group" };
    api.expect(Method::Get, "/groups?$filter", 200, json!({"value": []}))
        .expect(Method::Post, "/v1.0/groups", 400, json!({"error": {"code": "Request_BadRequest"}}));
    assert!(LabGroup.apply(&ctx).await.is_err());
    assert!(journal.open_entries("abc123").unwrap().is_empty());
}

#[tokio::test]
async fn the_sweep_removes_only_marked_lab_groups_and_never_purges_by_name() {
    let journal = Journal::in_memory().unwrap();
    let api = FakeApi::lenient();
    api.expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": [
            {"id": "/subscriptions/s/resourceGroups/rg-e7lab-abc123", "name": "rg-e7lab-abc123", "type": "microsoft.resources/subscriptions/resourcegroups", "resourceGroup": "rg-e7lab-abc123", "lab": ""},
            {"id": "/subscriptions/s/resourceGroups/rg-other", "name": "rg-other", "type": "microsoft.resources/subscriptions/resourcegroups", "resourceGroup": "rg-other", "lab": "abc123"}
        ]}))
        .expect(Method::Get, "deletedAccounts", 200, json!({"value": [{"id": "/x/deletedAccounts/aif-e7lab-abc123", "name": "aif-e7lab-abc123"}]}))
        .expect(Method::Get, "groups?$filter", 200, json!({"value": [
            {"id": "g-mine", "displayName": "LAB-E7-abc123", "description": super::sweep::group_marker("abc123")},
            {"id": "g-other", "displayName": "LAB-E7-abc123", "description": "Finance team"}
        ]}));
    let found = super::sweep::find(&lab(), &api, &journal).await.unwrap().leftovers;
    let by = |id: &str| found.iter().find(|l| l.delete_url.as_deref().is_some_and(|u| u.ends_with(id))).cloned();
    assert!(by("/groups/g-mine").is_some_and(|l| l.purge_url.is_some()), "marked: removed and purged");
    assert!(found.iter().any(|l| l.delete_url.is_none() && l.kind.contains("not its marker")), "unmarked group listed, not deletable");
    assert!(!found.iter().any(|l| l.delete_url.as_deref().is_some_and(|u| u.contains("g-other"))));
    for name in ["rg-e7lab-abc123", "rg-other", "aif-e7lab-abc123"] {
        let item = found.iter().find(|l| l.name == name).unwrap_or_else(|| panic!("{name} listed"));
        assert!(item.delete_url.is_none(), "{name}: name and tag must both match; recycle-bin purge only from the record");
    }
}

struct AsksToStop;

#[async_trait::async_trait]
impl Step for AsksToStop {
    fn info(&self) -> StepInfo {
        StepInfo { id: "asks", mode: StepMode::Auto, depends_on: &[], ..secops::DefenderUrbac.info() }
    }
    async fn inspect(&self, _: &StepCtx<'_>) -> Result<Inspection, String> {
        Ok(Inspection::Needed { changes: vec![] })
    }
    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        // The person presses Stop while this step works.
        super::stop::request(&ctx.lab.lab_id)?;
        Ok("Applied.".into())
    }
    async fn verify(&self, _: &StepCtx<'_>) -> Result<bool, String> {
        Ok(true)
    }
}

#[tokio::test]
async fn stop_finishes_the_current_step_and_builds_no_more() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let mut lab = lab();
    lab.lab_id = format!("stoprun{}", std::process::id());
    let steps: Vec<Box<dyn Step>> = vec![
        Box::new(AsksToStop),
        Box::new(Probe { id: "next", deps: &[], mode: StepMode::Auto, done: false, verify_error: false }),
    ];
    let err = hydrate(&lab, &api, &journal, &steps, &[], |_| {}).await.unwrap_err();
    assert!(super::stop::is_stopped(&err), "{err}");
    assert_eq!(journal.step_state(&lab.lab_id, "asks").unwrap(), StepState::Done, "the step under way is finished, not cut");
    assert_ne!(journal.step_state(&lab.lab_id, "next").unwrap(), StepState::Done);
    assert!(!super::stop::requested(&lab.lab_id), "the request is used up");
}

struct NeedsLicense;

#[async_trait::async_trait]
impl Step for NeedsLicense {
    fn info(&self) -> StepInfo {
        StepInfo { id: "licensed", depends_on: &[], mode: StepMode::Auto, ..secops::DefenderUrbac.info() }
    }
    async fn inspect(&self, _: &StepCtx<'_>) -> Result<Inspection, String> {
        Ok(Inspection::Blocked { reason: "License missing.".into() })
    }
    async fn apply(&self, _: &StepCtx<'_>) -> Result<String, String> {
        Err("a blocked step is never applied".into())
    }
    async fn verify(&self, _: &StepCtx<'_>) -> Result<bool, String> {
        Ok(false)
    }
}

#[tokio::test]
async fn a_blocked_step_is_your_turn_not_a_failure() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let steps: Vec<Box<dyn Step>> = vec![
        Box::new(NeedsLicense),
        Box::new(Probe { id: "needs-license", deps: &["licensed"], mode: StepMode::Auto, done: false, verify_error: false }),
        Box::new(Probe { id: "independent", deps: &[], mode: StepMode::Auto, done: false, verify_error: false }),
    ];
    let mut updates = Vec::new();
    // Continue hydrating ends without an error: the rest was built.
    hydrate(&lab(), &api, &journal, &steps, &[], |u| updates.push(u)).await.unwrap();
    assert_eq!(journal.step_state("abc123", "licensed").unwrap(), StepState::Pending, "still to do, not failed");
    assert_eq!(super::blocked_steps(&journal, "abc123").unwrap(), vec![("licensed".to_owned(), "License missing.".to_owned())]);
    assert!(updates.iter().any(|u| u.step_id == "licensed" && u.state == StepState::Pending && u.message == "Blocked: License missing."));
    assert!(updates.iter().all(|u| u.state != StepState::Failed));
    assert_eq!(journal.step_state("abc123", "needs-license").unwrap(), StepState::Pending, "waits for it");
    assert_eq!(journal.step_state("abc123", "independent").unwrap(), StepState::Done, "built although an earlier step is blocked");
    // The plan shows it blocked again, with its reason, and no stale message.
    let planned = plan(&lab(), &api, &journal, &steps).await.unwrap();
    assert!(matches!(&planned[0].inspection, Inspection::Blocked { reason } if reason == "License missing."));
    assert_eq!(planned[0].state, StepState::Pending);
    assert_eq!(planned[0].message, "");
    // A failure alongside it still fails the run, and only the failure is named.
    let journal = Journal::in_memory().unwrap();
    let steps: Vec<Box<dyn Step>> = vec![Box::new(NeedsLicense), Box::new(Probe { id: "broken", deps: &[], mode: StepMode::Auto, done: false, verify_error: true })];
    let err = hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap_err();
    assert!(err.contains("verify blew up") && !err.contains("License missing"), "{err}");
}

#[tokio::test]
async fn a_failed_step_holds_back_only_its_dependants() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let steps: Vec<Box<dyn Step>> = vec![
        Box::new(Probe { id: "broken", deps: &[], mode: StepMode::Auto, done: false, verify_error: true }),
        Box::new(Probe { id: "needs-broken", deps: &["broken"], mode: StepMode::Auto, done: false, verify_error: false }),
        Box::new(Probe { id: "independent", deps: &[], mode: StepMode::Auto, done: false, verify_error: false }),
    ];
    let err = hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap_err();
    assert!(err.contains("verify blew up"), "{err}");
    assert_eq!(journal.step_state("abc123", "broken").unwrap(), StepState::Failed);
    assert_eq!(journal.step_state("abc123", "needs-broken").unwrap(), StepState::Pending);
    assert_eq!(journal.step_state("abc123", "independent").unwrap(), StepState::Done, "built although an earlier step failed");
}

#[tokio::test]
async fn perception_readiness_lists_what_is_missing_and_changes_nothing() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", "defender-urbac", StepState::Done, "").unwrap();
    journal.set_step("abc123", "defender-portal", StepState::Done, "").unwrap();
    // Read once to plan the step and once more for its message.
    for _ in 0..2 {
        api.expect(Method::Get, "transitiveMemberOf", 200, json!({"value": [{"roleTemplateId": "194ae4cb-b126-40b2-bd5b-6091b380977d"}]}))
            .expect(Method::Get, "Microsoft.Authorization/permissions", 200, json!({"value": [{"actions": ["*/read"], "notActions": []}]}))
            .expect(Method::Get, "pricings/CloudPosture", 200, json!({"properties": {"pricingTier": "Free"}}))
            .expect(Method::Get, "pricings/VirtualMachines", 200, json!({"properties": {"pricingTier": "Standard", "subPlan": "P2"}}))
            .expect(Method::Get, "agenticSecurity/playbookDefinitions", 403, json!({"error": {"code": "Forbidden"}}))
            .expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": []}));
    }
    let steps: Vec<Box<dyn Step>> = vec![Box::new(secops::PerceptionReadiness)];
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    assert_eq!(journal.step_state("abc123", "perception-readiness").unwrap(), StepState::WaitingForUser);
    let message = journal.steps("abc123").unwrap().into_iter().find(|s| s.step_id == "perception-readiness").unwrap().message;
    assert!(message.contains("Missing: Right to grant the agents Azure roles"), "{message}");
    assert!(!message.contains("Missing: Security Administrator"), "{message}");
    assert!(!message.contains("Missing: Defender CSPM plan"), "a paid plan you have not turned on is not a blocker: {message}");
    assert!(message.contains("Your choice: Defender CSPM plan. Off. Costs about US$5"), "its cost is shown: {message}");
    assert!(journal.open_entries("abc123").unwrap().is_empty());
    assert!(api.calls.lock().unwrap().iter().all(|(m, u, _)| *m == Method::Get || u.contains("ResourceGraph")), "reads only");
}

#[test]
fn paid_choices_do_not_hold_perception_back() {
    use secops::Prerequisite;
    let p = |name: &'static str, ok| Prerequisite { name, ok, detail: String::new() };
    assert!(secops::perception_ready(&[p("Perception pay-as-you-go", Some(false)), p("Defender CSPM plan", Some(false)), p("Security Administrator for your admin account", Some(true))]));
    assert!(!secops::perception_ready(&[p("Security Administrator for your admin account", Some(false))]));
    assert!(secops::perception_ready(&[p("Lab workspace is the Primary workspace (for the Sentinel data lake)", None)]));
}

/// Perception's agents get only the grants they lack, each recorded so
/// Dehydrate can take it back. An agent's own principal type is tried when
/// Azure refuses the service principal one.
#[tokio::test]
async fn perception_agents_get_only_the_access_they_lack() {
    use super::perception::{PerceptionAgents, AZ_READER, RECON_GRAPH_PERMISSIONS};
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let roles: Vec<_> = RECON_GRAPH_PERMISSIONS.iter().map(|p| json!({"value": p, "id": format!("r-{p}")})).collect();
    api.expect(Method::Get, "microsoft.graph.agentIdentity", 200, json!({"value": [
            {"id": "id-tri", "displayName": "TriageAgent", "accountEnabled": true},
            {"id": "id-copilot", "displayName": "Triage Agent (Security Copilot)", "accountEnabled": true},
            {"id": "id-recon", "displayName": "Recon Agent", "accountEnabled": true},
            {"id": "id-ai", "displayName": "Attack Investigation Agent", "accountEnabled": true}]}))
        .expect(Method::Get, "microsoft.graph.agentUser", 200, json!({"value": [
            {"id": "u-ai", "displayName": "Attack Investigation Agent", "accountEnabled": true, "identityParentId": "id-ai"},
            {"id": "u-recon", "displayName": "Recon Agent", "accountEnabled": true, "identityParentId": "id-recon"}]}))
        // Attack Investigation's agent user has no directory role yet.
        .expect(Method::Get, "roleAssignments?$filter=principalId%20eq%20'u-ai'", 200, json!({"value": []}))
        // Recon already holds User.Read.All and Reader (granted on the subscription).
        .expect(Method::Get, "servicePrincipals(appId='00000003", 200, json!({"id": "graph-sp", "appRoles": roles}))
        .expect(Method::Get, "servicePrincipals/id-recon/appRoleAssignments", 200, json!({"value": [{"appRoleId": "r-User.Read.All"}]}))
        .expect(Method::Get, "principalId%20eq%20'id-recon'", 200, json!({"value": [{"properties": {
            "roleDefinitionId": format!("/subscriptions/22222222-2222-2222-2222-222222222222/providers/Microsoft.Authorization/roleDefinitions/{AZ_READER}"),
            "scope": "/subscriptions/22222222-2222-2222-2222-222222222222"}}]}))
        .expect(Method::Post, "roleManagement/directory/roleAssignments", 201, json!({"id": "dir-1"}));
    for n in 0..7 {
        api.expect(Method::Post, "servicePrincipals/id-recon/appRoleAssignments", 201, json!({"id": format!("ara-{n}")}));
    }
    api.expect(Method::Put, "Microsoft.Authorization/roleAssignments/", 400, json!({"error": {"code": "InvalidPrincipalType", "message": "The principalType ServicePrincipal does not match the principal."}}));
    for _ in 0..3 {
        api.expect(Method::Put, "Microsoft.Authorization/roleAssignments/", 201, json!({}));
    }
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "perception-agents" };
    let message = PerceptionAgents.apply(&ctx).await.unwrap();
    assert_eq!(message, "Granted 11 permission(s) and role(s) to Perception's agents.");
    assert_eq!(api.remaining(), 0);

    // The Security Copilot agent is left alone; Graph's permissions are read once.
    assert!(api.calls.lock().unwrap().iter().all(|(_, u, _)| !u.contains("id-copilot")));
    assert_eq!(api.calls_matching(Method::Get, "servicePrincipals(appId=").len(), 1);
    let directory = api.calls_matching(Method::Post, "roleManagement/directory/roleAssignments");
    assert_eq!(directory[0], Some(json!({"roleDefinitionId": "5d6b6bb7-de71-4623-b4af-96380a352509", "principalId": "u-ai", "directoryScopeId": "/"})));
    let granted: Vec<String> = api
        .calls_matching(Method::Post, "appRoleAssignments")
        .into_iter()
        .map(|b| b.unwrap()["appRoleId"].as_str().unwrap().to_owned())
        .collect();
    assert!(!granted.contains(&"r-User.Read.All".to_string()) && granted.len() == 7, "{granted:?}");
    let azure = api.calls_matching(Method::Put, "roleAssignments/");
    assert_eq!(azure[0].as_ref().unwrap()["properties"]["principalType"], "ServicePrincipal");
    assert_eq!(azure[1].as_ref().unwrap()["properties"]["principalType"], "AgentServicePrincipal");
    assert!(azure.iter().all(|b| !b.as_ref().unwrap()["properties"]["roleDefinitionId"].as_str().unwrap().ends_with(AZ_READER)));

    // Every grant is recorded with the URL that takes it back.
    let entries = journal.open_entries("abc123").unwrap();
    assert_eq!(entries.len(), 11, "{entries:?}");
}

// ---------------------------------------------------------------- one lab, several computers

fn marked_group(id: &str) -> serde_json::Value {
    json!({"value": [{"id": id, "displayName": "LAB-E7-abc123", "description": super::sweep::group_marker("abc123")}]})
}

#[tokio::test]
async fn a_lab_group_made_on_another_computer_is_continued_and_recorded_not_created_again() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "lab-group" };
    api.expect(Method::Get, "/groups?$filter", 200, marked_group("g7")).expect(Method::Get, "/groups?$filter", 200, marked_group("g7"));
    let Inspection::Needed { changes } = LabGroup.inspect(&ctx).await.unwrap() else { panic!("continue it") };
    assert!(changes[0].starts_with("Continue with group LAB-E7-abc123"), "{changes:?}");
    LabGroup.apply(&ctx).await.unwrap();
    assert_eq!(api.calls_matching(Method::Post, "/v1.0/groups").len(), 0, "never created twice");
    assert_eq!(journal.output("abc123", "groupId").unwrap().as_deref(), Some("g7"));
    let open = journal.open_entries("abc123").unwrap();
    assert!(matches!(&open[0].change, Change::Created { delete_url, purge_url: Some(_), .. } if delete_url.ends_with("/groups/g7")), "{open:?}");
    // Applied again (a retry): recorded once.
    api.expect(Method::Get, "/groups?$filter", 200, marked_group("g7"));
    LabGroup.apply(&ctx).await.unwrap();
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1);
}

#[tokio::test]
async fn a_lab_group_without_the_labs_marker_still_blocks() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "lab-group" };
    api.expect(Method::Get, "/groups?$filter", 200, json!({"value": [{"id": "g8", "displayName": "LAB-E7-abc123", "description": "Someone's group"}]}));
    assert!(matches!(LabGroup.inspect(&ctx).await.unwrap(), Inspection::Blocked { .. }));
}

#[tokio::test]
async fn personas_of_this_lab_are_continued_and_another_labs_personas_name_that_lab() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "groupId", "g1").unwrap();
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "personas" };
    let mine = json!({"id": "u1", "employeeType": "E7 Lab abc123"});
    api.expect(Method::Get, "/groups/g1/members", 200, json!({"value": []}))
        .expect(Method::Get, "/users/lab-user1%40", 200, mine.clone());
    let Inspection::Needed { changes } = super::steps::Personas.inspect(&ctx).await.unwrap() else { panic!("continue them") };
    assert!(changes[0].starts_with("Continue with lab-user1@contoso"), "{changes:?}");
    api.expect(Method::Get, "/organization", 200, json!({"value": [{"countryLetterCode": "KR"}]}))
        .expect(Method::Get, "/users/lab-user1%40", 200, mine)
        .expect(Method::Post, "/groups/g1/members/$ref", 204, json!(null));
    super::steps::Personas.apply(&ctx).await.unwrap();
    assert_eq!(api.remaining(), 0);
    assert_eq!(api.calls_matching(Method::Post, "/v1.0/users").len(), 0, "never created twice");
    assert_eq!(journal.output("abc123", "user:lab-user1").unwrap().as_deref(), Some("u1"));
    let open = journal.open_entries("abc123").unwrap();
    assert!(matches!(&open[0].change, Change::Created { delete_url, .. } if delete_url.ends_with("/users/u1")), "{open:?}");

    let other = Journal::in_memory().unwrap();
    other.set_output("abc123", "groupId", "g1").unwrap();
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &other, step_id: "personas" };
    api.expect(Method::Get, "/groups/g1/members", 200, json!({"value": []}))
        .expect(Method::Get, "/users/lab-user1%40", 200, json!({"id": "u2", "employeeType": "E7 Lab zzz999"}));
    let Inspection::Blocked { reason } = super::steps::Personas.inspect(&ctx).await.unwrap() else { panic!("another lab's user") };
    assert!(reason.contains("belongs to lab zzz999") && reason.contains("Sign in again"), "{reason}");
    api.expect(Method::Get, "/groups/g1/members", 200, json!({"value": []}))
        .expect(Method::Get, "/users/lab-user1%40", 200, json!({"id": "u3"}));
    let Inspection::Blocked { reason } = super::steps::Personas.inspect(&ctx).await.unwrap() else { panic!("someone's account") };
    assert!(reason.contains("not created by this lab"), "{reason}");
}

#[tokio::test]
async fn personas_keep_their_domain_when_the_tenants_default_domain_changes() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "groupId", "g1").unwrap();
    journal.set_output("abc123", "user:lab-user1", "u1").unwrap();
    let mut moved = lab();
    moved.default_domain = "lab.example.com".into();
    let ctx = StepCtx { lab: &moved, api: &api, journal: &journal, step_id: "personas" };
    // A lab from before the domain was kept reads it from its persona.
    api.expect(Method::Get, "/users/u1?$select=userPrincipalName", 200, json!({"userPrincipalName": "lab-user1@contoso.onmicrosoft.com"}))
        .expect(Method::Get, "/organization", 200, json!({"value": [{"countryLetterCode": "KR"}]}))
        .expect(Method::Get, "/users/lab-user1%40contoso.onmicrosoft.com", 200, json!({"id": "u1", "employeeType": "E7 Lab abc123"}))
        .expect(Method::Post, "/groups/g1/members/$ref", 204, json!(null));
    super::steps::Personas.apply(&ctx).await.unwrap();
    assert_eq!(api.remaining(), 0);
    assert_eq!(api.calls_matching(Method::Post, "/v1.0/users").len(), 0, "no second user in the new domain");
    assert_eq!(journal.output("abc123", "personaDomain").unwrap().as_deref(), Some("contoso.onmicrosoft.com"));
    assert_eq!(super::steps::upn(&ctx, &super::steps::PERSONAS[6]), "lab-user1@contoso.onmicrosoft.com");
    // With no persona left, new ones are made in today's default domain.
    let fresh = Journal::in_memory().unwrap();
    fresh.set_output("abc123", "personaDomain", "contoso.onmicrosoft.com").unwrap();
    fresh.set_output("abc123", "groupId", "g1").unwrap();
    let ctx = StepCtx { lab: &moved, api: &api, journal: &fresh, step_id: "personas" };
    api.expect(Method::Get, "/organization", 200, json!({"value": []}))
        .expect(Method::Get, "/users/lab-user1%40lab.example.com", 404, json!({}))
        .expect(Method::Post, "/v1.0/users", 201, json!({"id": "u9"}))
        .expect(Method::Post, "/groups/g1/members/$ref", 204, json!(null));
    super::steps::Personas.apply(&ctx).await.unwrap();
    assert_eq!(fresh.output("abc123", "personaDomain").unwrap().as_deref(), Some("lab.example.com"));
    assert_eq!(api.calls_matching(Method::Post, "/v1.0/users")[0].as_ref().unwrap()["userPrincipalName"], "lab-user1@lab.example.com");
}

#[tokio::test]
async fn a_tagged_resource_group_not_on_this_computers_record_is_continued() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "resource-group" };
    let rg = json!({"location": "eastus2", "tags": {"e7lab": "abc123"}, "properties": {"provisioningState": "Succeeded"}});
    api.expect(Method::Get, "resourcegroups/rg-e7lab-abc123", 200, rg.clone()).expect(Method::Get, "resourcegroups/rg-e7lab-abc123", 200, rg.clone());
    assert!(matches!(super::steps::ResourceGroup.inspect(&ctx).await.unwrap(), Inspection::Needed { .. }));
    super::steps::ResourceGroup.apply(&ctx).await.unwrap();
    assert_eq!(api.calls_matching(Method::Put, "rg-e7lab-abc123").len(), 0);
    api.expect(Method::Get, "resourcegroups/rg-e7lab-abc123", 200, rg);
    assert!(matches!(super::steps::ResourceGroup.inspect(&ctx).await.unwrap(), Inspection::Done { .. }), "recorded now");
}

#[tokio::test]
async fn the_sweep_finds_the_labs_entra_log_setting() {
    let journal = Journal::in_memory().unwrap();
    let api = FakeApi::lenient();
    api.expect(Method::Get, "diagnosticSettings/e7lab-abc123", 200, json!({"name": "e7lab-abc123"}));
    let found = super::sweep::find(&lab(), &api, &journal).await.unwrap().leftovers;
    assert!(found.iter().any(|l| l.kind == "Entra ID diagnostic setting" && l.delete_url.as_deref().is_some_and(|u| u.contains("e7lab-abc123"))), "{found:?}");
}

fn mcp_lab() -> LabContext {
    let mut lab = lab();
    lab.options.mcp_gateway = true;
    lab
}

#[tokio::test]
async fn the_mcp_steps_do_nothing_when_the_option_is_off() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    for step in [&super::mcp::McpServer as &dyn Step, &super::mcp::McpGateway, &super::mcp::McpAgentTool, &super::mcp::McpAgent365] {
        let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: step.info().id };
        assert!(matches!(step.inspect(&ctx).await.unwrap(), Inspection::Done { .. }), "{}", step.info().id);
    }
    assert!(api.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn the_weather_server_is_recorded_then_created_and_its_address_kept() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = mcp_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "mcp-server" };
    let env_id = "/subscriptions/s/resourceGroups/rg-e7lab-abc123/providers/Microsoft.App/managedEnvironments/cae-e7lab-abc123";
    api.expect(Method::Get, "providers/Microsoft.App?api-version", 200, json!({"registrationState": "Registered"}))
        .expect(Method::Get, "managedEnvironments/cae-e7lab-abc123", 404, json!({"error": {"code": "ResourceNotFound"}}))
        .expect(Method::Put, "managedEnvironments/cae-e7lab-abc123", 201, json!({}))
        .expect(Method::Get, "managedEnvironments/cae-e7lab-abc123", 200, json!({"id": env_id, "properties": {"provisioningState": "Succeeded"}}))
        .expect(Method::Get, "containerApps/e7lab-abc123-weather", 404, json!({"error": {"code": "ResourceNotFound"}}))
        .expect(Method::Put, "containerApps/e7lab-abc123-weather", 201, json!({}))
        .expect(Method::Get, "containerApps/e7lab-abc123-weather", 200, json!({"properties": {"provisioningState": "Succeeded", "configuration": {"ingress": {"fqdn": "weather.example.io"}}}}))
        .expect(Method::Post, "containerApps/e7lab-abc123-weather/listSecrets", 200, json!({"value": [{"name": "mcp-key", "value": "k1"}]}));
    super::mcp::McpServer.apply(&ctx).await.unwrap();
    let put = api.calls_matching(Method::Put, "containerApps/e7lab-abc123-weather");
    let body = put[0].as_ref().unwrap();
    assert_eq!(body["properties"]["environmentId"], env_id);
    assert_eq!(body["properties"]["template"]["scale"]["minReplicas"], 1, "always on: a server woken from zero answers Copilot too late");
    assert_eq!(ctx.output("mcpServerUrl").unwrap().as_deref(), Some("https://weather.example.io/mcp"));
    let open = journal.open_entries("abc123").unwrap();
    assert_eq!(open.len(), 2, "environment and app, recorded before they were made");
}

#[tokio::test]
async fn a_weather_server_from_an_earlier_version_is_updated_and_keeps_its_key() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = mcp_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "mcp-server" };
    let env_id = "/subscriptions/s/resourceGroups/rg-e7lab-abc123/providers/Microsoft.App/managedEnvironments/cae-e7lab-abc123";
    // What 1.0.24 wrote: running, but without this version's server.
    let mut earlier = super::mcp::app_body("abc123", "eastus2", env_id, "k1");
    earlier["properties"]["template"]["containers"][0]["env"].as_array_mut().unwrap().truncate(2);
    earlier["properties"]["template"]["scale"]["minReplicas"] = json!(0);
    earlier["properties"]["provisioningState"] = json!("Succeeded");
    earlier["properties"]["configuration"]["ingress"]["fqdn"] = json!("weather.example.io");
    api.expect(Method::Get, "containerApps/e7lab-abc123-weather", 200, earlier.clone());
    let Inspection::Needed { changes } = super::mcp::McpServer.inspect(&ctx).await.unwrap() else { panic!("expected Needed") };
    assert!(changes.len() == 1 && changes[0].contains("Update weather MCP server") && changes[0].contains("same address and key") && changes[0].contains("US$6 a month"), "{changes:?}");

    let mut current = super::mcp::app_body("abc123", "eastus2", env_id, "k1");
    current["properties"]["provisioningState"] = json!("Succeeded");
    current["properties"]["configuration"]["ingress"]["fqdn"] = json!("weather.example.io");
    api.expect(Method::Get, "providers/Microsoft.App?api-version", 200, json!({"registrationState": "Registered"}))
        .expect(Method::Get, "managedEnvironments/cae-e7lab-abc123", 200, json!({"id": env_id, "properties": {"provisioningState": "Succeeded"}}))
        .expect(Method::Get, "containerApps/e7lab-abc123-weather", 200, earlier)
        .expect(Method::Post, "containerApps/e7lab-abc123-weather/listSecrets", 200, json!({"value": [{"name": "mcp-key", "value": "k1"}]}))
        .expect(Method::Put, "containerApps/e7lab-abc123-weather", 200, json!({}))
        .expect(Method::Get, "containerApps/e7lab-abc123-weather", 200, current.clone())
        .expect(Method::Post, "containerApps/e7lab-abc123-weather/listSecrets", 200, json!({"value": [{"name": "mcp-key", "value": "k1"}]}));
    super::mcp::McpServer.apply(&ctx).await.unwrap();
    let put = api.calls_matching(Method::Put, "containerApps/e7lab-abc123-weather");
    let body = put[0].as_ref().unwrap();
    assert_eq!(body["properties"]["configuration"]["secrets"][0]["value"], "k1", "the gateway's copy of the key stays valid");
    assert!(super::mcp::runs_current_server(body));
    assert_eq!(body["properties"]["template"]["scale"]["minReplicas"], 1);
    assert!(journal.open_entries("abc123").unwrap().is_empty(), "nothing new to remove: the server was already there");

    api.expect(Method::Get, "containerApps/e7lab-abc123-weather", 200, current);
    assert!(matches!(super::mcp::McpServer.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
}

#[tokio::test]
async fn foundry_access_gives_you_foundry_user_on_the_project_and_on_the_foundry_resource() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "foundry-access" };
    ctx.set_output("groupId", "g1").unwrap();
    api.expect(Method::Get, "/v1.0/me?", 200, json!({"id": "me1"}));
    for _ in 0..4 {
        api.expect(Method::Get, "roleAssignments/", 404, json!({"error": {"code": "RoleAssignmentNotFound"}}))
            .expect(Method::Put, "roleAssignments/", 201, json!({}));
    }
    super::foundry::FoundryAccess.apply(&ctx).await.unwrap();
    let puts: Vec<(String, Value)> = api
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|(m, _, _)| *m == Method::Put)
        .map(|(_, u, b)| (u.clone(), b.clone().unwrap()))
        .collect();
    let mine: Vec<&(String, Value)> = puts
        .iter()
        .filter(|(_, b)| b["properties"]["principalId"] == "me1" && b["properties"]["roleDefinitionId"].as_str().unwrap().ends_with(super::foundry::FOUNDRY_USER))
        .collect();
    assert_eq!(mine.len(), 2, "{puts:?}");
    assert!(mine.iter().any(|(u, _)| u.contains("/projects/lab-abc123/providers/Microsoft.Authorization")), "on the project");
    assert!(mine.iter().any(|(u, _)| u.contains("/accounts/aif-e7lab-abc123/providers/Microsoft.Authorization")), "on the Foundry resource");
    let name = |u: &str| u.split("roleAssignments/").nth(1).unwrap().split('?').next().unwrap().to_owned();
    assert_ne!(name(&mine[0].0), name(&mine[1].0), "the same role at two scopes needs two assignment names");
    let labels: Vec<String> = journal.open_entries("abc123").unwrap().iter().map(|e| e.change.label().to_owned()).collect();
    assert!(labels.contains(&"Foundry User on the Foundry resource for you (operator)".to_string()), "{labels:?}");
}

#[tokio::test]
async fn the_gateway_publishes_the_server_with_its_key_and_grants_the_lab_and_you() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = mcp_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "mcp-gateway" };
    ctx.set_output("groupId", "g1").unwrap();
    api.expect(Method::Get, "providers/Microsoft.ApiManagement?api-version", 200, json!({"registrationState": "Registered"}))
        .expect(Method::Get, "aigateways/aigw-e7lab-abc123?", 404, json!({"error": {"code": "ResourceNotFound"}}))
        // Another gateway in the subscription shares the free requests: the app says so.
        .expect(Method::Get, "providers/Microsoft.ApiManagement/aigateways?", 200, json!({"value": [{"name": "aigw-e7lab-abc123"}, {"name": "team-gateway"}]}))
        .expect(Method::Put, "aigateways/aigw-e7lab-abc123?", 201, json!({}))
        .expect(Method::Get, "aigateways/aigw-e7lab-abc123?", 200, json!({"properties": {"provisioningState": "Active", "gatewayUrl": "https://gw.example"}}))
        // The server's address comes from its Container App, so any computer can continue.
        .expect(Method::Get, "containerApps/e7lab-abc123-weather?", 200, json!({"properties": {"provisioningState": "Succeeded", "configuration": {"ingress": {"fqdn": "weather.example.io"}}}}))
        .expect(Method::Post, "containerApps/e7lab-abc123-weather/listSecrets", 200, json!({"value": [{"name": "mcp-key", "value": "k1"}]}))
        .expect(Method::Get, "toolServers/weather?", 404, json!({"error": {"code": "ResourceNotFound"}}))
        // The gateway refuses the newer rate-limit spelling once: the older one is sent.
        .expect(Method::Put, "toolServers/weather?", 400, json!({"error": {"code": "InvalidPolicy"}}))
        .expect(Method::Put, "toolServers/weather?", 200, json!({"properties": {"provisioningState": "Succeeded"}}))
        .expect(Method::Get, "toolServers/weather?", 200, json!({"properties": {"provisioningState": "Succeeded"}}))
        .expect(Method::Get, "/v1.0/me?", 200, json!({"id": "me1"}))
        .expect(Method::Get, "roleAssignments/", 404, json!({"error": {"code": "RoleAssignmentNotFound"}}))
        .expect(Method::Put, "roleAssignments/", 201, json!({}))
        .expect(Method::Get, "roleAssignments/", 404, json!({"error": {"code": "RoleAssignmentNotFound"}}))
        .expect(Method::Put, "roleAssignments/", 201, json!({}));
    let done = super::mcp::McpGateway.apply(&ctx).await.unwrap();
    assert!(done.contains("https://gw.example/default/toolservers/weather/mcp"), "{done}");
    let tool_puts = api.calls_matching(Method::Put, "toolServers/weather?");
    let sent = tool_puts[1].as_ref().unwrap();
    assert_eq!(sent["properties"]["endpoints"][0]["authentication"]["headers"][0]["value"], "k1");
    assert_eq!(sent["properties"]["policies"][0]["periodSeconds"], 300);
    assert_eq!(sent["properties"]["endpoints"][0]["mcp"]["endpoint"]["url"], "https://weather.example.io/mcp");
    let gateway_put = api.calls_matching(Method::Put, "aigateways/aigw-e7lab-abc123?");
    assert_eq!(gateway_put[0].as_ref().unwrap()["location"], "eastus2");
    let roles: Vec<(String, Option<serde_json::Value>)> = api.calls.lock().unwrap().iter().filter(|(m, u, _)| *m == Method::Put && u.contains("roleAssignments/")).map(|(_, u, b)| (u.clone(), b.clone())).collect();
    assert_eq!(roles.len(), 2);
    for (url, body) in roles {
        assert!(url.contains("/toolServers/weather/providers/Microsoft.Authorization/roleAssignments/"), "{url}");
        assert!(body.unwrap()["properties"]["roleDefinitionId"].as_str().unwrap().ends_with(super::mcp::TOOLS_USER));
    }
    assert_eq!(ctx.output("mcpEndpoint").unwrap().as_deref(), Some("https://gw.example/default/toolservers/weather/mcp"));
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 4, "gateway, tool server and two role assignments");
    assert!(ctx.output("mcpGatewayKeyPrint").unwrap().is_some_and(|p| !p.contains("k1")));
}

#[tokio::test]
async fn the_plan_says_when_other_gateways_share_the_free_requests() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = mcp_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "mcp-gateway" };
    api.expect(Method::Get, "aigateways/aigw-e7lab-abc123?", 404, json!({"error": {"code": "ResourceNotFound"}}))
        .expect(Method::Get, "providers/Microsoft.ApiManagement/aigateways?", 200, json!({"value": [{"name": "aigw-e7lab-abc123"}, {"name": "team-gateway"}]}));
    let Inspection::Needed { changes } = super::mcp::McpGateway.inspect(&ctx).await.unwrap() else { panic!("expected Needed") };
    assert!(changes.iter().any(|c| c.contains("team-gateway") && c.contains("10,000")), "{changes:?}");
    assert!(changes.iter().all(|c| !c.contains("aigw-e7lab-abc123)")), "the lab's own gateway is not counted as another");
}

#[tokio::test]
async fn a_failed_gateway_is_written_again_and_a_refused_tool_server_leaves_no_record() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = mcp_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "mcp-gateway" };
    ctx.set_output("groupId", "g1").unwrap();
    api.expect(Method::Get, "providers/Microsoft.ApiManagement?api-version", 200, json!({"registrationState": "Registered"}))
        .expect(Method::Get, "aigateways/aigw-e7lab-abc123?", 200, json!({"properties": {"provisioningState": "Failed"}}))
        .expect(Method::Put, "aigateways/aigw-e7lab-abc123?", 200, json!({}))
        .expect(Method::Get, "aigateways/aigw-e7lab-abc123?", 200, json!({"properties": {"provisioningState": "Active", "gatewayUrl": "https://gw.example"}}))
        .expect(Method::Get, "containerApps/e7lab-abc123-weather?", 200, json!({"properties": {"provisioningState": "Succeeded", "configuration": {"ingress": {"fqdn": "weather.example.io"}}}}))
        .expect(Method::Post, "containerApps/e7lab-abc123-weather/listSecrets", 200, json!({"value": [{"name": "mcp-key", "value": "k1"}]}))
        .expect(Method::Get, "toolServers/weather?", 404, json!({"error": {"code": "ResourceNotFound"}}))
        .expect(Method::Put, "toolServers/weather?", 400, json!({"error": {"code": "InvalidPolicy", "message": "first"}}))
        .expect(Method::Put, "toolServers/weather?", 400, json!({"error": {"code": "InvalidPolicy", "message": "second"}}));
    let error = super::mcp::McpGateway.apply(&ctx).await.unwrap_err();
    assert!(error.contains("first") && error.contains("second"), "both refusals are shown: {error}");
    assert_eq!(api.calls_matching(Method::Put, "aigateways/aigw-e7lab-abc123?").len(), 1, "the failed gateway was written again");
    assert!(journal.open_entries("abc123").unwrap().iter().all(|e| !e.change.label().contains("tool server")), "a refused tool server is not on the record");
}

#[tokio::test]
async fn a_tool_server_with_an_earlier_lower_limit_is_raised_and_keeps_its_key() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = mcp_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "mcp-gateway" };
    ctx.set_output("groupId", "g1").unwrap();
    // What 1.0.24 registered: 20 calls every 5 minutes, about three questions.
    let earlier = json!({"properties": {"provisioningState": "Succeeded",
        "endpoints": [{"mcp": {"endpoint": {"url": "https://weather.example.io/mcp"}, "transport": "streamableHttp"}}],
        "policies": [{"type": "requestRateLimit", "scope": "resource", "callsPerPeriod": 20, "periodSeconds": 300}]}});
    let gateway = json!({"properties": {"provisioningState": "Active", "gatewayUrl": "https://gw.example"}});
    let app = json!({"properties": {"provisioningState": "Succeeded", "configuration": {"ingress": {"fqdn": "weather.example.io"}}}});
    api.expect(Method::Get, "aigateways/aigw-e7lab-abc123?", 200, gateway.clone())
        .expect(Method::Get, "toolServers/weather?", 200, earlier.clone())
        .expect(Method::Get, "containerApps/e7lab-abc123-weather?", 200, app.clone())
        .expect(Method::Get, "/v1.0/me?", 200, json!({"id": "me1"}))
        .expect(Method::Get, "roleAssignments/", 200, json!({}))
        .expect(Method::Get, "roleAssignments/", 200, json!({}));
    let Inspection::Needed { changes } = super::mcp::McpGateway.inspect(&ctx).await.unwrap() else { panic!("expected Needed") };
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert!(changes[0].contains("Allow 60 calls every 5 minutes") && changes[0].contains("now 20"), "{changes:?}");

    api.expect(Method::Get, "providers/Microsoft.ApiManagement?api-version", 200, json!({"registrationState": "Registered"}))
        .expect(Method::Get, "aigateways/aigw-e7lab-abc123?", 200, gateway)
        .expect(Method::Get, "containerApps/e7lab-abc123-weather?", 200, app)
        .expect(Method::Post, "containerApps/e7lab-abc123-weather/listSecrets", 200, json!({"value": [{"name": "mcp-key", "value": "k1"}]}))
        .expect(Method::Get, "toolServers/weather?", 200, earlier)
        .expect(Method::Put, "toolServers/weather?", 200, json!({"properties": {"provisioningState": "Succeeded"}}))
        .expect(Method::Get, "toolServers/weather?", 200, json!({"properties": {"provisioningState": "Succeeded"}}))
        .expect(Method::Get, "/v1.0/me?", 200, json!({"id": "me1"}))
        .expect(Method::Get, "roleAssignments/", 200, json!({}))
        .expect(Method::Get, "roleAssignments/", 200, json!({}));
    super::mcp::McpGateway.apply(&ctx).await.unwrap();
    let put = api.calls_matching(Method::Put, "toolServers/weather?");
    let sent = put[0].as_ref().unwrap();
    assert_eq!(sent["properties"]["policies"][0]["count"], 60);
    assert_eq!(sent["properties"]["endpoints"][0]["authentication"]["headers"][0]["value"], "k1", "the same key");
    assert!(journal.open_entries("abc123").unwrap().is_empty(), "nothing new to remove");
}

#[tokio::test]
async fn the_gateway_notices_when_the_server_has_a_new_key_or_address() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = mcp_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "mcp-gateway" };
    ctx.set_output("groupId", "g1").unwrap();
    ctx.set_output("mcpGatewayKeyPrint", "oldprint").unwrap();
    api.expect(Method::Get, "aigateways/aigw-e7lab-abc123?", 200, json!({"properties": {"provisioningState": "Active", "gatewayUrl": "https://gw.example"}}))
        .expect(Method::Get, "toolServers/weather?", 200, json!({"properties": {"provisioningState": "Succeeded", "endpoints": [{"mcp": {"endpoint": {"url": "https://old.example.io/mcp"}}}]}}))
        .expect(Method::Get, "containerApps/e7lab-abc123-weather?", 200, json!({"properties": {"provisioningState": "Succeeded", "configuration": {"ingress": {"fqdn": "weather.example.io"}}}}))
        .expect(Method::Post, "containerApps/e7lab-abc123-weather/listSecrets", 200, json!({"value": [{"name": "mcp-key", "value": "k2"}]}))
        .expect(Method::Get, "/v1.0/me?", 200, json!({"id": "me1"}))
        .expect(Method::Get, "roleAssignments/", 200, json!({}))
        .expect(Method::Get, "roleAssignments/", 200, json!({}));
    let Inspection::Needed { changes } = super::mcp::McpGateway.inspect(&ctx).await.unwrap() else { panic!("expected Needed") };
    assert!(changes.iter().any(|c| c.contains("current address https://weather.example.io/mcp")), "{changes:?}");
    assert!(changes.iter().any(|c| c.contains("current key")), "{changes:?}");
    assert!(changes.iter().all(|c| !c.contains("k2")), "the key is never shown");
}

#[tokio::test]
async fn the_agent_tool_reads_the_gateway_and_the_agents_identity_from_azure() {
    // Continued on another computer: no saved endpoint or identity.
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = mcp_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "mcp-agent-tool" };
    api.expect(Method::Get, "aigateways/aigw-e7lab-abc123?", 200, json!({"properties": {"provisioningState": "Active", "gatewayUrl": "https://gw.example"}}))
        .expect(Method::Get, "toolServers/weather?", 200, json!({"properties": {"provisioningState": "Succeeded"}}))
        .expect(Method::Get, "connections/e7lab-abc123-weather-mcp", 404, json!({"error": {"code": "NotFound"}}))
        .expect(Method::Put, "connections/e7lab-abc123-weather-mcp", 200, json!({}))
        .expect(Method::Get, "/agents/", 200, json!({"instance_identity": {"principal_id": "agent-sp-1"}}))
        .expect(Method::Get, "roleAssignments/", 404, json!({"error": {"code": "RoleAssignmentNotFound"}}))
        .expect(Method::Put, "roleAssignments/", 201, json!({}))
        .expect(Method::Post, "/versions?api-version=v1", 200, json!({}))
        .expect(Method::Post, "/endpoint/protocols/openai/conversations", 200, json!({"id": "conv_1"}))
        .expect(Method::Post, "/endpoint/protocols/openai/responses", 200, weather_answer());
    let message = super::mcp::McpAgentTool.apply(&ctx).await.unwrap();
    assert!(message.contains("Weather check passed") && message.contains("7 °C"), "{message}");
    let role = api.calls_matching(Method::Put, "roleAssignments/");
    assert_eq!(role[0].as_ref().unwrap()["properties"]["principalId"], "agent-sp-1");
    assert_eq!(role[0].as_ref().unwrap()["properties"]["principalType"], "ServicePrincipal");
    let version = api.calls_matching(Method::Post, "/versions?api-version=v1");
    assert_eq!(version[0].as_ref().unwrap()["definition"]["tools"][0]["server_url"], "https://gw.example/default/toolservers/weather/mcp");
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 2, "the connection and the role");
}

fn weather_answer() -> serde_json::Value {
    json!({"status": "completed", "output": [
        {"type": "mcp_call", "server_label": "weather", "name": "weather_get_current_weather", "arguments": "{}", "output": "Redmond, Washington, United States at 2026-12-18T10:00 local time: overcast, 7 °C, humidity 88%, wind 9 km/h. Weather data by Open-Meteo.com (CC BY 4.0)."},
        {"type": "message", "content": [{"type": "output_text", "text": "It is 7 °C in Redmond (Open-Meteo)."}]}
    ]})
}

/// The agent tool step with everything already in place, up to the weather check.
fn agent_tool_in_place(api: &FakeApi) {
    api.expect(Method::Get, "aigateways/aigw-e7lab-abc123?", 200, json!({"properties": {"provisioningState": "Active", "gatewayUrl": "https://gw.example"}}))
        .expect(Method::Get, "toolServers/weather?", 200, json!({"properties": {"provisioningState": "Succeeded"}}))
        .expect(Method::Get, "connections/e7lab-abc123-weather-mcp", 200, json!({"properties": {"target": "https://gw.example/default/toolservers/weather/mcp"}}))
        .expect(Method::Get, "/agents/", 200, json!({"instance_identity": {"principal_id": "agent-sp-1"}, "versions": {"latest": {"definition": {"tools": [{"type": "mcp", "server_url": "https://gw.example/default/toolservers/weather/mcp"}]}}}}))
        .expect(Method::Get, "roleAssignments/", 200, json!({}));
}

#[tokio::test]
async fn the_weather_check_waits_for_the_gateway_role_then_says_what_is_still_refused() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = mcp_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "mcp-agent-tool" };
    agent_tool_in_place(&api);
    let Inspection::Needed { changes } = super::mcp::McpAgentTool.inspect(&ctx).await.unwrap() else { panic!("the check has not run yet") };
    assert!(changes.len() == 1 && changes[0].contains("weather once"), "{changes:?}");
    agent_tool_in_place(&api);
    let refused = json!({"output": [{"type": "mcp_list_tools", "server_label": "weather", "error": {"message": "403 Forbidden"}}, {"type": "message", "content": [{"type": "output_text", "text": "I can't."}]}]});
    for _ in 0..7 {
        api.expect(Method::Post, "/conversations", 200, json!({"id": "c"})).expect(Method::Post, "/responses", 200, refused.clone());
    }
    let error = super::mcp::McpAgentTool.apply(&ctx).await.unwrap_err();
    assert!(error.contains("403 Forbidden") && error.contains("Continue hydrating"), "{error}");
    assert_eq!(api.calls_matching(Method::Post, "/responses").len(), 7, "asked again for a few minutes");

    // It passes on a later run, and is not asked again after that.
    agent_tool_in_place(&api);
    api.expect(Method::Post, "/conversations", 200, json!({"id": "c"})).expect(Method::Post, "/responses", 200, weather_answer());
    super::mcp::McpAgentTool.apply(&ctx).await.unwrap();
    agent_tool_in_place(&api);
    let Inspection::Done { evidence } = super::mcp::McpAgentTool.inspect(&ctx).await.unwrap() else { panic!("checked") };
    assert!(evidence.contains("weather check passed"), "{evidence}");
}

#[tokio::test]
async fn a_weather_server_that_cannot_reach_open_meteo_fails_the_check_and_says_where_to_look() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = mcp_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "mcp-agent-tool" };
    agent_tool_in_place(&api);
    // What the agent got from 1.0.24's server: an answer from the tool, but not the weather.
    let unreached = json!({"output": [
        {"type": "mcp_call", "server_label": "weather", "name": "weather_get_current_weather", "arguments": "{\"city\":\"Seattle\"}",
         "output": "Open-Meteo could not be reached: <urlopen error [SSL: CERTIFICATE_VERIFY_FAILED] certificate verify failed: unable to get local issuer certificate (_ssl.c:1006)>"},
        {"type": "message", "content": [{"type": "output_text", "text": "I couldn't retrieve the current weather for Seattle right now."}]}
    ]});
    for _ in 0..7 {
        api.expect(Method::Post, "/conversations", 200, json!({"id": "c"})).expect(Method::Post, "/responses", 200, unreached.clone());
    }
    let error = super::mcp::McpAgentTool.apply(&ctx).await.unwrap_err();
    assert!(error.contains("CERTIFICATE_VERIFY_FAILED") && error.contains("could not reach Open-Meteo") && error.contains("Log stream"), "{error}");
    assert!(!error.contains("30 minutes"), "not a role that is still settling: {error}");
    assert!(ctx.output("mcpWeatherCheck").unwrap().is_none(), "not passed");
}

#[tokio::test]
async fn an_agent_that_cannot_be_asked_does_not_hold_up_hydrate() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = mcp_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "mcp-agent-tool" };
    agent_tool_in_place(&api);
    api.expect(Method::Post, "/conversations", 400, json!({"error": {"code": "BadRequest", "message": "unsupported"}}));
    let message = super::mcp::McpAgentTool.apply(&ctx).await.unwrap();
    assert!(message.contains("could not ask the agent") && message.contains("Lab overview"), "{message}");
    agent_tool_in_place(&api);
    assert!(matches!(super::mcp::McpAgentTool.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
}

#[tokio::test]
async fn the_sample_agent_is_published_for_you_then_again_when_shared_with_the_organization() {
    use super::foundry::{AgentApproval, AgentPublish, PUBLISHED_KEY};
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let mut lab = lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "agent-publish" };
    ctx.set_output("agentIdentityId", "agent-sp-1").unwrap();
    let Inspection::Needed { changes } = AgentPublish.inspect(&ctx).await.unwrap() else { panic!("not published yet") };
    assert!(changes[0].contains("for you"), "{changes:?}");
    api.expect(Method::Get, "/agents/e7lab-abc123-helpdesk?api-version=v1", 200, json!({"instance_identity": {"principal_id": "agent-sp-1"}}))
        .expect(Method::Post, "/agents/e7lab-abc123-helpdesk/microsoft365/publish?api-version=v1", 400, json!({"error": {"code": "BadRequest", "message": "The version already exists."}}))
        .expect(Method::Post, "/microsoft365/publish", 200, json!({"titleId": "T_1"}));
    let message = AgentPublish.apply(&ctx).await.unwrap();
    assert!(message.contains("Your agents") && message.contains("E7 Lab helpdesk abc123"), "{message}");
    let sent = api.calls_matching(Method::Post, "/microsoft365/publish");
    assert_eq!(sent[1].as_ref().unwrap()["publishScope"], "Shared");
    assert_ne!(sent[0].as_ref().unwrap()["appVersion"], sent[1].as_ref().unwrap()["appVersion"], "a version Microsoft has seen is not sent again");
    assert!(journal.output("abc123", PUBLISHED_KEY).unwrap().unwrap().starts_with("Shared|agent-sp-1|T_1|1."));
    let Inspection::Done { evidence } = AgentPublish.inspect(&ctx).await.unwrap() else { panic!("published") };
    assert!(evidence.contains("for you"), "{evidence}");
    let reminders = journal.open_entries("abc123").unwrap();
    assert!(matches!(&reminders[0].change, Change::Manual { undo_hint, .. } if undo_hint.contains("no way for an app to take a published agent back")));
    // Not chosen: the approval step has nothing to do.
    let approval = StepCtx { step_id: "agent-approval", ..ctx };
    assert!(matches!(AgentApproval.inspect(&approval).await.unwrap(), Inspection::Done { .. }));

    lab.options.agent_org_share = true;
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "agent-publish" };
    let Inspection::Needed { changes } = AgentPublish.inspect(&ctx).await.unwrap() else { panic!("shared with the organization now") };
    assert!(changes[0].contains("everyone in your organization"), "{changes:?}");
    api.expect(Method::Get, "/agents/e7lab-abc123-helpdesk?api-version=v1", 200, json!({"instance_identity": {"principal_id": "agent-sp-1"}}))
        .expect(Method::Post, "/microsoft365/publish", 200, json!({"titleId": "T_1"}));
    assert!(AgentPublish.apply(&ctx).await.unwrap().contains("approval"));
    assert_eq!(api.calls_matching(Method::Post, "/microsoft365/publish")[2].as_ref().unwrap()["publishScope"], "Tenant");
    let approval = StepCtx { step_id: "agent-approval", ..ctx };
    let Inspection::Needed { changes } = AgentApproval.inspect(&approval).await.unwrap() else { panic!("waits for your approval") };
    assert!(changes[0].contains("Agents > Requests"), "{changes:?}");
    // A new agent (new identity) is published again.
    ctx.set_output("agentIdentityId", "agent-sp-2").unwrap();
    assert!(matches!(AgentPublish.inspect(&ctx).await.unwrap(), Inspection::Needed { changes } if changes[0].contains("made again")));
}

#[tokio::test]
async fn a_refused_publish_names_the_role_and_how_to_publish_by_hand() {
    use super::foundry::AgentPublish;
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "agent-publish" };
    api.expect(Method::Get, "/agents/e7lab-abc123-helpdesk?api-version=v1", 200, json!({"instance_identity": {"principal_id": "agent-sp-1"}}))
        .expect(Method::Post, "/microsoft365/publish", 403, json!({"error": {"code": "PermissionDenied"}}));
    let error = AgentPublish.apply(&ctx).await.unwrap_err();
    assert!(error.contains("Foundry User") && error.contains("Publish > Microsoft 365 Copilot and Teams"), "{error}");
    assert!(journal.open_entries("abc123").unwrap().is_empty(), "nothing published, nothing to remind about");
    api.expect(Method::Get, "/agents/e7lab-abc123-helpdesk?api-version=v1", 404, json!({}));
    assert!(AgentPublish.apply(&ctx).await.unwrap_err().contains("not there yet"));
}

#[tokio::test]
async fn turning_the_option_off_says_what_an_earlier_run_left() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let on = mcp_lab();
    let ctx = StepCtx { lab: &on, api: &api, journal: &journal, step_id: "mcp-server" };
    ctx.record(Change::Created {
        label: "Weather MCP server e7lab-abc123-weather".into(),
        delete_url: format!("{}/providers/Microsoft.App/containerApps/e7lab-abc123-weather?api-version=2024-03-01", on.rg_url()),
        purge_url: None,
    })
    .unwrap();
    let off = lab();
    let ctx = StepCtx { lab: &off, api: &api, journal: &journal, step_id: "mcp-server" };
    let Inspection::Done { evidence } = super::mcp::McpServer.inspect(&ctx).await.unwrap() else { panic!("expected Done") };
    assert!(evidence.contains("still in the lab") && evidence.contains("Dehydrate"), "{evidence}");
    assert!(api.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_persona_that_still_holds_an_admin_role_is_released_and_deleted() {
    let api = FakeApi::lenient();
    let user = "https://graph.microsoft.com/v1.0/users/u1";
    api.expect(Method::Delete, "/v1.0/users/u1", 403, json!({"error": {"code": "Authorization_RequestDenied", "message": "Insufficient privileges to complete the operation."}}))
        .expect(Method::Get, "roleAssignments?$filter=principalId%20eq%20'u1'", 200, json!({"value": [{"id": "ra1", "roleDefinitionId": "role-secadmin", "directoryScopeId": "/"}]}))
        .expect(Method::Post, "roleAssignmentScheduleRequests", 201, json!({"id": "req1"}))
        .expect(Method::Delete, "/v1.0/users/u1", 204, json!(null))
        .expect(Method::Delete, "deletedItems/u1", 204, json!(null));
    super::remove_object(&api, user, Some("https://graph.microsoft.com/v1.0/directory/deletedItems/u1")).await.unwrap();
    let removed = api.calls_matching(Method::Post, "roleAssignmentScheduleRequests");
    assert_eq!(removed.len(), 1);
    let body = removed[0].clone().unwrap();
    assert_eq!(body["action"], "adminRemove");
    assert_eq!(body["principalId"], "u1");
    assert_eq!(body["roleDefinitionId"], "role-secadmin");
    assert_eq!(api.calls_matching(Method::Delete, "/v1.0/users/u1").len(), 2);

    // A refusal for something else is not answered by taking roles off.
    let api = FakeApi::lenient();
    api.expect(Method::Delete, "/v1.0/groups/g1", 403, json!({"error": {"message": "Insufficient privileges"}})).expect(Method::Get, "/v1.0/groups/g1", 200, json!({"id": "g1"}));
    assert!(super::remove_object(&api, "https://graph.microsoft.com/v1.0/groups/g1", None).await.is_err());
    assert!(api.calls_matching(Method::Get, "roleAssignments").is_empty());
    // A persona with no roles left keeps the original refusal.
    let api = FakeApi::lenient();
    api.expect(Method::Delete, "/v1.0/users/u2", 403, json!({"error": {"message": "Insufficient privileges"}})).expect(Method::Get, "roleAssignments", 200, json!({"value": []}));
    let error = super::remove_object(&api, "https://graph.microsoft.com/v1.0/users/u2", None).await.unwrap_err();
    assert!(error.contains("403"), "{error}");
}

#[tokio::test]
async fn a_kept_policy_no_longer_targets_the_deleted_lab_group() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let tap = "https://graph.microsoft.com/beta/policies/authenticationMethodsPolicy/authenticationMethodConfigurations/TemporaryAccessPass";
    journal.set_output("abc123", "groupId", "g1").unwrap();
    journal.record("abc123", "lab-group", &Change::Created { label: "Group LAB-E7-abc123".into(), delete_url: "https://graph.microsoft.com/v1.0/groups/g1".into(), purge_url: None }).unwrap();
    journal
        .record("abc123", "tap-policy", &Change::Patched {
            label: "TAP policy".into(), url: tap.into(), restore_method: "PATCH".into(),
            prior: json!({"state": "enabled", "includeTargets": [{"id": "helpdesk"}]}),
            applied: json!({"@odata.type": "#microsoft.graph.temporaryAccessPassAuthenticationMethodConfiguration", "state": "enabled", "includeTargets": [{"id": "helpdesk"}, {"id": "g1"}]}),
            compare_keys: vec!["state".into()],
        })
        .unwrap();
    api.expect(Method::Get, "TemporaryAccessPass", 200, json!({"state": "enabled", "includeTargets": [{"id": "helpdesk"}, {"id": "g1"}]}))
        .expect(Method::Patch, "TemporaryAccessPass", 204, json!(null))
        .expect(Method::Delete, "/groups/g1", 204, json!(null));
    let report = dehydrate(&lab(), &api, &journal, &["tap-policy".to_owned()], |_| {}).await.unwrap();
    let patches = api.calls_matching(Method::Patch, "TemporaryAccessPass");
    assert_eq!(patches.len(), 1);
    assert_eq!(patches[0].clone().unwrap()["includeTargets"], json!([{"id": "helpdesk"}]));
    assert!(report.residuals.iter().any(|r| r.label == "TAP policy" && r.reason.starts_with("Kept: you chose")));
}

#[tokio::test]
async fn an_object_already_deleted_and_purged_is_not_waited_for() {
    let api = FakeApi::lenient();
    super::remove_object(&api, "https://graph.microsoft.com/v1.0/users/u3", Some("https://graph.microsoft.com/v1.0/directory/deletedItems/u3")).await.unwrap();
    // One delete (404), one read of the recycle bin (404): no purge retries.
    assert_eq!(api.calls.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn the_labs_own_deleted_foundry_account_is_purged_after_dehydrate() {
    let journal = Journal::in_memory().unwrap();
    let api = FakeApi::lenient();
    let sub = lab().subscription_id;
    api.expect(Method::Get, "deletedAccounts", 200, json!({"value": [
        {"id": format!("/subscriptions/{sub}/providers/Microsoft.CognitiveServices/locations/eastus2/resourceGroups/rg-e7lab-abc123/deletedAccounts/aif-e7lab-abc123"), "name": "aif-e7lab-abc123", "tags": {"e7lab": "abc123"}},
        {"id": format!("/subscriptions/{sub}/providers/Microsoft.CognitiveServices/locations/eastus2/resourceGroups/rg-team/deletedAccounts/aif-e7lab-abc123x"), "name": "aif-e7lab-abc123x"}
    ]}));
    let found = super::sweep::find(&lab(), &api, &journal).await.unwrap().leftovers;
    let own = found.iter().find(|l| l.name == "aif-e7lab-abc123").unwrap();
    assert!(own.delete_url.as_deref().is_some_and(|u| u.contains("/resourceGroups/rg-e7lab-abc123/deletedAccounts/aif-e7lab-abc123?")));
    let other = found.iter().find(|l| l.name == "aif-e7lab-abc123x").unwrap();
    assert!(other.delete_url.is_none(), "not the lab's exact name and group: only listed");
}

#[tokio::test]
async fn the_sweep_finds_the_devices_of_a_rebuilt_vm_with_another_name() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, "v1.0/devices?$filter=startswith(displayName,'e7lab-abc123')", 200, json!({"value": [
            {"id": "e1", "displayName": "e7lab-abc123"},
            {"id": "e2", "displayName": "e7lab-abc123-2"},
            {"id": "e3", "displayName": "e7lab-abc123-old"}]}))
        .expect(Method::Get, "deviceName eq 'e7lab-abc123'&", 200, json!({"value": []}))
        .expect(Method::Get, "deviceName eq 'e7lab-abc123-2'", 200, json!({"value": [{"id": "m2", "deviceName": "e7lab-abc123-2"}]}));
    let found = super::sweep::find(&lab(), &api, &journal).await.unwrap().leftovers;
    let names: Vec<(&str, &str)> = found.iter().map(|l| (l.kind.as_str(), l.name.as_str())).collect();
    assert!(names.contains(&("Entra device", "e7lab-abc123")), "{names:?}");
    assert!(names.contains(&("Entra device", "e7lab-abc123-2")), "{names:?}");
    assert!(names.contains(&("Intune device record", "e7lab-abc123-2")), "{names:?}");
    assert!(!names.iter().any(|(_, n)| *n == "e7lab-abc123-old"), "a name the app never gives is not the lab's: {names:?}");
}

#[tokio::test]
async fn the_owner_this_lab_gave_you_on_another_computer_is_recorded_here_for_dehydrate() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let name = super::steps::role_assignment_name("abc123", "me1", "8e3af657-a8ff-443c-a75c-2fe8c4bcb635");
    api.expect(Method::Get, "roleAssignments", 200, json!({"value": [{"name": name, "properties": {"scope": "/subscriptions/22222222-2222-2222-2222-222222222222", "roleDefinitionId": "/providers/x/roleDefinitions/8e3af657-a8ff-443c-a75c-2fe8c4bcb635"}}]}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "operator-roles" };
    assert!(steps::OperatorRoles::owns_subscription(&ctx, "me1").await.unwrap());
    let entries = journal.open_entries("abc123").unwrap();
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert!(matches!(&entries[0].change, Change::Created { delete_url, .. } if delete_url.contains(&name)));
    // A second read records nothing more, and Dehydrate offers it as a tenant-wide change.
    api.expect(Method::Get, "roleAssignments", 200, json!({"value": [{"name": name, "properties": {"scope": "/subscriptions/22222222-2222-2222-2222-222222222222", "roleDefinitionId": "/providers/x/roleDefinitions/8e3af657-a8ff-443c-a75c-2fe8c4bcb635"}}]}));
    steps::OperatorRoles::owns_subscription(&ctx, "me1").await.unwrap();
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1);
    let items = crate::engine::tenant_wide_items(&journal, "abc123", &steps::catalog()).unwrap();
    assert!(items.iter().any(|i| i.step_id == "operator-roles" && !i.default_undo), "{items:?}");
    // Owner held some other way is never recorded as the lab's.
    let other = Journal::in_memory().unwrap();
    api.expect(Method::Get, "roleAssignments", 200, json!({"value": [{"name": "someone-elses", "properties": {"scope": "/subscriptions/22222222-2222-2222-2222-222222222222", "roleDefinitionId": "/providers/x/roleDefinitions/8e3af657-a8ff-443c-a75c-2fe8c4bcb635"}}]}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &other, step_id: "operator-roles" };
    assert!(steps::OperatorRoles::owns_subscription(&ctx, "me1").await.unwrap());
    assert!(other.open_entries("abc123").unwrap().is_empty());
}

#[tokio::test]
async fn your_owner_and_admin_roles_are_undone_after_everything_else() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let owner = "https://management.azure.com/subscriptions/22222222-2222-2222-2222-222222222222/providers/Microsoft.Authorization/roleAssignments/o1?api-version=2022-04-01";
    let rg = "https://management.azure.com/subscriptions/22222222-2222-2222-2222-222222222222/resourceGroups/rg-e7lab-abc123?api-version=2021-04-01";
    journal.record("abc123", "resource-group", &Change::Created { label: "RG".into(), delete_url: rg.into(), purge_url: None }).unwrap();
    // Recorded after the resource group (adopted from another computer): still undone last.
    journal.record("abc123", "operator-roles", &Change::Created { label: "Owner on the lab subscription for you (operator)".into(), delete_url: owner.into(), purge_url: None }).unwrap();
    api.expect(Method::Delete, "resourceGroups/rg-e7lab-abc123", 200, json!({}))
        .expect(Method::Delete, "roleAssignments/o1", 200, json!({}));
    let report = crate::engine::dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    let deletes: Vec<String> = api.calls.lock().unwrap().iter().filter(|(m, _, _)| *m == Method::Delete).map(|(_, u, _)| u.clone()).collect();
    let rg_at = deletes.iter().position(|u| u.contains("rg-e7lab-abc123")).expect("resource group deleted");
    let owner_at = deletes.iter().position(|u| u.contains("roleAssignments/o1")).expect("owner deleted");
    assert!(rg_at < owner_at, "Owner goes last: {deletes:?} {report:?}");
}

#[tokio::test]
async fn roles_this_lab_gave_on_the_subscription_are_found_by_their_names() {
    use super::perception::AZ_READER;
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let sub = "/subscriptions/22222222-2222-2222-2222-222222222222";
    let owner = "8e3af657-a8ff-443c-a75c-2fe8c4bcb635";
    let mine = super::steps::role_assignment_name("abc123", "me1", owner);
    let recon = super::steps::role_assignment_name("abc123", "id-recon", AZ_READER);
    let other_lab = super::steps::role_assignment_name("xyz789", "me1", owner);
    let assignment = |name: &str, principal: &str, role: &str, scope: &str| json!({"name": name, "properties": {"principalId": principal, "roleDefinitionId": format!("{sub}/providers/Microsoft.Authorization/roleDefinitions/{role}"), "scope": scope}});
    api.expect(Method::Get, "roleAssignments?api-version=2022-04-01&$filter=atScope()", 200, json!({"value": [
        assignment(&mine, "me1", owner, sub),
        assignment(&recon, "id-recon", AZ_READER, sub),
        assignment(&other_lab, "me1", owner, sub),
        assignment("someone-elses", "me1", owner, sub),
        assignment(&mine, "me1", owner, "/providers/Microsoft.Management/managementGroups/root"),
    ]}));
    let adopted = crate::engine::adopt_lab_grants(&lab(), &api, &journal).await.unwrap();
    assert_eq!(adopted, 2);
    let entries = journal.open_entries("abc123").unwrap();
    assert!(entries.iter().any(|e| e.step_id == "operator-roles" && matches!(&e.change, Change::Created { delete_url, .. } if delete_url.contains(&mine))), "{entries:?}");
    assert!(entries.iter().any(|e| e.step_id == "perception-agents" && matches!(&e.change, Change::Created { delete_url, .. } if delete_url.contains(&recon))), "{entries:?}");
    let items = crate::engine::tenant_wide_items(&journal, "abc123", &steps::catalog()).unwrap();
    assert!(items.iter().all(|i| !i.default_undo), "both are offered, left as is by default: {items:?}");
    // Read again: nothing recorded twice.
    api.expect(Method::Get, "roleAssignments?api-version=2022-04-01&$filter=atScope()", 200, json!({"value": [assignment(&mine, "me1", owner, sub)]}));
    assert_eq!(crate::engine::adopt_lab_grants(&lab(), &api, &journal).await.unwrap(), 0);
}

#[tokio::test]
async fn dehydrate_never_deletes_or_strips_a_user_without_this_labs_marker() {
    // An interrupted persona create, and a user with that name that belongs
    // to another lab: it is reported, not deleted.
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal
        .record("abc123", "personas", &Change::Pending {
            label: "User lab-user1@contoso.onmicrosoft.com".into(),
            find_url: "https://graph.microsoft.com/v1.0/users/lab-user1%40contoso.onmicrosoft.com?$select=id".into(),
            name_field: None,
            name: None,
            delete_url: "https://graph.microsoft.com/v1.0/users/{id}".into(),
            purge_url: Some("https://graph.microsoft.com/v1.0/directory/deletedItems/{id}".into()),
        })
        .unwrap();
    api.expect(Method::Get, "users/lab-user1%40", 200, json!({"id": "u9"}))
        .expect(Method::Get, "users/u9?$select=employeeType", 200, json!({"id": "u9", "employeeType": "E7 Lab zzz999"}));
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert!(api.calls_matching(Method::Delete, "users/u9").is_empty());
    assert!(report.residuals.iter().any(|r| r.reason.contains("does not carry this lab's marker")), "{report:?}");

    // The same name with this lab's marker is deleted.
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal
        .record("abc123", "personas", &Change::Pending {
            label: "User lab-user1@contoso.onmicrosoft.com".into(),
            find_url: "https://graph.microsoft.com/v1.0/users/lab-user1%40contoso.onmicrosoft.com?$select=id".into(),
            name_field: None,
            name: None,
            delete_url: "https://graph.microsoft.com/v1.0/users/{id}".into(),
            purge_url: Some("https://graph.microsoft.com/v1.0/directory/deletedItems/{id}".into()),
        })
        .unwrap();
    api.expect(Method::Get, "users/lab-user1%40", 200, json!({"id": "u8"}))
        .expect(Method::Get, "users/u8?$select=employeeType", 200, json!({"id": "u8", "employeeType": "E7 Lab abc123"}))
        .expect(Method::Delete, "/v1.0/users/u8", 204, json!(null))
        .expect(Method::Delete, "deletedItems/u8", 204, json!(null));
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(api.calls_matching(Method::Delete, "/v1.0/users/u8").len(), 1, "{report:?}");
    assert_eq!(report.removed.len(), 1, "{report:?}");

    // A refused delete of a recorded user that carries another lab's marker keeps its roles.
    let api = FakeApi::lenient();
    let change = Change::Created { label: "User x".into(), delete_url: "https://graph.microsoft.com/v1.0/users/u7".into(), purge_url: None };
    api.expect(Method::Delete, "/v1.0/users/u7", 403, json!({"error": {"code": "Authorization_RequestDenied", "message": "Insufficient privileges to complete the operation."}}))
        .expect(Method::Get, "users/u7?$select=employeeType", 200, json!({"id": "u7", "employeeType": "E7 Lab zzz999"}));
    let error = super::undo(&api, Some("abc123"), &change, false).await.unwrap_err();
    assert!(error.contains("carries another marker"), "{error}");
    assert!(api.calls_matching(Method::Get, "roleAssignments").is_empty());
    assert!(api.calls_matching(Method::Post, "roleAssignmentScheduleRequests").is_empty());

    // A recorded persona made before the marker existed is still released and deleted.
    let api = FakeApi::lenient();
    api.expect(Method::Delete, "/v1.0/users/u7", 403, json!({"error": {"code": "Authorization_RequestDenied", "message": "Insufficient privileges to complete the operation."}}))
        .expect(Method::Get, "users/u7?$select=employeeType", 200, json!({"id": "u7", "employeeType": ""}))
        .expect(Method::Get, "roleAssignments?$filter=principalId%20eq%20'u7'", 200, json!({"value": [{"id": "ra1", "roleDefinitionId": "role-secadmin", "directoryScopeId": "/"}]}))
        .expect(Method::Post, "roleAssignmentScheduleRequests", 201, json!({"id": "req1"}))
        .expect(Method::Delete, "/v1.0/users/u7", 204, json!(null));
    assert!(matches!(super::undo(&api, Some("abc123"), &change, false).await, Ok(super::UndoOutcome::Removed)));
}

#[test]
fn remove_the_tenant_setup_waits_for_a_clean_dehydrate() {
    use super::{not_removed, DehydrateReport, Residual};
    let residual = |label: &str, reason: &str, portal: Option<&str>| Residual { label: label.into(), reason: reason.into(), portal_url: portal.map(str::to_owned) };
    let report = DehydrateReport {
        removed: vec![],
        residuals: vec![
            residual("TAP", "Kept: you chose to leave it.", None),
            residual("Agent 365", "Tenant-wide; usually left on.", Some("https://admin.cloud.microsoft/")),
            residual("Billing check: could not check (x)", "Could not check", None),
            residual("Group", "Forbidden (403)", None),
            residual("Device", super::DEVICE_DELETE_REFUSED, Some("https://entra.microsoft.com/")),
        ],
    };
    assert_eq!(not_removed(&report), 2);
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", super::NOT_REMOVED_KEY, "2").unwrap();
    assert!(crate::refuse_if_not_clean(&journal, "abc123").unwrap_err().contains("not clean: 2 item(s)"));
    journal.set_output("abc123", super::NOT_REMOVED_KEY, "0").unwrap();
    assert!(crate::refuse_if_not_clean(&journal, "abc123").is_ok());
}

#[tokio::test]
async fn grants_without_a_mark_go_on_the_labs_list_in_the_tenant() {
    let graph = crate::api::GRAPH;
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "groupId", "g1").unwrap();
    journal.record("abc123", "operator-roles", &Change::RoleAssigned { label: "Security Administrator for you (operator)".into(), principal_id: "me1".into(), role_definition_id: "role-sec".into() }).unwrap();
    journal.record("abc123", "perception-agents", &Change::Created { label: "Microsoft Graph User.Read.All for Perception's Recon Agent".into(), delete_url: format!("{graph}/v1.0/servicePrincipals/sp-recon/appRoleAssignments/ara1"), purge_url: None }).unwrap();
    journal.record("abc123", "perception-agents", &Change::Created { label: "Entra Security Reader for Perception's Risk Reduction Agent".into(), delete_url: format!("{graph}/v1.0/roleManagement/directory/roleAssignments/dra1"), purge_url: None }).unwrap();
    // An Azure role has a lab-made name already: it is not listed.
    journal.record("abc123", "perception-agents", &Change::Created { label: "Reader".into(), delete_url: "https://management.azure.com/subscriptions/s/providers/Microsoft.Authorization/roleAssignments/x?api-version=2022-04-01".into(), purge_url: None }).unwrap();
    let keys: Vec<String> = journal.open_entries("abc123").unwrap().iter().filter_map(super::ledger::key_of).collect();
    assert_eq!(keys, vec!["o:role-sec:me1", "a:ara1", "d:dra1"]);

    // First time (or a rebuilt group): no list yet, so it is made, with no
    // change tried first on a list that is not there (a 404 in the log).
    let api = FakeApi::new();
    api.expect(Method::Get, "groups/g1/extensions/com.e7labhydrator.grants", 404, json!({"error": {"code": "Request_ResourceNotFound"}}))
        .expect(Method::Post, "groups/g1/extensions", 201, json!({}));
    assert_eq!(super::ledger::remember("abc123", &api, &journal).await.unwrap(), None);
    let made = api.calls_matching(Method::Post, "groups/g1/extensions")[0].clone().unwrap();
    assert_eq!(made["made"], "o:role-sec:me1 a:ara1 d:dra1");
    assert_eq!(made["extensionName"], "com.e7labhydrator.grants");

    // This computer's grants first, then another computer's, also those this
    // computer undid: another computer may have given the same again since.
    let undone = journal.record("abc123", "perception-agents", &Change::Created { label: "old".into(), delete_url: format!("{graph}/v1.0/servicePrincipals/sp-old/appRoleAssignments/ara-old"), purge_url: None }).unwrap();
    journal.mark_undone(undone).unwrap();
    let undone = journal.record("abc123", "operator-roles", &Change::RoleAssigned { label: "AI Administrator for you (operator)".into(), principal_id: "me1".into(), role_definition_id: "role-ai".into() }).unwrap();
    journal.mark_undone(undone).unwrap();
    let api = FakeApi::new();
    api.expect(Method::Get, "extensions/com.e7labhydrator.grants", 200, json!({"made": "a:ara9 a:ara-old o:role-ai:me1 d:dra1"}))
        .expect(Method::Patch, "extensions/com.e7labhydrator.grants", 204, json!({}));
    super::ledger::remember("abc123", &api, &journal).await.unwrap();
    let patched = api.calls_matching(Method::Patch, "extensions/com.e7labhydrator.grants")[0].clone().unwrap();
    assert_eq!(patched["made"], "o:role-sec:me1 a:ara1 d:dra1 a:ara9 a:ara-old o:role-ai:me1");

    // Nothing new: nothing written.
    let api = FakeApi::new();
    api.expect(Method::Get, "extensions/com.e7labhydrator.grants", 200, json!({"made": "o:role-sec:me1 a:ara1 d:dra1 a:ara9 a:ara-old o:role-ai:me1"}));
    super::ledger::remember("abc123", &api, &journal).await.unwrap();
    assert!(api.calls_matching(Method::Patch, "").is_empty());

    // A list too long for one extension keeps whole entries and says how many did not fit.
    let crowded: Vec<String> = (0..40).map(|i| format!("a:{i:0>43}")).collect();
    let api = FakeApi::new();
    api.expect(Method::Get, "extensions/com.e7labhydrator.grants", 200, json!({"made": crowded.join(" ")}))
        .expect(Method::Patch, "extensions/com.e7labhydrator.grants", 204, json!({}));
    let note = super::ledger::remember("abc123", &api, &journal).await.unwrap().expect("a note");
    let written = api.calls_matching(Method::Patch, "extensions/com.e7labhydrator.grants")[0].clone().unwrap();
    let written = written["made"].as_str().unwrap();
    assert!(written.len() <= 1800 && written.starts_with("o:role-sec:me1 a:ara1 d:dra1 "), "{written}");
    assert!(written.split(' ').all(|k| ["o:role-sec:me1", "a:ara1", "d:dra1"].contains(&k) || crowded.iter().any(|c| c == k)), "whole entries only: {written}");
    assert!(note.contains("did not fit"), "{note}");
}

/// The tenant as another computer sees it: the lab group with its list,
/// Perception's agents and the grants that exist now.
fn tenant_with_listed_grants(api: &FakeApi, list: &str) {
    api.expect(Method::Get, "groups?$filter=displayName%20eq%20'LAB-E7-abc123'", 200, json!({"value": [{"id": "g1", "description": super::sweep::group_marker("abc123")}]}))
        .expect(Method::Get, "extensions/com.e7labhydrator.grants", 200, json!({"made": list}))
        .expect(Method::Get, "microsoft.graph.agentIdentity", 200, json!({"value": [
            {"id": "id-recon", "displayName": "Recon Agent"},
            {"id": "id-risk", "displayName": "Risk Reduction Agent"}
        ]}))
        .expect(Method::Get, "microsoft.graph.agentUser", 200, json!({"value": []}))
        .expect(Method::Get, "servicePrincipals(appId=", 200, json!({"id": "graph-sp", "appRoles": [{"value": "User.Read.All", "id": "app-user-read"}, {"value": "Directory.ReadWrite.All", "id": "app-dir-write"}]}));
}

#[tokio::test]
async fn dehydrate_on_another_computer_finds_your_directory_roles_and_the_agents_graph_permissions() {
    let graph = crate::api::GRAPH;
    let api = FakeApi::lenient();
    // This computer never ran the lab: no group id, no record.
    let journal = Journal::in_memory().unwrap();
    tenant_with_listed_grants(&api, "o:role-sec:me1 o:role-gone:me1 a:ara1 a:ara-gone d:dra1 d:dra-gone");
    api.expect(Method::Get, "roleDefinitions/role-sec", 200, json!({"displayName": "Security Administrator"}))
        .expect(Method::Get, "roleAssignmentSchedules?$filter=principalId%20eq%20'me1'%20and%20roleDefinitionId%20eq%20'role-sec'", 200, json!({"value": [{"id": "s1", "createdUsing": "req1"}]}))
        .expect(Method::Get, "roleAssignmentScheduleRequests/req1", 200, json!({"id": "req1", "justification": "E7 lab abc123 operator"}))
        .expect(Method::Get, "/me?$select=id", 200, json!({"id": "me1"}))
        .expect(Method::Get, "roleDefinitions/role-gone", 200, json!({"displayName": "AI Administrator"}))
        .expect(Method::Get, "roleAssignmentSchedules?$filter=principalId%20eq%20'me1'%20and%20roleDefinitionId%20eq%20'role-gone'", 200, json!({"value": []}))
        .expect(Method::Get, "servicePrincipals/id-recon/appRoleAssignments", 200, json!({"value": [{"id": "ara1", "appRoleId": "app-user-read", "resourceId": "graph-sp"}]}))
        .expect(Method::Get, "roleAssignments?$filter=principalId%20eq%20'id-risk'", 200, json!({"value": [{"id": "dra1", "roleDefinitionId": super::perception::ENTRA_SECURITY_READER, "principalId": "id-risk"}]}));
    let found = super::ledger::adopt(&lab(), &api, &journal).await.unwrap();
    assert_eq!(found.count, 3, "the stale entries are skipped: {found:?}");
    assert!(found.unchecked.is_empty(), "{found:?}");
    assert_eq!(api.calls_matching(Method::Get, "servicePrincipals/id-recon/appRoleAssignments").len(), 1, "each agent's permissions are read once");
    let entries = journal.open_entries("abc123").unwrap();
    assert!(entries.iter().any(|e| e.step_id == "operator-roles" && matches!(&e.change, Change::RoleAssigned { label, principal_id, role_definition_id } if label == "Security Administrator for you (operator)" && principal_id == "me1" && role_definition_id == "role-sec")), "{entries:?}");
    assert!(entries.iter().any(|e| e.step_id == "perception-agents" && matches!(&e.change, Change::Created { label, delete_url, .. } if label == "Microsoft Graph User.Read.All for Perception's Recon Agent" && *delete_url == format!("{graph}/v1.0/servicePrincipals/id-recon/appRoleAssignments/ara1"))), "{entries:?}");
    assert!(entries.iter().any(|e| e.step_id == "perception-agents" && matches!(&e.change, Change::Created { label, delete_url, .. } if label == "Entra Security Reader for Perception's Risk Reduction Agent" && *delete_url == format!("{graph}/v1.0/roleManagement/directory/roleAssignments/dra1"))), "{entries:?}");
    // What it recorded reads back as the same keys, so it is never recorded twice.
    let keys: Vec<String> = entries.iter().filter_map(super::ledger::key_of).collect();
    assert_eq!(keys, vec!["o:role-sec:me1", "a:ara1", "d:dra1"]);
    // Both are offered at Dehydrate, left as is unless you choose Undo, with what Undo removes.
    let items = crate::engine::tenant_wide_items(&journal, "abc123", &steps::catalog()).unwrap();
    assert!(items.iter().any(|i| i.step_id == "operator-roles") && items.iter().any(|i| i.step_id == "perception-agents"), "{items:?}");
    assert!(items.iter().all(|i| !i.default_undo), "{items:?}");
}

#[tokio::test]
async fn a_listed_grant_that_is_not_the_labs_is_never_recorded() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    // Global Administrator (not a role the lab gives), Security Administrator
    // you held before (its PIM request has another note), a Graph permission
    // the lab never gives, one held by something that is not a Perception
    // agent, and a directory role of the right agent but another role.
    tenant_with_listed_grants(&api, "o:role-ga:me1 o:role-sec:me1 a:ara-write a:ara-other d:dra-admin");
    api.expect(Method::Get, "roleDefinitions/role-ga", 200, json!({"displayName": "Global Administrator"}))
        .expect(Method::Get, "roleDefinitions/role-sec", 200, json!({"displayName": "Security Administrator"}))
        .expect(Method::Get, "roleAssignmentSchedules?$filter=principalId%20eq%20'me1'%20and%20roleDefinitionId%20eq%20'role-sec'", 200, json!({"value": [{"id": "s1", "createdUsing": "req-own"}]}))
        .expect(Method::Get, "roleAssignmentScheduleRequests/req-own", 200, json!({"id": "req-own", "justification": "Needed for incident work"}))
        .expect(Method::Get, "servicePrincipals/id-recon/appRoleAssignments", 200, json!({"value": [{"id": "ara-write", "appRoleId": "app-dir-write", "resourceId": "graph-sp"}]}))
        .expect(Method::Get, "roleAssignments?$filter=principalId%20eq%20'id-risk'", 200, json!({"value": [{"id": "dra-admin", "roleDefinitionId": "62e90394-69f5-4237-9190-012177145e10", "principalId": "id-risk"}]}));
    let found = super::ledger::adopt(&lab(), &api, &journal).await.unwrap();
    assert_eq!(found.count, 0, "{found:?}");
    assert!(journal.open_entries("abc123").unwrap().is_empty());
    assert!(api.calls_matching(Method::Get, "servicePrincipals/sp-other").is_empty(), "only Perception's agents are read");
}

#[tokio::test]
async fn a_grant_that_cannot_be_checked_is_reported_and_the_rest_go_on() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    tenant_with_listed_grants(&api, "o:role-sec:me1 a:ara1 d:dra1");
    api.expect(Method::Get, "roleDefinitions/role-sec", 503, json!({"error": {"code": "ServiceUnavailable", "message": "try later"}}))
        .expect(Method::Get, "servicePrincipals/id-recon/appRoleAssignments", 200, json!({"value": [{"id": "ara1", "appRoleId": "app-user-read", "resourceId": "graph-sp"}]}))
        .expect(Method::Get, "roleAssignments?$filter=principalId%20eq%20'id-risk'", 200, json!({"value": [{"id": "dra1", "roleDefinitionId": super::perception::ENTRA_SECURITY_READER, "principalId": "id-risk"}]}));
    let found = super::ledger::adopt(&lab(), &api, &journal).await.unwrap();
    assert_eq!(found.count, 2, "{found:?}");
    assert_eq!(found.unchecked.len(), 1, "{found:?}");
    // Dehydrate then reports it, and the result is Not confirmed clean, not Clean.
    let residual = super::unchecked_grants("Could not check a directory role");
    assert!(residual.label.starts_with(super::UNCHECKED));
    assert_eq!(super::not_removed(&super::DehydrateReport { removed: vec![], residuals: vec![residual.clone()] }), 0, "it does not hold back Remove the tenant setup");
    let value = serde_json::to_value(super::DehydrateReport { removed: vec![], residuals: vec![residual] }).unwrap();
    let err = crate::cli::headlines("dehydrate", &value).unwrap_err();
    assert!(err.contains("Could not check every grant"), "{err}");

    // The grant not checked is kept on this computer, also after a full
    // dehydration removed the group and its list, and checked again next time.
    assert_eq!(journal.output("abc123", crate::engine::journal::GRANTS_TO_CHECK).unwrap().as_deref(), Some("o:role-sec:me1"));
    journal.reset_lab("abc123").unwrap();
    assert_eq!(journal.output("abc123", crate::engine::journal::GRANTS_TO_CHECK).unwrap().as_deref(), Some("o:role-sec:me1"));
    let api = FakeApi::lenient();
    api.expect(Method::Get, "groups?$filter=displayName%20eq%20'LAB-E7-abc123'", 200, json!({"value": []}))
        .expect(Method::Get, "roleDefinitions/role-sec", 200, json!({"displayName": "Security Administrator"}))
        .expect(Method::Get, "roleAssignmentSchedules?$filter=principalId%20eq%20'me1'%20and%20roleDefinitionId%20eq%20'role-sec'", 200, json!({"value": [{"id": "s1", "createdUsing": "req1"}]}))
        .expect(Method::Get, "roleAssignmentScheduleRequests/req1", 200, json!({"id": "req1", "justification": "E7 lab abc123 operator"}))
        .expect(Method::Get, "/me?$select=id", 200, json!({"id": "me1"}));
    let found = super::ledger::adopt(&lab(), &api, &journal).await.unwrap();
    assert_eq!((found.count, found.unchecked.len()), (1, 0), "{found:?}");
    assert_eq!(journal.output("abc123", crate::engine::journal::GRANTS_TO_CHECK).unwrap(), None, "checked: no longer kept");

    // An agent's grant whose read failed is kept too; one Microsoft cannot
    // tell apart (its request is gone) is reported but not kept, because
    // asking again changes nothing.
    let journal = Journal::in_memory().unwrap();
    let api = FakeApi::lenient();
    tenant_with_listed_grants(&api, "o:role-old:me1 a:ara1 d:dra1");
    api.expect(Method::Get, "roleDefinitions/role-old", 200, json!({"displayName": "Security Administrator"}))
        .expect(Method::Get, "roleAssignmentSchedules?$filter=principalId%20eq%20'me1'%20and%20roleDefinitionId%20eq%20'role-old'", 200, json!({"value": [{"id": "s9", "createdUsing": "req-gone"}]}))
        .expect(Method::Get, "roleAssignmentScheduleRequests/req-gone", 404, json!({"error": {"code": "NotFound"}}))
        .expect(Method::Get, "servicePrincipals/id-recon/appRoleAssignments", 429, json!({"error": {"code": "TooManyRequests"}}))
        .expect(Method::Get, "roleAssignments?$filter=principalId%20eq%20'id-risk'", 200, json!({"value": [{"id": "dra1", "roleDefinitionId": super::perception::ENTRA_SECURITY_READER, "principalId": "id-risk"}]}));
    let found = super::ledger::adopt(&lab(), &api, &journal).await.unwrap();
    assert_eq!(found.count, 1, "{found:?}");
    assert_eq!(found.unchecked.len(), 2, "{found:?}");
    assert!(found.unchecked.iter().any(|u| u.contains("no longer keeps the request")), "{found:?}");
    assert_eq!(journal.output("abc123", crate::engine::journal::GRANTS_TO_CHECK).unwrap().as_deref(), Some("a:ara1"));

    // A list that could not be read is remembered: once Dehydrate removed the
    // group, every later Dehydrate here says it could not check, until a new
    // build of the lab makes the group and its list is read.
    let journal = Journal::in_memory().unwrap();
    let api = FakeApi::lenient();
    api.expect(Method::Get, "groups?$filter=displayName%20eq%20'LAB-E7-abc123'", 200, json!({"value": [{"id": "g1", "description": super::sweep::group_marker("abc123")}]}))
        .expect(Method::Get, "extensions/com.e7labhydrator.grants", 403, json!({"error": {"code": "Authorization_RequestDenied", "message": "Insufficient privileges"}}));
    assert!(super::ledger::adopt(&lab(), &api, &journal).await.is_err());
    journal.reset_lab("abc123").unwrap();
    for _ in 0..2 {
        let api = FakeApi::lenient();
        api.expect(Method::Get, "groups?$filter=displayName%20eq%20'LAB-E7-abc123'", 200, json!({"value": []}));
        let found = super::ledger::adopt(&lab(), &api, &journal).await.unwrap();
        assert!(found.unchecked.iter().any(|u| u.contains("could not be read before Dehydrate removed the lab group")), "{found:?}");
    }
    let api = FakeApi::lenient();
    tenant_with_listed_grants(&api, "");
    let found = super::ledger::adopt(&lab(), &api, &journal).await.unwrap();
    assert!(found.unchecked.is_empty(), "{found:?}");
    assert_eq!(journal.output("abc123", crate::engine::journal::GRANTS_TO_CHECK).unwrap(), None);

    // A tampered entry that is not two ids never reaches a Graph address.
    let journal = Journal::in_memory().unwrap();
    let api = FakeApi::lenient();
    tenant_with_listed_grants(&api, "o:role'x:me1");
    let found = super::ledger::adopt(&lab(), &api, &journal).await.unwrap();
    assert_eq!((found.count, found.unchecked.len()), (0, 0), "{found:?}");
    assert!(api.calls_matching(Method::Get, "roleDefinitions").is_empty());
}

#[tokio::test]
async fn licensing_skips_personas_that_hold_the_license_and_waits_for_new_users() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let mut lab = lab();
    lab.options.license_sku_id = "e7-sku".into();
    lab.options.personas = vec!["lab-user1".into(), "lab-user2".into()];
    journal.set_output("abc123", "user:lab-user1", "u1").unwrap();
    journal.set_output("abc123", "user:lab-user2", "u2").unwrap();
    // lab-user1 was licensed before the run stopped; lab-user2 was made
    // moments ago, so Graph does not know it for a first try.
    api.expect(Method::Get, "users/u1?$select=assignedLicenses", 200, json!({"assignedLicenses": [{"skuId": "E7-SKU"}]}))
        .expect(Method::Get, "users/u2?$select=assignedLicenses", 404, json!({"error": {"code": "Request_ResourceNotFound", "message": "Resource 'u2' does not exist."}}))
        .expect(Method::Post, "users/u2/assignLicense", 404, json!({"error": {"code": "Request_ResourceNotFound", "message": "Resource 'u2' does not exist."}}))
        .expect(Method::Post, "users/u2/assignLicense", 200, json!({}));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "licenses" };
    let message = steps::Licenses.apply(&ctx).await.unwrap();
    assert_eq!(message, "Assigned licenses to 1 persona(s); 1 already held it.");
    assert_eq!(api.remaining(), 0);
    assert!(api.calls_matching(Method::Post, "users/u1/assignLicense").is_empty(), "the licensed persona is left alone");

    // A user Graph never finds fails after the waits, with Microsoft's words.
    let api = FakeApi::new();
    lab.options.personas = vec!["lab-user2".into()];
    let gone = json!({"error": {"code": "Request_ResourceNotFound", "message": "Resource 'u2' does not exist."}});
    api.expect(Method::Get, "users/u2?$select=assignedLicenses", 200, json!({"assignedLicenses": []}));
    for _ in 0..5 {
        api.expect(Method::Post, "users/u2/assignLicense", 404, gone.clone());
    }
    api.expect(Method::Get, "subscribedSkus", 200, json!({"value": [{"skuId": "e7-sku", "skuPartNumber": "Microsoft_365_E7"}]}));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "licenses" };
    let err = steps::Licenses.apply(&ctx).await.unwrap_err();
    assert!(err.contains("404") && err.contains("does not exist"), "{err}");
    assert!(err.starts_with("Could not give Microsoft 365 E7 (Microsoft_365_E7) to lab-user2@contoso.onmicrosoft.com:"), "the persona and the license are named: {err}");
    assert_eq!(api.remaining(), 0);
}

fn agents_lab() -> LabContext {
    let mut lab = lab();
    lab.options.include_vm = true;
    lab.options.vm_agents = true;
    lab
}

fn run_result(output: &str) -> serde_json::Value {
    json!({"properties": {"instanceView": {"executionState": "Succeeded", "exitCode": 0, "output": output}}})
}

const ALL_THERE: &str = r#"{"claude":"1.0.3.0","node":"v24.17.0","openclaw":"OpenClaw 2026.12.12 (a1b2c3d)","task":true,"gateway":"ok"}"#;
const NOTHING: &str = r#"{"claude":"","node":"","openclaw":"","task":false,"gateway":""}"#;

fn expect_agents_script(api: &FakeApi) {
    use base64::Engine as _;
    api.expect(Method::Get, "deviceManagementScripts?$select=id,displayName", 200, json!({"value": []}))
        .expect(Method::Post, "deviceManagementScripts", 201, json!({"id": "sc9"}))
        .expect(Method::Post, "deviceManagementScripts/sc9/assign", 200, json!({}))
        .expect(Method::Get, "deviceManagementScripts/sc9", 200, json!({"scriptContent": base64::engine::general_purpose::STANDARD.encode(super::vm_agents::INSTALL_SCRIPT)}))
        .expect(Method::Get, "virtualMachines/e7lab-abc123/instanceView", 200, json!({"statuses": [{"code": "ProvisioningState/succeeded"}, {"code": "PowerState/running"}], "vmAgent": {"statuses": [{"displayStatus": "Ready"}]}}));
}

fn expect_run(api: &FakeApi, what: &str, output: &str) {
    let fragment = format!("runCommands/e7lab-{what}");
    api.expect(Method::Put, &fragment, 201, json!({}))
        .expect(Method::Get, &fragment, 200, run_result(output))
        .expect(Method::Delete, &fragment, 200, json!({}));
}

#[tokio::test]
async fn agents_installed_by_intune_are_checked_on_the_vm() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "groupId", "g1").unwrap();
    expect_agents_script(&api);
    expect_run(&api, "checking", NOTHING);
    api.expect(Method::Get, "sc9/deviceRunStates", 200, json!({"value": [{"runState": "success", "managedDevice": {"deviceName": "E7LAB-ABC123"}}]}));
    expect_run(&api, "checking", ALL_THERE);
    let lab = agents_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "vm-agents" };
    let message = super::vm_agents::VmAgents.apply(&ctx).await.unwrap();
    assert!(message.contains("installed by Intune") && message.contains("OpenClaw 2026.12.12") && !message.contains("OpenClaw OpenClaw"), "{message}");
    assert_eq!(api.remaining(), 0);
    let run = api.calls_matching(Method::Put, "runCommands/")[0].clone().unwrap();
    assert_eq!(run["location"], "eastus2");
    assert!(run["properties"]["source"]["script"].as_str().unwrap().contains("ConvertTo-Json"), "the check, not the install");
}

#[tokio::test]
async fn agents_are_installed_directly_when_intune_has_not_run() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "groupId", "g1").unwrap();
    expect_agents_script(&api);
    expect_run(&api, "checking", NOTHING);
    api.expect(Method::Get, "sc9/deviceRunStates", 200, json!({"value": []}));
    expect_run(&api, "installing", "Claude Desktop: installed for every user.");
    expect_run(&api, "checking", ALL_THERE);
    let lab = agents_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "vm-agents" };
    let message = super::vm_agents::VmAgents.apply(&ctx).await.unwrap();
    assert!(message.contains("with Azure Run Command"), "{message}");
    assert_eq!(api.remaining(), 0);
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1, "the Intune script is on the record for Dehydrate");

    // Checked on this VM: done. A VM rebuilt since then starts empty: to do again.
    let assigned = json!({"value": [{"id": "sc9", "displayName": "E7 Lab abc123 AI agents (Claude Desktop and OpenClaw)", "assignments": [{"target": {"groupId": "g1"}}]}]});
    let api = FakeApi::new();
    api.expect(Method::Get, "deviceManagementScripts?", 200, assigned.clone());
    assert!(matches!(super::vm_agents::VmAgents.inspect(&StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "vm-agents" }).await.unwrap(), Inspection::Done { .. }));
    journal.set_output("abc123", super::hunting::VM_BUILT_AT, &(chrono::Utc::now() + chrono::Duration::minutes(5)).to_rfc3339()).unwrap();
    let api = FakeApi::new();
    api.expect(Method::Get, "deviceManagementScripts?", 200, assigned);
    assert!(matches!(super::vm_agents::VmAgents.inspect(&StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "vm-agents" }).await.unwrap(), Inspection::Needed { .. }));
}

#[tokio::test]
async fn a_failed_install_says_what_is_missing_and_where_the_log_is() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "groupId", "g1").unwrap();
    expect_agents_script(&api);
    expect_run(&api, "checking", NOTHING);
    api.expect(Method::Get, "sc9/deviceRunStates", 200, json!({"value": [{"runState": "fail", "managedDevice": {"deviceName": "e7lab-abc123"}}]}));
    api.expect(Method::Put, "runCommands/e7lab-installing", 201, json!({}))
        .expect(Method::Get, "runCommands/e7lab-installing", 200, json!({"properties": {"instanceView": {"executionState": "Failed", "exitCode": 1, "output": "Claude Desktop: installed for every user.", "error": "npm could not install OpenClaw (exit code 1)"}}}))
        .expect(Method::Delete, "runCommands/e7lab-installing", 200, json!({}));
    let lab = agents_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "vm-agents" };
    let err = super::vm_agents::VmAgents.apply(&ctx).await.unwrap_err();
    assert!(err.contains("npm could not install OpenClaw") && err.contains("agents-install.log") && err.contains("Continue hydrating"), "{err}");

    // The option off, or no VM: nothing to do.
    let mut off = agents_lab();
    off.options.vm_agents = false;
    let api = FakeApi::new();
    assert!(matches!(super::vm_agents::VmAgents.inspect(&StepCtx { lab: &off, api: &api, journal: &journal, step_id: "vm-agents" }).await.unwrap(), Inspection::Done { .. }));
}

#[tokio::test]
async fn an_app_built_step_waiting_for_you_is_done_once_the_tenant_shows_it() {
    // operator-roles waits for a subscription Owner: Check now (and the
    // 20-second check) must be able to finish it, and the plan must not keep
    // showing it as your turn.
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", "auto", StepState::WaitingForUser, "Ask a subscription Owner to add you.").unwrap();
    let waiting = Probe { id: "auto", deps: &[], mode: StepMode::Auto, done: false, verify_error: false };
    assert!(!confirm_guided(&lab(), &api, &journal, &waiting, false).await.unwrap());
    assert_eq!(journal.step_state("abc123", "auto").unwrap(), StepState::WaitingForUser);
    let steps: Vec<Box<dyn Step>> = vec![Box::new(Probe { id: "auto", deps: &[], mode: StepMode::Auto, done: true, verify_error: false })];
    let planned = plan(&lab(), &api, &journal, &steps).await.unwrap();
    assert_eq!(planned[0].state, StepState::Done, "the tenant shows it: no longer your turn");
    assert!(confirm_guided(&lab(), &api, &journal, steps[0].as_ref(), false).await.unwrap());
    assert_eq!(journal.step_state("abc123", "auto").unwrap(), StepState::Done);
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
async fn a_setting_gone_from_the_tenant_is_left_as_is_and_closed() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    tap_entry(&journal);
    api.expect(Method::Get, "policies/tap", 404, json!({"error": {"code": "NotFound"}}));
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert!(report.residuals.iter().any(|r| r.reason.starts_with("Left as is: this setting no longer exists")), "{report:?}");
    assert!(journal.open_entries("abc123").unwrap().is_empty(), "nothing to retry");
    assert_eq!(super::not_removed(&report), 0);
}

fn lab_group_rg_entry(journal: &Journal) {
    journal.record("abc123", "resource-group", &Change::Created {
        label: "Resource group rg-e7lab-abc123".into(),
        delete_url: "https://management.azure.com/subscriptions/s/resourceGroups/rg-e7lab-abc123?api-version=2021-04-01".into(),
        purge_url: None,
    }).unwrap();
}

#[tokio::test]
async fn your_admin_roles_stay_until_everything_else_is_removed() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.record("abc123", "operator-roles", &Change::RoleAssigned { label: "Security Administrator for you (operator)".into(), principal_id: "me1".into(), role_definition_id: "r1".into() }).unwrap();
    lab_group_rg_entry(&journal);
    api.expect(Method::Delete, "rg-e7lab-abc123", 403, json!({"error": {"code": "AuthorizationFailed", "message": "no access"}}))
        .expect(Method::Get, "rg-e7lab-abc123", 200, json!({"name": "rg-e7lab-abc123"}));
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert!(api.calls_matching(Method::Post, "roleAssignmentScheduleRequests").is_empty(), "the roles are not removed while the group still needs them");
    let held = report.residuals.iter().find(|r| r.label == "Your admin roles and subscription Owner").expect("a line for the roles");
    assert!(held.reason.starts_with("Kept for now:") && !held.reason.starts_with("Kept:"), "{held:?}");
    assert_eq!(super::not_removed(&report), 2, "the group and the roles both keep the run not clean");
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 2);
}

#[tokio::test]
async fn a_resource_group_azure_is_still_deleting_is_not_a_failure() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    lab_group_rg_entry(&journal);
    api.expect(Method::Delete, "rg-e7lab-abc123", 202, json!(null));
    // A minute after the delete, then up to 25 minutes at the end of the pass.
    for _ in 0..(6 + 150) {
        api.expect(Method::Get, "rg-e7lab-abc123", 200, json!({"properties": {"provisioningState": "Deleting"}}));
    }
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(api.remaining(), 0);
    let line = report.residuals.iter().find(|r| r.label.contains("rg-e7lab-abc123")).expect("a line for the group");
    assert!(line.reason.starts_with(super::STILL_DELETING) && line.reason.contains("Dehydrate lab again"), "{line:?}");
    assert_eq!(super::not_removed(&report), 1, "Remove tenant setup waits until it is gone");
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1, "the next Dehydrate confirms it");
}

#[test]
fn the_tenant_setup_waits_for_perceptions_reminder_with_its_own_reason() {
    let journal = Journal::in_memory().unwrap();
    assert_eq!(super::setup_removal_blocker(&journal, "abc123").unwrap(), None, "nothing recorded");
    journal.record("abc123", "perception", &Change::Manual { label: "Perception pay-as-you-go".into(), undo_hint: "Turn it off".into(), portal_url: "https://security.microsoft.com".into() }).unwrap();
    assert!(super::setup_removal_blocker(&journal, "abc123").unwrap().is_some_and(|why| why.starts_with("Perception pay-as-you-go is still on")));
    lab_group_rg_entry(&journal);
    assert!(super::setup_removal_blocker(&journal, "abc123").unwrap().is_some_and(|why| why.starts_with("Dehydrate the lab first")));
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
async fn the_plan_says_where_each_change_lands_and_what_the_run_does_there() {
    let api = FakeApi::new();
    api.expect(Method::Get, "/groups?$filter", 200, json!({"value": []}));
    let journal = Journal::in_memory().unwrap();
    let planned = plan(&lab(), &api, &journal, &catalog()).await.unwrap();
    let group = &planned[0];
    assert_eq!((group.scope, group.tenant_wide, group.effect), ("tenant", false, Effect::Create), "a new lab group is the lab's own");
    let tap = &planned[1];
    assert_eq!((tap.scope, tap.tenant_wide, tap.effect), ("tenant", true, Effect::TenantWide), "the access pass policy is a tenant setting");
    let shown = serde_json::to_value(group).unwrap();
    assert_eq!((shown["scope"].as_str(), shown["tenantWide"].as_bool(), shown["effect"].as_str()), (Some("tenant"), Some(false), Some("create")));
}

#[test]
fn each_effect_follows_what_the_plan_read_found() {
    let info = |id: &'static str, mode: StepMode| StepInfo { id, mode, ..secops::DefenderUrbac.info() };
    let done = |evidence: &str| Inspection::Done { evidence: evidence.into() };
    let needed = Inspection::Needed { changes: vec!["x".into()] };
    let auto = info("lab-group", StepMode::Auto);
    assert_eq!(effect_of(&auto, &done("Group exists."), &StepState::Pending), Effect::Reused);
    assert_eq!(effect_of(&auto, &done("Group exists."), &StepState::Done), Effect::Built);
    for skipped in ["VM skipped by choice.", "Licensing skipped by choice.", "Not chosen in Lab options.", "Not chosen: Lab options > Install Claude Desktop and OpenClaw on the VM is off."] {
        assert_eq!(effect_of(&auto, &done(skipped), &StepState::Pending), Effect::Skipped, "{skipped}");
    }
    assert_eq!(effect_of(&auto, &needed, &StepState::Pending), Effect::Create);
    assert_eq!(effect_of(&auto, &needed, &StepState::WaitingForUser), Effect::You, "the app handed you a task");
    assert_eq!(effect_of(&info("perception", StepMode::Guided), &needed, &StepState::Pending), Effect::You);
    assert_eq!(effect_of(&info("gsa-tenant", StepMode::Auto), &needed, &StepState::Pending), Effect::TenantWide);
    assert_eq!(effect_of(&auto, &Inspection::Blocked { reason: "Waits for 'Create the lab resource group'.".into() }, &StepState::Pending), Effect::Waits);
    assert_eq!(effect_of(&auto, &Inspection::Blocked { reason: "No free cores.".into() }, &StepState::Pending), Effect::Blocked);
}

#[test]
fn every_azure_and_tenant_wide_step_is_a_real_step_and_azure_stages_are_azure() {
    let all = steps::catalog();
    let ids: Vec<&str> = all.iter().map(|s| s.info().id).collect();
    for id in AZURE_STEPS.iter().chain(TENANT_WIDE_STEPS) {
        assert!(ids.contains(id), "{id} is not a step");
    }
    for step in &all {
        let info = step.info();
        if matches!(info.stage, "Azure" | "Microsoft Foundry") || info.est_monthly_usd > 0 {
            assert!(AZURE_STEPS.contains(&info.id), "{} changes the subscription", info.id);
        }
        // Only a subscription-wide setting that bills is both: Azure's, and asked about by Dehydrate.
        assert!(!(AZURE_STEPS.contains(&info.id) && TENANT_WIDE_STEPS.contains(&info.id)) || affects(info.id).1, "{} is in both lists", info.id);
    }
}

#[test]
fn the_command_line_summary_counts_each_place_and_never_deletes() {
    let step = |id: &'static str, scope: &'static str, effect: Effect, usd: u32, inspection: Inspection| PlannedStep {
        info: StepInfo { id, est_monthly_usd: usd, ..secops::DefenderUrbac.info() },
        inspection,
        state: StepState::Pending,
        self_attested: false,
        guide: vec![],
        queries: vec![],
        message: String::new(),
        scope,
        tenant_wide: effect == Effect::TenantWide,
        effect,
        records: vec![],
    };
    let needed = || Inspection::Needed { changes: vec!["x".into()] };
    let plan = vec![
        step("lab-group", "tenant", Effect::Create, 0, needed()),
        step("tap-policy", "tenant", Effect::TenantWide, 0, needed()),
        step("mdm-scope", "tenant", Effect::Reused, 0, Inspection::Done { evidence: "on".into() }),
        step("perception", "tenant", Effect::You, 0, needed()),
        step("session-host", "azure", Effect::Create, 60, needed()),
        step("log-analytics", "azure", Effect::Create, 10, needed()),
        step("foundry-account", "azure", Effect::Blocked, 0, Inspection::Blocked { reason: "quota".into() }),
        step("foundry-project", "azure", Effect::Waits, 0, Inspection::Blocked { reason: "Waits for 'x'.".into() }),
    ];
    let lines = change_summary(&plan);
    assert_eq!(lines[0], "CHANGES Microsoft 365 tenant: 1 new for the lab, 1 tenant-wide setting(s) changed, 1 portal task(s) for you, 1 already there, used as is");
    assert_eq!(lines[1], "CHANGES Azure subscription: 2 new for the lab, 0 already there, used as is, about US$70 a month until you dehydrate");
    assert_eq!(lines[2], "CHANGES blocked: 1 step(s) cannot start yet, 1 more wait for them");
    assert!(lines.last().unwrap().contains("nothing that was there before the lab"));
}

/// A step Microsoft did not answer for while planning.
struct Unreadable;

#[async_trait::async_trait]
impl Step for Unreadable {
    fn info(&self) -> StepInfo {
        StepInfo { id: "flaky", depends_on: &[], mode: StepMode::Auto, ..secops::DefenderUrbac.info() }
    }
    async fn inspect(&self, _: &StepCtx<'_>) -> Result<Inspection, String> {
        Err("Microsoft did not answer within 45 seconds.".into())
    }
    async fn apply(&self, _: &StepCtx<'_>) -> Result<String, String> {
        Ok("Applied.".into())
    }
    async fn verify(&self, _: &StepCtx<'_>) -> Result<bool, String> {
        Ok(true)
    }
}

/// A billable step that needs the unreadable one.
struct CostlyAfterFlaky;

#[async_trait::async_trait]
impl Step for CostlyAfterFlaky {
    fn info(&self) -> StepInfo {
        StepInfo { id: "costly", depends_on: &["flaky"], mode: StepMode::Auto, est_monthly_usd: 60, ..secops::DefenderUrbac.info() }
    }
    async fn inspect(&self, _: &StepCtx<'_>) -> Result<Inspection, String> {
        Ok(Inspection::Needed { changes: vec!["Build it".into()] })
    }
    async fn apply(&self, _: &StepCtx<'_>) -> Result<String, String> {
        Ok("Applied.".into())
    }
    async fn verify(&self, _: &StepCtx<'_>) -> Result<bool, String> {
        Ok(true)
    }
}

#[tokio::test]
async fn a_step_after_one_that_could_not_be_read_still_counts_in_the_cost() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let steps: Vec<Box<dyn Step>> = vec![Box::new(Unreadable), Box::new(CostlyAfterFlaky)];
    let planned = plan(&lab(), &api, &journal, &steps).await.unwrap();
    assert!(matches!(&planned[0].inspection, Inspection::Blocked { .. }), "{:?}", planned[0].inspection);
    // The run may well build it (the read can succeed then), so the user sees its cost first.
    assert!(matches!(&planned[1].inspection, Inspection::Needed { changes } if changes[0].starts_with("Runs after")), "{:?}", planned[1].inspection);
    assert_eq!(remaining_cost(&planned, &[]).iter().map(|(_, usd)| usd).sum::<u32>(), 60);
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

/// A step whose read fails with `error`, and counts how often it is built.
struct FailsToRead {
    id: &'static str,
    error: &'static str,
    applied: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

#[async_trait::async_trait]
impl Step for FailsToRead {
    fn info(&self) -> StepInfo {
        StepInfo { id: self.id, depends_on: &[], mode: StepMode::Auto, ..secops::DefenderUrbac.info() }
    }
    async fn inspect(&self, _: &StepCtx<'_>) -> Result<Inspection, String> {
        if self.error.is_empty() {
            Ok(Inspection::Needed { changes: vec!["Build it".into()] })
        } else {
            Err(self.error.into())
        }
    }
    async fn apply(&self, _: &StepCtx<'_>) -> Result<String, String> {
        self.applied.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok("Applied.".into())
    }
    async fn verify(&self, _: &StepCtx<'_>) -> Result<bool, String> {
        Ok(true)
    }
}

#[tokio::test]
async fn a_built_step_stays_built_when_only_its_check_fails() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", "built", StepState::Done, "ok").unwrap();
    let applied = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let steps: Vec<Box<dyn Step>> = vec![Box::new(FailsToRead { id: "built", error: "Microsoft answered 503 Service Unavailable.", applied: applied.clone() })];
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    assert_eq!(journal.step_state("abc123", "built").unwrap(), StepState::Done);
    assert_eq!(applied.load(std::sync::atomic::Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_lost_network_ends_the_run_at_once_with_one_message() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let applied = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let steps: Vec<Box<dyn Step>> = vec![
        Box::new(FailsToRead { id: "first", error: "Microsoft could not be reached: Check the network connection (Wi-Fi, VPN or proxy), then run it again.", applied: applied.clone() }),
        Box::new(FailsToRead { id: "second", error: "", applied: applied.clone() }),
    ];
    let error = hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap_err();
    assert!(error.contains("nothing after it was tried"), "{error}");
    // The next step was not tried, so it is not marked failed either.
    assert_eq!(applied.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert_ne!(journal.step_state("abc123", "second").unwrap(), StepState::Failed);
}

/// Every request fails as when the Wi-Fi or VPN is gone.
struct Offline {
    calls: std::sync::Mutex<Vec<(Method, String)>>,
}

#[async_trait::async_trait]
impl crate::api::Api for Offline {
    async fn send(&self, method: Method, url: &str, _body: Option<serde_json::Value>) -> Result<crate::api::ApiResponse, crate::api::ApiError> {
        self.calls.lock().unwrap().push((method, url.to_owned()));
        Err(crate::api::ApiError::Failed("Microsoft could not be reached (could not connect) at https://graph.microsoft.com. Check the network connection (Wi-Fi, VPN or proxy), then run it again.".into()))
    }
}

/// Only Microsoft Graph's sign-in ends a run: a sign-in that ended for
/// Foundry fails just what needs it, so a Dehydrate still removes the rest.
#[test]
fn only_a_lost_graph_sign_in_stops_everything() {
    assert!(super::access_lost("Microsoft asks you to sign in again for Microsoft Graph (extra verification, or the sign-in ended)."));
    assert!(super::access_lost("Microsoft asks you to sign in again for Microsoft Graph (write) (extra verification, or the sign-in ended)."));
    assert!(!super::access_lost("Microsoft asks you to sign in again for Microsoft Foundry (extra verification, or the sign-in ended)."));
    assert!(super::access_lost("DELETE /v1.0/groups/g returned 401: Microsoft refused the sign-in token for https://graph.microsoft.com, also a fresh one."));
    assert!(!super::access_lost("GET /api/projects/p/assistants returned 401: Microsoft refused the sign-in token for https://lab.services.ai.azure.com, also a fresh one."));
    assert!(super::access_lost("Microsoft could not be reached (could not connect) at https://graph.microsoft.com. Check the network."));
    assert!(!super::access_lost("Microsoft could not be reached (could not connect) at https://management.azure.com. Check the network."));
}

#[tokio::test]
async fn a_lost_network_stops_dehydrate_and_save_cost_after_one_failed_delete() {
    let journal = Journal::in_memory().unwrap();
    for (step, id) in [("lab-group", "g1"), ("tap-policy", "g2"), ("persona-users", "u1")] {
        journal.record("abc123", step, &Change::Created { label: format!("Object {id}"), delete_url: format!("https://graph.microsoft.com/v1.0/groups/{id}"), purge_url: None }).unwrap();
    }
    let api = Offline { calls: Default::default() };
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    let deletes = api.calls.lock().unwrap().iter().filter(|(m, _)| *m == Method::Delete).count();
    assert_eq!(deletes, 1, "only the first delete is tried");
    assert!(report.residuals.iter().any(|r| r.reason.starts_with("Not tried: the network or your sign-in was lost")), "{:?}", report.residuals);
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 3, "nothing is closed");

    // Save cost stops the same way, and gives back no license on a lost network.
    let journal = Journal::in_memory().unwrap();
    for (step, id) in [("resource-group", "a"), ("session-host", "b")] {
        journal.record("abc123", step, &Change::Created { label: format!("Resource {id}"), delete_url: format!("https://graph.microsoft.com/v1.0/groups/{id}"), purge_url: None }).unwrap();
    }
    let api = Offline { calls: Default::default() };
    let report = remove_billable(&lab(), &api, &journal, &["u1".to_string()], |_| {}).await.unwrap();
    assert_eq!(api.calls.lock().unwrap().iter().filter(|(m, _)| *m == Method::Delete).count(), 1);
    assert!(api.calls.lock().unwrap().iter().all(|(_, u)| !u.contains("assignLicense")));
    assert!(report.residuals.iter().any(|r| r.reason.contains("Choose Save cost again")), "{:?}", report.residuals);
}

#[tokio::test]
async fn a_lost_network_stops_removing_leftovers_after_one_failed_delete() {
    let leftovers: Vec<super::sweep::Leftover> = ["a", "b", "c"]
        .iter()
        .map(|n| super::sweep::Leftover { kind: "Group".into(), name: format!("LAB-E7-{n}"), delete_url: Some(format!("https://graph.microsoft.com/v1.0/groups/{n}")), purge_url: None, billable: false, held: false })
        .collect();
    let api = Offline { calls: Default::default() };
    let report = super::sweep::remove(&api, "abc123", &leftovers, "Remove leftovers again", |_| {}).await;
    assert_eq!(api.calls.lock().unwrap().iter().filter(|(m, _)| *m == Method::Delete).count(), 1);
    assert_eq!(report.left.len(), 3);
    assert!(report.left[2].1.starts_with("Not tried: the network or your sign-in was lost"), "{:?}", report.left);
}

#[tokio::test]
async fn an_unregistered_provider_reads_as_not_there_so_apply_can_register_it() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, "workspaces/law-e7lab-abc123", 409, json!({"error": {"code": "MissingSubscriptionRegistration", "message": "The subscription is not registered to use namespace 'Microsoft.OperationalInsights'."}}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "log-analytics" };
    let inspection = steps::LogAnalytics.inspect(&ctx).await.unwrap();
    assert!(matches!(&inspection, Inspection::Needed { changes } if changes[0].starts_with("Create workspace")), "{inspection:?}");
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

fn juice_lab() -> LabContext {
    let mut lab = lab();
    lab.options.juice_shop = true;
    lab
}

const HOME_ENV_URL: &str = "resourceGroups/rg-e7lab-shared/providers/Microsoft.App/managedEnvironments/cae-e7lab-juice-home";
const HOME_APP_URL: &str = "resourceGroups/rg-e7lab-shared/providers/Microsoft.App/containerApps/e7lab-juice-shop";

/// The shared Juice Shop app of a lab that is still there is not taken
/// over: that lab would lose its address, host name and certificate.
#[tokio::test]
async fn juice_shop_is_not_taken_from_a_lab_that_still_uses_it() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let lab = juice_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "juice-shop" };
    let theirs = json!({"tags": {"e7lab": "xyz789"}, "properties": {"provisioningState": "Succeeded", "template": {"containers": [{"image": super::juice::IMAGE}]}, "configuration": {"ingress": {"fqdn": "e7lab-juice-shop.example.azurecontainerapps.io"}}}});
    let env = json!({"id": "/env", "location": "eastus2", "properties": {"provisioningState": "Succeeded"}});
    api.expect(Method::Get, HOME_ENV_URL, 200, env.clone())
        .expect(Method::Get, HOME_APP_URL, 200, theirs.clone())
        .expect(Method::Get, "resourcegroups/rg-e7lab-xyz789?", 200, json!({"properties": {"provisioningState": "Succeeded"}}));
    match super::juice::JuiceShop.inspect(&ctx).await.unwrap() {
        Inspection::Blocked { reason } => assert!(reason.contains("still used by lab xyz789") && reason.contains("Dehydrate lab xyz789 first"), "{reason}"),
        other => panic!("{other:?}"),
    }
    // A lab whose group is gone left it behind: it is taken over.
    api.expect(Method::Get, HOME_ENV_URL, 200, env)
        .expect(Method::Get, HOME_APP_URL, 200, theirs);
    match super::juice::JuiceShop.inspect(&ctx).await.unwrap() {
        Inspection::Needed { changes } => assert!(changes.iter().any(|c| c.starts_with("Take over Juice Shop")), "{changes:?}"),
        other => panic!("{other:?}"),
    }
}

/// Juice Shop's home stays while another lab's Juice Shop runs in it, even
/// when Dehydrate here was asked to remove it.
#[tokio::test]
async fn the_juice_home_stays_while_another_labs_juice_shop_runs_in_it() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.record("abc123", super::juice::HOME_STEP, &Change::Created { label: "Juice Shop home".into(), delete_url: format!("https://management.azure.com/subscriptions/{SUB}/{HOME_ENV_URL}?api-version=2024-03-01"), purge_url: None }).unwrap();
    journal.set_step("xyz789", "juice-shop", StepState::Done, "").unwrap();
    let mut ctx = juice_lab();
    ctx.other_labs = vec![crate::engine::OtherLab { lab_id: "xyz789".into(), subscription_id: SUB.into() }];
    let report = dehydrate(&ctx, &api, &journal, &[], |_| {}).await.unwrap();
    assert!(api.calls_matching(Method::Delete, "managedEnvironments").is_empty(), "{report:?}");
    assert!(report.residuals.iter().any(|r| r.reason.contains("xyz789")), "{report:?}");
}

fn running_app(lab_id: &str) -> serde_json::Value {
    json!({ "location": "Korea Central", "tags": { "e7lab": lab_id }, "properties": {
        "provisioningState": "Succeeded",
        "configuration": { "ingress": { "fqdn": "e7lab-juice-shop.happy-sky.koreacentral.azurecontainerapps.io" } },
        "template": { "containers": [{ "image": super::juice::IMAGE }] }
    } })
}

/// The first Hydrate makes the home outside the lab, runs Juice Shop under
/// its fixed name, and records the home so Dehydrate keeps it unless asked.
#[tokio::test]
async fn juice_shop_gets_a_home_outside_the_lab_that_dehydrate_keeps_by_default() {
    use super::juice::{JuiceShop, HOME_STEP};
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let env = json!({ "id": "/subscriptions/s/resourceGroups/rg-e7lab-shared/providers/Microsoft.App/managedEnvironments/cae-e7lab-juice-home", "location": "Korea Central", "properties": { "provisioningState": "Succeeded" } });
    api.expect(Method::Get, "providers/Microsoft.App?", 200, json!({ "registrationState": "Registered" }))
        .expect(Method::Put, "resourceGroups/rg-e7lab-shared?", 201, json!({}))
        .expect(Method::Get, HOME_ENV_URL, 404, json!(null))
        .expect(Method::Put, HOME_ENV_URL, 201, json!({}))
        .expect(Method::Get, HOME_ENV_URL, 200, env)
        .expect(Method::Get, HOME_APP_URL, 404, json!(null))
        .expect(Method::Put, HOME_APP_URL, 201, json!({}))
        .expect(Method::Get, HOME_APP_URL, 200, running_app("abc123"))
        .expect(Method::Patch, "rg-e7lab-shared/providers/Microsoft.Resources/tags/default", 200, json!({}));
    let lab = juice_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "juice-shop" };
    let message = JuiceShop.apply(&ctx).await.unwrap();
    assert!(message.contains("new Juice Shop home"), "{message}");

    let rg = api.calls_matching(Method::Put, "resourceGroups/rg-e7lab-shared?")[0].clone().unwrap();
    assert_eq!(rg["tags"]["e7lab-home"], "juice-shop");
    assert!(rg["tags"].get("e7lab").is_none(), "not counted as a lab's leftover or as another lab");
    let app = api.calls_matching(Method::Put, HOME_APP_URL)[0].clone().unwrap();
    assert_eq!(app["location"], "Korea Central", "Juice Shop runs where its home is");
    assert_eq!(app["tags"]["e7lab"], "abc123", "Juice Shop itself is the lab's");
    assert_eq!(api.calls_matching(Method::Patch, "tags/default")[0].clone().unwrap()["properties"]["tags"]["e7lab-juice-address"], "e7lab-juice-shop.happy-sky.koreacentral.azurecontainerapps.io");

    let entries = journal.open_entries("abc123").unwrap();
    assert!(entries.iter().any(|e| e.step_id == HOME_STEP && matches!(&e.change, Change::Created { delete_url, .. } if delete_url.contains(HOME_ENV_URL))));
    assert!(entries.iter().any(|e| e.step_id == "juice-shop" && matches!(&e.change, Change::Created { delete_url, .. } if delete_url.contains(HOME_APP_URL))));
    let items = tenant_wide_items(&journal, "abc123", &steps::catalog()).unwrap();
    let home = items.iter().find(|i| i.step_id == HOME_STEP).expect("Dehydrate offers the home");
    assert!(!home.default_undo && !home.billing, "kept unless you choose Remove; free while empty");
    assert!(kept_steps(&items, None).contains(&HOME_STEP.to_owned()));
}

/// Dehydrate removes Juice Shop, keeps its home and says the DNS records stay.
#[tokio::test]
async fn dehydrate_removes_juice_shop_but_keeps_its_home_and_dns_records() {
    use super::juice::{DNS_KEPT, HOME_KEPT, HOME_STEP};
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let base = "https://management.azure.com/subscriptions/22222222-2222-2222-2222-222222222222/";
    journal.record("abc123", HOME_STEP, &Change::Created { label: super::juice::home_label(), delete_url: format!("{base}{HOME_ENV_URL}?api-version=2024-03-01"), purge_url: None }).unwrap();
    journal.record("abc123", "juice-shop", &Change::Created { label: "OWASP Juice Shop e7lab-juice-shop".into(), delete_url: format!("{base}{HOME_APP_URL}?api-version=2024-03-01"), purge_url: None }).unwrap();
    journal.record("abc123", "juice-dns", &Change::Manual { label: "DNS records for juice.contoso.com".into(), undo_hint: "x".into(), portal_url: "https://learn.microsoft.com".into() }).unwrap();
    let report = dehydrate(&juice_lab(), &api, &journal, &[HOME_STEP.to_owned()], |_| {}).await.unwrap();
    assert_eq!(api.calls_matching(Method::Delete, HOME_APP_URL).len(), 1, "Juice Shop itself goes");
    assert!(api.calls_matching(Method::Delete, "managedEnvironments").is_empty(), "the home stays");
    assert!(report.residuals.iter().any(|r| r.reason == HOME_KEPT), "{:?}", report.residuals);
    assert!(report.residuals.iter().any(|r| r.reason == DNS_KEPT), "{:?}", report.residuals);
    assert!(report.residuals.iter().all(|r| r.portal_url.is_none() || !r.label.starts_with("DNS records")), "no DNS to-do while the home stays");

    // Remove chosen: the home goes too, and the DNS records are to remove.
    let api = FakeApi::lenient();
    let journal2 = Journal::in_memory().unwrap();
    journal2.record("abc123", HOME_STEP, &Change::Created { label: super::juice::home_label(), delete_url: format!("{base}{HOME_ENV_URL}?api-version=2024-03-01"), purge_url: None }).unwrap();
    journal2.record("abc123", "juice-dns", &Change::Manual { label: "DNS records for juice.contoso.com".into(), undo_hint: "x".into(), portal_url: "https://learn.microsoft.com".into() }).unwrap();
    let report = dehydrate(&juice_lab(), &api, &journal2, &[], |_| {}).await.unwrap();
    assert_eq!(api.calls_matching(Method::Delete, HOME_ENV_URL).len(), 1);
    assert!(report.residuals.iter().any(|r| r.reason.contains("remove the CNAME") && r.reason.contains("juice.contoso.com")), "{:?}", report.residuals);
}

fn juice_host_lab() -> LabContext {
    let mut lab = juice_lab();
    lab.options.juice_domain = "contoso.com".into();
    lab.options.juice_host = "juice".into();
    lab
}

/// After Dehydrate keeps the home, the next Hydrate reads Juice Shop's DNS
/// records as they are, even before Juice Shop is back: its address is fixed
/// in the home, so nothing is asked of you again.
#[tokio::test]
async fn juice_shop_records_come_from_its_home_before_juice_shop_is_back() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, "cae-e7lab-juice-home?", 200, json!({ "properties": { "provisioningState": "Succeeded", "defaultDomain": "happy-sky.koreacentral.azurecontainerapps.io", "customDomainConfiguration": { "customDomainVerificationId": "ABC" } } }));
    let lab = juice_host_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "juice-dns" };
    let records = super::juice::current_records(&ctx).await.unwrap();
    assert_eq!(records[0].value, "e7lab-juice-shop.happy-sky.koreacentral.azurecontainerapps.io");
    assert_eq!(records[1].value, "ABC");
    assert_eq!(api.calls_matching(Method::Get, "containerApps/e7lab-juice-shop").len(), 1, "Juice Shop first, then its home");
}

/// Connecting the host name waits while Azure's DNS still shows the old
/// answer, and a Hydrate after Dehydrate reuses the certificate kept in the
/// home instead of asking for a new one.
#[tokio::test]
async fn connecting_the_host_name_waits_for_azure_and_reuses_the_kept_certificate() {
    use super::juice::JuiceDomain;
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let analysis = "e7lab-juice-shop/listCustomHostNameAnalysis";
    let cert = "managedCertificates/e7lab-juice-contoso-com?";
    let issued = json!({ "id": "/certs/e7lab-juice-contoso-com", "properties": { "provisioningState": "Succeeded", "subjectName": "juice.contoso.com" } });
    for _ in 0..3 {
        api.expect(Method::Get, "containerApps/e7lab-juice-shop?", 200, running_app("abc123"));
    }
    api.expect(Method::Post, analysis, 200, json!({ "customDomainVerificationTest": "Failed", "customDomainVerificationFailureInfo": { "message": "The CNAME points elsewhere." } }))
        .expect(Method::Post, analysis, 200, json!({ "customDomainVerificationTest": "Passed" }))
        .expect(Method::Put, "containerApps/e7lab-juice-shop?", 200, json!({}))
        .expect(Method::Put, "containerApps/e7lab-juice-shop?", 200, json!({}))
        .expect(Method::Get, cert, 200, issued.clone())
        .expect(Method::Get, cert, 200, issued);
    let lab = juice_host_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "juice-domain" };
    let message = JuiceDomain.apply(&ctx).await.unwrap();
    assert!(message.contains("https://juice.contoso.com serves OWASP Juice Shop"), "{message}");
    assert_eq!(api.calls_matching(Method::Post, analysis).len(), 2, "checked again until Azure saw the records");
    let puts = api.calls_matching(Method::Put, "containerApps/e7lab-juice-shop?");
    let domain = |i: usize| puts[i].clone().unwrap()["properties"]["configuration"]["ingress"]["customDomains"][0].clone();
    assert_eq!(domain(0)["bindingType"], "Disabled", "the host name first, without a certificate");
    assert_eq!((domain(1)["bindingType"].clone(), domain(1)["certificateId"].clone()), (json!("SniEnabled"), json!("/certs/e7lab-juice-contoso-com")));
    assert!(api.calls_matching(Method::Put, "managedCertificates").is_empty(), "the kept certificate is used, not a new one");
}

/// A host name another container app uses: waiting would not help, so the
/// step says so at once.
#[tokio::test]
async fn a_host_name_another_app_uses_fails_at_once() {
    use super::juice::JuiceDomain;
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, "containerApps/e7lab-juice-shop?", 200, running_app("abc123"))
        .expect(Method::Post, "listCustomHostNameAnalysis", 200, json!({ "customDomainVerificationTest": "Passed", "conflictingContainerAppResourceId": "/other" }));
    let lab = juice_host_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "juice-domain" };
    let error = JuiceDomain.apply(&ctx).await.unwrap_err();
    assert!(error.contains("another container app") && error.contains("Lab options"), "{error}");
    assert_eq!(api.calls_matching(Method::Post, "listCustomHostNameAnalysis").len(), 1);
}

/// Records found by the DNS step (added for an earlier lab) are not on this
/// lab's record, yet removing the home still lists them to remove.
#[tokio::test]
async fn removing_the_home_lists_the_dns_records_even_when_this_lab_did_not_record_them() {
    use super::juice::HOME_STEP;
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let base = "https://management.azure.com/subscriptions/22222222-2222-2222-2222-222222222222/";
    journal.record("abc123", HOME_STEP, &Change::Created { label: super::juice::home_label(), delete_url: format!("{base}{HOME_ENV_URL}?api-version=2024-03-01"), purge_url: None }).unwrap();
    let report = dehydrate(&juice_host_lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(api.calls_matching(Method::Delete, HOME_ENV_URL).len(), 1);
    let dns: Vec<_> = report.residuals.iter().filter(|r| r.label == "DNS records for juice.contoso.com").collect();
    assert_eq!(dns.len(), 1, "{:?}", report.residuals);
    assert!(dns[0].reason.contains("remove the CNAME") && dns[0].portal_url.is_some());

    // Kept: nothing to remove at the DNS provider.
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.record("abc123", HOME_STEP, &Change::Created { label: super::juice::home_label(), delete_url: format!("{base}{HOME_ENV_URL}?api-version=2024-03-01"), purge_url: None }).unwrap();
    let report = dehydrate(&juice_host_lab(), &api, &journal, &[HOME_STEP.to_owned()], |_| {}).await.unwrap();
    assert!(report.residuals.iter().all(|r| !r.label.starts_with("DNS records")), "{:?}", report.residuals);
}

/// A lab from 1.0.20 to 1.0.22 ran Juice Shop in its own resource group: the
/// first Hydrate after the update moves it to the home and says the address
/// changes one last time.
#[tokio::test]
async fn juice_shop_moves_out_of_the_lab_resource_group_once() {
    use super::juice::JuiceShop;
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let old_app = "rg-e7lab-abc123/providers/Microsoft.App/containerApps/e7lab-abc123-juice";
    let old_env = "rg-e7lab-abc123/providers/Microsoft.App/managedEnvironments/cae-e7lab-abc123-juice";
    let base = "https://management.azure.com/subscriptions/22222222-2222-2222-2222-222222222222/resourcegroups/";
    journal.record("abc123", "juice-shop", &Change::Created { label: "old".into(), delete_url: format!("{base}{old_app}?api-version=2024-03-01"), purge_url: None }).unwrap();
    let env = json!({ "id": "/subscriptions/s/resourceGroups/rg-e7lab-shared/providers/Microsoft.App/managedEnvironments/cae-e7lab-juice-home", "location": "eastus2", "properties": { "provisioningState": "Succeeded" } });
    api.expect(Method::Get, "providers/Microsoft.App?", 200, json!({ "registrationState": "Registered" }))
        .expect(Method::Get, "resourceGroups/rg-e7lab-shared?", 200, json!({ "tags": { "e7lab-home": "juice-shop" }, "properties": { "provisioningState": "Succeeded" } }))
        .expect(Method::Get, HOME_ENV_URL, 200, env)
        .expect(Method::Get, HOME_APP_URL, 404, json!(null))
        .expect(Method::Put, HOME_APP_URL, 201, json!({}))
        .expect(Method::Get, HOME_APP_URL, 200, running_app("abc123"))
        .expect(Method::Get, old_app, 200, json!({ "properties": { "provisioningState": "Succeeded" } }))
        .expect(Method::Delete, old_app, 202, json!(null))
        .expect(Method::Delete, old_env, 202, json!(null))
        .expect(Method::Patch, "tags/default", 200, json!({}));
    let lab = juice_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "juice-shop" };
    let message = JuiceShop.apply(&ctx).await.unwrap();
    assert!(message.contains("changed one last time"), "{message}");
    assert!(api.calls_matching(Method::Put, "managedEnvironments").is_empty(), "the home from earlier is used as it is");
    assert_eq!(api.calls_matching(Method::Delete, old_env).len(), 1, "the old environment goes after its app");
    assert!(!journal.open_entries("abc123").unwrap().iter().any(|e| matches!(&e.change, Change::Created { delete_url, .. } if delete_url.contains(old_app))), "the old record is closed");
    assert!(super::juice::where_it_runs(false, false, None, "a").contains("Found your Juice Shop home"));
    assert!(super::juice::where_it_runs(true, false, Some("old.example"), "new.example").contains("address changed from old.example"));
}

/// The Attack Investigation Agent reads the lab's Sentinel workspace, which
/// unified RBAC does not cover: its agent user gets Microsoft Sentinel Reader
/// there, as a user, recorded as the lab's own (it goes with the workspace).
#[tokio::test]
async fn attack_investigation_gets_sentinel_reader_on_the_lab_workspace() {
    use super::perception::{PerceptionAgents, AZ_SENTINEL_READER, ENTRA_SECURITY_READER};
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let workspace = "/subscriptions/22222222-2222-2222-2222-222222222222/resourceGroups/rg-e7lab-abc123/providers/Microsoft.OperationalInsights/workspaces/law-e7lab-abc123";
    journal.set_output("abc123", "workspaceId", workspace).unwrap();
    api.expect(Method::Get, "microsoft.graph.agentIdentity", 200, json!({"value": [{"id": "id-ai", "displayName": "Attack Investigation Agent", "accountEnabled": true}]}))
        .expect(Method::Get, "microsoft.graph.agentUser", 200, json!({"value": [{"id": "u-ai", "displayName": "Attack Investigation Agent", "accountEnabled": true, "identityParentId": "id-ai"}]}))
        .expect(Method::Get, "roleManagement/directory/roleAssignments?$filter=principalId%20eq%20'u-ai'", 200, json!({"value": [{"roleDefinitionId": ENTRA_SECURITY_READER}]}))
        .expect(Method::Get, "Microsoft.Authorization/roleAssignments?api-version=2022-04-01&$filter=principalId%20eq%20'u-ai'", 200, json!({"value": []}))
        .expect(Method::Put, "law-e7lab-abc123/providers/Microsoft.Authorization/roleAssignments/", 201, json!({}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "perception-agents" };
    PerceptionAgents.apply(&ctx).await.unwrap();
    let put = api.calls_matching(Method::Put, "law-e7lab-abc123/providers/Microsoft.Authorization/roleAssignments/");
    assert_eq!(put.len(), 1);
    let body = put[0].clone().unwrap();
    assert_eq!(body["properties"]["principalType"], "User");
    assert!(body["properties"]["roleDefinitionId"].as_str().unwrap().ends_with(AZ_SENTINEL_READER));
    let entry = journal.open_entries("abc123").unwrap().into_iter().find(|e| e.change.label().contains("Sentinel Reader")).expect("recorded");
    assert!(!is_tenant_wide(&entry), "the lab's own: it goes with the workspace, not a tenant-wide choice");
}

/// A demo tenant's users as Graph lists them for the license lenders.
fn tenant_users() -> Value {
    let sku = |by_group: Value| json!({ "skuId": "e7-sku", "assignedByGroup": by_group, "disabledPlans": ["plan-x"], "state": "Active" });
    json!({ "value": [
        { "id": "op", "displayName": "You", "userPrincipalName": "admin@contoso.onmicrosoft.com", "accountEnabled": true, "licenseAssignmentStates": [sku(Value::Null)] },
        { "id": "adm", "displayName": "Admin Person", "userPrincipalName": "adm@contoso.onmicrosoft.com", "accountEnabled": true, "licenseAssignmentStates": [sku(Value::Null)] },
        { "id": "grp-admin", "displayName": "Group Admin", "userPrincipalName": "ga@contoso.onmicrosoft.com", "accountEnabled": true, "licenseAssignmentStates": [sku(Value::Null)] },
        { "id": "guest", "displayName": "A Guest", "userPrincipalName": "g_ext#EXT#@contoso.onmicrosoft.com", "userType": "Guest", "accountEnabled": true, "licenseAssignmentStates": [sku(Value::Null)] },
        { "id": "persona", "displayName": "Lab User 1", "userPrincipalName": "lab-user1@contoso.onmicrosoft.com", "employeeType": "E7 Lab other1", "accountEnabled": true, "licenseAssignmentStates": [sku(Value::Null)] },
        { "id": "by-group", "displayName": "Grouped", "userPrincipalName": "grouped@contoso.onmicrosoft.com", "accountEnabled": true, "licenseAssignmentStates": [sku(json!("group1"))] },
        { "id": "agent", "displayName": "Triage Agent", "userPrincipalName": "agent@contoso.onmicrosoft.com", "accountEnabled": true, "licenseAssignmentStates": [sku(Value::Null)] },
        { "id": "no-license", "displayName": "Nobody", "userPrincipalName": "nobody@contoso.onmicrosoft.com", "accountEnabled": true, "licenseAssignmentStates": [] },
        { "id": "megan", "displayName": "Megan Bowen", "userPrincipalName": "MeganB@contoso.onmicrosoft.com", "accountEnabled": true, "licenseAssignmentStates": [sku(Value::Null)] },
        { "id": "adele", "displayName": "Adele Vance", "userPrincipalName": "AdeleV@contoso.onmicrosoft.com", "accountEnabled": true, "licenseAssignmentStates": [sku(Value::Null)] },
        { "id": "old", "displayName": "Zed Former", "userPrincipalName": "zed@contoso.onmicrosoft.com", "accountEnabled": false, "licenseAssignmentStates": [sku(Value::Null)] }
    ] })
}

/// Scripts the reads behind the lenders list on a lenient fake.
fn expect_lender_reads(api: &FakeApi) {
    api.expect(Method::Get, "/v1.0/users?$select=id,displayName", 200, tenant_users())
        .expect(Method::Get, "roleManagement/directory/roleAssignments", 200, json!({ "value": [{ "principalId": "ADM" }, { "principalId": "rolegroup" }] }))
        .expect(Method::Get, "isAssignableToRole", 200, json!({ "value": [{ "id": "rolegroup" }, { "id": "other" }] }))
        .expect(Method::Get, "groups/rolegroup/transitiveMembers", 200, json!({ "value": [{ "id": "grp-admin" }] }))
        .expect(Method::Get, "microsoft.graph.agentUser", 200, json!({ "value": [{ "id": "agent" }] }));
}

fn short_lab() -> LabContext {
    let mut lab = lab();
    lab.options.license_sku_id = "e7-sku".into();
    lab.options.personas = vec!["lab-billing".into(), "lab-user1".into(), "lab-user2".into()];
    lab
}

/// Only sample users who hold the license themselves may lend it: never
/// you, an admin (also through a group), a guest, an agent or any lab's
/// user, and never a license a group gives. Blocked accounts come first.
#[tokio::test]
async fn license_lenders_are_sample_users_only_with_blocked_accounts_first() {
    let api = FakeApi::lenient();
    expect_lender_reads(&api);
    let journal = Journal::in_memory().unwrap();
    let lab = short_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "licenses" };
    let lenders = super::licenses::lenders(&ctx, "E7-SKU").await.unwrap();
    let ids: Vec<&str> = lenders.iter().map(|l| l.id.as_str()).collect();
    assert_eq!(ids, vec!["old", "adele", "megan"]);
    assert_eq!(lenders[1].disabled_plans, vec!["plan-x".to_owned()]);

    // Without the list of admins, nobody is offered.
    let api = FakeApi::lenient();
    api.expect(Method::Get, "/v1.0/users?$select=id,displayName", 200, tenant_users())
        .expect(Method::Get, "roleManagement/directory/roleAssignments", 403, json!({ "error": { "code": "Authorization_RequestDenied", "message": "Insufficient privileges" } }));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "licenses" };
    let err = super::licenses::lenders(&ctx, "e7-sku").await.unwrap_err();
    assert!(err.contains("admin roles"), "{err}");
}

/// Seats short and nobody confirmed: the step is blocked and says who could
/// lend; once you confirm, the plan names whose license it borrows. Lab
/// Billing Admin needs no license, and the VM users come first.
#[tokio::test]
async fn licenses_wait_for_your_confirmation_before_borrowing() {
    let journal = Journal::in_memory().unwrap();
    let mut lab = short_lab();
    let skus = json!({ "value": [{ "skuId": "e7-sku", "skuPartNumber": "Microsoft_365_E7", "prepaidUnits": { "enabled": 25 }, "consumedUnits": 24, "capabilityStatus": "Enabled" }] });
    let api = FakeApi::lenient();
    api.expect(Method::Get, "subscribedSkus", 200, skus.clone());
    expect_lender_reads(&api);
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "licenses" };
    let plan = super::licenses::plan(&ctx).await.unwrap();
    assert_eq!(plan.need, vec!["lab-user1@contoso.onmicrosoft.com".to_owned(), "lab-user2@contoso.onmicrosoft.com".to_owned()], "billing needs none");
    assert_eq!((plan.free, plan.short, plan.confirmed), (Some(1), 1, false));
    assert_eq!(plan.chosen, vec!["old".to_owned()]);
    assert!(api.calls_matching(Method::Get, "lab-billing").is_empty());

    let api = FakeApi::lenient();
    api.expect(Method::Get, "subscribedSkus", 200, skus.clone());
    expect_lender_reads(&api);
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "licenses" };
    let Inspection::Blocked { reason } = steps::Licenses.inspect(&ctx).await.unwrap() else { panic!("blocked while nobody is confirmed") };
    assert!(reason.starts_with("Only 1 Microsoft 365 E7 (Microsoft_365_E7) license(s) are free and 2 lab user(s) need one.") && reason.contains("Borrow licenses"), "{reason}");

    lab.options.license_lenders = vec!["adele".into()];
    let api = FakeApi::lenient();
    api.expect(Method::Get, "subscribedSkus", 200, skus);
    expect_lender_reads(&api);
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "licenses" };
    let Inspection::Needed { changes } = steps::Licenses.inspect(&ctx).await.unwrap() else { panic!("needed once confirmed") };
    assert_eq!(changes[0], "Borrow the Microsoft 365 E7 (Microsoft_365_E7) license of Adele Vance (AdeleV@contoso.onmicrosoft.com); Dehydrate gives it back");
    assert_eq!(changes[1..], ["License lab-user1@contoso.onmicrosoft.com".to_owned(), "License lab-user2@contoso.onmicrosoft.com".to_owned()]);
}

/// Hydrate borrows only when Microsoft says no seat is free, only from a
/// user you confirmed, and records it first; Dehydrate gives it back after
/// the lab's users are gone, with the plans it had.
#[tokio::test]
async fn a_borrowed_license_is_recorded_and_given_back_after_the_lab_users_go() {
    let journal = Journal::in_memory().unwrap();
    let mut lab = short_lab();
    lab.options.personas = vec!["lab-user1".into()];
    lab.options.license_lenders = vec!["megan".into()];
    journal.set_output("abc123", "user:lab-user1", "u1").unwrap();
    let full = json!({ "error": { "code": "Request_BadRequest", "message": "License assignment failed because the subscription does not have any available licenses." } });
    let api = FakeApi::lenient();
    api.expect(Method::Get, "users/u1?$select=assignedLicenses", 200, json!({ "assignedLicenses": [] }))
        .expect(Method::Post, "users/u1/assignLicense", 400, full)
        .expect(Method::Get, "subscribedSkus", 200, json!({ "value": [{ "skuId": "e7-sku", "skuPartNumber": "SPE_E7" }] }))
        .expect(Method::Post, "users/megan/assignLicense", 200, json!({}))
        .expect(Method::Post, "users/u1/assignLicense", 200, json!({}));
    expect_lender_reads(&api);
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "licenses" };
    let message = steps::Licenses.apply(&ctx).await.unwrap();
    assert_eq!(message, "Assigned licenses to 1 persona(s), borrowing 1 from sample users (Dehydrate gives them back).");
    assert_eq!(api.calls_matching(Method::Post, "users/megan/assignLicense"), vec![Some(json!({ "addLicenses": [], "removeLicenses": ["e7-sku"] }))]);
    assert!(api.calls_matching(Method::Post, "users/adele/assignLicense").is_empty(), "never someone you did not confirm");
    let open = journal.open_entries("abc123").unwrap();
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].change.label(), "Microsoft 365 E7 (SPE_E7) license borrowed from Megan Bowen (MeganB@contoso.onmicrosoft.com)");
    assert_eq!(super::ledger::key_of(&open[0]).as_deref(), Some("l:megan:e7-sku"));

    // Dehydrate: the persona goes in the first pass, the license goes back last.
    journal.record("abc123", "personas", &Change::Created { label: "User lab-user1".into(), delete_url: "https://graph.microsoft.com/v1.0/users/u1".into(), purge_url: None }).unwrap();
    let api = FakeApi::lenient();
    api.expect(Method::Delete, "users/u1", 204, Value::Null)
        .expect(Method::Get, "users/megan?$select=id,assignedLicenses", 200, json!({ "id": "megan", "assignedLicenses": [] }))
        .expect(Method::Post, "users/megan/assignLicense", 200, json!({}));
    let report = dehydrate(&lab, &api, &journal, &[], |_| {}).await.unwrap();
    let calls: Vec<String> = api.calls.lock().unwrap().iter().filter(|(m, _, _)| *m != Method::Get).map(|(m, u, _)| format!("{} {u}", m.as_str())).collect();
    let deleted = calls.iter().position(|c| c.ends_with("/users/u1")).expect("persona deleted");
    let given = calls.iter().position(|c| c.contains("users/megan/assignLicense")).expect("license given back");
    assert!(deleted < given, "{calls:?}");
    assert_eq!(api.calls_matching(Method::Post, "users/megan/assignLicense"), vec![Some(json!({ "addLicenses": [{ "skuId": "e7-sku", "disabledPlans": ["plan-x"] }], "removeLicenses": [] }))]);
    assert!(report.removed.iter().any(|r| r == "Gave back: Microsoft 365 E7 (SPE_E7) license borrowed from Megan Bowen (MeganB@contoso.onmicrosoft.com)"), "{:?}", report.removed);
    assert!(journal.open_entries("abc123").unwrap().is_empty());
}

/// No seat free to give back: kept for the next Dehydrate while other items
/// are still there, left as it is (with what to do) once nothing else is.
#[tokio::test]
async fn a_license_without_a_free_seat_is_retried_then_left_with_advice() {
    let full = json!({ "error": { "code": "Request_BadRequest", "message": "CountViolation: does not have any available licenses." } });
    let prior = json!({ "addLicenses": [{ "skuId": "e7-sku", "disabledPlans": [] }], "removeLicenses": [] });
    let url = "https://graph.microsoft.com/v1.0/users/megan/assignLicense";
    let script = |api: &FakeApi| {
        api.expect(Method::Get, "users/megan?", 200, json!({ "id": "megan", "assignedLicenses": [] }));
        for _ in 0..4 {
            api.expect(Method::Post, "users/megan/assignLicense", 400, full.clone());
        }
    };
    let api = FakeApi::new();
    script(&api);
    let Err(err) = super::licenses::give_back(&api, url, &prior, false).await else { panic!("kept open") };
    assert!(err.contains("Dehydrate again"), "{err}");
    let api = FakeApi::new();
    script(&api);
    let Ok(UndoOutcome::Drifted(reason)) = super::licenses::give_back(&api, url, &prior, true).await else { panic!("left as is") };
    assert!(reason.starts_with("Left as is: no seat") && reason.contains("Microsoft 365 admin center"), "{reason}");
    // The user is gone, or holds it again already.
    let api = FakeApi::new();
    api.expect(Method::Get, "users/megan?", 404, json!({}));
    assert!(matches!(super::licenses::give_back(&api, url, &prior, true).await, Ok(UndoOutcome::Drifted(r)) if r.contains("no longer exists")));
    let api = FakeApi::new();
    api.expect(Method::Get, "users/megan?", 200, json!({ "assignedLicenses": [{ "skuId": "E7-SKU" }] }));
    assert!(matches!(super::licenses::give_back(&api, url, &prior, true).await, Ok(UndoOutcome::Removed)));
}

/// A license borrowed on another computer is on the lab's list in the
/// tenant: Dehydrate here records it (still lent) so it is given back.
#[tokio::test]
async fn a_license_borrowed_on_another_computer_is_found_on_the_lab_list() {
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "groupId", "g1").unwrap();
    let api = FakeApi::lenient();
    api.expect(Method::Get, "groups/g1/extensions/", 200, json!({ "made": "l:megan:e7-sku l:adele:e7-sku" }))
        .expect(Method::Get, "users/megan?", 200, json!({ "id": "megan", "displayName": "Megan Bowen", "userPrincipalName": "MeganB@contoso.onmicrosoft.com", "assignedLicenses": [] }))
        .expect(Method::Get, "users/adele?", 200, json!({ "id": "adele", "displayName": "Adele Vance", "userPrincipalName": "AdeleV@contoso.onmicrosoft.com", "assignedLicenses": [{ "skuId": "e7-sku" }] }))
        .expect(Method::Get, "subscribedSkus", 200, json!({ "value": [{ "skuId": "e7-sku", "skuPartNumber": "SPE_E5" }] }));
    let found = super::ledger::adopt(&lab(), &api, &journal).await.unwrap();
    assert_eq!(found.count, 1, "Adele has hers back already");
    let open = journal.open_entries("abc123").unwrap();
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].change.label(), "Microsoft 365 E5 (SPE_E5) license borrowed from Megan Bowen (MeganB@contoso.onmicrosoft.com)");
    assert!(super::licenses::is_borrow(&open[0].change));
}

const SUB: &str = "22222222-2222-2222-2222-222222222222";

/// Defender CSPM turned on by this lab on another computer is on the lab's
/// list in the tenant: here it is recorded, Save cost turns it off again,
/// and the list no longer names it.
#[tokio::test]
async fn a_defender_plan_turned_on_from_another_computer_is_turned_off_by_save_cost_here() {
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "groupId", "g1").unwrap();
    // The other computer's record, as it lists it.
    let theirs = Journal::in_memory().unwrap();
    theirs.record("abc123", scenarios::PLANS_STEP, &scenarios::plan_change(SUB, "CloudPosture", "Free").unwrap()).unwrap();
    let key = super::ledger::key_of(&theirs.open_entries("abc123").unwrap()[0]).unwrap();
    assert_eq!(key, format!("p:CloudPosture:Free:{SUB}"));
    let api = FakeApi::lenient();
    // A key for a plan the step never turns on, or one already back, is left alone.
    api.expect(Method::Get, "groups/g1/extensions/", 200, json!({ "made": format!("{key} p:Containers:Free:{SUB} p:KeyVaults:Free:{SUB} l:megan:e7-sku") }))
        .expect(Method::Get, "pricings/CloudPosture?", 200, json!({"properties": {"pricingTier": "Standard"}}))
        .expect(Method::Get, "pricings/KeyVaults?", 200, json!({"properties": {"pricingTier": "Free"}}));
    let found = super::ledger::adopt(&lab(), &api, &journal).await.unwrap();
    assert_eq!(found.count, 1);
    // The billing check names it while it is on.
    api.expect(Method::Get, "pricings/CloudPosture?", 200, json!({"properties": {"pricingTier": "Standard"}}));
    let billing = sweep::still_billing(&lab(), &api, &journal).await.unwrap();
    assert!(billing.leftovers.iter().any(|l| l.kind == "Defender for Cloud plan" && l.name == format!("Defender CSPM on subscription {SUB}")), "{:?}", billing.leftovers);
    // Save cost puts the tier back and takes the key off the list.
    api.expect(Method::Get, "pricings/CloudPosture?", 200, json!({"properties": {"pricingTier": "Standard"}}))
        .expect(Method::Put, "pricings/CloudPosture?", 200, json!({}))
        .expect(Method::Get, "groups/g1/extensions/", 200, json!({ "made": format!("{key} l:megan:e7-sku") }))
        .expect(Method::Patch, "extensions/com.e7labhydrator.grants", 204, json!({}));
    let report = crate::engine::remove_billable(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(report.removed, vec![format!("Defender CSPM on subscription {SUB}")]);
    let put = api.calls_matching(Method::Put, "pricings/CloudPosture?");
    assert_eq!(put[0].as_ref().unwrap().pointer("/properties/pricingTier").unwrap(), "Free");
    let patched = api.calls_matching(Method::Patch, "extensions/com.e7labhydrator.grants")[0].clone().unwrap();
    assert_eq!(patched["made"], "l:megan:e7-sku");
}

/// A Defender plan is a setting of one subscription: a lab in another
/// subscription of the tenant does not keep it on, and one in the same
/// subscription does, with a line that says so.
#[tokio::test]
async fn save_cost_keeps_a_defender_plan_only_for_a_lab_in_the_same_subscription() {
    let journal = Journal::in_memory().unwrap();
    journal.record("abc123", scenarios::PLANS_STEP, &scenarios::plan_change(SUB, "CloudPosture", "Free").unwrap()).unwrap();
    journal.set_step("xyz789", scenarios::PLANS_STEP, StepState::Done, "").unwrap();
    let mut ctx = lab();
    ctx.other_labs = vec![crate::engine::OtherLab { lab_id: "xyz789".into(), subscription_id: SUB.into() }];
    let api = FakeApi::lenient();
    let report = crate::engine::remove_billable(&ctx, &api, &journal, &[], |_| {}).await.unwrap();
    assert!(report.removed.is_empty());
    assert!(report.residuals.iter().any(|r| r.reason.starts_with("Kept: lab xyz789 still uses it")), "{:?}", report.residuals);
    assert!(api.calls_matching(Method::Put, "pricings/").is_empty());

    ctx.other_labs = vec![crate::engine::OtherLab { lab_id: "xyz789".into(), subscription_id: "33333333-3333-3333-3333-333333333333".into() }];
    api.expect(Method::Get, "pricings/CloudPosture?", 200, json!({"properties": {"pricingTier": "Standard"}}))
        .expect(Method::Put, "pricings/CloudPosture?", 200, json!({}));
    let report = crate::engine::remove_billable(&ctx, &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(report.removed, vec![format!("Defender CSPM on subscription {SUB}")]);
}

/// Steps the lab's options left out built nothing: Save cost neither prices
/// them nor marks them as removed, and the Defender plans are never priced
/// as part of a resource group.
#[test]
fn save_cost_prices_only_what_was_built() {
    let journal = Journal::in_memory().unwrap();
    let catalog = steps::catalog();
    for step in ["session-host", "juice-shop", scenarios::CLOUD_STEP] {
        journal.set_step("abc123", step, StepState::Done, "Not chosen in Lab options.").unwrap();
    }
    journal.set_step("abc123", scenarios::PLANS_STEP, StepState::Done, "Defender CSPM and Defender for Key Vault are on for the subscription.").unwrap();
    let preview = crate::engine::billable_preview(&journal, "abc123", &catalog, 0).unwrap();
    assert_eq!(preview.monthly_usd, 0, "{:?}", preview.items);
    // With the resource group on record, a VM built in it counts; a left-out one does not.
    journal.record("abc123", "resource-group", &Change::Created { label: "Resource group rg-e7lab-abc123".into(), delete_url: format!("https://management.azure.com/subscriptions/{SUB}/resourceGroups/rg-e7lab-abc123?api-version=2021-04-01"), purge_url: None }).unwrap();
    journal.set_step("abc123", "session-host", StepState::Done, "VM ready.").unwrap();
    let preview = crate::engine::billable_preview(&journal, "abc123", &catalog, 0).unwrap();
    let ids: Vec<&str> = preview.items.iter().map(|i| i.step_id.as_str()).collect();
    assert!(ids.contains(&"session-host") && !ids.contains(&"juice-shop") && !ids.contains(&scenarios::PLANS_STEP), "{ids:?}");
}

#[tokio::test]
async fn save_cost_leaves_steps_that_were_not_chosen_as_they_are() {
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", "juice-shop", StepState::Done, "Not chosen in Lab options.").unwrap();
    let api = FakeApi::lenient();
    crate::engine::remove_billable(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(journal.step_state("abc123", "juice-shop").unwrap(), StepState::Done);
}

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

/// A Dehydrate that could not undo everything still forgets what you
/// confirmed about what it did undo, and the VM that went with the resource
/// group, so the next Hydrate asks and builds again.
#[tokio::test]
async fn a_partial_dehydrate_forgets_confirmations_and_what_went_with_the_group() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.record("abc123", "resource-group", &Change::Created { label: "Resource group rg-e7lab-abc123".into(), delete_url: format!("https://management.azure.com/subscriptions/{SUB}/resourceGroups/rg-e7lab-abc123?api-version=2021-04-01"), purge_url: None }).unwrap();
    journal.record("abc123", "tap-policy", &Change::Patched {
        label: "Temporary Access Pass policy".into(), url: "https://graph.microsoft.com/v1.0/policies/tap".into(), restore_method: "PATCH".into(),
        prior: json!({"state": "disabled"}), applied: json!({"state": "enabled"}), compare_keys: vec!["state".into()],
    }).unwrap();
    journal.set_step("abc123", "session-host", StepState::Done, "VM ready.").unwrap();
    journal.set_step("abc123", "juice-shop", StepState::Done, "Not chosen in Lab options.").unwrap();
    journal.set_output("abc123", "attested:perception", "2026-12-01").unwrap();
    journal.set_output("abc123", "attested:tap-policy", "2026-12-01").unwrap();
    api.expect(Method::Get, "policies/tap", 200, json!({"state": "enabled"}))
        .expect(Method::Patch, "policies/tap", 500, json!({"error": {"code": "InternalServerError", "message": "try later"}}));
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert!(report.residuals.iter().any(|r| r.label == "Temporary Access Pass policy"), "{report:?}");
    assert_eq!(journal.output("abc123", "attested:perception").unwrap(), None);
    assert!(journal.output("abc123", "attested:tap-policy").unwrap().is_some(), "still in place, so still confirmed");
    assert_eq!(journal.step_state("abc123", "session-host").unwrap(), StepState::Pending);
    assert_eq!(journal.step_state("abc123", "juice-shop").unwrap(), StepState::Done, "never built");
}

/// After a Dehydrate that kept tenant-wide settings by choice, the lab can
/// move to another subscription; its own resources still there stop it.
#[test]
fn a_dehydrated_lab_can_switch_subscription_unless_its_resources_remain() {
    let journal = Journal::in_memory().unwrap();
    let other = "33333333-3333-3333-3333-333333333333";
    journal.record("abc123", "tap-policy", &Change::Patched {
        label: "Temporary Access Pass policy".into(), url: "https://graph.microsoft.com/v1.0/policies/tap".into(), restore_method: "PATCH".into(),
        prior: json!({"state": "disabled"}), applied: json!({"state": "enabled"}), compare_keys: vec!["state".into()],
    }).unwrap();
    journal.record("abc123", scenarios::PLANS_STEP, &scenarios::plan_change(SUB, "CloudPosture", "Free").unwrap()).unwrap();
    assert_eq!(crate::engine::subscription_switch_blocker(&journal, "abc123", SUB, other).unwrap(), None);
    journal.record("abc123", "resource-group", &Change::Created { label: "Resource group rg-e7lab-abc123".into(), delete_url: format!("https://management.azure.com/subscriptions/{SUB}/resourceGroups/rg-e7lab-abc123?api-version=2021-04-01"), purge_url: None }).unwrap();
    let why = crate::engine::subscription_switch_blocker(&journal, "abc123", SUB, other).unwrap().unwrap();
    assert!(why.contains("Resource group rg-e7lab-abc123") && why.contains("Dehydrate the lab"), "{why}");
    assert_eq!(crate::engine::subscription_switch_blocker(&journal, "abc123", SUB, SUB).unwrap(), None);
}

/// Licenses given under an earlier license option are still the lab's:
/// Save cost takes them back too, also with no license option now, and the
/// licenses borrowed from sample users go back to them once seats are free.
#[tokio::test]
async fn save_cost_returns_every_license_the_lab_gave_and_gives_borrowed_ones_back() {
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", &super::licenses::assigned_key("u1"), "sku-a").unwrap();
    journal.set_step("abc123", "licenses", StepState::Done, "Assigned licenses to 1 persona(s).").unwrap();
    let lender = super::licenses::Lender { id: "megan".into(), display_name: "Megan Bowen".into(), upn: "MeganB@contoso.onmicrosoft.com".into(), enabled: true, disabled_plans: vec![] };
    journal.record("abc123", "licenses", &super::licenses::borrow_change(&lender, "sku-a", "E5")).unwrap();
    let mut ctx = lab();
    ctx.options.license_sku_id = String::new();
    let api = FakeApi::lenient();
    api.expect(Method::Get, "users/u1?$select=userPrincipalName,assignedLicenses", 200, json!({"userPrincipalName": "lab-user1@contoso.onmicrosoft.com", "assignedLicenses": [{"skuId": "sku-a"}]}))
        .expect(Method::Post, "users/u1/assignLicense", 200, json!({}))
        .expect(Method::Get, "users/megan?", 200, json!({"id": "megan", "assignedLicenses": []}))
        .expect(Method::Post, "users/megan/assignLicense", 200, json!({}));
    let report = remove_billable(&ctx, &api, &journal, &["u1".to_string()], |_| {}).await.unwrap();
    let posted = api.calls_matching(Method::Post, "users/u1/assignLicense");
    assert_eq!(posted[0].as_ref().unwrap()["removeLicenses"], json!(["sku-a"]));
    assert!(report.removed.iter().any(|r| r.contains("Megan Bowen")), "{report:?}");
    assert!(journal.open_entries("abc123").unwrap().is_empty(), "the loan is closed");
    assert_eq!(journal.output("abc123", &super::licenses::assigned_key("u1")).unwrap(), None);
    assert_eq!(journal.step_state("abc123", "licenses").unwrap(), StepState::Pending);
}

/// A change of the license option takes the earlier license back from each
/// persona while it gives the new one.
#[tokio::test]
async fn a_new_license_option_takes_the_earlier_license_back() {
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "user:lab-user1", "u1").unwrap();
    journal.set_output("abc123", &super::licenses::assigned_key("u1"), "sku-a").unwrap();
    let mut ctx = lab();
    ctx.options.license_sku_id = "sku-b".into();
    let api = FakeApi::lenient();
    api.expect(Method::Get, "users/u1?$select=assignedLicenses", 200, json!({"assignedLicenses": [{"skuId": "sku-a"}]}))
        .expect(Method::Post, "users/u1/assignLicense", 200, json!({}));
    let step_ctx = StepCtx { lab: &ctx, api: &api, journal: &journal, step_id: "licenses" };
    steps::Licenses.apply(&step_ctx).await.unwrap();
    let posted = api.calls_matching(Method::Post, "users/u1/assignLicense");
    assert_eq!(posted[0].as_ref().unwrap()["removeLicenses"], json!(["sku-a"]));
    assert_eq!(posted[0].as_ref().unwrap()["addLicenses"][0]["skuId"], "sku-b");
    assert_eq!(journal.output("abc123", &super::licenses::assigned_key("u1")).unwrap().as_deref(), Some("sku-b"));
}

// ---- Pre-flight: your admin role and the lab's Azure subscription ----

const SUB_READ: &str = "22222222-2222-2222-2222-222222222222?api-version=2022-12-01";

/// A tenant where you are an active Global Administrator and Owner of an
/// enabled subscription; each test changes one thing.
fn ready_tenant(api: &FakeApi, subscription_state: &str, policies: serde_json::Value) {
    api.expect(Method::Get, "microsoft.graph.directoryRole", 200, json!({"value": [{"id": "d1", "roleTemplateId": preflight::GLOBAL_ADMIN}]}))
        .expect(Method::Get, "roleAssignmentScheduleInstances", 200, json!({"value": [{"roleDefinitionId": preflight::GLOBAL_ADMIN, "endDateTime": null}]}))
        .expect(Method::Get, SUB_READ, 200, json!({"displayName": "Lab sub", "state": subscription_state}))
        .expect(Method::Get, "Microsoft.Authorization/permissions", 200, json!({"value": [{"actions": ["*"], "notActions": []}]}))
        .expect(Method::Get, "conditionalAccess/policies", 200, json!({"value": policies}));
}

fn preflight_then_group() -> Vec<Box<dyn Step>> {
    vec![Box::new(preflight::Preflight), Box::new(LabGroup)]
}

#[test]
fn the_preflight_is_the_first_step() {
    assert_eq!(preflight::Preflight.info().id, preflight::STEP_ID);
    assert_eq!(steps::catalog()[0].info().id, preflight::STEP_ID);
}

#[test]
fn role_rights_follow_azure_wildcards() {
    let wanted = "Microsoft.Authorization/roleAssignments/write";
    assert!(preflight::action_matches("*", wanted));
    assert!(preflight::action_matches("Microsoft.Authorization/*", wanted));
    assert!(preflight::action_matches("microsoft.authorization/*/write", wanted));
    assert!(!preflight::action_matches("*/read", wanted));
    // Owner and User Access Administrator may give roles; Contributor may not.
    assert!(preflight::can_assign_roles(&[json!({"actions": ["*"], "notActions": []})]));
    assert!(preflight::can_assign_roles(&[json!({"actions": ["*/read", "Microsoft.Authorization/*", "Microsoft.Support/*"]})]));
    assert!(!preflight::can_assign_roles(&[json!({"actions": ["*"], "notActions": ["Microsoft.Authorization/*/Delete", "Microsoft.Authorization/*/Write", "Microsoft.Authorization/elevateAccess/Action"]})]));
    assert!(!preflight::can_assign_roles(&[]));
}

#[tokio::test]
async fn preflight_passes_and_says_what_it_read() {
    let api = FakeApi::lenient();
    ready_tenant(&api, "Enabled", json!([]));
    let journal = Journal::in_memory().unwrap();
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: preflight::STEP_ID };
    let Inspection::Done { evidence } = preflight::Preflight.inspect(&ctx).await.unwrap() else { panic!("not done") };
    assert_eq!(evidence, "Ready: admin@contoso.onmicrosoft.com is an active Global Administrator; subscription \"Lab sub\" is switched on; you can give roles on \"Lab sub\".");
    assert!(api.calls.lock().unwrap().iter().all(|(m, _, _)| *m == Method::Get));
}

#[tokio::test]
async fn without_global_administrator_hydrate_stops_before_any_change() {
    let api = FakeApi::lenient();
    api.expect(Method::Get, "microsoft.graph.directoryRole", 200, json!({"value": [{"id": "d2", "roleTemplateId": "f28a1f50-f6e7-4571-818b-6a12f2af6b6c"}]}))
        .expect(Method::Get, "roleEligibilityScheduleInstances", 200, json!({"value": []}))
        .expect(Method::Get, SUB_READ, 200, json!({"displayName": "Lab sub", "state": "Enabled"}))
        .expect(Method::Get, "Microsoft.Authorization/permissions", 200, json!({"value": [{"actions": ["*"]}]}));
    let journal = Journal::in_memory().unwrap();
    let err = hydrate(&lab(), &api, &journal, &preflight_then_group(), &[], |_| {}).await.unwrap_err();
    assert!(err.starts_with(preflight::STOP), "{err}");
    assert!(err.contains("is not a Global Administrator of this tenant"), "{err}");
    // Nothing after the pre-flight was read or built.
    assert!(api.calls.lock().unwrap().iter().all(|(m, u, _)| *m == Method::Get && !u.contains("/groups?$filter")));
    let steps = journal.steps("abc123").unwrap();
    let pre = steps.iter().find(|s| s.step_id == preflight::STEP_ID).unwrap();
    assert_eq!(pre.state, StepState::Pending);
    assert!(pre.message.starts_with(BLOCKED));
    assert!(steps.iter().all(|s| s.step_id != "lab-group"));
    // The command line does not try such a run again.
    assert!(crate::cli::is_refusal(&err));
}

#[tokio::test]
async fn a_global_administrator_role_waiting_in_pim_is_named_with_how_to_activate_it() {
    let api = FakeApi::lenient();
    api.expect(Method::Get, "microsoft.graph.directoryRole", 200, json!({"value": []}))
        .expect(Method::Get, "roleEligibilityScheduleInstances", 200, json!({"value": [{"roleDefinitionId": preflight::GLOBAL_ADMIN}]}))
        .expect(Method::Get, SUB_READ, 200, json!({"displayName": "Lab sub", "state": "Enabled"}))
        .expect(Method::Get, "Microsoft.Authorization/permissions", 200, json!({"value": [{"actions": ["*"]}]}));
    let journal = Journal::in_memory().unwrap();
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: preflight::STEP_ID };
    let Inspection::Blocked { reason } = preflight::Preflight.inspect(&ctx).await.unwrap() else { panic!("not blocked") };
    assert!(reason.contains("Privileged Identity Management lists the role for you: activate it"), "{reason}");
}

#[tokio::test]
async fn an_activation_ending_soon_is_a_note_not_a_stop() {
    let api = FakeApi::lenient();
    let soon = (chrono::Utc::now() + chrono::Duration::minutes(30)).to_rfc3339();
    api.expect(Method::Get, "microsoft.graph.directoryRole", 200, json!({"value": [{"roleTemplateId": preflight::GLOBAL_ADMIN}]}))
        .expect(Method::Get, "roleAssignmentScheduleInstances", 200, json!({"value": [{"roleDefinitionId": preflight::GLOBAL_ADMIN, "endDateTime": soon}]}))
        .expect(Method::Get, SUB_READ, 200, json!({"displayName": "Lab sub", "state": "Enabled"}))
        .expect(Method::Get, "Microsoft.Authorization/permissions", 200, json!({"value": [{"actions": ["*"]}]}));
    let journal = Journal::in_memory().unwrap();
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: preflight::STEP_ID };
    let Inspection::Done { evidence } = preflight::Preflight.inspect(&ctx).await.unwrap() else { panic!("not done") };
    assert!(evidence.contains("Also: Your Global Administrator activation ends in"), "{evidence}");
}

#[tokio::test]
async fn a_switched_off_subscription_stops_hydrate_with_why() {
    let api = FakeApi::lenient();
    api.expect(Method::Get, "microsoft.graph.directoryRole", 200, json!({"value": [{"roleTemplateId": preflight::GLOBAL_ADMIN}]}))
        .expect(Method::Get, SUB_READ, 200, json!({"displayName": "Visual Studio Enterprise", "state": "Disabled"}));
    let journal = Journal::in_memory().unwrap();
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: preflight::STEP_ID };
    let Inspection::Blocked { reason } = preflight::Preflight.inspect(&ctx).await.unwrap() else { panic!("not blocked") };
    assert!(reason.contains("\"Visual Studio Enterprise\" is switched off (Disabled)"), "{reason}");
    // A switched-off subscription is not asked about roles.
    assert!(api.calls_matching(Method::Get, "Microsoft.Authorization/permissions").is_empty());
    // Overdue payment still works: a note only.
    let api = FakeApi::lenient();
    ready_tenant(&api, "PastDue", json!([]));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: preflight::STEP_ID };
    let Inspection::Done { evidence } = preflight::Preflight.inspect(&ctx).await.unwrap() else { panic!("not done") };
    assert!(evidence.contains("Payment for the Azure subscription \"Lab sub\" is overdue"), "{evidence}");
}

#[tokio::test]
async fn without_owner_rights_a_global_administrator_is_shown_how_to_allow_it() {
    let api = FakeApi::lenient();
    api.expect(Method::Get, "microsoft.graph.directoryRole", 200, json!({"value": [{"roleTemplateId": preflight::GLOBAL_ADMIN}]}))
        .expect(Method::Get, SUB_READ, 200, json!({"displayName": "Lab sub", "state": "Enabled"}))
        .expect(Method::Get, "Microsoft.Authorization/permissions", 200, json!({"value": [{"actions": ["*"], "notActions": ["Microsoft.Authorization/*/Write"]}]}));
    let journal = Journal::in_memory().unwrap();
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: preflight::STEP_ID };
    let Inspection::Blocked { reason } = preflight::Preflight.inspect(&ctx).await.unwrap() else { panic!("not blocked") };
    assert!(reason.contains("Access management for Azure resources > Yes"), "{reason}");
    assert!(reason.contains("ask a subscription Owner to add admin@contoso.onmicrosoft.com as Owner"), "{reason}");
    // Owner waiting in Azure PIM: how to switch it on instead.
    let api = FakeApi::lenient();
    api.expect(Method::Get, "microsoft.graph.directoryRole", 200, json!({"value": [{"roleTemplateId": preflight::GLOBAL_ADMIN}]}))
        .expect(Method::Get, SUB_READ, 200, json!({"displayName": "Lab sub", "state": "Enabled"}))
        .expect(Method::Get, "Microsoft.Authorization/permissions", 200, json!({"value": [{"actions": ["*/read"]}]}))
        .expect(Method::Get, "roleEligibilityScheduleInstances?api-version", 200, json!({"value": [{"properties": {"roleDefinitionId": "/subscriptions/x/providers/Microsoft.Authorization/roleDefinitions/8e3af657-a8ff-443c-a75c-2fe8c4bcb635"}}]}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: preflight::STEP_ID };
    let Inspection::Blocked { reason } = preflight::Preflight.inspect(&ctx).await.unwrap() else { panic!("not blocked") };
    assert!(reason.contains("You can be Owner of \"Lab sub\", but the role is not switched on"), "{reason}");
}

#[tokio::test]
async fn a_failed_read_is_a_note_and_hydrate_goes_on() {
    let api = FakeApi::lenient();
    // Graph throttles the role read; the subscription is fine.
    api.expect(Method::Get, "microsoft.graph.directoryRole", 503, json!({"error": {"code": "ServiceUnavailable", "message": "Try later"}}))
        .expect(Method::Get, SUB_READ, 200, json!({"displayName": "Lab sub", "state": "Enabled"}))
        .expect(Method::Get, "Microsoft.Authorization/permissions", 200, json!({"value": [{"actions": ["*"]}]}));
    let journal = Journal::in_memory().unwrap();
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: preflight::STEP_ID };
    let Inspection::Done { evidence } = preflight::Preflight.inspect(&ctx).await.unwrap() else { panic!("not done") };
    assert!(evidence.contains("Could not check that admin@contoso.onmicrosoft.com is an active Global Administrator"), "{evidence}");
}

#[tokio::test]
async fn a_policy_that_would_keep_lab_users_out_is_named_with_the_group_to_exclude() {
    let api = FakeApi::lenient();
    ready_tenant(&api, "Enabled", json!([
        {"displayName": "Require compliant device", "state": "enabled", "conditions": {"users": {"includeUsers": ["All"], "excludeGroups": []}}, "grantControls": {"builtInControls": ["compliantDevice"]}},
        {"displayName": "Excluded already", "state": "enabled", "conditions": {"users": {"includeUsers": ["All"], "excludeGroups": ["g1"]}}, "grantControls": {"builtInControls": ["block"]}},
        {"displayName": "Report only", "state": "enabledForReportingButNotEnforced", "conditions": {"users": {"includeUsers": ["All"]}}, "grantControls": {"builtInControls": ["block"]}},
        {"displayName": "MFA for all", "state": "enabled", "conditions": {"users": {"includeUsers": ["All"]}}, "grantControls": {"builtInControls": ["mfa"]}}
    ]));
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "groupId", "g1").unwrap();
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: preflight::STEP_ID };
    let Inspection::Done { evidence } = preflight::Preflight.inspect(&ctx).await.unwrap() else { panic!("not done") };
    assert!(evidence.contains("Conditional Access policy \"Require compliant device\" applies to every user and needs a managed device"), "{evidence}");
    assert!(evidence.contains("LAB-E7-abc123"), "{evidence}");
    assert!(!evidence.contains("Excluded already") && !evidence.contains("Report only") && !evidence.contains("MFA for all"), "{evidence}");
}

#[tokio::test]
async fn a_preflight_that_passed_before_shows_blocked_when_it_no_longer_does() {
    let api = FakeApi::lenient();
    api.expect(Method::Get, "microsoft.graph.directoryRole", 200, json!({"value": []}))
        .expect(Method::Get, SUB_READ, 200, json!({"displayName": "Lab sub", "state": "Enabled"}))
        .expect(Method::Get, "Microsoft.Authorization/permissions", 200, json!({"value": [{"actions": ["*"]}]}));
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", preflight::STEP_ID, StepState::Done, "Ready.").unwrap();
    let steps: Vec<Box<dyn Step>> = vec![Box::new(preflight::Preflight)];
    let planned = plan(&lab(), &api, &journal, &steps).await.unwrap();
    assert_eq!(planned[0].state, StepState::Pending);
    assert!(matches!(&planned[0].inspection, Inspection::Blocked { reason } if reason.starts_with(preflight::STOP)));
}

#[tokio::test]
async fn a_lab_user_whose_sign_in_is_off_is_named_but_not_changed() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "user:lab-user1", "u1").unwrap();
    api.expect(Method::Get, "/users/lab-user1", 200, json!({"id": "u1", "employeeType": "E7 Lab abc123", "accountEnabled": false}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "personas" };
    let Inspection::Done { evidence } = steps::Personas.inspect(&ctx).await.unwrap() else { panic!("not done") };
    assert!(evidence.contains("Sign-in is turned off for lab-user1@contoso.onmicrosoft.com"), "{evidence}");
    assert!(api.calls.lock().unwrap().iter().all(|(m, _, _)| *m == Method::Get));
}

#[tokio::test]
async fn creating_the_foundry_agent_waits_for_a_new_project_to_reach_the_agent_service() {
    use super::foundry::FoundryAgent;
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let agent = json!({"name": "e7lab-abc123-helpdesk", "instance_identity": {"principal_id": "sp1"}});
    api.expect(Method::Get, "agents/e7lab-abc123-helpdesk", 404, json!({"error": {"code": "NotFound"}}))
        // Seen live: the project was made seconds before and the agent service did not know it yet.
        .expect(Method::Post, "agents?", 404, json!({"error": {"code": "NotFound", "message": "Project not found"}}))
        .expect(Method::Post, "agents?", 404, json!({"error": {"code": "NotFound", "message": "Project not found"}}))
        .expect(Method::Post, "agents?", 201, json!({"name": "e7lab-abc123-helpdesk"}))
        .expect(Method::Get, "agents/e7lab-abc123-helpdesk", 200, agent)
        .expect(Method::Get, "servicePrincipals/sp1", 200, json!({"id": "sp1", "displayName": "helpdesk identity"}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "foundry-agent" };
    let message = FoundryAgent.apply(&ctx).await.unwrap();
    assert_eq!(api.calls_matching(Method::Post, "agents?").len(), 3, "the create is sent again until the project is known");
    assert!(message.contains("helpdesk identity"), "{message}");
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1, "the agent is recorded once");
}

#[tokio::test]
async fn a_foundry_project_that_never_reaches_the_agent_service_says_to_continue_later() {
    use super::foundry::FoundryAgent;
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, "agents/e7lab-abc123-helpdesk", 404, json!({"error": {"code": "NotFound"}}));
    for _ in 0..40 {
        api.expect(Method::Post, "agents?", 404, json!({"error": {"code": "NotFound", "message": "Project not found"}}));
    }
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "foundry-agent" };
    let error = FoundryAgent.apply(&ctx).await.unwrap_err();
    assert!(error.contains("not ready for agents yet") && error.contains("Continue hydrating"), "{error}");
    assert_eq!(api.calls_matching(Method::Post, "agents?").len(), 31, "about five minutes of tries, then a clear message");
    assert!(journal.open_entries("abc123").unwrap().is_empty(), "nothing recorded when nothing was made");
}

#[tokio::test]
async fn slow_azure_deletes_run_on_while_the_rest_goes_and_are_checked_together_at_the_end() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    lab_group_rg_entry(&journal);
    let env = "https://management.azure.com/subscriptions/s/resourceGroups/rg-e7lab-abc123/providers/Microsoft.App/managedEnvironments/cae-e7lab-abc123?api-version=2024-03-01";
    journal.record("abc123", "mcp-server", &Change::Created { label: "Container Apps environment cae-e7lab-abc123".into(), delete_url: env.into(), purge_url: None }).unwrap();
    // Seen live: an environment says "ScheduledForDelete" for many minutes.
    api.expect(Method::Delete, "managedEnvironments/cae-e7lab-abc123", 202, json!(null));
    for _ in 0..6 {
        api.expect(Method::Get, "managedEnvironments/cae-e7lab-abc123", 200, json!({"properties": {"provisioningState": "ScheduledForDelete"}}));
    }
    // The group's delete starts without waiting for the environment.
    api.expect(Method::Delete, "resourceGroups/rg-e7lab-abc123?", 202, json!(null));
    for _ in 0..6 {
        api.expect(Method::Get, "resourceGroups/rg-e7lab-abc123?", 200, json!({"properties": {"provisioningState": "Deleting"}}));
    }
    // At the end: both checked on each round until they are gone.
    api.expect(Method::Get, "managedEnvironments/cae-e7lab-abc123", 200, json!({"properties": {"provisioningState": "ScheduledForDelete"}}))
        .expect(Method::Get, "resourceGroups/rg-e7lab-abc123?", 200, json!({"properties": {"provisioningState": "Deleting"}}))
        .expect(Method::Get, "managedEnvironments/cae-e7lab-abc123", 404, json!(null))
        .expect(Method::Get, "resourceGroups/rg-e7lab-abc123?", 404, json!(null));
    let mut said = vec![];
    let report = dehydrate(&lab(), &api, &journal, &[], |m| said.push(m)).await.unwrap();
    assert_eq!(api.remaining(), 0);
    assert!(report.residuals.is_empty(), "{:?}", report.residuals);
    assert_eq!(report.removed.len(), 2, "{:?}", report.removed);
    assert!(journal.open_entries("abc123").unwrap().is_empty());
    assert!(said.iter().any(|m| m.contains("Waiting for Azure to finish deleting")), "{said:?}");
}

#[tokio::test]
async fn an_azure_resource_scheduled_for_delete_counts_as_still_being_deleted() {
    let api = FakeApi::new();
    let env = "https://management.azure.com/subscriptions/s/resourceGroups/rg-e7lab-shared/providers/Microsoft.App/managedEnvironments/e7lab-home?api-version=2024-03-01";
    api.expect(Method::Delete, "managedEnvironments/e7lab-home", 202, json!(null));
    for _ in 0..90 {
        api.expect(Method::Get, "managedEnvironments/e7lab-home", 200, json!({"properties": {"provisioningState": "ScheduledForDelete"}}));
    }
    // The leftover search waits the whole way, as before.
    let error = super::remove_object(&api, env, None).await.unwrap_err();
    assert!(error.starts_with(super::STILL_DELETING), "{error}");
}

// ---------------------------------------------------------------- Perception scenarios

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
    api.expect(Method::Get, "resourceGroups/rg-e7lab-abc123-scenario?", 200, json!({"tags": {"e7lab": "abc123"}, "properties": {"provisioningState": "Succeeded"}}))
        .expect(Method::Get, "deployments/e7lab-scenario", 404, json!({"error": {"code": "DeploymentNotFound", "message": "not found"}}))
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
    assert!(error.contains("still being deleted") && error.contains("Continue hydrating"), "{error}");
    assert!(api.calls_matching(Method::Put, "rg-e7lab-abc123-scenario").is_empty(), "nothing is built into a group being deleted");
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
    assert!(scenarios::no_room("InvalidTemplateDeployment Details: SkuNotAvailable: The requested VM size for resource 'Following SKUs have failed for Capacity Restrictions: Standard_B2ats_v2' is currently not available"));
    assert!(!scenarios::no_room("RequestDisallowedByPolicy: Resource 'vm' was disallowed by policy."));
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
        guide: vec![],
        queries: vec![],
        message: String::new(),
        scope: "azure",
        tenant_wide: false,
        effect: Effect::Create,
        records: vec![],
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
    assert!(error.starts_with("Azure had no room for any of the 1 server sizes the scenario tries in eastus2 right now. It said last: Allocation failed."), "{error}");
}

/// The scenario's resources as Azure makes them under a policy like an
/// internal tenant's (ccb502, read 2026-12-18): storage and vault off the
/// internet, no shared keys, no public containers.
fn policy_world(api: &FakeApi, https_only: bool) {
    api.expect(Method::Get, "storageAccounts/ste7abc123aaaa", 200, json!({"properties": {"allowBlobPublicAccess": false, "allowSharedKeyAccess": false, "supportsHttpsTrafficOnly": https_only, "publicNetworkAccess": "Disabled", "networkAcls": {"defaultAction": "Allow"}}}))
        .expect(Method::Get, "vaults/kv-e7lab-abc123-bbbb?", 200, json!({"properties": {"enableRbacAuthorization": false, "publicNetworkAccess": "Disabled"}}))
        .expect(Method::Get, "vaults/kv-e7lab-abc123-bbbb/secrets/payments-db-password", 200, json!({"properties": {"attributes": {"enabled": true}}}))
        .expect(Method::Get, "networkSecurityGroups/nsg-e7lab-abc123-web", 200, json!({"properties": {"securityRules": [{"name": "allow-ssh-from-internet", "properties": {"access": "Allow"}}]}}))
        .expect(Method::Get, "virtualMachines/vm-e7lab-abc123-web?", 200, json!({"properties": {"vmId": "vm-1", "hardwareProfile": {"vmSize": "Standard_B2ats_v2"}}}))
        .expect(Method::Get, "roleAssignments", 200, json!({"value": [{"properties": {"roleDefinitionId": "/subscriptions/s/providers/Microsoft.Authorization/roleDefinitions/b24988ac-6180-42a0-ab88-20f7382dd24c"}}]}));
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
    assert!(message.contains("with 8 findings") && message.contains("Of the 12 findings, 4 were not set up here"), "{message}");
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
    // The page shows what policy kept out as not set up, never as fixed.
    let view = scenarios::view(&journal, "abc123", "sub-1", &lab.options).unwrap();
    assert!(view.findings.is_empty(), "the step is not Done yet");
    journal.set_step("abc123", scenarios::CLOUD_STEP, StepState::Done, "").unwrap();
    let view = scenarios::view(&journal, "abc123", "sub-1", &lab.options).unwrap();
    let state = |id: &str| view.findings.iter().find(|f| f.id == id).map(|f| f.state).unwrap();
    use crate::engine::scenario_findings::FindingState as S;
    assert_eq!((state("ssh-open"), state("vulnerable-library"), state("sensitive-data"), state("storage-http")), (S::Present, S::Present, S::Present, S::Present));
    assert_eq!((state("public-container"), state("storage-open"), state("shared-key"), state("vault-open")), (S::Blocked, S::Blocked, S::Blocked, S::Blocked));
    assert!(view.findings.iter().filter(|f| f.state == S::Blocked).all(|f| f.note.contains("Azure Policy")));
    assert!(scenarios::view_lines(&view).iter().any(|l| l.starts_with("FINDING  NOT SET UP") && l.contains("reachable from the whole internet")));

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
    // Send the signals again clears when they were sent, so the step runs again.
    journal.set_output("abc123", scenarios::SIGNALS_AT, "2026-12-18 18:00").unwrap();
    crate::scenario_prepare(&journal, "abc123", "signals").unwrap();
    assert!(journal.output("abc123", scenarios::SIGNALS_AT).unwrap().is_none());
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
        .expect(Method::Post, "locations/centralus/alerts/default/simulate", 202, json!(null));
    let lab = scenario_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: scenarios::SIGNALS_STEP };
    assert!(matches!(scenarios::ScenarioSignals.inspect(&ctx).await.unwrap(), Inspection::Needed { .. }));
    let message = scenarios::ScenarioSignals.apply(&ctx).await.unwrap();
    assert!(message.contains("Asked Defender for Cloud for sample alerts (KeyVaults, StorageAccounts)."), "{message}");
    let body = api.calls_matching(Method::Post, "simulate")[0].clone().unwrap();
    assert_eq!(body, json!({"properties": {"kind": "Bundles", "bundles": ["KeyVaults", "StorageAccounts"]}}));
    match scenarios::ScenarioSignals.inspect(&ctx).await.unwrap() {
        Inspection::Done { evidence } => assert!(evidence.starts_with("Signals last sent on ") && evidence.contains("Send the signals again"), "{evidence}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_playbook_list_says_what_the_lab_gives_each_playbook() {
    let journal = Journal::in_memory().unwrap();
    let mut options = scenario_lab().options;
    for step in ["perception-ready", "personas", scenarios::CLOUD_STEP, scenarios::PLANS_STEP] {
        journal.set_step("abc123", step, StepState::Done, "").unwrap();
    }
    journal.set_output("abc123", scenarios::SIGNALS_AT, "2026-12-18 18:00").unwrap();
    let view = scenarios::view(&journal, "abc123", "sub-1", &options).unwrap();
    assert_eq!(view.playbooks.len(), 13);
    let get = |v: &scenarios::ScenarioView, name: &str| v.playbooks.iter().find(|p| p.name == name).cloned().unwrap();
    assert_eq!(get(&view, "Identify attack paths").state, "ready");
    assert_eq!(get(&view, "Identify attack paths").value, "sub-1");
    assert_eq!(get(&view, "Assess identity risks").value, "sub-1 / id-e7lab-abc123-web");
    assert_eq!(get(&view, "Triage alert").state, "ready");
    assert_eq!(get(&view, "Close identity attack paths used in your environment").state, "unavailable");
    assert_eq!(get(&view, "Run web pen test").state, "waiting");
    // With Juice Shop on your domain, the web playbooks get its address.
    options.juice_shop = true;
    options.juice_domain = "contoso.com".into();
    options.juice_host = "juice".into();
    journal.set_step("abc123", "juice-domain", StepState::Done, "").unwrap();
    let view = scenarios::view(&journal, "abc123", "sub-1", &options).unwrap();
    assert_eq!((get(&view, "Run web pen test").state, get(&view, "Run web pen test").value.as_str()), ("ready", "juice.contoso.com"));
    assert_eq!(get(&view, "Protect web app").state, "partly");
    // Before Perception is set up, everything the lab could give waits for it.
    journal.set_step("abc123", "perception-ready", StepState::Pending, "").unwrap();
    let view = scenarios::view(&journal, "abc123", "sub-1", &options).unwrap();
    assert!(view.playbooks.iter().all(|p| p.state == "waiting" || p.state == "unavailable"));
    // Every line reads as whole sentences the window can translate.
    assert!(view.playbooks.iter().all(|p| p.how.ends_with('.')));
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

#[test]
fn the_window_states_the_scenario_cost_the_engine_plans() {
    let app = include_str!("../../../src/App.tsx");
    assert!(app.contains(&format!("const SCENARIO_MONTHLY_USD = {};", scenarios::MONTHLY_USD)));
    assert!(app.contains(&format!("const SCENARIO_MOST_USD = {};", scenarios::most_usd())), "most {}", scenarios::most_usd());
    assert!(app.contains(&format!("const CSPM_USD = \"{:.2}\";", scenarios::CSPM_USD)));
}
