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
        .expect(Method::Post, "roleAssignmentScheduleRequests", 201, json!({"id": "rm1", "status": "Revoked"}));
    assert!(matches!(super::undo(&api, Some("abc123"), &change, false).await, Ok(super::UndoOutcome::Removed)));
    // A role no longer held is simply gone.
    let api = FakeApi::new();
    api.expect(Method::Get, "roleAssignmentSchedules", 200, json!({"value": []}))
        .expect(Method::Post, "roleAssignmentScheduleRequests", 400, json!({"error": {"code": "RoleAssignmentDoesNotExist"}}));
    assert!(matches!(super::undo(&api, Some("abc123"), &change, false).await, Ok(super::UndoOutcome::Removed)));
}

/// PIM answers 201 to a request it only wrote down: the role counts as taken
/// back when PIM says so, or when it is no longer active.
#[tokio::test]
async fn a_role_is_only_taken_back_once_it_is_gone() {
    let change = Change::RoleAssigned { label: "Security Administrator for you (operator)".into(), principal_id: "u1".into(), role_definition_id: "r1".into() };
    let held = json!({"value": [{"id": "s1"}]});
    let asked = |status: &str| {
        let api = FakeApi::new();
        api.expect(Method::Get, "roleAssignmentSchedules", 200, held.clone()).expect(Method::Post, "roleAssignmentScheduleRequests", 201, json!({"id": "rm1", "status": status}));
        api
    };
    let api = asked("PendingProvisioning");
    api.expect(Method::Get, "roleAssignmentSchedules", 200, held.clone()).expect(Method::Get, "roleAssignmentSchedules", 200, json!({"value": []}));
    assert!(matches!(super::undo(&api, Some("abc123"), &change, false).await, Ok(super::UndoOutcome::Removed)));
    assert_eq!(api.remaining(), 0);
    let api = asked("PendingProvisioning");
    for _ in 0..5 {
        api.expect(Method::Get, "roleAssignmentSchedules", 200, held.clone());
    }
    assert!(super::undo(&api, Some("abc123"), &change, false).await.unwrap_err().contains("still active"));
    for (status, said) in [("PendingApproval", "waits for an approval"), ("Failed", "did not remove this role (request status: Failed)")] {
        let error = super::undo(&asked(status), Some("abc123"), &change, false).await.unwrap_err();
        assert!(error.contains(said), "{error}");
    }
}

/// Microsoft renamed or dropped the field the app compares: nobody changed
/// the setting, nothing is written, and the record stays for a later version.
#[tokio::test]
async fn a_setting_whose_field_is_gone_is_not_blamed_on_someone() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    tap_entry(&journal);
    api.expect(Method::Get, "policies/tap", 200, json!({"status": "enabled"}));
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert!(report.residuals[0].reason.contains("no longer holds the setting 'state'") && !report.residuals[0].reason.contains("someone changed this setting"), "{report:?}");
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1);
    assert!(api.calls_matching(Method::Patch, "").is_empty());
    // An address Microsoft no longer knows is not a setting that is gone.
    api.expect(Method::Get, "policies/tap", 404, json!({"error": {"code": "BadRequest", "message": "Resource not found for the segment 'tap'."}}));
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert!(report.residuals[0].reason.starts_with("Microsoft no longer answers at the address"), "{report:?}");
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1);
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

/// What each cleanup calls its retry, as it reads after "choose": its
/// button with "again", or the command line's own words.
const RETRIES: [&str; 6] = ["Dehydrate lab again", "Save cost again", "Remove leftovers again", "Remove lab 20261221-2100's objects again", "Remove Active Directory again", "the same command again"];

/// A delete that left a copy in the recycle bin says so in two sentences,
/// the way on worded like Dehydrate's other retries: every cleanup then
/// names its own button in it, and the window finds the sentence's text.
#[tokio::test]
async fn a_copy_left_in_the_recycle_bin_names_the_cleanups_own_retry() {
    let (user, bin) = ("https://graph.microsoft.com/v1.0/users/u1", "https://graph.microsoft.com/v1.0/directory/deletedItems/u1");
    // Deleted, and the purge refused.
    let api = FakeApi::lenient();
    api.expect(Method::Delete, "/v1.0/users/u1", 204, json!(null)).expect(Method::Delete, "deletedItems/u1", 400, json!({"error": {"message": "Bad request"}}));
    let refused = super::remove_object(&api, user, Some(bin)).await.unwrap_err();
    assert_eq!(refused, "Deleted, but could not purge it (HTTP 400). Choose Dehydrate lab again to purge it.");
    // Deleted, and still listed in the recycle bin after every try.
    let api = FakeApi::lenient();
    api.expect(Method::Delete, "/v1.0/users/u1", 204, json!(null)).expect(Method::Get, "deletedItems/u1", 200, json!({"id": "u1"}));
    let listed = super::remove_object(&api, user, Some(bin)).await.unwrap_err();
    assert_eq!(listed, "Deleted, but it is still in the recycle bin. Choose Dehydrate lab again to purge it.");
    for again in RETRIES {
        assert_eq!(super::cleanup_reason(&refused, again), format!("Deleted, but could not purge it (HTTP 400). Choose {again} to purge it."));
        assert_eq!(super::cleanup_reason(&listed, again), format!("Deleted, but it is still in the recycle bin. Choose {again} to purge it."));
    }
}

