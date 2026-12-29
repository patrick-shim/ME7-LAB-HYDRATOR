//! Plans and runs: what a plan reads, how a run goes step by step, stops, blocked steps and the cost a run accepts.

use super::*;

#[tokio::test]
async fn plan_reads_only_and_marks_dependent_inputs_as_needed() {
    let api = FakeApi::new();
    api.expect(Method::Get, "/groups?$filter", 200, json!({"value": []}));
    let journal = Journal::in_memory().unwrap();
    let planned = plan(&lab(), &api, &journal, &catalog()).await.unwrap();
    assert!(matches!(planned[0].inspection, Inspection::Needed { .. }));
    // TapPolicy needs the group id, which only exists after the group step runs.
    assert!(matches!(planned[1].inspection, Inspection::Needed { .. }));
    assert!(api.calls.lock().unwrap().iter().all(|(m, _, _)| *m == Method::Get));
    assert!(journal.open_entries("abc123").unwrap().is_empty());
}

#[tokio::test]
async fn second_hydrate_creates_no_duplicates() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "groupId", "g1").unwrap();
    api.expect(Method::Get, "/groups?$filter", 200, json!({"value": [{"id": "g1"}]}))
        .expect(Method::Get, "TemporaryAccessPass", 200, json!({"state": "enabled", "includeTargets": [{"id": "all_users"}]}));
    hydrate(&lab(), &api, &journal, &catalog(), &[], |_| {}).await.unwrap();
    assert!(api.calls_matching(Method::Post, "/groups").is_empty());
    assert!(api.calls_matching(Method::Patch, "").is_empty());
}

#[tokio::test]
async fn self_attested_step_waits_then_is_done_after_confirmation() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    // Without RoleManagement.Read.Defender the step falls back to the user's confirmation.
    for _ in 0..4 {
        api.expect(Method::Get, "roleManagement/defender", 403, json!({"error": {"code": "Forbidden"}}));
    }
    let steps: Vec<Box<dyn Step>> = vec![Box::new(secops::DefenderUrbac)];
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    assert_eq!(journal.step_state("abc123", "defender-urbac").unwrap(), StepState::WaitingForUser);
    assert!(!confirm_guided(&lab(), &api, &journal, steps[0].as_ref(), false).await.unwrap(), "Check now never takes your word for it");
    assert!(confirm_guided(&lab(), &api, &journal, steps[0].as_ref(), true).await.unwrap());
    assert_eq!(journal.step_state("abc123", "defender-urbac").unwrap(), StepState::Done);
    let before = journal.steps("abc123").unwrap();
    assert!(confirm_guided(&lab(), &api, &journal, steps[0].as_ref(), true).await.unwrap(), "already done: confirming again is answered as done");
    assert!(confirm_guided(&lab(), &api, &journal, steps[0].as_ref(), false).await.unwrap());
    assert_eq!(journal.steps("abc123").unwrap().iter().map(|r| (&r.step_id, &r.state, &r.message)).collect::<Vec<_>>(), before.iter().map(|r| (&r.step_id, &r.state, &r.message)).collect::<Vec<_>>(), "and nothing changes");
    let planned = plan(&lab(), &api, &journal, &steps).await.unwrap();
    assert!(matches!(planned[0].inspection, Inspection::Done { .. }));
    // The portal change can only be undone by the user, so dehydrate lists it.
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(report.residuals.len(), 1);
    assert!(api.calls.lock().unwrap().iter().all(|(_, u, _)| u.contains("roleManagement/defender")));
}

#[tokio::test]
async fn a_built_step_that_no_longer_matches_shows_as_changed() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "groupId", "g1").unwrap();
    journal.set_step("abc123", "lab-group", StepState::Done, "Verified.").unwrap();
    api.expect(Method::Get, "/groups?$filter", 200, json!({"value": []}));
    let steps: Vec<Box<dyn Step>> = vec![Box::new(LabGroup)];
    let planned = plan(&lab(), &api, &journal, &steps).await.unwrap();
    assert_eq!(planned[0].state, StepState::Pending);
    assert!(planned[0].message.starts_with("Changed since it was built"), "{}", planned[0].message);
}

/// Tenant-wide configuration that already exists is reused: inspect finds it,
/// apply never runs, nothing is journaled, so dehydrate never removes it.
#[tokio::test]
async fn pre_existing_tenant_configuration_is_reused_and_never_journaled() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "workspaceId", "/subscriptions/x/ws").unwrap();
    // Unified RBAC was confirmed earlier: only a confirmation proves it.
    journal.set_output("abc123", "attested:defender-urbac", "2026-12-01").unwrap();
    for step in ["lab-group", "sentinel", "perception-readiness"] {
        journal.set_step("abc123", step, StepState::Done, "").unwrap();
    }
    api.expect(Method::Get, "mobileThreatDefenseConnectors", 200, json!({"partnerState": "enabled", "windowsEnabled": true}))
        .expect(Method::Get, "configurationPolicies", 200, json!({"value": [{"id": "theirs", "name": "Company EDR", "templateReference": {"templateFamily": "endpointSecurityEndpointDetectionAndResponse"}, "assignments": [{"target": {"@odata.type": "#microsoft.graph.allDevicesAssignmentTarget"}}]}]}))
        .expect(Method::Get, "configurationPolicies/theirs/settings", 200, json!({"value": [{"settingInstance": {
            "settingDefinitionId": "device_vendor_msft_windowsadvancedthreatprotection_configurationtype",
            "choiceSettingValue": {"value": "device_vendor_msft_windowsadvancedthreatprotection_configurationtype_onboard"}}}]}))
        .expect(Method::Get, "dataConnectors", 200, json!({"value": [{"kind": "MicrosoftThreatProtection"}]}))
        // Seen connected: kept for later checks (an output, not a change).
        .expect(Method::Get, "/subscriptions/x/ws", 200, json!({"properties": {"customerId": "c1"}}))
        .expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": [{"subscriptionId": "s", "resourceGroup": "rg"}]}));
    let steps: Vec<Box<dyn Step>> = vec![
        Box::new(DefenderIntuneConnection),
        Box::new(MdeOnboardingPolicy),
        Box::new(secops::DefenderPortalConnect),
        Box::new(secops::DefenderUrbac),
        Box::new(secops::Perception),
    ];
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    for id in ["defender-intune", "mde-onboarding", "defender-portal", "defender-urbac", "perception"] {
        assert_eq!(journal.step_state("abc123", id).unwrap(), StepState::Done, "{id}");
    }
    assert!(journal.open_entries("abc123").unwrap().is_empty(), "nothing pre-existing may be journaled");
    for method in [Method::Post, Method::Patch, Method::Put, Method::Delete] {
        assert!(api.calls.lock().unwrap().iter().all(|(m, u, _)| *m != method || u.contains("ResourceGraph")), "no writes for reused config");
    }
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert!(report.residuals.is_empty());
}

#[tokio::test]
async fn the_plan_reports_each_step_as_it_is_read() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let catalog = steps::catalog();
    let seen = std::sync::Mutex::new(Vec::new());
    let plan = crate::engine::plan_with_progress(&lab(), &api, &journal, &catalog, |n, total, _| seen.lock().unwrap().push((n, total))).await.unwrap();
    let seen = seen.into_inner().unwrap();
    assert_eq!(plan.len(), catalog.len());
    assert_eq!(seen.len(), catalog.len());
    assert_eq!(seen.last(), Some(&(catalog.len(), catalog.len())));
}

#[tokio::test]
async fn a_step_whose_prerequisite_is_still_to_do_is_never_your_turn() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", "defender-portal", StepState::WaitingForUser, "Finish this step in the portal").unwrap();
    let catalog = steps::catalog();
    let plan = crate::engine::plan(&lab(), &api, &journal, &catalog).await.unwrap();
    let step = plan.iter().find(|p| p.info.id == "defender-portal").unwrap();
    assert_eq!(step.state, StepState::Pending);
    match &step.inspection {
        Inspection::Needed { changes } => assert!(changes[0].starts_with("Runs after"), "{changes:?}"),
        other => panic!("expected Needed, got {other:?}"),
    }
}

/// A portal step whose change the tenant never shows.
struct NeverVisible;

#[async_trait::async_trait]
impl Step for NeverVisible {
    fn info(&self) -> StepInfo { secops::DefenderUrbac.info() }
    async fn inspect(&self, _: &StepCtx<'_>) -> Result<Inspection, String> { Ok(Inspection::Needed { changes: vec![] }) }
    async fn apply(&self, _: &StepCtx<'_>) -> Result<String, String> { Ok(String::new()) }
}

#[tokio::test]
async fn verify_keeps_the_steps_own_instruction() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", "defender-urbac", StepState::WaitingForUser, "Ask a subscription Owner to grant you Owner.").unwrap();
    for _ in 0..4 {
        api.expect(Method::Get, "roleManagement/defender", 403, json!({"error": {"code": "Forbidden"}}));
    }
    assert!(!confirm_guided(&lab(), &api, &journal, &NeverVisible, false).await.unwrap());
    let row = journal.steps("abc123").unwrap().into_iter().find(|r| r.step_id == "defender-urbac").unwrap();
    assert_eq!(row.message, "Ask a subscription Owner to grant you Owner.");
}

/// A waiting step with no words of its own gets them from a check that saw
/// nothing yet. They give no interval: how often the app checks again
/// depends on whether a run is going. Check now is the one button they name.
#[tokio::test]
async fn a_check_that_sees_nothing_yet_says_so_on_a_step_with_no_words_of_its_own() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", "defender-urbac", StepState::WaitingForUser, "").unwrap();
    assert!(!confirm_guided(&lab(), &api, &journal, &NeverVisible, false).await.unwrap());
    let row = journal.steps("abc123").unwrap().into_iter().find(|r| r.step_id == "defender-urbac").unwrap();
    assert_eq!(row.state, StepState::WaitingForUser);
    assert_eq!(row.message, "Not done yet. Finish the steps below; the app checks again by itself, or choose Check now in a few minutes.");
}

#[tokio::test]
async fn cli_and_window_count_the_same_remaining_cost() {
    let journal = Journal::in_memory().unwrap();
    let api = FakeApi::lenient();
    let mut ctx = lab();
    ctx.options.include_vm = true;
    let plan = plan(&ctx, &api, &journal, &steps::catalog()).await.unwrap();
    let cost = remaining_cost(&plan, &[]);
    assert!(cost.iter().any(|(t, usd)| *usd == 1 && t.contains("model")), "the Foundry model is priced: {cost:?}");
    assert!(remaining_cost(&plan, &["lab-group".to_string()]).is_empty());
}

