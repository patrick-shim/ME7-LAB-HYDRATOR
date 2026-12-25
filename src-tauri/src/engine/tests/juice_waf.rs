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
        "template": { "containers": [{ "image": crate::engine::juice::first_image() }] }
    } })
}

fn expect_providers_and_home(api: &FakeApi) {
    for provider in ["Microsoft.App?", "Microsoft.Network?", "Microsoft.Cdn?"] {
        api.expect(Method::Get, &format!("providers/{provider}"), 200, json!({ "registrationState": "Registered" }));
    }
    api.expect(Method::Get, "managedEnvironments/cae-e7lab-juice-home?", 200, json!({ "id": "/env", "location": "eastus2", "properties": { "provisioningState": "Succeeded" } }));
}

/// The Web App Risk Reduction Agent's identity and its agent user, as Entra lists them.
const IDENTITY: &str = "sp-risk-web";
const USER: &str = "user-risk-web";
const IDENTITY_LABEL: &str = "Network Contributor on WAF policy e7labjuicewaf for Perception's Web App Risk Reduction Agent";
const USER_LABEL: &str = "Network Contributor on WAF policy e7labjuicewaf for the agent user of Perception's Web App Risk Reduction Agent";
/// The list of a principal's roles on the WAF policy, and a grant written there.
const ROLES_ON_POLICY: &str = "e7labjuicewaf/providers/Microsoft.Authorization/roleAssignments?";
const GRANT_ON_POLICY: &str = "e7labjuicewaf/providers/Microsoft.Authorization/roleAssignments/";

/// The agent is set up, with its agent user or (not yet) without one.
fn expect_agent(api: &FakeApi, with_user: bool) {
    let users = if with_user { json!([{ "id": USER, "displayName": "Web App Risk Reduction Agent", "accountEnabled": true, "identityParentId": IDENTITY }]) } else { json!([]) };
    api.expect(Method::Get, "microsoft.graph.agentIdentity", 200, json!({ "value": [{ "id": IDENTITY, "displayName": "Web App Risk Reduction Agent", "accountEnabled": true }] }))
        .expect(Method::Get, "microsoft.graph.agentUser", 200, json!({ "value": users }));
}

/// Where the lab's own grant to a principal lives: its name is the lab's, the principal's and the role's.
fn lab_grant(principal: &str) -> String {
    format!("roleAssignments/{}?", steps::role_assignment_name("abc123", principal, juice_waf::NETWORK_CONTRIBUTOR))
}

/// The grants on the lab's record, as (label, where to delete it).
fn recorded_grants(journal: &Journal) -> Vec<(String, String)> {
    journal
        .open_entries("abc123")
        .unwrap()
        .into_iter()
        .filter_map(|e| match e.change {
            Change::Created { label, delete_url, .. } if e.step_id == HOME_STEP && delete_url.contains("roleAssignments/") => Some((label, delete_url)),
            _ => None,
        })
        .collect()
}

/// The grants written, as (where, the body sent).
fn written_grants(api: &FakeApi) -> Vec<(String, serde_json::Value)> {
    api.calls.lock().unwrap().iter().filter(|(m, url, _)| *m == Method::Put && url.contains("roleAssignments/")).map(|(_, url, body)| (url.clone(), body.clone().unwrap())).collect()
}

