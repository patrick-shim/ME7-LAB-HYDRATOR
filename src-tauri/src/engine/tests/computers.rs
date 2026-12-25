//! One lab, several computers: what another computer made is continued, and its grants are found for Dehydrate.

use super::*;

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
    assert!(!reason.contains("Dehydrate lab for it first"), "nothing here bills yet: {reason}");
    // A second lab beside it would bill: the run ends here, before the Azure steps.
    assert!(Step::block_ends_run(&super::steps::Personas, &reason));
    // With Azure resources of its own, signing in again is refused until they are removed: said first.
    other.record("abc123", "session-host", &Change::Created { label: "VM".into(), delete_url: "https://management.azure.com/vm".into(), purge_url: None }).unwrap();
    api.expect(Method::Get, "/groups/g1/members", 200, json!({"value": []}))
        .expect(Method::Get, "/users/lab-user1%40", 200, json!({"id": "u2", "employeeType": "E7 Lab zzz999"}));
    let Inspection::Blocked { reason } = super::steps::Personas.inspect(&ctx).await.unwrap() else { panic!("another lab's user") };
    assert!(reason.contains("choose Dehydrate lab for it first; then choose Sign in again"), "{reason}");
    api.expect(Method::Get, "/groups/g1/members", 200, json!({"value": []}))
        .expect(Method::Get, "/users/lab-user1%40", 200, json!({"id": "u3"}));
    let Inspection::Blocked { reason } = super::steps::Personas.inspect(&ctx).await.unwrap() else { panic!("someone's account") };
    assert!(reason.contains("not created by this lab"), "{reason}");
    assert!(!Step::block_ends_run(&super::steps::Personas, &reason), "only what needs the persona waits");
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
    let adopted = crate::engine::adopt_lab_grants(&lab(), &api, &journal).await;
    assert_eq!((adopted.grants, adopted.groups), (2, 0), "{adopted:?}");
    let entries = journal.open_entries("abc123").unwrap();
    assert!(entries.iter().any(|e| e.step_id == "operator-roles" && matches!(&e.change, Change::Created { delete_url, .. } if delete_url.contains(&mine))), "{entries:?}");
    assert!(entries.iter().any(|e| e.step_id == "perception-agents" && matches!(&e.change, Change::Created { delete_url, .. } if delete_url.contains(&recon))), "{entries:?}");
    let items = crate::engine::tenant_wide_items(&journal, "abc123", &steps::catalog()).unwrap();
    assert!(items.iter().all(|i| !i.default_undo), "both are offered, left as is by default: {items:?}");
    // Read again: nothing recorded twice.
    api.expect(Method::Get, "roleAssignments?api-version=2022-04-01&$filter=atScope()", 200, json!({"value": [assignment(&mine, "me1", owner, sub)]}));
    assert_eq!(crate::engine::adopt_lab_grants(&lab(), &api, &journal).await.grants, 0);
}

