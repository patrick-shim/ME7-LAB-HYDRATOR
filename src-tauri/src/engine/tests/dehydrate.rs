//! Dehydrate: undoing what the lab recorded, newest first, tenant-wide changes kept or handed to another lab, and what stays when a delete fails.

use super::*;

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

/// Another lab whose options left the step out built nothing: it does not
/// use this lab's tenant-wide change, which is undone here as chosen.
#[tokio::test]
async fn a_lab_that_left_the_option_out_does_not_keep_this_labs_tenant_wide_change() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.record("abc123", "tap-policy", &Change::Patched {
        label: "Temporary Access Pass policy".into(), url: "https://graph.microsoft.com/v1.0/policies/tap".into(), restore_method: "PATCH".into(),
        prior: json!({"state": "disabled"}), applied: json!({"state": "enabled"}), compare_keys: vec!["state".into()],
    }).unwrap();
    journal.set_step("xyz789", "tap-policy", StepState::Done, "Not chosen in Lab options.").unwrap();
    api.expect(Method::Get, "policies/tap", 200, json!({"state": "enabled"}))
        .expect(Method::Patch, "policies/tap", 204, json!(null));
    let mut ctx = lab();
    ctx.other_labs = vec!["xyz789".into()];
    let report = dehydrate(&ctx, &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(api.calls_matching(Method::Patch, "policies/tap").len(), 1, "undone: nobody else uses it");
    assert!(!report.residuals.iter().any(|r| r.reason.contains("still used by lab")), "{:?}", report.residuals);
    assert!(journal.open_entries("xyz789").unwrap().is_empty(), "nothing is handed to a lab that never built it");
    // What an earlier run of that lab built and still has counts as its own use.
    let journal = Journal::in_memory().unwrap();
    journal.set_step("xyz789", "juice-waf", StepState::Done, "Not chosen in Lab options. Front Door from an earlier run is still in the lab: Dehydrate removes it, or choose the option again to use it.").unwrap();
    assert!(super::plan::has_built(&journal, "xyz789", "juice-waf").unwrap());
    journal.set_step("xyz789", "juice-waf", StepState::Done, "Not chosen in Lab options.").unwrap();
    assert!(!super::plan::has_built(&journal, "xyz789", "juice-waf").unwrap());
    journal.set_step("xyz789", "juice-waf", StepState::Pending, "").unwrap();
    assert!(!super::plan::has_built(&journal, "xyz789", "juice-waf").unwrap());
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
        .expect(Method::Get, "agenticSecurity/playbookDefinitions", 403, json!(null));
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
    // Azure only still deleting them: said so, with when to look again.
    journal.set_output("abc123", super::STILL_DELETING_KEY, "2").unwrap();
    assert!(crate::refuse_if_not_clean(&journal, "abc123").unwrap_err().starts_with("Azure is still deleting 2 item(s)"));
    journal.set_output("abc123", super::NOT_REMOVED_KEY, "3").unwrap();
    assert!(crate::refuse_if_not_clean(&journal, "abc123").unwrap_err().contains("not clean: 1 item(s)"));
    // A place that could not be searched is no item that failed to delete.
    journal.set_output("abc123", super::NOT_SEARCHED_KEY, "1").unwrap();
    journal.set_output("abc123", super::STILL_DELETING_KEY, "0").unwrap();
    let both = crate::refuse_if_not_clean(&journal, "abc123").unwrap_err();
    assert!(both.contains("not clean: 2 item(s) could not be removed, and 1 place(s) could not be searched"), "{both}");
    journal.set_output("abc123", super::NOT_REMOVED_KEY, "1").unwrap();
    let only = crate::refuse_if_not_clean(&journal, "abc123").unwrap_err();
    assert!(only.starts_with("The last Dehydrate could not search 1 place(s)") && !only.contains("could not be removed"), "{only}");
    journal.set_output("abc123", super::NOT_REMOVED_KEY, "0").unwrap();
    journal.set_output("abc123", super::NOT_SEARCHED_KEY, "0").unwrap();
    assert!(crate::refuse_if_not_clean(&journal, "abc123").is_ok());
}

