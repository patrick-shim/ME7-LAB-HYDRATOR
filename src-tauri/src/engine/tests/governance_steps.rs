//! The governance steps: the 365 catalog check and Purview DSPM.

use super::*;

#[tokio::test]
async fn agent365_and_dspm_wait_for_you_and_are_kept_for_other_labs() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", "foundry-agent", StepState::Done, "").unwrap();
    let steps: Vec<Box<dyn Step>> = vec![Box::new(governance::Agent365), Box::new(governance::PurviewDspm)];
    for id in ["agent365", "purview-dspm"] {
        hydrate(&lab(), &api, &journal, &steps, &[id.to_string()], |_| {}).await.unwrap();
        assert_eq!(journal.step_state("abc123", id).unwrap(), StepState::WaitingForUser, "{id}");
        assert!(!guides::for_step(id).is_empty(), "{id} has a guide");
    }
    assert!(api.calls.lock().unwrap().iter().all(|(m, _, _)| *m == Method::Get), "no writes and no billing");
    let catalog = steps::catalog();
    let ids: Vec<&str> = catalog.iter().map(|s| s.info().id).collect();
    let at = |id: &str| ids.iter().position(|x| *x == id).unwrap();
    assert!(at("foundry-agent") < at("agent365") && at("agent365") < at("local-agents"));
    assert!(catalog.iter().filter(|s| ["agent365", "purview-dspm"].contains(&s.info().id)).all(|s| s.info().est_monthly_usd == 0));
}