/// Before Dehydrate asks, on a computer that has not run the step: an
/// agent's Reader held by its identity and the same role held by its agent
/// user are two grants, each recorded under a name that says which, and
/// each offered and undone on its own.
#[tokio::test]
async fn an_agents_role_and_its_agent_users_role_made_on_another_computer_are_recorded_apart() {
    use super::perception::AZ_READER;
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let sub = "/subscriptions/22222222-2222-2222-2222-222222222222";
    let identity = super::steps::role_assignment_name("abc123", "sp-risk-web", AZ_READER);
    let user = super::steps::role_assignment_name("abc123", "user-risk-web", AZ_READER);
    let assignment = |name: &str, principal: &str, kind: &str| json!({"name": name, "properties": {"principalId": principal, "principalType": kind, "roleDefinitionId": format!("{sub}/providers/Microsoft.Authorization/roleDefinitions/{AZ_READER}"), "scope": sub}});
    let listed = json!({"value": [assignment(&identity, "sp-risk-web", "ServicePrincipal"), assignment(&user, "user-risk-web", "User")]});
    api.expect(Method::Get, "roleAssignments?api-version=2022-04-01&$filter=atScope()", 200, listed.clone());
    assert_eq!(crate::engine::adopt_lab_grants(&lab(), &api, &journal).await.grants, 2);
    let recorded = |journal: &Journal| -> Vec<(String, String)> {
        journal.open_entries("abc123").unwrap().into_iter().filter_map(|e| match e.change { Change::Created { label, delete_url, .. } if e.step_id == "perception-agents" => Some((label, delete_url)), _ => None }).collect()
    };
    let entries = recorded(&journal);
    assert_eq!(entries.len(), 2, "{entries:?}");
    assert!(entries[0].0 == "Azure Reader on the lab subscription for a Perception agent" && entries[0].1.contains(&identity), "{entries:?}");
    assert!(entries[1].0 == "Azure Reader on the lab subscription for a Perception agent's agent user" && entries[1].1.contains(&user), "{entries:?}");
    let items = crate::engine::tenant_wide_items(&journal, "abc123", &steps::catalog()).unwrap();
    assert_eq!(items.iter().find(|i| i.step_id == "perception-agents").map(|i| i.changes.clone()), Some(vec![entries[0].0.clone(), entries[1].0.clone()]), "{items:?}");
    // Read again, and by the step itself: nothing is recorded twice.
    api.expect(Method::Get, "roleAssignments?api-version=2022-04-01&$filter=atScope()", 200, listed);
    assert_eq!(crate::engine::adopt_lab_grants(&lab(), &api, &journal).await.grants, 0);
    assert_eq!(recorded(&journal), entries);
    // Undo takes both back, each at its own address.
    let api = FakeApi::lenient();
    dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(api.calls_matching(Method::Delete, &format!("roleAssignments/{identity}")).len(), 1);
    assert_eq!(api.calls_matching(Method::Delete, &format!("roleAssignments/{user}")).len(), 1);
    assert!(recorded(&journal).is_empty());
}

