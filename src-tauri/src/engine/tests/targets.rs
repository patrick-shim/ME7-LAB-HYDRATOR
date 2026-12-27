//! DVWA and WebGoat from end to end, against a small Azure that keeps what
//! it is given: their DNS zone, network, apps, Stop and Start, and Dehydrate.

use super::*;
use crate::api::{ApiError, ApiResponse};
use crate::engine::easm::{self, EasmDiscovery};
use crate::engine::{exposure, ownership};
use crate::engine::targets::{self, RunTarget, Target, TargetsDns, TargetsNetwork, DVWA, WEBGOAT};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Mutex;

/// Keeps each resource by its address without api-version, as Azure does.
#[derive(Default)]
struct Azure {
    kept: Mutex<BTreeMap<String, Value>>,
    /// Every write, in order: "PUT <last two parts of the address>".
    writes: Mutex<Vec<String>>,
    /// Public registries that let Azure copy nothing now.
    refusing: Mutex<Vec<String>>,
}

impl Azure {
    fn find(&self, end: &str) -> Option<Value> {
        self.kept.lock().unwrap().iter().find(|(at, _)| at.ends_with(end)).map(|(_, v)| v.clone())
    }
    fn change(&self, end: &str, change: impl FnOnce(&mut Value)) {
        let mut kept = self.kept.lock().unwrap();
        change(kept.iter_mut().find(|(at, _)| at.ends_with(end)).expect("there").1);
    }
    fn writes(&self) -> Vec<String> {
        std::mem::take(&mut *self.writes.lock().unwrap())
    }
}

#[async_trait::async_trait]
impl Api for Azure {
    async fn send(&self, method: Method, url: &str, body: Option<Value>) -> Result<ApiResponse, ApiError> {
        let at = url.split('?').next().unwrap().to_owned();
        let short = at.rsplit('/').take(2).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("/");
        let reply = |status, body| Ok(ApiResponse { status, body, ..Default::default() });
        if method != Method::Get {
            self.writes.lock().unwrap().push(format!("{} {short}", method.as_str()));
        }
        let mut kept = self.kept.lock().unwrap();
        match method {
            Method::Get if short == "operationResults/registries-1" => reply(429, json!({ "error": { "code": "InvalidParameters", "message": "An error occurred when getting manifest. StatusCode: 429, Reason: Too Many Requests" } })),
            Method::Get if short.ends_with("/assets") => reply(200, json!({ "value": [] })),
            Method::Get if short.starts_with("providers/") => reply(200, json!({ "registrationState": "Registered" })),
            Method::Get => kept.get(&at).map_or_else(|| reply(404, Value::Null), |v| reply(200, v.clone())),
            Method::Put => {
                let mut made = body.unwrap_or_default();
                made["id"] = json!(at.trim_start_matches("https://management.azure.com"));
                made["properties"]["provisioningState"] = json!("Succeeded");
                if short.starts_with("dnsZones/") {
                    made["properties"]["nameServers"] = json!(["ns1-01.azure-dns.com.", "ns2-01.azure-dns.net.", "ns3-01.azure-dns.org.", "ns4-01.azure-dns.info."]);
                }
                if short.starts_with("userAssignedIdentities/") {
                    made["properties"]["principalId"] = json!("principal-1");
                }
                if short.starts_with("containerApps/") {
                    made["properties"]["configuration"]["ingress"]["fqdn"] = json!(format!("{}.happy-sky.eastus2.azurecontainerapps.io", short.trim_start_matches("containerApps/")));
                    made["properties"]["customDomainVerificationId"] = json!("VERIFY");
                    made["properties"]["runningStatus"] = json!("Running");
                }
                kept.insert(at, made.clone());
                reply(200, made)
            }
            Method::Delete => {
                let had = kept.len();
                kept.retain(|k, _| *k != at && !k.starts_with(&format!("{at}/")));
                reply(if kept.len() < had { 200 } else { 404 }, Value::Null)
            }
            Method::Post if at.ends_with("/listCustomHostNameAnalysis") => reply(200, json!({ "customDomainVerificationTest": "Passed" })),
            Method::Post if at.ends_with("/stop") || at.ends_with("/start") => {
                let (app, action) = at.rsplit_once('/').unwrap();
                kept.get_mut(app).expect("there")["properties"]["runningStatus"] = json!(if action == "stop" { "Stopped" } else { "Running" });
                reply(200, Value::Null)
            }
            Method::Post if at.ends_with("/importImage") => {
                let from = body.unwrap()["source"]["registryUri"].as_str().unwrap().to_owned();
                if self.refusing.lock().unwrap().contains(&from) {
                    return Ok(ApiResponse { status: 202, body: Value::Null, follow: Some("https://management.azure.com/operationResults/registries-1".into()), ..Default::default() });
                }
                reply(200, Value::Null)
            }
            // Defender EASM runs a discovery group at most every 12 hours.
            Method::Post if at.ends_with(":run") => {
                let runs = format!("{}/runs", at.trim_end_matches(":run"));
                if kept.contains_key(&runs) {
                    return reply(429, json!({ "error": { "code": "TooManyRequests", "message": "Disco group 'x' was run 157 minutes ago. Please wait 563 more minutes." } }));
                }
                kept.insert(runs, json!({ "value": [{ "state": "completed", "submittedDate": "2026-12-25T10:00:00Z" }] }));
                reply(204, Value::Null)
            }
            _ => reply(200, Value::Null),
        }
    }
}