/// The first Hydrate makes the second Juice Shop, Front Door Standard with
/// its WAF policy in Detection mode and no rules, links them, lets the agent
/// change the policy (its identity and its agent user, each with a grant and
/// a record of its own), and records Front Door apart so Dehydrate removes
/// it unless you keep it.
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
    expect_agent(&api.inner, true);
    for _ in [IDENTITY, USER] {
        api.inner.expect(Method::Get, ROLES_ON_POLICY, 200, json!({ "value": [] }));
        api.inner.expect(Method::Put, GRANT_ON_POLICY, 201, json!({}));
    }
    let message = JuiceWaf.apply(&ctx).await.unwrap();
    assert!(message.contains("answers through Azure Front Door Standard"), "{message}");
    assert!(message.ends_with("Perception's Web App Risk Reduction Agent may now change WAF policy e7labjuicewaf (Network Contributor on that policy only, for its identity and its agent user)."), "{message}");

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
    // One grant for the agent's identity and one for its agent user, each on the policy alone.
    let granted = written_grants(&api.inner);
    assert_eq!(granted.len(), 2, "{granted:?}");
    for (url, body) in &granted {
        assert!(url.contains("/FrontDoorWebApplicationFirewallPolicies/e7labjuicewaf/providers/Microsoft.Authorization/roleAssignments/"), "on the policy alone: {url}");
        assert!(body["properties"]["roleDefinitionId"].as_str().unwrap().ends_with(juice_waf::NETWORK_CONTRIBUTOR));
    }
    assert!(granted[0].0.contains(&lab_grant(IDENTITY)) && granted[1].0.contains(&lab_grant(USER)) && granted[0].0 != granted[1].0, "a name for each principal: {granted:?}");
    assert_eq!((&granted[0].1["properties"]["principalId"], &granted[0].1["properties"]["principalType"]), (&json!(IDENTITY), &json!("ServicePrincipal")));
    assert_eq!((&granted[1].1["properties"]["principalId"], &granted[1].1["properties"]["principalType"]), (&json!(USER), &json!("User")));
    let rg = put(RG);
    assert_eq!(rg["tags"]["e7lab-home"], "juice-waf");
    assert!(rg["tags"].get("e7lab").is_none(), "not one lab's resource group");

    let entries = journal.open_entries("abc123").unwrap();
    let created = |step: &str, fragment: &str| entries.iter().any(|e| e.step_id == step && matches!(&e.change, Change::Created { delete_url, .. } if delete_url.contains(fragment)));
    assert!(created(juice_waf::STEP, APP), "the second Juice Shop is the lab's");
    assert!(created(HOME_STEP, RG), "Front Door's group is offered as Remove or Keep");
    // The agent's access goes with Front Door: a record for each grant, under its own name.
    assert_eq!(recorded_grants(&journal), vec![(IDENTITY_LABEL.to_owned(), granted[0].0.clone()), (USER_LABEL.to_owned(), granted[1].0.clone())]);
    assert_eq!(journal.output("abc123", juice_waf::TIER_KEY).unwrap().as_deref(), Some("standard"));
    assert_eq!(journal.output("abc123", juice_waf::ENDPOINT_KEY).unwrap().as_deref(), Some("https://e7lab-juice-waf-abc.z01.azurefd.net"));

    let items = tenant_wide_items(&journal, "abc123", &steps::catalog()).unwrap();
    let home = items.iter().find(|i| i.step_id == HOME_STEP).expect("Dehydrate offers Front Door");
    assert!(home.billing && home.default_undo, "Front Door bills every month: removed unless you keep it");
    assert_eq!(home.changes, vec![juice_waf::FrontDoor::open_to("abc123", "")[0].label(), IDENTITY_LABEL.to_owned(), USER_LABEL.to_owned()], "Dehydrate lists Front Door and both grants");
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
                return Ok(if written { crate::api::ApiResponse { status: 200, body, ..Default::default() } } else { crate::api::ApiResponse { status: 404, body: serde_json::Value::Null, ..Default::default() } });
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
        journal.record("abc123", HOME_STEP, &Change::Created { label: juice_waf::FrontDoor::open_to("abc123", "")[0].label(), delete_url: format!("{BASE}resourceGroups/rg-e7lab-juice-waf?api-version=2021-04-01"), purge_url: None }).unwrap();
        journal.record("abc123", juice_waf::STEP, &Change::Created { label: "OWASP Juice Shop e7lab-juice-waf".into(), delete_url: format!("{BASE}resourceGroups/rg-e7lab-shared/providers/Microsoft.App/containerApps/e7lab-juice-waf?api-version=2024-03-01"), purge_url: None }).unwrap();
        journal.record("abc123", juice_waf::DNS_STEP, &Change::Manual { label: "DNS records for juice-waf.contoso.com".into(), undo_hint: "x".into(), portal_url: juice_waf::FRONT_DOOR_DOC.into() }).unwrap();
    };
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    record(&journal);
    let report = dehydrate(&waf_lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(api.calls_matching(Method::Delete, RG).len(), 1, "Front Door's group goes by default");
    assert_eq!(api.calls_matching(Method::Delete, APP).len(), 1);
    assert!(report.residuals.iter().any(|r| r.reason.contains("records for juice-waf.contoso.com") && r.reason.contains("the next Hydrate shows the records it needs")), "{:?}", report.residuals);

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
    journal.record("abc123", HOME_STEP, &Change::Created { label: juice_waf::FrontDoor::open_to("abc123", "")[0].label(), delete_url: format!("{BASE}resourceGroups/rg-e7lab-juice-waf?api-version=2021-04-01"), purge_url: None }).unwrap();
    journal.record("abc123", juice_waf::STEP, &Change::Created { label: "OWASP Juice Shop e7lab-juice-waf".into(), delete_url: format!("{BASE}resourceGroups/rg-e7lab-shared/providers/Microsoft.App/containerApps/e7lab-juice-waf?api-version=2024-03-01"), purge_url: None }).unwrap();
    // Front Door's own id is only the owner of its record: no run writes it as a step.
    for step in [juice_waf::STEP, juice_waf::DNS_STEP, juice_waf::DOMAIN_STEP] {
        journal.set_step("abc123", step, StepState::Done, "").unwrap();
    }
    assert!(crate::scenario_ready(&journal, "abc123", "waf-reset").is_ok());
    let waf = |journal: &Journal| crate::engine::scenario_view::view(journal, "abc123", &lab.subscription_id, &lab.options).unwrap().waf;
    assert_eq!(waf(&journal).map(|w| w.reset_unfinished), Some(false));

    // A Reset WAF that failed or was stopped leaves the step not done. Front
    // Door is still there: the panel stays and says so, and the same reset
    // again is not refused as "not built".
    crate::scenario_prepare(&journal, "abc123", "waf-reset").unwrap();
    for state in [StepState::Failed, StepState::Pending] {
        journal.set_step("abc123", juice_waf::STEP, state, "").unwrap();
        assert!(crate::scenario_ready(&journal, "abc123", "waf-reset").is_ok());
        assert_eq!(waf(&journal).map(|w| w.reset_unfinished), Some(true));
        assert!(crate::engine::scenario_view::view_lines(&crate::engine::scenario_view::view(&journal, "abc123", &lab.subscription_id, &lab.options).unwrap()).iter().any(|l| l.starts_with("WAF      RESET NOT FINISHED")));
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
        journal.record("abc123", HOME_STEP, &Change::Created { label: juice_waf::FrontDoor::open_to("abc123", "")[0].label(), delete_url: format!("{BASE}resourceGroups/rg-e7lab-juice-waf?api-version=2021-04-01"), purge_url: None }).unwrap();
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
        assert!(crate::engine::scenario_view::view(journal, "abc123", &lab.subscription_id, &lab.options).unwrap().waf.is_none(), "no WAF panel for a Front Door that is gone");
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
    assert!(crate::engine::scenario_view::view(&journal, "abc123", &lab.subscription_id, &lab.options).unwrap().waf.is_none());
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
    journal.record("abc123", HOME_STEP, &Change::Created { label: juice_waf::FrontDoor::open_to("abc123", "")[0].label(), delete_url: format!("{BASE}resourceGroups/rg-e7lab-juice-waf?api-version=2021-04-01"), purge_url: None }).unwrap();
    journal
        .record("abc123", HOME_STEP, &Change::Created { label: "Network Contributor on e7labjuicewaf".into(), delete_url: format!("{BASE}resourceGroups/rg-e7lab-juice-waf/providers/Microsoft.Network/FrontDoorWebApplicationFirewallPolicies/e7labjuicewaf/providers/Microsoft.Authorization/roleAssignments/1?api-version=2022-04-01"), purge_url: None })
        .unwrap();
    let report = dehydrate(&waf_lab(), &api, &journal, &[], |_| {}).await.unwrap();
    let dns: Vec<_> = report.residuals.iter().filter(|r| r.label == "DNS records for juice-waf.contoso.com").collect();
    assert_eq!(dns.len(), 1, "{:?}", report.residuals);
}

/// The agent's identity and its agent user each get the role once: a second
/// run finds both grants, writes nothing and records nothing more.
#[tokio::test]
async fn a_second_run_grants_and_records_nothing_more() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let lab = waf_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: juice_waf::STEP };
    expect_agent(&api, true);
    for _ in [IDENTITY, USER] {
        api.expect(Method::Get, ROLES_ON_POLICY, 200, json!({ "value": [] })).expect(Method::Put, GRANT_ON_POLICY, 201, json!({}));
    }
    let message = juice_waf::grant_agent(&ctx, &juice_waf::FrontDoor::open_to("abc123", &ctx.lab.subscription_id)[0]).await.unwrap();
    assert_eq!(message, "Perception's Web App Risk Reduction Agent may now change WAF policy e7labjuicewaf (Network Contributor on that policy only, for its identity and its agent user).");
    let recorded = recorded_grants(&journal);
    assert_eq!(recorded.iter().map(|(label, _)| label.as_str()).collect::<Vec<_>>(), [IDENTITY_LABEL, USER_LABEL]);
    assert_ne!(recorded[0].1, recorded[1].1, "two grants, two records");

    // Again: the lab's own grants are there, under their names.
    expect_agent(&api, true);
    for principal in [IDENTITY, USER] {
        api.expect(Method::Get, &lab_grant(principal), 200, json!({ "properties": { "principalId": principal } }));
    }
    let message = juice_waf::grant_agent(&ctx, &juice_waf::FrontDoor::open_to("abc123", &ctx.lab.subscription_id)[0]).await.unwrap();
    assert_eq!(message, "Perception's Web App Risk Reduction Agent may change WAF policy e7labjuicewaf.");
    assert_eq!(written_grants(&api).len(), 2, "nothing written again");
    assert_eq!(recorded_grants(&journal), recorded, "nothing recorded twice");
}