/// On a computer that only continued the lab, the lab's own groups outside
/// its resource group and Front Door are not on record: before Save cost or
/// Dehydrate they are, so they are removed (and priced) as on the computer
/// that built them, not reported as removed while they run on.
#[tokio::test]
async fn what_this_lab_built_outside_its_group_on_another_computer_is_recorded_before_cleanup() {
    use crate::engine::{identity, juice_waf, scenarios};
    let sub = "22222222-2222-2222-2222-222222222222";
    let scripted = |app: Option<&str>| {
        let api = FakeApi::lenient();
        api.expect(Method::Get, "roleAssignments?api-version=2022-04-01&$filter=atScope()", 200, json!({"value": []}))
            .expect(Method::Get, "resourceGroups/rg-e7lab-abc123-identity?", 200, json!({"tags": {"e7lab": "abc123"}, "properties": {"provisioningState": "Succeeded"}}))
            // Someone else's group under the lab's name is not the lab's.
            .expect(Method::Get, "resourceGroups/rg-e7lab-abc123-scenario?", 200, json!({"tags": {"e7lab": "other1"}, "properties": {"provisioningState": "Succeeded"}}))
            .expect(Method::Get, "resourceGroups/rg-e7lab-juice-waf?", 200, json!({"tags": {"e7lab-home": "juice-waf"}, "properties": {"provisioningState": "Succeeded"}}));
        if let Some(owner) = app {
            // Read for the app itself, then for the Front Door in front of it.
            for _ in 0..2 {
                api.expect(Method::Get, "containerApps/e7lab-juice-waf?", 200, json!({"tags": {"e7lab": owner}}));
            }
            api.expect(Method::Get, "containerApps/e7lab-juice-shop?", 200, json!({"tags": {"e7lab": owner}}));
        }
        api
    };
    let journal = Journal::in_memory().unwrap();
    let adopted = crate::engine::adopt_lab_grants(&lab(), &scripted(Some("abc123")), &journal).await;
    assert_eq!((adopted.grants, adopted.groups), (0, 4), "groups are counted apart from grants: {adopted:?}");
    assert!(adopted.unread_groups.is_empty(), "{adopted:?}");
    let entries = journal.open_entries("abc123").unwrap();
    assert!(entries.iter().any(|e| e.step_id == identity::SERVERS_STEP && matches!(&e.change, Change::Created { delete_url, label, .. } if *delete_url == identity::group_url(sub, "abc123") && *label == identity::group_label("abc123"))), "{entries:?}");
    assert!(entries.iter().any(|e| e.step_id == juice_waf::HOME_STEP && matches!(&e.change, Change::Created { delete_url, .. } if *delete_url == juice_waf::FrontDoor::open_to("abc123", sub)[0].group_url())), "{entries:?}");
    assert!(!entries.iter().any(|e| e.step_id == scenarios::CLOUD_STEP), "{entries:?}");
    // Both Juice Shops bill until they are removed, wherever they were built.
    for (step, url) in [(crate::engine::juice::STEP, crate::engine::juice::Home::open_to("abc123", sub)[0].app_url()), (juice_waf::STEP, crate::engine::juice::Home::open_to("abc123", sub)[0].waf_app_url())] {
        assert!(entries.iter().any(|e| e.step_id == step && matches!(&e.change, Change::Created { delete_url, .. } if *delete_url == url)), "{step}: {entries:?}");
    }
    assert!(identity::on_record(&journal, "abc123").unwrap(), "Save cost removes the servers, and their sensor's record goes only with them");
    assert!(crate::engine::tenant_wide_items(&journal, "abc123", &steps::catalog()).unwrap().iter().any(|i| i.step_id == juice_waf::HOME_STEP), "Dehydrate offers Front Door: Remove or Keep");
    // Read again: nothing is recorded twice.
    assert_eq!(crate::engine::adopt_lab_grants(&lab(), &scripted(Some("abc123")), &journal).await.groups, 0);

    // Front Door behind another lab's Juice Shop is that lab's.
    let journal = Journal::in_memory().unwrap();
    assert_eq!(crate::engine::adopt_lab_grants(&lab(), &scripted(Some("xyz789")), &journal).await.groups, 1);
    assert!(!journal.open_entries("abc123").unwrap().iter().any(|e| e.step_id == juice_waf::HOME_STEP));
    // With nothing behind it, it is the lab's whose options use it, unless another lab here built it.
    let journal = Journal::in_memory().unwrap();
    assert_eq!(crate::engine::adopt_lab_grants(&lab(), &scripted(None), &journal).await.groups, 1, "the option is off: left alone");
    let mut waf = lab();
    waf.options.juice_shop = true;
    waf.options.juice_waf = true;
    assert_eq!(crate::engine::adopt_lab_grants(&waf, &scripted(None), &journal).await.groups, 1, "the identity group is on record already; Front Door is new");
    assert!(journal.open_entries("abc123").unwrap().iter().any(|e| e.step_id == juice_waf::HOME_STEP));
    let journal = Journal::in_memory().unwrap();
    journal.set_step("xyz789", juice_waf::STEP, StepState::Done, "").unwrap();
    waf.other_labs = vec!["xyz789".into()];
    assert_eq!(crate::engine::adopt_lab_grants(&waf, &scripted(None), &journal).await.groups, 1);
    assert!(!journal.open_entries("abc123").unwrap().iter().any(|e| e.step_id == juice_waf::HOME_STEP), "another lab on this computer built it");
}