/// A persona whose delete Microsoft still refuses after its admin roles
/// were taken off: what the app did and the way on stand before Microsoft's
/// answer. After it they were cut with that answer, so no cleanup said them.
#[tokio::test]
async fn a_persona_still_refused_after_its_roles_were_taken_off_says_so_with_the_cleanups_own_retry() {
    let api = FakeApi::lenient();
    api.expect(Method::Get, "roleAssignments?$filter=principalId%20eq%20'u1'", 200, json!({"value": [{"id": "ra1", "roleDefinitionId": "role-secadmin", "directoryScopeId": "/"}]}))
        .expect(Method::Post, "roleAssignmentScheduleRequests", 201, json!({"id": "req1"}));
    // The first delete, and the five after the roles were taken off.
    for _ in 0..6 {
        api.expect(Method::Delete, "/v1.0/users/u1", 403, json!({"error": {"code": "Authorization_RequestDenied", "message": "Insufficient privileges to complete the operation."}}));
    }
    let error = super::remove_object(&api, "https://graph.microsoft.com/v1.0/users/u1", None).await.unwrap_err();
    assert_eq!(api.calls_matching(Method::Delete, "/v1.0/users/u1").len(), 6);
    // Microsoft's answer follows as it came: the activity log keeps it whole.
    assert!(error.starts_with("Its 1 admin role(s) were taken off; choose Dehydrate lab again in a few minutes. Permission required: DELETE /v1.0/users/u1 returned 403"), "{error}");
    for again in RETRIES {
        let reason = super::cleanup_reason(&error, again);
        assert!(reason.starts_with(&format!("Its 1 admin role(s) were taken off; choose {again} in a few minutes. Microsoft refused this (403): Insufficient privileges to complete the operation.")), "{reason}");
        assert!(reason.ends_with(&format!("on Connect, then {again}.")), "{reason}");
        assert!(!reason.contains("Continue hydrating") && !reason.contains("Dehydrate again") && (again.starts_with("Dehydrate") || !reason.contains("Dehydrate")), "{reason}");
    }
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

/// A create that was interrupted is looked for in the whole list: not on its
/// first page does not mean it was never made.
#[tokio::test]
async fn an_interrupted_create_is_found_on_a_later_page() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let find = "https://graph.microsoft.com/beta/deviceManagement/deviceManagementScripts?$select=id,displayName";
    journal
        .record("abc123", "vm-apps", &Change::Pending {
            label: "Intune script 'mine'".into(),
            find_url: find.into(),
            name_field: Some("displayName".into()),
            name: Some("mine".into()),
            delete_url: "https://graph.microsoft.com/beta/deviceManagement/deviceManagementScripts/{id}".into(),
            purge_url: None,
        })
        .unwrap();
    let first = json!({"value": [{"id": "s1", "displayName": "other"}], "@odata.nextLink": "https://graph.microsoft.com/beta/deviceManagement/deviceManagementScripts?$skiptoken=2"});
    api.expect(Method::Get, "deviceManagementScripts?$select", 200, first.clone())
        .expect(Method::Get, "deviceManagementScripts?$select", 200, first)
        .expect(Method::Get, "$skiptoken=2", 200, json!({"value": [{"id": "s2", "displayName": "mine"}]}))
        .expect(Method::Delete, "deviceManagementScripts/s2", 204, json!(null));
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(api.calls_matching(Method::Delete, "deviceManagementScripts/s2").len(), 1, "{report:?}");
    assert!(api.calls_matching(Method::Delete, "deviceManagementScripts/s1").is_empty());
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
    assert!(error.starts_with("The user carries another lab's marker (E7 Lab zzz999), so its admin roles were left as they are. Permission required: DELETE /v1.0/users/u7 returned 403"), "{error}");
    assert!(api.calls_matching(Method::Get, "roleAssignments").is_empty());
    assert!(api.calls_matching(Method::Post, "roleAssignmentScheduleRequests").is_empty());
    // The app's own sentence stands before Microsoft's answer, so a cleanup's summary keeps it.
    for again in RETRIES {
        let reason = super::cleanup_reason(&error, again);
        assert!(reason.starts_with("The user carries another lab's marker (E7 Lab zzz999), so its admin roles were left as they are. Microsoft refused this (403): Insufficient privileges to complete the operation."), "{reason}");
    }

    // Taking the roles off failed as well: said first, with why, before Microsoft's answer to the delete.
    let api = FakeApi::lenient();
    api.expect(Method::Delete, "/v1.0/users/u7", 403, json!({"error": {"code": "Authorization_RequestDenied", "message": "Insufficient privileges to complete the operation."}}))
        .expect(Method::Get, "users/u7?$select=employeeType", 200, json!({"id": "u7", "employeeType": ""}))
        .expect(Method::Get, "roleAssignments?$filter=principalId%20eq%20'u7'", 500, json!({"error": {"code": "InternalServerError", "message": "The service is busy."}}));
    let error = super::undo(&api, Some("abc123"), &change, false).await.unwrap_err();
    assert!(error.starts_with("Taking the persona's admin roles off first failed too ("), "{error}");
    assert!(error.contains("). Permission required: DELETE /v1.0/users/u7 returned 403"), "{error}");
    for again in RETRIES {
        let reason = super::cleanup_reason(&error, again);
        assert!(reason.starts_with("Taking the persona's admin roles off first failed too (") && reason.contains("). Microsoft refused this (403): Insufficient privileges to complete the operation."), "{reason}");
    }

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
    let settled = super::wait_for_leftovers(&api, "abc123", vec![("Juice Shop home".into(), address)], "Remove leftovers again", false, &mut |m| lines.push(m)).await;
    assert!(settled.gone.is_empty() && settled.stopped.is_empty());
    assert_eq!(settled.deleting.len(), 1);
    assert!(settled.deleting[0].1.starts_with(super::STILL_DELETING), "{:?}", settled.deleting);
    assert!(lines.iter().any(|l| l.starts_with("Waiting for Azure to finish deleting Juice Shop home")), "{lines:?}");
    assert_eq!(api.remaining(), 0);
}

