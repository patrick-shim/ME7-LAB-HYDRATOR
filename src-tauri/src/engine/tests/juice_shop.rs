//! OWASP Juice Shop, its home outside the lab and its host name.

use super::*;

fn juice_lab() -> LabContext {
    let mut lab = lab();
    lab.options.juice_shop = true;
    lab
}

const HOME_ENV_URL: &str = "resourceGroups/rg-e7lab-shared/providers/Microsoft.App/managedEnvironments/cae-e7lab-juice-home";

const HOME_APP_URL: &str = "resourceGroups/rg-e7lab-shared/providers/Microsoft.App/containerApps/e7lab-juice-shop";

/// The shared Juice Shop app of a lab that is still there is not taken
/// over: that lab would lose its address, host name and certificate.
#[tokio::test]
async fn juice_shop_is_not_taken_from_a_lab_that_still_uses_it() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let lab = juice_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "juice-shop" };
    let theirs = json!({"tags": {"e7lab": "xyz789"}, "properties": {"provisioningState": "Succeeded", "template": {"containers": [{"image": super::juice::first_image()}]}, "configuration": {"ingress": {"fqdn": "e7lab-juice-shop.example.azurecontainerapps.io"}}}});
    let env = json!({"id": "/env", "location": "eastus2", "properties": {"provisioningState": "Succeeded"}});
    api.expect(Method::Get, HOME_ENV_URL, 200, env.clone())
        .expect(Method::Get, HOME_APP_URL, 200, theirs.clone())
        .expect(Method::Get, "resourcegroups/rg-e7lab-xyz789?", 200, json!({"properties": {"provisioningState": "Succeeded"}}));
    match super::juice::JuiceShop.inspect(&ctx).await.unwrap() {
        Inspection::Blocked { reason } => assert!(reason.contains("still used by lab xyz789") && reason.contains("Dehydrate lab xyz789 first"), "{reason}"),
        other => panic!("{other:?}"),
    }
    // The same when its version is an earlier one: not this lab's to update.
    let mut earlier = theirs.clone();
    earlier["properties"]["template"]["containers"][0]["image"] = json!("bkimminich/juice-shop:v1.0.0");
    api.expect(Method::Get, HOME_ENV_URL, 200, env.clone())
        .expect(Method::Get, HOME_APP_URL, 200, earlier)
        .expect(Method::Get, "resourcegroups/rg-e7lab-xyz789?", 200, json!({"properties": {"provisioningState": "Succeeded"}}));
    assert!(matches!(super::juice::JuiceShop.inspect(&ctx).await.unwrap(), Inspection::Blocked { .. }));
    // A lab whose group is gone left it behind: it is taken over.
    api.expect(Method::Get, HOME_ENV_URL, 200, env)
        .expect(Method::Get, HOME_APP_URL, 200, theirs);
    match super::juice::JuiceShop.inspect(&ctx).await.unwrap() {
        Inspection::Needed { changes } => assert!(changes.iter().any(|c| c.starts_with("Take over Juice Shop")), "{changes:?}"),
        other => panic!("{other:?}"),
    }
}