/// A lab resource group Azure would not show is no "grant": the result
/// names the group as a place that was not read, with the cleanup's own
/// button and no link to Entra, and counts it as not searched.
#[tokio::test]
async fn a_lab_group_that_cannot_be_read_is_said_under_its_own_name_not_as_a_grant() {
    use crate::engine::{identity, teardown};
    let api = FakeApi::lenient();
    api.expect(Method::Get, "roleAssignments?api-version=2022-04-01&$filter=atScope()", 200, json!({"value": []}))
        .expect(Method::Get, "resourceGroups/rg-e7lab-abc123-identity?", 503, json!({"error": {"code": "ServiceUnavailable", "message": "The service is unavailable."}}));
    let journal = Journal::in_memory().unwrap();
    let adopted = crate::engine::adopt_lab_grants(&lab(), &api, &journal).await;
    assert_eq!((adopted.grants, adopted.groups), (0, 0), "{adopted:?}");
    assert_eq!(adopted.unread_groups.len(), 1, "{adopted:?}");
    assert_eq!(adopted.unread_groups[0].0, identity::group_label("abc123"));

    // Dehydrate: one line, a place not searched.
    let lines = adopted.residuals(teardown::unchecked_grants, "Choose Dehydrate lab again.");
    let group = lines.iter().find(|r| r.label == format!("Could not check: {}", identity::group_label("abc123"))).expect("named by its own label");
    assert!(group.portal_url.is_none() && group.reason.starts_with("Not read (") && group.reason.ends_with("If it does, it still costs money. Choose Dehydrate lab again."), "{group:?}");
    assert!(!lines.iter().any(|r| r.reason.contains("Entra") && r.label.contains("rg-e7lab")), "{lines:?}");
    let report = teardown::DehydrateReport { removed: vec![], residuals: lines };
    assert_eq!((teardown::not_searched(&report), teardown::not_removed(&report)), (1, 1), "{:?}", report.residuals);
    // Save cost: the same line with its own button, and no word about Defender plans for a group.
    let lines = adopted.residuals(teardown::unchecked_billing, "Choose Save cost again.");
    assert!(lines.iter().all(|r| r.reason.ends_with("Choose Save cost again.") && !r.reason.contains("Defender CSPM")), "{lines:?}");
    // The command line and the activity log name the group too, with Azure's answer as a person reads it.
    assert_eq!(adopted.warnings("Dehydrate lab again"), ["Active Directory resource group rg-e7lab-abc123-identity could not be read, so the app cannot tell whether this lab still has it. Microsoft answered 503: The service is unavailable."]);

    // Advice that comes with Azure's answer (throttling, a refused request
    // or sign-in) names Continue hydrating, which would build again what the
    // cleanup removes: the line names the running cleanup's button instead,
    // as its last sentence does.
    let cleanups = [("Choose Dehydrate lab again.", "Dehydrate lab again"), ("Choose Save cost again.", "Save cost again"), ("Choose Remove Active Directory again.", "Remove Active Directory again")];
    let api = FakeApi::lenient();
    api.expect(Method::Get, "roleAssignments?api-version=2022-04-01&$filter=atScope()", 200, json!({"value": []}))
        .expect(Method::Get, "resourceGroups/rg-e7lab-abc123-identity?", 429, json!({"error": {"code": "TooManyRequests", "message": "Too many requests."}}));
    let adopted = crate::engine::adopt_lab_grants(&lab(), &api, &Journal::in_memory().unwrap()).await;
    assert_eq!(adopted.unread_groups.len(), 1, "{adopted:?}");
    for (again, button) in cleanups {
        let lines = adopted.residuals(teardown::unchecked_grants, again);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!(lines[0].reason, format!("Not read (Microsoft is throttling requests to this tenant (429): wait a few minutes, then choose {button}), so the app cannot tell whether this lab still has it. If it does, it still costs money. {again}"));
        assert_eq!(adopted.warnings(button), [format!("Active Directory resource group rg-e7lab-abc123-identity could not be read, so the app cannot tell whether this lab still has it. Microsoft is throttling requests to this tenant (429): wait a few minutes, then choose {button}.")]);
    }
    let label = identity::group_label("abc123");
    let refused = "Permission required: GET /subscriptions/s/resourceGroups/rg-e7lab-abc123-identity returned 403 (AuthorizationFailed): The client does not have authorization to perform action 'Microsoft.Resources/subscriptions/resourceGroups/read'";
    let signed_out = "Permission required: GET /subscriptions/s/resourceGroups/rg-e7lab-abc123-identity returned 401 (InvalidAuthenticationToken): The access token is invalid";
    for (again, button) in cleanups {
        for answer in [refused, signed_out] {
            let reason = teardown::unread_group(&label, answer, again).reason;
            assert!(reason.contains(&format!("{button}), so the app cannot tell whether this lab still has it.")) && reason.ends_with(again), "{reason}");
            assert!(!reason.contains("Continue hydrating") && !reason.contains("GET /"), "{reason}");
        }
    }
}