fn targets_lab() -> LabContext {
    let mut lab = lab();
    lab.lab_id = "261226-0930".into();
    lab.options.juice_shop = true;
    lab.options.juice_domain = "contoso.com".into();
    lab.options.juice_host = "juice".into();
    lab.options.dvwa = true;
    lab.options.webgoat = true;
    lab
}

async fn needed(step: &dyn Step, ctx: &StepCtx<'_>) -> Vec<String> {
    match step.inspect(ctx).await.unwrap() {
        Inspection::Needed { changes } => changes,
        other => panic!("{other:?}"),
    }
}

async fn done(step: &dyn Step, ctx: &StepCtx<'_>) -> String {
    match step.inspect(ctx).await.unwrap() {
        Inspection::Done { evidence } => evidence,
        other => panic!("{other:?}"),
    }
}

/// Builds the zone, the network and both apps, each step done after it.
async fn build(lab: &LabContext, api: &Azure, journal: &Journal) {
    let at = |step_id| StepCtx { lab, api, journal, step_id };
    TargetsDns.apply(&at(targets::DNS_STEP)).await.unwrap();
    TargetsNetwork.apply(&at(targets::NETWORK_STEP)).await.unwrap();
    for target in Target::all() {
        RunTarget(target).apply(&at(target.id)).await.unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn the_zone_is_made_once_and_you_add_its_name_servers() {
    let (lab, api, journal) = (targets_lab(), Azure::default(), Journal::in_memory().unwrap());
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: targets::DNS_STEP };
    assert!(needed(&TargetsDns, &ctx).await[0].contains("lab.contoso.com"));
    let ask = TargetsDns.apply(&ctx).await.unwrap();
    assert!(ask.starts_with("At your DNS provider, add 4 NS records, all with the name lab, one for each value: ns1-01.azure-dns.com, "), "{ask}");
    let rows = TargetsDns.records(&ctx).await.unwrap();
    assert_eq!(rows.len(), 4);
    assert!(rows.iter().all(|r| r.kind == "NS" && r.name == "lab" && r.fqdn == "lab.contoso.com" && r.required));
    assert!(api.find("lab.contoso.com/CAA/@").is_some(), "Azure's certificates are allowed for the name");
    // Asked again, the zone stays the one your NS records name.
    api.writes();
    TargetsDns.apply(&ctx).await.unwrap();
    assert_eq!(api.writes(), ["PUT CAA/@"]);
    assert_eq!(journal.open_entries(&lab.lab_id).unwrap().len(), 2, "the zone, and the records you add");
    // The tests ask no public DNS: what was seen before still holds.
    assert_eq!(needed(&TargetsDns, &ctx).await.len(), 4);
    TargetsDns.found_done(&ctx, "").await.unwrap();
    done(&TargetsDns, &ctx).await;
}

/// The card goes on by what is there: nothing before a run asked, then the
/// codes, then the records. A code pasted before the zone is there waits.
#[tokio::test(start_paused = true)]
async fn the_web_apps_ask_for_codes_then_records_once_a_run_asked() {
    use crate::engine::web_addresses::{self, Answer, Phase};
    let (mut lab, api, journal) = (targets_lab(), Azure::default(), Journal::in_memory().unwrap());
    let before = lab.options.clone();
    let found = web_addresses::read(&StepCtx { lab: &lab, api: &api, journal: &journal, step_id: targets::DNS_STEP }).await.unwrap();
    assert_eq!((found.phase, found.domain.as_str()), (Phase::Done, "contoso.com"), "no run asked yet");
    assert_eq!(found.hosts.iter().map(|h| (h.host.as_str(), h.kind)).collect::<Vec<_>>(), [("juice.contoso.com", "juice"), ("dvwa.lab.contoso.com", "dvwa"), ("webgoat.lab.contoso.com", "webgoat")]);
    assert_eq!(found.groups.iter().map(|g| (g.step, g.ready)).collect::<Vec<_>>(), [("juice-dns", false), (targets::DNS_STEP, false)]);

    lab.options = ownership::with_token(&lab.options, "dvwa.lab.contoso.com", "code-1").unwrap();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: targets::DNS_STEP };
    web_addresses::write_new_codes(&ctx, &before).await.unwrap();
    assert!(api.writes().is_empty(), "there is no zone to write into yet");
    TargetsDns.apply(&ctx).await.unwrap();
    let found = web_addresses::read(&ctx).await.unwrap();
    assert_eq!(found.phase, Phase::Codes);
    assert!(found.groups[1].ready && !found.groups[1].done && found.groups[1].records.len() == 4);
    api.writes();
    web_addresses::write_new_codes(&ctx, &before).await.unwrap();
    assert_eq!(api.writes(), ["PUT TXT/_msft-verify.dvwa"], "only the new one");
    web_addresses::write_new_codes(&ctx, &lab.options).await.unwrap();
    assert!(api.writes().is_empty(), "the run started with it");

    web_addresses::answer(&journal, &lab.lab_id, &lab.options, Answer::Skip).unwrap();
    assert_eq!(web_addresses::read(&ctx).await.unwrap().phase, Phase::Dns);
}