/// An agent with no agent user yet: its identity gets the role and the
/// message says that the agent user's access waits. Once the agent has one,
/// the plan lists the change and the next run adds that grant alone.
#[tokio::test]
async fn the_agent_users_access_waits_until_the_agent_has_one() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let lab = waf_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: juice_waf::STEP };
    expect_agent(&api, false);
    api.expect(Method::Get, ROLES_ON_POLICY, 200, json!({ "value": [] })).expect(Method::Put, GRANT_ON_POLICY, 201, json!({}));
    let message = juice_waf::grant_agent(&ctx, &juice_waf::FrontDoor::open_to("abc123", &ctx.lab.subscription_id)[0]).await.unwrap();
    assert_eq!(
        message,
        "Perception's Web App Risk Reduction Agent has no agent user yet, so only its identity has Network Contributor on WAF policy e7labjuicewaf. Perception signs in to Azure as the agent user: once the agent has one, choose Continue hydrating to give it the same access."
    );
    let granted = written_grants(&api);
    assert_eq!(granted.len(), 1, "{granted:?}");
    assert_eq!(granted[0].1["properties"]["principalId"], IDENTITY);
    assert_eq!(recorded_grants(&journal).iter().map(|(label, _)| label.as_str()).collect::<Vec<_>>(), [IDENTITY_LABEL]);

    // Later the agent has its agent user: only that grant is still to make.
    expect_agent(&api, true);
    api.expect(Method::Get, &lab_grant(IDENTITY), 200, json!({ "properties": { "principalId": IDENTITY } }))
        .expect(Method::Get, ROLES_ON_POLICY, 200, json!({ "value": [] }))
        // Azure may not take the type "User" for an agent user: without a type it works it out.
        .expect(Method::Put, GRANT_ON_POLICY, 400, json!({ "error": { "code": "InvalidPrincipalType", "message": "The principalType User does not match the principal." } }))
        .expect(Method::Put, GRANT_ON_POLICY, 201, json!({}));
    let message = juice_waf::grant_agent(&ctx, &juice_waf::FrontDoor::open_to("abc123", &ctx.lab.subscription_id)[0]).await.unwrap();
    assert!(message.contains("may now change WAF policy e7labjuicewaf") && message.contains("for its identity and its agent user"), "{message}");
    let granted = written_grants(&api);
    assert_eq!(granted.len(), 3, "{granted:?}");
    assert!(granted[1].0.contains(&lab_grant(USER)) && granted[1].0 == granted[2].0, "{granted:?}");
    assert_eq!((&granted[1].1["properties"]["principalId"], &granted[1].1["properties"]["principalType"]), (&json!(USER), &json!("User")));
    assert_eq!(granted[2].1["properties"]["principalId"], USER);
    assert!(granted[2].1["properties"].get("principalType").is_none(), "{granted:?}");
    let recorded = recorded_grants(&journal);
    assert_eq!(recorded.iter().map(|(label, _)| label.as_str()).collect::<Vec<_>>(), [IDENTITY_LABEL, USER_LABEL]);
    assert_eq!(recorded[1].1, granted[2].0);
}