/// The lab group that could not be looked up, and its list of grants that
/// could not be read, are said like everything else a cleanup could not
/// check: what it is as a sentence of its own, then Microsoft's answer as a
/// person reads it, so the window has a text for each sentence.
#[tokio::test]
async fn a_lab_group_or_its_list_that_cannot_be_read_is_a_could_not_check_sentence() {
    use crate::engine::teardown;
    let unavailable = json!({"error": {"code": "ServiceUnavailable", "message": "The service is unavailable."}});
    // The lab group is looked up by name (this computer has not built the lab), and Microsoft does not answer.
    let journal = Journal::in_memory().unwrap();
    let api = FakeApi::lenient();
    api.expect(Method::Get, "groups?$filter=displayName%20eq%20'LAB-E7-abc123'", 503, unavailable.clone());
    assert_eq!(super::ledger::adopt(&lab(), &api, &journal).await.unwrap_err(), "Could not check the lab group. Microsoft answered 503: The service is unavailable.");
    // The network is gone: the same sentence, then what happened and what to do, a sentence each.
    let journal = Journal::in_memory().unwrap();
    let offline = Offline { calls: Default::default() };
    assert_eq!(
        super::ledger::adopt(&lab(), &offline, &journal).await.unwrap_err(),
        "Could not check the lab group. Microsoft could not be reached (could not connect) at https://graph.microsoft.com. Check the network connection (Wi-Fi, VPN or proxy), then run it again."
    );
    // The group is on this computer's record, and its list cannot be read.
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "groupId", "g1").unwrap();
    let api = FakeApi::lenient();
    api.expect(Method::Get, "groups/g1?$select=id", 200, json!({"id": "g1"}))
        .expect(Method::Get, "groups/g1/extensions/com.e7labhydrator.grants", 503, unavailable);
    assert_eq!(super::ledger::adopt(&lab(), &api, &journal).await.unwrap_err(), "Could not check the lab's list of grants. Microsoft answered 503: The service is unavailable.");
    assert_eq!(journal.output("abc123", crate::engine::journal::GRANTS_TO_CHECK).unwrap().as_deref(), Some("list-unread"), "remembered as not read");

    // In a cleanup's result it reads like the other things not checked, with
    // the cleanup's own button in Microsoft's advice and no request path.
    let api = FakeApi::lenient();
    api.expect(Method::Get, "roleAssignments?api-version=2022-04-01&$filter=atScope()", 503, json!({"error": {"code": "ServiceUnavailable", "message": "The service is unavailable."}}))
        .expect(Method::Get, "groups/g1?$select=id", 200, json!({"id": "g1"}))
        .expect(Method::Get, "groups/g1/extensions/com.e7labhydrator.grants", 429, json!({"error": {"code": "TooManyRequests", "message": "Too many requests."}}));
    let adopted = crate::engine::adopt_lab_grants(&lab(), &api, &journal).await;
    let reason = adopted.residuals(teardown::unchecked_grants, "Choose Dehydrate lab again.").remove(0).reason;
    assert!(
        reason.starts_with("Could not check the lab subscription's role assignments. Microsoft answered 503: The service is unavailable. Could not check the lab's list of grants. Microsoft is throttling requests to this tenant (429): wait a few minutes, then choose Dehydrate lab again. Look in Entra for admin roles the lab gave"),
        "{reason}"
    );
    assert!(!reason.contains("Could not find") && !reason.contains("Could not read") && !reason.contains("GET /") && !reason.contains(".."), "{reason}");
}

