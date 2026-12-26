//! Global Secure Access: the tenant, its traffic profiles and the client on the VM.

use super::*;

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

/// A state this version does not know is neither on nor off: it is named, and nothing is changed.
#[tokio::test]
async fn an_unknown_state_changes_nothing() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = lab();
    journal.set_output("abc123", "groupId", "g1").unwrap();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "x" };
    let paused = json!({"value": [{"id": "p1", "name": "Microsoft profile", "state": "paused", "trafficForwardingType": "m365"}]});
    api.expect(Method::Get, "tenantStatus", 200, json!({"onboardingStatus": "suspended"}))
        .expect(Method::Get, "forwardingProfiles", 200, paused.clone())
        .expect(Method::Get, "forwardingProfiles", 200, paused)
        .expect(Method::Get, "mobileDeviceManagementPolicies", 200, json!({"appliesTo": "filtered"}))
        .expect(Method::Get, "mobileDeviceManagementPolicies", 200, json!({"appliesTo": "filtered"}));
    let blocked = |found: Inspection, state: &str| assert!(matches!(&found, Inspection::Blocked { reason } if reason.contains(state) && reason.contains("changed nothing")), "{found:?}");
    blocked(super::gsa::GsaTenant.inspect(&ctx).await.unwrap(), "(suspended)");
    blocked(super::gsa::GsaProfiles.inspect(&ctx).await.unwrap(), "Microsoft profile that this version of the app does not know (paused)");
    assert!(super::gsa::GsaProfiles.apply(&ctx).await.is_err());
    blocked(MdmScope.inspect(&ctx).await.unwrap(), "(filtered)");
    assert!(MdmScope.apply(&ctx).await.is_err());
    assert_eq!(api.remaining(), 0);
    assert!(journal.open_entries("abc123").unwrap().is_empty());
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
async fn a_profile_not_listed_yet_is_left_to_the_end_of_the_run_and_names_no_button() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "gsa-profiles" };
    // Minutes after activation: the Microsoft traffic profile is listed (still off), the Internet one is not yet.
    api.expect(Method::Get, "forwardingProfiles", 200, json!({"value": [{"id": "p1", "name": "Microsoft traffic forwarding profile", "state": "disabled", "trafficForwardingType": "m365"}]}))
        .expect(Method::Patch, "forwardingProfiles/p1", 204, json!({}));
    let error = super::gsa::GsaProfiles.apply(&ctx).await.unwrap_err();
    assert!(error.starts_with(super::SETTLING), "expected for a few minutes: the run asks again at its end: {error}");
    assert!(error.contains("Enabled Microsoft traffic forwarding profile.") && error.contains("does not list the Internet access profile yet"), "{error}");
    // The run adds when it asks again, and the button only once it has given up.
    assert!(!error.contains("Continue hydrating"), "the button is locked while the run is going: {error}");
    assert_eq!(api.calls_matching(Method::Patch, "forwardingProfiles/p1").len(), 1, "what is listed is still enabled");
}

/// A conflict on Activate means that the tenant is activated already, or
/// that it is busy with something else: only the tenant's state tells.
#[tokio::test]
async fn a_conflict_on_activation_is_only_done_when_the_tenant_says_so() {
    for (then, done) in [("onboardingInProgress", true), ("offboarded", false)] {
        let api = FakeApi::lenient();
        let journal = Journal::in_memory().unwrap();
        api.expect(Method::Get, "tenantStatus", 200, json!({"onboardingStatus": "offboarded"}))
            .expect(Method::Post, "networkAccess", 409, json!({"error": {"code": "Conflict", "message": "Another operation is in progress."}}))
            .expect(Method::Get, "tenantStatus", 200, json!({"onboardingStatus": then}));
        let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "gsa-tenant" };
        assert_eq!(super::gsa::GsaTenant.apply(&ctx).await.is_ok(), done, "{then}");
    }
}