/// A lab named for its date and time owns the shared app like any other.
#[tokio::test]
async fn juice_shop_is_not_taken_from_a_dated_lab_that_still_uses_it() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let mut lab = juice_lab();
    lab.lab_id = "20261221-1930".into();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "juice-shop" };
    let theirs = json!({"tags": {"e7lab": "20261218-0900"}, "properties": {"provisioningState": "Succeeded", "template": {"containers": [{"image": super::juice::first_image()}]}, "configuration": {"ingress": {"fqdn": "e7lab-juice-shop.example.azurecontainerapps.io"}}}});
    let env = json!({"id": "/env", "location": "eastus2", "properties": {"provisioningState": "Succeeded"}});
    api.expect(Method::Get, HOME_ENV_URL, 200, env)
        .expect(Method::Get, HOME_APP_URL, 200, theirs)
        .expect(Method::Get, "resourcegroups/rg-e7lab-20261218-0900?", 200, json!({"properties": {"provisioningState": "Succeeded"}}));
    match super::juice::JuiceShop.inspect(&ctx).await.unwrap() {
        Inspection::Blocked { reason } => assert!(reason.contains("still used by lab 20261218-0900"), "{reason}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_lab_id_read_from_the_tenant_is_letters_digits_or_a_dated_id() {
    for id in ["abc123", "ccb502", "20261221-1930"] {
        assert!(super::is_lab_id(id), "{id}");
    }
    for id in ["", "-abc", "abc-", "a b", "../x", "a/b", "a'b", "20261221_1930", &"x".repeat(33)] {
        assert!(!super::is_lab_id(id), "{id}");
    }
}

/// Juice Shop's home stays while another lab's Juice Shop runs in it, even
/// when Dehydrate here was asked to remove it.
#[tokio::test]
async fn the_juice_home_stays_while_another_labs_juice_shop_runs_in_it() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.record("abc123", super::juice::HOME_STEP, &Change::Created { label: "Juice Shop home".into(), delete_url: format!("https://management.azure.com/subscriptions/{SUB}/{HOME_ENV_URL}?api-version=2024-03-01"), purge_url: None }).unwrap();
    journal.set_step("xyz789", "juice-shop", StepState::Done, "").unwrap();
    let mut ctx = juice_lab();
    ctx.other_labs = vec![crate::engine::OtherLab { lab_id: "xyz789".into(), subscription_id: SUB.into() }];
    let report = dehydrate(&ctx, &api, &journal, &[], |_| {}).await.unwrap();
    assert!(api.calls_matching(Method::Delete, "managedEnvironments").is_empty(), "{report:?}");
    assert!(report.residuals.iter().any(|r| r.reason.contains("xyz789")), "{report:?}");
}

fn running_app(lab_id: &str) -> serde_json::Value {
    json!({ "location": "Korea Central", "tags": { "e7lab": lab_id }, "properties": {
        "provisioningState": "Succeeded",
        "configuration": { "ingress": { "fqdn": "e7lab-juice-shop.happy-sky.koreacentral.azurecontainerapps.io" } },
        "template": { "containers": [{ "image": super::juice::first_image() }] }
    } })
}

/// The first Hydrate makes the home outside the lab, runs Juice Shop under
/// its fixed name, and records the home so Dehydrate keeps it unless asked.
#[tokio::test]
async fn juice_shop_gets_a_home_outside_the_lab_that_dehydrate_keeps_by_default() {
    use super::juice::{JuiceShop, HOME_STEP};
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let env = json!({ "id": "/subscriptions/s/resourceGroups/rg-e7lab-shared/providers/Microsoft.App/managedEnvironments/cae-e7lab-juice-home", "location": "Korea Central", "properties": { "provisioningState": "Succeeded" } });
    api.expect(Method::Get, "providers/Microsoft.App?", 200, json!({ "registrationState": "Registered" }))
        .expect(Method::Put, "resourceGroups/rg-e7lab-shared?", 201, json!({}))
        .expect(Method::Get, HOME_ENV_URL, 404, json!(null))
        .expect(Method::Put, HOME_ENV_URL, 201, json!({}))
        .expect(Method::Get, HOME_ENV_URL, 200, env)
        .expect(Method::Get, HOME_APP_URL, 404, json!(null))
        .expect(Method::Put, HOME_APP_URL, 201, json!({}))
        .expect(Method::Get, HOME_APP_URL, 200, running_app("abc123"))
        .expect(Method::Patch, "rg-e7lab-shared/providers/Microsoft.Resources/tags/default", 200, json!({}));
    let lab = juice_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "juice-shop" };
    let message = JuiceShop.apply(&ctx).await.unwrap();
    assert!(message.contains("new Juice Shop home"), "{message}");

    let rg = api.calls_matching(Method::Put, "resourceGroups/rg-e7lab-shared?")[0].clone().unwrap();
    assert_eq!(rg["tags"]["e7lab-home"], "juice-shop");
    assert!(rg["tags"].get("e7lab").is_none(), "not counted as a lab's leftover or as another lab");
    let app = api.calls_matching(Method::Put, HOME_APP_URL)[0].clone().unwrap();
    assert_eq!(app["location"], "Korea Central", "Juice Shop runs where its home is");
    assert_eq!(app["tags"]["e7lab"], "abc123", "Juice Shop itself is the lab's");
    assert_eq!(api.calls_matching(Method::Patch, "tags/default")[0].clone().unwrap()["properties"]["tags"]["e7lab-juice-address"], "e7lab-juice-shop.happy-sky.koreacentral.azurecontainerapps.io");

    let entries = journal.open_entries("abc123").unwrap();
    assert!(entries.iter().any(|e| e.step_id == HOME_STEP && matches!(&e.change, Change::Created { delete_url, .. } if delete_url.contains(HOME_ENV_URL))));
    assert!(entries.iter().any(|e| e.step_id == "juice-shop" && matches!(&e.change, Change::Created { delete_url, .. } if delete_url.contains(HOME_APP_URL))));
    let items = tenant_wide_items(&journal, "abc123", &steps::catalog()).unwrap();
    let home = items.iter().find(|i| i.step_id == HOME_STEP).expect("Dehydrate offers the home");
    assert!(!home.default_undo && !home.billing, "kept unless you choose Remove; free while empty");
    assert!(kept_steps(&items, None).contains(&HOME_STEP.to_owned()));
}