/// What could not be checked is one sentence that ends with its own full
/// stop, whether Microsoft's answer brought one or not, and the advice is
/// the next sentence: the window reads a result one sentence at a time.
#[tokio::test]
async fn grants_that_could_not_be_checked_are_a_sentence_before_the_advice() {
    use crate::engine::teardown;
    for (message, said) in [("The service is unavailable.", "The service is unavailable."), ("try later", "try later.")] {
        let api = FakeApi::lenient();
        api.expect(Method::Get, "roleAssignments?api-version=2022-04-01&$filter=atScope()", 503, json!({"error": {"code": "ServiceUnavailable", "message": message}}));
        let journal = Journal::in_memory().unwrap();
        let adopted = crate::engine::adopt_lab_grants(&lab(), &api, &journal).await;
        let unchecked = adopted.unchecked.clone().expect("the role assignments were not read");
        // What it is, then Microsoft's answer as a person reads it: no request path.
        assert!(unchecked.starts_with("Could not check the lab subscription's role assignments. Microsoft answered 503: ") && unchecked.ends_with(said) && !unchecked.ends_with(".."), "{unchecked}");
        assert!(!unchecked.contains("GET /") && !unchecked.contains("returned"), "{unchecked}");
        for (line, advice) in [(teardown::unchecked_grants as fn(&str) -> teardown::Residual, "Look in Entra for admin roles the lab gave"), (teardown::unchecked_billing, "Defender CSPM and Defender for Key Vault may still be on")] {
            let reason = adopted.residuals(line, "Choose Dehydrate lab again.").remove(0).reason;
            assert!(reason.starts_with(&format!("{unchecked} {advice}")), "{reason}");
        }
    }
    // Advice in Microsoft's answer names the cleanup that is running, not Continue hydrating.
    let api = FakeApi::lenient();
    api.expect(Method::Get, "roleAssignments?api-version=2022-04-01&$filter=atScope()", 429, json!({"error": {"code": "TooManyRequests", "message": "Too many requests."}}));
    let journal = Journal::in_memory().unwrap();
    let adopted = crate::engine::adopt_lab_grants(&lab(), &api, &journal).await;
    for (line, again, button) in [(teardown::unchecked_grants as fn(&str) -> teardown::Residual, "Choose Dehydrate lab again.", "Dehydrate lab again"), (teardown::unchecked_billing, "Choose Save cost again.", "Save cost again")] {
        let reason = adopted.residuals(line, again).remove(0).reason;
        assert!(reason.starts_with(&format!("Could not check the lab subscription's role assignments. Microsoft is throttling requests to this tenant (429): wait a few minutes, then choose {button}. ")), "{reason}");
        assert!(!reason.contains("Continue hydrating"), "{reason}");
    }
    // An error that brings no stop of its own (as the tests of other modules pass it) is closed too.
    assert!(teardown::unchecked_grants("Could not check a directory role").reason.starts_with("Could not check a directory role. Look in Entra"));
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
    api.expect(Method::Get, "groups/g1?$select=id", 200, json!({"id": "g1"}))
        .expect(Method::Get, "groups/g1/extensions/com.e7labhydrator.grants", 404, json!({"error": {"code": "Request_ResourceNotFound"}}))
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
    api.expect(Method::Get, "groups/g1?$select=id", 200, json!({"id": "g1"}))
        .expect(Method::Get, "extensions/com.e7labhydrator.grants", 200, json!({"made": "a:ara9 a:ara-old o:role-ai:me1 d:dra1"}))
        .expect(Method::Patch, "extensions/com.e7labhydrator.grants", 204, json!({}));
    super::ledger::remember("abc123", &api, &journal).await.unwrap();
    let patched = api.calls_matching(Method::Patch, "extensions/com.e7labhydrator.grants")[0].clone().unwrap();
    assert_eq!(patched["made"], "o:role-sec:me1 a:ara1 d:dra1 a:ara9 a:ara-old o:role-ai:me1");

    // Nothing new: nothing written.
    let api = FakeApi::new();
    api.expect(Method::Get, "groups/g1?$select=id", 200, json!({"id": "g1"}))
        .expect(Method::Get, "extensions/com.e7labhydrator.grants", 200, json!({"made": "o:role-sec:me1 a:ara1 d:dra1 a:ara9 a:ara-old o:role-ai:me1"}));
    super::ledger::remember("abc123", &api, &journal).await.unwrap();
    assert!(api.calls_matching(Method::Patch, "").is_empty());

    // A list too long for one extension keeps whole entries and says how many did not fit.
    let crowded: Vec<String> = (0..40).map(|i| format!("a:{i:0>43}")).collect();
    let api = FakeApi::new();
    api.expect(Method::Get, "groups/g1?$select=id", 200, json!({"id": "g1"}))
        .expect(Method::Get, "extensions/com.e7labhydrator.grants", 200, json!({"made": crowded.join(" ")}))
        .expect(Method::Patch, "extensions/com.e7labhydrator.grants", 204, json!({}));
    let note = super::ledger::remember("abc123", &api, &journal).await.unwrap().expect("a note");
    let written = api.calls_matching(Method::Patch, "extensions/com.e7labhydrator.grants")[0].clone().unwrap();
    let written = written["made"].as_str().unwrap();
    assert!(written.len() <= 1800 && written.starts_with("o:role-sec:me1 a:ara1 d:dra1 "), "{written}");
    assert!(written.split(' ').all(|k| ["o:role-sec:me1", "a:ara1", "d:dra1"].contains(&k) || crowded.iter().any(|c| c == k)), "whole entries only: {written}");
    assert!(note.contains("did not fit"), "{note}");
}