/// Takes every delete (202) and shows what it deletes as "Deleting", until
/// the delete of anything named `breaks` loses the network; every read
/// after `reads_work` fails the way `read_error` says.
struct TakenThenLost {
    breaks: &'static str,
    reads_work: u32,
    read_error: &'static str,
    reads: std::sync::atomic::AtomicU32,
    /// How many reads had been made when the network was lost.
    reads_at_break: std::sync::atomic::AtomicU32,
}

/// What any request says once the sign-in cannot be renewed because the
/// network is gone: access is lost, whichever address was asked.
const NETWORK_LOST: &str = "Microsoft could not be reached: Microsoft sign-in could not be reached to renew access (network, proxy or timeout). Check the network connection (Wi-Fi, VPN or proxy), then run it again.";

/// As `read_error`: no address answers while the sign-in is still good. The
/// client then names the address it asked, and only Microsoft Graph's says
/// that access is lost: Azure's own says no more than that this request failed.
const NO_ANSWER: &str = "no answer";

/// What the client says of an address that does not answer.
fn not_reached(url: &str) -> String {
    let origin = url.splitn(4, '/').take(3).collect::<Vec<_>>().join("/");
    format!("Microsoft could not be reached (could not connect) at {origin}. Check the network connection (Wi-Fi, VPN or proxy), then run it again.")
}

#[async_trait::async_trait]
impl crate::api::Api for TakenThenLost {
    async fn send(&self, method: Method, url: &str, _body: Option<Value>) -> Result<crate::api::ApiResponse, crate::api::ApiError> {
        use std::sync::atomic::Ordering::SeqCst;
        let answer = |status: u16, body: Value| Ok(crate::api::ApiResponse { status, body, ..Default::default() });
        match method {
            Method::Delete if !self.breaks.is_empty() && url.contains(self.breaks) => {
                self.reads_at_break.store(self.reads.load(SeqCst), SeqCst);
                Err(crate::api::ApiError::failed(if self.read_error == NO_ANSWER { not_reached(url) } else { NETWORK_LOST.to_owned() }))
            }
            Method::Delete => answer(202, Value::Null),
            // An error of Azure's own is answered as Azure answers it; anything else is the network.
            _ if self.reads.fetch_add(1, SeqCst) >= self.reads_work && self.read_error == "500" => answer(500, json!({"error": {"code": "InternalServerError", "message": "The server had an internal error."}})),
            _ if self.reads.load(SeqCst) > self.reads_work && self.read_error == NO_ANSWER => Err(crate::api::ApiError::failed(not_reached(url))),
            _ if self.reads.load(SeqCst) > self.reads_work => Err(crate::api::ApiError::Failed(self.read_error.into())),
            _ => answer(200, json!({"properties": {"provisioningState": "Deleting"}})),
        }
    }
}

