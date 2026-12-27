//! Tests of the window's actions: licenses, portal steps, Dehydrate, other
//! labs and leftovers, forgetting a lab, help links and lab options.

use crate::engine::LabOptions;
use crate::profiles::LabProfile;
use super::dehydrate::remove_unrecorded;
use super::labs::{forget_here, setting_up, SettingUp};
use super::leftovers::{hold_live_lab, other_labs, remove_other};
use super::options::{default_options, initial_options, license_rank, validate_options};
use super::preferences::{is_a_labs_site, validate_external_url};
use super::runs::portal_result;
use crate::{engine, tenantlab, updater};
use crate::api::{Api, Method};
use crate::engine::{DehydrateReport, LabContext};
use crate::engine::journal::Journal;
use crate::profiles::ProfileStore;
use crate::state::AppState;
use tokio_util::sync::CancellationToken;
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use tokio::sync::Mutex;

#[test]
fn e7_then_an_e5_suite_comes_before_an_agent_365_add_on() {
    assert_eq!(license_rank("Microsoft_365_E7", true), 0);
    assert_eq!(license_rank("SPE_E5", false), 1);
    assert_eq!(license_rank("AGENT_365_ADDON", true), 2, "an add-on alone turns on no Defender, Intune or Purview");
    assert_eq!(license_rank("IDENTITY_THREAT_PROTECTION", false), 3);
    assert_eq!(license_rank("Microsoft_365_E5_Security", false), 3, "E5 Security is not the suite");
}

#[test]
fn a_portal_step_still_waiting_is_not_reported_as_done() {
    let journal = crate::engine::journal::Journal::in_memory().unwrap();
    journal.set_step("l1", "defender-intune", crate::engine::journal::StepState::WaitingForUser, "Turn on the switch in Defender.").unwrap();
    assert_eq!(portal_result(&journal, "l1", "defender-intune", "was already on".into()).unwrap_err(), "Not confirmed yet: Turn on the switch in Defender.");
    journal.set_step("l1", "defender-intune", crate::engine::journal::StepState::Done, "").unwrap();
    assert!(portal_result(&journal, "l1", "defender-intune", "on".into()).is_ok());
}

/// A check, or your word, on a step while something runs. Beside a Hydrate
/// of the lab that left the step to you it goes in, and a Hydrate that has
/// not left it to you yet says so. A scenario action runs as a Hydrate of
/// one step of its own and never comes to this one: it is refused with what
/// is true of it, to wait for its end, not for a Your turn it never shows.
#[test]
fn a_check_beside_a_scenario_action_waits_for_its_end_not_for_your_turn() {
    use super::runs::beside_running;
    use crate::lablock::Work;
    let running = |kind: Work, lab: &str, label: &str| crate::state::Operation { lab_id: lab.into(), kind, label: label.into(), started_at: chrono::Utc::now(), place: "here" };
    let hydrate = running(Work::Hydrate, "abc123", "Hydrating lab abc123");
    assert_eq!(beside_running(&hydrate, "abc123", true), Ok(()));
    assert_eq!(beside_running(&hydrate, "abc123", false).unwrap_err(), "Hydrating lab abc123 is running and has not left this step to you yet. When it shows Your turn, try again.");
    // Every label a scenario action runs under, as the action words it.
    let actions = include_str!("scenarios.rs");
    for label in [
        "Sending Perception signals for lab abc123",
        "Resetting the Perception scenario of lab abc123",
        "Putting the WAF policy of lab abc123 back as it started",
        "Sending Active Directory signals for lab abc123",
        "Setting up the weak spots of the Active Directory of lab abc123 again",
    ] {
        assert!(actions.contains(&format!("format!(\"{}\")", label.replace("abc123", "{lab_id}"))), "scenarios.rs no longer runs under: {label}");
        let action = running(Work::Hydrate, "abc123", label);
        assert_eq!(beside_running(&action, "abc123", false).unwrap_err(), format!("{label} is running. Try this again when it ends."));
        // The one step the action runs, once it left that to you, still takes a check.
        assert_eq!(beside_running(&action, "abc123", true), Ok(()));
    }
    // A Hydrate is told by how its label starts: both commands that start one still word it so.
    assert_eq!(include_str!("runs.rs").matches("take_busy(&state, &app, &lab_id, Work::Hydrate, format!(\"Hydrating lab {lab_id}\"))").count(), 2);
    // Another lab's Hydrate, or any other operation, holds the app: wait for its end.
    assert_eq!(beside_running(&running(Work::Hydrate, "xyz789", "Hydrating lab xyz789"), "abc123", true).unwrap_err(), "Hydrating lab xyz789 is running. Try this again when it ends.");
    assert_eq!(beside_running(&running(Work::Dehydrate, "abc123", "Dehydrating lab abc123"), "abc123", true).unwrap_err(), "Dehydrating lab abc123 is running. Try this again when it ends.");
}

fn test_state() -> (AppState, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("e7test-{}", uuid::Uuid::new_v4().simple()));
    let state = AppState {
        session: Arc::new(Mutex::new(None)),
        auth_cancel: Mutex::new(None),
        access_open: Default::default(),
        setup_cancel: Mutex::new(None),
        automatic_check: Default::default(),
        generation: AtomicU64::new(0),
        client: reqwest::Client::new(),
        profiles: ProfileStore::new(&dir),
        journal: Journal::in_memory().unwrap(),
        busy: std::sync::Mutex::new(None),
    };
    (state, dir)
}

/// The domain goes in beside the Hydrate that asks for it. Another one waits
/// for that run to end: it may be connecting the names it has.
#[test]
fn your_domain_goes_in_while_the_lab_is_built_and_changes_only_between_runs() {
    use super::web_addresses::save_web_address_domain_for;
    use crate::engine::{journal::StepState, juice, web_addresses::Names};
    let (state, dir) = test_state();
    state.profiles.upsert(LabProfile { lab_id: "abc123".into(), options: Some(LabOptions { dvwa: true, ..initial_options() }), ..LabProfile::default() }).unwrap();
    state.journal.set_step("abc123", juice::DNS_STEP, StepState::WaitingForUser, juice::DOMAIN_ASK).unwrap();
    *state.busy.lock().unwrap() = Some(crate::state::Operation { lab_id: "abc123".into(), kind: crate::lablock::Work::Hydrate, label: "Hydrating lab abc123".into(), started_at: chrono::Utc::now(), place: "here" });
    let save = |domain: &str| save_web_address_domain_for(&state, "abc123", domain, &Names::default()).map(|lab| lab.options.unwrap());
    assert!(save("https://contoso.com").is_err());
    assert_eq!(state.journal.step_state("abc123", juice::DNS_STEP).unwrap(), StepState::WaitingForUser, "nothing changes for a domain that is none");
    let options = save("contoso.com").unwrap();
    assert_eq!((options.juice_domain.as_str(), options.juice_host.as_str(), options.dvwa, options.easm), ("contoso.com", "juice", true, true));
    assert_eq!(state.journal.step_state("abc123", juice::DNS_STEP).unwrap(), StepState::Pending, "the run then asks for the records");
    assert!(save("contoso.com").is_ok());
    assert!(save("fabrikam.com").unwrap_err().contains("when the run has ended"));
    assert!(save("").is_err());
    *state.busy.lock().unwrap() = None;
    assert_eq!(save("fabrikam.com").unwrap().juice_domain, "fabrikam.com");
    let without = save("").unwrap();
    assert!(without.no_domain && without.juice_shop && !without.dvwa && !without.easm && !without.juice_waf);
    std::fs::remove_dir_all(dir).ok();
}

/// The card asks for its answers while the lab is being built, so they go in
/// beside that run, and beside nothing else.
#[test]
fn answers_about_the_web_apps_go_in_beside_this_labs_hydrate_only() {
    use super::web_addresses::{answer_web_addresses_for, beside_hydrate};
    use crate::lablock::Work;
    let (state, dir) = test_state();
    let running = |kind: Work, lab: &str| {
        *state.busy.lock().unwrap() = Some(crate::state::Operation { lab_id: lab.into(), kind, label: format!("Working on lab {lab}"), started_at: chrono::Utc::now(), place: "here" });
        beside_hydrate(&state, "abc123")
    };
    assert_eq!(running(Work::Hydrate, "abc123"), Ok(()));
    assert_eq!(running(Work::Hydrate, "xyz789").unwrap_err(), "Working on lab xyz789 is still running. Wait for it to finish, then try again.");
    assert!(running(Work::Dehydrate, "abc123").is_err(), "it may be removing the addresses");
    *state.busy.lock().unwrap() = None;
    assert_eq!(beside_hydrate(&state, "abc123"), Ok(()));

    let lab = LabProfile { lab_id: "abc123".into(), options: Some(LabOptions { juice_shop: true, juice_domain: "contoso.com".into(), juice_host: "juice".into(), juice_token: "code-1".into(), juice_waf: true, ..initial_options() }), ..LabProfile::default() };
    state.profiles.upsert(lab).unwrap();
    assert!(answer_web_addresses_for(&state, "abc123", "perhaps").is_err());
    answer_web_addresses_for(&state, "abc123", "skip").unwrap();
    answer_web_addresses_for(&state, "abc123", "verified").unwrap();
    // The one without a code is skipped, and only the one with a code counts as verified.
    assert_eq!(state.journal.output("abc123", "webAddressesSkipped").unwrap().as_deref(), Some("juice-waf.contoso.com"));
    assert_eq!(state.journal.output("abc123", "webAddressesVerified").unwrap().as_deref(), Some("juice.contoso.com"));
    std::fs::remove_dir_all(dir).ok();
}