/// Docker Hub counts the downloads of everyone behind the same Azure
/// address: its mirror has the same image.
#[tokio::test]
async fn juice_shop_comes_from_the_mirror_when_docker_hub_limits_downloads() {
    let journal = Journal::in_memory().unwrap();
    let lab = juice_lab();
    let limited = json!({ "properties": { "provisioningState": "Failed", "provisioningError": "TOOMANYREQUESTS: You have reached your pull rate limit." } });
    let body = |image: &str| json!({ "image": image });

    let api = FakeApi::lenient();
    api.expect(Method::Put, HOME_APP_URL, 201, json!({}))
        .expect(Method::Get, HOME_APP_URL, 200, limited.clone())
        .expect(Method::Put, HOME_APP_URL, 201, json!({}))
        .expect(Method::Get, HOME_APP_URL, 200, running_app("abc123"));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "juice-shop" };
    let url = format!("https://management.azure.com/{HOME_APP_URL}?api-version=2024-03-01");
    super::juice::run_shop(&ctx, &url, "Juice Shop", "Juice Shop", body).await.unwrap();
    let images: Vec<String> = api.calls_matching(Method::Put, HOME_APP_URL).into_iter().map(|b| b.unwrap()["image"].as_str().unwrap().split('/').next().unwrap().to_owned()).collect();
    assert_eq!(images, ["docker.io", "mirror.gcr.io"]);
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1, "one app on the record, however often it is written");

    // Both limited: the advice says what to do. Another reason is not a download.
    let api = FakeApi::lenient();
    for _ in 0..2 {
        api.expect(Method::Put, HOME_APP_URL, 201, json!({})).expect(Method::Get, HOME_APP_URL, 200, limited.clone());
    }
    let ctx = StepCtx { api: &api, ..ctx };
    let error = super::juice::run_shop(&ctx, &url, "Juice Shop", "Juice Shop", body).await.unwrap_err();
    assert!(error.contains("pull rate limit") && error.contains("wait an hour"), "{error}");

    let api = FakeApi::lenient();
    api.expect(Method::Put, HOME_APP_URL, 201, json!({}))
        .expect(Method::Get, HOME_APP_URL, 200, json!({ "properties": { "provisioningState": "Failed", "provisioningError": "The subscription has no quota left." } }));
    let ctx = StepCtx { api: &api, ..ctx };
    let error = super::juice::run_shop(&ctx, &url, "Juice Shop", "Juice Shop", body).await.unwrap_err();
    assert!(error.contains("no quota") && !error.contains("Docker Hub"), "{error}");
    assert_eq!(api.calls_matching(Method::Put, HOME_APP_URL).len(), 1);
}

