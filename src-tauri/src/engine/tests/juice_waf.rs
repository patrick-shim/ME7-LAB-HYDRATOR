//! Juice Shop behind Azure Front Door's WAF: what it builds, the agent's
//! access, Reset WAF and Dehydrate.

use super::*;
use crate::engine::juice_waf::{self, JuiceWaf, JuiceWafDns, HOME_STEP};

fn waf_lab() -> LabContext {
    let mut lab = lab();
    lab.options.juice_shop = true;
    lab.options.juice_domain = "contoso.com".into();
    lab.options.juice_host = "juice".into();
    lab.options.juice_waf = true;
    lab
}

const APP: &str = "containerApps/e7lab-juice-waf?";
const RG: &str = "resourceGroups/rg-e7lab-juice-waf?";
const POLICY: &str = "FrontDoorWebApplicationFirewallPolicies/e7labjuicewaf?";
const PROFILE: &str = "profiles/afd-e7lab-juice-waf?";
const ENDPOINT: &str = "afdEndpoints/e7lab-juice-waf?";
const GROUP: &str = "originGroups/juice-shop?";
const ORIGIN: &str = "origins/juice-shop?";
const DOMAIN: &str = "customDomains/juice-waf-contoso-com?";
const ROUTE: &str = "routes/juice-shop?";
const LINK: &str = "securityPolicies/e7lab-juice-waf?";
const BASE: &str = "https://management.azure.com/subscriptions/22222222-2222-2222-2222-222222222222/";

fn ready(extra: serde_json::Value) -> serde_json::Value {
    let mut body = json!({ "id": "/x", "sku": { "name": "Standard_AzureFrontDoor" }, "properties": { "provisioningState": "Succeeded" } });
    if let (Some(props), Some(more)) = (body["properties"].as_object_mut(), extra.as_object()) {
        props.extend(more.clone());
    }
    body
}

fn running_app() -> serde_json::Value {
    json!({ "location": "eastus2", "tags": { "e7lab": "abc123" }, "properties": {
        "provisioningState": "Succeeded",
        "configuration": { "ingress": { "fqdn": "e7lab-juice-waf.happy-sky.eastus2.azurecontainerapps.io" } },
        "template": { "containers": [{ "image": crate::engine::juice::IMAGE }] }
    } })
}

fn expect_providers_and_home(api: &FakeApi) {
    for provider in ["Microsoft.App?", "Microsoft.Network?", "Microsoft.Cdn?"] {
        api.expect(Method::Get, &format!("providers/{provider}"), 200, json!({ "registrationState": "Registered" }));
    }
    api.expect(Method::Get, "managedEnvironments/cae-e7lab-juice-home?", 200, json!({ "id": "/env", "location": "eastus2", "properties": { "provisioningState": "Succeeded" } }));
}

fn expect_agent(api: &FakeApi) {
    api.expect(Method::Get, "microsoft.graph.agentIdentity", 200, json!({ "value": [{ "id": "agent-1", "displayName": "Web App Risk Reduction Agent", "accountEnabled": true }] }))
        .expect(Method::Get, "microsoft.graph.agentUser", 200, json!({ "value": [] }));
}

