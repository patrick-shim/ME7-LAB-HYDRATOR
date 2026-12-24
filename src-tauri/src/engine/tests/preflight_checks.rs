//! Pre-flight: your admin role and the lab's Azure subscription.

use super::*;

const SUB_READ: &str = "22222222-2222-2222-2222-222222222222?api-version=2022-12-01";

/// A demo tenant as Microsoft hands it out: its onmicrosoft.com domain, no
/// directory sync, a few licenses.
fn demo_tenant(api: &FakeApi) {
    organization(api, "contoso.onmicrosoft.com", json!(null), 25);
}

fn organization(api: &FakeApi, default_domain: &str, synced: serde_json::Value, people: i64) {
    api.expect(Method::Get, "/organization", 200, json!({"value": [{"id": "t1", "onPremisesSyncEnabled": synced, "verifiedDomains": [
        {"name": "contoso.onmicrosoft.com", "isInitial": true, "isDefault": default_domain == "contoso.onmicrosoft.com"},
        {"name": "other.example", "isDefault": false},
        {"name": default_domain, "isDefault": true}
    ]}]}))
    .expect(Method::Get, "subscribedSkus", 200, json!({"value": [{"skuId": "a", "consumedUnits": 3}, {"skuId": "b", "consumedUnits": people}]}));
}

/// A tenant where you are an active Global Administrator and Owner of an
/// enabled subscription; each test changes one thing.
fn ready_tenant(api: &FakeApi, subscription_state: &str, policies: serde_json::Value) {
    demo_tenant(api);
    ready_account(api, subscription_state, policies);
}

fn ready_account(api: &FakeApi, subscription_state: &str, policies: serde_json::Value) {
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
    assert_eq!(evidence, "Ready: admin@contoso.onmicrosoft.com is an active Global Administrator; nothing says that this is a production tenant; subscription \"Lab sub\" is switched on; you can give roles on \"Lab sub\".");
    assert!(api.calls.lock().unwrap().iter().all(|(m, _, _)| *m == Method::Get));
}

