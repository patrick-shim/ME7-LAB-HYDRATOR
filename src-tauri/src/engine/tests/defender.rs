//! Sentinel, the Defender portal, unified RBAC and Perception.

use super::*;

#[tokio::test]
async fn sentinel_registers_provider_onboards_and_undoes() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "workspaceId", "/subscriptions/x/ws").unwrap();
    journal.set_step("abc123", "log-analytics", StepState::Done, "").unwrap();
    let steps: Vec<Box<dyn Step>> = vec![Box::new(secops::SentinelOnboard)];
    api.expect(Method::Get, "onboardingStates/default", 404, json!({"error": {"code": "NotFound"}}))
        .expect(Method::Get, "providers/Microsoft.SecurityInsights?api-version", 200, json!({"registrationState": "NotRegistered"}))
        .expect(Method::Post, "Microsoft.SecurityInsights/register", 200, json!({}))
        .expect(Method::Get, "providers/Microsoft.SecurityInsights?api-version", 200, json!({"registrationState": "Registered"}))
        .expect(Method::Put, "onboardingStates/default", 201, json!({"name": "default"}))
        .expect(Method::Get, "onboardingStates/default", 200, json!({"name": "default"}));
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    assert_eq!(api.remaining(), 0);
    assert_eq!(journal.step_state("abc123", "sentinel").unwrap(), StepState::Done);
    let put = api.calls_matching(Method::Put, "law-e7lab-abc123/providers/Microsoft.SecurityInsights/onboardingStates/default?api-version=2025-09-01");
    assert_eq!(put.len(), 1);

    api.expect(Method::Delete, "onboardingStates/default", 200, json!(null));
    let report = dehydrate(&lab(), &api, &journal, &[], |_| {}).await.unwrap();
    assert_eq!(report.removed.len(), 1);
}

#[tokio::test]
async fn readable_rbac_roles_do_not_prove_unified_rbac_is_active() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    // Readable role definitions: a hint only. The step waits for you.
    api.expect(Method::Get, "roleManagement/defender", 200, json!({"value": [{"id": "r1"}]}))
        .expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": []}))
        .expect(Method::Get, "roleManagement/defender", 200, json!({"value": [{"id": "r1"}]}))
        .expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": []}));
    let steps: Vec<Box<dyn Step>> = vec![Box::new(secops::DefenderUrbac)];
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    assert_eq!(journal.step_state("abc123", "defender-urbac").unwrap(), StepState::WaitingForUser);
}

#[tokio::test]
async fn unified_rbac_is_done_when_the_defender_window_saw_it_active() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "defenderUrbacActive", "11111111-1111-1111-1111-111111111111 2026-12-13 11:40").unwrap();
    let steps: Vec<Box<dyn Step>> = vec![Box::new(secops::DefenderUrbac)];
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    assert_eq!(journal.step_state("abc123", "defender-urbac").unwrap(), StepState::Done);
}

#[tokio::test]
async fn unified_rbac_seen_in_another_tenant_does_not_count() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "defenderUrbacActive", "99999999-9999-9999-9999-999999999999 2026-12-13 11:40").unwrap();
    let steps: Vec<Box<dyn Step>> = vec![Box::new(secops::DefenderUrbac)];
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    assert_ne!(journal.step_state("abc123", "defender-urbac").unwrap(), StepState::Done);
}

#[tokio::test]
async fn unified_rbac_is_done_by_itself_when_perception_is_already_set_up() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, "roleManagement/defender", 200, json!({"value": [{"id": "r1"}]}))
        .expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": [{"subscriptionId": "s1", "resourceGroup": "rg1"}]}));
    let steps: Vec<Box<dyn Step>> = vec![Box::new(secops::DefenderUrbac)];
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    assert_eq!(journal.step_state("abc123", "defender-urbac").unwrap(), StepState::Done);
    // Nothing was written, and you were not asked.
    assert!(api.calls.lock().unwrap().iter().all(|(m, u, _)| *m == Method::Get || u.contains("ResourceGraph")));
}