/// The app closed while a Dehydrate ran: with only your roles left on the
/// record, nothing else says that the lab may still have objects.
#[test]
fn a_dehydrate_that_was_cut_off_does_not_count_as_clean() {
    let journal = Journal::in_memory().unwrap();
    let teardown = super::Teardown::start(&journal, "abc123").unwrap();
    let why = super::setup_removal_blocker(&journal, "abc123").unwrap().unwrap();
    assert!(why.starts_with("The last Dehydrate did not finish"), "{why}");
    super::record_not_removed(&journal, "abc123", &teardown.report).unwrap();
    assert_eq!(super::setup_removal_blocker(&journal, "abc123").unwrap(), None);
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

/// A proxy's 404 page for the delete is no proof the group is gone: it
/// stays on the record as not removed, instead of "removed" while it bills.
#[tokio::test]
async fn a_404_page_from_the_network_does_not_count_as_deleted() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    lab_group_rg_entry(&journal);
    let page = json!({"error": {"code": crate::api::NOT_FROM_MICROSOFT, "message": "The answer came from this network, not from Microsoft (a web page without Microsoft's request id)."}});
    api.expect(Method::Delete, "rg-e7lab-abc123", 404, page.clone()).expect(Method::Get, "rg-e7lab-abc123", 404, page);
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert!(report.removed.is_empty(), "{report:?}");
    let line = report.residuals.iter().find(|r| r.label.contains("rg-e7lab-abc123")).expect("a line for the group");
    assert!(line.reason.contains("from this network"), "{line:?}");
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1, "still on the record for the next Dehydrate");
}

/// A delete Azure accepted and then gave up on puts the group back as it
/// was: it still bills. That is said as a failure with what to do, not as
/// "still being deleted, costs stop as it goes" for 25 minutes and for ever.
#[tokio::test]
async fn a_delete_azure_stopped_is_a_failure_not_still_deleting() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    lab_group_rg_entry(&journal);
    api.expect(Method::Delete, "rg-e7lab-abc123", 202, json!(null));
    for _ in 0..(6 + 4) {
        api.expect(Method::Get, "rg-e7lab-abc123", 200, json!({"properties": {"provisioningState": "Deleting"}}));
    }
    for _ in 0..3 {
        api.expect(Method::Get, "rg-e7lab-abc123", 200, json!({"properties": {"provisioningState": "Succeeded"}}));
    }
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(api.remaining(), 0, "no waiting on after Azure stopped");
    let line = report.residuals.iter().find(|r| r.label.contains("rg-e7lab-abc123")).expect("a line for the group");
    assert_eq!(line.kind(), super::ResidualKind::Failed, "{line:?}");
    assert!(line.reason.starts_with("Azure stopped deleting it") && line.reason.contains("still costs") && line.reason.ends_with("then choose Dehydrate lab again."), "{line:?}");
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1, "still on the record for the next Dehydrate");
}

/// Azure only still deleting the group: your roles wait with it, as a note.
/// The run reads "almost clean" with one item, not "1 item could not be
/// removed", and the next Dehydrate removes the roles.
#[tokio::test]
async fn your_admin_roles_waiting_for_azure_are_not_a_failure() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.record("abc123", "operator-roles", &Change::RoleAssigned { label: "Security Administrator for you (operator)".into(), principal_id: "me1".into(), role_definition_id: "r1".into() }).unwrap();
    lab_group_rg_entry(&journal);
    api.expect(Method::Delete, "rg-e7lab-abc123", 202, json!(null));
    for _ in 0..(6 + 150) {
        api.expect(Method::Get, "rg-e7lab-abc123", 200, json!({"properties": {"provisioningState": "Deleting"}}));
    }
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert!(api.calls_matching(Method::Post, "roleAssignmentScheduleRequests").is_empty(), "the roles stay while a retry may need them");
    let held = report.residuals.iter().find(|r| r.label == "Your admin roles and subscription Owner").expect("a line for the roles");
    assert_eq!(held.kind(), super::ResidualKind::Note, "{held:?}");
    assert!(held.reason.contains("Azure is still deleting the 1 item(s) above") && held.reason.contains("Dehydrate lab again in 15 minutes"), "{held:?}");
    assert_eq!(super::not_removed(&report), 1, "only the group Azure is deleting");
    super::record_not_removed(&journal, "abc123", &report).unwrap();
    let why = super::not_clean(&journal, "abc123").unwrap().unwrap();
    assert!(why.starts_with("Azure is still deleting 1 item(s)"), "{why}");
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 2, "the next Dehydrate removes the roles");
}