/// A test step: fixed id and dependencies, a fixed inspection, and an
/// optional verify error.
struct Probe {
    id: &'static str,
    deps: &'static [&'static str],
    mode: StepMode,
    done: bool,
    verify_error: bool,
}

#[async_trait::async_trait]
impl Step for Probe {
    fn info(&self) -> StepInfo {
        StepInfo { id: self.id, mode: self.mode, depends_on: self.deps, ..secops::DefenderUrbac.info() }
    }
    async fn inspect(&self, _: &StepCtx<'_>) -> Result<Inspection, String> {
        Ok(if self.done { Inspection::Done { evidence: "built".into() } } else { Inspection::Needed { changes: vec![] } })
    }
    async fn apply(&self, _: &StepCtx<'_>) -> Result<String, String> {
        Ok("Applied.".into())
    }
    async fn verify(&self, _: &StepCtx<'_>) -> Result<bool, String> {
        if self.verify_error { Err("verify blew up".into()) } else { Ok(true) }
    }
}

/// A step whose change Microsoft settles for a while: SETTLING until asked `ready_after` times.
struct Settles {
    asked: std::sync::atomic::AtomicU32,
    ready_after: u32,
}

#[async_trait::async_trait]
impl Step for Settles {
    fn info(&self) -> StepInfo {
        StepInfo { id: "settles", mode: StepMode::Auto, depends_on: &[], ..secops::DefenderUrbac.info() }
    }
    async fn inspect(&self, _: &StepCtx<'_>) -> Result<Inspection, String> {
        Ok(Inspection::Needed { changes: vec![] })
    }
    async fn apply(&self, _: &StepCtx<'_>) -> Result<String, String> {
        let asked = self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        if asked < self.ready_after { Err(format!("{}The new deployment does not answer yet.", super::SETTLING)) } else { Ok("Answered.".into()) }
    }
    async fn verify(&self, _: &StepCtx<'_>) -> Result<bool, String> {
        Ok(true)
    }
}

#[tokio::test]
async fn a_step_microsoft_still_settles_is_asked_again_after_the_others() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let steps: Vec<Box<dyn Step>> = vec![
        Box::new(Settles { asked: 0.into(), ready_after: 3 }),
        Box::new(Probe { id: "other", deps: &[], mode: StepMode::Auto, done: false, verify_error: false }),
    ];
    let mut seen = Vec::new();
    hydrate(&lab(), &api, &journal, &steps, &[], |u| seen.push((u.step_id, u.state, u.message))).await.unwrap();
    assert_eq!(journal.step_state("abc123", "settles").unwrap(), StepState::Done);
    let first = seen.iter().position(|(id, state, message)| id == "settles" && *state == StepState::Pending && message.ends_with("The app asks again at the end of this run.")).expect("left for later");
    let other = seen.iter().position(|(id, state, _)| id == "other" && *state == StepState::Done).unwrap();
    let done = seen.iter().position(|(id, state, _)| id == "settles" && *state == StepState::Done).unwrap();
    assert!(first < other && other < done, "the other step is built first: {seen:?}");

    // Still settling after every round: failed, with the step's own words and no marker.
    let journal = Journal::in_memory().unwrap();
    let steps: Vec<Box<dyn Step>> = vec![Box::new(Settles { asked: 0.into(), ready_after: 100 })];
    let error = hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap_err();
    assert!(error.contains("does not answer yet") && !error.contains("SETTLING"), "{error}");
    let row = journal.steps("abc123").unwrap().into_iter().find(|r| r.step_id == "settles").unwrap();
    assert_eq!(row.state, StepState::Failed);
    assert_eq!(row.message, "The new deployment does not answer yet. Choose Continue hydrating in a few minutes to ask again.", "the button is named only once the run has given up");
    assert!(error.ends_with("Choose Continue hydrating in a few minutes to ask again."), "{error}");
}

/// A guided step you confirm (I've done it) while the run is looking at it.
struct ConfirmedMeanwhile;

#[async_trait::async_trait]
impl Step for ConfirmedMeanwhile {
    fn info(&self) -> StepInfo {
        StepInfo { id: "approval", mode: StepMode::Guided, depends_on: &[], ..secops::DefenderUrbac.info() }
    }
    async fn inspect(&self, _: &StepCtx<'_>) -> Result<Inspection, String> {
        Ok(Inspection::Needed { changes: vec![] })
    }
    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        ctx.journal.set_step(&ctx.lab.lab_id, "approval", StepState::Done, "Confirmed by you.")?;
        Ok("Waiting for you to confirm.".into())
    }
}

#[tokio::test]
async fn a_step_confirmed_while_the_run_looks_at_it_stays_done_and_the_run_goes_on() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let steps: Vec<Box<dyn Step>> = vec![
        Box::new(ConfirmedMeanwhile),
        Box::new(Probe { id: "after", deps: &["approval"], mode: StepMode::Auto, done: false, verify_error: false }),
    ];
    let mut seen = Vec::new();
    hydrate(&lab(), &api, &journal, &steps, &[], |u| seen.push((u.step_id, u.state))).await.unwrap();
    assert_eq!(journal.step_state("abc123", "approval").unwrap(), StepState::Done, "not put back to waiting");
    assert!(seen.contains(&("approval".to_owned(), StepState::Done)), "the pages are told: {seen:?}");
    assert_eq!(journal.step_state("abc123", "after").unwrap(), StepState::Done, "the step that waited for it is built in the same run");
}

#[tokio::test]
async fn a_done_dependent_of_a_waiting_step_stays_done() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", "later", StepState::Done, "built earlier").unwrap();
    let steps: Vec<Box<dyn Step>> = vec![
        Box::new(Probe { id: "first", deps: &[], mode: StepMode::Guided, done: false, verify_error: false }),
        Box::new(Probe { id: "later", deps: &["first"], mode: StepMode::Auto, done: true, verify_error: false }),
        Box::new(Probe { id: "fresh", deps: &["first"], mode: StepMode::Auto, done: false, verify_error: false }),
    ];
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    assert_eq!(journal.step_state("abc123", "first").unwrap(), StepState::WaitingForUser);
    assert_eq!(journal.step_state("abc123", "later").unwrap(), StepState::Done, "a built step is never downgraded");
    assert_eq!(journal.step_state("abc123", "fresh").unwrap(), StepState::Pending);
}

/// A step left to you: the tenant shows it done once `done` is set (you did it in the portal).
struct YourTurn {
    done: std::sync::Arc<std::sync::atomic::AtomicBool>,
    checks: std::sync::Arc<std::sync::atomic::AtomicU32>,
}

#[async_trait::async_trait]
impl Step for YourTurn {
    fn info(&self) -> StepInfo {
        StepInfo { id: "yours", mode: StepMode::Guided, depends_on: &[], ..secops::DefenderPortalConnect.info() }
    }
    async fn inspect(&self, _: &StepCtx<'_>) -> Result<Inspection, String> {
        Ok(Inspection::Needed { changes: vec![] })
    }
    async fn apply(&self, _: &StepCtx<'_>) -> Result<String, String> {
        Ok(String::new())
    }
    async fn verify(&self, _: &StepCtx<'_>) -> Result<bool, String> {
        self.checks.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(self.done.load(std::sync::atomic::Ordering::SeqCst))
    }
}

/// A step that takes `takes` to build; with `finishes`, you finish your portal step while it works.
struct Works {
    id: &'static str,
    mode: StepMode,
    takes: Duration,
    finishes: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    stops: bool,
}