/// The first Hydrate makes the second Juice Shop, Front Door Standard with
/// its WAF policy in Detection mode and no rules, links them, lets the agent
/// change the policy, and records Front Door apart so Dehydrate removes it
/// unless you keep it.
#[tokio::test]
async fn juice_waf_builds_front_door_with_a_detection_policy_and_lets_the_agent_change_it() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    expect_providers_and_home(&api);
    api.expect(Method::Get, APP, 404, json!(null)).expect(Method::Put, APP, 201, json!({})).expect(Method::Get, APP, 200, running_app());
    api.expect(Method::Put, RG, 201, json!({}));
    // Each: read before (not there), written, then read until ready.
    api.expect(Method::Get, POLICY, 404, json!(null))
        .expect(Method::Get, POLICY, 404, json!(null))
        .expect(Method::Put, POLICY, 201, json!({}))
        .expect(Method::Get, POLICY, 200, json!({ "id": "/subscriptions/s/resourceGroups/rg-e7lab-juice-waf/providers/Microsoft.Network/FrontDoorWebApplicationFirewallPolicies/e7labjuicewaf", "sku": { "name": "Standard_AzureFrontDoor" }, "properties": { "provisioningState": "Succeeded", "policySettings": { "mode": "Detection" } } }));
    for url in [PROFILE, ENDPOINT, GROUP, ORIGIN, DOMAIN, ROUTE, LINK] {
        api.expect(Method::Put, url, 201, json!({}));
    }
    // Front Door's parts answer after their write (scripted reads are taken in order).
    let api = ScriptedReads::new(api);
    let lab = waf_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: juice_waf::STEP };
    expect_agent(&api.inner);
    api.inner.expect(Method::Get, "e7labjuicewaf/providers/Microsoft.Authorization/roleAssignments?", 200, json!({ "value": [] }));
    api.inner.expect(Method::Put, "e7labjuicewaf/providers/Microsoft.Authorization/roleAssignments/", 201, json!({}));
    let message = JuiceWaf.apply(&ctx).await.unwrap();
    assert!(message.contains("answers through Azure Front Door Standard") && message.contains("may now change WAF policy e7labjuicewaf"), "{message}");

    let put = |fragment: &str| api.inner.calls_matching(Method::Put, fragment)[0].clone().unwrap();
    assert_eq!(put(POLICY)["properties"]["policySettings"]["mode"], "Detection");
    assert_eq!(put(POLICY)["properties"]["customRules"]["rules"], json!([]));
    assert_eq!(put(PROFILE)["sku"]["name"], "Standard_AzureFrontDoor");
    assert_eq!(put(ENDPOINT)["properties"]["autoGeneratedDomainNameLabelScope"], "TenantReuse");
    assert_eq!(put(ORIGIN)["properties"]["hostName"], "e7lab-juice-waf.happy-sky.eastus2.azurecontainerapps.io");
    assert_eq!(put(DOMAIN)["properties"]["hostName"], "juice-waf.contoso.com");
    assert!(put(ROUTE)["properties"]["customDomains"][0]["id"].as_str().unwrap().ends_with("/customDomains/juice-waf-contoso-com"));
    let domains = put(LINK)["properties"]["parameters"]["associations"][0]["domains"].clone();
    assert!(domains[0]["id"].as_str().unwrap().ends_with("/afdEndpoints/e7lab-juice-waf") && domains[1]["id"].as_str().unwrap().ends_with("/customDomains/juice-waf-contoso-com"));
    let grant = put("roleAssignments/");
    assert!(grant["properties"]["roleDefinitionId"].as_str().unwrap().ends_with(juice_waf::NETWORK_CONTRIBUTOR));
    let granted = api.inner.calls.lock().unwrap().iter().filter(|(m, url, _)| *m == Method::Put && url.contains("roleAssignments/")).map(|(_, url, _)| url.clone()).collect::<Vec<_>>();
    assert!(granted.len() == 1 && granted[0].contains("/FrontDoorWebApplicationFirewallPolicies/e7labjuicewaf/providers/Microsoft.Authorization/roleAssignments/"), "on the policy alone: {granted:?}");
    assert_eq!(grant["properties"]["principalId"], "agent-1");
    let rg = put(RG);
    assert_eq!(rg["tags"]["e7lab-home"], "juice-waf");
    assert!(rg["tags"].get("e7lab").is_none(), "not one lab's resource group");

    let entries = journal.open_entries("abc123").unwrap();
    let created = |step: &str, fragment: &str| entries.iter().any(|e| e.step_id == step && matches!(&e.change, Change::Created { delete_url, .. } if delete_url.contains(fragment)));
    assert!(created(juice_waf::STEP, APP), "the second Juice Shop is the lab's");
    assert!(created(HOME_STEP, RG), "Front Door's group is offered as Remove or Keep");
    assert!(created(HOME_STEP, "roleAssignments/"), "the agent's access goes with Front Door");
    assert_eq!(journal.output("abc123", juice_waf::TIER_KEY).unwrap().as_deref(), Some("standard"));
    assert_eq!(journal.output("abc123", juice_waf::ENDPOINT_KEY).unwrap().as_deref(), Some("https://e7lab-juice-waf-abc.z01.azurefd.net"));

    let items = tenant_wide_items(&journal, "abc123", &steps::catalog()).unwrap();
    let home = items.iter().find(|i| i.step_id == HOME_STEP).expect("Dehydrate offers Front Door");
    assert!(home.billing && home.default_undo, "Front Door bills every month: removed unless you keep it");
    assert!(!kept_steps(&items, None).contains(&HOME_STEP.to_owned()));
}