#[tokio::test]
async fn dehydrate_also_removes_the_labs_objects_made_on_another_computer_but_not_what_it_reported() {
    use crate::api::FakeApi;
    let lab = LabContext {
        lab_id: "abc123".into(),
        tenant_id: "t".into(),
        default_domain: "contoso.onmicrosoft.com".into(),
        operator_id: "op".into(),
        operator_upn: "admin@contoso.onmicrosoft.com".into(),
        subscription_id: String::new(),
        options: initial_options(),
        other_labs: vec![],
    };
    let journal = Journal::in_memory().unwrap();
    // A user whose delete failed: still on the record, reported by Dehydrate already.
    journal.record("abc123", "personas", &engine::journal::Change::Created { label: "User lab-user1".into(), delete_url: "https://graph.microsoft.com/v1.0/users/u9".into(), purge_url: None }).unwrap();
    let api = FakeApi::lenient();
    api.expect(Method::Get, "/groups?$filter", 200, json!({"value": [{"id": "g5", "displayName": "LAB-E7-abc123", "description": engine::sweep::group_marker("abc123")}]}))
        .expect(Method::Get, "/users/lab-user1@", 200, json!({"id": "u9", "employeeType": "E7 Lab abc123"}))
        .expect(Method::Delete, "/groups/g5", 204, json!(null))
        .expect(Method::Delete, "deletedItems/g5", 204, json!(null));
    let mut report = DehydrateReport { removed: vec![], residuals: vec![] };
    remove_unrecorded(&lab, &api, &journal, &mut report, |_| {}).await;
    assert_eq!(report.removed, vec!["Entra group LAB-E7-abc123".to_string()], "{report:?}");
    assert!(api.calls_matching(Method::Delete, "/users/u9").is_empty(), "never twice");
    assert!(report.residuals.is_empty());

    // A place Microsoft did not answer for may hold the lab's objects: never Clean.
    let api = FakeApi::lenient();
    api.expect(Method::Get, "/groups?$filter", 503, json!({"error": {"code": "ServiceUnavailable"}}));
    let mut report = DehydrateReport { removed: vec![], residuals: vec![] };
    remove_unrecorded(&lab, &api, &journal, &mut report, |_| {}).await;
    let unsearched = report.residuals.iter().find(|r| r.label.starts_with(engine::UNCHECKED)).expect("the unsearched place is reported");
    assert!(unsearched.label.contains("Entra groups") && unsearched.reason.contains("Dehydrate lab again"), "{unsearched:?}");
    assert_eq!(engine::not_removed(&report), 1, "{report:?}");
}

/// Perception left on by choice ("Remind me to turn it off") still bills:
/// said once, on its own line, as kept and still costing money. Not a
/// second line that reads as something Dehydrate failed to remove.
#[tokio::test]
async fn perception_kept_on_purpose_is_said_once_as_kept_and_still_billing() {
    use crate::api::FakeApi;
    use engine::journal::Change;
    let lab = contoso_lab();
    let journal = Journal::in_memory().unwrap();
    journal.record("abc123", "perception", &Change::Manual { label: "Microsoft Perception set up with pay-as-you-go".into(), undo_hint: "Turn it off.".into(), portal_url: "https://x".into() }).unwrap();
    let api = FakeApi::lenient();
    // No Azure resource of the lab is left; Perception still bills.
    api.expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": []}))
        .expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": [{"subscriptionId": "sub-1", "resourceGroup": "rg-perception"}]}));
    // As Dehydrate lists them: the access of Perception's agents first
    // (kept as is by default), Perception's own reminder last.
    let access = |label: &str| engine::Residual { label: label.into(), reason: "Kept: you chose to leave it. The access Perception's agents were given. You can undo it later from Dehydrate.".into(), portal_url: None };
    let agents = [access("Security Reader for Perception's Threat Hunting Agent"), access("Azure Reader on the lab subscription for a Perception agent")];
    let kept = engine::Residual { label: engine::secops::PERCEPTION_LABEL.into(), reason: engine::perception_kept(false), portal_url: None };
    let mut report = DehydrateReport { removed: vec![], residuals: vec![agents[0].clone(), agents[1].clone(), kept] };
    super::dehydrate::nothing_billable_left(&lab, &api, &journal, &mut report, false).await;
    let perception: Vec<&engine::Residual> = report.residuals.iter().filter(|r| r.label.contains("Perception")).collect();
    assert_eq!(perception.len(), 3, "{:?}", report.residuals);
    // The access lines stay as they were: they cost nothing.
    assert_eq!((perception[0], perception[1]), (&agents[0], &agents[1]));
    assert_eq!(perception[2].kind(), engine::ResidualKind::KeptBilling, "{:?}", perception[2]);
    // One whole text the window has in every language, not one put together here.
    assert_eq!(perception[2].reason, engine::perception_kept(true));
    assert!(perception[2].reason.starts_with(engine::KEPT_BILLING) && perception[2].reason.contains("Remind me to turn it off"), "{:?}", perception[2]);
    assert!(!report.residuals.iter().any(|r| r.kind() == engine::ResidualKind::Bad), "{:?}", report.residuals);

    // Perception bills the lab's resource group, and this computer holds no
    // reminder for it (another computer turned it on): the agents' access
    // lines are not taken for Perception, so it is said as still costing money.
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": []}))
        .expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": [{"subscriptionId": "sub-1", "resourceGroup": lab.resource_group()}]}));
    let mut report = DehydrateReport { removed: vec![], residuals: agents.to_vec() };
    super::dehydrate::nothing_billable_left(&lab, &api, &journal, &mut report, false).await;
    assert_eq!((&report.residuals[0], &report.residuals[1]), (&agents[0], &agents[1]), "{:?}", report.residuals);
    assert!(report.residuals.iter().any(|r| r.kind() == engine::ResidualKind::Bad && r.label.contains("Microsoft Perception pay-as-you-go")), "{:?}", report.residuals);
}

/// A persona on the lab's record that holds a license only because a group
/// of the tenant gives it: the billing check does not call it the lab's
/// license or send the user to a Save cost that cannot take it back. It is
/// said once, as Save cost says it, and the result stays clean.
#[tokio::test]
async fn a_persona_licensed_by_a_group_is_not_said_as_the_labs_license_still_billing() {
    use crate::api::FakeApi;
    let lab = contoso_lab();
    let persona = |states: serde_json::Value| json!({"id": "u1", "userPrincipalName": "lab-user1@contoso.onmicrosoft.com", "employeeType": "E7 Lab abc123", "assignedLicenses": [{"skuId": "sku-a"}], "licenseAssignmentStates": states});
    let by_group = json!([{"skuId": "sku-a", "assignedByGroup": "group-1"}]);
    let check = |states: serde_json::Value, said: Vec<engine::Residual>| {
        let lab = lab.clone();
        async move {
            let journal = Journal::in_memory().unwrap();
            journal.set_output("abc123", "user:lab-user1", "u1").unwrap();
            let api = FakeApi::lenient();
            api.expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": []})).expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": []})).expect(Method::Get, "/users/lab-user1@", 200, persona(states));
            let mut report = DehydrateReport { removed: vec![], residuals: said };
            super::dehydrate::nothing_billable_left(&lab, &api, &journal, &mut report, false).await;
            report
        }
    };
    let report = check(by_group.clone(), vec![]).await;
    let lines: Vec<&engine::Residual> = report.residuals.iter().filter(|r| r.label.contains("lab-user1@")).collect();
    assert_eq!(lines.len(), 1, "{:?}", report.residuals);
    assert_eq!((lines[0].label.as_str(), lines[0].reason.as_str(), lines[0].kind()), ("License of lab-user1@contoso.onmicrosoft.com", engine::licenses::FROM_GROUP, engine::ResidualKind::Note), "{:?}", lines[0]);
    assert!(!report.residuals.iter().any(|r| r.kind() == engine::ResidualKind::Bad), "{:?}", report.residuals);
    // Save cost said it already: not a second time.
    let said = engine::Residual { label: "License of lab-user1@contoso.onmicrosoft.com".into(), reason: engine::licenses::FROM_GROUP.into(), portal_url: None };
    let report = check(by_group, vec![said]).await;
    assert_eq!(report.residuals.iter().filter(|r| r.reason == engine::licenses::FROM_GROUP).count(), 1, "{:?}", report.residuals);
    // A license given to the user itself is still the lab's to take back.
    let report = check(json!([{"skuId": "sku-a", "assignedByGroup": null}]), vec![]).await;
    let line = report.residuals.iter().find(|r| r.label.contains("lab-user1@")).expect("the licensed persona is named");
    assert!(line.kind() == engine::ResidualKind::Bad && line.reason.contains("Also take the license back"), "{line:?}");
}