#[async_trait::async_trait]
impl Step for Works {
    fn info(&self) -> StepInfo {
        StepInfo { id: self.id, mode: self.mode, depends_on: &[], ..secops::DefenderUrbac.info() }
    }
    async fn inspect(&self, _: &StepCtx<'_>) -> Result<Inspection, String> {
        Ok(Inspection::Needed { changes: vec![] })
    }
    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        if let Some(done) = &self.finishes {
            done.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        if self.stops {
            super::stop::request(&ctx.lab.lab_id)?;
            // The step does not notice the stop at once: the run looks back
            // several times while the stop is asked for.
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
        super::stop::pause(&ctx.lab.lab_id, self.takes).await?;
        Ok("Applied.".into())
    }
    async fn verify(&self, _: &StepCtx<'_>) -> Result<bool, String> {
        Ok(true)
    }
}

fn your_turn() -> (YourTurn, std::sync::Arc<std::sync::atomic::AtomicBool>, std::sync::Arc<std::sync::atomic::AtomicU32>) {
    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let checks = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    (YourTurn { done: done.clone(), checks: checks.clone() }, done, checks)
}

#[tokio::test]
async fn a_step_you_finish_while_another_waits_on_microsoft_is_seen_and_what_waited_for_it_is_built() {
    super::runner::LOOK_BACK_IN_TEST.with(|every| every.set(Some(Duration::from_millis(5))));
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let (yours, done, _) = your_turn();
    let steps: Vec<Box<dyn Step>> = vec![
        Box::new(yours),
        Box::new(Probe { id: "after-yours", deps: &["yours"], mode: StepMode::Auto, done: false, verify_error: false }),
        // An hour-long wait in a real lab: you finish your step right after it starts.
        Box::new(Works { id: "waits", mode: StepMode::Wait, takes: Duration::from_millis(400), finishes: Some(done), stops: false }),
    ];
    let mut seen = Vec::new();
    hydrate(&lab(), &api, &journal, &steps, &[], |u| seen.push((u.step_id, u.state))).await.unwrap();
    for step in ["yours", "after-yours", "waits"] {
        assert_eq!(journal.step_state("abc123", step).unwrap(), StepState::Done, "{step}");
    }
    let at = |step: &str| seen.iter().position(|(id, state)| id == step && *state == StepState::Done).unwrap();
    assert!(at("yours") < at("after-yours"), "the pages are told your step is done first: {seen:?}");
    assert!(at("after-yours") < at("waits"), "built while the wait went on, not after it: {seen:?}");
}

#[tokio::test]
async fn a_run_looks_back_between_its_steps_too() {
    super::runner::LOOK_BACK_IN_TEST.with(|every| every.set(Some(Duration::from_millis(5))));
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let (yours, done, _) = your_turn();
    let steps: Vec<Box<dyn Step>> = vec![
        Box::new(yours),
        Box::new(Probe { id: "after-yours", deps: &["yours"], mode: StepMode::Auto, done: false, verify_error: false }),
        Box::new(Works { id: "builds", mode: StepMode::Auto, takes: Duration::from_millis(30), finishes: Some(done), stops: false }),
        Box::new(Works { id: "last", mode: StepMode::Auto, takes: Duration::from_millis(1), finishes: None, stops: false }),
    ];
    let mut seen = Vec::new();
    hydrate(&lab(), &api, &journal, &steps, &[], |u| seen.push((u.step_id, u.state))).await.unwrap();
    assert_eq!(journal.step_state("abc123", "after-yours").unwrap(), StepState::Done, "built in the same run: {seen:?}");
    let at = |step: &str| seen.iter().position(|(id, state)| id == step && *state == StepState::Done).unwrap();
    assert!(at("after-yours") < at("last"), "before the next step, not at the end: {seen:?}");
}

#[tokio::test]
async fn a_step_you_finish_during_the_last_step_is_still_picked_up_before_the_run_ends() {
    super::runner::LOOK_BACK_IN_TEST.with(|every| every.set(Some(Duration::from_millis(5))));
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let (yours, done, _) = your_turn();
    let steps: Vec<Box<dyn Step>> = vec![
        Box::new(yours),
        Box::new(Probe { id: "after-yours", deps: &["yours"], mode: StepMode::Auto, done: false, verify_error: false }),
        Box::new(Works { id: "last", mode: StepMode::Auto, takes: Duration::from_millis(30), finishes: Some(done), stops: false }),
    ];
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    assert_eq!(journal.step_state("abc123", "yours").unwrap(), StepState::Done);
    assert_eq!(journal.step_state("abc123", "after-yours").unwrap(), StepState::Done);
}

#[tokio::test]
async fn a_short_run_does_not_ask_about_your_step_again() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let (yours, _, checks) = your_turn();
    let steps: Vec<Box<dyn Step>> = vec![
        Box::new(yours),
        Box::new(Probe { id: "after-yours", deps: &["yours"], mode: StepMode::Auto, done: false, verify_error: false }),
        Box::new(Probe { id: "other", deps: &[], mode: StepMode::Auto, done: false, verify_error: false }),
    ];
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    assert_eq!(checks.load(std::sync::atomic::Ordering::SeqCst), 0, "asked once a minute, not at every step");
    assert_eq!(journal.step_state("abc123", "yours").unwrap(), StepState::WaitingForUser);
    let waiting = journal.steps("abc123").unwrap().into_iter().find(|s| s.step_id == "after-yours").unwrap();
    assert_eq!(waiting.state, StepState::Pending);
    assert!(waiting.message.starts_with("Runs after '"), "{}", waiting.message);
    assert_eq!(journal.step_state("abc123", "other").unwrap(), StepState::Done);
}

/// A portal step the app can check says who checks it and when. While a run
/// is going only the run looks, between two of its steps: it looks into few
/// of them (those whose mode is Wait, and not when one is built after a step
/// you finished), so the step promises no more than that and says a long
/// step can delay it. The Hydrate page's own check, every 20 seconds, starts
/// when the run has ended.
#[tokio::test]
async fn a_step_left_to_you_says_how_often_it_is_checked_during_a_run_and_after() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let (yours, _, _) = your_turn();
    let steps: Vec<Box<dyn Step>> = vec![Box::new(yours)];
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    let asked = journal.steps("abc123").unwrap().into_iter().find(|s| s.step_id == "yours").unwrap();
    assert_eq!(asked.state, StepState::WaitingForUser);
    assert_eq!(
        asked.message,
        "Do this in the portal (the steps are below). The app checks it by itself and marks it done: a run that is still going looks at it between its steps, so a long step can delay that, and the Hydrate page checks every 20 seconds once the run has ended. A run that is still going then builds the steps that wait for it; once it has ended, choose Continue hydrating. Check now checks at once."
    );
    // No interval is promised inside a step: the run looks into few of them.
    assert!(!asked.message.contains("once a minute") && !asked.message.contains("waits on Microsoft"), "{}", asked.message);
}

/// What a step left to you says about its own check is true while a run is
/// going and after it. The Hydrate page's 20 seconds hold only once the run
/// has ended, and Continue hydrating is off while one is going, when the
/// run builds what waited itself. So the step's own words, its reason and
/// the last click of its guide name neither as the only way.
#[test]
fn what_a_checked_step_says_about_its_check_is_true_during_a_run_and_after() {
    use crate::engine::{guides, juice, juice_waf};
    let waiting = [juice::DNS_WAITING, juice_waf::DNS_WAITING];
    let reasons = [juice::JuiceDns.info().why, juice_waf::JuiceWafDns.info().why];
    // The portal steps that are done once the tenant shows your change: the app sees that by itself.
    let seen_done = ["defender-portal", "operator-roles", "gsa-tenant"];
    let back: Vec<&str> = seen_done.iter().chain(&["juice-dns", "juice-waf-dns"]).map(|step| guides::for_step(step).last().unwrap().action).collect();
    for text in waiting.iter().chain(&reasons).chain(&back) {
        assert!(text.contains("by itself"), "{text}");
        assert!(!text.contains("20 seconds") && !text.contains("once a minute"), "{text}");
        // The button is named only with what a run that is still going does instead.
        assert!(!text.contains("Continue hydrating") || text.to_lowercase().contains("a run that is still going"), "{text}");
    }
    for text in waiting {
        assert!(text.contains(" A run that is still going then goes on with the next step; once it has ended, choose Continue hydrating. "), "{text}");
        assert!(text.ends_with(" Check now checks at once."), "{text}");
    }
    for step in seen_done {
        assert_eq!(guides::for_step(step).last().unwrap().action, "Come back here. The app checks it by itself.", "{step}");
    }
}

/// While a step's change is checked, its result is followed by one word. The
/// word stands after the result's last sentence, so the window can show it
/// in the user's language whatever the result says.
#[tokio::test]
async fn a_step_being_verified_shows_its_result_and_then_the_word_for_it() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let steps: Vec<Box<dyn Step>> = vec![Box::new(Probe { id: "built", deps: &[], mode: StepMode::Auto, done: false, verify_error: false })];
    let mut seen = Vec::new();
    hydrate(&lab(), &api, &journal, &steps, &[], |u| seen.push((u.state, u.message))).await.unwrap();
    assert_eq!(
        seen,
        vec![
            (StepState::Running, "Checking current state…".to_owned()),
            (StepState::Running, "Applying…".to_owned()),
            (StepState::Running, "Applied. Verifying…".to_owned()),
            (StepState::Done, "Applied.".to_owned()),
        ]
    );
}

/// A step that builds nothing and gives `result` as what it did.
struct Says {
    id: &'static str,
    result: &'static str,
}

#[async_trait::async_trait]
impl Step for Says {
    fn info(&self) -> StepInfo {
        StepInfo { id: self.id, mode: StepMode::Auto, depends_on: &[], ..secops::DefenderUrbac.info() }
    }
    async fn inspect(&self, _: &StepCtx<'_>) -> Result<Inspection, String> {
        Ok(Inspection::Needed { changes: vec![] })
    }
    async fn apply(&self, _: &StepCtx<'_>) -> Result<String, String> {
        Ok(self.result.into())
    }
    async fn verify(&self, _: &StepCtx<'_>) -> Result<bool, String> {
        Ok(true)
    }
}

/// A result that is a list with no full stop of its own (the admin roles
/// step's) is closed before the word, so the word is a sentence of its own
/// and not the end of the list's last item. The result itself stays as written.
#[tokio::test]
async fn a_list_result_is_closed_before_the_word_for_checking_it() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let steps: Vec<Box<dyn Step>> = vec![Box::new(Says { id: "lists", result: "Security Administrator: already held; Owner on the subscription: assigned" })];
    let mut seen = Vec::new();
    hydrate(&lab(), &api, &journal, &steps, &[], |u| seen.push((u.state, u.message))).await.unwrap();
    assert_eq!(
        seen[2..],
        [
            (StepState::Running, "Security Administrator: already held; Owner on the subscription: assigned. Verifying…".to_owned()),
            (StepState::Done, "Security Administrator: already held; Owner on the subscription: assigned".to_owned()),
        ]
    );
}

/// A result that ends in a closing quote (the weather check's ends with the
/// agent's answer in quotes) gets no full stop before the word. The window
/// ends a sentence at the quote, and finds the result's text only when
/// nothing stands between the quote and the word.
#[tokio::test]
async fn a_result_that_ends_in_a_quote_gets_no_full_stop_before_the_word_for_checking_it() {
    const STOP_INSIDE: &str = "Agent e7lab-abc123-helpdesk calls weather_get_current_weather through the gateway with its own Entra agent identity. Weather check passed: asked about the weather in Seattle, the agent called weather_get_current_weather through the gateway and answered \"It is 8 degrees.\"";
    const NO_STOP: &str = "Weather check passed: asked about the weather in Seattle, the agent called weather_get_current_weather through the gateway and answered \"8 degrees, light rain\"";
    const CURLY: &str = "The agent answered “It is 8 degrees.”";
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let steps: Vec<Box<dyn Step>> = vec![
        Box::new(Says { id: "stop-inside", result: STOP_INSIDE }),
        Box::new(Says { id: "no-stop", result: NO_STOP }),
        Box::new(Says { id: "curly", result: CURLY }),
    ];
    let mut seen = Vec::new();
    hydrate(&lab(), &api, &journal, &steps, &[], |u| seen.push((u.step_id, u.message))).await.unwrap();
    for (id, result) in [("stop-inside", STOP_INSIDE), ("no-stop", NO_STOP), ("curly", CURLY)] {
        let shown: Vec<&str> = seen.iter().filter(|(step, _)| step == id).map(|(_, message)| message.as_str()).collect();
        assert_eq!(shown[2..], [format!("{result} Verifying…").as_str(), result], "{id}");
    }
}