/// Reads of Front Door's parts: not there before their write, ready after.
struct ScriptedReads {
    inner: FakeApi,
    written: std::sync::Mutex<Vec<String>>,
}

impl ScriptedReads {
    fn new(inner: FakeApi) -> Self {
        Self { inner, written: std::sync::Mutex::new(Vec::new()) }
    }
}

#[async_trait::async_trait]
impl crate::api::Api for ScriptedReads {
    async fn send(&self, method: Method, url: &str, body: Option<serde_json::Value>) -> Result<crate::api::ApiResponse, crate::api::ApiError> {
        let part = [PROFILE, ENDPOINT, GROUP, ORIGIN, DOMAIN, ROUTE, LINK].into_iter().find(|p| url.contains(p));
        if let Some(part) = part {
            if method == Method::Put {
                self.written.lock().unwrap().push(part.to_owned());
            } else if method == Method::Get {
                self.inner.calls.lock().unwrap().push((method, url.to_owned(), None));
                let written = self.written.lock().unwrap().contains(&part.to_owned());
                let id = crate::engine::juice_waf::arm_id(url);
                let profile = &id[..id.find("afd-e7lab-juice-waf").expect("a Front Door part") + "afd-e7lab-juice-waf".len()];
                let domain = json!({ "id": format!("{profile}/customDomains/juice-waf-contoso-com") });
                let body = match part {
                    ENDPOINT => ready(json!({ "hostName": "e7lab-juice-waf-abc.z01.azurefd.net" })),
                    DOMAIN => ready(json!({ "domainValidationState": "Pending", "validationProperties": { "validationToken": "tok-123" } })),
                    ORIGIN => ready(json!({ "hostName": "e7lab-juice-waf.happy-sky.eastus2.azurecontainerapps.io" })),
                    ROUTE => ready(json!({ "customDomains": [domain] })),
                    LINK => ready(json!({ "parameters": { "associations": [{ "domains": [{ "id": format!("{profile}/afdEndpoints/e7lab-juice-waf") }, domain] }] } })),
                    _ => ready(json!({})),
                };
                let mut body = body;
                body["id"] = json!(crate::engine::juice_waf::arm_id(url));
                return Ok(if written { crate::api::ApiResponse { status: 200, body, follow: None } } else { crate::api::ApiResponse { status: 404, body: serde_json::Value::Null, follow: None } });
            }
        }
        self.inner.send(method, url, body).await
    }
}

/// Reset WAF writes the policy back as it started, even though it is there:
/// the agent's rules go, Front Door is left as it is.
#[tokio::test]
async fn reset_waf_puts_the_policy_back_and_leaves_front_door_alone() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let lab = waf_lab();
    journal.record("abc123", juice_waf::STEP, &Change::Created { label: "app".into(), delete_url: format!("{BASE}resourceGroups/rg-e7lab-shared/providers/Microsoft.App/containerApps/e7lab-juice-waf?api-version=2024-03-01"), purge_url: None }).unwrap();
    crate::scenario_prepare(&journal, "abc123", "waf-reset").unwrap();
    let changed = json!({ "id": "/waf", "sku": { "name": "Standard_AzureFrontDoor" }, "properties": { "provisioningState": "Succeeded", "policySettings": { "mode": "Prevention" }, "customRules": { "rules": [{ "name": "BlockSqli" }] } } });
    let reset = json!({ "id": "/waf", "sku": { "name": "Standard_AzureFrontDoor" }, "properties": { "provisioningState": "Succeeded", "policySettings": { "mode": "Detection" }, "customRules": { "rules": [] } } });
    // What the plan reads.
    api.expect(Method::Get, APP, 200, running_app()).expect(Method::Get, POLICY, 200, changed.clone());
    let api = ScriptedReads::new(api);
    // Everything of Front Door is there.
    for part in [PROFILE, ENDPOINT, GROUP, ORIGIN, DOMAIN, ROUTE, LINK] {
        api.written.lock().unwrap().push(part.to_owned());
    }
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: juice_waf::STEP };
    match JuiceWaf.inspect(&ctx).await.unwrap() {
        Inspection::Needed { changes } => assert!(changes.iter().any(|c| c.starts_with("Put WAF policy e7labjuicewaf back")), "{changes:?}"),
        other => panic!("{other:?}"),
    }
    // What the run reads and writes.
    expect_providers_and_home(&api.inner);
    api.inner
        .expect(Method::Get, APP, 200, running_app())
        .expect(Method::Get, RG, 200, json!({ "tags": { "e7lab-home": "juice-waf" }, "properties": { "provisioningState": "Succeeded" } }))
        .expect(Method::Get, POLICY, 200, changed.clone())
        .expect(Method::Get, POLICY, 200, changed)
        .expect(Method::Put, POLICY, 200, json!({}))
        .expect(Method::Get, POLICY, 200, reset);
    let message = JuiceWaf.apply(&ctx).await.unwrap();
    assert!(message.contains("Mode: Detection, custom rules: 0"), "{message}");
    let puts = api.inner.calls_matching(Method::Put, POLICY);
    assert_eq!(puts.len(), 1);
    assert_eq!(puts[0].clone().unwrap()["properties"]["customRules"]["rules"], json!([]));
    for part in [PROFILE, ENDPOINT, GROUP, ORIGIN, DOMAIN, ROUTE, LINK, APP] {
        assert!(api.inner.calls_matching(Method::Put, part).is_empty(), "{part} is left as it is");
    }
    assert!(journal.output("abc123", juice_waf::RESET_KEY).unwrap().is_none(), "done once");
}