/// A Defender plan Save cost kept because another lab in the subscription
/// still uses it is still on, for that lab: its line stays as Save cost
/// wrote it (a whole text the window has in every language). Nobody chose
/// to leave it, so it is never reworded into "you chose to leave it".
#[tokio::test]
async fn a_plan_kept_for_another_lab_is_not_said_as_kept_by_choice() {
    use crate::api::FakeApi;
    use engine::scenarios;
    let lab = contoso_lab();
    let journal = Journal::in_memory().unwrap();
    let change = scenarios::plan_change("sub-1", "CloudPosture", "Free").unwrap();
    let label = change.label().to_owned();
    journal.record("abc123", scenarios::PLANS_STEP, &change).unwrap();
    let api = FakeApi::lenient();
    api.expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": []}))
        .expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": []}))
        .expect(Method::Get, "pricings/CloudPosture?", 200, json!({"properties": {"pricingTier": "Standard"}}));
    let kept = "Kept: lab xyz789 still uses it. Save cost or Dehydrate of lab xyz789 turns it off.";
    let mut report = DehydrateReport { removed: vec![], residuals: vec![engine::Residual { label: label.clone(), reason: kept.into(), portal_url: None }] };
    super::dehydrate::nothing_billable_left(&lab, &api, &journal, &mut report, false).await;
    let lines: Vec<&engine::Residual> = report.residuals.iter().filter(|r| r.label.contains(&label)).collect();
    assert_eq!(lines.len(), 1, "{:?}", report.residuals);
    assert_eq!((lines[0].reason.as_str(), lines[0].kind()), (kept, engine::ResidualKind::Kept), "{:?}", lines[0]);
    assert!(!report.residuals.iter().any(|r| r.kind() == engine::ResidualKind::Bad), "{:?}", report.residuals);
    // Left as is by choice, the same plan is said as still costing money.
    let chosen = "Kept: you chose to leave it. It serves the whole tenant. You can undo it later from Dehydrate.";
    api.expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": []}))
        .expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": []}))
        .expect(Method::Get, "pricings/CloudPosture?", 200, json!({"properties": {"pricingTier": "Standard"}}));
    let mut report = DehydrateReport { removed: vec![], residuals: vec![engine::Residual { label, reason: chosen.into(), portal_url: None }] };
    super::dehydrate::nothing_billable_left(&lab, &api, &journal, &mut report, false).await;
    assert!(report.residuals.iter().any(|r| r.kind() == engine::ResidualKind::KeptBilling && r.reason.starts_with(engine::KEPT_BILLING)), "{:?}", report.residuals);
}

/// Front Door kept by choice and still there, through the billing check
/// itself: of the lines Dehydrate wrote with the same words (Front Door's
/// own, and the access to its WAF policy of the agent's identity and of its
/// agent user), only Front Door's own says that it still costs money, and
/// no second line is added for it.
#[tokio::test]
async fn the_billing_check_rewrites_only_front_doors_own_kept_line() {
    use crate::api::FakeApi;
    use engine::journal::Change;
    use engine::juice_waf;
    let sub = "22222222-2222-2222-2222-222222222222";
    let mut lab = contoso_lab();
    lab.subscription_id = sub.into();
    let journal = Journal::in_memory().unwrap();
    journal.record("abc123", juice_waf::HOME_STEP, &Change::Created { label: juice_waf::FrontDoor::open_to("abc123", "")[0].label(), delete_url: juice_waf::FrontDoor::open_to("abc123", sub)[0].group_url(), purge_url: None }).unwrap();
    let api = FakeApi::lenient();
    api.expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": []}))
        .expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": []}))
        .expect(Method::Get, "resourceGroups/rg-e7lab-juice-waf?", 200, json!({"tags": {"e7lab-home": "juice-waf"}, "properties": {"provisioningState": "Succeeded"}}))
        .expect(Method::Get, "profiles/afd-e7lab-juice-waf?", 200, json!({"sku": {"name": "Standard_AzureFrontDoor"}}));
    let own = engine::Residual { label: juice_waf::FrontDoor::open_to("abc123", "")[0].label(), reason: juice_waf::HOME_KEPT.into(), portal_url: None };
    let access = engine::Residual { label: "Network Contributor on WAF policy wafe7labjuice for Perception's Threat Hunting Agent".into(), reason: juice_waf::HOME_KEPT.into(), portal_url: None };
    let user_access = engine::Residual { label: "Network Contributor on WAF policy wafe7labjuice for the agent user of Perception's Threat Hunting Agent".into(), reason: juice_waf::HOME_KEPT.into(), portal_url: None };
    let mut report = DehydrateReport { removed: vec![], residuals: vec![access.clone(), user_access.clone(), own] };
    super::dehydrate::nothing_billable_left(&lab, &api, &journal, &mut report, false).await;
    assert_eq!(report.residuals.len(), 3, "no second line for Front Door: {:?}", report.residuals);
    assert_eq!((&report.residuals[0], &report.residuals[1]), (&access, &user_access), "the access lines cost nothing and stay as written");
    assert_eq!((report.residuals[2].label.as_str(), report.residuals[2].reason.as_str(), report.residuals[2].kind()), (juice_waf::FrontDoor::open_to("abc123", "")[0].label().as_str(), juice_waf::HOME_KEPT_BILLING, engine::ResidualKind::KeptBilling));
    assert!(!report.residuals.iter().any(|r| r.kind() == engine::ResidualKind::Bad), "{:?}", report.residuals);
}

/// Front Door whose delete failed: the billing check names it once, under
/// the label its own line has, and says what removes it. The portal and
/// Remove leftovers are not the way: its record would stay open, and the
/// leftover search does not list it.
#[tokio::test]
async fn front_door_still_there_is_named_once_and_sent_to_what_removes_it() {
    use crate::api::FakeApi;
    use engine::journal::Change;
    use engine::juice_waf;
    let sub = "22222222-2222-2222-2222-222222222222";
    let mut lab = contoso_lab();
    lab.subscription_id = sub.into();
    let journal = Journal::in_memory().unwrap();
    journal.record("abc123", juice_waf::HOME_STEP, &Change::Created { label: juice_waf::FrontDoor::open_to("abc123", "")[0].label(), delete_url: juice_waf::FrontDoor::open_to("abc123", sub)[0].group_url(), purge_url: None }).unwrap();
    let api = FakeApi::lenient();
    api.expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": []}))
        .expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": []}))
        .expect(Method::Get, "resourceGroups/rg-e7lab-juice-waf?", 200, json!({"tags": {"e7lab-home": "juice-waf"}, "properties": {"provisioningState": "Succeeded"}}))
        .expect(Method::Get, "profiles/afd-e7lab-juice-waf?", 200, json!({"sku": {"name": "Standard_AzureFrontDoor"}}));
    let failed = engine::Residual { label: juice_waf::FrontDoor::open_to("abc123", "")[0].label(), reason: "Not removed: Azure answered 409. Choose Dehydrate lab again.".into(), portal_url: None };
    let mut report = DehydrateReport { removed: vec![], residuals: vec![failed.clone()] };
    super::dehydrate::nothing_billable_left(&lab, &api, &journal, &mut report, false).await;
    assert_eq!(report.residuals.len(), 2, "{:?}", report.residuals);
    assert_eq!(report.residuals[0], failed);
    let bill = &report.residuals[1];
    assert_eq!((bill.label.as_str(), bill.reason.as_str(), bill.kind()), (juice_waf::FrontDoor::open_to("abc123", "")[0].label().as_str(), super::dehydrate::FRONT_DOOR_BILLS, engine::ResidualKind::Bad));
    assert!(!bill.label.contains("Azure Front Door Azure Front Door"), "{}", bill.label);
    assert!(!bill.reason.contains("portal") && bill.reason.contains("Save cost") && bill.reason.contains("Dehydrate lab") && bill.reason.contains("Remove leftovers does not list it"), "{}", bill.reason);
}

/// Before the tenant setup goes: each thing that still costs money comes
/// with what removes it. Front Door has a sentence of its own, since Remove
/// leftovers does not list it.
#[test]
fn the_refusal_before_removing_the_setup_says_what_removes_front_door() {
    use engine::sweep::{Leftover, FRONT_DOOR};
    let item = |kind: &str, name: &str, delete: bool| Leftover { kind: kind.into(), name: name.into(), delete_url: delete.then(|| "https://management.azure.com/x".to_owned()), purge_url: None, billable: true, held: false };
    let front_door = item(FRONT_DOOR, &engine::juice_waf::FrontDoor::open_to("abc123", "")[0].label(), false);
    let only = super::runs::billing_refusal(std::slice::from_ref(&front_door));
    assert_eq!(
        only,
        format!(
            "Not done: still costs money: {}. Remove Front Door with Save cost, or with Dehydrate lab and Front Door set to Remove (command line: save-cost --yes, or dehydrate --yes --undo-tenant-wide juice-waf-home), before removing the tenant setup.",
            engine::juice_waf::FrontDoor::open_to("abc123", "")[0].label()
        )
    );
    assert!(!only.contains("Azure Front Door Azure Front Door") && !only.contains("Remove leftovers"), "{only}");
    let all = super::runs::billing_refusal(&[
        item("Azure resource group", "rg-e7lab-abc123", true),
        front_door,
        item("Microsoft Perception pay-as-you-go (enabled; charges while agents run)", "subscription s, resource group g", false),
    ]);
    assert!(all.starts_with("Not done: still costs money: Azure resource group rg-e7lab-abc123; Azure Front Door afd-"), "{all}");
    assert!(
        all.ends_with(
            "Remove it with Dehydrate lab or Remove leftovers (command line: dehydrate, or sweep --remove --yes) before removing the tenant setup. Remove Front Door with Save cost, or with Dehydrate lab and Front Door set to Remove (command line: save-cost --yes, or dehydrate --yes --undo-tenant-wide juice-waf-home), before removing the tenant setup. Turn Perception pay-as-you-go off in the Defender portal (Perception > Settings) before removing the tenant setup."
        ),
        "{all}"
    );
}