/// A grant Azure definitely refused is not on the lab's record; one whose
/// answer was lost stays there, once, however often the step runs again.
#[tokio::test]
async fn a_refused_grant_is_not_recorded_and_a_lost_answer_is_recorded_once() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let lab = waf_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: juice_waf::STEP };
    let identity_holds_it = |api: &FakeApi| {
        expect_agent(api, true);
        api.expect(Method::Get, &lab_grant(IDENTITY), 200, json!({ "properties": { "principalId": IDENTITY } })).expect(Method::Get, ROLES_ON_POLICY, 200, json!({ "value": [] }));
    };
    // Refused: nothing was made, so nothing stays on the record.
    identity_holds_it(&api);
    api.expect(Method::Put, GRANT_ON_POLICY, 403, json!({ "error": { "code": "AuthorizationFailed", "message": "The client does not have authorization to perform action 'Microsoft.Authorization/roleAssignments/write'." } }));
    let refused = juice_waf::grant_agent(&ctx, &juice_waf::FrontDoor::open_to("abc123", &ctx.lab.subscription_id)[0]).await.unwrap_err();
    assert!(refused.starts_with(&format!("Could not grant {USER_LABEL}: ")), "{refused}");
    assert!(recorded_grants(&journal).is_empty(), "{:?}", recorded_grants(&journal));
    // The answer was lost: Azure may have made it, so the record stays.
    for _ in 0..2 {
        identity_holds_it(&api);
        api.expect(Method::Put, GRANT_ON_POLICY, 503, json!({ "error": { "code": "ServiceUnavailable", "message": "Try again." } }));
        assert!(juice_waf::grant_agent(&ctx, &juice_waf::FrontDoor::open_to("abc123", &ctx.lab.subscription_id)[0]).await.is_err());
        assert_eq!(recorded_grants(&journal).iter().map(|(label, _)| label.as_str()).collect::<Vec<_>>(), [USER_LABEL], "once");
    }
}

/// What the plan reads of a Juice Shop behind WAF that is all built.
fn built() -> ScriptedReads {
    let api = FakeApi::lenient();
    api.expect(Method::Get, APP, 200, running_app())
        .expect(Method::Get, POLICY, 200, json!({ "id": "/waf", "sku": { "name": "Standard_AzureFrontDoor" }, "properties": { "provisioningState": "Succeeded", "policySettings": { "mode": "Detection" }, "customRules": { "rules": [] } } }));
    let api = ScriptedReads::new(api);
    for part in [PROFILE, ENDPOINT, GROUP, ORIGIN, DOMAIN, ROUTE, LINK] {
        api.written.lock().unwrap().push(part.to_owned());
    }
    api
}