#[tokio::test(start_paused = true)]
async fn the_apps_are_built_behind_their_rules_and_connected() {
    let (mut lab, api, journal) = (targets_lab(), Azure::default(), Journal::in_memory().unwrap());
    build(&lab, &api, &journal).await;
    let writes = api.writes();
    let place = |what: &str| writes.iter().position(|w| w.contains(what)).unwrap_or_else(|| panic!("{what} in {writes:?}"));
    assert!(place("networkSecurityGroups/") < place("virtualNetworks/") && place("virtualNetworks/") < place("managedEnvironments/"), "never a network without its rules");
    assert!(place("managedEnvironments/") < place("importImage") && place("importImage") < place("containerApps/"));
    assert_eq!(writes.iter().filter(|w| w.contains("importImage")).count(), 3, "DVWA, its database and WebGoat");
    let at = |step_id| StepCtx { lab: &lab, api: &api, journal: &journal, step_id };
    assert!(done(&TargetsNetwork, &at(targets::NETWORK_STEP)).await.contains("rg-me7lab-261226-0930-targets blocks connections out"));
    for target in Target::all() {
        assert!(done(&RunTarget(target), &at(target.id)).await.starts_with(&format!("In Azure, {}.lab.contoso.com is connected to", target.id)));
        let app = api.find(&target.app_name(&lab.lab_id)).unwrap();
        assert_eq!(app["properties"]["configuration"]["ingress"]["customDomains"][0]["bindingType"], "SniEnabled");
    }
    // Nothing is written when nothing is missing.
    assert!(api.writes().is_empty());

    // A token pasted later: only its record is written, the app is not.
    lab.options.dvwa_token = "token-1".into();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "dvwa" };
    assert_eq!(needed(&RunTarget(&DVWA), &ctx).await, ["Write the DNS records of dvwa.lab.contoso.com in the lab's own DNS zone"]);
    RunTarget(&DVWA).apply(&ctx).await.unwrap();
    assert_eq!(api.writes(), ["PUT TXT/_msft-verify.dvwa"]);
    done(&RunTarget(&DVWA), &ctx).await;

    // The page writes it without a Hydrate, and Hydrate then has nothing left to do.
    let options = ownership::with_token(&lab.options, "webgoat.lab.contoso.com", "token-2").unwrap();
    lab.options = options;
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "webgoat" };
    let proven = ownership::prove(&ctx, "webgoat.lab.contoso.com").await.unwrap();
    assert!(proven.ready && proven.message.contains("choose Verify for webgoat.lab.contoso.com"), "{}", proven.message);
    assert_eq!(api.writes(), ["PUT TXT/_msft-verify.webgoat"]);
    done(&RunTarget(&WEBGOAT), &ctx).await;

    // An address for call backs: only the rules change.
    lab.options.targets_callback = "20.1.2.3".into();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: targets::NETWORK_STEP };
    assert!(needed(&TargetsNetwork, &ctx).await[0].starts_with("Set the rules"));
    TargetsNetwork.apply(&ctx).await.unwrap();
    assert_eq!(api.writes(), ["PUT networkSecurityGroups/nsg-me7lab-261226-0930-targets"]);
    assert!(done(&TargetsNetwork, &ctx).await.ends_with("start them and to 20.1.2.3."));
}