/// A group Azure is still deleting and a place that could not be searched,
/// together: still nothing failed, so the roles line is a note that names
/// both, and Remove tenant setup does not speak of an item that could not
/// be removed. With an item that did fail, the count names that item alone.
#[tokio::test]
async fn roles_waiting_for_a_delete_and_an_unsearched_place_name_no_failed_item() {
    let journal = Journal::in_memory().unwrap();
    journal.record("abc123", "operator-roles", &Change::RoleAssigned { label: "Security Administrator for you (operator)".into(), principal_id: "me1".into(), role_definition_id: "r1".into() }).unwrap();
    let deleting = Residual { label: "Resource group rg-e7lab-abc123".into(), reason: format!("{} Azure is still at it.", super::STILL_DELETING), portal_url: None };
    let unsearched = Residual { label: format!("{}Entra groups", super::UNCHECKED), reason: "Not searched (timed out).".into(), portal_url: None };
    let failed = Residual { label: "Key vault kv-e7lab".into(), reason: "Azure refused the delete.".into(), portal_url: None };
    assert_eq!((deleting.kind(), unsearched.kind(), failed.kind()), (super::ResidualKind::Pending, super::ResidualKind::Unknown, super::ResidualKind::Failed));

    let api = FakeApi::new();
    let mut teardown = super::Teardown::start(&journal, "abc123").unwrap();
    teardown.report.residuals.extend([deleting.clone(), unsearched.clone()]);
    teardown.undo(&lab(), &api, &journal, &[], &mut |_| {}, super::Pass::Operator).await.unwrap();
    let held = teardown.report.residuals.iter().find(|r| r.label == "Your admin roles and subscription Owner").expect("a line for the roles");
    assert_eq!(held.kind(), super::ResidualKind::Note, "{held:?}");
    assert!(held.reason.contains("still deleting 1 item(s) above and 1 place(s) could not be searched") && held.reason.contains("in 15 minutes") && !held.reason.contains("fix those items"), "{held:?}");
    super::record_not_removed(&journal, "abc123", &teardown.report).unwrap();
    let count = |key: &str| journal.output("abc123", key).unwrap().unwrap();
    assert_eq!((count(super::NOT_REMOVED_KEY), count(super::STILL_DELETING_KEY), count(super::NOT_SEARCHED_KEY)), ("2".to_owned(), "1".to_owned(), "1".to_owned()));
    let why = super::not_clean(&journal, "abc123").unwrap().unwrap();
    assert!(!why.contains("could not be removed"), "nothing failed: {why}");

    // One item did fail: the roles are kept as a failure, and the count is of what failed.
    let mut teardown = super::Teardown::start(&journal, "abc123").unwrap();
    teardown.report.residuals.extend([deleting, unsearched, failed]);
    teardown.undo(&lab(), &api, &journal, &[], &mut |_| {}, super::Pass::Operator).await.unwrap();
    let held = teardown.report.residuals.iter().find(|r| r.label == "Your admin roles and subscription Owner").expect("a line for the roles");
    assert_eq!(held.kind(), super::ResidualKind::Failed, "{held:?}");
    assert!(held.reason.starts_with("Kept for now: removing the 1 item(s) above may still need them, and 1 place(s) could not be searched."), "{held:?}");
    assert!(api.calls.lock().unwrap().is_empty(), "the roles are not touched");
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

#[test]
fn what_a_cleanup_left_has_the_kind_its_words_say() {
    #[derive(serde::Deserialize)]
    struct Row {
        label: String,
        reason: String,
        #[serde(rename = "portalUrl")]
        portal_url: Option<String>,
        kind: crate::engine::ResidualKind,
    }
    let rows: Vec<Row> = serde_json::from_str(include_str!("../../testdata/residual-kinds.json")).unwrap();
    for row in rows {
        let residual = crate::engine::Residual { label: row.label.clone(), reason: row.reason.clone(), portal_url: row.portal_url };
        assert_eq!(residual.kind(), row.kind, "{}: {}", row.label, row.reason);
        // The window reads the kind with the item.
        assert_eq!(serde_json::to_value(&residual).unwrap()["kind"], serde_json::to_value(row.kind).unwrap());
    }
}

#[tokio::test]
async fn once_the_agent_is_deleted_every_teams_copy_and_blueprint_of_the_lab_is_deleted() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = lab();
    journal.set_output("abc123", "agentIdentityId", "agent-sp").unwrap();
    journal.set_output("abc123", super::foundry::PUBLISHED_KEY, "Tenant|agent-sp|T_1|1.20261219.60803").unwrap();
    api.expect(Method::Get, "accounts/aif-e7lab-abc123?", 404, json!(null))
        .expect(Method::Get, "/v1.0/servicePrincipals/agent-sp/microsoft.graph.agentIdentity?$select=id,agentIdentityBlueprintId", 200, json!({"id": "agent-sp", "agentIdentityBlueprintId": "b1"}))
        .expect(Method::Get, "/v1.0/appCatalogs/teamsApps?", 200, json!({"value": [
            {"id": "a1", "externalId": "f6f74c83", "displayName": "E7 Lab helpdesk abc123", "appDefinitions": [{"id": "d1", "version": "1.20261219.60803", "publishingState": "published", "bot": {"id": "agent-sp"}}]},
            // Only sent for approval: Microsoft takes it back by its version.
            {"id": "a2", "externalId": "002ce765", "displayName": "E7 Lab helpdesk abc123", "appDefinitions": [{"id": "d2", "version": "1.20261218.234755", "publishingState": "submitted", "bot": null}]},
            {"id": "a3", "displayName": "Someone's helpdesk", "appDefinitions": []}
        ]}))
        .expect(Method::Get, "/v1.0/applications/microsoft.graph.agentIdentityBlueprint?", 200, json!({"value": [
            {"id": "b1", "appId": "b1", "displayName": "aif-e7lab-abc123-lab-abc123-e7lab-abc123-helpdesk-f6f74-AgentIdentityBlueprint"},
            {"id": "b0", "appId": "b0", "displayName": "aif-e7lab-abc123-lab-abc123-AgentIdentityBlueprint"},
            {"id": "b2", "appId": "b2", "displayName": "aif-e7lab-zzz999-lab-zzz999-AgentIdentityBlueprint"}
        ]}))
        .expect(Method::Delete, "/v1.0/applications/b1/microsoft.graph.agentIdentityBlueprint", 204, json!(null))
        .expect(Method::Delete, "/v1.0/applications/b0/microsoft.graph.agentIdentityBlueprint", 403, json!({"error": {"code": "Authorization_RequestDenied", "message": "Insufficient privileges to complete the operation."}}))
        .expect(Method::Delete, "/v1.0/appCatalogs/teamsApps/a1", 204, json!(null))
        .expect(Method::Delete, "/v1.0/appCatalogs/teamsApps/a2/appDefinitions/d2", 204, json!(null))
        // Its blueprint is deleted: the identity goes with it.
        .expect(Method::Get, "/v1.0/servicePrincipals/agent-sp?$select=id", 404, json!(null));
    let mut report = DehydrateReport { removed: vec!["Foundry resource aif-e7lab-abc123".into()], residuals: vec![] };
    super::teardown::check_agent_identity_gone(&lab, &api, &journal, &mut report, "Choose Dehydrate lab again.").await.unwrap();
    assert_eq!(api.remaining(), 0);
    for removed in [
        "Entra agent blueprint aif-e7lab-abc123-lab-abc123-e7lab-abc123-helpdesk-f6f74-AgentIdentityBlueprint",
        "Teams app 'E7 Lab helpdesk abc123' (app version 1.20261219.60803)",
        "Teams app 'E7 Lab helpdesk abc123' (app version 1.20261218.234755)",
    ] {
        assert!(report.removed.iter().any(|r| r == removed), "{removed}: {:?}", report.removed);
    }
    assert!(!report.removed.iter().chain(report.residuals.iter().map(|r| &r.label)).any(|r| r.contains("zzz999") || r.contains("Someone")), "only the lab's");
    // Refused: named with the role it needs and where to delete it by hand.
    let [left] = report.residuals.as_slice() else { panic!("{:?}", report.residuals) };
    assert_eq!(left.label, "Entra agent blueprint aif-e7lab-abc123-lab-abc123-AgentIdentityBlueprint");
    assert_eq!(left.reason, "Microsoft refused to delete it: that needs a Global Administrator, Agent ID Administrator or Cloud Application Administrator role on your account. So delete it in the Entra admin center: Entra ID > Agents > Agent blueprints.");
    assert_eq!(left.portal_url.as_deref(), Some(super::published::BLUEPRINTS_URL));
    // A pointer to a portal: it neither makes the result Not clean nor keeps the lab's record.
    assert_eq!(left.kind(), ResidualKind::Portal);
    assert_eq!(not_removed(&report), 0);

    // An identity still listed after its blueprint is deleted: Entra is still at it.
    api.expect(Method::Get, "accounts/aif-e7lab-abc123?", 404, json!(null))
        .expect(Method::Get, "/v1.0/servicePrincipals/agent-sp/microsoft.graph.agentIdentity?$select=id,agentIdentityBlueprintId", 200, json!({"id": "agent-sp", "agentIdentityBlueprintId": "b1"}))
        .expect(Method::Get, "/v1.0/appCatalogs/teamsApps?", 200, json!({"value": []}))
        .expect(Method::Get, "/v1.0/applications/microsoft.graph.agentIdentityBlueprint?", 200, json!({"value": [
            {"id": "b1", "appId": "b1", "displayName": "aif-e7lab-abc123-lab-abc123-e7lab-abc123-helpdesk-f6f74-AgentIdentityBlueprint"}
        ]}))
        .expect(Method::Delete, "/v1.0/applications/b1/", 204, json!(null))
        .expect(Method::Get, "/v1.0/servicePrincipals/agent-sp?$select=id", 200, json!({"id": "agent-sp"}));
    let mut report = DehydrateReport { removed: vec!["Resource group rg-e7lab-abc123".into()], residuals: vec![] };
    super::teardown::check_agent_identity_gone(&lab, &api, &journal, &mut report, "Choose Dehydrate lab again.").await.unwrap();
    assert_eq!(api.remaining(), 0);
    let [identity] = report.residuals.as_slice() else { panic!("{:?}", report.residuals) };
    assert!(identity.label.starts_with("Entra agent identity of e7lab-abc123-helpdesk") && identity.reason.contains("which Dehydrate deleted"), "{identity:?}");

    // A run that was cut off after the agent's group was deleted: the next
    // one looks again, though it deletes no group itself. A list it could not
    // read is a place not searched: the result is not Clean, and it looks once more.
    let nothing_left = |api: &FakeApi, blueprints: u16| {
        api.expect(Method::Get, "accounts/aif-e7lab-abc123?", 404, json!(null))
            .expect(Method::Get, "/v1.0/servicePrincipals/agent-sp/microsoft.graph.agentIdentity?$select=id,agentIdentityBlueprintId", 404, json!(null))
            .expect(Method::Get, "/v1.0/appCatalogs/teamsApps?", 200, json!({"value": []}))
            .expect(Method::Get, "/v1.0/applications/microsoft.graph.agentIdentityBlueprint?", blueprints, json!({"value": []}));
    };
    for (status, unsearched) in [(503, 1), (200, 0)] {
        nothing_left(&api, status);
        let mut report = DehydrateReport { removed: vec![], residuals: vec![] };
        super::teardown::check_agent_identity_gone(&lab, &api, &journal, &mut report, "Choose Dehydrate lab again.").await.unwrap();
        assert_eq!((super::not_searched(&report), report.residuals.len()), (unsearched, unsearched), "{:?}", report.residuals);
        assert_eq!(journal.output("abc123", "agentIdentityId").unwrap().is_some(), status == 503, "known until it is done");
    }
    // A list Microsoft refuses is refused again: it is for a portal, not for another try.
    journal.set_output("abc123", "agentIdentityId", "agent-sp").unwrap();
    nothing_left(&api, 400);
    let mut report = DehydrateReport { removed: vec![], residuals: vec![] };
    super::teardown::check_agent_identity_gone(&lab, &api, &journal, &mut report, "Choose Dehydrate lab again.").await.unwrap();
    assert_eq!((super::not_searched(&report), super::not_removed(&report), report.residuals.len()), (0, 0, 1), "{:?}", report.residuals);
    assert!(report.residuals[0].portal_url.is_some(), "{:?}", report.residuals);
    journal.delete_output("abc123", "agentIdentityId").unwrap();
    // Done: nothing to look for any more.
    let mut report = DehydrateReport { removed: vec!["Resource group rg-e7lab-abc123".into()], residuals: vec![] };
    super::teardown::check_agent_identity_gone(&lab, &api, &journal, &mut report, "Choose Dehydrate lab again.").await.unwrap();
    assert!(report.residuals.is_empty() && report.removed.len() == 1);

    // The agent's Foundry resource is still there: what it answers in stays.
    journal.set_output("abc123", "agentIdentityId", "agent-sp").unwrap();
    api.expect(Method::Get, "accounts/aif-e7lab-abc123?", 200, json!({"name": "aif-e7lab-abc123"}));
    super::teardown::check_agent_identity_gone(&lab, &api, &journal, &mut report, "Choose Dehydrate lab again.").await.unwrap();
    assert!(report.residuals.is_empty() && api.remaining() == 0);

    // A lab built on another computer: this one has no record of its agent,
    // and its group went as found by the lab's marker. It still looks for
    // the Teams copies and blueprints by the lab's name, and removes them.
    let elsewhere = Journal::in_memory().unwrap();
    api.expect(Method::Get, "accounts/aif-e7lab-abc123?", 404, json!(null)).expect(Method::Get, "/v1.0/appCatalogs/teamsApps?", 200, json!({"value": [
        {"id": "a1", "externalId": "f6f74c83", "displayName": "E7 Lab helpdesk abc123", "appDefinitions": [{"id": "d1", "version": "1.20261219.60803", "publishingState": "published", "bot": {"id": "agent-sp"}}]}
    ]}))
        .expect(Method::Get, "/v1.0/applications/microsoft.graph.agentIdentityBlueprint?", 200, json!({"value": [
            {"id": "b1", "appId": "b1", "displayName": "aif-e7lab-abc123-lab-abc123-e7lab-abc123-helpdesk-f6f74-AgentIdentityBlueprint"}
        ]}))
        .expect(Method::Delete, "/v1.0/applications/b1/", 204, json!(null))
        .expect(Method::Delete, "/v1.0/appCatalogs/teamsApps/a1", 204, json!(null));
    let mut report = DehydrateReport { removed: vec!["Azure resource group (and everything in it) rg-e7lab-abc123".into()], residuals: vec![] };
    super::teardown::check_agent_identity_gone(&lab, &api, &elsewhere, &mut report, "Choose Dehydrate lab again.").await.unwrap();
    assert_eq!(api.remaining(), 0);
    assert!(report.removed.iter().any(|r| r.starts_with("Teams app 'E7 Lab helpdesk abc123'")) && report.removed.iter().any(|r| r.starts_with("Entra agent blueprint")), "{:?}", report.removed);
    assert!(report.residuals.is_empty(), "{:?}", report.residuals);
    // On this computer's record with no agent ever made: still nothing to look for.
    let mut report = DehydrateReport { removed: vec!["Resource group rg-e7lab-abc123".into()], residuals: vec![] };
    super::teardown::check_agent_identity_gone(&lab, &api, &elsewhere, &mut report, "Choose Dehydrate lab again.").await.unwrap();
    assert!(report.residuals.is_empty() && report.removed.len() == 1);
}
