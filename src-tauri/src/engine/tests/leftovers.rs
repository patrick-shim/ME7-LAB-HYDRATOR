//! The leftover search: what it finds of a lab, what it removes, and what still bills.

use super::*;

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

/// Azure Resource Graph still lists what Azure has deleted already: it does
/// not bill. An answer of its without a list says nothing is known.
#[tokio::test]
async fn what_azure_itself_no_longer_has_is_not_still_billing() {
    let journal = Journal::in_memory().unwrap();
    let group = json!({"data": [{"id": "/subscriptions/s/resourceGroups/rg-e7lab-abc123", "name": "rg-e7lab-abc123", "type": "microsoft.resources/subscriptions/resourcegroups", "resourceGroup": "rg-e7lab-abc123", "state": "Succeeded", "lab": "abc123"}]});
    for (status, state, billing) in [(200, "Succeeded", 1), (200, "Deleting", 0), (404, "", 0), (503, "", 1)] {
        let api = FakeApi::lenient();
        api.expect(Method::Post, "Microsoft.ResourceGraph", 200, group.clone())
            .expect(Method::Get, "resourceGroups/rg-e7lab-abc123?", status, json!({"properties": {"provisioningState": state}}));
        assert_eq!(super::sweep::still_billing(&lab(), &api, &journal).await.unwrap().leftovers.len(), billing, "{status} {state}");
    }
    let api = FakeApi::lenient();
    api.expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({}));
    let unknown = super::sweep::still_billing(&lab(), &api, &journal).await.unwrap().unchecked;
    assert!(unknown.iter().any(|u| u.contains("held no list")), "{unknown:?}");
}