/// The fake's network errors are the client's: Microsoft Graph not
/// answering, or the sign-in not renewed, is access lost; Azure not
/// answering is one failed request.
#[test]
fn only_graph_or_the_sign_in_not_answering_counts_as_access_lost() {
    assert!(super::access_lost(NETWORK_LOST));
    assert!(super::access_lost(&not_reached("https://graph.microsoft.com/v1.0/groups/g1")));
    let azure = not_reached("https://management.azure.com/subscriptions/s/resourceGroups/rg-e7lab-abc123?api-version=2021-04-01");
    assert_eq!(azure, "Microsoft could not be reached (could not connect) at https://management.azure.com. Check the network connection (Wi-Fi, VPN or proxy), then run it again.");
    assert!(!super::access_lost(&azure));
}

/// Azure took a delete and can then not be read: the wait ends, at once when
/// the network or the sign-in is lost and after a minute of failed reads
/// otherwise, and the item is said as not read. Before, every failed read
/// counted as "still being deleted" for 25 minutes, and the result said so.
#[tokio::test]
async fn a_leftover_that_cannot_be_read_after_its_delete_is_not_called_still_deleting() {
    let address = "https://management.azure.com/subscriptions/s/resourceGroups/rg-e7lab-abc123?api-version=2021-04-01";
    let pending = || vec![("Resource group rg-e7lab-abc123".to_owned(), address.to_owned()), ("Resource group rg-e7lab-abc123-identity".to_owned(), address.replace("abc123?", "abc123-identity?"))];
    // The network is lost: one failed read ends the wait for both.
    let api = TakenThenLost { breaks: "", reads_work: 0, read_error: NETWORK_LOST, reads: 0.into(), reads_at_break: 0.into() };
    let settled = super::wait_for_leftovers(&api, "abc123", pending(), "Remove leftovers again", false, &mut |_| {}).await;
    assert_eq!(api.reads.load(std::sync::atomic::Ordering::SeqCst), 1, "no 25 minutes of reads that all fail");
    assert!(settled.deleting.is_empty() && settled.gone.is_empty() && settled.stopped.is_empty());
    assert_eq!(settled.unread.len(), 2, "{:?}", settled.unread);
    let why = &settled.unread[0].1;
    assert_eq!(why, "Azure took the delete, but the network or your sign-in was lost before the app could read whether it is gone. Choose Remove leftovers again once Azure can be read: it looks again.");
    assert!(!why.starts_with(super::STILL_DELETING));
    let line = super::Residual { label: settled.unread[0].0.clone(), reason: why.clone(), portal_url: None };
    assert_eq!(line.kind(), super::ResidualKind::Failed, "not confirmed: the cleanup is not clean");

    // Azure itself answers with an error for a minute: the same, for that item.
    let api = TakenThenLost { breaks: "", reads_work: 0, read_error: "500", reads: 0.into(), reads_at_break: 0.into() };
    let settled = super::wait_for_leftovers(&api, "abc123", pending(), "Remove leftovers again", false, &mut |_| {}).await;
    assert_eq!(api.reads.load(std::sync::atomic::Ordering::SeqCst), 12, "six reads each, then no more");
    assert!(settled.deleting.is_empty() && settled.unread.len() == 2, "{:?} {:?}", settled.deleting, settled.unread);
    let why = &settled.unread[0].1;
    assert!(why.starts_with("Azure took the delete, but the app could not read whether it is gone. ") && why.ends_with(". Choose Remove leftovers again once Azure can be read: it looks again."), "{why}");
    assert!(!why.contains('{'), "what Microsoft said is summarised, not shown raw: {why}");
    // Advice that comes with Microsoft's answer names the cleanup's own retry, never Hydrate's button.
    let throttled = "GET /subscriptions/s/resourceGroups/rg-e7lab-abc123 returned 429 (TooManyRequests): Too many requests. Microsoft is throttling requests to this tenant: wait a few minutes, then run it again.";
    for again in RETRIES {
        assert_eq!(
            super::removal::leftover_unread(Some(throttled), again),
            format!("Azure took the delete, but the app could not read whether it is gone. Microsoft is throttling requests to this tenant (429): wait a few minutes, then choose {again}. Choose {again} once Azure can be read: it looks again.")
        );
    }
}