/// Enabled is not enough: Microsoft gives a profile to assigned users only.
#[tokio::test]
async fn an_enabled_profile_nobody_is_assigned_to_is_not_done_and_gets_the_lab_group() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "groupId", "g1").unwrap();
    let lab = lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "gsa-profiles" };
    let profiles = json!({"value": [
        {"id": "p1", "name": "Microsoft profile", "state": "enabled", "trafficForwardingType": "m365", "associations": [], "servicePrincipal": {"id": "sp1"}},
        {"id": "p2", "name": "Internet profile", "state": "enabled", "trafficForwardingType": "internet", "associations": [], "servicePrincipal": {"id": "sp2"}},
        {"id": "p3", "name": "Private profile", "state": "disabled", "trafficForwardingType": "private", "servicePrincipal": {"id": "sp3"}},
    ]});
    let expect = |to_internet: serde_json::Value| {
        api.expect(Method::Get, "forwardingProfiles", 200, profiles.clone())
            .expect(Method::Get, "servicePrincipals/sp1?", 200, json!({"id": "sp1", "appRoleAssignmentRequired": false}))
            .expect(Method::Get, "servicePrincipals/sp1/appRoleAssignedTo", 200, json!({"value": []}))
            .expect(Method::Get, "servicePrincipals/sp2?", 200, json!({"id": "sp2", "appRoleAssignmentRequired": true}))
            .expect(Method::Get, "servicePrincipals/sp2/appRoleAssignedTo", 200, json!({"value": to_internet}));
    };
    expect(json!([{"id": "a0", "principalId": "someone-else"}]));
    let Inspection::Needed { changes } = super::gsa::GsaProfiles.inspect(&ctx).await.unwrap() else { panic!("the lab's users do not get the Internet profile") };
    assert!(changes.len() == 1 && changes[0].starts_with("Assign Internet profile to "), "{changes:?}");
    expect(json!([{"id": "a0", "principalId": "someone-else"}]));
    api.expect(Method::Get, "servicePrincipals/sp2?$select=id,appRoles", 200, json!({"id": "sp2", "appRoles": [{"id": "role-app", "allowedMemberTypes": ["Application"]}, {"id": "role-user", "isEnabled": true, "allowedMemberTypes": ["User"]}]}))
        .expect(Method::Post, "servicePrincipals/sp2/appRoleAssignedTo", 201, json!({"id": "a1"}));
    let said = super::gsa::GsaProfiles.apply(&ctx).await.unwrap();
    assert!(said.contains("Assigned Internet profile to "), "{said}");
    assert_eq!(api.calls_matching(Method::Post, "appRoleAssignedTo")[0], Some(json!({"principalId": "g1", "resourceId": "sp2", "appRoleId": "role-user"})));
    assert!(api.calls_matching(Method::Patch, "forwardingProfiles").is_empty(), "both were on, and nobody already assigned is touched");
    // Dehydrate takes the lab's own assignment away.
    assert!(matches!(&journal.open_entries("abc123").unwrap()[0].change, Change::Created { delete_url, .. } if delete_url.ends_with("/servicePrincipals/sp2/appRoleAssignedTo/a1")));
    expect(json!([{"id": "a0", "principalId": "someone-else"}, {"id": "a1", "principalId": "G1"}]));
    // Open to everyone by its app, which Microsoft does not say of the profile: not claimed.
    assert!(matches!(super::gsa::GsaProfiles.inspect(&ctx).await.unwrap(), Inspection::Done { evidence } if evidence.contains("does not say who")));
    assert_eq!(api.remaining(), 0);
}