#[tokio::test]
async fn a_stop_while_a_step_waits_builds_nothing_more() {
    super::runner::LOOK_BACK_IN_TEST.with(|every| every.set(Some(Duration::from_millis(5))));
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let mut lab = lab();
    lab.lab_id = format!("stoplook{}", std::process::id());
    let (yours, done, checks) = your_turn();
    let steps: Vec<Box<dyn Step>> = vec![
        Box::new(yours),
        Box::new(Probe { id: "after-yours", deps: &["yours"], mode: StepMode::Auto, done: false, verify_error: false }),
        // You finish your step and press Stop while this one waits.
        Box::new(Works { id: "waits", mode: StepMode::Wait, takes: Duration::from_secs(30), finishes: Some(done), stops: true }),
    ];
    let started = std::time::Instant::now();
    let err = hydrate(&lab, &api, &journal, &steps, &[], |_| {}).await.unwrap_err();
    assert!(super::stop::is_stopped(&err), "{err}");
    assert!(started.elapsed() < Duration::from_secs(10), "the wait ends at the stop");
    // The run looked back while the stop was asked for (every 5 ms for 60 ms):
    // it asked nothing of the tenant and started nothing, though your step was done.
    assert_eq!(checks.load(std::sync::atomic::Ordering::SeqCst), 0, "nothing is asked after a stop");
    assert_eq!(journal.step_state(&lab.lab_id, "yours").unwrap(), StepState::WaitingForUser);
    assert_eq!(journal.step_state(&lab.lab_id, "after-yours").unwrap(), StepState::Pending, "nothing new is started after a stop");
    assert_eq!(journal.step_state(&lab.lab_id, "waits").unwrap(), StepState::Pending, "the step under way is to build again, not failed");
}

/// Another computer takes the lab over while a step waits: the run ends with
/// where it was (the window's end notice reads that), and the step's row
/// keeps the reason alone, which the window has a text for.
#[tokio::test]
async fn a_take_over_met_in_a_step_s_wait_leaves_the_reason_on_its_row() {
    struct TakenOver;
    #[async_trait::async_trait]
    impl Step for TakenOver {
        fn info(&self) -> StepInfo {
            StepInfo { id: "taken", mode: StepMode::Wait, depends_on: &[], ..secops::DefenderUrbac.info() }
        }
        async fn inspect(&self, _: &StepCtx<'_>) -> Result<Inspection, String> {
            Ok(Inspection::Needed { changes: vec![] })
        }
        async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
            super::stop::request_because(&ctx.lab.lab_id, "Lab abc123 was run on DESKTOP-B while this computer was asleep or offline. Choose Continue hydrating here once DESKTOP-B is done.")?;
            super::stop::pause(&ctx.lab.lab_id, Duration::from_secs(30)).await?;
            Ok("Applied.".into())
        }
        async fn verify(&self, _: &StepCtx<'_>) -> Result<bool, String> {
            Ok(true)
        }
    }
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let mut lab = lab();
    lab.lab_id = format!("takenwait{}", std::process::id());
    let steps: Vec<Box<dyn Step>> = vec![Box::new(TakenOver)];
    let mut seen = Vec::new();
    let err = hydrate(&lab, &api, &journal, &steps, &[], |u| seen.push((u.state, u.message))).await.unwrap_err();
    super::stop::clear(&lab.lab_id);
    let why = "Lab abc123 was run on DESKTOP-B while this computer was asleep or offline. Choose Continue hydrating here once DESKTOP-B is done.";
    assert_eq!(err, format!("{} before the next check: {why}", super::stop::TAKEN));
    assert_eq!(seen.last().unwrap(), &(StepState::Pending, why.to_owned()), "{seen:?}");
    let kept = journal.steps(&lab.lab_id).unwrap().into_iter().find(|step| step.step_id == "taken").unwrap();
    assert_eq!((kept.state, kept.message.as_str()), (StepState::Pending, why));
}

/// A step whose block ends the run, as a persona of another lab does.
struct EndsRun;

#[async_trait::async_trait]
impl Step for EndsRun {
    fn info(&self) -> StepInfo {
        StepInfo { id: "ends-run", mode: StepMode::Auto, depends_on: &["yours"], ..secops::DefenderUrbac.info() }
    }
    fn block_ends_run(&self, _: &str) -> bool {
        true
    }
    async fn inspect(&self, _: &StepCtx<'_>) -> Result<Inspection, String> {
        Ok(Inspection::Blocked { reason: "Only you can decide this, so this run built nothing more.".into() })
    }
    async fn apply(&self, _: &StepCtx<'_>) -> Result<String, String> {
        Ok("Applied.".into())
    }
    async fn verify(&self, _: &StepCtx<'_>) -> Result<bool, String> {
        Ok(true)
    }
}

/// What ends a run is met while a waiting step looks back (you finished
/// your step, and the step that waited for it finds a block that ends the
/// run): the step in hand is let finish, then the run ends with that
/// reason. It is not filed as one failure among others while the run
/// builds everything after it.
#[tokio::test]
async fn what_ends_a_run_during_a_look_back_ends_it_when_the_step_in_hand_has_ended() {
    super::runner::LOOK_BACK_IN_TEST.with(|every| every.set(Some(Duration::from_millis(5))));
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let (yours, done, _) = your_turn();
    let steps: Vec<Box<dyn Step>> = vec![
        Box::new(yours),
        Box::new(EndsRun),
        Box::new(Works { id: "waits", mode: StepMode::Wait, takes: Duration::from_millis(80), finishes: Some(done), stops: false }),
        Box::new(Probe { id: "after", deps: &[], mode: StepMode::Auto, done: false, verify_error: false }),
    ];
    let err = hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap_err();
    assert_eq!(err, "Only you can decide this, so this run built nothing more.");
    assert_eq!(journal.step_state("abc123", "waits").unwrap(), StepState::Done, "the step in hand finished");
    assert!(journal.steps("abc123").unwrap().iter().all(|s| s.step_id != "after" || s.state != StepState::Done), "nothing after it was built");
}

#[tokio::test]
async fn a_verify_error_marks_the_step_failed_not_left_running() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let steps: Vec<Box<dyn Step>> = vec![Box::new(Probe { id: "x", deps: &[], mode: StepMode::Auto, done: false, verify_error: true })];
    assert!(hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.is_err());
    assert_eq!(journal.step_state("abc123", "x").unwrap(), StepState::Failed);
}

#[tokio::test]
async fn i_have_done_it_is_refused_on_automatic_steps_and_steps_not_waiting() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let auto = Probe { id: "auto", deps: &[], mode: StepMode::Auto, done: false, verify_error: false };
    assert!(confirm_guided(&lab(), &api, &journal, &auto, true).await.is_err());
    let guided = Probe { id: "guided", deps: &[], mode: StepMode::Guided, done: false, verify_error: false };
    assert!(confirm_guided(&lab(), &api, &journal, &guided, true).await.is_err(), "never asked of the user yet");
    assert!(journal.output("abc123", "attested:guided").unwrap().is_none());
    assert!(api.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_tenant_change_is_recorded_before_it_is_made_and_dropped_when_it_fails() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "groupId", "g1").unwrap();
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "tap-policy" };
    api.expect(Method::Get, "TemporaryAccessPass", 200, json!({"state": "disabled", "includeTargets": []}))
        .expect(Method::Patch, "TemporaryAccessPass", 400, json!({"error": {"message": "Bad request"}}));
    assert!(TapPolicy.apply(&ctx).await.is_err());
    // The change was not made: nothing is left to undo.
    assert!(journal.open_entries("abc123").unwrap().is_empty());
}

#[tokio::test]
async fn a_step_left_running_by_a_stopped_app_is_shown_as_interrupted() {
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", "lab-group", StepState::Running, "Applying…").unwrap();
    super::mark_interrupted(&journal, "abc123").unwrap();
    assert_eq!(journal.step_state("abc123", "lab-group").unwrap(), StepState::Failed);
    assert!(journal.steps("abc123").unwrap()[0].message.starts_with("Interrupted"));
    // One Microsoft was still settling waits for you now, not for that run's end.
    journal.set_step("abc123", "lab-group", StepState::Pending, "Defender is still turning on. The app asks again at the end of this run.").unwrap();
    super::mark_interrupted(&journal, "abc123").unwrap();
    let step = &journal.steps("abc123").unwrap()[0];
    assert_eq!((&step.state, step.message.as_str()), (&StepState::Pending, "Defender is still turning on. Choose Continue hydrating to ask again."));
}

#[tokio::test]
async fn a_refused_create_leaves_nothing_to_undo() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "lab-group" };
    api.expect(Method::Get, "/groups?$filter", 200, json!({"value": []}))
        .expect(Method::Post, "/v1.0/groups", 400, json!({"error": {"code": "Request_BadRequest"}}));
    assert!(LabGroup.apply(&ctx).await.is_err());
    assert!(journal.open_entries("abc123").unwrap().is_empty());
}

struct AsksToStop;

#[async_trait::async_trait]
impl Step for AsksToStop {
    fn info(&self) -> StepInfo {
        StepInfo { id: "asks", mode: StepMode::Auto, depends_on: &[], ..secops::DefenderUrbac.info() }
    }
    async fn inspect(&self, _: &StepCtx<'_>) -> Result<Inspection, String> {
        Ok(Inspection::Needed { changes: vec![] })
    }
    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        // The person presses Stop while this step works.
        super::stop::request(&ctx.lab.lab_id)?;
        Ok("Applied.".into())
    }
    async fn verify(&self, _: &StepCtx<'_>) -> Result<bool, String> {
        Ok(true)
    }
}

#[tokio::test]
async fn stop_finishes_the_current_step_and_builds_no_more() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let mut lab = lab();
    lab.lab_id = format!("stoprun{}", std::process::id());
    let steps: Vec<Box<dyn Step>> = vec![
        Box::new(AsksToStop),
        Box::new(Probe { id: "next", deps: &[], mode: StepMode::Auto, done: false, verify_error: false }),
    ];
    let err = hydrate(&lab, &api, &journal, &steps, &[], |_| {}).await.unwrap_err();
    assert!(super::stop::is_stopped(&err), "{err}");
    assert_eq!(journal.step_state(&lab.lab_id, "asks").unwrap(), StepState::Done, "the step under way is finished, not cut");
    assert_ne!(journal.step_state(&lab.lab_id, "next").unwrap(), StepState::Done);
    assert!(!super::stop::requested(&lab.lab_id), "the request is used up");
}

struct NeedsLicense;

#[async_trait::async_trait]
impl Step for NeedsLicense {
    fn info(&self) -> StepInfo {
        StepInfo { id: "licensed", depends_on: &[], mode: StepMode::Auto, ..secops::DefenderUrbac.info() }
    }
    async fn inspect(&self, _: &StepCtx<'_>) -> Result<Inspection, String> {
        Ok(Inspection::Blocked { reason: "License missing.".into() })
    }
    async fn apply(&self, _: &StepCtx<'_>) -> Result<String, String> {
        Err("a blocked step is never applied".into())
    }
    async fn verify(&self, _: &StepCtx<'_>) -> Result<bool, String> {
        Ok(false)
    }
}