/// A lab rebuilt from another computer has a new group: the id this
/// computer recorded is gone, and its list is on the new one.
#[tokio::test]
async fn the_labs_list_is_read_from_the_group_the_lab_has_now() {
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "groupId", "g-old").unwrap();
    journal.record("abc123", "operator-roles", &Change::RoleAssigned { label: "Security Administrator for you (operator)".into(), principal_id: "me1".into(), role_definition_id: "role-sec".into() }).unwrap();
    let api = FakeApi::new();
    api.expect(Method::Get, "groups/g-old?$select=id", 404, json!({}))
        .expect(Method::Get, "groups?$filter=displayName%20eq%20'LAB-E7-abc123'", 200, json!({"value": [{"id": "g-new", "description": super::sweep::group_marker("abc123")}]}))
        .expect(Method::Get, "groups/g-new/extensions/com.e7labhydrator.grants", 200, json!({"made": "a:ara9"}))
        .expect(Method::Patch, "groups/g-new/extensions/com.e7labhydrator.grants", 204, json!({}));
    super::ledger::remember("abc123", &api, &journal).await.unwrap();
    assert_eq!(api.remaining(), 0);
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
    // Each is a sentence of its own that says what was not checked: the window has a text for each.
    assert!(found.unchecked.iter().all(|u| u.starts_with("Could not check ")), "{found:?}");
    assert!(found.unchecked.iter().any(|u| u.starts_with("Could not check Security Administrator for ") && u.ends_with("gave. Remove it in Entra if you do not need it.")), "{found:?}");
    assert!(found.unchecked.iter().any(|u| u.starts_with("Could not check the permissions of Perception's ") && u.contains(". Microsoft is throttling requests to this tenant (429)")), "{found:?}");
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

/// A subscription that never used Container Apps holds no Juice Shop: that
/// is an answer, not something that could not be checked.
#[tokio::test]
async fn a_subscription_without_container_apps_has_no_juice_shop_to_adopt() {
    let api = FakeApi::lenient();
    api.expect(Method::Get, "roleAssignments?api-version=2022-04-01&$filter=atScope()", 200, json!({"value": []}));
    for app in ["e7lab-juice-shop", "e7lab-juice-waf"] {
        api.expect(Method::Get, &format!("containerApps/{app}?"), 409, json!({"error": {"code": "MissingSubscriptionRegistration", "message": "The subscription is not registered to use namespace 'Microsoft.App'."}}));
    }
    let adopted = crate::engine::adopt_lab_grants(&lab(), &api, &Journal::in_memory().unwrap()).await;
    assert!(adopted.groups == 0 && adopted.unread_groups.is_empty(), "{adopted:?}");
}

/// The labs share the Juice Shops and Front Door by name: a record kept on
/// this computer never removes the ones another lab uses by now.
#[tokio::test]
async fn what_another_lab_took_over_is_left_to_it() {
    use crate::engine::{juice, juice_waf, undo::UndoOutcome};
    let sub = "22222222-2222-2222-2222-222222222222";
    for (app, url) in [("e7lab-juice-shop", juice::Home::open_to("abc123", sub)[0].app_url()), ("e7lab-juice-waf", crate::engine::juice::Home::open_to("abc123", sub)[0].waf_app_url()), ("e7lab-juice-waf", juice_waf::FrontDoor::open_to("abc123", sub)[0].group_url())] {
        // The last: tagged for a lab whose resource group is gone, so it would bill for nobody.
        for (user, deletes) in [("20261224-1313", 0), ("abc123", 1), ("20261201-0900", 1)] {
            let api = FakeApi::lenient();
            let change = Change::Created { label: "shared".into(), delete_url: url.clone(), purge_url: None };
            api.expect(Method::Get, &format!("containerApps/{app}?"), 200, json!({"tags": {"e7lab": user}}))
                .expect(Method::Get, "resourcegroups/rg-e7lab-20261224-1313?", 200, json!({"properties": {"provisioningState": "Succeeded"}}));
            let outcome = crate::engine::undo::undo(&api, Some("abc123"), &change, true).await.unwrap();
            assert_eq!(api.calls_matching(Method::Delete, "").len(), deletes, "{user} {url}");
            assert_eq!(matches!(outcome, UndoOutcome::Drifted(_)), deletes == 0, "said as it is: {user} {url}");
        }
    }
}
