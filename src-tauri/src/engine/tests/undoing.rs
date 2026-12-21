//! Undoing one recorded change: restores that keep what an admin added since, deletes Microsoft refuses or finishes late, purges, and objects found by name.

use super::*;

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
async fn a_foundry_agent_whose_address_foundry_does_not_find_is_deleted_again_not_taken_for_gone() {
    // Seen live: this 404 was taken for gone, and the agent came back with the account.
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let url = "https://aif-e7lab-abc123.services.ai.azure.com/api/projects/lab-abc123/agents/e7lab-abc123-helpdesk?api-version=v1";
    journal.record("abc123", "foundry-agent", &Change::Created { label: "Foundry agent e7lab-abc123-helpdesk".into(), delete_url: url.into(), purge_url: None }).unwrap();
    let unmapped = json!({"error": {"code": "ResourceNotFound", "message": "Subdomain does not map to a resource."}});
    let account = json!({"data": [{"id": "/subscriptions/s/resourceGroups/rg/providers/Microsoft.CognitiveServices/accounts/aif-e7lab-abc123"}]});
    api.expect(Method::Delete, "agents/e7lab-abc123-helpdesk", 404, unmapped.clone())
        .expect(Method::Post, "Microsoft.ResourceGraph", 200, account.clone())
        .expect(Method::Delete, "agents/e7lab-abc123-helpdesk", 204, json!(null));
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(report.removed.len(), 1, "{report:?}");
    assert_eq!(api.remaining(), 0);

    // Never found while Azure lists the account: it stays on the list.
    journal.record("abc123", "foundry-agent", &Change::Created { label: "Foundry agent e7lab-abc123-helpdesk".into(), delete_url: url.into(), purge_url: None }).unwrap();
    api.expect(Method::Delete, "agents/e7lab-abc123-helpdesk", 404, unmapped.clone());
    for _ in 0..6 {
        api.expect(Method::Post, "Microsoft.ResourceGraph", 200, account.clone()).expect(Method::Delete, "agents/e7lab-abc123-helpdesk", 404, unmapped.clone());
    }
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert!(report.removed.is_empty(), "{report:?}");
    assert!(report.residuals[0].reason.contains("Dehydrate lab again"), "{report:?}");
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1);
    assert_eq!(api.remaining(), 0);

    // Once the account is gone too, so is the agent with it.
    api.expect(Method::Delete, "agents/e7lab-abc123-helpdesk", 404, unmapped).expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": []}));
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(report.removed.len(), 1, "{report:?}");
    assert!(journal.open_entries("abc123").unwrap().is_empty());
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

#[tokio::test]
async fn an_azure_resource_scheduled_for_delete_counts_as_still_being_deleted() {
    let api = FakeApi::new();
    let env = "https://management.azure.com/subscriptions/s/resourceGroups/rg-e7lab-shared/providers/Microsoft.App/managedEnvironments/e7lab-home?api-version=2024-03-01";
    api.expect(Method::Delete, "managedEnvironments/e7lab-home", 202, json!(null));
    // A minute for the delete itself, then up to 25 minutes with the other long deletes.
    for _ in 0..(6 + 150) {
        api.expect(Method::Get, "managedEnvironments/e7lab-home", 200, json!({"properties": {"provisioningState": "ScheduledForDelete"}}));
    }
    // The leftover search gives it a minute, then waits for it with the rest.
    let address = super::remove_object(&api, env, None).await.unwrap().expect("still being deleted after the first minute");
    let mut lines = vec![];
    let settled = super::wait_for_leftovers(&api, "abc123", vec![("Juice Shop home".into(), address)], "Remove leftovers again", &mut |m| lines.push(m)).await;
    assert!(settled.gone.is_empty() && settled.stopped.is_empty());
    assert_eq!(settled.deleting.len(), 1);
    assert!(settled.deleting[0].1.starts_with(super::STILL_DELETING), "{:?}", settled.deleting);
    assert!(lines.iter().any(|l| l.starts_with("Waiting for Azure to finish deleting Juice Shop home")), "{lines:?}");
    assert_eq!(api.remaining(), 0);
}