/// The same for a delete of a change on the lab's record, which Dehydrate,
/// Save cost and Remove Active Directory wait for at their end: once Azure
/// cannot be read the wait ends, the line says the delete was taken and not
/// read, with the cleanup's own retry, and the change stays on the record
/// for that retry. It is never "still being deleted", and never removed.
#[tokio::test]
async fn a_recorded_delete_that_cannot_be_read_is_not_called_still_deleting() {
    use super::removal::{settle_deletes, Cleanup, PendingDelete, UNREAD_AFTER};
    let reads = |api: &TakenThenLost| api.reads.load(std::sync::atomic::Ordering::SeqCst);
    // Two groups whose delete Azure took, on the lab's record.
    let recorded = |journal: &Journal| -> Vec<PendingDelete> {
        ["rg-e7lab-abc123", "rg-e7lab-abc123-identity"]
            .iter()
            .map(|name| {
                let (label, url) = (format!("Resource group {name}"), format!("https://management.azure.com/subscriptions/s/resourceGroups/{name}?api-version=2021-04-01"));
                let entry_id = journal.record("abc123", "resource-group", &Change::Created { label: label.clone(), delete_url: url.clone(), purge_url: None }).unwrap();
                PendingDelete { entry_id, step_id: "resource-group".into(), label, url }
            })
            .collect()
    };
    let nothing = || super::DehydrateReport { removed: vec![], residuals: vec![] };
    // Not gone as far as anyone knows: on the record, and looked for by the leftover search.
    let kept_open = |journal: &Journal, report: &super::DehydrateReport| {
        let open = journal.open_entries("abc123").unwrap();
        assert_eq!(open.len(), 2, "both stay on the record for the next run");
        assert!(open.iter().all(|e| journal.output("abc123", &super::sweep::undo_failed_key(e.id)).unwrap().is_some()), "the leftover search looks for them");
        assert!(report.removed.is_empty(), "{report:?}");
        assert!(report.residuals.iter().all(|r| r.kind() == super::ResidualKind::Failed), "not confirmed: the cleanup is not clean: {report:?}");
        assert_eq!(super::not_removed(report), 2);
    };

    // The network is lost: one failed read ends the wait for both.
    let journal = Journal::in_memory().unwrap();
    let api = TakenThenLost { breaks: "", reads_work: 0, read_error: NETWORK_LOST, reads: 0.into(), reads_at_break: 0.into() };
    let mut report = nothing();
    let gone = settle_deletes("abc123", &api, &journal, recorded(&journal), &mut report, &mut |_| {}, Cleanup::SaveCost, false).await.unwrap();
    assert_eq!(reads(&api), 1, "no 25 minutes of reads that all fail");
    assert!(gone.is_empty());
    assert_eq!(report.residuals.len(), 2, "{report:?}");
    assert_eq!(report.residuals[0].label, "Resource group rg-e7lab-abc123");
    for line in &report.residuals {
        assert_eq!(line.reason, "Azure took the delete, but the network or your sign-in was lost before the app could read whether it is gone. Choose Save cost again once Azure can be read: it looks again.");
    }
    kept_open(&journal, &report);

    // The pass before the wait lost access: the same, and nothing is read
    // or waited for.
    let journal = Journal::in_memory().unwrap();
    let api = TakenThenLost { breaks: "", reads_work: 0, read_error: NO_ANSWER, reads: 0.into(), reads_at_break: 0.into() };
    let (mut report, mut said) = (nothing(), vec![]);
    let gone = settle_deletes("abc123", &api, &journal, recorded(&journal), &mut report, &mut |line| said.push(line), Cleanup::SaveCost, true).await.unwrap();
    assert_eq!(reads(&api), 0, "not one read");
    assert!(gone.is_empty() && said.is_empty(), "no \"Waiting for Azure\": {said:?}");
    assert_eq!(report.residuals.len(), 2, "{report:?}");
    for line in &report.residuals {
        assert_eq!(line.reason, "Azure took the delete, but the network or your sign-in was lost before the app could read whether it is gone. Choose Save cost again once Azure can be read: it looks again.");
    }
    kept_open(&journal, &report);

    // Azure itself answers with an error for a minute: the same, for each item.
    let journal = Journal::in_memory().unwrap();
    let api = TakenThenLost { breaks: "", reads_work: 0, read_error: "500", reads: 0.into(), reads_at_break: 0.into() };
    let mut report = nothing();
    let gone = settle_deletes("abc123", &api, &journal, recorded(&journal), &mut report, &mut |_| {}, Cleanup::SaveCost, false).await.unwrap();
    assert_eq!(reads(&api), 2 * UNREAD_AFTER, "a minute of reads each, then no more");
    assert!(gone.is_empty());
    assert_eq!(report.residuals.len(), 2, "{report:?}");
    for line in &report.residuals {
        assert_eq!(line.reason, "Azure took the delete, but the app could not read whether it is gone. Microsoft answered 500: The server had an internal error. Choose Save cost again once Azure can be read: it looks again.");
        assert!(!line.reason.starts_with(super::STILL_DELETING));
    }
    kept_open(&journal, &report);

    // Azure's address stops answering during the wait, with the sign-in
    // still good: that alone is not access lost, so it is a minute of reads
    // too, and the line carries what the client said.
    let journal = Journal::in_memory().unwrap();
    let api = TakenThenLost { breaks: "", reads_work: 0, read_error: NO_ANSWER, reads: 0.into(), reads_at_break: 0.into() };
    let mut report = nothing();
    let gone = settle_deletes("abc123", &api, &journal, recorded(&journal), &mut report, &mut |_| {}, Cleanup::SaveCost, false).await.unwrap();
    assert_eq!(reads(&api), 2 * UNREAD_AFTER);
    assert!(gone.is_empty());
    for line in &report.residuals {
        assert!(line.reason.starts_with("Azure took the delete, but the app could not read whether it is gone. Microsoft could not be reached (could not connect) at https://management.azure.com."), "{}", line.reason);
        assert!(line.reason.ends_with(" Choose Save cost again once Azure can be read: it looks again."), "{}", line.reason);
    }
    kept_open(&journal, &report);

    // A read that works in between starts the minute anew, and a group Azure
    // goes on deleting is still said as that.
    let journal = Journal::in_memory().unwrap();
    let api = FakeApi::new();
    let pending = recorded(&journal).into_iter().take(1).collect::<Vec<_>>();
    for _ in 0..(UNREAD_AFTER - 1) {
        api.expect(Method::Get, "rg-e7lab-abc123", 500, json!({"error": {"code": "InternalServerError"}}));
    }
    api.expect(Method::Get, "rg-e7lab-abc123", 200, json!({"properties": {"provisioningState": "Deleting"}}));
    for _ in 0..(UNREAD_AFTER - 1) {
        api.expect(Method::Get, "rg-e7lab-abc123", 500, json!({"error": {"code": "InternalServerError"}}));
    }
    api.expect(Method::Get, "rg-e7lab-abc123", 404, json!(null));
    let mut report = nothing();
    let gone = settle_deletes("abc123", &api, &journal, pending, &mut report, &mut |_| {}, Cleanup::SaveCost, false).await.unwrap();
    assert_eq!((gone.len(), api.remaining()), (1, 0));
    assert_eq!(report.removed, ["Resource group rg-e7lab-abc123"]);
    assert!(report.residuals.is_empty(), "{report:?}");
}