/// Front Door kept by choice and still there: its line says first that it
/// costs money, as one whole text.
#[test]
fn a_kept_line_that_still_bills_is_a_text_the_window_knows() {
    use engine::{juice_waf, kept_and_billing};
    assert_eq!(kept_and_billing(juice_waf::HOME_KEPT), juice_waf::HOME_KEPT_BILLING);
    assert!(juice_waf::HOME_KEPT_BILLING.starts_with(engine::KEPT_BILLING) && juice_waf::HOME_KEPT_BILLING.ends_with(juice_waf::HOME_KEPT.trim_start_matches("Kept: ")));
    assert_eq!(engine::Residual { label: juice_waf::FrontDoor::open_to("abc123", "")[0].label(), reason: juice_waf::HOME_KEPT_BILLING.into(), portal_url: None }.kind(), engine::ResidualKind::KeptBilling);
    // Any other kept line: sentences the catalog holds one by one.
    assert_eq!(kept_and_billing("Kept: you chose to leave it. It serves the whole tenant. You can undo it later from Dehydrate."), format!("{} It serves the whole tenant. You can undo it later from Dehydrate.", engine::KEPT_BILLING));
    assert_eq!(kept_and_billing("Kept: you chose to leave it."), engine::KEPT_BILLING);
}

/// Everything on the record is removed, but one listing was refused: no item
/// failed to delete, so neither the roles line nor Remove tenant setup may
/// say "item(s) could not be removed".
#[tokio::test]
async fn a_place_that_could_not_be_searched_is_not_said_as_an_item_that_failed() {
    use crate::api::FakeApi;
    use engine::journal::Change;
    let lab = contoso_lab();
    let journal = Journal::in_memory().unwrap();
    let owner = "https://management.azure.com/subscriptions/sub-1/providers/Microsoft.Authorization/roleAssignments/ra1?api-version=2022-04-01";
    journal.record("abc123", "operator-roles", &Change::Created { label: "Your Owner role on the subscription".into(), delete_url: owner.into(), purge_url: None }).unwrap();
    let api = FakeApi::lenient();
    api.expect(Method::Post, "Microsoft.ResourceGraph/resources", 200, json!({"data": []})).expect(Method::Get, "/groups?$filter", 503, json!({"error": {"code": "ServiceUnavailable"}}));
    let report = super::dehydrate::dehydrate_everything(&lab, &api, &journal, &[], vec![], |_| {}).await.unwrap();
    assert!(api.calls_matching(Method::Delete, "roleAssignments/ra1").is_empty(), "the roles stay for the next Dehydrate");
    let held = report.residuals.iter().find(|r| r.label == "Your admin roles and subscription Owner").expect("a line for the roles");
    assert!(held.reason.contains("1 place(s) above could not be searched") && !held.reason.contains("item(s)"), "{held:?}");
    assert_eq!((engine::not_removed(&report), engine::not_searched(&report)), (1, 1), "{:?}", report.residuals);
    engine::record_not_removed(&journal, "abc123", &report).unwrap();
    let refused = super::dehydrate::refuse_if_not_clean(&journal, "abc123").unwrap_err();
    assert!(refused.starts_with("The last Dehydrate could not search 1 place(s)"), "{refused}");
}

/// A group of the lab that could not be read before Dehydrate started may
/// still be there: your roles stay for the Dehydrate that can remove it.
#[tokio::test]
async fn your_roles_wait_for_a_group_that_could_not_be_read() {
    use crate::api::FakeApi;
    use engine::journal::Change;
    let journal = Journal::in_memory().unwrap();
    let owner = "https://management.azure.com/subscriptions/sub-1/providers/Microsoft.Authorization/roleAssignments/ra1?api-version=2022-04-01";
    journal.record("abc123", "operator-roles", &Change::Created { label: "Your Owner role on the subscription".into(), delete_url: owner.into(), purge_url: None }).unwrap();
    let api = FakeApi::lenient();
    api.expect(Method::Post, "Microsoft.ResourceGraph/resources", 200, json!({"data": []}));
    let adopted = engine::Adoption { unread_groups: vec![("Azure Front Door".into(), "Microsoft answered 503".into())], ..Default::default() };
    let report = super::dehydrate::dehydrate_everything(&contoso_lab(), &api, &journal, &[], super::dehydrate::unread_before(&adopted), |_| {}).await.unwrap();
    assert!(api.calls_matching(Method::Delete, "roleAssignments/ra1").is_empty());
    assert_eq!(engine::not_searched(&report), 1, "{:?}", report.residuals);
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1);
}

#[tokio::test]
async fn dehydrate_removes_the_labs_changes_then_its_unrecorded_objects_then_your_own_roles() {
    use crate::api::FakeApi;
    use engine::journal::Change;
    let lab = contoso_lab();
    let journal = Journal::in_memory().unwrap();
    journal.record("abc123", "personas", &Change::Created { label: "User lab-user1".into(), delete_url: "https://graph.microsoft.com/v1.0/users/u9".into(), purge_url: None }).unwrap();
    let owner = "https://management.azure.com/subscriptions/sub-1/providers/Microsoft.Authorization/roleAssignments/ra1?api-version=2022-04-01";
    journal.record("abc123", "operator-roles", &Change::Created { label: "Your Owner role on the subscription".into(), delete_url: owner.into(), purge_url: None }).unwrap();
    let api = FakeApi::lenient();
    api.expect(Method::Delete, "/users/u9", 204, json!(null))
        .expect(Method::Post, "Microsoft.ResourceGraph/resources", 200, json!({"data": []}))
        .expect(Method::Get, "/groups?$filter", 200, json!({"value": [{"id": "g5", "displayName": "LAB-E7-abc123", "description": engine::sweep::group_marker("abc123")}]}))
        .expect(Method::Delete, "/groups/g5", 204, json!(null))
        .expect(Method::Delete, "deletedItems/g5", 204, json!(null))
        .expect(Method::Delete, "roleAssignments/ra1", 200, json!(null));
    let report = super::dehydrate::dehydrate_everything(&lab, &api, &journal, &[], vec![], |_| {}).await.unwrap();
    assert!(report.removed.iter().any(|r| r.contains("LAB-E7-abc123")), "{:?}", report.removed);
    assert_eq!(engine::not_removed(&report), 0, "{:?}", report.residuals);
    let calls = api.calls.lock().unwrap();
    let at = |part: &str| calls.iter().position(|(method, url, _)| *method == Method::Delete && url.contains(part)).unwrap_or_else(|| panic!("never deleted {part}: {calls:?}"));
    // Your own roles go last: the deletes before them may need them.
    assert!(at("/users/u9") < at("/groups/g5") && at("/groups/g5") < at("roleAssignments/ra1"));
}

fn contoso_lab() -> LabContext {
    LabContext {
        lab_id: "abc123".into(),
        tenant_id: "t".into(),
        default_domain: "contoso.onmicrosoft.com".into(),
        operator_id: "op".into(),
        operator_upn: "admin@contoso.onmicrosoft.com".into(),
        subscription_id: "sub-1".into(),
        options: initial_options(),
        other_labs: vec![],
    }
}

#[tokio::test]
async fn other_labs_are_found_by_group_persona_and_resource_group_but_this_lab_is_not() {
    use crate::api::FakeApi;
    let api = FakeApi::lenient();
    api.expect(Method::Get, "/groups?$filter=startswith", 200, json!({"value": [
            {"id": "g1", "displayName": "LAB-E7-abc123", "description": engine::sweep::group_marker("abc123")},
            {"id": "g2", "displayName": "LAB-E7-old999", "description": engine::sweep::group_marker("old999")},
            {"id": "g3", "displayName": "LAB-E7-fake11", "description": "someone else's group"}
        ]}))
        .expect(Method::Get, "deletedItems/microsoft.graph.user", 200, json!({"value": [
            {"id": "u7", "userPrincipalName": "x@contoso.onmicrosoft.com", "employeeType": "E7 Lab mac777"},
            {"id": "u8", "userPrincipalName": "y@contoso.onmicrosoft.com", "employeeType": "E7 Lab 20261218-0900"},
            {"id": "u9", "userPrincipalName": "z@contoso.onmicrosoft.com", "employeeType": "E7 Lab ../other"}
        ]}))
        .expect(Method::Post, "Microsoft.ResourceGraph/resources", 200, json!({"data": [
            {"name": "rg-e7lab-old999", "subscriptionId": "sub-2", "lab": "old999"},
            {"name": "rg-e7lab-abc123", "subscriptionId": "sub-1", "lab": "abc123"},
            {"name": "rg-e7lab-20261221-1930-identity", "subscriptionId": "sub-3", "lab": "20261221-1930"},
            {"name": "rg-odd", "subscriptionId": "sub-3", "lab": "not a lab id"}
        ]}));
    let found = tenantlab::others(&api, "abc123", "contoso.onmicrosoft.com").await;
    let ids: Vec<&str> = found.labs.iter().map(|l| l.lab_id.as_str()).collect();
    // A lab named for its date and time is a lab like any other; a value that cannot be a lab id is not.
    assert_eq!(ids, vec!["old999", "mac777", "20261218-0900", "20261221-1930"], "{found:?}");
    assert_eq!(found.labs[3].subscription_id, "sub-3");
    let old = &found.labs[0];
    assert_eq!(old.subscription_id, "sub-2");
    assert!(old.seen.iter().any(|s| s.starts_with("lab group LAB-E7-old999")) && old.seen.iter().any(|s| s == "Azure resource group rg-e7lab-old999"), "{old:?}");
    assert!(found.unchecked.is_empty(), "{:?}", found.unchecked);
}