/// A lab built when only the agent's identity got the role: the plan lists
/// the agent user's grant as still to do, so Continue hydrating runs the
/// step again and adds it. With both grants there is nothing to do; a grant
/// like the lab's, made by another lab, counts for the principal that holds it.
#[tokio::test]
async fn the_plan_lists_the_agent_users_access_while_only_the_identity_has_it() {
    let journal = Journal::in_memory().unwrap();
    let lab = waf_lab();
    let network_contributor = json!({ "properties": { "roleDefinitionId": format!("/subscriptions/22222222-2222-2222-2222-222222222222/providers/Microsoft.Authorization/roleDefinitions/{}", juice_waf::NETWORK_CONTRIBUTOR) } });
    let inspect = |api: ScriptedReads| {
        let (lab, journal) = (&lab, &journal);
        async move { JuiceWaf.inspect(&StepCtx { lab, api: &api, journal, step_id: juice_waf::STEP }).await.unwrap() }
    };
    let for_user = "Let the agent user of Perception's Web App Risk Reduction Agent change WAF policy e7labjuicewaf, as Perception signs in to Azure as the agent user (Network Contributor on that policy only)";

    // Only the identity holds it (the lab's own grant): the agent user's is to do, and nothing else.
    let api = built();
    expect_agent(&api.inner, true);
    api.inner.expect(Method::Get, &lab_grant(IDENTITY), 200, json!({ "properties": { "principalId": IDENTITY } })).expect(Method::Get, ROLES_ON_POLICY, 200, json!({ "value": [] }));
    assert_eq!(inspect(api).await, Inspection::Needed { changes: vec![for_user.to_owned()] });

    // The identity holds one like it, made by another lab under its own name: still only the agent user's.
    let api = built();
    expect_agent(&api.inner, true);
    api.inner.expect(Method::Get, ROLES_ON_POLICY, 200, json!({ "value": [network_contributor.clone()] })).expect(Method::Get, ROLES_ON_POLICY, 200, json!({ "value": [] }));
    assert_eq!(inspect(api).await, Inspection::Needed { changes: vec![for_user.to_owned()] });

    // Neither holds it.
    let api = built();
    expect_agent(&api.inner, true);
    api.inner.expect(Method::Get, ROLES_ON_POLICY, 200, json!({ "value": [] })).expect(Method::Get, ROLES_ON_POLICY, 200, json!({ "value": [] }));
    assert_eq!(
        inspect(api).await,
        Inspection::Needed { changes: vec!["Let Perception's Web App Risk Reduction Agent change WAF policy e7labjuicewaf: its identity and its agent user get Network Contributor on that policy only".to_owned()] }
    );

    // Both hold it, the agent user through another lab's grant: nothing to do.
    let api = built();
    expect_agent(&api.inner, true);
    api.inner.expect(Method::Get, &lab_grant(IDENTITY), 200, json!({ "properties": { "principalId": IDENTITY } })).expect(Method::Get, ROLES_ON_POLICY, 200, json!({ "value": [network_contributor] }));
    assert!(matches!(inspect(api).await, Inspection::Done { .. }));

    // No agent user yet and the identity holds it: nothing to do until the agent has one.
    let api = built();
    expect_agent(&api.inner, false);
    api.inner.expect(Method::Get, &lab_grant(IDENTITY), 200, json!({ "properties": { "principalId": IDENTITY } }));
    assert!(matches!(inspect(api).await, Inspection::Done { .. }));

    // No agent user yet and the identity lacks it: the identity's grant is to do.
    let api = built();
    expect_agent(&api.inner, false);
    api.inner.expect(Method::Get, ROLES_ON_POLICY, 200, json!({ "value": [] }));
    assert_eq!(
        inspect(api).await,
        Inspection::Needed { changes: vec!["Let Perception's Web App Risk Reduction Agent change WAF policy e7labjuicewaf: Network Contributor on that policy only".to_owned()] }
    );
}