/// Web app attack and defense takes the address of another pen test tool
/// without a Hydrate; before the network is there, Hydrate builds it so.
#[tokio::test(start_paused = true)]
async fn a_pen_test_tool_is_let_in_at_once_and_shut_out_again() {
    let (mut lab, api, journal) = (targets_lab(), Azure::default(), Journal::in_memory().unwrap());
    lab.options.targets_callback = "20.1.2.3".into();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: targets::NETWORK_STEP };
    assert!(targets::let_tool_in(&ctx).await.unwrap().starts_with("Saved: Hydrate lets"));
    assert!(api.writes().is_empty());
    lab.options.targets_callback.clear();
    build(&lab, &api, &journal).await;
    api.writes();
    for (address, said) in [("20.1.2.3", "may now connect to 20.1.2.3"), ("", "may connect to nobody now")] {
        lab.options.targets_callback = address.into();
        let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: targets::NETWORK_STEP };
        assert!(targets::let_tool_in(&ctx).await.unwrap().contains(said));
        assert_eq!(api.writes(), ["PUT networkSecurityGroups/nsg-me7lab-261226-0930-targets"]);
        assert!(done(&TargetsNetwork, &ctx).await.contains(if address.is_empty() { "blocks connections out" } else { "20.1.2.3" }));
        targets::let_tool_in(&ctx).await.unwrap();
        assert!(api.writes().is_empty(), "nothing is written twice");
    }
}

/// Seen 2026-12-25: Amazon's registry refused Azure's copy of MariaDB with
/// 429 Too Many Requests, and DVWA was not built.
#[tokio::test(start_paused = true)]
async fn an_image_one_registry_refuses_is_copied_from_the_next() {
    let (lab, api, journal) = (targets_lab(), Azure::default(), Journal::in_memory().unwrap());
    *api.refusing.lock().unwrap() = vec!["mirror.gcr.io".into(), "public.ecr.aws".into()];
    build(&lab, &api, &journal).await;
    assert_eq!(api.writes().iter().filter(|w| w.contains("importImage")).count(), 5, "DVWA, its database at the third try, and WebGoat");

    let (api, journal) = (Azure::default(), Journal::in_memory().unwrap());
    let at = |step_id| StepCtx { lab: &lab, api: &api, journal: &journal, step_id };
    TargetsDns.apply(&at(targets::DNS_STEP)).await.unwrap();
    TargetsNetwork.apply(&at(targets::NETWORK_STEP)).await.unwrap();
    *api.refusing.lock().unwrap() = vec!["mirror.gcr.io".into(), "docker.io".into()];
    let said = RunTarget(&WEBGOAT).apply(&at("webgoat")).await.unwrap_err();
    assert!(said.contains("wait an hour, then choose Continue hydrating") && said.contains("docker.io: ") && said.contains("mirror.gcr.io: ") && !said.contains("this tenant"), "{said}");
}

