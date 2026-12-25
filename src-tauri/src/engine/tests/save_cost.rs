//! Save cost: removing only what bills, and what it keeps, prices and gives back.

use super::*;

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
    let gateway = format!("{rg}/providers/Microsoft.ApiManagement/aigateways/{}?api-version=2026-11-01", mcp::gateway_name("abc123", "tenant-1"));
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
    api.expect(Method::Get, "groups/g1?$select=id", 200, json!({"id": "g1"}))
        .expect(Method::Get, "groups/g1/extensions/", 200, json!({ "made": format!("{key} p:Containers:Free:{SUB} p:KeyVaults:Free:{SUB} l:megan:e7-sku") }))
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
        .expect(Method::Get, "groups/g1?$select=id", 200, json!({"id": "g1"}))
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
    journal.set_step("abc123", scenarios::PLANS_STEP, StepState::Done, "").unwrap();
    let mut ctx = lab();
    ctx.options.perception_scenarios = true;
    ctx.other_labs = vec![crate::engine::OtherLab { lab_id: "xyz789".into(), subscription_id: SUB.into() }];
    let api = FakeApi::lenient();
    let report = crate::engine::remove_billable(&ctx, &api, &journal, &[], |_| {}).await.unwrap();
    assert!(report.removed.is_empty());
    assert!(report.residuals.iter().any(|r| r.reason.starts_with("Kept: lab xyz789 still uses it")), "{:?}", report.residuals);
    assert!(api.calls_matching(Method::Put, "pricings/").is_empty());
    let step = journal.steps("abc123").unwrap().into_iter().find(|r| r.step_id == scenarios::PLANS_STEP);
    assert_eq!(step.unwrap().message, "Not removed: lab xyz789 still uses it. Continue hydrating looks at it again for this lab.");
    // The plan now belongs to the lab that still uses it, so its own Save
    // cost turns it off later.
    assert!(journal.open_entries("abc123").unwrap().is_empty());
    assert_eq!(journal.open_entries("xyz789").unwrap().len(), 1);

    let journal = Journal::in_memory().unwrap();
    journal.record("abc123", scenarios::PLANS_STEP, &scenarios::plan_change(SUB, "CloudPosture", "Free").unwrap()).unwrap();
    journal.set_step("xyz789", scenarios::PLANS_STEP, StepState::Done, "").unwrap();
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
        .expect(Method::Post, "users/megan/assignLicense", 200, json!({}))
        .expect(Method::Get, "groups/g1?$select=id", 200, json!({"id": "g1"}))
        .expect(Method::Get, "groups/g1/extensions/", 200, json!({"made": "l:megan:sku-a o:role-ai:me1"}))
        .expect(Method::Patch, "extensions/com.e7labhydrator.grants", 204, json!({}));
    journal.set_output("abc123", "groupId", "g1").unwrap();
    let report = remove_billable(&ctx, &api, &journal, &["u1".to_string()], |_| {}).await.unwrap();
    // Off the lab's list too: a later cleanup must not give it a second time.
    assert_eq!(api.calls_matching(Method::Patch, "com.e7labhydrator.grants")[0].as_ref().unwrap()["made"], "o:role-ai:me1");
    let posted = api.calls_matching(Method::Post, "users/u1/assignLicense");
    assert_eq!(posted[0].as_ref().unwrap()["removeLicenses"], json!(["sku-a"]));
    assert!(report.removed.iter().any(|r| r.contains("Megan Bowen")), "{report:?}");
    assert!(journal.open_entries("abc123").unwrap().is_empty(), "the loan is closed");
    assert_eq!(journal.output("abc123", &super::licenses::assigned_key("u1")).unwrap(), None);
    assert_eq!(journal.step_state("abc123", "licenses").unwrap(), StepState::Pending);
}