/// Dehydrate removes Juice Shop, keeps its home and says the DNS records stay.
#[tokio::test]
async fn dehydrate_removes_juice_shop_but_keeps_its_home_and_dns_records() {
    use super::juice::{DNS_KEPT, HOME_KEPT, HOME_STEP};
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let base = "https://management.azure.com/subscriptions/22222222-2222-2222-2222-222222222222/";
    journal.record("abc123", HOME_STEP, &Change::Created { label: super::juice::Home::open_to("abc123", "")[0].label(), delete_url: format!("{base}{HOME_ENV_URL}?api-version=2024-03-01"), purge_url: None }).unwrap();
    journal.record("abc123", "juice-shop", &Change::Created { label: "OWASP Juice Shop e7lab-juice-shop".into(), delete_url: format!("{base}{HOME_APP_URL}?api-version=2024-03-01"), purge_url: None }).unwrap();
    journal.record("abc123", "juice-dns", &Change::Manual { label: "DNS records for juice.contoso.com".into(), undo_hint: "x".into(), portal_url: "https://learn.microsoft.com".into() }).unwrap();
    let report = dehydrate(&juice_lab(), &api, &journal, &[HOME_STEP.to_owned()], |_| {}).await.unwrap();
    assert_eq!(api.calls_matching(Method::Delete, HOME_APP_URL).len(), 1, "Juice Shop itself goes");
    assert!(api.calls_matching(Method::Delete, "managedEnvironments").is_empty(), "the home stays");
    assert!(report.residuals.iter().any(|r| r.reason == HOME_KEPT), "{:?}", report.residuals);
    assert!(report.residuals.iter().any(|r| r.reason == DNS_KEPT), "{:?}", report.residuals);
    assert!(report.residuals.iter().all(|r| r.portal_url.is_none() || !r.label.starts_with("DNS records")), "no DNS to-do while the home stays");

    // Remove chosen: the home goes too, and the DNS records are to remove.
    let api = FakeApi::lenient();
    let journal2 = Journal::in_memory().unwrap();
    journal2.record("abc123", HOME_STEP, &Change::Created { label: super::juice::Home::open_to("abc123", "")[0].label(), delete_url: format!("{base}{HOME_ENV_URL}?api-version=2024-03-01"), purge_url: None }).unwrap();
    journal2.record("abc123", "juice-dns", &Change::Manual { label: "DNS records for juice.contoso.com".into(), undo_hint: "x".into(), portal_url: "https://learn.microsoft.com".into() }).unwrap();
    let report = dehydrate(&juice_lab(), &api, &journal2, &[], |_| {}).await.unwrap();
    assert_eq!(api.calls_matching(Method::Delete, HOME_ENV_URL).len(), 1);
    assert!(report.residuals.iter().any(|r| r.reason.contains("remove the CNAME") && r.reason.contains("juice.contoso.com")), "{:?}", report.residuals);
}

fn juice_host_lab() -> LabContext {
    let mut lab = juice_lab();
    lab.options.juice_domain = "contoso.com".into();
    lab.options.juice_host = "juice".into();
    lab
}

/// After Dehydrate keeps the home, the next Hydrate reads Juice Shop's DNS
/// records as they are, even before Juice Shop is back: its address is fixed
/// in the home, so nothing is asked of you again.
#[tokio::test]
async fn juice_shop_records_come_from_its_home_before_juice_shop_is_back() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, "cae-e7lab-juice-home?", 200, json!({ "properties": { "provisioningState": "Succeeded", "defaultDomain": "happy-sky.koreacentral.azurecontainerapps.io", "customDomainConfiguration": { "customDomainVerificationId": "ABC" } } }));
    let lab = juice_host_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "juice-dns" };
    let records = super::juice::current_records(&ctx).await.unwrap();
    assert_eq!(records[0].value, "e7lab-juice-shop.happy-sky.koreacentral.azurecontainerapps.io");
    assert_eq!(records[1].value, "ABC");
    assert_eq!(api.calls_matching(Method::Get, "containerApps/e7lab-juice-shop").len(), 1, "Juice Shop first, then its home");
}