#[tokio::test]
async fn a_blocked_step_is_your_turn_not_a_failure() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let steps: Vec<Box<dyn Step>> = vec![
        Box::new(NeedsLicense),
        Box::new(Probe { id: "needs-license", deps: &["licensed"], mode: StepMode::Auto, done: false, verify_error: false }),
        Box::new(Probe { id: "independent", deps: &[], mode: StepMode::Auto, done: false, verify_error: false }),
    ];
    let mut updates = Vec::new();
    // Continue hydrating ends without an error: the rest was built.
    hydrate(&lab(), &api, &journal, &steps, &[], |u| updates.push(u)).await.unwrap();
    assert_eq!(journal.step_state("abc123", "licensed").unwrap(), StepState::Pending, "still to do, not failed");
    assert_eq!(super::blocked_steps(&journal, "abc123").unwrap(), vec![("licensed".to_owned(), "License missing.".to_owned())]);
    assert!(updates.iter().any(|u| u.step_id == "licensed" && u.state == StepState::Pending && u.message == "Blocked: License missing."));
    assert!(updates.iter().all(|u| u.state != StepState::Failed));
    assert_eq!(journal.step_state("abc123", "needs-license").unwrap(), StepState::Pending, "waits for it");
    assert_eq!(journal.step_state("abc123", "independent").unwrap(), StepState::Done, "built although an earlier step is blocked");
    // The plan shows it blocked again, with its reason, and no stale message.
    let planned = plan(&lab(), &api, &journal, &steps).await.unwrap();
    assert!(matches!(&planned[0].inspection, Inspection::Blocked { reason } if reason == "License missing."));
    assert_eq!(planned[0].state, StepState::Pending);
    assert_eq!(planned[0].message, "");
    // A failure alongside it still fails the run, and only the failure is named.
    let journal = Journal::in_memory().unwrap();
    let steps: Vec<Box<dyn Step>> = vec![Box::new(NeedsLicense), Box::new(Probe { id: "broken", deps: &[], mode: StepMode::Auto, done: false, verify_error: true })];
    let err = hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap_err();
    assert!(err.contains("verify blew up") && !err.contains("License missing"), "{err}");
}

#[tokio::test]
async fn a_failed_step_holds_back_only_its_dependants() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let steps: Vec<Box<dyn Step>> = vec![
        Box::new(Probe { id: "broken", deps: &[], mode: StepMode::Auto, done: false, verify_error: true }),
        Box::new(Probe { id: "needs-broken", deps: &["broken"], mode: StepMode::Auto, done: false, verify_error: false }),
        Box::new(Probe { id: "independent", deps: &[], mode: StepMode::Auto, done: false, verify_error: false }),
    ];
    let err = hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap_err();
    assert!(err.contains("verify blew up"), "{err}");
    assert_eq!(journal.step_state("abc123", "broken").unwrap(), StepState::Failed);
    assert_eq!(journal.step_state("abc123", "needs-broken").unwrap(), StepState::Pending);
    assert_eq!(journal.step_state("abc123", "independent").unwrap(), StepState::Done, "built although an earlier step failed");
}

#[tokio::test]
async fn an_app_built_step_waiting_for_you_is_done_once_the_tenant_shows_it() {
    // operator-roles waits for a subscription Owner: Check now (and the
    // 20-second check) must be able to finish it, and the plan must not keep
    // showing it as your turn.
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", "auto", StepState::WaitingForUser, "Ask a subscription Owner to add you.").unwrap();
    let waiting = Probe { id: "auto", deps: &[], mode: StepMode::Auto, done: false, verify_error: false };
    assert!(!confirm_guided(&lab(), &api, &journal, &waiting, false).await.unwrap());
    assert_eq!(journal.step_state("abc123", "auto").unwrap(), StepState::WaitingForUser);
    let steps: Vec<Box<dyn Step>> = vec![Box::new(Probe { id: "auto", deps: &[], mode: StepMode::Auto, done: true, verify_error: false })];
    let planned = plan(&lab(), &api, &journal, &steps).await.unwrap();
    assert_eq!(planned[0].state, StepState::Done, "the tenant shows it: no longer your turn");
    assert!(confirm_guided(&lab(), &api, &journal, steps[0].as_ref(), false).await.unwrap());
    assert_eq!(journal.step_state("abc123", "auto").unwrap(), StepState::Done);
}

#[tokio::test]
async fn the_plan_says_where_each_change_lands_and_what_the_run_does_there() {
    let api = FakeApi::new();
    api.expect(Method::Get, "/groups?$filter", 200, json!({"value": []}));
    let journal = Journal::in_memory().unwrap();
    let planned = plan(&lab(), &api, &journal, &catalog()).await.unwrap();
    let group = &planned[0];
    assert_eq!((group.scope, group.tenant_wide, group.effect), ("tenant", false, Effect::Create), "a new lab group is the lab's own");
    let tap = &planned[1];
    assert_eq!((tap.scope, tap.tenant_wide, tap.effect), ("tenant", true, Effect::TenantWide), "the access pass policy is a tenant setting");
    let shown = serde_json::to_value(group).unwrap();
    assert_eq!((shown["scope"].as_str(), shown["tenantWide"].as_bool(), shown["effect"].as_str()), (Some("tenant"), Some(false), Some("create")));
}

#[test]
fn each_effect_follows_what_the_plan_read_found() {
    let info = |id: &'static str, mode: StepMode| StepInfo { id, mode, ..secops::DefenderUrbac.info() };
    let done = |evidence: &str| Inspection::Done { evidence: evidence.into() };
    let needed = Inspection::Needed { changes: vec!["x".into()] };
    let auto = info("lab-group", StepMode::Auto);
    assert_eq!(effect_of(&auto, &done("Group exists."), &StepState::Pending), Effect::Reused);
    assert_eq!(effect_of(&auto, &done("Group exists."), &StepState::Done), Effect::Built);
    for skipped in ["VM skipped by choice.", "Licensing skipped by choice.", "Not chosen in Lab options.", "Not chosen: Lab options > Install Claude Desktop and OpenClaw on the VM is off."] {
        assert_eq!(effect_of(&auto, &done(skipped), &StepState::Pending), Effect::Skipped, "{skipped}");
    }
    assert_eq!(effect_of(&auto, &needed, &StepState::Pending), Effect::Create);
    assert_eq!(effect_of(&auto, &needed, &StepState::WaitingForUser), Effect::You, "the app handed you a task");
    assert_eq!(effect_of(&info("perception", StepMode::Guided), &needed, &StepState::Pending), Effect::You);
    assert_eq!(effect_of(&info("gsa-tenant", StepMode::Auto), &needed, &StepState::Pending), Effect::TenantWide);
    assert_eq!(effect_of(&auto, &Inspection::Blocked { reason: "Waits for 'Create the lab resource group'.".into() }, &StepState::Pending), Effect::Waits);
    assert_eq!(effect_of(&auto, &Inspection::Blocked { reason: "No free cores.".into() }, &StepState::Pending), Effect::Blocked);
}

#[test]
fn every_azure_and_tenant_wide_step_is_a_real_step_and_azure_stages_are_azure() {
    let all = steps::catalog();
    let ids: Vec<&str> = all.iter().map(|s| s.info().id).collect();
    for id in AZURE_STEPS.iter().chain(TENANT_WIDE_STEPS) {
        assert!(ids.contains(id), "{id} is not a step");
    }
    for step in &all {
        let info = step.info();
        if matches!(info.stage, "Azure" | "Microsoft Foundry") || info.est_monthly_usd > 0 {
            assert!(AZURE_STEPS.contains(&info.id), "{} changes the subscription", info.id);
        }
        // Only a subscription-wide setting that bills is both: Azure's, and asked about by Dehydrate.
        assert!(!(AZURE_STEPS.contains(&info.id) && TENANT_WIDE_STEPS.contains(&info.id)) || affects(info.id).1, "{} is in both lists", info.id);
    }
}

#[test]
fn the_command_line_summary_counts_each_place_and_never_deletes() {
    let step = |id: &'static str, scope: &'static str, effect: Effect, usd: u32, inspection: Inspection| PlannedStep {
        info: StepInfo { id, est_monthly_usd: usd, ..secops::DefenderUrbac.info() },
        state: StepState::Pending,
        self_attested: false,
        previews: vec![],
        opens_at: 0,
        only_checks: false,
        guide: vec![],
        queries: vec![],
        message: String::new(),
        scope,
        tenant_wide: effect == Effect::TenantWide,
        effect,
        records: vec![],
        left_behind: matches!(&inspection, Inspection::Done { evidence } if crate::engine::left_behind(evidence)),
        inspection,
    };
    let needed = || Inspection::Needed { changes: vec!["x".into()] };
    let plan = vec![
        step("lab-group", "tenant", Effect::Create, 0, needed()),
        step("tap-policy", "tenant", Effect::TenantWide, 0, needed()),
        step("mdm-scope", "tenant", Effect::Reused, 0, Inspection::Done { evidence: "on".into() }),
        step("perception", "tenant", Effect::You, 0, needed()),
        step("session-host", "azure", Effect::Create, 60, needed()),
        step("log-analytics", "azure", Effect::Create, 10, needed()),
        step("foundry-account", "azure", Effect::Blocked, 0, Inspection::Blocked { reason: "quota".into() }),
        step("foundry-project", "azure", Effect::Waits, 0, Inspection::Blocked { reason: "Waits for 'x'.".into() }),
    ];
    let lines = change_summary(&plan);
    assert_eq!(lines[0], "CHANGES Microsoft 365 tenant: 1 new for the lab, 1 tenant-wide setting(s) changed, 1 portal task(s) for you, 1 already there, used as is");
    assert_eq!(lines[1], "CHANGES Azure subscription: 2 new for the lab, 0 already there, used as is, about US$70 a month until you dehydrate");
    assert_eq!(lines[2], "CHANGES blocked: 1 step(s) cannot start yet, 1 more wait for them");
    assert!(lines.last().unwrap().contains("nothing that was there before the lab"));
    assert!(!lines.iter().any(|line| line.contains("still in the lab")), "{lines:?}");

    // An option turned off removes nothing: the summary names what an earlier run left in the lab.
    let off = "Not chosen in Lab options.";
    let left = "Not chosen in Lab options. The lab's Active Directory from an earlier run is still in the lab and costs money: Remove Active Directory on the Dehydrate page removes it, or choose the option again to use it.";
    let plan = vec![
        step("identity-servers", "azure", Effect::Skipped, 0, Inspection::Done { evidence: left.into() }),
        step("identity-domain", "azure", Effect::Skipped, 0, Inspection::Done { evidence: off.into() }),
    ];
    assert!(plan[0].left_behind && !plan[1].left_behind);
    let lines = change_summary(&plan);
    assert_eq!(lines[1], "CHANGES Azure subscription: 0 new for the lab, 0 already there, used as is, 2 off in Lab options, 1 of them still in the lab");
    let title = plan[0].info.title;
    assert_eq!(lines[2], format!("CHANGES off in Lab options but still in the lab: {title}. A run leaves them as they are; each step's line says how to remove it."));
}