/// Each cleanup names its own retry in that line, and its next run looks
/// again: the group is then gone, and the change leaves the record.
#[tokio::test]
async fn each_cleanup_stops_waiting_once_access_is_lost_and_its_next_run_looks_again() {
    let unread = |button: &str| format!("Azure took the delete, but the network or your sign-in was lost before the app could read whether it is gone. Choose {button} once Azure can be read: it looks again.");
    // Azure takes the delete and shows the group as "Deleting" for the delete's own minute; then the network is gone and the sign-in cannot be renewed.
    let lost = || TakenThenLost { breaks: "", reads_work: 6, read_error: NETWORK_LOST, reads: 0.into(), reads_at_break: 0.into() };
    let reads = |api: &TakenThenLost| api.reads.load(std::sync::atomic::Ordering::SeqCst);
    let group = "https://management.azure.com/subscriptions/s/resourceGroups/rg-e7lab-abc123?api-version=2021-04-01";
    let identity_group = crate::engine::identity::group_url(&lab().subscription_id, "abc123");
    let line = |report: &super::DehydrateReport, name: &str| report.residuals.iter().find(|r| r.label == name).cloned().unwrap_or_else(|| panic!("a line for {name}: {report:?}"));

    // Dehydrate.
    let journal = Journal::in_memory().unwrap();
    journal.record("abc123", "resource-group", &Change::Created { label: "Resource group rg-e7lab-abc123".into(), delete_url: group.into(), purge_url: None }).unwrap();
    let api = lost();
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(reads(&api), 7, "one failed read after the delete's own minute");
    let left = line(&report, "Resource group rg-e7lab-abc123");
    assert_eq!((left.reason.as_str(), left.kind()), (unread("Dehydrate lab again").as_str(), super::ResidualKind::Failed));
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1, "kept for the next Dehydrate");
    // Azure has finished since: the next Dehydrate asks, and the group is gone.
    let api = FakeApi::lenient();
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(api.calls_matching(Method::Delete, "rg-e7lab-abc123").len(), 1);
    assert_eq!(report.removed, ["Resource group rg-e7lab-abc123"]);
    assert!(report.residuals.is_empty() && journal.open_entries("abc123").unwrap().is_empty(), "{report:?}");

    // Save cost.
    let journal = Journal::in_memory().unwrap();
    journal.record("abc123", "resource-group", &Change::Created { label: "Resource group rg-e7lab-abc123".into(), delete_url: group.into(), purge_url: None }).unwrap();
    let api = lost();
    let report = remove_billable(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(reads(&api), 7);
    let left = line(&report, "Resource group rg-e7lab-abc123");
    assert_eq!((left.reason.as_str(), left.kind()), (unread("Save cost again").as_str(), super::ResidualKind::Failed));
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1, "kept for the next Save cost");
    let api = FakeApi::lenient();
    let report = remove_billable(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(api.calls_matching(Method::Delete, "rg-e7lab-abc123").len(), 1);
    assert_eq!(report.removed, ["Resource group rg-e7lab-abc123"]);
    assert!(report.residuals.is_empty() && journal.open_entries("abc123").unwrap().is_empty(), "{report:?}");

    // Remove Active Directory.
    let journal = Journal::in_memory().unwrap();
    let label = crate::engine::identity::group_label("abc123");
    journal.record("abc123", crate::engine::identity::SERVERS_STEP, &Change::Created { label: label.clone(), delete_url: identity_group, purge_url: None }).unwrap();
    let api = lost();
    let report = crate::engine::remove_identity(&lab(), &api, &journal, |_| {}).await.unwrap();
    assert_eq!(reads(&api), 7);
    let left = line(&report, &label);
    assert_eq!((left.reason.as_str(), left.kind()), (unread("Remove Active Directory again").as_str(), super::ResidualKind::Failed));
    assert!(crate::engine::identity::on_record(&journal, "abc123").unwrap(), "kept for the next Remove Active Directory");
}