#[tokio::test]
async fn defender_portal_step_verifies_through_xdr_connector() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "workspaceId", "/subscriptions/x/ws").unwrap();
    let step = secops::DefenderPortalConnect;
    api.expect(Method::Get, "dataConnectors", 200, json!({"value": [{"kind": "AzureActiveDirectory"}]}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "defender-portal" };
    assert!(matches!(step.inspect(&ctx).await.unwrap(), Inspection::Needed { .. }));
    // A plan only reads: seeing the connector there writes nothing.
    api.expect(Method::Get, "dataConnectors", 200, json!({"value": [{"kind": "MicrosoftThreatProtection"}]}));
    assert!(matches!(step.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
    assert!(journal.output("abc123", secops::VERIFIED_KEY).unwrap().is_none());
    // Verify records it, for this workspace.
    api.expect(Method::Get, "dataConnectors", 200, json!({"value": [{"kind": "MicrosoftThreatProtection"}]}))
        .expect(Method::Get, "/subscriptions/x/ws", 200, json!({"properties": {"customerId": "cid-1"}}));
    assert!(step.verify(&ctx).await.unwrap());
    // Microsoft later drops the connector from the listing: once seen, the step stays connected.
    api.expect(Method::Get, "dataConnectors", 200, json!({"value": []}))
        .expect(Method::Get, "/subscriptions/x/ws", 200, json!({"properties": {"customerId": "cid-1"}}));
    assert!(matches!(step.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
    // A rebuilt workspace (new customerId) must be connected again.
    api.expect(Method::Get, "dataConnectors", 200, json!({"value": []}))
        .expect(Method::Get, "/subscriptions/x/ws", 200, json!({"properties": {"customerId": "cid-2"}}));
    assert!(matches!(step.inspect(&ctx).await.unwrap(), Inspection::Needed { .. }));
}

#[tokio::test]
async fn perception_is_verified_through_its_azure_entitlement() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", "defender-urbac", StepState::Done, "").unwrap();
    journal.set_step("abc123", "defender-portal", StepState::Done, "").unwrap();
    journal.set_step("abc123", "perception-readiness", StepState::Done, "").unwrap();
    api.expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": [{"subscriptionId": "s1", "resourceGroup": "rg1"}]}));
    let steps: Vec<Box<dyn Step>> = vec![Box::new(secops::Perception)];
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    assert_eq!(journal.step_state("abc123", "perception").unwrap(), StepState::Done);
    assert!(journal.open_entries("abc123").unwrap().is_empty(), "a pre-existing entitlement is never journaled");
}

#[tokio::test]
async fn a_run_that_sees_the_xdr_connector_keeps_the_workspace_connected_when_the_listing_drops_it() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "workspaceId", "/subscriptions/x/ws").unwrap();
    journal.set_step("abc123", "sentinel", StepState::Done, "").unwrap();
    let steps: Vec<Box<dyn Step>> = vec![Box::new(secops::DefenderPortalConnect)];
    // First pass: the connector is listed.
    api.expect(Method::Get, "dataConnectors", 200, json!({"value": [{"kind": "MicrosoftThreatProtection"}]}))
        .expect(Method::Get, "/subscriptions/x/ws", 200, json!({"properties": {"customerId": "cid-1"}}));
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    assert_eq!(journal.step_state("abc123", "defender-portal").unwrap(), StepState::Done);
    // Second pass, minutes later: the listing has dropped it, as seen on a live lab.
    api.expect(Method::Get, "dataConnectors", 200, json!({"value": []}))
        .expect(Method::Get, "/subscriptions/x/ws", 200, json!({"properties": {"customerId": "cid-1"}}));
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    assert_eq!(journal.step_state("abc123", "defender-portal").unwrap(), StepState::Done);
}

#[tokio::test]
async fn a_secondary_workspace_seen_in_the_portal_counts_as_connected() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "workspaceId", "/subscriptions/x/ws").unwrap();
    journal.set_output("abc123", "defenderPortalWorkspace", "c1").unwrap();
    api.expect(Method::Get, "dataConnectors", 200, json!({"value": []}))
        .expect(Method::Get, "/subscriptions/x/ws?", 200, json!({"properties": {"customerId": "c1"}}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "defender-portal" };
    assert!(matches!(secops::DefenderPortalConnect.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
    // A rebuilt workspace has a new customer ID, so the old record does not count.
    api.expect(Method::Get, "dataConnectors", 200, json!({"value": []}))
        .expect(Method::Get, "/subscriptions/x/ws?", 200, json!({"properties": {"customerId": "c2"}}));
    assert!(matches!(secops::DefenderPortalConnect.inspect(&ctx).await.unwrap(), Inspection::Needed { .. }));
}

#[tokio::test]
async fn defender_portal_is_to_do_while_sentinel_is_not_on_yet() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "workspaceId", "/subscriptions/x/ws").unwrap();
    api.expect(Method::Get, "dataConnectors", 400, json!({"error": {"code": "BadRequest", "message": "Workspace 'w' is not onboarded to Microsoft Sentinel."}}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "defender-portal" };
    assert!(matches!(secops::DefenderPortalConnect.inspect(&ctx).await.unwrap(), Inspection::Needed { .. }));
}

#[tokio::test]
async fn perception_readiness_lists_what_is_missing_and_changes_nothing() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", "defender-urbac", StepState::Done, "").unwrap();
    journal.set_step("abc123", "defender-portal", StepState::Done, "").unwrap();
    // Read once to plan the step and once more for its message.
    for _ in 0..2 {
        api.expect(Method::Get, "transitiveMemberOf", 200, json!({"value": [{"roleTemplateId": "194ae4cb-b126-40b2-bd5b-6091b380977d"}]}))
            .expect(Method::Get, "Microsoft.Authorization/permissions", 200, json!({"value": [{"actions": ["*/read"], "notActions": []}]}))
            .expect(Method::Get, "pricings/CloudPosture", 200, json!({"properties": {"pricingTier": "Free"}}))
            .expect(Method::Get, "pricings/VirtualMachines", 200, json!({"properties": {"pricingTier": "Standard", "subPlan": "P2"}}))
            .expect(Method::Get, "agenticSecurity/playbookDefinitions", 403, json!({"error": {"code": "Forbidden"}}))
            .expect(Method::Post, "Microsoft.ResourceGraph", 200, json!({"data": []}));
    }
    let steps: Vec<Box<dyn Step>> = vec![Box::new(secops::PerceptionReadiness)];
    hydrate(&lab(), &api, &journal, &steps, &[], |_| {}).await.unwrap();
    assert_eq!(journal.step_state("abc123", "perception-readiness").unwrap(), StepState::WaitingForUser);
    let message = journal.steps("abc123").unwrap().into_iter().find(|s| s.step_id == "perception-readiness").unwrap().message;
    assert!(message.contains("Missing: Right to grant the agents Azure roles"), "{message}");
    assert!(!message.contains("Missing: Security Administrator"), "{message}");
    assert!(!message.contains("Missing: Defender CSPM plan"), "a paid plan you have not turned on is not a blocker: {message}");
    assert!(message.contains("Your choice: Defender CSPM plan. Off. Costs about US$5"), "its cost is shown: {message}");
    assert!(journal.open_entries("abc123").unwrap().is_empty());
    assert!(api.calls.lock().unwrap().iter().all(|(m, u, _)| *m == Method::Get || u.contains("ResourceGraph")), "reads only");
}