/// Seen 2026-12-25: EASM ran the lab's one discovery group before the apps
/// were up, and then took no other run of it for 12 hours.
#[tokio::test(start_paused = true)]
async fn easm_looks_for_the_apps_once_both_are_up() {
    let (mut lab, api, journal) = (targets_lab(), Azure::default(), Journal::in_memory().unwrap());
    lab.options.easm = true;
    let at = |step_id| StepCtx { lab: &lab, api: &api, journal: &journal, step_id };
    let ctx = at(easm::DISCOVERY_STEP);
    ctx.set_output(easm::ENDPOINT_KEY, "https://eastus.easm.defender.microsoft.com").unwrap();
    let groups = || api.writes().into_iter().filter(|w| w.contains("discoGroups")).collect::<Vec<_>>();
    // The apps are not there yet: only Juice Shop is looked for.
    assert_eq!(needed(&EasmDiscovery, &ctx).await, ["Start a discovery from juice.contoso.com, again every week"]);
    let said = EasmDiscovery.apply(&ctx).await.unwrap();
    assert!(said.contains("started from juice.contoso.com."), "{said}");
    assert_eq!(groups(), ["PUT discoGroups/me7lab-261226-0930", "POST discoGroups/me7lab-261226-0930:run"]);
    done(&EasmDiscovery, &ctx).await;

    // The first app alone starts nothing; the second one starts the search for both.
    TargetsDns.apply(&at(targets::DNS_STEP)).await.unwrap();
    TargetsNetwork.apply(&at(targets::NETWORK_STEP)).await.unwrap();
    RunTarget(&DVWA).apply(&at("dvwa")).await.unwrap();
    assert!(groups().is_empty());
    RunTarget(&WEBGOAT).apply(&at("webgoat")).await.unwrap();
    assert_eq!(groups(), ["PUT discoGroups/me7lab-261226-0930-targets", "POST discoGroups/me7lab-261226-0930-targets:run"]);
    let group = api.find("me7lab-261226-0930-targets").unwrap();
    assert_eq!(group["seeds"], json!([{ "kind": "host", "name": "lab.contoso.com" }]), "the name they are under, not their hosts");
    done(&EasmDiscovery, &ctx).await;

    // Asked again too soon: when it can run is said, and no step fails.
    let refused = easm::run(&api, &lab, "https://eastus.easm.defender.microsoft.com").await.unwrap_err();
    assert!(refused.starts_with("Defender EASM runs the same discovery at most every 12 hours"), "{refused}");
    lab.options.juice_waf = true;
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: easm::DISCOVERY_STEP };
    let said = EasmDiscovery.apply(&ctx).await.unwrap();
    assert!(said.contains("juice.contoso.com and juice-waf.contoso.com from now on") && !said.contains("429"), "{said}");
    done(&EasmDiscovery, &ctx).await;
}