/// A lab built when only the agent's identity got the role: the run that
/// adds the agent user's grant starts no charge, so the command line's cost
/// check lets it through, as the window's does. A change that builds
/// something billable again states its price, and that one is asked about.
#[tokio::test]
async fn adding_the_agent_users_access_to_a_built_lab_starts_no_cost() {
    let journal = Journal::in_memory().unwrap();
    let lab = waf_lab();
    journal.set_step("abc123", juice_waf::STEP, StepState::Done, "Verified.").unwrap();
    journal.set_output("abc123", juice_waf::TIER_KEY, "standard").unwrap();
    let steps: Vec<Box<dyn Step>> = vec![Box::new(JuiceWaf)];
    let title = JuiceWaf.info().title;

    // Only the identity holds the role: the step is to run again, at no new cost.
    let api = built();
    expect_agent(&api.inner, true);
    api.inner.expect(Method::Get, &lab_grant(IDENTITY), 200, json!({ "properties": { "principalId": IDENTITY } })).expect(Method::Get, ROLES_ON_POLICY, 200, json!({ "value": [] }));
    let planned = plan(&lab, &api, &journal, &steps).await.unwrap();
    assert_eq!(planned[0].state, StepState::Pending);
    assert!(matches!(&planned[0].inspection, Inspection::Needed { changes } if changes.len() == 1 && changes[0].starts_with("Let the agent user of Perception's")), "{:?}", planned[0].inspection);
    assert!(planned[0].message.starts_with("Changed since it was built: Let the agent user of Perception's"), "{}", planned[0].message);
    assert_eq!(planned[0].info.est_monthly_usd, 47, "the price it was built at is still shown beside the step");
    assert!(remaining_cost(&planned, &[]).is_empty(), "{:?}", remaining_cost(&planned, &[]));
    assert!(remaining_cost(&planned, &[juice_waf::STEP.to_owned()]).is_empty());
    assert!(change_summary(&planned).iter().all(|line| !line.contains("a month")), "{:?}", change_summary(&planned));

    // The same lab with Premium chosen since: Front Door is made again, and its price is asked about.
    let mut premium = waf_lab();
    premium.options.juice_waf_tier = "premium".into();
    let api = built();
    expect_agent(&api.inner, true);
    api.inner.expect(Method::Get, &lab_grant(IDENTITY), 200, json!({ "properties": { "principalId": IDENTITY } })).expect(Method::Get, ROLES_ON_POLICY, 200, json!({ "value": [] }));
    let planned = plan(&premium, &api, &journal, &steps).await.unwrap();
    assert!(planned[0].message.starts_with("Changed since it was built"), "{}", planned[0].message);
    assert_eq!(remaining_cost(&planned, &[]), vec![(title.to_owned(), 342)]);

    // Never built: the whole step is still to build, and counts.
    let journal = Journal::in_memory().unwrap();
    let api = ScriptedReads::new(FakeApi::lenient());
    api.inner.expect(Method::Get, APP, 404, json!(null)).expect(Method::Get, POLICY, 404, json!(null));
    let planned = plan(&lab, &api, &journal, &steps).await.unwrap();
    assert_eq!(remaining_cost(&planned, &[]), vec![(title.to_owned(), 47)]);
}

/// Two agent identities carry the agent's name (a colleague's look-alike,
/// or a switched-off leftover): the app cannot tell which one is
/// Perception's, so neither it nor its agent user gets to write the WAF
/// policy, as the step that gives the agents their other access holds back
/// too. The result says so, the plan lists nothing it could not do, and
/// once one identity carries the name the access is given.
#[tokio::test]
async fn an_agent_whose_name_two_identities_carry_gets_no_access_to_the_policy() {
    let journal = Journal::in_memory().unwrap();
    let lab = waf_lab();
    let waits = "More than one agent identity carries the name Web App Risk Reduction Agent, so the app grants nothing on WAF policy e7labjuicewaf until it is clear which one is Perception's. In Entra ID > Agent identities, rename the other one or ask its owner to, then choose Continue hydrating.";
    let expect_two = |api: &FakeApi, other_enabled: bool| {
        api.expect(
            Method::Get,
            "microsoft.graph.agentIdentity",
            200,
            json!({ "value": [
                { "id": "sp-risk-web-2", "displayName": "Web App Risk Reduction Agent", "accountEnabled": other_enabled },
                { "id": IDENTITY, "displayName": "Web App Risk Reduction Agent", "accountEnabled": true }
            ] }),
        )
        .expect(
            Method::Get,
            "microsoft.graph.agentUser",
            200,
            json!({ "value": [
                { "id": "user-risk-web-2", "displayName": "Web App Risk Reduction Agent", "accountEnabled": true, "identityParentId": "sp-risk-web-2" },
                { "id": USER, "displayName": "Web App Risk Reduction Agent", "accountEnabled": true, "identityParentId": IDENTITY }
            ] }),
        );
    };
    for other_enabled in [true, false] {
        let api = FakeApi::lenient();
        let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: juice_waf::STEP };
        expect_two(&api, other_enabled);
        assert_eq!(juice_waf::grant_agent(&ctx, &juice_waf::FrontDoor::open_to("abc123", &ctx.lab.subscription_id)[0]).await.unwrap(), waits);
        assert!(written_grants(&api).is_empty(), "{:?}", written_grants(&api));
        assert!(api.calls.lock().unwrap().iter().all(|(_, url, _)| !url.contains("roleAssignments")), "no role is read or written for either identity");
        assert!(recorded_grants(&journal).is_empty(), "{:?}", recorded_grants(&journal));

        // The plan of a lab that is built: nothing a run could do about the agent.
        let api = built();
        expect_two(&api.inner, other_enabled);
        let inspection = JuiceWaf.inspect(&StepCtx { lab: &lab, api: &api, journal: &journal, step_id: juice_waf::STEP }).await.unwrap();
        assert!(matches!(inspection, Inspection::Done { .. }), "{inspection:?}");
        assert!(api.inner.calls.lock().unwrap().iter().all(|(_, url, _)| !url.contains("roleAssignments")));
    }

    // The other identity was renamed: the plan lists the access, and the run gives it to Perception's own.
    let api = built();
    expect_agent(&api.inner, true);
    api.inner.expect(Method::Get, ROLES_ON_POLICY, 200, json!({ "value": [] })).expect(Method::Get, ROLES_ON_POLICY, 200, json!({ "value": [] }));
    let inspection = JuiceWaf.inspect(&StepCtx { lab: &lab, api: &api, journal: &journal, step_id: juice_waf::STEP }).await.unwrap();
    assert!(matches!(&inspection, Inspection::Needed { changes } if changes.len() == 1 && changes[0].starts_with("Let Perception's Web App Risk Reduction Agent change WAF policy e7labjuicewaf")), "{inspection:?}");
    let api = FakeApi::lenient();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: juice_waf::STEP };
    expect_agent(&api, true);
    for _ in [IDENTITY, USER] {
        api.expect(Method::Get, ROLES_ON_POLICY, 200, json!({ "value": [] })).expect(Method::Put, GRANT_ON_POLICY, 201, json!({}));
    }
    juice_waf::grant_agent(&ctx, &juice_waf::FrontDoor::open_to("abc123", &ctx.lab.subscription_id)[0]).await.unwrap();
    let granted: Vec<String> = written_grants(&api).iter().map(|(_, body)| body["properties"]["principalId"].as_str().unwrap_or_default().to_owned()).collect();
    assert_eq!(granted, [IDENTITY, USER]);
}