/// Front Door kept for next time bills its base fee: the billing check says
/// so while the lab's record holds it, and only notes one that is not the lab's.
#[tokio::test]
async fn front_door_on_the_labs_record_is_still_billing_while_it_stays() {
    use crate::engine::juice_waf;
    let sub = "22222222-2222-2222-2222-222222222222";
    let front_door = |api: &FakeApi, state: &str| {
        api.expect(Method::Get, "resourceGroups/rg-e7lab-juice-waf?", 200, json!({"tags": {"e7lab-home": "juice-waf"}, "properties": {"provisioningState": state}}))
            .expect(Method::Get, "profiles/afd-e7lab-juice-waf?", 200, json!({"sku": {"name": "Standard_AzureFrontDoor"}}));
    };
    let journal = Journal::in_memory().unwrap();
    journal.record("abc123", juice_waf::HOME_STEP, &Change::Created { label: juice_waf::FrontDoor::open_to("abc123", "")[0].label(), delete_url: juice_waf::FrontDoor::open_to("abc123", sub)[0].group_url(), purge_url: None }).unwrap();
    let api = FakeApi::lenient();
    front_door(&api, "Succeeded");
    let left = super::sweep::still_billing(&lab(), &api, &journal).await.unwrap();
    assert!(left.leftovers.iter().any(|l| l.kind == "Azure Front Door" && l.name == juice_waf::FrontDoor::open_to("abc123", "")[0].label() && l.billable && l.delete_url.is_none()), "{:?}", left.leftovers);
    // The lab moved to another subscription since: it is read where it is.
    let api = FakeApi::lenient();
    front_door(&api, "Succeeded");
    let moved = crate::engine::LabContext { subscription_id: "33333333-3333-3333-3333-333333333333".into(), ..lab() };
    assert_eq!(super::sweep::still_billing(&moved, &api, &journal).await.unwrap().leftovers.len(), 1);
    assert_eq!(api.calls_matching(Method::Get, &format!("/subscriptions/{sub}/resourceGroups/rg-e7lab-juice-waf")).len(), 2);
    // Built again there while the first was kept: both bill, and both are read.
    journal.record("abc123", juice_waf::HOME_STEP, &Change::Created { label: juice_waf::FrontDoor::open_to("abc123", "")[0].label(), delete_url: juice_waf::FrontDoor::open_to("abc123", &moved.subscription_id)[0].group_url(), purge_url: None }).unwrap();
    let api = FakeApi::lenient();
    front_door(&api, "Succeeded");
    front_door(&api, "Succeeded");
    assert_eq!(super::sweep::still_billing(&moved, &api, &journal).await.unwrap().leftovers.len(), 2);
    let journal = Journal::in_memory().unwrap();
    journal.record("abc123", juice_waf::HOME_STEP, &Change::Created { label: juice_waf::FrontDoor::open_to("abc123", "")[0].label(), delete_url: juice_waf::FrontDoor::open_to("abc123", sub)[0].group_url(), purge_url: None }).unwrap();
    // Azure is deleting it: costs stop as it goes.
    let api = FakeApi::lenient();
    front_door(&api, "Deleting");
    assert!(super::sweep::still_billing(&lab(), &api, &journal).await.unwrap().leftovers.is_empty());
    // Gone: nothing to say.
    let left = super::sweep::still_billing(&lab(), &FakeApi::lenient(), &journal).await.unwrap();
    assert!(left.leftovers.is_empty() && left.notes.is_empty(), "{left:?}");
    // Not on this lab's record: named, not counted as the lab's bill.
    let api = FakeApi::lenient();
    front_door(&api, "Succeeded");
    let left = super::sweep::still_billing(&lab(), &api, &Journal::in_memory().unwrap()).await.unwrap();
    assert!(left.leftovers.is_empty(), "{:?}", left.leftovers);
    assert!(left.notes.iter().any(|(label, reason)| *label == juice_waf::FrontDoor::open_to("abc123", "")[0].label() && reason.starts_with("Left as is") && reason.contains("rg-e7lab-juice-waf")), "{:?}", left.notes);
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
    // Still there when asked first; Azure accepts (202), still there once, then gone.
    api.expect(Method::Get, "rg-e7lab-abc123", 200, json!({}))
        .expect(Method::Delete, "rg-e7lab-abc123", 202, json!(null))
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

/// Seen from the audit: three lab resource groups removed on a second
/// computer waited up to 15 minutes each, one after another, on one log
/// line. They are now given a minute each, then waited for together, with a
/// line that says what the app is waiting for.
#[tokio::test]
async fn long_azure_deletes_of_leftovers_are_waited_for_together_with_a_progress_line() {
    let api = FakeApi::new();
    let url = |name: &str| format!("https://management.azure.com/subscriptions/s/resourceGroups/{name}?api-version=2021-04-01");
    let deleting = json!({"properties": {"provisioningState": "Deleting"}});
    for name in ["rg-e7lab-abc123?", "rg-e7lab-abc123-identity"] {
        // Listed, deleted (202), then still deleting for the first minute.
        api.expect(Method::Get, name, 200, json!({})).expect(Method::Delete, name, 202, json!(null));
        for _ in 0..6 {
            api.expect(Method::Get, name, 200, deleting.clone());
        }
    }
    // Together at the end: one more look each, then both are gone.
    for answer in [(200, deleting.clone()), (404, json!(null))] {
        for name in ["rg-e7lab-abc123?", "rg-e7lab-abc123-identity"] {
            api.expect(Method::Get, name, answer.0, answer.1.clone());
        }
    }
    let group = |name: &str| super::sweep::Leftover { kind: "Azure resource group (and everything in it)".into(), name: name.into(), delete_url: Some(url(name)), purge_url: None, billable: true, held: false };
    let items = vec![group("rg-e7lab-abc123"), group("rg-e7lab-abc123-identity")];
    let mut lines = vec![];
    let report = super::sweep::remove(&api, "abc123", &items, "Remove leftovers again", |m| lines.push(m)).await;
    assert_eq!(report.removed.len(), 2, "{report:?}");
    assert!(report.left.is_empty() && report.deleting.is_empty(), "{report:?}");
    assert!(lines.iter().any(|l| l.starts_with("Waiting for Azure to finish deleting") && l.contains("rg-e7lab-abc123-identity")), "{lines:?}");
    assert_eq!(api.remaining(), 0);
}

/// A resource group Azure is already deleting has no delete address. It is
/// not something Remove leftovers failed to remove, and not something to
/// delete in the portal.
#[tokio::test]
async fn a_leftover_azure_is_already_deleting_is_a_note_not_a_failure() {
    let api = FakeApi::new();
    let items = vec![super::sweep::Leftover { kind: "Azure resource group (being deleted)".into(), name: "rg-e7lab-abc123".into(), delete_url: None, purge_url: None, billable: false, held: false }];
    assert!(items[0].being_deleted());
    let report = super::sweep::remove(&api, "abc123", &items, "Remove leftovers again", |_| {}).await;
    assert!(report.left.is_empty() && report.removed.is_empty(), "{report:?}");
    assert_eq!(report.deleting.len(), 1, "{report:?}");
    let reason = &report.deleting[0].1;
    assert!(reason.starts_with(super::STILL_DELETING) && reason.ends_with("Choose Remove leftovers again in 15 minutes to confirm it is gone."), "{reason}");
    // As a Dehydrate line it reads "still being deleted", never "failed".
    let line = super::Residual { label: report.deleting[0].0.clone(), reason: reason.clone(), portal_url: None };
    assert_eq!(line.kind(), super::ResidualKind::Pending);
}

#[tokio::test]
async fn an_azure_object_deleted_a_moment_ago_is_not_removed_again() {
    // Seen 2026-12-19: Resource Graph still listed the resource group Dehydrate had just deleted.
    let api = FakeApi::new();
    api.expect(Method::Get, "rg-e7lab-abc123", 404, json!({"error": {"code": "ResourceGroupNotFound"}}));
    let items = vec![super::sweep::Leftover { kind: "Azure resource group".into(), name: "rg-e7lab-abc123".into(), delete_url: Some("https://management.azure.com/subscriptions/s/resourceGroups/rg-e7lab-abc123?api-version=2021-04-01".into()), purge_url: None, billable: true, held: false }];
    let report = super::sweep::remove(&api, "abc123", &items, "Remove leftovers again", |_| {}).await;
    assert!(report.removed.is_empty() && report.left.is_empty(), "{report:?}");
    assert_eq!(api.remaining(), 0, "no delete for what is gone");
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

#[tokio::test]
async fn the_sweep_finds_the_labs_entra_log_setting() {
    let journal = Journal::in_memory().unwrap();
    let api = FakeApi::lenient();
    api.expect(Method::Get, "diagnosticSettings/e7lab-abc123", 200, json!({"name": "e7lab-abc123"}));
    let found = super::sweep::find(&lab(), &api, &journal).await.unwrap().leftovers;
    assert!(found.iter().any(|l| l.kind == "Entra ID diagnostic setting" && l.delete_url.as_deref().is_some_and(|u| u.contains("e7lab-abc123"))), "{found:?}");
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

/// Seen after a full Dehydrate: Defender for Endpoint had given the Active
/// Directory servers (1.0.61) and the scenario's web server (1.0.75) Entra
/// records, and the sweep found nothing.
#[tokio::test]
async fn the_sweep_finds_the_entra_records_of_the_labs_servers() {
    // The name the template gives the web server.
    assert!(include_str!("../../../templates/perception-scenario.json").contains("\"computerName\": \"[format('web-{0}', parameters('labId'))]\""));
    let lab = lab();
    let device = |id: &str, name: &str| json!({"id": id, "displayName": name});
    let answer = json!({"value": [device("d1", "e7dc-abc123"), device("d2", "E7WS-abc123"), device("d3", "web-abc123"), device("d4", "other")]});
    let (ad, web) = ("displayName eq 'e7dc-abc123' or displayName eq 'e7ws-abc123'", "displayName eq 'web-abc123'");
    let (ad_group, web_group) = (crate::engine::identity::group_url(&lab.subscription_id, &lab.lab_id), crate::engine::scenarios::group_url(&lab.subscription_id, &lab.lab_id));
    // While a server's group is recorded, its record is the running server's.
    for (recorded, asked, expected) in [
        (vec![], format!("{ad} or {web}&"), vec!["e7dc-abc123", "E7WS-abc123", "web-abc123"]),
        (vec![("identity-servers", &ad_group)], format!("$filter={web}&"), vec!["web-abc123"]),
        (vec![("scenario-cloud", &web_group)], format!("$filter={ad}&"), vec!["e7dc-abc123", "E7WS-abc123"]),
        (vec![("identity-servers", &ad_group), ("scenario-cloud", &web_group)], format!("{ad} or {web}&"), vec![]),
    ] {
        let journal = Journal::in_memory().unwrap();
        for (step, group) in recorded {
            let entry = journal.record(&lab.lab_id, step, &Change::Created { label: "Resource group".into(), delete_url: group.clone(), purge_url: None }).unwrap();
            // Also when a Dehydrate could not delete it.
            journal.set_output(&lab.lab_id, &crate::engine::sweep::undo_failed_key(entry), "locked").unwrap();
        }
        let api = FakeApi::lenient();
        api.expect(Method::Get, &asked, 200, answer.clone());
        let found = super::sweep::find(&lab, &api, &journal).await.unwrap().leftovers;
        let devices: Vec<&str> = found.iter().filter(|l| l.kind == "Entra device").map(|l| l.name.as_str()).collect();
        assert_eq!(devices, expected, "{asked}");
    }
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
async fn the_kept_juice_shop_homes_certificate_is_not_a_leftover_and_does_not_bill() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let home = "/subscriptions/s/resourceGroups/rg-e7lab-shared/providers/Microsoft.App/managedEnvironments/cae-e7lab-juice-home";
    // Certificates made before 1.0.30 carry the lab's tag; the home keeps them.
    let rows = json!({"data": [
        {"id": format!("{home}/managedCertificates/e7lab-juice-contoso-com"), "name": "e7lab-juice-contoso-com", "type": "microsoft.app/managedenvironments/managedcertificates", "resourceGroup": "rg-e7lab-shared", "state": "Succeeded", "lab": "abc123"},
        {"id": "/subscriptions/s/resourceGroups/rg-other/providers/Microsoft.App/managedEnvironments/cae-other/managedCertificates/e7lab-x", "name": "e7lab-x", "type": "microsoft.app/managedenvironments/managedcertificates", "resourceGroup": "rg-other", "state": "Succeeded", "lab": "abc123"},
        {"id": "/subscriptions/s/resourceGroups/rg-e7lab-shared/providers/Microsoft.Storage/storageAccounts/st1", "name": "st1", "type": "microsoft.storage/storageaccounts", "resourceGroup": "rg-e7lab-shared", "state": "Succeeded", "lab": "abc123"}
    ]});
    api.expect(Method::Post, "Microsoft.ResourceGraph", 200, rows.clone());
    let found = super::sweep::find(&lab(), &api, &journal).await.unwrap().leftovers;
    let names: Vec<&str> = found.iter().map(|l| l.name.as_str()).collect();
    assert!(!names.contains(&"e7lab-juice-contoso-com"), "the home's, kept with it: {names:?}");
    assert!(names.contains(&"e7lab-x"), "a certificate elsewhere tagged for the lab is still listed");
    assert!(names.contains(&"st1"), "anything else tagged for the lab in the home's group is still listed");

    api.expect(Method::Post, "Microsoft.ResourceGraph", 200, rows);
    let left = super::sweep::still_billing(&lab(), &api, &journal).await.unwrap();
    assert!(left.leftovers.iter().all(|l| l.name != "e7lab-juice-contoso-com"), "{:?}", left.leftovers);
}

/// A removal names what it could not remove by one joined label. The window
/// finds the leftover again by that label, to show its kind in the user's
/// language: both sides are checked against testdata/leftover-labels.json.
#[test]
fn a_leftover_s_label_is_the_one_the_window_looks_for() {
    #[derive(serde::Deserialize)]
    struct Row {
        kind: String,
        name: String,
        label: String,
    }
    let rows: Vec<Row> = serde_json::from_str(include_str!("../../testdata/leftover-labels.json")).unwrap();
    assert!(rows.iter().any(|row| row.name.starts_with(&row.kind)) && rows.iter().any(|row| !row.name.starts_with(&row.kind)), "both shapes of a label");
    for row in rows {
        let item = super::sweep::Leftover { kind: row.kind, name: row.name, delete_url: None, purge_url: None, billable: false, held: false };
        assert_eq!(item.label(), row.label);
    }
    // Front Door's own label is the one the fixture's last row is written after.
    assert!(crate::engine::juice_waf::FrontDoor::open_to("abc123", "")[0].label().starts_with(crate::engine::sweep::FRONT_DOOR));
}

/// Azure keeps the network of DVWA and WebGoat in a group of its own, which
/// carries the lab's tag: while their group is on record it is part of the
/// lab, and Find leftovers must not offer to delete it.
#[tokio::test]
async fn azures_own_group_of_the_apps_is_a_leftover_only_without_theirs() {
    let id = "261226-0930";
    let mut lab = lab();
    lab.lab_id = id.into();
    let group = format!("rg-me7lab-{id}-targets-azure");
    let found = |journal: Journal| {
        let (lab, group) = (lab.clone(), group.clone());
        async move {
            let api = FakeApi::lenient();
            api.expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({ "data": [{ "id": format!("/subscriptions/{SUB}/resourceGroups/{group}"), "name": group, "type": "microsoft.resources/subscriptions/resourcegroups", "resourceGroup": group, "state": "Succeeded", "lab": id }] }));
            super::sweep::find(&lab, &api, &journal).await.unwrap().leftovers.iter().any(|l| l.name == group)
        }
    };
    assert!(found(Journal::in_memory().unwrap()).await, "left behind: found");
    let journal = Journal::in_memory().unwrap();
    journal.record(id, "targets-network", &Change::Created { label: "Resource group".into(), delete_url: crate::engine::targets::group_url(&lab.subscription_id, id), purge_url: None }).unwrap();
    assert!(!found(journal).await, "part of a running lab: not named");
}