/// Connecting the host name waits while Azure's DNS still shows the old
/// answer, and a Hydrate after Dehydrate reuses the certificate kept in the
/// home instead of asking for a new one.
#[tokio::test]
async fn connecting_the_host_name_waits_for_azure_and_reuses_the_kept_certificate() {
    use super::juice::JuiceDomain;
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let analysis = "e7lab-juice-shop/listCustomHostNameAnalysis";
    let cert = "managedCertificates/e7lab-juice-contoso-com?";
    let issued = json!({ "id": "/certs/e7lab-juice-contoso-com", "properties": { "provisioningState": "Succeeded", "subjectName": "juice.contoso.com" } });
    for _ in 0..3 {
        api.expect(Method::Get, "containerApps/e7lab-juice-shop?", 200, running_app("abc123"));
    }
    api.expect(Method::Post, analysis, 200, json!({ "customDomainVerificationTest": "Failed", "customDomainVerificationFailureInfo": { "message": "The CNAME points elsewhere." } }))
        .expect(Method::Post, analysis, 200, json!({ "customDomainVerificationTest": "Passed" }))
        .expect(Method::Put, "containerApps/e7lab-juice-shop?", 200, json!({}))
        .expect(Method::Put, "containerApps/e7lab-juice-shop?", 200, json!({}))
        .expect(Method::Get, cert, 200, issued.clone())
        .expect(Method::Get, cert, 200, issued);
    let lab = juice_host_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "juice-domain" };
    let message = JuiceDomain.apply(&ctx).await.unwrap();
    assert!(message.contains("https://juice.contoso.com serves OWASP Juice Shop"), "{message}");
    assert_eq!(api.calls_matching(Method::Post, analysis).len(), 2, "checked again until Azure saw the records");
    let puts = api.calls_matching(Method::Put, "containerApps/e7lab-juice-shop?");
    let domain = |i: usize| puts[i].clone().unwrap()["properties"]["configuration"]["ingress"]["customDomains"][0].clone();
    assert_eq!(domain(0)["bindingType"], "Disabled", "the host name first, without a certificate");
    assert_eq!((domain(1)["bindingType"].clone(), domain(1)["certificateId"].clone()), (json!("SniEnabled"), json!("/certs/e7lab-juice-contoso-com")));
    assert!(api.calls_matching(Method::Put, "managedCertificates").is_empty(), "the kept certificate is used, not a new one");
}

/// A host name another container app uses: waiting would not help, so the
/// step says so at once.
#[tokio::test]
async fn a_host_name_another_app_uses_fails_at_once() {
    use super::juice::JuiceDomain;
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, "containerApps/e7lab-juice-shop?", 200, running_app("abc123"))
        .expect(Method::Post, "listCustomHostNameAnalysis", 200, json!({ "customDomainVerificationTest": "Passed", "conflictingContainerAppResourceId": "/other" }));
    let lab = juice_host_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "juice-domain" };
    let error = JuiceDomain.apply(&ctx).await.unwrap_err();
    assert!(error.contains("another container app") && error.contains("Lab options"), "{error}");
    assert_eq!(api.calls_matching(Method::Post, "listCustomHostNameAnalysis").len(), 1);
}