/// A grant like the lab's, made by another lab, counts for the principal
/// that holds it and for no other: the run gives the role only to the one
/// that lacks it.
#[tokio::test]
async fn another_labs_grant_counts_for_the_principal_that_holds_it() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let lab = waf_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: juice_waf::STEP };
    let network_contributor = json!({ "properties": { "roleDefinitionId": format!("/subscriptions/22222222-2222-2222-2222-222222222222/providers/Microsoft.Authorization/roleDefinitions/{}", juice_waf::NETWORK_CONTRIBUTOR) } });
    expect_agent(&api, true);
    // The identity's roles on the policy, then the agent user's.
    api.expect(Method::Get, ROLES_ON_POLICY, 200, json!({ "value": [] }))
        .expect(Method::Put, GRANT_ON_POLICY, 201, json!({}))
        .expect(Method::Get, ROLES_ON_POLICY, 200, json!({ "value": [network_contributor] }));
    juice_waf::grant_agent(&ctx, &juice_waf::FrontDoor::open_to("abc123", &ctx.lab.subscription_id)[0]).await.unwrap();
    let lists: Vec<String> = api.calls.lock().unwrap().iter().filter(|(m, url, _)| *m == Method::Get && url.contains(ROLES_ON_POLICY)).map(|(_, url, _)| url.clone()).collect();
    assert!(lists.len() == 2 && lists[0].contains(&format!("principalId%20eq%20'{IDENTITY}'")) && lists[1].contains(&format!("principalId%20eq%20'{USER}'")), "{lists:?}");
    let granted = written_grants(&api);
    assert_eq!(granted.len(), 1, "{granted:?}");
    assert_eq!(granted[0].1["properties"]["principalId"], IDENTITY);
    assert_eq!(recorded_grants(&journal).iter().map(|(label, _)| label.as_str()).collect::<Vec<_>>(), [IDENTITY_LABEL], "another lab's grant is not this lab's to remove");
}

/// Dehydrate removes both grants with Front Door, and lists both by name
/// when you keep it.
#[tokio::test]
async fn dehydrate_handles_the_identitys_grant_and_the_agent_users_grant_alike() {
    let policy = format!("{BASE}resourceGroups/rg-e7lab-juice-waf/providers/Microsoft.Network/FrontDoorWebApplicationFirewallPolicies/e7labjuicewaf/providers/Microsoft.Authorization/");
    let record = |journal: &Journal| {
        journal.record("abc123", HOME_STEP, &Change::Created { label: juice_waf::FrontDoor::open_to("abc123", "")[0].label(), delete_url: format!("{BASE}resourceGroups/rg-e7lab-juice-waf?api-version=2021-04-01"), purge_url: None }).unwrap();
        for (label, principal) in [(IDENTITY_LABEL, IDENTITY), (USER_LABEL, USER)] {
            journal.record("abc123", HOME_STEP, &Change::Created { label: label.into(), delete_url: format!("{policy}{}api-version=2022-04-01", lab_grant(principal)), purge_url: None }).unwrap();
        }
    };
    // What Dehydrate asks about: one item, Front Door with both grants.
    let journal = Journal::in_memory().unwrap();
    record(&journal);
    let items = tenant_wide_items(&journal, "abc123", &steps::catalog()).unwrap();
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0].changes, vec![juice_waf::FrontDoor::open_to("abc123", "")[0].label(), IDENTITY_LABEL.to_owned(), USER_LABEL.to_owned()]);
    // Removed: both grants and the group are deleted, and nothing stays on the record.
    let api = FakeApi::lenient();
    dehydrate(&waf_lab(), &api, &journal, &[], |_| {}).await.unwrap();
    for principal in [IDENTITY, USER] {
        assert_eq!(api.calls_matching(Method::Delete, &lab_grant(principal)).len(), 1, "{principal}");
    }
    assert_eq!(api.calls_matching(Method::Delete, RG).len(), 1);
    assert!(journal.open_entries("abc123").unwrap().is_empty());
    // Kept: both stay, each said under its own name.
    let journal = Journal::in_memory().unwrap();
    record(&journal);
    let api = FakeApi::lenient();
    let report = dehydrate(&waf_lab(), &api, &journal, &[HOME_STEP.to_owned()], |_| {}).await.unwrap();
    assert!(api.calls_matching(Method::Delete, "roleAssignments/").is_empty() && api.calls_matching(Method::Delete, RG).is_empty());
    for label in [IDENTITY_LABEL, USER_LABEL] {
        assert_eq!(report.residuals.iter().filter(|r| r.label == label && r.reason == juice_waf::HOME_KEPT).count(), 1, "{label}: {:?}", report.residuals);
    }
    assert_eq!(recorded_grants(&journal).len(), 2);
}