#[tokio::test(start_paused = true)]
async fn an_app_you_stop_stays_stopped_and_gets_no_pen_test() {
    let (lab, api, journal) = (targets_lab(), Azure::default(), Journal::in_memory().unwrap());
    build(&lab, &api, &journal).await;
    let said = targets::stop_or_start(&api, &lab, "DVWA.lab.contoso.com", false).await.unwrap();
    assert!(said.starts_with("DVWA is stopping"), "{said}");
    assert_eq!(stopped(&api, &lab).await, ["dvwa.lab.contoso.com"]);
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "dvwa" };
    assert!(done(&RunTarget(&DVWA), &ctx).await.contains("is stopped"), "Continue hydrating does not start it again");
    let refused = exposure::start(&api, &lab, exposure::PEN_TEST, "dvwa.lab.contoso.com", None).await.unwrap_err();
    assert!(refused.contains("is stopped"), "{refused}");
    targets::stop_or_start(&api, &lab, "dvwa.lab.contoso.com", true).await.unwrap();
    assert!(stopped(&api, &lab).await.is_empty());
    // Turned off in Lab options, an app still there can be stopped, with or without EASM.
    let mut off = lab.clone();
    off.options.dvwa = false;
    targets::stop_or_start(&api, &off, "dvwa.lab.contoso.com", false).await.unwrap();
    let rows = exposure::targets_only(&api, &off).await;
    assert_eq!(rows.iter().map(|row| (row.origin.as_str(), row.stopped)).collect::<Vec<_>>(), [("dvwa", true), ("webgoat", false)]);
    api.writes();
    for host in ["juice.contoso.com", "example.org", ""] {
        assert!(targets::stop_or_start(&api, &lab, host, false).await.is_err(), "{host}");
    }
    // Another lab's app of the same name is not touched.
    api.change(&WEBGOAT.app_name(&lab.lab_id), |app| app["tags"] = json!({ "me7lab": "261225-0800" }));
    assert!(targets::stop_or_start(&api, &lab, "webgoat.lab.contoso.com", false).await.is_err());
    assert!(api.writes().is_empty());
}

async fn stopped(api: &Azure, lab: &LabContext) -> Vec<String> {
    targets::built(api, lab).await.into_iter().filter(|app| app.stopped).map(|app| app.host).collect()
}

/// The first region had no room for the apps: with another one chosen, what
/// was begun there goes and the network is made in the new one.
#[tokio::test(start_paused = true)]
async fn a_network_begun_in_a_full_region_is_made_again_in_the_one_you_choose() {
    let (mut lab, api, journal) = (targets_lab(), Azure::default(), Journal::in_memory().unwrap());
    build(&lab, &api, &journal).await;
    let env = targets::environment_name(&lab.lab_id);
    api.writes();
    // Built and working, it stays where it is.
    lab.options.region = "swedencentral".into();
    let at = |lab: &LabContext| (lab.clone(), targets::NETWORK_STEP);
    let (there, step_id) = at(&lab);
    TargetsNetwork.apply(&StepCtx { lab: &there, api: &api, journal: &journal, step_id }).await.unwrap();
    assert!(!api.writes().iter().any(|w| w.starts_with("DELETE")));
    api.change(&env, |env| env["properties"]["provisioningState"] = json!("Failed"));
    TargetsNetwork.apply(&StepCtx { lab: &there, api: &api, journal: &journal, step_id }).await.unwrap();
    let writes = api.writes();
    assert_eq!(writes[..2], ["DELETE resourceGroups/rg-me7lab-261226-0930-targets", "PUT resourceGroups/rg-me7lab-261226-0930-targets"], "{writes:?}");
    assert_eq!(api.find(&env).unwrap()["location"], "swedencentral");
    let group = targets::group_url(&lab.subscription_id, &lab.lab_id);
    assert_eq!(journal.open_entries(&lab.lab_id).unwrap().iter().filter(|e| matches!(&e.change, Change::Created { delete_url, .. } if *delete_url == group)).count(), 1);
}