#[tokio::test]
async fn without_global_administrator_hydrate_stops_before_any_change() {
    let api = FakeApi::lenient();
    demo_tenant(&api);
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
    demo_tenant(&api);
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
    demo_tenant(&api);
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
    demo_tenant(&api);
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
    demo_tenant(&api);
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
    demo_tenant(&api);
    api.expect(Method::Get, "microsoft.graph.directoryRole", 200, json!({"value": [{"roleTemplateId": preflight::GLOBAL_ADMIN}]}))
        .expect(Method::Get, SUB_READ, 200, json!({"displayName": "Lab sub", "state": "Enabled"}))
        .expect(Method::Get, "Microsoft.Authorization/permissions", 200, json!({"value": [{"actions": ["*/read"]}]}))
        .expect(Method::Get, "roleEligibilityScheduleInstances?api-version", 200, json!({"value": [{"properties": {"roleDefinitionId": "/subscriptions/x/providers/Microsoft.Authorization/roleDefinitions/8e3af657-a8ff-443c-a75c-2fe8c4bcb635"}}]}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: preflight::STEP_ID };
    let Inspection::Blocked { reason } = preflight::Preflight.inspect(&ctx).await.unwrap() else { panic!("not blocked") };
    assert!(reason.contains("You can be Owner of \"Lab sub\", but the role is not switched on"), "{reason}");
}

#[tokio::test]
async fn without_owner_rights_anyone_else_is_told_to_ask_an_owner_in_one_sentence() {
    // Not a Global Administrator, and no right to give roles on the subscription.
    let api = FakeApi::lenient();
    demo_tenant(&api);
    api.expect(Method::Get, "microsoft.graph.directoryRole", 200, json!({"value": []}))
        .expect(Method::Get, SUB_READ, 200, json!({"displayName": "Lab sub", "state": "Enabled"}))
        .expect(Method::Get, "Microsoft.Authorization/permissions", 200, json!({"value": [{"actions": ["*/read"]}]}));
    let journal = Journal::in_memory().unwrap();
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: preflight::STEP_ID };
    let Inspection::Blocked { reason } = preflight::Preflight.inspect(&ctx).await.unwrap() else { panic!("not blocked") };
    // The whole sentence, as the window's text for it reads.
    assert!(
        reason.contains("(for Perception and the lab's own roles). Ask a subscription Owner to add admin@contoso.onmicrosoft.com as Owner (Azure portal > Subscriptions > \"Lab sub\" > Access control (IAM) > Add role assignment > Owner), or choose another subscription on Connect, then choose Re-check."),
        "{reason}"
    );
    assert!(!reason.contains("Access management for Azure resources"), "only a Global Administrator can allow it alone: {reason}");
    // A subscription the account cannot even read has no name to show.
    let api = FakeApi::lenient();
    demo_tenant(&api);
    api.expect(Method::Get, "microsoft.graph.directoryRole", 200, json!({"value": []}))
        .expect(Method::Get, SUB_READ, 403, json!({"error": {"code": "AuthorizationFailed", "message": "no access"}}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: preflight::STEP_ID };
    let Inspection::Blocked { reason } = preflight::Preflight.inspect(&ctx).await.unwrap() else { panic!("not blocked") };
    assert!(reason.contains("Ask a subscription Owner to add admin@contoso.onmicrosoft.com as Owner (Azure portal > Subscriptions > the lab subscription > Access control (IAM) > Add role assignment > Owner), or choose another subscription on Connect, then choose Re-check."), "{reason}");
}

#[tokio::test]
async fn a_failed_read_is_a_note_and_hydrate_goes_on() {
    let api = FakeApi::lenient();
    // Graph throttles the role read; the subscription is fine.
    demo_tenant(&api);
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
    demo_tenant(&api);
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

async fn preflight_of(api: &FakeApi, lab: &LabContext) -> Inspection {
    let journal = Journal::in_memory().unwrap();
    preflight::Preflight.inspect(&StepCtx { lab, api, journal: &journal, step_id: preflight::STEP_ID }).await.unwrap()
}

#[tokio::test]
async fn a_tenant_that_looks_like_production_is_asked_about_before_any_change() {
    let api = FakeApi::lenient();
    organization(&api, "contoso.com", json!(true), 4200);
    ready_account(&api, "Enabled", json!([]));
    api.expect(Method::Get, "managedDeviceOverview", 200, json!({"enrolledDeviceCount": 3100}));
    let journal = Journal::in_memory().unwrap();
    let err = hydrate(&lab(), &api, &journal, &preflight_then_group(), &[], |_| {}).await.unwrap_err();
    assert!(err.starts_with(preflight::ASK), "{err}");
    // Your answer is needed: the command line does not try again, and exits with 3.
    assert!(crate::cli::is_refusal(&err));
    for sign in ["synced from an on-premises directory", "an organization's own (contoso.com)", "4200 people with a license", "3100 devices in Intune"] {
        assert!(err.contains(sign), "{sign}: {err}");
    }
    // The window reads the domain from this sentence.
    assert!(err.contains("To go on in contoso.com, choose Hydrate lab and confirm (command line: options --lab-tenant contoso.com, then hydrate again)."), "{err}");
    assert!(api.calls.lock().unwrap().iter().all(|(m, u, _)| *m == Method::Get && !u.contains("/groups?$filter")));
    assert!(journal.open_entries("abc123").unwrap().is_empty());
}

#[tokio::test]
async fn one_sign_of_production_is_enough_and_a_demo_tenant_shows_none() {
    for (domain, synced, people, devices) in [("contoso.com", json!(null), 5, 0), ("contoso.onmicrosoft.com", json!(true), 5, 0), ("contoso.onmicrosoft.com", json!(false), 301, 0), ("contoso.onmicrosoft.com", json!(null), 5, 51)] {
        let api = FakeApi::lenient();
        organization(&api, domain, synced, people);
        ready_account(&api, "Enabled", json!([]));
        api.expect(Method::Get, "managedDeviceOverview", 200, json!({"enrolledDeviceCount": devices}));
        let Inspection::Blocked { reason } = preflight_of(&api, &lab()).await else { panic!("{domain} {people} {devices} not blocked") };
        assert!(reason.starts_with(preflight::ASK), "{reason}");
    }
    let api = FakeApi::lenient();
    organization(&api, "contoso.onmicrosoft.com", json!(false), 300);
    ready_account(&api, "Enabled", json!([]));
    api.expect(Method::Get, "managedDeviceOverview", 200, json!({"enrolledDeviceCount": 50}));
    assert!(matches!(preflight_of(&api, &lab()).await, Inspection::Done { .. }));
}

#[tokio::test]
async fn choosing_to_go_on_counts_for_that_tenant_only() {
    let confirmed = |typed: &str| {
        let mut lab = lab();
        lab.options.lab_tenant = typed.into();
        lab
    };
    for (typed, goes_on) in [("contoso.com", true), (" Contoso.COM ", true), ("contoso.onmicrosoft.com", false), ("fabrikam.com", false), ("", false)] {
        let api = FakeApi::lenient();
        organization(&api, "contoso.com", json!(true), 4200);
        ready_account(&api, "Enabled", json!([]));
        match preflight_of(&api, &confirmed(typed)).await {
            Inspection::Done { evidence } => assert!(goes_on && evidence.contains("you chose to go on in contoso.com"), "{typed}: {evidence}"),
            Inspection::Blocked { reason } => assert!(!goes_on, "{typed}: {reason}"),
            other => panic!("{other:?}"),
        }
    }
}

#[tokio::test]
async fn a_tenant_that_cannot_be_read_is_asked_about_and_can_still_be_chosen() {
    // Refused, and an answer with no domains in it: the domain signed in with stands in.
    for (status, body) in [(503, json!({"error": {"code": "ServiceUnavailable", "message": "Try later"}})), (200, json!({"value": [{"id": "t1"}]}))] {
        for (typed, goes_on) in [("", false), ("contoso.onmicrosoft.com", true)] {
            let api = FakeApi::lenient();
            api.expect(Method::Get, "/organization", status, body.clone());
            ready_account(&api, "Enabled", json!([]));
            let mut lab = lab();
            lab.options.lab_tenant = typed.into();
            match preflight_of(&api, &lab).await {
                Inspection::Blocked { reason } => assert!(!goes_on && reason.contains("so the app cannot tell") && reason.contains("To go on in contoso.onmicrosoft.com,"), "{reason}"),
                Inspection::Done { evidence } => assert!(goes_on, "{evidence}"),
                other => panic!("{other:?}"),
            }
        }
    }
}

#[tokio::test]
async fn what_stops_hydrate_is_said_before_the_question_about_the_tenant() {
    let api = FakeApi::lenient();
    organization(&api, "contoso.com", json!(true), 4200);
    ready_account(&api, "Disabled", json!([]));
    let Inspection::Blocked { reason } = preflight_of(&api, &lab()).await else { panic!("not blocked") };
    assert!(reason.starts_with(preflight::STOP) && !reason.contains("production"), "{reason}");
}

#[tokio::test]
async fn a_lab_that_is_already_built_goes_on_without_being_asked() {
    let api = FakeApi::lenient();
    organization(&api, "contoso.com", json!(true), 4200);
    ready_account(&api, "Enabled", json!([]));
    let journal = Journal::in_memory().unwrap();
    journal.record("abc123", "lab-group", &Change::Created { label: "Lab group".into(), delete_url: "https://graph.microsoft.com/v1.0/groups/g1".into(), purge_url: None }).unwrap();
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: preflight::STEP_ID };
    assert!(matches!(preflight::Preflight.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
    assert!(api.calls_matching(Method::Get, "/organization").is_empty());
}

#[tokio::test]
async fn a_run_of_one_chosen_step_asks_about_a_production_tenant_too() {
    let api = FakeApi::lenient();
    organization(&api, "contoso.com", json!(true), 4200);
    let journal = Journal::in_memory().unwrap();
    let err = hydrate(&lab(), &api, &journal, &preflight_then_group(), &["lab-group".into()], |_| {}).await.unwrap_err();
    assert!(err.starts_with(preflight::ASK), "{err}");
    assert!(api.calls.lock().unwrap().iter().all(|(m, u, _)| *m == Method::Get && !u.contains("/groups")));
}