#[test]
fn paid_choices_do_not_hold_perception_back() {
    use secops::Prerequisite;
    let p = |name: &'static str, ok| Prerequisite { name, ok, detail: String::new() };
    assert!(secops::perception_ready(&[p("Perception pay-as-you-go", Some(false)), p("Defender CSPM plan", Some(false)), p("Security Administrator for your admin account", Some(true))]));
    assert!(!secops::perception_ready(&[p("Security Administrator for your admin account", Some(false))]));
    assert!(secops::perception_ready(&[p("Lab workspace is the Primary workspace (for the Sentinel data lake)", None)]));
}

/// Perception's agents get only the grants they lack, each recorded so
/// Dehydrate can take it back. An agent's own principal type is tried when
/// Azure refuses the service principal one.
#[tokio::test]
async fn perception_agents_get_only_the_access_they_lack() {
    use super::perception::{PerceptionAgents, AZ_READER, RECON_GRAPH_PERMISSIONS};
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let roles: Vec<_> = RECON_GRAPH_PERMISSIONS.iter().map(|p| json!({"value": p, "id": format!("r-{p}")})).collect();
    api.expect(Method::Get, "microsoft.graph.agentIdentity", 200, json!({"value": [
            {"id": "id-tri", "displayName": "TriageAgent", "accountEnabled": true},
            {"id": "id-copilot", "displayName": "Triage Agent (Security Copilot)", "accountEnabled": true},
            {"id": "id-recon", "displayName": "Recon Agent", "accountEnabled": true},
            {"id": "id-ai", "displayName": "Attack Investigation Agent", "accountEnabled": true}]}))
        .expect(Method::Get, "microsoft.graph.agentUser", 200, json!({"value": [
            {"id": "u-ai", "displayName": "Attack Investigation Agent", "accountEnabled": true, "identityParentId": "id-ai"},
            {"id": "u-recon", "displayName": "Recon Agent", "accountEnabled": true, "identityParentId": "id-recon"}]}))
        // Attack Investigation's agent user has no directory role yet.
        .expect(Method::Get, "roleAssignments?$filter=principalId%20eq%20'u-ai'", 200, json!({"value": []}))
        // Recon already holds User.Read.All and Reader (granted on the subscription).
        .expect(Method::Get, "servicePrincipals(appId='00000003", 200, json!({"id": "graph-sp", "appRoles": roles}))
        .expect(Method::Get, "servicePrincipals/id-recon/appRoleAssignments", 200, json!({"value": [{"appRoleId": "r-User.Read.All"}]}))
        .expect(Method::Get, "principalId%20eq%20'id-recon'", 200, json!({"value": [{"properties": {
            "roleDefinitionId": format!("/subscriptions/22222222-2222-2222-2222-222222222222/providers/Microsoft.Authorization/roleDefinitions/{AZ_READER}"),
            "scope": "/subscriptions/22222222-2222-2222-2222-222222222222"}}]}))
        .expect(Method::Post, "roleManagement/directory/roleAssignments", 201, json!({"id": "dir-1"}));
    for n in 0..7 {
        api.expect(Method::Post, "servicePrincipals/id-recon/appRoleAssignments", 201, json!({"id": format!("ara-{n}")}));
    }
    api.expect(Method::Put, "Microsoft.Authorization/roleAssignments/", 400, json!({"error": {"code": "InvalidPrincipalType", "message": "The principalType ServicePrincipal does not match the principal."}}));
    for _ in 0..3 {
        api.expect(Method::Put, "Microsoft.Authorization/roleAssignments/", 201, json!({}));
    }
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "perception-agents" };
    let message = PerceptionAgents.apply(&ctx).await.unwrap();
    assert_eq!(message, "Granted 11 permission(s) and role(s) to Perception's agents.");
    assert_eq!(api.remaining(), 0);

    // The Security Copilot agent is left alone; Graph's permissions are read once.
    assert!(api.calls.lock().unwrap().iter().all(|(_, u, _)| !u.contains("id-copilot")));
    assert_eq!(api.calls_matching(Method::Get, "servicePrincipals(appId=").len(), 1);
    let directory = api.calls_matching(Method::Post, "roleManagement/directory/roleAssignments");
    assert_eq!(directory[0], Some(json!({"roleDefinitionId": "5d6b6bb7-de71-4623-b4af-96380a352509", "principalId": "u-ai", "directoryScopeId": "/"})));
    let granted: Vec<String> = api
        .calls_matching(Method::Post, "appRoleAssignments")
        .into_iter()
        .map(|b| b.unwrap()["appRoleId"].as_str().unwrap().to_owned())
        .collect();
    assert!(!granted.contains(&"r-User.Read.All".to_string()) && granted.len() == 7, "{granted:?}");
    let azure = api.calls_matching(Method::Put, "roleAssignments/");
    assert_eq!(azure[0].as_ref().unwrap()["properties"]["principalType"], "ServicePrincipal");
    assert_eq!(azure[1].as_ref().unwrap()["properties"]["principalType"], "AgentServicePrincipal");
    assert!(azure.iter().all(|b| !b.as_ref().unwrap()["properties"]["roleDefinitionId"].as_str().unwrap().ends_with(AZ_READER)));

    // Every grant is recorded with the URL that takes it back.
    let entries = journal.open_entries("abc123").unwrap();
    assert_eq!(entries.len(), 11, "{entries:?}");
}