/// The zone kept by one Dehydrate and removed by the next, or found by a new
/// lab: whenever it goes, you hear which NS records to remove.
#[tokio::test(start_paused = true)]
async fn the_zone_never_goes_without_its_ns_records_being_named() {
    use crate::engine::juice::HOME_STEP;
    let ns_line = |report: &DehydrateReport| report.residuals.iter().filter(|r| r.reason.contains("remove the NS records for lab.contoso.com now")).count();
    let (lab, api, journal) = (targets_lab(), Azure::default(), Journal::in_memory().unwrap());
    build(&lab, &api, &journal).await;
    let kept = dehydrate(&lab, &api, &journal, &[HOME_STEP.to_owned()], |_| {}).await.unwrap();
    assert_eq!(ns_line(&kept), 0);
    let zone = kept.residuals.iter().find(|r| r.label == "DNS zone lab.contoso.com").unwrap();
    assert_eq!(zone.kind(), ResidualKind::KeptBilling, "kept as you chose, not a failure: {zone:?}");
    assert_eq!(super::not_removed(&kept), 0, "{:?}", kept.residuals);
    assert!(api.find("dnsZones/lab.contoso.com").is_some());
    let gone = dehydrate(&lab, &api, &journal, &[], |_| {}).await.unwrap();
    assert!(api.find("dnsZones/lab.contoso.com").is_none());
    assert_eq!(ns_line(&gone), 1, "{:?}", gone.residuals);

    // Another computer's zone: the step found done puts it on the record.
    let (api, first, here) = (Azure::default(), Journal::in_memory().unwrap(), Journal::in_memory().unwrap());
    build(&lab, &api, &first).await;
    let ctx = StepCtx { lab: &lab, api: &api, journal: &here, step_id: targets::DNS_STEP };
    for _ in 0..2 {
        TargetsDns.found_done(&ctx, "").await.unwrap();
    }
    assert_eq!(here.open_entries(&lab.lab_id).unwrap().len(), 2);
    let report = dehydrate(&lab, &api, &here, &[], |_| {}).await.unwrap();
    assert!(api.find("dnsZones/lab.contoso.com").is_none());
    assert_eq!(ns_line(&report), 1, "{:?}", report.residuals);
}

/// A computer that never wrote the apps' records finds them, so none is
/// left in a zone that stays.
#[tokio::test(start_paused = true)]
async fn dehydrate_elsewhere_removes_the_records_of_the_apps_too() {
    let (lab, api, first) = (targets_lab(), Azure::default(), Journal::in_memory().unwrap());
    build(&lab, &api, &first).await;
    let home = &crate::engine::juice::Home::open_to(&lab.lab_id, &lab.subscription_id)[0];
    let found = targets::records_there(&api, &lab, home).await.unwrap();
    assert_eq!(found.iter().map(|(_, _, label)| label.as_str()).collect::<Vec<_>>(), [
        "DNS record CNAME dvwa.lab.contoso.com", "DNS record TXT asuid.dvwa.lab.contoso.com",
        "DNS record CNAME webgoat.lab.contoso.com", "DNS record TXT asuid.webgoat.lab.contoso.com",
    ]);
    let mut other = lab.clone();
    other.lab_id = "261227-1000".into();
    assert!(targets::records_there(&api, &other, home).await.unwrap().is_empty(), "another lab's records stay");
}

/// Dehydrate removes the apps, their network and their DNS records. The zone
/// goes with the Juice Shop home, and only then are the NS records to remove.
#[tokio::test(start_paused = true)]
async fn dehydrate_removes_the_apps_and_keeps_the_zone_with_the_home() {
    use crate::engine::juice::HOME_STEP;
    for keep_home in [true, false] {
        let (lab, api, journal) = (targets_lab(), Azure::default(), Journal::in_memory().unwrap());
        build(&lab, &api, &journal).await;
        let keep = if keep_home { vec![HOME_STEP.to_owned()] } else { vec![] };
        let report = dehydrate(&lab, &api, &journal, &keep, |_| {}).await.unwrap();
        for gone in ["resourceGroups/rg-me7lab-261226-0930-targets", "CNAME/dvwa", "TXT/asuid.webgoat"] {
            assert!(api.find(gone).is_none(), "{gone}");
        }
        assert_eq!(api.find("dnsZones/lab.contoso.com").is_some(), keep_home);
        let said = format!("{report:?}");
        assert_eq!(said.contains("remove the NS records for lab.contoso.com now"), !keep_home, "{said}");
        assert_eq!(said.contains("keep these records at your DNS provider"), keep_home, "{said}");
    }
}