#[tokio::test]
async fn another_labs_objects_are_removed_only_when_it_is_not_this_lab_or_saved_here() {
    use crate::api::FakeApi;
    let lab = contoso_lab();
    let journal = Journal::in_memory().unwrap();
    let api = Arc::new(FakeApi::lenient());
    let dyn_api = || api.clone() as Arc<dyn Api>;
    let saved = vec!["empty7".to_string()];
    assert!(remove_other(&lab, dyn_api(), &journal, &saved, None, "abc123", |_| {}).await.unwrap_err().contains("use Dehydrate"));
    // Saved here with nothing recorded yet (continued here, not hydrated): refused too.
    assert!(remove_other(&lab, dyn_api(), &journal, &saved, None, "EMPTY7", |_| {}).await.unwrap_err().contains("saved on this computer"));
    assert!(remove_other(&lab, dyn_api(), &journal, &saved, None, "nope00", |_| {}).await.unwrap_err().contains("No lab nope00"));
    // Forgotten here, its record kept: removed from that record, as Dehydrate does.
    journal.record("gone77", "lab-group", &engine::journal::Change::Created { label: "Group LAB-E7-gone77".into(), delete_url: "https://graph.microsoft.com/v1.0/groups/gx".into(), purge_url: None }).unwrap();
    // ...but never a record of another tenant: its objects would read as gone here.
    let refused = remove_other(&lab, dyn_api(), &journal, &saved, Some("99999999-9999-9999-9999-999999999999"), "gone77", |_| {}).await.unwrap_err();
    assert!(refused.contains("not in this tenant") && refused.contains("Nothing was removed"), "{refused}");
    assert!(remove_other(&lab, dyn_api(), &journal, &saved, None, "gone77", |_| {}).await.is_err(), "tenant unknown");
    assert_eq!(journal.open_entries("gone77").unwrap().len(), 1);
    // Its tenant-wide changes: Front Door bills while it stays, Global Secure Access costs nothing.
    let front_door = "https://management.azure.com/subscriptions/sub-1/resourceGroups/rg-e7lab-juice-waf?api-version=2021-04-01";
    journal.record("gone77", engine::juice_waf::HOME_STEP, &engine::journal::Change::Created { label: "Front Door and WAF for Juice Shop".into(), delete_url: front_door.into(), purge_url: None }).unwrap();
    journal.record("gone77", "gsa-tenant", &engine::journal::Change::Manual { label: "Global Secure Access".into(), undo_hint: "Turn it off".into(), portal_url: "https://entra.microsoft.com".into() }).unwrap();
    let forgotten = Arc::new(FakeApi::lenient());
    let gone_group = "/groups?$filter=displayName%20eq%20'LAB-E7-gone77'";
    // Whether another computer runs it is not known: nothing is removed.
    let refused = remove_other(&lab, forgotten.clone(), &journal, &saved, Some(&lab.tenant_id), "gone77", |_| {}).await.unwrap_err();
    assert!(refused.starts_with("Nothing of lab gone77 was removed.") && refused.contains("could not be read"), "{refused}");
    forgotten.expect(Method::Get, gone_group, 200, json!({"value": []})).expect(Method::Get, gone_group, 200, json!({"value": []})).expect(Method::Delete, "/groups/gx", 204, json!(null));
    let report = remove_other(&lab, forgotten.clone(), &journal, &saved, Some(&lab.tenant_id.to_ascii_uppercase()), "gone77", |_| {}).await.unwrap();
    assert!(report.removed.contains(&"Group LAB-E7-gone77".to_string()), "{report:?}");
    // What costs money is undone, as a Dehydrate where nobody chooses does; a free setting stays, and is said.
    assert_eq!(forgotten.calls_matching(Method::Delete, "rg-e7lab-juice-waf").len(), 1, "Front Door would bill on");
    assert!(report.removed.contains(&"Front Door and WAF for Juice Shop".to_string()), "{report:?}");
    let kept: Vec<_> = report.residuals.iter().filter(|r| r.kind() == engine::ResidualKind::Kept).collect();
    assert!(kept.len() == 1 && kept[0].label == "Global Secure Access" && kept[0].reason.contains("tenant-wide settings stay when a lab is removed from Other labs"), "{report:?}");
    assert_eq!(journal.open_entries("gone77").unwrap().len(), 1, "only the kept setting stays on its record");
    assert!(api.calls_matching(Method::Delete, "").is_empty(), "nothing deleted");

    let group = json!({"value": [{"id": "g2", "displayName": "LAB-E7-old999", "description": engine::sweep::group_marker("old999")}]});
    // Lab old999's record in the tenant (read twice by the lab list, then by the run mark).
    let record = json!({"options": serde_json::to_string(&crate::initial_options()).unwrap(), "subscriptionId": "sub-9", "subscriptionName": "Lab sub"});
    api.expect(Method::Get, "/groups?$filter=startswith", 200, group.clone())
        .expect(Method::Get, "/groups?$filter=displayName eq 'LAB-E7-old999'", 200, group.clone())
        .expect(Method::Get, "/groups?$filter=displayName%20eq%20'LAB-E7-old999'", 200, group)
        .expect(Method::Get, "/groups/g2/extensions/", 200, record.clone())
        .expect(Method::Get, "/groups/g2/extensions/", 200, record.clone())
        .expect(Method::Get, "/groups/g2/extensions/", 200, record)
        // The run mark checks the group it found still exists.
        .expect(Method::Get, "/groups/g2?$select=id", 200, json!({"id": "g2"}))
        .expect(Method::Delete, "/groups/g2", 204, json!(null))
        .expect(Method::Delete, "deletedItems/g2", 204, json!(null));
    let report = remove_other(&lab, dyn_api(), &journal, &saved, None, "old999", |_| {}).await.unwrap();
    assert_eq!(report.removed, vec!["Entra group LAB-E7-old999".to_string()], "{report:?}");
    assert!(api.calls_matching(Method::Delete, "abc123").is_empty(), "this lab is never touched");
    // Lab old999 was marked as running in the tenant while its objects went.
    let mut marks = api.calls_matching(Method::Patch, "/groups/g2");
    marks.extend(api.calls_matching(Method::Post, "/groups/g2/extensions"));
    assert!(!marks.is_empty(), "run mark written");
    // What lab old999's record says about its options and subscription is kept.
    for body in marks.iter().flatten() {
        assert_eq!(body["subscriptionId"], "sub-9", "{body}");
        assert!(!body["options"].as_str().unwrap_or_default().is_empty(), "{body}");
    }
}

/// A lab only another computer ran: what it left on its list in the tenant
/// is undone when it costs money, before the group with that list goes. One
/// that could not be undone is tried again, though the lab is not found any more.
#[tokio::test]
async fn another_labs_defender_plan_is_turned_off_with_its_objects() {
    use crate::api::FakeApi;
    let lab = contoso_lab();
    let journal = Journal::in_memory().unwrap();
    let sub = "22222222-2222-2222-2222-222222222222";
    let world = |api: &FakeApi, plan: u16| {
        let group = json!({"value": [{"id": "g2", "displayName": "LAB-E7-old999", "description": engine::sweep::group_marker("old999")}]});
        api.expect(Method::Get, "/groups?$filter=startswith", 200, group.clone());
        for _ in 0..4 {
            api.expect(Method::Get, "/groups?$filter=displayName%20eq%20'LAB-E7-old999'", 200, group.clone());
        }
        api.expect(Method::Get, "/groups?$filter=displayName eq 'LAB-E7-old999'", 200, group)
            .expect(Method::Get, "/groups/g2?$select=id", 200, json!({"id": "g2"}))
            .expect(Method::Get, "extensions/com.e7labhydrator.grants", 200, json!({"made": format!("p:CloudPosture:Free:{sub}")}))
            .expect(Method::Get, "pricings/CloudPosture", 200, json!({"properties": {"pricingTier": "Standard"}}))
            .expect(Method::Get, "pricings/CloudPosture", 200, json!({"properties": {"pricingTier": "Standard"}}))
            .expect(Method::Put, "pricings/CloudPosture", plan, json!({"error": {"code": "x", "message": "No."}}))
            .expect(Method::Delete, "/groups/g2", 204, json!(null))
            .expect(Method::Delete, "deletedItems/g2", 204, json!(null));
    };
    let api = Arc::new(FakeApi::lenient());
    world(&api, 403);
    let report = remove_other(&lab, api.clone(), &journal, &[], None, "old999", |_| {}).await.unwrap();
    assert_eq!(api.calls_matching(Method::Put, "pricings/CloudPosture").len(), 1, "{report:?}");
    assert!(engine::not_removed(&report) >= 1 && report.removed.iter().any(|r| r.contains("LAB-E7-old999")), "{report:?}");
    assert!(report.residuals.iter().all(|r| !r.reason.contains("Dehydrate") && !r.reason.contains("Save cost")), "its own retry: {report:?}");
    // The lab itself is gone from the tenant; its record here is not.
    let api = Arc::new(FakeApi::lenient());
    for _ in 0..4 {
        api.expect(Method::Get, "/groups?$filter=displayName%20eq%20'LAB-E7-old999'", 200, json!({"value": []}));
    }
    api.expect(Method::Get, "pricings/CloudPosture", 200, json!({"properties": {"pricingTier": "Standard"}}))
        .expect(Method::Put, "pricings/CloudPosture", 200, json!({}));
    let report = remove_other(&lab, api.clone(), &journal, &[], None, "old999", |_| {}).await.unwrap();
    assert_eq!(api.calls_matching(Method::Put, "pricings/CloudPosture").len(), 1, "{report:?}");
    assert!(journal.open_entries("old999").unwrap().is_empty(), "{report:?}");
}