#[tokio::test]
async fn a_profiles_own_assignment_rules_count_and_an_unread_assignment_is_said() {
    use super::gsa::{reach_by_rules, Reach};
    let rules = |kind: &str, groups: serde_json::Value| json!({"assignmentRules": {"assignments": {"@odata.type": format!("#microsoft.graph.networkaccess.forwardingProfileAssignments{kind}"), "users": [], "groups": groups, "devices": []}}});
    assert_eq!(reach_by_rules(&rules("AllMembership", json!([])), "g1"), Some(Reach::Everyone));
    assert_eq!(reach_by_rules(&json!({"assignmentRules": {"assignments": {"@odata.type": "#microsoft.graph.networkaccess.forwardingProfileAssignmentsNoMembership"}}}), "g1"), Some(Reach::NotLab));
    assert_eq!(reach_by_rules(&rules("EnumeratedMembership", json!([{"id": "g1"}])), "g1"), Some(Reach::Lab));
    assert_eq!(reach_by_rules(&rules("EnumeratedMembership", json!([])), "g1"), Some(Reach::NotLab));
    assert_eq!(reach_by_rules(&json!({"associations": []}), "g1"), None, "associations hold remote networks, not users");
    // Rules that still leave the lab out, and no way to add it: how to do it by hand.
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "groupId", "g1").unwrap();
    let lab = lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "gsa-profiles" };
    let profile = |kind: &str, extra: serde_json::Value| {
        let mut p = extra;
        p["id"] = json!(kind);
        p["name"] = json!(format!("{kind} profile"));
        p["state"] = json!("enabled");
        p["trafficForwardingType"] = json!(kind);
        p
    };
    api.expect(Method::Get, "forwardingProfiles", 200, json!({"value": [profile("m365", rules("AllMembership", json!([]))), profile("internet", rules("EnumeratedMembership", json!([])))]}))
        .expect(Method::Patch, "forwardingProfiles/internet", 403, json!({"error": {"code": "Forbidden", "message": "No."}}));
    let error = super::gsa::GsaProfiles.apply(&ctx).await.unwrap_err();
    assert!(error.starts_with(super::NEEDS_PORTAL) && error.contains("internet profile > Assignments"), "{error}");
    assert!(journal.open_entries("abc123").unwrap().is_empty(), "refused: nothing to undo");
    // Microsoft says nothing about who: the step says that it does not know.
    api.expect(Method::Get, "forwardingProfiles", 200, json!({"value": [profile("m365", json!({})), profile("internet", json!({}))]}));
    let Inspection::Done { evidence } = super::gsa::GsaProfiles.inspect(&ctx).await.unwrap() else { panic!("enabled") };
    assert!(evidence.contains("does not say who they are assigned to"), "{evidence}");
}

