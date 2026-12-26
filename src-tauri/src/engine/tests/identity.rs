//! Identity steps: the lab group, your roles and the personas' roles.

use super::*;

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

/// A PIM role setting that asks for a ticket number refuses every duration
/// alike: one request, not four, and an error that says which setting to
/// change and where. Only the expiration rule is answered with a shorter grant.
#[tokio::test]
async fn a_pim_setting_the_app_cannot_meet_is_said_once_with_where_to_change_it() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let mut lab = lab();
    lab.options.personas = vec!["lab-secadmin".into()];
    journal.set_output("abc123", "user:lab-secadmin", "u-sec").unwrap();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "directory-roles" };
    let refused = |rule: &str| json!({"error": {"code": "RoleAssignmentRequestPolicyValidationFailed", "message": format!("The following policy rules failed: [\"{rule}\"]")}});
    api.expect(Method::Get, "Security+Administrator", 200, json!({"value": [{"id": "sec", "displayName": "Security Administrator"}]}))
        .expect(Method::Get, "roleAssignmentSchedules", 200, json!({"value": []}))
        .expect(Method::Post, "roleAssignmentScheduleRequests", 400, refused("TicketingRule"));
    let error = steps::DirectoryRoles.apply(&ctx).await.unwrap_err();
    assert!(error.contains("ask for a ticket number") && error.contains("Privileged Identity Management") && error.contains("Continue hydrating"), "{error}");
    assert_eq!(api.calls_matching(Method::Post, "roleAssignmentScheduleRequests").len(), 1, "a shorter duration cannot help");
    assert!(journal.open_entries("abc123").unwrap().is_empty(), "nothing was granted");

    // The expiration rule is: 30 days refused, 15 days taken.
    api.expect(Method::Get, "Security+Administrator", 200, json!({"value": [{"id": "sec", "displayName": "Security Administrator"}]}))
        .expect(Method::Get, "roleAssignmentSchedules", 200, json!({"value": []}))
        .expect(Method::Post, "roleAssignmentScheduleRequests", 400, refused("ExpirationRule"))
        .expect(Method::Post, "roleAssignmentScheduleRequests", 201, json!({}));
    let message = steps::DirectoryRoles.apply(&ctx).await.unwrap();
    assert!(message.starts_with("Granted 1 role assignment"), "{message}");
    assert_eq!(api.remaining(), 0);
}

/// A PIM request that waits for an approval is not a role that was given.
#[tokio::test]
async fn a_role_that_waits_for_an_approval_is_said_so() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let mut lab = lab();
    lab.options.personas = vec!["lab-secadmin".into()];
    journal.set_output("abc123", "user:lab-secadmin", "u-sec").unwrap();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "directory-roles" };
    let asks = |status: u16, answer: serde_json::Value| {
        api.expect(Method::Get, "Security+Administrator", 200, json!({"value": [{"id": "sec", "displayName": "Security Administrator"}]}))
            .expect(Method::Get, "roleAssignmentSchedules", 200, json!({"value": []}))
            .expect(Method::Post, "roleAssignmentScheduleRequests", status, answer);
    };
    asks(201, json!({"status": "PendingApproval"}));
    let error = steps::DirectoryRoles.apply(&ctx).await.unwrap_err();
    assert!(error.starts_with(NEEDS_PORTAL) && error.contains("Security Administrator for ") && error.contains("Approve requests"), "{error}");
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1, "it may still be given");
    // Asked again while the first request waits: the same, and no second record.
    asks(400, json!({"error": {"code": "PendingRoleAssignmentRequest", "message": "There is already an existing pending Role assignment request."}}));
    assert_eq!(steps::DirectoryRoles.apply(&ctx).await.unwrap_err(), error);
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1);
    asks(201, json!({"status": "Denied"}));
    let error = steps::DirectoryRoles.apply(&ctx).await.unwrap_err();
    assert!(error.contains("did not give this role (request status: Denied)"), "{error}");
    assert_eq!(api.remaining(), 0);
}

/// A role activated for some hours is held now, and the step says when it
/// ends; one that ended but is listed still is not held.
#[tokio::test]
async fn a_role_that_is_only_activated_says_when_it_ends() {
    let end = |hours: i64| (chrono::Utc::now() + chrono::Duration::hours(hours)).to_rfc3339();
    let held = |kind: &str, hours: i64| json!({"id": kind, "directoryScopeId": "/", "assignmentType": kind, "scheduleInfo": {"expiration": {"type": "afterDateTime", "endDateTime": end(hours)}}});
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, "/me", 200, json!({"id": "me1"}))
        .expect(Method::Get, "Billing+Administrator", 200, json!({"value": [{"id": "billing"}]}))
        .expect(Method::Get, "roleAssignmentSchedules", 200, json!({"value": [held("Activated", 4)]}))
        .expect(Method::Get, "Security+Administrator", 200, json!({"value": [{"id": "sec"}]}))
        .expect(Method::Get, "roleAssignmentSchedules", 200, json!({"value": [held("Activated", 4), held("Assigned", 5000)]}))
        .expect(Method::Get, "'AI+Administrator", 200, json!({"value": []}))
        .expect(Method::Get, "Agent+ID+Administrator", 200, json!({"value": []}))
        .expect(Method::Get, "roleAssignments", 200, json!({"value": [{"properties": {"scope": "/subscriptions/22222222-2222-2222-2222-222222222222", "roleDefinitionId": "/providers/x/roleDefinitions/8e3af657-a8ff-443c-a75c-2fe8c4bcb635"}}]}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "operator-roles" };
    let Inspection::Done { evidence } = OperatorRoles.inspect(&ctx).await.unwrap() else { panic!("held now") };
    assert!(evidence.contains("shown: Billing Administrator (20") && evidence.ends_with(" UTC)."), "{evidence}");
    api.expect(Method::Get, "/me", 200, json!({"id": "me1"}))
        .expect(Method::Get, "Billing+Administrator", 200, json!({"value": [{"id": "billing"}]}))
        .expect(Method::Get, "roleAssignmentSchedules", 200, json!({"value": [held("Activated", -1)]}))
        .expect(Method::Get, "Security+Administrator", 200, json!({"value": []}))
        .expect(Method::Get, "'AI+Administrator", 200, json!({"value": []}))
        .expect(Method::Get, "Agent+ID+Administrator", 200, json!({"value": []}))
        .expect(Method::Get, "roleAssignments", 200, json!({"value": [{"properties": {"scope": "/subscriptions/22222222-2222-2222-2222-222222222222", "roleDefinitionId": "/providers/x/roleDefinitions/8e3af657-a8ff-443c-a75c-2fe8c4bcb635"}}]}));
    assert!(matches!(OperatorRoles.inspect(&ctx).await.unwrap(), Inspection::Needed { changes } if changes == ["Assign Billing Administrator to you"]));
}