/// What lab old999 left on its list could not be read before its group, and
/// the list with it, went: its removal is not over, and choosing it again
/// reads what is left, though nothing of the lab is found any more.
#[tokio::test]
async fn a_change_that_could_not_be_read_is_read_again_after_the_other_lab_is_gone() {
    use crate::api::FakeApi;
    use engine::journal::GRANTS_TO_CHECK;
    let lab = contoso_lab();
    let journal = Journal::in_memory().unwrap();
    let sub = "22222222-2222-2222-2222-222222222222";
    let group = json!({"value": [{"id": "g2", "displayName": "LAB-E7-old999", "description": engine::sweep::group_marker("old999")}]});
    let api = Arc::new(FakeApi::lenient());
    api.expect(Method::Get, "/groups?$filter=startswith", 200, group.clone());
    for _ in 0..4 {
        api.expect(Method::Get, "/groups?$filter=displayName%20eq%20'LAB-E7-old999'", 200, group.clone());
    }
    api.expect(Method::Get, "/groups?$filter=displayName eq 'LAB-E7-old999'", 200, group)
        .expect(Method::Get, "/groups/g2?$select=id", 200, json!({"id": "g2"}))
        .expect(Method::Get, "extensions/com.e7labhydrator.grants", 200, json!({"made": format!("p:CloudPosture:Free:{sub}")}))
        .expect(Method::Get, "pricings/CloudPosture", 503, json!({"error": {"code": "ServiceUnavailable", "message": "Later."}}))
        .expect(Method::Delete, "/groups/g2", 204, json!(null))
        .expect(Method::Delete, "deletedItems/g2", 204, json!(null));
    let report = remove_other(&lab, api.clone(), &journal, &[], None, "old999", |_| {}).await.unwrap();
    assert!(report.removed.iter().any(|r| r.contains("LAB-E7-old999")), "{report:?}");
    assert!(engine::not_searched(&report) >= 1, "{report:?}");
    assert!(journal.output("old999", GRANTS_TO_CHECK).unwrap().is_some());
    // It stays on the list to choose again, in this tenant only.
    let listed = other_labs(&lab, &FakeApi::lenient(), &journal).await.unwrap().labs;
    assert!(listed.len() == 1 && listed[0].lab_id == "old999" && listed[0].seen == ["its removal from this computer did not finish"], "{listed:?}");
    let elsewhere = LabContext { tenant_id: "99999999-9999-9999-9999-999999999999".into(), ..lab.clone() };
    assert!(other_labs(&elsewhere, &FakeApi::lenient(), &journal).await.unwrap().labs.is_empty());

    let api = Arc::new(FakeApi::lenient());
    for _ in 0..4 {
        api.expect(Method::Get, "/groups?$filter=displayName%20eq%20'LAB-E7-old999'", 200, json!({"value": []}));
    }
    for _ in 0..2 {
        api.expect(Method::Get, "pricings/CloudPosture", 200, json!({"properties": {"pricingTier": "Standard"}}));
    }
    for _ in 0..6 {
        api.expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": []})).expect(Method::Get, "roleAssignments?api-version=2022-04-01&$filter=atScope()", 200, json!({"value": []}));
    }
    api.expect(Method::Put, "pricings/CloudPosture", 200, json!({}));
    let report = remove_other(&lab, api.clone(), &journal, &[], None, "old999", |_| {}).await.unwrap();
    assert_eq!(api.calls_matching(Method::Put, "pricings/CloudPosture").len(), 1, "{report:?}");
    assert!(journal.output("old999", GRANTS_TO_CHECK).unwrap().is_none() && journal.open_entries("old999").unwrap().is_empty(), "{report:?}");
    // Nothing is left to come back for.
    assert!(other_labs(&lab, &FakeApi::lenient(), &journal).await.unwrap().labs.is_empty(), "{report:?}");
    assert!(remove_other(&lab, Arc::new(FakeApi::lenient()), &journal, &[], None, "old999", |_| {}).await.unwrap_err().contains("No lab old999"));
}

/// Front Door for Juice Shop is one per subscription. With no Juice Shop
/// behind it now, it belongs to the lab whose options use it: removing
/// another lab leaves this lab's alone, and says nothing of its host names.
#[tokio::test]
async fn removing_another_lab_leaves_this_labs_front_door_alone() {
    use crate::api::FakeApi;
    let mut lab = contoso_lab();
    lab.options.juice_shop = true;
    lab.options.juice_waf = true;
    lab.options.juice_domain = "contoso.com".into();
    let journal = Journal::in_memory().unwrap();
    let group = json!({"value": [{"id": "g2", "displayName": "LAB-E7-old999", "description": engine::sweep::group_marker("old999")}]});
    let api = Arc::new(FakeApi::lenient());
    api.expect(Method::Get, "/groups?$filter=startswith", 200, group.clone());
    for _ in 0..4 {
        api.expect(Method::Get, "/groups?$filter=displayName%20eq%20'LAB-E7-old999'", 200, group.clone());
    }
    api.expect(Method::Get, "/groups?$filter=displayName eq 'LAB-E7-old999'", 200, group).expect(Method::Get, "/groups/g2?$select=id", 200, json!({"id": "g2"}));
    for _ in 0..4 {
        api.expect(Method::Get, "resourceGroups/rg-e7lab-juice-waf?", 200, json!({"tags": {"e7lab-home": "juice-waf"}, "properties": {"provisioningState": "Succeeded"}}));
    }
    api.expect(Method::Delete, "/groups/g2", 204, json!(null)).expect(Method::Delete, "deletedItems/g2", 204, json!(null));
    let report = remove_other(&lab, api.clone(), &journal, &[], None, "old999", |_| {}).await.unwrap();
    assert!(!api.calls_matching(Method::Get, "resourceGroups/rg-e7lab-juice-waf?").is_empty(), "it was looked at");
    assert!(api.calls_matching(Method::Delete, "rg-e7lab-juice-waf").is_empty(), "{report:?}");
    assert!(report.residuals.iter().all(|r| !r.label.contains("contoso.com") && !r.reason.contains("contoso.com")), "{report:?}");
}

/// A device record Microsoft refused to delete is a removal that failed
/// however its advice is worded: removing another lab's objects names its
/// own retry in it, and the line is told by how it starts, as the window
/// tells it. It is never taken for a change only a portal can undo, for
/// the link it carries.
#[test]
fn a_refused_device_delete_worded_for_other_labs_is_still_not_removed() {
    // The rewording it meets when another lab's objects are removed.
    assert!(include_str!("leftovers.rs").contains(".replace(\"Dehydrate again\", &again)"));
    let reworded = engine::DEVICE_DELETE_REFUSED.replace("Dehydrate again", "Remove lab gone77's objects again");
    assert_ne!(reworded, engine::DEVICE_DELETE_REFUSED);
    for reason in [engine::DEVICE_DELETE_REFUSED.to_owned(), reworded] {
        let device = engine::Residual { label: "Entra device vm-e7lab".into(), reason, portal_url: Some(engine::ENTRA_DEVICES.into()) };
        assert_eq!(device.kind(), engine::ResidualKind::Failed, "{}", device.reason);
        assert_eq!(engine::not_removed(&DehydrateReport { removed: vec![], residuals: vec![device] }), 1);
    }
    // Any other line with a link is a reminder for a portal.
    let portal = engine::Residual { label: "Unified RBAC".into(), reason: "Turn it off in the Defender portal if you no longer need it.".into(), portal_url: Some("https://security.microsoft.com/".into()) };
    assert_eq!(portal.kind(), engine::ResidualKind::Portal);
}

#[test]
fn find_leftovers_never_deletes_a_continued_labs_live_objects() {
    let (state, dir) = test_state();
    let mut lab = state.profiles.for_tenant("contoso.onmicrosoft.com").unwrap();
    lab.continued_from = Some("DESKTOP-1".into());
    let lab = state.profiles.upsert(lab).unwrap();
    let leftover = |kind: &str| engine::sweep::Leftover { kind: kind.into(), name: "x".into(), delete_url: Some("https://graph.microsoft.com/v1.0/groups/g".into()), purge_url: None, billable: false, held: false };
    let mut findings = engine::sweep::Findings { leftovers: vec![leftover("Entra group"), leftover("Intune policy")], ..Default::default() };
    hold_live_lab(&state, &lab.lab_id, &mut findings).unwrap();
    assert!(findings.leftovers.iter().all(|l| l.delete_url.is_none() && l.kind.contains("made for this lab on another computer")), "{:?}", findings.leftovers);
    // Once this computer has built the lab group, what the record misses is a real leftover.
    state.journal.record(&lab.lab_id, "lab-group", &engine::journal::Change::Created { label: "Group".into(), delete_url: "https://graph.microsoft.com/v1.0/groups/g1".into(), purge_url: None }).unwrap();
    let mut findings = engine::sweep::Findings { leftovers: vec![leftover("Intune policy")], ..Default::default() };
    hold_live_lab(&state, &lab.lab_id, &mut findings).unwrap();
    assert!(findings.leftovers[0].delete_url.is_some());
    std::fs::remove_dir_all(dir).ok();
}