/// Turned off, nothing is looked for or made, on a lab built by an earlier
/// version as on a new one.
#[tokio::test]
async fn not_chosen_the_steps_are_done_without_a_change() {
    let mut lab = targets_lab();
    (lab.options.dvwa, lab.options.webgoat) = (false, false);
    let (api, journal) = (Azure::default(), Journal::in_memory().unwrap());
    let steps: [&dyn Step; 4] = [&TargetsDns, &TargetsNetwork, &RunTarget(&DVWA), &RunTarget(&WEBGOAT)];
    for step in steps {
        let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: step.info().id };
        assert!(done(step, &ctx).await.contains("ot chosen"), "{}", step.info().id);
    }
    assert!(api.writes().is_empty());
}

/// The apps' network deleted in the portal bills again when it is made
/// again, and the plan says so; one never built has its own estimate.
#[tokio::test(start_paused = true)]
async fn what_is_built_again_states_its_price_again() {
    let (lab, api, journal) = (targets_lab(), Azure::default(), Journal::in_memory().unwrap());
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: targets::NETWORK_STEP };
    assert!(!needed(&TargetsNetwork, &ctx).await.iter().any(|line| line.starts_with("Cost: ")));
    build(&lab, &api, &journal).await;
    journal.set_step(&lab.lab_id, targets::NETWORK_STEP, StepState::Done, "Verified.").unwrap();
    api.kept.lock().unwrap().clear();
    let changes = needed(&TargetsNetwork, &ctx).await;
    assert!(changes.iter().any(|line| line.starts_with("Cost: about US$") && line.contains(" a month again, because")), "{changes:?}");
    let steps: Vec<Box<dyn Step>> = vec![Box::new(TargetsNetwork)];
    let planned = plan(&lab, &api, &journal, &steps).await.unwrap();
    assert_eq!(remaining_cost(&planned, &[]).len(), 1, "asked about before the run");
}

/// Outbound rules somebody else added are named: they let the apps out.
#[tokio::test(start_paused = true)]
async fn another_way_out_of_the_apps_network_is_named() {
    let (lab, api, journal) = (targets_lab(), Azure::default(), Journal::in_memory().unwrap());
    build(&lab, &api, &journal).await;
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: targets::NETWORK_STEP };
    assert!(!done(&TargetsNetwork, &ctx).await.contains("more ways out"));
    let rule = |name: &str, direction: &str, access: &str, priority: u32| json!({ "name": name, "properties": { "direction": direction, "access": access, "priority": priority } });
    api.change("nsg-me7lab-261226-0930-targets", |group| {
        group["properties"]["securityRules"].as_array_mut().unwrap().extend([rule("LetAllOut", "Outbound", "Allow", 101), rule("LetIn", "Inbound", "Allow", 102), rule("KeepIn", "Outbound", "Deny", 103), rule("TooLate", "Outbound", "Allow", 4096)]);
    });
    let said = done(&TargetsNetwork, &ctx).await;
    assert!(said.ends_with("Rules the app did not make open more ways out: LetAllOut. Check them in the Azure portal, on nsg-me7lab-261226-0930-targets."), "{said}");
}

/// The zone is on the lab's record before Azure is asked for it, so a run
/// that ends there leaves nothing Dehydrate does not know of. One Azure
/// refused was never made, and leaves no record.
#[tokio::test(start_paused = true)]
async fn a_zone_is_on_record_before_it_is_made() {
    let lab = targets_lab();
    for (status, kept) in [(503, 1), (403, 0)] {
        let journal = Journal::in_memory().unwrap();
        let api = FakeApi::lenient();
        for provider in ["Microsoft.Network?", "Microsoft.App?"] {
            api.expect(Method::Get, &format!("providers/{provider}"), 200, json!({ "registrationState": "Registered" }));
        }
        api.expect(Method::Put, "dnsZones/lab.contoso.com?", status, json!({ "error": { "code": "Refused", "message": "Not now." } }));
        let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: targets::DNS_STEP };
        assert!(TargetsDns.apply(&ctx).await.is_err());
        assert_eq!(api.calls_matching(Method::Put, "dnsZones/lab.contoso.com?").len(), 1);
        let zones = journal.open_entries(&lab.lab_id).unwrap().into_iter().filter(|e| format!("{:?}", e.change).contains("dnsZones/lab.contoso.com")).count();
        assert_eq!(zones, kept, "after {status}");
    }
}
