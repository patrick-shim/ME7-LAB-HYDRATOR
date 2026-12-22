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
    assert!(matches!(governance::Agent365.inspect(&ctx).await.unwrap(), Inspection::Needed { .. }));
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
    assert!(matches!(governance::PurviewDspm.inspect(&ctx).await.unwrap(), Inspection::Needed { .. }));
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