#[tokio::test]
async fn agent365_is_verified_when_the_catalog_lists_the_lab_agent() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, "copilot/admin/catalog/packages", 200, json!({"value": [{"displayName": "e7lab-abc123-helpdesk"}]}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "agent365" };
    assert!(matches!(governance::Agent365.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
    // Listed under the name it is published with in Teams and Copilot: found too.
    api.expect(Method::Get, "copilot/admin/catalog/packages", 200, json!({"value": [{"displayName": "Something else"}, {"displayName": "E7 Lab helpdesk abc123"}]}));
    match governance::Agent365.inspect(&ctx).await.unwrap() {
        Inspection::Done { evidence } => assert!(evidence.contains("E7 Lab helpdesk abc123"), "{evidence}"),
        other => panic!("{other:?}"),
    }
    // Not listed yet: your confirmation is still asked for. The instruction
    // asks for what the check takes: the agent under either name, not both.
    api.expect(Method::Get, "copilot/admin/catalog/packages", 200, json!({"value": []}));
    match governance::Agent365.inspect(&ctx).await.unwrap() {
        Inspection::Needed { changes } => assert_eq!(changes[1], "If the lab's Foundry agent is built, check that Agents > All agents lists it, as e7lab-abc123-helpdesk or under its name in Teams and Copilot, 'E7 Lab helpdesk abc123'"),
        other => panic!("{other:?}"),
    }
    // Refused (permission not consented yet): fall back to your confirmation.
    api.expect(Method::Get, "copilot/admin/catalog/packages", 403, json!({}));
    journal.set_output("abc123", "attested:agent365", "2026-12-13").unwrap();
    assert!(matches!(governance::Agent365.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
    // A preview catalog that answers with an error leaves your confirmation in charge.
    api.expect(Method::Get, "copilot/admin/catalog/packages", 400, json!({"error": {"code": "BadRequest", "message": "Resource not found for the segment 'catalog'."}}));
    assert!(matches!(governance::Agent365.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
    api.expect(Method::Get, "copilot/admin/catalog/packages", 500, json!({}));
    journal.delete_output("abc123", "attested:agent365").unwrap();
    assert!(matches!(governance::Agent365.inspect(&ctx).await.unwrap(), Inspection::Unread { .. }));
}

#[tokio::test]
async fn dspm_says_what_is_still_missing_and_reads_only() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "purview-dspm" };
    api.expect(Method::Get, "ps://purview/read?org=", 200, json!({"audit": false, "policies": [{"name": "DSPM for AI - Detect when users visit AI sites", "enabled": true}]}));
    match governance::PurviewDspm.inspect(&ctx).await.unwrap() {
        Inspection::Needed { changes } => {
            assert_eq!(changes.len(), 2, "{changes:?}");
            assert!(changes[0].contains("auditing") && changes[1].contains("Detect sensitive info added to AI sites"), "{changes:?}");
        }
        other => panic!("{other:?}"),
    }
    // The Copilot experiences policy needs pay-as-you-go billing: the step does not ask for it.
    assert!(!governance::DSPM_POLICIES.iter().any(|p| p.contains("Capture interactions")));
    // A policy whose one-click prefix Microsoft spells another way still counts.
    for name in ["DSPM for AI: Detect sensitive info added to AI sites", "DSPM for AI - Detect sensitive info added to AI sites", "Microsoft AI Hub - Detect sensitive info added to AI sites", "dspm for ai:detect sensitive info added to ai sites"] {
        assert_eq!(governance::dspm_missing(&json!({"audit": true, "policies": [{"name": name, "enabled": true}]})), Some(vec![]), "{name}");
    }
    // Turned off, or only a look-alike: still missing.
    assert_eq!(governance::dspm_missing(&json!({"audit": true, "policies": [{"name": "DSPM for AI: Detect sensitive info added to AI sites", "enabled": false}]})).map(|m| m.len()), Some(1));
    assert_eq!(governance::dspm_missing(&json!({"audit": true, "policies": [{"name": "DSPM for AI - Detect sensitive info shared in AI prompts in Edge", "enabled": true}]})).map(|m| m.len()), Some(1));
    // The DLP policy is there even though collection policies could not be read: done.
    assert_eq!(governance::dspm_missing(&json!({"audit": true, "policies": [{"name": "DSPM for AI: Detect sensitive info added to AI sites", "enabled": true}], "featureError": "FeatureScenario is required"})), Some(vec![]));
    let all_on = json!({"audit": true, "policies": governance::DSPM_POLICIES.iter().map(|n| json!({"name": n, "enabled": true})).collect::<Vec<_>>()});
    api.expect(Method::Get, "ps://purview/read", 200, all_on);
    assert!(matches!(governance::PurviewDspm.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
    // Security & Compliance refused the token: the read cannot tell, so you confirm.
    api.expect(Method::Get, "ps://purview/read", 200, json!({"audit": true, "complianceError": "UnAuthorized"}));
    match governance::PurviewDspm.inspect(&ctx).await.unwrap() {
        Inspection::Unread { why, otherwise } => assert!(why.contains("UnAuthorized") && otherwise.len() == 3, "{why} {otherwise:?}"),
        other => panic!("{other:?}"),
    }
    assert!(governance::dspm_missing(&json!({"moduleMissing": true})).is_none());
    // DLP policies were read but the collection policies were not: unknown, not missing.
    assert!(governance::dspm_missing(&json!({"audit": true, "policies": [{"name": "Seoul Tourist DLP", "enabled": true}], "featureError": "FeatureScenario is required"})).is_none());
    assert!(crate::purview::SCRIPT.contains("Get-FeatureConfiguration -FeatureScenario KnowYourData"));
    assert!(api.calls.lock().unwrap().iter().all(|(m, _, _)| *m == Method::Get));
    // When a policy is missing, the policies for AI that Purview does list are named (a renamed one shows up).
    let renamed = json!({"audit": true, "policies": [{"name": "Seoul Tourist DLP", "enabled": true}, {"name": "DSPM for AI - Capture interactions for Copilot experiences (new)", "enabled": true}, {"name": "DSPM for AI: Detect sensitive info added to AI sites", "enabled": false}]});
    assert_eq!(
        governance::ai_policies_seen(&renamed),
        "Policies for AI that Purview lists: \"DSPM for AI - Capture interactions for Copilot experiences (new)\", \"DSPM for AI: Detect sensitive info added to AI sites\" (off)."
    );
    assert_eq!(governance::ai_policies_seen(&json!({"policies": []})), "Purview lists no policy for AI yet.");
}

/// Seen in a real lab: Purview's server did not answer once, and the plan
/// said that the step had changed since it was built. The same for every
/// step whose read can fail without the step itself being wrong.
#[tokio::test]
async fn a_read_that_fails_is_never_a_change_in_the_tenant() {
    let no_answer = json!({"complianceError": "A connection attempt failed because the connected host has failed to respond. (ps.compliance.protection.outlook.com:443)"});
    let refused = json!({"error": {"code": "Forbidden", "message": "Insufficient privileges."}});
    let roles = json!({"value": [{"id": "r1"}]});
    type Make = fn() -> Box<dyn Step>;
    type Answers = Vec<(Method, &'static str, u16, Value)>;
    let cases: Vec<(Make, Answers)> = vec![
        (|| Box::new(governance::PurviewDspm), vec![(Method::Get, "ps://purview/read", 200, no_answer)]),
        (|| Box::new(governance::PurviewDspm), vec![(Method::Get, "ps://purview/read", 503, json!({}))]),
        (|| Box::new(governance::Agent365), vec![(Method::Get, "copilot/admin/catalog/packages", 403, refused.clone())]),
        (|| Box::new(governance::Agent365), vec![(Method::Get, "copilot/admin/catalog/packages", 503, json!({}))]),
        (|| Box::new(secops::DefenderUrbac), vec![(Method::Get, "roleManagement/defender/roleDefinitions", 503, json!({}))]),
        (|| Box::new(secops::DefenderUrbac), vec![(Method::Get, "roleManagement/defender/roleDefinitions", 200, roles), (Method::Post, "Microsoft.ResourceGraph/resources", 503, json!({}))]),
        (|| Box::new(secops::Perception), vec![(Method::Post, "Microsoft.ResourceGraph/resources", 403, refused)]),
    ];
    for (make, answers) in cases {
        let id = make().info().id;
        let api = || {
            let api = FakeApi::lenient();
            for (method, url, status, body) in &answers {
                api.expect(*method, url, *status, body.clone());
            }
            api
        };
        // Done before: it stays done, and says that it was not checked now.
        let journal = Journal::in_memory().unwrap();
        journal.set_step("abc123", id, StepState::Done, "Verified.").unwrap();
        let planned = plan(&lab(), &api(), &journal, &[make()]).await.unwrap();
        assert_eq!((&planned[0].state, planned[0].effect, planned[0].message.as_str()), (&StepState::Done, crate::engine::plan::Effect::Built, ""), "{id}");
        assert!(matches!(&planned[0].inspection, Inspection::Done { evidence } if evidence.starts_with("Built; could not check it again just now: The app could not ")), "{id}: {:?}", planned[0].inspection);
        hydrate(&lab(), &api(), &journal, &[make()], &[id.to_owned()], |_| {}).await.unwrap();
        let row = journal.steps("abc123").unwrap().remove(0);
        assert!(row.state == StepState::Done && row.message.starts_with("Built; could not check it again just now: "), "{id}: {row:?}");
        // Never done: still yours to do, with the clicks.
        let journal = Journal::in_memory().unwrap();
        let planned = plan(&lab(), &api(), &journal, &[make()]).await.unwrap();
        assert!(matches!(&planned[0].inspection, Inspection::Needed { changes } if !changes.is_empty()), "{id}: {:?}", planned[0].inspection);
        hydrate(&lab(), &api(), &journal, &[make()], &[id.to_owned()], |_| {}).await.unwrap();
        assert_eq!(journal.step_state("abc123", id).unwrap(), StepState::WaitingForUser, "{id}");
        // Confirmed by you: your confirmation counts.
        journal.set_output("abc123", &format!("attested:{id}"), "2026-12-13").unwrap();
        let planned = plan(&lab(), &api(), &journal, &[make()]).await.unwrap();
        assert!(matches!(&planned[0].inspection, Inspection::Done { evidence } if evidence.starts_with("You confirmed this on 2026-12-13")), "{id}: {:?}", planned[0].inspection);
    }
}