/// The Web App Risk Reduction Agent reads the lab subscription with its
/// identity and with its agent user (Perception signs in to Azure as the
/// agent user). A lab whose identity alone holds Reader has the agent user's
/// grant still to do: the plan and the readiness check name it, the run
/// makes that grant alone, as a user, and records it under its own name.
#[tokio::test]
async fn the_web_app_risk_reduction_agents_user_gets_reader_when_only_its_identity_has_it() {
    use super::perception::{missing_grants, readiness, Grant, Holder, PerceptionAgents, AZ_READER};
    let sub = "/subscriptions/22222222-2222-2222-2222-222222222222";
    let reader = json!({"properties": {"roleDefinitionId": format!("{sub}/providers/Microsoft.Authorization/roleDefinitions/{AZ_READER}"), "scope": sub}});
    let agent = |api: &FakeApi, with_user: bool| {
        let users = if with_user { json!([{"id": "user-risk-web", "displayName": "Web App Risk Reduction Agent", "accountEnabled": true, "identityParentId": "sp-risk-web"}]) } else { json!([]) };
        api.expect(Method::Get, "microsoft.graph.agentIdentity", 200, json!({"value": [{"id": "sp-risk-web", "displayName": "Web App Risk Reduction Agent", "accountEnabled": true}]}))
            .expect(Method::Get, "microsoft.graph.agentUser", 200, json!({"value": users}));
    };
    // What the agent's two principals hold on the subscription.
    let holds = |api: &FakeApi, identity: serde_json::Value, user: serde_json::Value| {
        api.expect(Method::Get, "principalId%20eq%20'sp-risk-web'", 200, json!({"value": identity})).expect(Method::Get, "principalId%20eq%20'user-risk-web'", 200, json!({"value": user}));
    };
    let for_user = "Azure Reader on the lab subscription → Web App Risk Reduction Agent's agent user";
    let journal = Journal::in_memory().unwrap();
    let lab = lab();

    // The plan: only the agent user's grant is to do.
    let api = FakeApi::lenient();
    agent(&api, true);
    holds(&api, json!([reader.clone()]), json!([]));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-agents" };
    assert_eq!(PerceptionAgents.inspect(&ctx).await.unwrap(), Inspection::Needed { changes: vec![for_user.to_owned()] });

    // The grants still missing, as the step and the readiness check read them.
    let api = FakeApi::lenient();
    holds(&api, json!([reader.clone()]), json!([]));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-agents" };
    let found = super::perception::match_agents(
        &[json!({"id": "sp-risk-web", "displayName": "Web App Risk Reduction Agent", "accountEnabled": true})],
        &[json!({"id": "user-risk-web", "displayName": "Web App Risk Reduction Agent", "accountEnabled": true, "identityParentId": "sp-risk-web"})],
    );
    let missing = missing_grants(&ctx, &found, &mut None).await.unwrap();
    assert_eq!(missing.len(), 1, "{missing:?}");
    assert_eq!((missing[0].holder, missing[0].holder_id.as_str(), &missing[0].grant), (Holder::User, "user-risk-web", &Grant::Azure { role: AZ_READER, name: "Reader" }));

    let api = FakeApi::lenient();
    api.expect(Method::Get, "agenticSecurity/playbookDefinitions", 200, json!({"value": [{"id": "pb-1", "displayName": "Protect web app"}]})).expect(Method::Get, "conditionalAccess/policies", 200, json!({"value": []}));
    agent(&api, true);
    holds(&api, json!([reader.clone()]), json!([]));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-ready" };
    let checks = readiness(&ctx).await.unwrap();
    let line = checks.iter().find(|c| c.line.starts_with("Still missing")).expect("the access line");
    assert_eq!((line.ok, line.line.as_str()), (false, format!("Still missing (the step 'Give Perception's agents the access setup leaves out' grants it): {for_user}.").as_str()));
    assert!(journal.open_entries("abc123").unwrap().is_empty(), "reading records nothing");

    // The run: one grant, to the agent user, as a user; the identity's is left alone.
    let api = FakeApi::lenient();
    agent(&api, true);
    holds(&api, json!([reader.clone()]), json!([]));
    api.expect(Method::Put, "Microsoft.Authorization/roleAssignments/", 201, json!({}));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-agents" };
    assert_eq!(PerceptionAgents.apply(&ctx).await.unwrap(), "Granted 1 permission(s) and role(s) to Perception's agents.");
    let name = steps::role_assignment_name("abc123", "user-risk-web", AZ_READER);
    let written: Vec<(String, serde_json::Value)> = api.calls.lock().unwrap().iter().filter(|(m, _, _)| *m == Method::Put).map(|(_, url, body)| (url.clone(), body.clone().unwrap())).collect();
    assert_eq!(written.len(), 1, "{written:?}");
    assert!(written[0].0.contains(&format!("{sub}/providers/Microsoft.Authorization/roleAssignments/{name}?")), "{written:?}");
    assert_eq!((&written[0].1["properties"]["principalId"], &written[0].1["properties"]["principalType"]), (&json!("user-risk-web"), &json!("User")));
    assert!(written[0].1["properties"]["roleDefinitionId"].as_str().unwrap().ends_with(AZ_READER));
    let entries = journal.open_entries("abc123").unwrap();
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert!(matches!(&entries[0].change, Change::Created { label, delete_url, .. } if label == "Azure Reader on the lab subscription for the agent user of Perception's Web App Risk Reduction Agent" && *delete_url == written[0].0), "{entries:?}");

    // Both hold it now: done, and nothing more is written or recorded.
    let api = FakeApi::lenient();
    agent(&api, true);
    holds(&api, json!([reader.clone()]), json!([reader.clone()]));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-agents" };
    assert!(matches!(PerceptionAgents.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1);

    // An agent with no agent user yet: only the identity's grant is asked for.
    let api = FakeApi::lenient();
    agent(&api, false);
    api.expect(Method::Get, "principalId%20eq%20'sp-risk-web'", 200, json!({"value": []}));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-agents" };
    assert_eq!(PerceptionAgents.inspect(&ctx).await.unwrap(), Inspection::Needed { changes: vec!["Azure Reader on the lab subscription → Web App Risk Reduction Agent".to_owned()] });
    assert!(api.calls.lock().unwrap().iter().all(|(_, url, _)| !url.contains("user-risk-web")));
}

/// Both of the Web App Risk Reduction Agent's Reader grants, made by this
/// lab from another computer (their names are the lab's): the step records
/// each here under its own name and its own address, once, and Dehydrate
/// offers both.
#[tokio::test]
async fn both_reader_grants_made_on_another_computer_are_recorded_apart() {
    use super::perception::{PerceptionAgents, AZ_READER};
    let sub = "/subscriptions/22222222-2222-2222-2222-222222222222";
    let lab_made = |principal: &str| json!({"name": steps::role_assignment_name("abc123", principal, AZ_READER), "properties": {"roleDefinitionId": format!("{sub}/providers/Microsoft.Authorization/roleDefinitions/{AZ_READER}"), "scope": sub}});
    let journal = Journal::in_memory().unwrap();
    let lab = lab();
    for _ in 0..2 {
        let api = FakeApi::lenient();
        api.expect(Method::Get, "microsoft.graph.agentIdentity", 200, json!({"value": [{"id": "sp-risk-web", "displayName": "Web App Risk Reduction Agent", "accountEnabled": true}]}))
            .expect(Method::Get, "microsoft.graph.agentUser", 200, json!({"value": [{"id": "user-risk-web", "displayName": "Web App Risk Reduction Agent", "accountEnabled": true, "identityParentId": "sp-risk-web"}]}))
            .expect(Method::Get, "principalId%20eq%20'sp-risk-web'", 200, json!({"value": [lab_made("sp-risk-web")]}))
            .expect(Method::Get, "principalId%20eq%20'user-risk-web'", 200, json!({"value": [lab_made("user-risk-web")]}));
        let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-agents" };
        assert!(matches!(PerceptionAgents.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
    }
    let recorded: Vec<(String, String)> = journal
        .open_entries("abc123")
        .unwrap()
        .into_iter()
        .filter_map(|e| match e.change {
            Change::Created { label, delete_url, .. } => Some((label, delete_url)),
            _ => None,
        })
        .collect();
    assert_eq!(recorded.len(), 2, "one record for each grant, read twice: {recorded:?}");
    assert_eq!(recorded[0].0, "Azure Reader on the lab subscription for Perception's Web App Risk Reduction Agent");
    assert_eq!(recorded[1].0, "Azure Reader on the lab subscription for the agent user of Perception's Web App Risk Reduction Agent");
    assert!(recorded[0].1.contains(&steps::role_assignment_name("abc123", "sp-risk-web", AZ_READER)) && recorded[1].1.contains(&steps::role_assignment_name("abc123", "user-risk-web", AZ_READER)), "{recorded:?}");
    let items = tenant_wide_items(&journal, "abc123", &steps::catalog()).unwrap();
    let access = items.iter().find(|i| i.step_id == "perception-agents").expect("Dehydrate offers the agents' access");
    assert_eq!(access.changes, vec![recorded[0].0.clone(), recorded[1].0.clone()]);
}

/// The Risk Reduction Agent needs Entra Security Reader. Microsoft Learn
/// names the agent identity for it, under the heading for the agent user's
/// roles, and Perception's agents read Microsoft Graph and Defender as their
/// agent user: both get the role. A lab whose identity alone holds it has the
/// agent user's grant still to do, made alone and recorded under its own name.
#[tokio::test]
async fn the_risk_reduction_agents_user_gets_security_reader_when_only_its_identity_has_it() {
    use super::perception::PerceptionAgents;
    let security_reader = "5d6b6bb7-de71-4623-b4af-96380a352509";
    let agent = |api: &FakeApi, with_user: bool| {
        let users = if with_user { json!([{"id": "user-risk", "displayName": "Risk Reduction Agent", "accountEnabled": true, "identityParentId": "sp-risk"}]) } else { json!([]) };
        api.expect(Method::Get, "microsoft.graph.agentIdentity", 200, json!({"value": [{"id": "sp-risk", "displayName": "Risk Reduction Agent", "accountEnabled": true}]}))
            .expect(Method::Get, "microsoft.graph.agentUser", 200, json!({"value": users}));
    };
    // The directory roles the agent's two principals hold.
    let holds = |api: &FakeApi, identity: serde_json::Value, user: serde_json::Value| {
        api.expect(Method::Get, "roleAssignments?$filter=principalId%20eq%20'sp-risk'", 200, json!({"value": identity})).expect(Method::Get, "roleAssignments?$filter=principalId%20eq%20'user-risk'", 200, json!({"value": user}));
    };
    let held = json!({"id": "dra-identity", "roleDefinitionId": security_reader, "directoryScopeId": "/"});
    let journal = Journal::in_memory().unwrap();
    let lab = lab();

    // The plan: only the agent user's grant is to do.
    let api = FakeApi::lenient();
    agent(&api, true);
    holds(&api, json!([held.clone()]), json!([]));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-agents" };
    assert_eq!(PerceptionAgents.inspect(&ctx).await.unwrap(), Inspection::Needed { changes: vec!["Entra Security Reader → Risk Reduction Agent's agent user".to_owned()] });

    // The run: one grant, to the agent user; the identity's is left alone.
    let api = FakeApi::lenient();
    agent(&api, true);
    holds(&api, json!([held.clone()]), json!([]));
    api.expect(Method::Post, "roleManagement/directory/roleAssignments", 201, json!({"id": "dra-user"}));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-agents" };
    assert_eq!(PerceptionAgents.apply(&ctx).await.unwrap(), "Granted 1 permission(s) and role(s) to Perception's agents.");
    let posted = api.calls_matching(Method::Post, "roleManagement/directory/roleAssignments");
    assert_eq!(posted, vec![Some(json!({"roleDefinitionId": security_reader, "principalId": "user-risk", "directoryScopeId": "/"}))]);
    let entries = journal.open_entries("abc123").unwrap();
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert!(matches!(&entries[0].change, Change::Created { label, delete_url, .. } if label == "Entra Security Reader for the agent user of Perception's Risk Reduction Agent" && delete_url.ends_with("roleManagement/directory/roleAssignments/dra-user")), "{entries:?}");

    // Both hold it now: done, and nothing more is written or recorded.
    let api = FakeApi::lenient();
    agent(&api, true);
    holds(&api, json!([held.clone()]), json!([{"id": "dra-user", "roleDefinitionId": security_reader, "directoryScopeId": "/"}]));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-agents" };
    assert!(matches!(PerceptionAgents.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1);

    // An agent with no agent user yet: only the identity's grant is asked for.
    let api = FakeApi::lenient();
    agent(&api, false);
    api.expect(Method::Get, "roleAssignments?$filter=principalId%20eq%20'sp-risk'", 200, json!({"value": []}));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-agents" };
    assert_eq!(PerceptionAgents.inspect(&ctx).await.unwrap(), Inspection::Needed { changes: vec!["Entra Security Reader → Risk Reduction Agent".to_owned()] });
    assert!(api.calls.lock().unwrap().iter().all(|(_, url, _)| !url.contains("user-risk")));
}

/// The two preview agents (Incident Remediation, Threat Hunting) are part of
/// the readiness check: named among the agents once set up, and until then
/// listed as optional with where to set them up, never as a failure. The app
/// has nothing to grant them, so it reads no role or permission of theirs.
#[tokio::test]
async fn the_preview_agents_are_reported_and_never_hold_readiness_back() {
    use super::perception::{readiness, PerceptionAgents, PerceptionReady};
    let journal = Journal::in_memory().unwrap();
    let playbooks = json!({"value": [{"id": "pb-1", "displayName": "Triage alert"}]});
    let line_of = |checks: &[super::perception::Check], part: &str| checks.iter().find(|c| c.line.contains(part)).map(|c| (c.ok, c.line.clone()));

    // Set up: both are counted and named, and nothing says "not set up" about them.
    let api = FakeApi::lenient();
    api.expect(Method::Get, "agenticSecurity/playbookDefinitions", 200, playbooks.clone())
        .expect(Method::Get, "microsoft.graph.agentIdentity", 200, json!({"value": [
            {"id": "id-tri", "displayName": "Triage Agent", "accountEnabled": true},
            {"id": "id-fix", "displayName": "Incident Remediation Agent", "accountEnabled": true},
            {"id": "id-hunt", "displayName": "Threat Hunting Agent", "accountEnabled": true}]}))
        .expect(Method::Get, "microsoft.graph.agentUser", 200, json!({"value": [
            {"id": "u-fix", "displayName": "Incident Remediation Agent", "accountEnabled": true, "identityParentId": "id-fix"},
            {"id": "u-hunt", "displayName": "Threat Hunting Agent", "accountEnabled": true, "identityParentId": "id-hunt"}]}))
        .expect(Method::Get, "conditionalAccess/policies", 200, json!({"value": []}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "perception-ready" };
    let checks = readiness(&ctx).await.unwrap();
    assert!(checks.iter().all(|c| c.ok), "{checks:?}");
    let (_, listed) = line_of(&checks, "set up and enabled").expect("the agents line");
    assert_eq!(listed, "Agents set up and enabled (3): Triage Agent, Threat Hunting Agent, Incident Remediation Agent.");
    assert!(line_of(&checks, "in preview").is_none(), "{checks:?}");
    // No role or permission of theirs is read: there is nothing to grant them.
    assert!(api.calls.lock().unwrap().iter().all(|(_, url, _)| !["id-fix", "id-hunt", "u-fix", "u-hunt"].iter().any(|id| url.contains(id))));

    // The grant step counts them among the agents that have what they need.
    let api = FakeApi::lenient();
    api.expect(Method::Get, "microsoft.graph.agentIdentity", 200, json!({"value": [
            {"id": "id-fix", "displayName": "Incident Remediation Agent", "accountEnabled": true},
            {"id": "id-hunt", "displayName": "Threat Hunting Agent", "accountEnabled": true}]}))
        .expect(Method::Get, "microsoft.graph.agentUser", 200, json!({"value": []}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "perception-agents" };
    match PerceptionAgents.inspect(&ctx).await.unwrap() {
        Inspection::Done { evidence } => assert!(evidence.contains("(Threat Hunting Agent, Incident Remediation Agent)"), "{evidence}"),
        other => panic!("{other:?}"),
    }

    // Not offered or not set up yet: each is listed as optional, and the check still passes.
    let api = FakeApi::lenient();
    api.expect(Method::Get, "agenticSecurity/playbookDefinitions", 200, playbooks)
        .expect(Method::Get, "microsoft.graph.agentIdentity", 200, json!({"value": [{"id": "id-tri", "displayName": "Triage Agent", "accountEnabled": true}]}))
        .expect(Method::Get, "microsoft.graph.agentUser", 200, json!({"value": []}))
        .expect(Method::Get, "conditionalAccess/policies", 200, json!({"value": []}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "perception-ready" };
    match PerceptionReady.inspect(&ctx).await.unwrap() {
        Inspection::Done { evidence } => {
            for name in ["Incident Remediation Agent", "Threat Hunting Agent"] {
                let line = format!("Not set up (optional, in preview): {name}. When your tenant offers it, set it up in Perception > Agents > {name}; the app has nothing to grant it.");
                assert!(evidence.contains(&line), "{evidence}");
            }
        }
        other => panic!("{other:?}"),
    }
}

/// The Attack Investigation Agent reads the lab's Sentinel workspace, which
/// unified RBAC does not cover: its agent user gets Microsoft Sentinel Reader
/// there, as a user, recorded as the lab's own (it goes with the workspace).
#[tokio::test]
async fn attack_investigation_gets_sentinel_reader_on_the_lab_workspace() {
    use super::perception::{PerceptionAgents, AZ_SENTINEL_READER, ENTRA_SECURITY_READER};
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let workspace = "/subscriptions/22222222-2222-2222-2222-222222222222/resourceGroups/rg-e7lab-abc123/providers/Microsoft.OperationalInsights/workspaces/law-e7lab-abc123";
    journal.set_output("abc123", "workspaceId", workspace).unwrap();
    api.expect(Method::Get, "microsoft.graph.agentIdentity", 200, json!({"value": [{"id": "id-ai", "displayName": "Attack Investigation Agent", "accountEnabled": true}]}))
        .expect(Method::Get, "microsoft.graph.agentUser", 200, json!({"value": [{"id": "u-ai", "displayName": "Attack Investigation Agent", "accountEnabled": true, "identityParentId": "id-ai"}]}))
        .expect(Method::Get, "roleManagement/directory/roleAssignments?$filter=principalId%20eq%20'u-ai'", 200, json!({"value": [{"roleDefinitionId": ENTRA_SECURITY_READER}]}))
        .expect(Method::Get, "Microsoft.Authorization/roleAssignments?api-version=2022-04-01&$filter=principalId%20eq%20'u-ai'", 200, json!({"value": []}))
        .expect(Method::Put, "law-e7lab-abc123/providers/Microsoft.Authorization/roleAssignments/", 201, json!({}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "perception-agents" };
    PerceptionAgents.apply(&ctx).await.unwrap();
    let put = api.calls_matching(Method::Put, "law-e7lab-abc123/providers/Microsoft.Authorization/roleAssignments/");
    assert_eq!(put.len(), 1);
    let body = put[0].clone().unwrap();
    assert_eq!(body["properties"]["principalType"], "User");
    assert!(body["properties"]["roleDefinitionId"].as_str().unwrap().ends_with(AZ_SENTINEL_READER));
    let entry = journal.open_entries("abc123").unwrap().into_iter().find(|e| e.change.label().contains("Sentinel Reader")).expect("recorded");
    assert!(!is_tenant_wide(&entry), "the lab's own: it goes with the workspace, not a tenant-wide choice");
}