/// Records found by the DNS step (added for an earlier lab) are not on this
/// lab's record, yet removing the home still lists them to remove.
#[tokio::test]
async fn removing_the_home_lists_the_dns_records_even_when_this_lab_did_not_record_them() {
    use super::juice::HOME_STEP;
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let base = "https://management.azure.com/subscriptions/22222222-2222-2222-2222-222222222222/";
    journal.record("abc123", HOME_STEP, &Change::Created { label: super::juice::Home::open_to("abc123", "")[0].label(), delete_url: format!("{base}{HOME_ENV_URL}?api-version=2024-03-01"), purge_url: None }).unwrap();
    let report = dehydrate(&juice_host_lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(api.calls_matching(Method::Delete, HOME_ENV_URL).len(), 1);
    let dns: Vec<_> = report.residuals.iter().filter(|r| r.label == "DNS records for juice.contoso.com").collect();
    assert_eq!(dns.len(), 1, "{:?}", report.residuals);
    assert!(dns[0].reason.contains("remove the CNAME") && dns[0].portal_url.is_some());

    // Kept: nothing to remove at the DNS provider.
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.record("abc123", HOME_STEP, &Change::Created { label: super::juice::Home::open_to("abc123", "")[0].label(), delete_url: format!("{base}{HOME_ENV_URL}?api-version=2024-03-01"), purge_url: None }).unwrap();
    let report = dehydrate(&juice_host_lab(), &api, &journal, &[HOME_STEP.to_owned()], |_| {}).await.unwrap();
    assert!(report.residuals.iter().all(|r| !r.label.starts_with("DNS records")), "{:?}", report.residuals);
}

/// A lab from 1.0.20 to 1.0.22 ran Juice Shop in its own resource group: the
/// first Hydrate after the update moves it to the home and says the address
/// changes one last time.
#[tokio::test]
async fn juice_shop_moves_out_of_the_lab_resource_group_once() {
    use super::juice::JuiceShop;
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let old_app = "rg-e7lab-abc123/providers/Microsoft.App/containerApps/e7lab-abc123-juice";
    let old_env = "rg-e7lab-abc123/providers/Microsoft.App/managedEnvironments/cae-e7lab-abc123-juice";
    let base = "https://management.azure.com/subscriptions/22222222-2222-2222-2222-222222222222/resourcegroups/";
    journal.record("abc123", "juice-shop", &Change::Created { label: "old".into(), delete_url: format!("{base}{old_app}?api-version=2024-03-01"), purge_url: None }).unwrap();
    let env = json!({ "id": "/subscriptions/s/resourceGroups/rg-e7lab-shared/providers/Microsoft.App/managedEnvironments/cae-e7lab-juice-home", "location": "eastus2", "properties": { "provisioningState": "Succeeded" } });
    api.expect(Method::Get, "providers/Microsoft.App?", 200, json!({ "registrationState": "Registered" }))
        .expect(Method::Get, "resourceGroups/rg-e7lab-shared?", 200, json!({ "tags": { "e7lab-home": "juice-shop" }, "properties": { "provisioningState": "Succeeded" } }))
        .expect(Method::Get, HOME_ENV_URL, 200, env)
        .expect(Method::Get, HOME_APP_URL, 404, json!(null))
        .expect(Method::Put, HOME_APP_URL, 201, json!({}))
        .expect(Method::Get, HOME_APP_URL, 200, running_app("abc123"))
        .expect(Method::Get, old_app, 200, json!({ "properties": { "provisioningState": "Succeeded" } }))
        .expect(Method::Delete, old_app, 202, json!(null))
        .expect(Method::Delete, old_env, 202, json!(null))
        .expect(Method::Patch, "tags/default", 200, json!({}));
    let lab = juice_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "juice-shop" };
    let message = JuiceShop.apply(&ctx).await.unwrap();
    assert!(message.contains("changed one last time"), "{message}");
    assert!(api.calls_matching(Method::Put, "managedEnvironments").is_empty(), "the home from earlier is used as it is");
    assert_eq!(api.calls_matching(Method::Delete, old_env).len(), 1, "the old environment goes after its app");
    assert!(!journal.open_entries("abc123").unwrap().iter().any(|e| matches!(&e.change, Change::Created { delete_url, .. } if delete_url.contains(old_app))), "the old record is closed");
    assert!(super::juice::where_it_runs(false, false, None, "a").contains("Found your Juice Shop home"));
    assert!(super::juice::where_it_runs(true, false, Some("old.example"), "new.example").contains("address changed from old.example"));
}

/// The home's environment and the DNS zone in it stay while the Juice Shop
/// that runs there belongs to a lab built from another computer, which this
/// one's record does not know of. Once that lab is gone, they go.
#[tokio::test]
async fn the_juice_home_stays_for_a_lab_of_another_computer() {
    let base = format!("https://management.azure.com/subscriptions/{SUB}");
    let zone = format!("{base}/resourceGroups/rg-e7lab-shared/providers/Microsoft.Network/dnsZones/lab.contoso.com");
    for (url, part) in [(format!("{base}/{HOME_ENV_URL}?api-version=2024-03-01"), "managedEnvironments/"), (format!("{zone}?api-version=2018-05-01"), "dnsZones/")] {
        for there in [true, false] {
            let api = FakeApi::lenient();
            let journal = Journal::in_memory().unwrap();
            journal.record("abc123", super::juice::HOME_STEP, &Change::Created { label: "Juice Shop home".into(), delete_url: url.clone(), purge_url: None }).unwrap();
            api.expect(Method::Get, HOME_APP_URL, 200, json!({ "tags": { "e7lab": "xyz789" } }));
            if there {
                api.expect(Method::Get, "resourcegroups/rg-e7lab-xyz789?", 200, json!({ "properties": { "provisioningState": "Succeeded" } }));
            }
            let report = dehydrate(&juice_lab(), &api, &journal, &[], |_| {}).await.unwrap();
            assert_eq!(api.calls_matching(Method::Delete, part).is_empty(), there, "{part} {there}: {report:?}");
        }
    }
}