/// A step Microsoft did not answer for while planning.
struct Unreadable;

#[async_trait::async_trait]
impl Step for Unreadable {
    fn info(&self) -> StepInfo {
        StepInfo { id: "flaky", depends_on: &[], mode: StepMode::Auto, ..secops::DefenderUrbac.info() }
    }
    async fn inspect(&self, _: &StepCtx<'_>) -> Result<Inspection, String> {
        Err("Microsoft did not answer within 45 seconds.".into())
    }
    async fn apply(&self, _: &StepCtx<'_>) -> Result<String, String> {
        Ok("Applied.".into())
    }
    async fn verify(&self, _: &StepCtx<'_>) -> Result<bool, String> {
        Ok(true)
    }
}

/// A billable step that needs the unreadable one.
struct CostlyAfterFlaky;

#[async_trait::async_trait]
impl Step for CostlyAfterFlaky {
    fn info(&self) -> StepInfo {
        StepInfo { id: "costly", depends_on: &["flaky"], mode: StepMode::Auto, est_monthly_usd: 60, ..secops::DefenderUrbac.info() }
    }
    async fn inspect(&self, _: &StepCtx<'_>) -> Result<Inspection, String> {
        Ok(Inspection::Needed { changes: vec!["Build it".into()] })
    }
    async fn apply(&self, _: &StepCtx<'_>) -> Result<String, String> {
        Ok("Applied.".into())
    }
    async fn verify(&self, _: &StepCtx<'_>) -> Result<bool, String> {
        Ok(true)
    }
}

#[tokio::test]
async fn a_step_after_one_that_could_not_be_read_still_counts_in_the_cost() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let steps: Vec<Box<dyn Step>> = vec![Box::new(Unreadable), Box::new(CostlyAfterFlaky)];
    let planned = plan(&lab(), &api, &journal, &steps).await.unwrap();
    assert!(matches!(&planned[0].inspection, Inspection::Blocked { .. }), "{:?}", planned[0].inspection);
    // The run may well build it (the read can succeed then), so the user sees its cost first.
    assert!(matches!(&planned[1].inspection, Inspection::Needed { changes } if changes[0].starts_with("Runs after")), "{:?}", planned[1].inspection);
    assert_eq!(remaining_cost(&planned, &[]).iter().map(|(_, usd)| usd).sum::<u32>(), 60);
}

/// A step whose read fails with `error`, and counts how often it is built.
struct FailsToRead {
    id: &'static str,
    error: &'static str,
    applied: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

#[async_trait::async_trait]
impl Step for FailsToRead {
    fn info(&self) -> StepInfo {
        StepInfo { id: self.id, depends_on: &[], mode: StepMode::Auto, ..secops::DefenderUrbac.info() }
    }
    async fn inspect(&self, _: &StepCtx<'_>) -> Result<Inspection, String> {
        if self.error.is_empty() {
            Ok(Inspection::Needed { changes: vec!["Build it".into()] })
        } else {
            Err(self.error.into())
        }
    }
    async fn apply(&self, _: &StepCtx<'_>) -> Result<String, String> {
        self.applied.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok("Applied.".into())
    }
    async fn verify(&self, _: &StepCtx<'_>) -> Result<bool, String> {
        Ok(true)
    }
}

#[tokio::test]
async fn a_built_step_stays_built_when_only_its_check_fails() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", "built", StepState::Done, "ok").unwrap();
    let applied = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let steps: Vec<Box<dyn Step>> = vec![Box::new(FailsToRead { id: "built", error: "Microsoft answered 503 Service Unavailable.", applied: applied.clone() })];
    // The plan says the same as the run.
    let planned = plan(&lab(), &api, &journal, &steps).await.unwrap();
    assert_eq!(planned[0].inspection, Inspection::Done { evidence: "Built; could not check it again just now: Microsoft answered 503 Service Unavailable.".into() });
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    assert_eq!(journal.step_state("abc123", "built").unwrap(), StepState::Done);
    assert_eq!(applied.load(std::sync::atomic::Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_lost_network_ends_the_run_at_once_with_one_message() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let applied = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let steps: Vec<Box<dyn Step>> = vec![
        Box::new(FailsToRead { id: "first", error: "Microsoft could not be reached: Check the network connection (Wi-Fi, VPN or proxy), then run it again.", applied: applied.clone() }),
        Box::new(FailsToRead { id: "second", error: "", applied: applied.clone() }),
    ];
    let error = hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap_err();
    assert!(error.contains("nothing after it was tried"), "{error}");
    // The next step was not tried, so it is not marked failed either.
    assert_eq!(applied.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert_ne!(journal.step_state("abc123", "second").unwrap(), StepState::Failed);
}

/// Only Microsoft Graph's sign-in ends a run: a sign-in that ended for
/// Foundry fails just what needs it, so a Dehydrate still removes the rest.
#[test]
fn only_a_lost_graph_sign_in_stops_everything() {
    assert!(super::access_lost("Microsoft asks you to sign in again for Microsoft Graph (extra verification, or the sign-in ended)."));
    assert!(super::access_lost("Microsoft asks you to sign in again for Microsoft Graph (write) (extra verification, or the sign-in ended)."));
    assert!(!super::access_lost("Microsoft asks you to sign in again for Microsoft Foundry (extra verification, or the sign-in ended)."));
    assert!(super::access_lost("DELETE /v1.0/groups/g returned 401: Microsoft refused the sign-in token for https://graph.microsoft.com, also a fresh one."));
    assert!(!super::access_lost("GET /api/projects/p/assistants returned 401: Microsoft refused the sign-in token for https://lab.services.ai.azure.com, also a fresh one."));
    assert!(super::access_lost("Microsoft could not be reached (could not connect) at https://graph.microsoft.com. Check the network."));
    assert!(!super::access_lost("Microsoft could not be reached (could not connect) at https://management.azure.com. Check the network."));
    // Blocked for Graph, or its app gone: no later step gets further.
    use crate::auth::{AuthConfig, RefreshError, Resource};
    let blocked = |resource| RefreshError::Refused(" Microsoft said: AADSTS53003: Access has been blocked by Conditional Access policies.".into()).message(resource);
    assert!(super::access_lost(&blocked(Resource::Graph)) && super::access_lost(&blocked(Resource::GraphWrite)));
    assert!(!super::access_lost(&blocked(Resource::Foundry)));
    assert!(super::access_lost(&RefreshError::AppMissing(AuthConfig { tenant: "t".into(), client_id: "c".into() }).message(Resource::Azure)));
    let consent = RefreshError::Refused(" Microsoft said: AADSTS65001: no consent.".into());
    assert!(!super::access_lost(&consent.message(Resource::GraphWrite)), "a missing consent is for the steps that need it");
}

#[tokio::test]
async fn an_unregistered_provider_reads_as_not_there_so_apply_can_register_it() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, "workspaces/law-e7lab-abc123", 409, json!({"error": {"code": "MissingSubscriptionRegistration", "message": "The subscription is not registered to use namespace 'Microsoft.OperationalInsights'."}}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "log-analytics" };
    let inspection = steps::LogAnalytics.inspect(&ctx).await.unwrap();
    assert!(matches!(&inspection, Inspection::Needed { changes } if changes[0].starts_with("Create workspace")), "{inspection:?}");
}

/// A step whose check is cut by Stop (a paused read, say).
struct StoppedInCheck;

#[async_trait::async_trait]
impl Step for StoppedInCheck {
    fn info(&self) -> StepInfo {
        StepInfo { id: "built", depends_on: &[], mode: StepMode::Auto, ..secops::DefenderUrbac.info() }
    }
    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        super::stop::request(&ctx.lab.lab_id)?;
        super::stop::check(&ctx.lab.lab_id, super::stop::Before::Step("built"))?;
        Ok(Inspection::Needed { changes: vec![] })
    }
    async fn apply(&self, _: &StepCtx<'_>) -> Result<String, String> {
        Ok("Applied.".into())
    }
    async fn verify(&self, _: &StepCtx<'_>) -> Result<bool, String> {
        Ok(true)
    }
}

#[tokio::test]
async fn a_built_step_stays_built_when_the_run_stops_during_its_check() {
    // Its VM still bills: a step set back to "to do" would drop out of the
    // cost the app shows.
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let mut lab = lab();
    lab.lab_id = format!("stopcheck{}", std::process::id());
    journal.set_step(&lab.lab_id, "built", StepState::Done, "ok").unwrap();
    let steps: Vec<Box<dyn Step>> = vec![Box::new(StoppedInCheck)];
    let err = hydrate(&lab, &api, &journal, &steps, &[], |_| {}).await.unwrap_err();
    assert!(super::stop::is_stopped(&err), "{err}");
    assert_eq!(journal.step_state(&lab.lab_id, "built").unwrap(), StepState::Done);
    let message = journal.steps(&lab.lab_id).unwrap().into_iter().find(|r| r.step_id == "built").unwrap().message;
    // It was read beside the other built steps: what it said stands.
    assert_eq!(message, "ok");
}

/// A step whose place in the tenant a test sets: `there` says whether it is,
/// building it puts it there, and may knock another one over.
struct Piece {
    id: &'static str,
    needs: &'static [&'static str],
    there: std::sync::Arc<std::sync::atomic::AtomicBool>,
    knocks_over: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    reads: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl Piece {
    fn new(id: &'static str, needs: &'static [&'static str], there: bool) -> Self {
        Self { id, needs, there: std::sync::Arc::new(there.into()), knocks_over: None, reads: Default::default() }
    }
}

#[async_trait::async_trait]
impl Step for Piece {
    fn info(&self) -> StepInfo {
        StepInfo { id: self.id, title: self.id, depends_on: self.needs, mode: StepMode::Auto, ..secops::DefenderUrbac.info() }
    }
    async fn inspect(&self, _: &StepCtx<'_>) -> Result<Inspection, String> {
        self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(if self.there.load(std::sync::atomic::Ordering::SeqCst) { Inspection::Done { evidence: "In place.".into() } } else { Inspection::Needed { changes: vec![] } })
    }
    async fn apply(&self, _: &StepCtx<'_>) -> Result<String, String> {
        self.there.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(other) = &self.knocks_over {
            other.store(false, std::sync::atomic::Ordering::SeqCst);
        }
        Ok("Built.".into())
    }
}

/// Runs the pieces and returns the steps the run worked on, in order: a
/// built step that is passed over never shows as being worked on.
async fn worked_on(journal: &Journal, pieces: Vec<Piece>) -> Vec<String> {
    let steps: Vec<Box<dyn Step>> = pieces.into_iter().map(|piece| Box::new(piece) as Box<dyn Step>).collect();
    let mut seen: Vec<String> = Vec::new();
    hydrate(&lab(), &FakeApi::new(), journal, &steps, &[], |update| {
        if update.state == StepState::Running && seen.last() != Some(&update.step_id) {
            seen.push(update.step_id);
        }
    })
    .await
    .unwrap();
    for step in &steps {
        assert_eq!(journal.step_state("abc123", step.info().id).unwrap(), StepState::Done, "{}", step.info().id);
    }
    seen
}

/// Continue hydrating does not start over: what is built is looked at once,
/// together, and the run goes straight to the step that is left.
#[tokio::test]
async fn continue_hydrating_goes_straight_to_what_is_left() {
    let journal = Journal::in_memory().unwrap();
    for id in ["one", "two"] {
        journal.set_step("abc123", id, StepState::Done, "ok").unwrap();
    }
    let two = Piece::new("two", &["one"], true);
    let reads = two.reads.clone();
    assert_eq!(worked_on(&journal, vec![Piece::new("one", &[], true), two, Piece::new("three", &["two"], false)]).await, ["three"]);
    assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 2, "once before the run built something, once after");
    // Nothing is left: everything is looked at once, and nothing is worked on.
    let again = Piece::new("two", &["one"], true);
    let reads = again.reads.clone();
    assert!(worked_on(&journal, vec![Piece::new("one", &[], true), again, Piece::new("three", &["two"], true)]).await.is_empty());
    assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 1);
}