/// What a tenant answers whose profiles hold their own rules: nobody is
/// assigned at first, and only the profile itself takes an assignment.
#[tokio::test]
async fn a_profile_with_its_own_rules_gets_the_lab_group_there_and_loses_only_that_one() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "groupId", "g1").unwrap();
    let lab = lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "gsa-profiles" };
    let kind = |ending: &str| format!("#microsoft.graph.networkaccess.forwardingProfileAssignments{ending}");
    let nobody = json!({"assignments": {"@odata.type": kind("NoMembership")}, "devicePropertyFilters": {"platforms": "none"}});
    let some = |groups: serde_json::Value, platforms: &str| json!({"assignments": {"@odata.type": kind("EnumeratedMembership"), "users": [{"id": "u1"}], "groups": groups, "devices": []}, "devicePropertyFilters": {"platforms": platforms}});
    let only = |groups: serde_json::Value| json!({"assignments": {"@odata.type": kind("EnumeratedMembership"), "users": [], "groups": groups, "devices": []}, "devicePropertyFilters": {"platforms": "windows"}});
    let profile = |id: &str, traffic: &str, rules: serde_json::Value| json!({"id": id, "name": format!("{traffic} profile"), "state": "enabled", "trafficForwardingType": traffic, "servicePrincipal": {"id": "sp"}, "assignmentRules": rules});
    let list = json!({"value": [profile("p1", "m365", nobody.clone()), profile("p2", "internet", some(json!([{"id": "others"}, {"id": "gone"}]), "windows,macOS"))]});
    api.expect(Method::Get, "forwardingProfiles", 200, list.clone());
    let Inspection::Needed { changes } = super::gsa::GsaProfiles.inspect(&ctx).await.unwrap() else { panic!("nobody has the profiles") };
    assert_eq!(changes.len(), 2, "{changes:?}");
    // Microsoft shows the assignment a moment after it took it.
    api.expect(Method::Get, "forwardingProfiles", 200, list)
        .expect(Method::Patch, "forwardingProfiles/p1", 200, json!({}))
        .expect(Method::Get, "forwardingProfiles/p1", 200, profile("p1", "m365", nobody.clone()))
        .expect(Method::Get, "forwardingProfiles/p1", 200, profile("p1", "m365", only(json!([{"id": "g1"}]))))
        .expect(Method::Get, "groups/others", 200, json!({"id": "others"}))
        .expect(Method::Get, "groups/gone", 404, json!({"error": {"code": "Request_ResourceNotFound", "message": "Gone."}}))
        .expect(Method::Patch, "forwardingProfiles/p2", 200, json!({}))
        .expect(Method::Get, "forwardingProfiles/p2", 200, profile("p2", "internet", some(json!([{"id": "others"}, {"id": "g1"}]), "windows,macOS")));
    let said = super::gsa::GsaProfiles.apply(&ctx).await.unwrap();
    assert!(said.contains("Assigned m365 profile and internet profile to "), "{said}");
    assert_eq!(api.calls_matching(Method::Patch, "forwardingProfiles/p1")[0], Some(json!({"assignmentRules": only(json!([{"id": "g1"}]))})), "Windows, because Microsoft refuses a profile without a platform");
    assert_eq!(api.calls_matching(Method::Patch, "forwardingProfiles/p2")[0], Some(json!({"assignmentRules": some(json!([{"id": "others"}, {"id": "g1"}]), "windows,macOS")})), "the others and the platforms stay");
    assert!(api.calls_matching(Method::Post, "appRoleAssignedTo").is_empty(), "the enterprise app does not decide here");
    assert_eq!(api.remaining(), 0);

    // Dehydrate: nobody again on one, and someone an admin added since stays on the other.
    let changes: Vec<Change> = journal.open_entries("abc123").unwrap().into_iter().map(|e| e.change).collect();
    let of = |id: &str| changes.iter().find(|c| matches!(c, Change::Patched { url, .. } if url.ends_with(id))).unwrap();
    api.expect(Method::Get, "forwardingProfiles/p1", 200, profile("p1", "m365", only(json!([{"id": "G1"}])))).expect(Method::Patch, "forwardingProfiles/p1", 200, json!({}));
    super::undo::undo(&api, None, of("p1"), false).await.unwrap();
    assert_eq!(api.calls_matching(Method::Patch, "forwardingProfiles/p1")[1].clone().unwrap()["assignmentRules"]["assignments"], json!({"@odata.type": kind("NoMembership")}));
    api.expect(Method::Get, "forwardingProfiles/p2", 200, profile("p2", "internet", some(json!([{"id": "others"}, {"id": "g1"}, {"id": "new"}]), "windows,macOS"))).expect(Method::Patch, "forwardingProfiles/p2", 200, json!({}));
    super::undo::undo(&api, None, of("p2"), false).await.unwrap();
    assert_eq!(api.calls_matching(Method::Patch, "forwardingProfiles/p2")[1], Some(json!({"assignmentRules": some(json!([{"id": "others"}, {"id": "new"}]), "windows,macOS")})));
    // Given to everyone since: nothing of the lab is left to take out.
    api.expect(Method::Get, "forwardingProfiles/p1", 200, profile("p1", "m365", json!({"assignments": {"@odata.type": kind("AllMembership")}})));
    super::undo::undo(&api, None, of("p1"), false).await.unwrap();
    // Rules of a kind this version does not know: not called undone, and not called assigned.
    let unknown = profile("p1", "m365", json!({"assignments": {"@odata.type": kind("SomethingNew")}}));
    api.expect(Method::Get, "forwardingProfiles/p1", 200, unknown.clone());
    assert!(super::undo::undo(&api, None, of("p1"), false).await.unwrap_err().contains("keeps it on its list"));
    api.expect(Method::Get, "forwardingProfiles", 200, json!({"value": [unknown.clone(), profile("p2", "internet", json!({"assignments": {"@odata.type": kind("AllMembership")}}))]}));
    assert!(matches!(super::gsa::GsaProfiles.inspect(&ctx).await.unwrap(), Inspection::Done { evidence } if evidence.contains("does not say who")));
    assert_eq!(api.remaining(), 0);
}