/// Placeholders added before Front Door was there are wrong values; the
/// step waits until the real ones are in public DNS.
#[tokio::test]
async fn the_dns_step_shows_front_doors_values() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, ENDPOINT, 200, ready(json!({ "hostName": "e7lab-juice-waf-abc.z01.azurefd.net" })))
        .expect(Method::Get, DOMAIN, 200, ready(json!({ "domainValidationState": "Pending", "validationProperties": { "validationToken": "tok-123" } })));
    let lab = waf_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: juice_waf::DNS_STEP };
    let records = juice_waf::current_records(&ctx).await.unwrap();
    assert_eq!((records[0].kind, records[0].name.as_str(), records[0].value.as_str()), ("CNAME", "juice-waf", "e7lab-juice-waf-abc.z01.azurefd.net"));
    assert_eq!((records[1].name.as_str(), records[1].value.as_str(), records[1].required), ("_dnsauth.juice-waf", "tok-123", true));
    // Public DNS is not asked in tests: the records stay unchecked, so the step waits.
    api.expect(Method::Get, ENDPOINT, 200, ready(json!({ "hostName": "e7lab-juice-waf-abc.z01.azurefd.net" })))
        .expect(Method::Get, DOMAIN, 200, ready(json!({ "domainValidationState": "Pending", "validationProperties": { "validationToken": "tok-123" } })));
    assert!(matches!(JuiceWafDns.inspect(&ctx).await.unwrap(), Inspection::Needed { .. }));
}