/// What someone removed since is built again, and what needs it is looked at
/// in its turn, after that.
#[tokio::test]
async fn a_step_removed_since_is_built_again_before_what_needs_it() {
    let journal = Journal::in_memory().unwrap();
    for id in ["one", "two", "three"] {
        journal.set_step("abc123", id, StepState::Done, "ok").unwrap();
    }
    let pieces = vec![Piece::new("one", &[], false), Piece::new("two", &["one"], true), Piece::new("three", &[], true)];
    assert_eq!(worked_on(&journal, pieces).await, ["one", "two"]);
}

/// A step the run passed over and then upset, without naming it as one it
/// needs, is found at the end and put right in the same run.
#[tokio::test]
async fn a_built_step_the_run_itself_upset_is_put_right_before_the_run_ends() {
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", "one", StepState::Done, "ok").unwrap();
    let one = Piece::new("one", &[], true);
    let mut two = Piece::new("two", &[], false);
    two.knocks_over = Some(one.there.clone());
    assert_eq!(worked_on(&journal, vec![one, two]).await, ["two", "one"]);
}

/// A step the tenant shows as done, which notes something when it is seen so.
struct NotesWhenSeen(std::sync::Arc<std::sync::atomic::AtomicUsize>);

#[async_trait::async_trait]
impl Step for NotesWhenSeen {
    fn info(&self) -> StepInfo {
        StepInfo { id: "seen", depends_on: &[], mode: StepMode::Auto, ..secops::DefenderUrbac.info() }
    }
    async fn inspect(&self, _: &StepCtx<'_>) -> Result<Inspection, String> {
        Ok(Inspection::Done { evidence: "The tenant shows it.".into() })
    }
    async fn found_done(&self, _: &StepCtx<'_>, _: &str) -> Result<(), String> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }
    async fn apply(&self, _: &StepCtx<'_>) -> Result<String, String> {
        Ok("Applied.".into())
    }
    async fn verify(&self, _: &StepCtx<'_>) -> Result<bool, String> {
        Ok(true)
    }
}

#[tokio::test]
async fn check_now_notes_what_a_run_notes_when_it_sees_a_step_done() {
    // The sensor's id is noted this way: without it, a Dehydrate right
    // after Check now would leave the sensor's record behind unsaid.
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", "seen", StepState::WaitingForUser, "Activate it in the portal.").unwrap();
    let noted = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let step = NotesWhenSeen(noted.clone());
    assert!(confirm_guided(&lab(), &api, &journal, &step, false).await.unwrap());
    assert_eq!(journal.step_state("abc123", "seen").unwrap(), StepState::Done);
    assert_eq!(noted.load(std::sync::atomic::Ordering::SeqCst), 1);
}

/// A step that ends the run, as Stop does.
struct EndsTheRun;

#[async_trait::async_trait]
impl Step for EndsTheRun {
    fn info(&self) -> StepInfo {
        StepInfo { id: "ends", mode: StepMode::Auto, depends_on: &[], ..secops::DefenderUrbac.info() }
    }
    async fn inspect(&self, _: &StepCtx<'_>) -> Result<Inspection, String> {
        Ok(Inspection::Needed { changes: vec![] })
    }
    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        crate::engine::stop::request(&ctx.lab.lab_id)?;
        crate::engine::stop::pause(&ctx.lab.lab_id, std::time::Duration::from_secs(5)).await?;
        Ok("Not reached.".into())
    }
}

/// A run that ends early never gets to its end, where it would ask again:
/// the step's row says what does.
#[tokio::test]
async fn a_step_left_for_the_end_of_a_run_that_ended_early_says_to_continue() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let mut lab = lab();
    // Stop is kept per lab for the whole process: a lab of its own.
    lab.lab_id = "early1".into();
    let steps: Vec<Box<dyn Step>> = vec![Box::new(Settles { asked: 0.into(), ready_after: 100 }), Box::new(EndsTheRun)];
    hydrate(&lab, &api, &journal, &steps, &[], |_| {}).await.unwrap_err();
    let row = journal.steps("early1").unwrap().into_iter().find(|r| r.step_id == "settles").unwrap();
    assert_eq!(row.state, StepState::Pending);
    assert_eq!(row.message, "The new deployment does not answer yet. Choose Continue hydrating to ask again.");
}

/// Finishes, with a Stop asked for meanwhile.
struct StopsBehindIt;

#[async_trait::async_trait]
impl Step for StopsBehindIt {
    fn info(&self) -> StepInfo {
        StepInfo { id: "last", mode: StepMode::Auto, depends_on: &[], ..secops::DefenderUrbac.info() }
    }
    async fn inspect(&self, _: &StepCtx<'_>) -> Result<Inspection, String> {
        Ok(Inspection::Needed { changes: vec![] })
    }
    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        crate::engine::stop::request(&ctx.lab.lab_id)?;
        Ok("Done.".into())
    }
    async fn verify(&self, _: &StepCtx<'_>) -> Result<bool, String> {
        Ok(true)
    }
}

/// The same when Stop comes during the last step: the run is at its end,
/// and the stop meets the step it was about to ask again.
#[tokio::test]
async fn a_stop_during_the_last_step_leaves_the_same_words() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let mut lab = lab();
    lab.lab_id = "early2".into();
    let steps: Vec<Box<dyn Step>> = vec![Box::new(Settles { asked: 0.into(), ready_after: 100 }), Box::new(StopsBehindIt)];
    hydrate(&lab, &api, &journal, &steps, &[], |_| {}).await.unwrap_err();
    let row = journal.steps("early2").unwrap().into_iter().find(|r| r.step_id == "settles").unwrap();
    assert_eq!(row.message, "The new deployment does not answer yet. Choose Continue hydrating to ask again.");
}

/// What needs a step built again at the end is looked at again after it: it
/// may hold the id of the resource that is not there any more.
#[tokio::test]
async fn what_needs_a_step_built_again_at_the_end_is_looked_at_after_it() {
    let journal = Journal::in_memory().unwrap();
    for id in ["one", "three"] {
        journal.set_step("abc123", id, StepState::Done, "ok").unwrap();
    }
    let one = Piece::new("one", &[], true);
    let mut two = Piece::new("two", &[], false);
    two.knocks_over = Some(one.there.clone());
    let three = Piece::new("three", &["one"], true);
    assert_eq!(worked_on(&journal, vec![one, two, three]).await, ["two", "one", "three"]);
}

/// A step in place that notes a value another step reads (the id of
/// something a colleague made again).
struct NotesAnId;

#[async_trait::async_trait]
impl Step for NotesAnId {
    fn info(&self) -> StepInfo {
        StepInfo { id: "one", depends_on: &[], mode: StepMode::Auto, ..secops::DefenderUrbac.info() }
    }
    async fn inspect(&self, _: &StepCtx<'_>) -> Result<Inspection, String> {
        Ok(Inspection::Done { evidence: "In place.".into() })
    }
    async fn found_done(&self, ctx: &StepCtx<'_>, _: &str) -> Result<(), String> {
        ctx.set_output("theId", "new-1")
    }
    async fn apply(&self, _: &StepCtx<'_>) -> Result<String, String> {
        Ok("Applied.".into())
    }
}

/// The built steps are read side by side, so one that needs a value noted
/// only then was read too early: it gets its own turn. With nothing new to
/// note, both are passed over.
#[tokio::test]
async fn a_step_read_before_the_value_it_needs_was_noted_gets_its_own_turn() {
    let journal = Journal::in_memory().unwrap();
    for id in ["one", "two"] {
        journal.set_step("abc123", id, StepState::Done, "ok").unwrap();
    }
    for reads_by_then in [2, 1] {
        let two = Piece::new("two", &["one"], true);
        let reads = two.reads.clone();
        let steps: Vec<Box<dyn Step>> = vec![Box::new(NotesAnId), Box::new(two)];
        hydrate(&lab(), &FakeApi::new(), &journal, &steps, &[], |_| {}).await.unwrap();
        assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), reads_by_then);
    }
}