/// Before the first Hydrate every step waits for an earlier one: the price
/// the person accepts is the chosen tier's all the same.
#[tokio::test]
async fn the_chosen_tiers_price_is_asked_about_before_the_first_run() {
    let mut premium = waf_lab();
    premium.options.juice_waf_tier = "premium".into();
    let planned = plan(&premium, &FakeApi::lenient(), &Journal::in_memory().unwrap(), &steps::catalog()).await.unwrap();
    let step = planned.iter().find(|p| p.info.id == juice_waf::STEP).unwrap();
    assert!(matches!(&step.inspection, Inspection::Needed { changes } if changes[0].starts_with("Runs after") && changes[1].starts_with("Cost: about US$342")), "{:?}", step.inspection);
    assert_eq!(step.info.est_monthly_usd, 342);
    assert!(remaining_cost(&planned, &[]).contains(&(step.info.title.to_owned(), 342)), "{:?}", remaining_cost(&planned, &[]));
}

/// The record says built, Azure has it no more: the window's reset does not
/// build it all again without its price; it says to continue, and the step
/// is to do again.
#[tokio::test]
async fn a_reset_of_what_azure_no_longer_has_asks_to_continue_hydrating() {
    let reset = crate::commands::scenarios::reset_target_there;
    let front_door = |tier: &str| json!({ "sku": { "name": format!("{tier}_AzureFrontDoor") } });
    let answers = |found: &[(&str, serde_json::Value)]| {
        let api = FakeApi::lenient();
        for (part, body) in found {
            api.expect(Method::Get, part, 200, body.clone());
        }
        api
    };
    let whole = [(PROFILE, front_door("Standard")), (POLICY, front_door("Standard")), (APP, running_app())];
    for (action, step, there, gone) in [
        ("waf-reset", juice_waf::STEP, answers(&whole), vec![answers(&whole[1..]), answers(&whole[..2])]),
        ("reset", scenarios::CLOUD_STEP, answers(&[("resourceGroups/rg-", json!({ "id": "/x" }))]), vec![answers(&[])]),
    ] {
        let journal = Journal::in_memory().unwrap();
        journal.set_step("abc123", step, StepState::Done, "Verified.").unwrap();
        reset(&there, &journal, &waf_lab(), action).await.unwrap();
        for api in gone {
            journal.set_step("abc123", step, StepState::Done, "Verified.").unwrap();
            let said = reset(&api, &journal, &waf_lab(), action).await.unwrap_err();
            assert!(said.contains("Choose Continue hydrating") && said.contains("monthly cost first"), "{said}");
            assert_eq!(journal.step_state("abc123", step).unwrap(), StepState::Pending, "{action}");
        }
    }
    // The other tier chosen since, not hydrated yet: a reset would make
    // Front Door again. The step stays built, and still bills as it did.
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", juice_waf::STEP, StepState::Done, "Verified.").unwrap();
    let mut premium = waf_lab();
    premium.options.juice_waf_tier = "premium".into();
    let said = reset(&answers(&whole), &journal, &premium, "waf-reset").await.unwrap_err();
    assert!(said.starts_with("Lab options asks for the other Azure Front Door tier"), "{said}");
    assert_eq!(journal.step_state("abc123", juice_waf::STEP).unwrap(), StepState::Done);
}

/// The tier of a Front Door this computer finds is noted, so its price is
/// the right one; one that cannot be read leaves what was noted.
#[tokio::test]
async fn the_tier_of_a_front_door_found_in_azure_is_noted() {
    let journal = Journal::in_memory().unwrap();
    let door = juice_waf::FrontDoor::of(&FakeApi::lenient(), &waf_lab()).await.unwrap();
    let api = FakeApi::lenient();
    api.expect(Method::Get, "profiles/", 200, json!({ "sku": { "name": "Premium_AzureFrontDoor" } }));
    juice_waf::note_tier(&api, &journal, "abc123", &door).await.unwrap();
    assert_eq!(journal.output("abc123", juice_waf::TIER_KEY).unwrap().as_deref(), Some("premium"));
    juice_waf::note_tier(&FakeApi::lenient(), &journal, "abc123", &door).await.unwrap();
    assert_eq!(journal.output("abc123", juice_waf::TIER_KEY).unwrap().as_deref(), Some("premium"));
}