/// Dehydrate removes the second Juice Shop and, unless you keep it, Front
/// Door's group; the DNS records then say what to keep for next time.
#[tokio::test]
async fn dehydrate_removes_front_door_unless_kept() {
    use crate::engine::juice_waf::{DNS_KEPT, HOME_KEPT};
    let record = |journal: &Journal| {
        journal.record("abc123", HOME_STEP, &Change::Created { label: juice_waf::home_label(), delete_url: format!("{BASE}resourceGroups/rg-e7lab-juice-waf?api-version=2021-04-01"), purge_url: None }).unwrap();
        journal.record("abc123", juice_waf::STEP, &Change::Created { label: "OWASP Juice Shop e7lab-juice-waf".into(), delete_url: format!("{BASE}resourceGroups/rg-e7lab-shared/providers/Microsoft.App/containerApps/e7lab-juice-waf?api-version=2024-03-01"), purge_url: None }).unwrap();
        journal.record("abc123", juice_waf::DNS_STEP, &Change::Manual { label: "DNS records for juice-waf.contoso.com".into(), undo_hint: "x".into(), portal_url: juice_waf::FRONT_DOOR_DOC.into() }).unwrap();
    };
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    record(&journal);
    let report = dehydrate(&waf_lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(api.calls_matching(Method::Delete, RG).len(), 1, "Front Door's group goes by default");
    assert_eq!(api.calls_matching(Method::Delete, APP).len(), 1);
    assert!(report.residuals.iter().any(|r| r.reason.contains("keep the CNAME for juice-waf.contoso.com") && r.reason.contains("new _dnsauth value")), "{:?}", report.residuals);

    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    record(&journal);
    let report = dehydrate(&waf_lab(), &api, &journal, &[HOME_STEP.to_owned()], |_| {}).await.unwrap();
    assert!(api.calls_matching(Method::Delete, RG).is_empty(), "kept by your choice");
    assert_eq!(api.calls_matching(Method::Delete, APP).len(), 1, "the second Juice Shop still goes");
    assert!(report.residuals.iter().any(|r| r.reason == HOME_KEPT) && report.residuals.iter().any(|r| r.reason == DNS_KEPT), "{:?}", report.residuals);
}

/// Save cost removes Front Door, so its host name is validated and connected
/// anew: those steps are to do again, the scenarios page drops the WAF panel
/// and Reset WAF does not build Front Door behind the cost dialog's back.
#[tokio::test]
async fn save_cost_removes_front_door_and_its_host_steps_start_over() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let lab = waf_lab();
    journal.record("abc123", HOME_STEP, &Change::Created { label: juice_waf::home_label(), delete_url: format!("{BASE}resourceGroups/rg-e7lab-juice-waf?api-version=2021-04-01"), purge_url: None }).unwrap();
    journal.record("abc123", juice_waf::STEP, &Change::Created { label: "OWASP Juice Shop e7lab-juice-waf".into(), delete_url: format!("{BASE}resourceGroups/rg-e7lab-shared/providers/Microsoft.App/containerApps/e7lab-juice-waf?api-version=2024-03-01"), purge_url: None }).unwrap();
    // Front Door's own id is only the owner of its record: no run writes it as a step.
    for step in [juice_waf::STEP, juice_waf::DNS_STEP, juice_waf::DOMAIN_STEP] {
        journal.set_step("abc123", step, StepState::Done, "").unwrap();
    }
    assert!(crate::scenario_ready(&journal, "abc123", "waf-reset").is_ok());
    let waf = |journal: &Journal| crate::engine::scenarios::view(journal, "abc123", &lab.subscription_id, &lab.options).unwrap().waf;
    assert_eq!(waf(&journal).map(|w| w.reset_unfinished), Some(false));

    // A Reset WAF that failed or was stopped leaves the step not done. Front
    // Door is still there: the panel stays and says so, and the same reset
    // again is not refused as "not built".
    crate::scenario_prepare(&journal, "abc123", "waf-reset").unwrap();
    for state in [StepState::Failed, StepState::Pending] {
        journal.set_step("abc123", juice_waf::STEP, state, "").unwrap();
        assert!(crate::scenario_ready(&journal, "abc123", "waf-reset").is_ok());
        assert_eq!(waf(&journal).map(|w| w.reset_unfinished), Some(true));
        assert!(crate::engine::scenarios::view_lines(&crate::engine::scenarios::view(&journal, "abc123", &lab.subscription_id, &lab.options).unwrap()).iter().any(|l| l.starts_with("WAF      RESET NOT FINISHED")));
    }
    // While it runs, the panel stays and nothing says it did not finish.
    journal.set_step("abc123", juice_waf::STEP, StepState::Running, "").unwrap();
    assert_eq!(waf(&journal).map(|w| w.reset_unfinished), Some(false));
    // A reset whose policy went back, and that failed in a later part or in
    // the check after it, has no flag left: Front Door is there all the same.
    journal.delete_output("abc123", juice_waf::RESET_KEY).unwrap();
    journal.set_step("abc123", juice_waf::STEP, StepState::Failed, "").unwrap();
    assert!(waf(&journal).is_some() && crate::scenario_ready(&journal, "abc123", "waf-reset").is_ok());
    // Once Save cost removed Front Door, a reset that never finished is
    // forgotten with it: nothing left over makes it count as built.
    crate::scenario_prepare(&journal, "abc123", "waf-reset").unwrap();

    crate::engine::remove_billable(&lab, &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(api.calls_matching(Method::Delete, RG).len(), 1, "Front Door's group goes");
    for step in [juice_waf::STEP, juice_waf::DNS_STEP, juice_waf::DOMAIN_STEP] {
        assert_eq!(journal.step_state("abc123", step).unwrap(), StepState::Pending, "{step}");
    }
    assert!(journal.output("abc123", juice_waf::RESET_KEY).unwrap().is_none(), "the reset is forgotten with what it was about");
    assert!(waf(&journal).is_none(), "no WAF panel for a Front Door that is gone");
    let refused = crate::scenario_ready(&journal, "abc123", "waf-reset").unwrap_err();
    assert!(refused.contains("is not built") && refused.contains("shows the monthly cost first"), "{refused}");
    // The next Hydrate is cut off while it makes the second Juice Shop:
    // still not built, so Reset WAF builds no Front Door without its cost shown.
    journal.record("abc123", juice_waf::STEP, &Change::Created { label: "OWASP Juice Shop e7lab-juice-waf".into(), delete_url: format!("{BASE}resourceGroups/rg-e7lab-shared/providers/Microsoft.App/containerApps/e7lab-juice-waf?api-version=2024-03-01"), purge_url: None }).unwrap();
    journal.set_step("abc123", juice_waf::STEP, StepState::Failed, "").unwrap();
    assert!(waf(&journal).is_none() && crate::scenario_ready(&journal, "abc123", "waf-reset").is_err());
    // The other resets wait for what they reset, too; sending signals builds nothing.
    assert!(crate::scenario_ready(&journal, "abc123", "reset").is_err());
    assert!(crate::scenario_ready(&journal, "abc123", "identity-reset").is_err());
    assert!(crate::scenario_ready(&journal, "abc123", "signals").is_ok());
}

/// Front Door's removal is seen through only by a second cleanup (the first
/// one was refused on it, or Azure was still deleting it), when the second
/// Juice Shop's step is no longer Done. The host-name steps start over all
/// the same, so a rebuild that is cut off does not count as built.
#[tokio::test]
async fn front_door_seen_gone_by_a_second_cleanup_starts_its_host_steps_over() {
    let lab = waf_lab();
    let record = |journal: &Journal| {
        journal.record("abc123", HOME_STEP, &Change::Created { label: juice_waf::home_label(), delete_url: format!("{BASE}resourceGroups/rg-e7lab-juice-waf?api-version=2021-04-01"), purge_url: None }).unwrap();
        journal.record("abc123", juice_waf::STEP, &Change::Created { label: "OWASP Juice Shop e7lab-juice-waf".into(), delete_url: format!("{BASE}resourceGroups/rg-e7lab-shared/providers/Microsoft.App/containerApps/e7lab-juice-waf?api-version=2024-03-01"), purge_url: None }).unwrap();
        for step in [juice_waf::STEP, juice_waf::DNS_STEP, juice_waf::DOMAIN_STEP] {
            journal.set_step("abc123", step, StepState::Done, "").unwrap();
        }
    };
    let states = |journal: &Journal| [juice_waf::STEP, juice_waf::DNS_STEP, juice_waf::DOMAIN_STEP].map(|step| journal.step_state("abc123", step).unwrap());
    let front_door_on_record = |journal: &Journal| journal.open_entries("abc123").unwrap().iter().any(|e| e.step_id == HOME_STEP);
    let refused = json!({"error": {"code": "AuthorizationFailed", "message": "The client does not have authorization to perform action 'Microsoft.Resources/subscriptions/resourceGroups/delete'."}});
    let cut_off_rebuild_is_not_built = |journal: &Journal| {
        journal.record("abc123", juice_waf::STEP, &Change::Created { label: "OWASP Juice Shop e7lab-juice-waf".into(), delete_url: format!("{BASE}resourceGroups/rg-e7lab-shared/providers/Microsoft.App/containerApps/e7lab-juice-waf?api-version=2024-03-01"), purge_url: None }).unwrap();
        journal.set_step("abc123", juice_waf::STEP, StepState::Failed, "").unwrap();
        assert!(crate::engine::scenarios::view(journal, "abc123", &lab.subscription_id, &lab.options).unwrap().waf.is_none(), "no WAF panel for a Front Door that is gone");
        assert!(crate::scenario_ready(journal, "abc123", "waf-reset").is_err(), "Reset WAF builds no Front Door without its cost shown");
    };

    // Save cost, refused on Front Door's group: the second Juice Shop goes,
    // Front Door stays on record and its host name is still connected.
    let journal = Journal::in_memory().unwrap();
    record(&journal);
    let api = FakeApi::lenient();
    let group = json!({"tags": {"e7lab-home": "juice-waf"}, "properties": {"provisioningState": "Succeeded"}});
    api.expect(Method::Delete, RG, 403, refused.clone()).expect(Method::Get, RG, 200, group.clone()).expect(Method::Get, RG, 200, group);
    crate::engine::remove_billable(&lab, &api, &journal, &[], |_| {}).await.unwrap();
    assert!(front_door_on_record(&journal));
    assert_eq!(states(&journal), [StepState::Pending, StepState::Done, StepState::Done]);
    // Save cost again removes it: both host-name steps are to do again.
    let api = FakeApi::lenient();
    crate::engine::remove_billable(&lab, &api, &journal, &[], |_| {}).await.unwrap();
    assert!(!front_door_on_record(&journal));
    assert_eq!(states(&journal), [StepState::Pending, StepState::Pending, StepState::Pending]);
    assert!(journal.steps("abc123").unwrap().iter().any(|s| s.step_id == juice_waf::DNS_STEP && s.message.contains("shows the _dnsauth record to replace")));
    cut_off_rebuild_is_not_built(&journal);

    // The same with a Dehydrate that removed Front Door and was refused on
    // something else: the host-name steps record nothing, and start over.
    let journal = Journal::in_memory().unwrap();
    record(&journal);
    journal.set_step("abc123", juice_waf::DNS_STEP, StepState::WaitingForUser, "Add the _dnsauth record.").unwrap();
    let api = FakeApi::lenient();
    api.expect(Method::Delete, APP, 403, refused).expect(Method::Get, APP, 200, running_app()).expect(Method::Get, APP, 200, running_app());
    let report = dehydrate(&lab, &api, &journal, &[], |_| {}).await.unwrap();
    assert!(report.residuals.iter().any(|r| r.kind() == ResidualKind::Failed), "{:?}", report.residuals);
    assert!(!front_door_on_record(&journal));
    assert_eq!([juice_waf::DNS_STEP, juice_waf::DOMAIN_STEP].map(|step| journal.step_state("abc123", step).unwrap()), [StepState::Pending, StepState::Pending]);
    // The second Juice Shop is still there, and nothing is behind it.
    journal.set_step("abc123", juice_waf::STEP, StepState::Failed, "").unwrap();
    assert!(crate::engine::scenarios::view(&journal, "abc123", &lab.subscription_id, &lab.options).unwrap().waf.is_none());
    assert!(crate::scenario_ready(&journal, "abc123", "waf-reset").is_err());
}

/// The option needs Juice Shop and a domain; off, it builds nothing.
#[tokio::test]
async fn juice_waf_off_builds_nothing() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let mut lab = waf_lab();
    lab.options.juice_waf = false;
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: juice_waf::STEP };
    assert!(matches!(JuiceWaf.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
    assert!(api.calls.lock().unwrap().is_empty(), "nothing read while off");
    assert!(crate::scenario_allowed(Some(&lab.options), "waf-reset").is_err());
    assert!(crate::scenario_allowed(Some(&waf_lab().options), "waf-reset").is_ok());
}

/// Records that were already right when the DNS step looked are not on the
/// lab's record; Front Door's group and the agent's grant on its policy then
/// list them once, not once for each.
#[tokio::test]
async fn removing_front_door_lists_its_dns_records_once() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.record("abc123", HOME_STEP, &Change::Created { label: juice_waf::home_label(), delete_url: format!("{BASE}resourceGroups/rg-e7lab-juice-waf?api-version=2021-04-01"), purge_url: None }).unwrap();
    journal
        .record("abc123", HOME_STEP, &Change::Created { label: "Network Contributor on e7labjuicewaf".into(), delete_url: format!("{BASE}resourceGroups/rg-e7lab-juice-waf/providers/Microsoft.Network/FrontDoorWebApplicationFirewallPolicies/e7labjuicewaf/providers/Microsoft.Authorization/roleAssignments/1?api-version=2022-04-01"), purge_url: None })
        .unwrap();
    let report = dehydrate(&waf_lab(), &api, &journal, &[], |_| {}).await.unwrap();
    let dns: Vec<_> = report.residuals.iter().filter(|r| r.label == "DNS records for juice-waf.contoso.com").collect();
    assert_eq!(dns.len(), 1, "{:?}", report.residuals);
}