/// Not in place, and what it needs was still settling in its turn: it is
/// built once that is done, in the same run.
#[tokio::test(start_paused = true)]
async fn a_step_gone_whose_need_settles_at_the_end_is_built_in_the_same_run() {
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", "two", StepState::Done, "ok").unwrap();
    let steps: Vec<Box<dyn Step>> = vec![Box::new(Settles { asked: 0.into(), ready_after: 2 }), Box::new(Piece::new("two", &["settles"], false))];
    let mut worked = false;
    hydrate(&lab(), &FakeApi::new(), &journal, &steps, &[], |update| worked |= update.step_id == "two" && update.state == StepState::Running).await.unwrap();
    assert_eq!(journal.step_state("abc123", "settles").unwrap(), StepState::Done);
    assert!(worked, "built again, not left as done");
}

/// A lab whose web apps wait for a domain: what the run started with.
fn lab_without_domain() -> LabContext {
    let mut lab = lab();
    (lab.options.juice_shop, lab.options.juice_waf, lab.options.dvwa, lab.options.webgoat, lab.options.easm) = (true, true, true, true, true);
    lab
}

#[tokio::test]
async fn nine_steps_wait_for_the_domain_and_nothing_else_needs_them() {
    use crate::engine::{juice, web_addresses};
    let (lab, api, journal) = (lab_without_domain(), FakeApi::lenient(), Journal::in_memory().unwrap());
    let steps = crate::engine::steps::catalog();
    let waits = |step_id: &'static str| step_id == juice::DNS_STEP || web_addresses::waits(&StepCtx { lab: &lab, api: &api, journal: &journal, step_id }).unwrap();
    let waiting: Vec<&str> = steps.iter().map(|s| s.info().id).filter(|id| waits(id)).collect();
    let mut sorted = waiting.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, ["dvwa", "easm-discovery", "juice-dns", "juice-domain", "juice-waf", "juice-waf-dns", "juice-waf-domain", "targets-dns", "webgoat"]);
    for step in steps.iter().map(|s| s.info()).filter(|info| !waiting.contains(&info.id)) {
        assert!(!step.depends_on.iter().any(|dep| waiting.contains(dep)), "{} would wait for the domain too", step.id);
    }
    let found = web_addresses::read(&StepCtx { lab: &lab, api: &api, journal: &journal, step_id: juice::DNS_STEP }).await.unwrap();
    assert_eq!((found.phase, found.waiting, found.steps), (web_addresses::Phase::Domain, 9, steps.len()));
    // The plan says so, with what the firewall will cost.
    let planned = plan(&lab, &api, &journal, &[Box::new(Probe { id: "juice-waf", deps: &[], mode: StepMode::Auto, done: true, verify_error: false }) as Box<dyn Step>]).await.unwrap();
    assert!(matches!(&planned[0].inspection, Inspection::Needed { changes } if changes[0] == web_addresses::WAITS && changes[1].starts_with("Cost: about US$")));
}

/// The steps of the web apps with one that needs no domain and, with
/// `answered`, brings your answer while it is built.
fn web_steps(answered: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>) -> Vec<Box<dyn Step>> {
    vec![
        Box::new(crate::engine::juice::JuiceDns),
        Box::new(Probe { id: "dvwa", deps: &[], mode: StepMode::Auto, done: false, verify_error: false }),
        Box::new(Works { id: "builds", mode: StepMode::Auto, takes: Duration::from_millis(20), finishes: answered, stops: false }),
        Box::new(Probe { id: "easm-discovery", deps: &["builds"], mode: StepMode::Auto, done: false, verify_error: false }),
        Box::new(Probe { id: "last", deps: &[], mode: StepMode::Auto, done: false, verify_error: false }),
    ]
}

#[tokio::test]
async fn a_run_without_a_domain_builds_the_rest_and_asks_for_it() {
    use crate::engine::{juice, web_addresses};
    let (lab, api, journal) = (lab_without_domain(), FakeApi::lenient(), Journal::in_memory().unwrap());
    journal.set_step("abc123", "juice-shop", StepState::Done, "").unwrap();
    hydrate(&lab, &api, &journal, &web_steps(None), &[], |_| {}).await.unwrap();
    let row = |id: &str| journal.steps("abc123").unwrap().into_iter().find(|r| r.step_id == id).map(|r| (r.state, r.message)).unwrap();
    assert_eq!(row("juice-dns"), (StepState::WaitingForUser, juice::DOMAIN_ASK.to_owned()));
    for id in ["dvwa", "easm-discovery"] {
        assert_eq!(row(id), (StepState::Pending, web_addresses::WAITS.to_owned()), "{id}");
    }
    for id in ["builds", "last"] {
        assert_eq!(row(id).0, StepState::Done, "{id}");
    }
    assert!(journal.open_entries("abc123").unwrap().is_empty(), "no DNS records of a domain nobody named");
}

#[tokio::test]
async fn a_domain_named_while_the_lab_is_built_is_taken_by_that_run() {
    use crate::engine::{hydrate_asking, juice, web_addresses::{with_domain, Names}};
    super::runner::LOOK_BACK_IN_TEST.with(|every| every.set(Some(Duration::from_millis(5))));
    for domain in ["contoso.com", ""] {
        let (lab, api, journal) = (lab_without_domain(), FakeApi::lenient(), Journal::in_memory().unwrap());
        journal.set_step("abc123", "juice-shop", StepState::Done, "").unwrap();
        let answered = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (now, seen) = (with_domain(&lab.options, domain, &Names::default()).unwrap(), answered.clone());
        let saved = || Some(if seen.load(std::sync::atomic::Ordering::SeqCst) { now.clone() } else { lab.options.clone() });
        let mut order = Vec::new();
        hydrate_asking(&lab, &saved, &api, &journal, &web_steps(Some(answered)), &[], |u| order.push((u.step_id, u.state))).await.unwrap();
        for id in ["dvwa", "builds", "easm-discovery", "last"] {
            assert_eq!(journal.step_state("abc123", id).unwrap(), StepState::Done, "{id} with {domain:?}");
        }
        let at = |step: &str| order.iter().position(|(id, state)| id == step && *state == StepState::Done).unwrap();
        assert!(at("dvwa") < at("last"), "built in between, not after everything: {order:?}");
        let dns = journal.steps("abc123").unwrap().into_iter().find(|r| r.step_id == "juice-dns").unwrap();
        if domain.is_empty() {
            assert_eq!(dns.state, StepState::Done, "{}", dns.message);
        } else {
            assert!(dns.state == StepState::WaitingForUser && dns.message != juice::DOMAIN_ASK, "it asks for the records now: {}", dns.message);
            assert_eq!(journal.open_entries("abc123").unwrap().len(), 1, "the DNS records you add");
        }
    }
}

/// Before 1.0.78 an empty domain in Lab options meant none: such a lab is
/// not asked, until something is turned on that needs one.
#[tokio::test]
async fn an_older_lab_without_a_domain_is_not_asked() {
    use crate::engine::juice;
    let (mut lab, api, journal) = (lab(), FakeApi::lenient(), Journal::in_memory().unwrap());
    lab.options.juice_shop = true;
    let asks = |lab: &LabContext| juice::awaits_domain(&StepCtx { lab, api: &api, journal: &journal, step_id: juice::DNS_STEP }).unwrap();
    assert!(asks(&lab), "a new lab");
    journal.set_step("abc123", juice::DNS_STEP, StepState::Done, "Not chosen in Lab options: no host name, so Juice Shop answers only at its Azure address.").unwrap();
    assert!(!asks(&lab));
    lab.options.juice_waf = true;
    assert!(asks(&lab));
}

/// A lab 1.0.77 has begun, with its domain in the options, goes on where it
/// was: nothing asks for the domain and nothing waits for it.
#[tokio::test]
async fn a_lab_begun_by_1_0_77_with_its_domain_goes_on() {
    use crate::engine::{juice, web_addresses};
    let mut lab = lab_without_domain();
    (lab.options.juice_domain, lab.options.juice_host) = ("contoso.com".into(), "juice".into());
    // The options as 1.0.77 keeps them.
    let mut kept = serde_json::to_value(&lab.options).unwrap();
    kept.as_object_mut().unwrap().remove("noDomain").unwrap();
    lab.options = serde_json::from_value(kept).unwrap();
    assert_eq!(web_addresses::free_names(&lab.options, Some(&lab.options)), lab.options, "its names stay");
    let (api, journal) = (FakeApi::lenient(), Journal::in_memory().unwrap());
    for (id, state) in [("builds", StepState::Done), ("juice-shop", StepState::Done), ("dvwa", StepState::Pending)] {
        journal.set_step("abc123", id, state, "").unwrap();
    }
    for step in crate::engine::steps::catalog() {
        let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: step.info().id };
        assert!(!web_addresses::waits(&ctx).unwrap(), "{}", ctx.step_id);
    }
    // The second run meets juice-dns waiting for the records.
    for _ in 0..2 {
        hydrate(&lab, &api, &journal, &web_steps(None), &[], |_| {}).await.unwrap();
        for id in ["dvwa", "builds", "easm-discovery", "last"] {
            assert_eq!(journal.step_state("abc123", id).unwrap(), StepState::Done, "{id}");
        }
    }
    // Records that were there already: done, and nothing is asked again.
    journal.set_step("abc123", juice::DNS_STEP, StepState::Done, "DNS records found.").unwrap();
    assert!(!juice::awaits_domain(&StepCtx { lab: &lab, api: &api, journal: &journal, step_id: juice::DNS_STEP }).unwrap());
    journal.set_step("abc123", juice::DNS_STEP, StepState::Pending, "").unwrap();
    hydrate(&lab, &api, &journal, &web_steps(None), &[], |_| {}).await.unwrap();
    let dns = journal.steps("abc123").unwrap().into_iter().find(|r| r.step_id == "juice-dns").unwrap();
    assert!(dns.state == StepState::WaitingForUser && dns.message != juice::DOMAIN_ASK, "{}", dns.message);
    let found = web_addresses::read(&StepCtx { lab: &lab, api: &api, journal: &journal, step_id: juice::DNS_STEP }).await.unwrap();
    assert_eq!((found.phase, found.waiting), (web_addresses::Phase::Codes, 0));
}