/// A tenant that licenses every user through a group: the persona holds the
/// license, but the lab did not give it and Microsoft refuses to take it
/// from the user. Save cost says so and does not try, nothing fails, and
/// the licenses borrowed from sample users still go back.
#[tokio::test]
async fn save_cost_leaves_a_license_a_group_gives_and_says_so() {
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", "licenses", StepState::Done, "Every persona already holds the license.").unwrap();
    let lender = super::licenses::Lender { id: "megan".into(), display_name: "Megan Bowen".into(), upn: "MeganB@contoso.onmicrosoft.com".into(), enabled: true, disabled_plans: vec![] };
    journal.record("abc123", "licenses", &super::licenses::borrow_change(&lender, "sku-a", "E5")).unwrap();
    let mut ctx = lab();
    ctx.options.license_sku_id = "sku-a".into();
    let api = FakeApi::lenient();
    api.expect(Method::Get, "users/u1?$select=userPrincipalName,assignedLicenses,licenseAssignmentStates", 200, json!({"userPrincipalName": "lab-user1@contoso.onmicrosoft.com", "assignedLicenses": [{"skuId": "sku-a"}], "licenseAssignmentStates": [{"skuId": "SKU-A", "assignedByGroup": "group-1", "state": "Active"}]}))
        .expect(Method::Get, "users/megan?", 200, json!({"id": "megan", "assignedLicenses": []}))
        .expect(Method::Post, "users/megan/assignLicense", 200, json!({}));
    let report = remove_billable(&ctx, &api, &journal, &["u1".to_string()], |_| {}).await.unwrap();
    assert!(api.calls_matching(Method::Post, "users/u1/assignLicense").is_empty(), "a license a group gives is never taken from the user");
    let line = report.residuals.iter().find(|r| r.label == "License of lab-user1@contoso.onmicrosoft.com").expect("the persona's license is named");
    assert_eq!((line.reason.as_str(), line.kind()), (super::licenses::FROM_GROUP, crate::engine::ResidualKind::Note), "{line:?}");
    assert_eq!(crate::engine::readable_message(super::licenses::FROM_GROUP), super::licenses::FROM_GROUP);
    assert!(!report.residuals.iter().any(|r| matches!(r.kind(), crate::engine::ResidualKind::Failed | crate::engine::ResidualKind::Bad)), "{report:?}");
    // Nothing failed, so the borrowed license goes back.
    assert!(report.removed.iter().any(|r| r.contains("Megan Bowen")), "{report:?}");
    // Nothing was returned, so the step keeps its state.
    assert_eq!(journal.step_state("abc123", "licenses").unwrap(), StepState::Done);

    // Given to the user as well as by a group: the user's own assignment is the lab's to take back.
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", &super::licenses::assigned_key("u1"), "sku-a").unwrap();
    let api = FakeApi::lenient();
    api.expect(Method::Get, "users/u1?$select=", 200, json!({"userPrincipalName": "lab-user1@contoso.onmicrosoft.com", "assignedLicenses": [{"skuId": "sku-a"}], "licenseAssignmentStates": [{"skuId": "sku-a", "assignedByGroup": "group-1"}, {"skuId": "sku-a", "assignedByGroup": null}]}))
        .expect(Method::Post, "users/u1/assignLicense", 200, json!({}));
    let report = remove_billable(&ctx, &api, &journal, &["u1".to_string()], |_| {}).await.unwrap();
    assert_eq!(api.calls_matching(Method::Post, "users/u1/assignLicense")[0].as_ref().unwrap()["removeLicenses"], json!(["sku-a"]));
    assert!(report.removed.iter().any(|r| r == "License of lab-user1@contoso.onmicrosoft.com") && !report.residuals.iter().any(|r| r.reason == super::licenses::FROM_GROUP), "{report:?}");
}

/// A step's price stands beside the resource it made, not beside a role it
/// gave afterwards, which would read as what costs the money.
#[test]
fn a_price_stands_beside_the_resource_not_a_role() {
    let journal = Journal::in_memory().unwrap();
    let home = crate::engine::juice_waf::HOME_STEP;
    let made = |label: &str, at: &str| Change::Created { label: label.into(), delete_url: format!("https://management.azure.com/subscriptions/{SUB}/{at}"), purge_url: None };
    journal.record("abc123", home, &made("Front Door", "resourceGroups/rg-door?api-version=1")).unwrap();
    journal.record("abc123", home, &made("Network Contributor", "x/providers/Microsoft.Authorization/roleAssignments/1?api-version=1")).unwrap();
    let preview = billable_preview(&journal, "abc123", &steps::catalog(), 0).unwrap();
    let priced: Vec<&str> = preview.items.iter().filter(|item| item.monthly_usd > 0).map(|item| item.label.as_str()).collect();
    assert_eq!(priced, ["Front Door"]);
}