/// A cleanup loses the network at a later delete, while Azure deletes a
/// resource group it took before: the pass stops, and the group is not read
/// again. The sign-in is still good, so a read of it would fail with
/// Azure's own address, which alone does not say that access is lost: the
/// wait would spend a minute of such reads before it gave up. The group is
/// said as taken and not read, with the cleanup's own retry, never as still
/// being deleted, and stays on the record.
#[tokio::test]
async fn no_cleanup_waits_for_azure_once_a_later_delete_lost_access() {
    use std::sync::atomic::Ordering::SeqCst;
    let group = "https://management.azure.com/subscriptions/s/resourceGroups/rg-e7lab-abc123?api-version=2021-04-01";
    // Nothing answers any more once the resource group has had its own minute.
    let down = |breaks: &'static str| TakenThenLost { breaks, reads_work: 6, read_error: NO_ANSWER, reads: 0.into(), reads_at_break: 0.into() };
    let stopped_without_a_wait = |api: &TakenThenLost, journal: &Journal, report: &super::DehydrateReport, group: &str, button: &str| {
        assert_eq!(api.reads_at_break.load(SeqCst), 6, "the resource group's own minute came first");
        assert_eq!(api.reads.load(SeqCst), 7, "the failed delete looks once whether its object is gone; the resource group is not read again");
        let line = |label: &str| report.residuals.iter().find(|r| r.label == label).cloned().unwrap_or_else(|| panic!("a line for {label}: {report:?}"));
        let left = line(group);
        assert_eq!(left.reason, format!("Azure took the delete, but the network or your sign-in was lost before the app could read whether it is gone. Choose {button} once Azure can be read: it looks again."));
        assert_eq!(left.kind(), super::ResidualKind::Failed, "not confirmed: the cleanup is not clean");
        assert!(line("The rest of the lab's changes").reason.starts_with("Not tried: the network or your sign-in was lost (Microsoft could not be reached (could not connect) at https://graph.microsoft.com"), "{report:?}");
        assert!(!report.residuals.iter().any(|r| r.reason.starts_with(super::STILL_DELETING)), "{report:?}");
        assert!(report.removed.is_empty(), "{report:?}");
        let open = journal.open_entries("abc123").unwrap();
        assert_eq!(open.len(), 2, "both stay on the record for the next run");
        assert!(open.iter().all(|e| journal.output("abc123", &super::sweep::undo_failed_key(e.id)).unwrap().is_some()), "the leftover search looks for them");
    };

    // Dehydrate. Undone newest first: the resource group, then the lab group.
    let journal = Journal::in_memory().unwrap();
    journal.record("abc123", "lab-group", &Change::Created { label: "Group LAB-E7-abc123".into(), delete_url: "https://graph.microsoft.com/v1.0/groups/g1".into(), purge_url: None }).unwrap();
    journal.record("abc123", "resource-group", &Change::Created { label: "Resource group rg-e7lab-abc123".into(), delete_url: group.into(), purge_url: None }).unwrap();
    let api = down("/groups/g1");
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    stopped_without_a_wait(&api, &journal, &report, "Resource group rg-e7lab-abc123", "Dehydrate lab again");

    // Save cost: the resource group, then the lab desktop's device record.
    let journal = Journal::in_memory().unwrap();
    journal.record("abc123", "session-host", &Change::Created { label: "Entra device vm-e7lab".into(), delete_url: "https://graph.microsoft.com/v1.0/devices/d1".into(), purge_url: None }).unwrap();
    journal.record("abc123", "resource-group", &Change::Created { label: "Resource group rg-e7lab-abc123".into(), delete_url: group.into(), purge_url: None }).unwrap();
    let api = down("/devices/d1");
    let report = remove_billable(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    stopped_without_a_wait(&api, &journal, &report, "Resource group rg-e7lab-abc123", "Save cost again");

    // Remove Active Directory: the servers' resource group, then an object in Microsoft Graph.
    let journal = Journal::in_memory().unwrap();
    let label = crate::engine::identity::group_label("abc123");
    journal.record("abc123", crate::engine::identity::SENSOR_STEP, &Change::Created { label: "Sensor record".into(), delete_url: "https://graph.microsoft.com/beta/security/identities/sensors/s1".into(), purge_url: None }).unwrap();
    journal.record("abc123", crate::engine::identity::SERVERS_STEP, &Change::Created { label: label.clone(), delete_url: crate::engine::identity::group_url(&lab().subscription_id, "abc123"), purge_url: None }).unwrap();
    let api = down("/sensors/s1");
    let report = crate::engine::remove_identity(&lab(), &api, &journal, |_| {}).await.unwrap();
    stopped_without_a_wait(&api, &journal, &report, &label, "Remove Active Directory again");
}

/// Remove leftovers loses the network while Azure deletes an earlier item:
/// it does not wait 25 minutes for reads that cannot work.
#[tokio::test]
async fn remove_leftovers_does_not_wait_for_azure_once_access_is_lost() {
    let url = |name: &str| format!("https://management.azure.com/subscriptions/s/resourceGroups/{name}?api-version=2021-04-01");
    let group = |name: &str| super::sweep::Leftover { kind: "Azure resource group".into(), name: name.into(), delete_url: Some(url(name)), purge_url: None, billable: true, held: false };
    let api = TakenThenLost { breaks: "rg-e7lab-abc123-identity", reads_work: u32::MAX, read_error: "", reads: 0.into(), reads_at_break: 0.into() };
    let report = super::sweep::remove(&api, "abc123", &[group("rg-e7lab-abc123"), group("rg-e7lab-abc123-identity"), group("rg-e7lab-abc123-scenario")], "Remove leftovers again", |_| {}).await;
    // The first delete's own minute and a look at the second before its delete; nothing after access was lost.
    let reads = api.reads.load(std::sync::atomic::Ordering::SeqCst);
    // (The failed delete itself looks once more whether its group is gone.)
    assert!(reads > 0 && reads <= api.reads_at_break.load(std::sync::atomic::Ordering::SeqCst) + 1, "no wait after the network was lost: {reads}, {report:?}");
    assert!(report.removed.is_empty() && report.deleting.is_empty(), "{report:?}");
    let reason = |name: &str| report.left.iter().find(|(label, _)| label.ends_with(name)).map(|(_, why)| why.as_str()).unwrap_or_default();
    assert!(reason("rg-e7lab-abc123").starts_with("Azure took the delete, but the network or your sign-in was lost before the app could read whether it is gone."), "{report:?}");
    assert!(reason("rg-e7lab-abc123-scenario").starts_with("Not tried: the network or your sign-in was lost"), "{report:?}");
    assert_eq!(report.left.len(), 3, "{report:?}");
}

#[tokio::test]
async fn a_change_of_a_newer_version_is_named_and_stays_on_the_record() {
    let journal = Journal::in_memory().unwrap();
    journal.record_as_written("abc123", "personas", r#"{"kind":"renamed","label":"Group of the lab"}"#);
    let report = dehydrate(&lab(), &FakeApi::lenient(), &journal, &[], |_| {}).await.unwrap();
    let left = report.residuals.iter().find(|r| r.label.contains("Group of the lab")).expect("named in the report");
    assert!(left.reason.contains("A newer version of the app made this change"), "{}", left.reason);
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1, "a version that knows it can still undo it");
}