#[tokio::test]
async fn forget_always_works_keeps_the_record_and_says_what_stays_in_the_tenant() {
    let (state, dir) = test_state();
    let lab = state.profiles.upsert(state.profiles.for_tenant("contoso.onmicrosoft.com").unwrap()).unwrap();
    let empty = state.profiles.upsert(state.profiles.for_tenant("fabrikam.onmicrosoft.com").unwrap()).unwrap();
    let change = engine::journal::Change::Created { label: "Resource group rg-e7lab-x".into(), delete_url: "https://management.azure.com/subscriptions/s/resourcegroups/rg-e7lab-x".into(), purge_url: None };
    state.journal.record(&lab.lab_id, "resource-group", &change).unwrap();
    // Not signed in, resources still recorded: forgetting still works.
    let message = forget_here(&state, &lab.lab_id).await.unwrap();
    assert!(message.contains("the 1 change(s) the lab made stay there"), "{message}");
    assert!(message.contains(&format!("continues lab {}", lab.lab_id)), "{message}");
    assert_eq!(state.profiles.load().unwrap().len(), 1);
    assert_eq!(state.journal.open_entries(&lab.lab_id).unwrap().len(), 1, "the record stays, for when this computer continues the lab");
    assert!(forget_here(&state, &empty.lab_id).await.unwrap().ends_with("Nothing in the tenant changed."));
    assert!(state.profiles.load().unwrap().is_empty());
    assert!(forget_here(&state, &lab.lab_id).await.is_err(), "already forgotten");
    // Adding the tenant again continues the forgotten lab, as the message says.
    assert_eq!(state.profiles.for_tenant("contoso.onmicrosoft.com").unwrap().lab_id, lab.lab_id);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn help_links_cannot_launch_arbitrary_urls_or_commands() {
    assert!(validate_external_url("https://learn.microsoft.com/en-us/graph/overview").is_ok());
    assert!(validate_external_url("https://entra.microsoft.com/#view/Microsoft_AAD_IAM/TenantOverview.ReactView").is_ok());
    assert!(validate_external_url(updater::LATEST_PAGE).is_ok(), "the newest version can be downloaded by hand");
    assert!(validate_external_url("https://github.com/patrick-shim/ME7-LAB-HYDRATOR/blob/main/docs/guide.md").is_ok(), "the release notes link to the documents");
    assert!(validate_external_url("https://github.com/patrick-shim/ME7-LAB-HYDRATOR/blob/main/docs/../../../../someone/else").is_err());
    let card = include_str!("../../../src/components/WebAddresses.tsx");
    let cloudflare = card.split("CLOUDFLARE_DNS_URL = \"").nth(1).and_then(|rest| rest.split('"').next()).unwrap();
    assert!(validate_external_url(cloudflare).is_ok(), "the DNS card opens Cloudflare's own page");
    for invalid in ["https://dash.cloudflare.com/", "https://dash.cloudflare.com/profile/api-tokens", "javascript:alert(1)", "file:///C:/Windows/System32/cmd.exe", "https://learn.microsoft.com.attacker.invalid", "https://attacker@learn.microsoft.com", "https://learn.microsoft.com:444/", "http://learn.microsoft.com/",
        "https://github.com/someone/else", "https://github.com/patrick-shim/ME7-LAB-HYDRATOR/blob/main/x", "http://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest", "https://github.com.attacker.invalid/patrick-shim/ME7-LAB-HYDRATOR/releases"] {
        assert!(validate_external_url(invalid).is_err(), "accepted {invalid}");
    }
}

#[test]
fn only_a_saved_labs_own_juice_shop_opens_beside_microsofts_pages() {
    let mut lab = LabProfile { options: Some(LabOptions { juice_shop: true, juice_domain: "contoso.com".into(), juice_host: "juice".into(), juice_waf: true, ..crate::initial_options() }), ..LabProfile::default() };
    let open = |url: &str, lab: &LabProfile| is_a_labs_site(url, std::slice::from_ref(lab));
    assert!(open("https://juice.contoso.com", &lab) && open("https://juice-waf.contoso.com/", &lab));
    for other in ["http://juice.contoso.com", "https://juice.contoso.com/ftp", "https://juice.contoso.com.attacker.invalid", "https://contoso.com", "https://"] {
        assert!(!open(other, &lab), "accepted {other}");
    }
    lab.options = None;
    assert!(!open("https://juice.contoso.com", &lab));
}

#[test]
fn every_step_portal_and_learn_link_is_openable() {
    for step in engine::steps::catalog() {
        let info = step.info();
        assert!(validate_external_url(info.learn_url).is_ok(), "{}", info.learn_url);
        if let Some(portal) = info.portal_url {
            assert!(validate_external_url(portal).is_ok(), "{portal}");
        }
    }
}

#[test]
fn option_validation_rejects_injection_and_bad_values() {
    let start = default_options(Some("Europe/Madrid".into()));
    assert_eq!(start.time_zone, "Romance Standard Time", "a new lab starts in the computer's zone");
    assert!(start.include_vm && start.vm_agents && start.mcp_gateway && start.agent_org_share && start.juice_shop && start.juice_waf && start.easm && start.perception_scenarios && start.identity, "a new lab starts with every option on");
    assert!(!start.threat_articles, "but not with the one that starts billed Perception runs by itself");
    assert_eq!(validate_options(&start), Ok(()), "and is saved as it is: Hydrate asks for the domain");
    let good = crate::engine::LabOptions { juice_domain: "contoso.com".into(), juice_host: "juice".into(), ..start };
    assert!(validate_options(&good).is_ok());
    let mut bad = good.clone();
    bad.time_zone = String::new();
    assert!(validate_options(&bad).is_err(), "a lab with a VM needs a zone for its shutdown");
    bad.include_vm = false;
    assert!(validate_options(&bad).is_ok(), "a lab without a VM does not");
    let mut bad = good.clone();
    bad.time_zone = "Korea\"; rm".into();
    assert!(validate_options(&bad).is_err());
    for time in ["2400", "1960", "19:0"] {
        let mut bad = good.clone();
        bad.shutdown_time = time.into();
        assert!(validate_options(&bad).is_err(), "{time}");
    }
    let mut bad = good.clone();
    bad.region = "eastus2/../x".into();
    assert!(validate_options(&bad).is_err());
    let mut bad = good.clone();
    bad.vm_size = "Standard_D4s_v5'; drop".into();
    assert!(validate_options(&bad).is_err());
    let mut bad = good.clone();
    bad.personas = vec!["global-admin".into()];
    assert!(validate_options(&bad).is_err());
    let mut bad = good;
    bad.shutdown_time = "7pm".into();
    assert!(validate_options(&bad).is_err());
}

#[test]
fn an_update_sees_a_setup_until_it_ends_even_when_it_fails() {
    assert!(!setting_up());
    {
        let first = SettingUp::start();
        assert!(setting_up(), "the updater waits for it");
        // A second setup replaces the first: the first ending leaves the second counted.
        let second = SettingUp::start();
        drop(first);
        assert!(setting_up(), "the second setup still holds an update back");
        drop(second);
    }
    assert!(!setting_up(), "an ended or failed setup no longer holds an update back");
}

/// Removing the tenant setup deletes the registration first and the lab's
/// record last: an update in between would leave a lab with a dead sign-in.
#[test]
fn removing_the_tenant_setup_is_an_operation_that_an_update_waits_for() {
    let source = include_str!("dehydrate.rs");
    let removal = &source[source.find("async fn remove_tenant_setup").unwrap()..];
    assert!(removal.find("take_busy(&state, &app, &lab_id").unwrap() < removal.find("bootstrap::run").unwrap());
}

/// A removal whose sign-in never came ended after five minutes with only
/// "started" and "ended" in the log, as one that worked does.
#[test]
fn a_tenant_setup_removal_logs_its_steps_and_why_it_failed() {
    for source in [include_str!("dehydrate.rs"), include_str!("../cli/setup.rs")] {
        assert!(source.contains("Removing the tenant setup: {step}"));
        assert!(source.contains("Removing the tenant setup failed: {why}"));
    }
}

/// "Cannot tell" is not "nothing is missing": a read of the lab app's
/// permissions that could not renew its token is an error, so the window
/// keeps the notices it shows and the command line does not print OK.
#[tokio::test]
async fn unread_lab_app_permissions_are_an_error_not_an_empty_list() {
    use super::session::{gaps_unread, lab_app_gaps, lab_app_gaps_of};
    let unread = gaps_unread("Microsoft sign-in could not be reached to renew access (network, proxy or timeout)");
    assert_eq!(unread, "The lab app's permissions could not be read just now, so the app cannot tell whether one is missing. Microsoft sign-in could not be reached to renew access (network, proxy or timeout).");
    assert!(!gaps_unread("This session cannot refresh access. Sign in again to continue.").ends_with(".."));
    // A lost network, and a proxy that answered for Microsoft: the mark that
    // stops a run for them is no part of what a person reads.
    use crate::auth::{RefreshError, Resource, NETWORK_PREFIX};
    use crate::state::NoToken;
    let proxy = RefreshError::Refused(" Microsoft's token endpoint returned an HTML page (field 'access_token').".into());
    for (why, said) in [(RefreshError::Network, "cannot tell whether one is missing. Microsoft sign-in could not be reached"), (proxy, "cannot tell whether one is missing. A proxy or firewall answered")] {
        assert!(why.message(Resource::GraphWrite).starts_with(NETWORK_PREFIX), "the renewal marks it for a run");
        let lost = gaps_unread(&NoToken::Refused(why).user_message(Resource::GraphWrite));
        assert!(!lost.contains(NETWORK_PREFIX) && lost.contains(said), "{lost}");
    }
    // The read passes a refusal on instead of answering with an empty list, worded for a person.
    // A Windows checkout ends its lines with CRLF, and one pin below reaches a line's end.
    let source = include_str!("session.rs").replace("\r\n", "\n");
    assert!(source.contains("Err(why) => return Err(gaps_unread(&why.user_message(Resource::GraphWrite)))"));
    assert!(!source.contains("gaps_unread(&why.message("), "the renewal's own message carries the mark");
    assert!(source.contains("timeout(PAGE_PATIENCE, lab_app_gaps(&state, page.as_deref())).await.unwrap_or_else(|_| Err(gaps_unread(NO_ANSWER)))\n"), "the window's command passes the error on");
    // The command line's permissions command stops at it, before LAB APP
    // PERMISSIONS OK, and says its advice as commands: no Connect page is there.
    let cli = include_str!("../cli/pages.rs");
    let at = cli.find("fn permissions(").unwrap();
    let arm = &cli[at..at + cli[at..].find("LAB APP PERMISSIONS OK").unwrap()];
    assert!(arm.contains("crate::lab_app_gaps(state, None).await.map_err(|e| super::output::for_command_line(&e, Some(&id)))?;"), "{arm}");
    // No session: nothing to read and nothing to say.
    let (state, dir) = test_state();
    assert_eq!(lab_app_gaps(&state, None).await, Ok(vec![]));
    let _ = std::fs::remove_dir_all(dir);
    // A token that says what it holds: each permission it lacks, for the page asked.
    use base64::Engine;
    let claims = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(serde_json::json!({ "scp": "User.ReadWrite.All" }).to_string());
    let token = format!("e30.{claims}.sig");
    let all = lab_app_gaps_of(&token, None);
    assert_eq!(all.len(), crate::auth::LATER_WRITE_SCOPES.len());
    assert!(all.iter().all(|gap| gap.starts_with("The lab app in this tenant lacks ")));
    // Each ends with the window's way on, in the words the command line knows and says as commands.
    assert!(all.iter().all(|gap| gap.ends_with(" On Connect, choose Set up this tenant again and sign in as a Global Administrator; then choose Sign in again if the app asks.")), "{all:?}");
    let dehydrate = lab_app_gaps_of(&token, Some("dehydrate"));
    assert!(!dehydrate.is_empty() && dehydrate.len() < all.len(), "{dehydrate:?}");
}

/// The lab's app registration is gone: every place that can know it says
/// the one message, and none of them opens a browser first. A browser
/// sign-in with it ends on Microsoft's error page, which never answers.
#[test]
fn a_missing_app_registration_stops_a_sign_in_before_the_browser_opens() {
    use super::session::registration_refusal;
    use crate::auth::{app_disabled_message, app_missing_message, is_app_missing, AppRegistration, AuthConfig};
    let config = AuthConfig { tenant: "contoso.onmicrosoft.com".into(), client_id: "12345678-1234-4321-9876-123456789abc".into() };
    assert_eq!(registration_refusal(&config, AppRegistration::Missing), Some(app_missing_message(&config)));
    assert_eq!(registration_refusal(&config, AppRegistration::Disabled), Some(app_disabled_message(&config)));
    // No clear answer, or the app is there: the sign-in goes on as it always did.
    assert_eq!(registration_refusal(&config, AppRegistration::Unknown), None);
    assert_eq!(registration_refusal(&config, AppRegistration::Present), None);
    assert!(registration_refusal(&config, AppRegistration::Missing).is_some_and(|m| is_app_missing(&m)));

    // A Windows checkout ends its lines with CRLF.
    let source = include_str!("session.rs").replace("\r\n", "\n");
    let part = |from: &str, to: &str| {
        let start = source.find(from).unwrap_or_else(|| panic!("{from}"));
        let end = source[start..].find(to).unwrap_or_else(|| panic!("{to}"));
        source[start..start + end].to_owned()
    };
    // Sign in: asked inside the cancellable part, before the browser.
    let sign_in = part("pub(crate) async fn sign_in(", "\nasync fn keep_sign_in(");
    let asked = sign_in.find("auth::app_registration_state(&config)").expect("sign_in asks first");
    assert!(sign_in.find("auth::sign_in(config, cancel.clone()").is_some_and(|at| at > asked), "the browser opens after the answer");
    assert!(sign_in[..asked].contains("_ = cancel.cancelled() =>"), "Cancel ends the wait for the answer too");
    // The kept sign-in at start: the same state, not only a line in the log.
    let resume = part("pub(crate) async fn resume_sign_in(", "\n/// The browser sign-in the app waits for now");
    assert!(resume.contains("Err(error) if auth::is_app_missing(&error) => {"), "{resume}");
    let arm = &resume[resume.find("Err(error) if auth::is_app_missing(&error) => {").unwrap()..];
    assert!(arm[..arm.find("Err(error) => {").expect("the other refusals")].contains("{ Err(error) } else { Ok(None) }"), "the window gets the message");
    // A renewal: refused with the code for any resource, and asked before its browser fallback.
    let access = part("pub(crate) async fn ensure_access(", "\n}\n");
    let gone = access.find("Err(e @ auth::RefreshError::AppMissing(_)) =>").expect("a renewal that finds the app gone");
    assert!(access.find("Err(e) if resource == Resource::GraphWrite").is_some_and(|at| at > gone), "before the arms that only note it");
    let fallback = access.find("auth::app_registration_state(&config).await").expect("asked before the browser fallback");
    assert!(access.find("browser.run(cancel.clone())").is_some_and(|at| at > fallback));
    // The command line's sign-in asks first too, and names commands.
    let cli = include_str!("../cli/setup.rs").replace("\r\n", "\n");
    let arm = &cli[cli.find("fn sign_in(").expect("the sign-in command")..];
    let arm = &arm[..arm.find("\n}\n").expect("its end")];
    let asked = arm.find("auth::app_registration_state(&config).await").expect("cli sign-in asks first");
    assert!(arm.find("Opening the browser for sign-in").is_some_and(|at| at > asked));
    assert!(arm[asked..].contains("return Err(super::output::for_command_line(&message, Some(&id)));"));
    // Setup records a registration that is new (made by it or a moment before it), so the next sign-in does not call it missing.
    for (file, source) in [("labs.rs", include_str!("labs.rs")), ("cli/setup.rs", include_str!("../cli/setup.rs"))] {
        let source = source.replace("\r\n", "\n");
        assert!(source.contains("if result.fresh {\n") && source.contains("auth::note_registration_made(&result.app_id);"), "{file}");
    }
}

/// Two setups at once: the end of the one that was replaced leaves Cancel to the other.
#[tokio::test]
async fn a_replaced_setup_leaves_the_other_s_cancel_in_place() {
    let slot = tokio::sync::Mutex::new(None);
    let (first, second) = (CancellationToken::new(), CancellationToken::new());
    slot.lock().await.replace(first.clone());
    if let Some(previous) = slot.lock().await.replace(second.clone()) {
        previous.cancel();
    }
    super::labs::give_back(slot.lock().await, &first);
    assert!(slot.lock().await.is_some());
    super::labs::give_back(slot.lock().await, &second);
    assert!(slot.lock().await.is_none());
}

/// What the person starts ends the window's automatic check and gets the lab
/// at once; with no check under way there is nothing to wait for.
#[tokio::test]
async fn an_automatic_check_lets_go_of_the_lab_for_what_you_start() {
    use crate::state::{end_automatic_check, AutomaticCheck};
    let (state, _dir) = test_state();
    let started = std::time::Instant::now();
    end_automatic_check(&state).await;
    let free = Mutex::new(());
    let look = async {
        let check = AutomaticCheck::start(&state);
        let _lab = free.lock().await;
        check.ended.cancelled().await;
    };
    let press = async {
        end_automatic_check(&state).await;
        assert!(free.try_lock().is_ok());
    };
    tokio::join!(look, press);
    assert!(started.elapsed() < std::time::Duration::from_secs(1));
    // Everything that takes a lab for the person ends the check before it does.
    for (file, source) in [("state.rs", include_str!("../state.rs")), ("labs.rs", include_str!("labs.rs")), ("status.rs", include_str!("status.rs")), ("runs.rs", include_str!("runs.rs"))] {
        let source = source.split("#[cfg(test)]").next().unwrap();
        for (at, _) in source.match_indices("lablock::acquire(").chain(source.match_indices("LabWork::start(")) {
            let function = &source[source[..at].rfind("async fn ").unwrap()..at];
            assert!(function.contains("end_automatic_check("), "{file}: {function}");
        }
    }
}

/// Lab options in the window checks the same list (src/option-rules.test.ts),
/// so the window and the CLI accept the same choices.
#[test]
fn lab_options_and_the_cli_accept_the_same_choices() {
    let start = crate::engine::LabOptions { juice_waf: false, easm: false, ..default_options(Some("Europe/Madrid".into())) };
    let rules: Vec<serde_json::Value> = serde_json::from_str(include_str!("../../../src/option-rules.json")).unwrap();
    assert!(!rules.is_empty());
    for rule in rules {
        let mut options = serde_json::to_value(&start).unwrap();
        for (key, value) in rule["change"].as_object().unwrap() {
            assert!(options.get(key).is_some(), "Lab options has no {key}");
            options[key] = value.clone();
        }
        let said = validate_options(&serde_json::from_value(options.clone()).unwrap());
        assert_eq!(said.is_ok(), rule["ok"].as_bool().unwrap(), "{}: {said:?}", rule["case"]);
        // Lab options has no field for a name: it saves with a free one.
        let saved = validate_options(&crate::engine::web_addresses::free_names(&serde_json::from_value(options).unwrap(), None));
        assert_eq!(saved.is_ok(), rule.get("saved").unwrap_or(&rule["ok"]).as_bool().unwrap(), "{} in Lab options: {saved:?}", rule["case"]);
    }
}
