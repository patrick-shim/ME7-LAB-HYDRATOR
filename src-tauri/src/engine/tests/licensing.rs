//! Licenses for the personas: who has one, who may lend one, and taking them back.

use super::*;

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
        // A tenant without Entra ID P2 has no eligible roles.
        .expect(Method::Get, "roleEligibilitySchedules", 400, json!({ "error": { "code": "AadPremiumLicenseRequired", "message": "The tenant needs to have Microsoft Entra ID P2 or Microsoft Entra ID Governance license." } }))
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

    // Nor without the list of those who can turn one on, or of the agents.
    for (unread, said) in [("roleEligibilitySchedules", "who can turn on an admin role"), ("microsoft.graph.agentUser", "the tenant's agents")] {
        let api = FakeApi::lenient();
        api.expect(Method::Get, unread, 503, json!({ "error": { "message": "busy" } }));
        expect_lender_reads(&api);
        let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "licenses" };
        let err = super::licenses::lenders(&ctx, "e7-sku").await.unwrap_err();
        assert!(err.contains(said), "{err}");
    }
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
    assert!(reason.starts_with("Only 1 Microsoft 365 E7 (Microsoft_365_E7) license(s) are free and 2 lab user(s) need one.") && reason.contains("The app can borrow") && reason.contains("Borrow button"), "{reason}");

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
    assert!(err.ends_with("Choose Dehydrate lab again once the items above are removed."), "{err}");
    // Save cost, which gives licenses back too, names itself.
    assert!(super::cleanup_reason(&err, "Save cost again").ends_with("Choose Save cost again once the items above are removed."), "{err}");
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
    api.expect(Method::Get, "groups/g1?$select=id", 200, json!({"id": "g1"}))
        .expect(Method::Get, "groups/g1/extensions/", 200, json!({ "made": "l:megan:e7-sku l:adele:e7-sku" }))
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

/// Only a license every assignment of which comes from a group is left
/// alone. Without the assignment states nothing is known, and the license
/// counts as the user's own.
#[test]
fn a_license_counts_as_from_a_group_only_when_no_assignment_is_the_users_own() {
    use super::licenses::only_from_group;
    let user = |states: Value| json!({ "assignedLicenses": [{ "skuId": "sku-a" }], "licenseAssignmentStates": states });
    assert!(only_from_group(&user(json!([{ "skuId": "SKU-A", "assignedByGroup": "g1" }])), "sku-a"));
    assert!(only_from_group(&user(json!([{ "skuId": "sku-a", "assignedByGroup": "g1" }, { "skuId": "sku-a", "assignedByGroup": "g2" }])), "sku-a"));
    assert!(!only_from_group(&user(json!([{ "skuId": "sku-a", "assignedByGroup": "g1" }, { "skuId": "sku-a", "assignedByGroup": null }])), "sku-a"));
    assert!(!only_from_group(&user(json!([{ "skuId": "sku-a" }])), "sku-a"), "no group named: the user's own");
    assert!(!only_from_group(&user(json!([{ "skuId": "sku-b", "assignedByGroup": "g1" }])), "sku-a"), "another license's state says nothing");
    assert!(!only_from_group(&user(json!([])), "sku-a"));
    assert!(!only_from_group(&json!({ "assignedLicenses": [{ "skuId": "sku-a" }] }), "sku-a"), "states not read");
}
