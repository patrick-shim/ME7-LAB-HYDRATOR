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
    assert!(message.contains("Still missing: Right to grant the agents Azure roles"), "{message}");
    assert!(!message.contains("Still missing: Security Administrator"), "{message}");
    assert!(!message.contains("Still missing: Defender CSPM plan"), "a paid plan you have not turned on is not a blocker: {message}");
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
    use super::perception::{missing_grants, Grant, Holder, PerceptionAgents, AZ_READER};
    use super::perception_ready::readiness;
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
    assert_eq!((line.ok, line.line.as_str()), (false, format!("Still missing: {for_user}. Choose Continue hydrating: the step 'Give Perception's agents the access setup leaves out' gives it.").as_str()));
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
    use super::perception::PerceptionAgents;
    use super::perception_ready::{readiness, PerceptionReady};
    let journal = Journal::in_memory().unwrap();
    let playbooks = json!({"value": [{"id": "pb-1", "displayName": "Triage alert"}]});
    let line_of = |checks: &[super::perception_ready::Check], part: &str| checks.iter().find(|c| c.line.contains(part)).map(|c| (c.ok, c.line.clone()));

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
        // Perception's setup put each agent user in a Defender role of its own.
        .expect(Method::Get, "roleManagement/defender/roleAssignments", 200, json!({"value": [
            {"id": "ra-fix", "displayName": "Agent", "principalIds": ["u-fix"], "appScopeIds": ["/"]},
            {"id": "ra-hunt", "displayName": "Agent", "principalIds": ["u-hunt"], "appScopeIds": ["/"]}]}))
        .expect(Method::Get, "conditionalAccess/policies", 200, json!({"value": []}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "perception-ready" };
    let checks = readiness(&ctx).await.unwrap();
    assert!(checks.iter().all(|c| c.ok), "{checks:?}");
    assert_eq!(line_of(&checks, "Defender role"), Some((true, "Every agent user that needs a Defender role has one.".to_owned())));
    let (_, listed) = line_of(&checks, "set up and enabled").expect("the agents line");
    assert_eq!(listed, "Agents set up and enabled (3): Triage Agent, Threat Hunting Agent, Incident Remediation Agent.");
    assert!(line_of(&checks, "in preview").is_none(), "{checks:?}");
    // No role or permission of theirs is read by their id: there is nothing to grant them.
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

/// What the readiness check reads in a tenant where Perception answers with
/// a playbook, these agents are set up and no Conditional Access policy is in
/// their way. Pay-as-you-go is not found, which Perception answering covers.
fn perception_tenant(api: &FakeApi, identities: serde_json::Value, users: serde_json::Value) {
    api.expect(Method::Get, "agenticSecurity/playbookDefinitions", 200, json!({"value": [{"id": "pb-1", "displayName": "Triage alert"}]}))
        .expect(Method::Get, "microsoft.graph.agentIdentity", 200, json!({"value": identities}))
        .expect(Method::Get, "microsoft.graph.agentUser", 200, json!({"value": users}))
        .expect(Method::Get, "conditionalAccess/policies", 200, json!({"value": []}));
}

/// The lab's Log Analytics workspace, as the lab's record holds it.
const LAB_WORKSPACE: &str = "/subscriptions/22222222-2222-2222-2222-222222222222/resourceGroups/rg-e7lab-abc123/providers/Microsoft.OperationalInsights/workspaces/law-e7lab-abc123";

/// The answer to the sign-in query as Azure Resource Manager gives it. Each
/// row: account, resource, its application id, successes, failures, last
/// success, last failure, last error.
fn sign_in_answer(rows: serde_json::Value) -> serde_json::Value {
    let columns: Vec<serde_json::Value> = ["PrincipalId", "Resource", "ResourceAppId", "Success", "Failure", "LastSuccess", "LastFailure", "LastFailureCode"].iter().map(|name| json!({"ColumnName": name, "DataType": "String", "ColumnType": "string"})).collect();
    json!({"Tables": [{"TableName": "PrimaryResult", "Columns": columns, "Rows": rows}]})
}

/// Perception's setup gives each agent user its Defender role; the app
/// cannot. An agent user that is in no Defender role assignment holds
/// readiness back, by name and with where to look. The Recon, Web App Pen
/// Test and Identity Risk Reduction agents get none, and are not asked for
/// one.
#[tokio::test]
async fn an_agent_user_without_its_defender_role_holds_readiness_back() {
    use super::perception_ready::{readiness, PerceptionReady};
    let journal = Journal::in_memory().unwrap();
    let lab = lab();
    let tenant = |api: &FakeApi| {
        perception_tenant(
            api,
            json!([
                {"id": "sp-triage", "displayName": "Triage Agent", "accountEnabled": true},
                {"id": "sp-hunt", "displayName": "Threat Hunting Agent", "accountEnabled": true},
                {"id": "sp-identity", "displayName": "Identity Risk Reduction Agent", "accountEnabled": true}]),
            json!([
                {"id": "user-triage", "displayName": "Triage Agent", "accountEnabled": true, "identityParentId": "sp-triage"},
                {"id": "user-hunt", "displayName": "Threat Hunting Agent", "accountEnabled": true, "identityParentId": "sp-hunt"},
                {"id": "user-identity", "displayName": "Identity Risk Reduction Agent", "accountEnabled": true, "identityParentId": "sp-identity"}]),
        );
    };
    let role = |users: serde_json::Value| json!({"id": "ra-1", "displayName": "Agent", "roleDefinitionId": "rd-1", "principalIds": users, "appScopeIds": ["/"], "directoryScopeIds": ["/"]});
    let missing = "No Defender role for the agent user of Threat Hunting Agent. Perception gives each agent its Defender role when the agent is set up, and without it the agent cannot read Defender's alerts and data. In the Defender portal, a role named Agent under System > Permissions > Microsoft Defender XDR > Roles should hold the agent's user, and Perception > Agents shows the agent's setup.";

    // One agent user is in no role: not ready, and the line names that agent alone.
    let api = FakeApi::lenient();
    tenant(&api);
    api.expect(Method::Get, "roleManagement/defender/roleAssignments", 200, json!({"value": [role(json!(["user-triage"]))]}));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-ready" };
    assert_eq!(PerceptionReady.inspect(&ctx).await.unwrap(), Inspection::Needed { changes: vec![missing.to_owned()] });
    // The check only reads, and the lab's record holds nothing new.
    assert!(api.calls.lock().unwrap().iter().all(|(m, u, _)| *m == Method::Get || u.contains("ResourceGraph")), "reads only");
    assert!(journal.open_entries("abc123").unwrap().is_empty());

    // The step's own message hands over to the person with the same line.
    let api = FakeApi::lenient();
    tenant(&api);
    api.expect(Method::Get, "roleManagement/defender/roleAssignments", 200, json!({"value": []}));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-ready" };
    let message = PerceptionReady.apply(&ctx).await.unwrap_err();
    assert!(message.contains("Perception is not ready yet. No Defender role for the agent user of Triage Agent, Threat Hunting Agent. Perception gives each agent"), "{message}");
    assert!(!message.contains("Identity Risk Reduction Agent"), "setup gives it no Defender role: {message}");

    // Every agent user is in a role (one of them in two): ready.
    let api = FakeApi::lenient();
    tenant(&api);
    api.expect(Method::Get, "roleManagement/defender/roleAssignments", 200, json!({"value": [role(json!(["user-triage"])), role(json!(["USER-HUNT", "user-triage"]))]}));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-ready" };
    match PerceptionReady.inspect(&ctx).await.unwrap() {
        Inspection::Done { evidence } => {
            assert!(evidence.contains("Every agent with a clear identity has the access setup leaves out. Every agent user that needs a Defender role has one. No Conditional Access policy blocks the agents."), "{evidence}");
            // Without the lab's workspace there is no note on it and no sign-in record to read.
            assert!(evidence.ends_with("No Conditional Access policy blocks the agents."), "{evidence}");
        }
        other => panic!("{other:?}"),
    }
    assert!(api.calls.lock().unwrap().iter().all(|(_, url, _)| !url.contains("api/query") && !url.contains("atScope")));

    // The roles could not be read: the check did not run, which is said with what to do or with Microsoft's answer.
    let api = FakeApi::lenient();
    tenant(&api);
    api.expect(Method::Get, "roleManagement/defender/roleAssignments", 403, json!({"error": {"code": "Forbidden", "message": "Insufficient privileges."}}));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-ready" };
    let checks = readiness(&ctx).await.unwrap();
    let refused = checks.iter().find(|c| c.line.contains("Defender roles")).expect("the Defender role line");
    assert_eq!((refused.ok, refused.line.as_str()), (false, "The app may not read the agents' Defender roles yet (RoleManagement.Read.Defender). On Connect, choose Set up this tenant again and sign in as a Global Administrator, then choose Continue hydrating."));
    let api = FakeApi::lenient();
    tenant(&api);
    api.expect(Method::Get, "roleManagement/defender/roleAssignments", 503, json!({"error": {"code": "ServiceUnavailable", "message": "The service is unavailable."}}));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-ready" };
    let checks = readiness(&ctx).await.unwrap();
    let failed = checks.iter().find(|c| c.line.contains("Defender roles")).expect("the Defender role line");
    assert_eq!((failed.ok, failed.line.as_str()), (false, "Could not check the agents' Defender roles. Microsoft answered 503: The service is unavailable."));

    // No agent that gets a Defender role has an agent user: nothing to read, and no line.
    let api = FakeApi::lenient();
    perception_tenant(&api, json!([{"id": "sp-triage", "displayName": "Triage Agent", "accountEnabled": true}, {"id": "sp-identity", "displayName": "Identity Risk Reduction Agent", "accountEnabled": true}]), json!([{"id": "user-identity", "displayName": "Identity Risk Reduction Agent", "accountEnabled": true, "identityParentId": "sp-identity"}]));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-ready" };
    let checks = readiness(&ctx).await.unwrap();
    assert!(checks.iter().all(|c| c.ok && !c.line.contains("Defender role")), "{checks:?}");
    assert!(api.calls_matching(Method::Get, "roleManagement/defender").is_empty());
}

/// A Sentinel workspace that is active in Defender's unified RBAC carries
/// Defender's own Azure role assignment for each agent user. When the lab's
/// workspace has none for any agent user, the readiness check notes it and
/// says where to activate it. The note never holds readiness back.
#[tokio::test]
async fn a_lab_workspace_outside_unified_rbac_is_noted_and_does_not_hold_readiness_back() {
    use super::perception_ready::{readiness, PerceptionReady};
    let urbac_reader = "78b7345a-1e1b-483a-ac62-62228c6ea89d";
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "workspaceId", LAB_WORKSPACE).unwrap();
    let lab = lab();
    let tenant = |api: &FakeApi, defender_role: serde_json::Value| {
        perception_tenant(api, json!([{"id": "sp-triage", "displayName": "Triage Agent", "accountEnabled": true}]), json!([{"id": "user-triage", "displayName": "Triage Agent", "accountEnabled": true, "identityParentId": "sp-triage"}]));
        api.expect(Method::Get, "roleManagement/defender/roleAssignments", 200, json!({"value": defender_role}));
    };
    let on_workspace = |principal: &str, role: &str, scope: &str| json!({"properties": {"principalId": principal, "roleDefinitionId": format!("/subscriptions/22222222-2222-2222-2222-222222222222/providers/Microsoft.Authorization/roleDefinitions/{role}"), "scope": scope}});
    let workspace_roles = "law-e7lab-abc123/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01&$filter=atScope()";
    let note = "Note that no agent has its Defender role on the lab's Sentinel workspace law-e7lab-abc123, so the workspace is not active in Defender's unified RBAC. If Perception > Set up Perception shows Microsoft Sentinel as not active, activate unified RBAC for the workspace in the Defender portal (System > Permissions > Microsoft Defender XDR > Roles > Workload settings).";

    // The workspace's roles hold none of Defender's for an agent user (another role of the agent user, and Defender's role inherited for someone else, do not count).
    let api = FakeApi::lenient();
    tenant(&api, json!([{"displayName": "Agent", "principalIds": ["user-triage"]}]));
    api.expect(Method::Get, workspace_roles, 200, json!({"value": [on_workspace("user-triage", super::perception::AZ_SENTINEL_READER, LAB_WORKSPACE), on_workspace("user-other", urbac_reader, LAB_WORKSPACE), on_workspace("user-triage", urbac_reader, "/subscriptions/22222222-2222-2222-2222-222222222222")]}));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-ready" };
    let checks = readiness(&ctx).await.unwrap();
    assert!(checks.iter().all(|c| c.ok), "a note is not a failure: {checks:?}");
    let at = checks.iter().position(|c| c.line == note).expect("the note");
    assert_eq!(checks[at - 1].line, "Every agent user that needs a Defender role has one.");
    assert_eq!(api.calls_matching(Method::Get, "$filter=atScope()").len(), 1);

    // Defender gave the agent user its role on the workspace: no note, and the evidence stays short.
    let api = FakeApi::lenient();
    tenant(&api, json!([{"displayName": "Agent", "principalIds": ["user-triage"]}]));
    api.expect(Method::Get, workspace_roles, 200, json!({"value": [on_workspace("user-triage", urbac_reader, LAB_WORKSPACE)]}));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-ready" };
    match PerceptionReady.inspect(&ctx).await.unwrap() {
        Inspection::Done { evidence } => assert!(!evidence.contains("Note that") && !evidence.contains("unified RBAC"), "{evidence}"),
        other => panic!("{other:?}"),
    }

    // The workspace's roles could not be read: no line, and still ready.
    let api = FakeApi::lenient();
    tenant(&api, json!([{"displayName": "Agent", "principalIds": ["user-triage"]}]));
    api.expect(Method::Get, workspace_roles, 403, json!({"error": {"code": "AuthorizationFailed", "message": "The client does not have authorization."}}));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-ready" };
    let checks = readiness(&ctx).await.unwrap();
    assert!(checks.iter().all(|c| c.ok && !c.line.contains("Note that")), "{checks:?}");

    // No agent user has a Defender role at all: that is the failing line's to say, and the workspace is not read.
    let api = FakeApi::lenient();
    tenant(&api, json!([]));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-ready" };
    let checks = readiness(&ctx).await.unwrap();
    assert!(checks.iter().any(|c| !c.ok && c.line.starts_with("No Defender role for the agent user of Triage Agent.")), "{checks:?}");
    assert!(checks.iter().all(|c| !c.line.contains("Note that")), "{checks:?}");
    assert!(api.calls_matching(Method::Get, "$filter=atScope()").is_empty());
}

/// A time `hours` before now, as the sign-in records write it. The check
/// asks how long ago a sign-in failed, so the records of these tests are
/// dated from the moment they run.
fn hours_ago(hours: i64) -> String {
    (chrono::Utc::now() - chrono::Duration::hours(hours)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// The readiness check reads what the agents' accounts did, from the Entra
/// sign-in logs in the lab's workspace: a sign-in that failed in the last day
/// with no success since holds readiness back, one that failed and then
/// worked again does not, an older failure is a note, and records that
/// cannot be read yet never hold it back.
#[tokio::test]
async fn a_sign_in_that_still_fails_holds_readiness_back_and_unread_records_do_not() {
    use super::perception_ready::{readiness, Check, PerceptionReady};
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "workspaceId", LAB_WORKSPACE).unwrap();
    let lab = lab();
    let tenant = |api: &FakeApi| {
        perception_tenant(api, json!([{"id": "sp-triage", "displayName": "Triage Agent", "accountEnabled": true}]), json!([{"id": "user-triage", "displayName": "Triage Agent", "accountEnabled": true, "identityParentId": "sp-triage"}]));
        api.expect(Method::Get, "roleManagement/defender/roleAssignments", 200, json!({"value": [{"displayName": "Agent", "principalIds": ["user-triage"]}]}));
    };
    let query = "law-e7lab-abc123/api/query?api-version=2020-08-01";
    let last = |checks: &[Check]| checks.last().map(|c| (c.ok, c.line.clone())).expect("a line");

    // The agent user's last sign-in to Microsoft Graph failed two hours ago, after its last success; the identity's failure was followed by a success.
    let api = FakeApi::lenient();
    tenant(&api);
    api.expect(Method::Post, query, 200, sign_in_answer(json!([
        ["user-triage", "Microsoft Graph", "app-graph", 3, 2, hours_ago(30), hours_ago(2), "53003"],
        ["sp-triage", "Security Copilot API", "app-copilot", 12, 1, hours_ago(1), hours_ago(50), "7000215"]])));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-ready" };
    let failing = "The agent user of Triage Agent could not sign in to Microsoft Graph (error 53003). Error 53003 means that a Conditional Access policy blocked the sign-in. Entra ID > Sign-in logs shows each of these sign-ins with its reason. The line goes away once such an account signs in to that resource again, or a day after its last failed sign-in.";
    assert_eq!(PerceptionReady.inspect(&ctx).await.unwrap(), Inspection::Needed { changes: vec![failing.to_owned()] });
    // One query, for the ids of the agent's two accounts, and nothing is written.
    let sent = api.calls_matching(Method::Post, "api/query");
    assert_eq!(sent.len(), 1);
    assert!(sent[0].as_ref().unwrap()["query"].as_str().unwrap().starts_with("let ids = dynamic([\"-ae\",\"e-ae\"]);"), "the ids of these tests, cut to their hex digits and dashes: {sent:?}");
    assert!(api.calls.lock().unwrap().iter().all(|(m, u, _)| *m == Method::Get || u.contains("ResourceGraph") || u.contains("/api/query?")), "reads only");
    assert!(journal.open_entries("abc123").unwrap().is_empty());

    // The same failure a day later, with no sign-in since: nobody can make the agent sign in, and the cause may be gone.
    // The check passes again, and its last line is a note that names the agent.
    let api = FakeApi::lenient();
    tenant(&api);
    api.expect(Method::Post, query, 200, sign_in_answer(json!([
        ["user-triage", "Microsoft Graph", "app-graph", 3, 2, hours_ago(60), hours_ago(25), "53003"],
        ["sp-triage", "Security Copilot API", "app-copilot", 12, 0, hours_ago(1), null, ""]])));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-ready" };
    let checks = readiness(&ctx).await.unwrap();
    assert!(checks.iter().all(|c| c.ok), "{checks:?}");
    assert_eq!(last(&checks), (true, "Note that a sign-in of Triage Agent failed more than a day ago and none to the same resource has succeeded since; Entra ID > Sign-in logs shows it with its reason.".to_owned()));
    assert!(checks.iter().all(|c| !c.line.contains("none that still fails")), "the note stands in place of the count: {checks:?}");

    // Both failures lie before a later success: ready, and the line counts the accounts that signed in.
    // This answer is spelled as the Log Analytics endpoint spells it, with its counts as text.
    let api = FakeApi::lenient();
    tenant(&api);
    api.expect(Method::Post, query, 200, json!({"tables": [{"name": "PrimaryResult", "columns": [
        {"name": "PrincipalId", "type": "string"}, {"name": "Resource", "type": "string"}, {"name": "ResourceAppId", "type": "string"}, {"name": "Success", "type": "long"},
        {"name": "Failure", "type": "long"}, {"name": "LastSuccess", "type": "datetime"}, {"name": "LastFailure", "type": "datetime"}, {"name": "LastFailureCode", "type": "string"}],
        "rows": [["user-triage", "Microsoft Graph", "app-graph", "3", "2", hours_ago(1), hours_ago(2), "53003"],
                 ["sp-triage", "Security Copilot API", "app-copilot", "12", "0", hours_ago(1), "", ""]]}]}));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-ready" };
    let checks = readiness(&ctx).await.unwrap();
    assert!(checks.iter().all(|c| c.ok), "{checks:?}");
    assert_eq!(last(&checks), (true, "The agents' sign-in records of the last 7 days show 2 account(s) signing in and none that still fails.".to_owned()));

    // No record of the agents in the workspace: there was nothing to check.
    let api = FakeApi::lenient();
    tenant(&api);
    api.expect(Method::Post, query, 200, sign_in_answer(json!([])));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-ready" };
    assert_eq!(last(&readiness(&ctx).await.unwrap()), (true, "The lab's workspace has no sign-in records of the agents from the last 7 days, so there was nothing to check.".to_owned()));

    // The query fails (a new workspace has no sign-in tables yet), or answers something else: ready, with a line that says so.
    let not_yet = "The agents' sign-in records could not be read yet; they reach the lab's workspace a few minutes after an agent first signs in.";
    for (status, body) in [
        (400, json!({"error": {"code": "BadArgumentError", "message": "The request had some invalid properties", "innererror": {"code": "SemanticError", "message": "Failed to resolve table expression"}}})),
        (503, json!({"error": {"code": "ServiceUnavailable", "message": "The service is unavailable."}})),
        (200, json!({"value": []})),
    ] {
        let api = FakeApi::lenient();
        tenant(&api);
        api.expect(Method::Post, query, status, body.clone());
        let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-ready" };
        let checks = readiness(&ctx).await.unwrap();
        assert!(checks.iter().all(|c| c.ok), "{status}: {checks:?}");
        assert_eq!(last(&checks), (true, not_yet.to_owned()), "{status}");
        // The step is done, and its evidence ends with that line.
        let api = FakeApi::lenient();
        tenant(&api);
        api.expect(Method::Post, query, status, body);
        let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-ready" };
        match PerceptionReady.inspect(&ctx).await.unwrap() {
            Inspection::Done { evidence } => assert!(evidence.ends_with(not_yet), "{status}: {evidence}"),
            other => panic!("{status}: {other:?}"),
        }
    }
}

/// The gap the grant table cannot show by itself: the table gives an agent's
/// Azure role on the lab subscription to one of its accounts, and the
/// sign-in records show the other account signing in to Azure, with no role
/// on the whole subscription. The readiness check names that account and
/// says what to give it. It grants nothing itself.
#[tokio::test]
async fn an_account_that_signs_in_to_azure_while_the_agents_azure_role_is_with_its_other_account_holds_readiness_back() {
    use super::perception::{AZ_KEY_VAULT_READER, AZ_LOG_ANALYTICS_READER, AZ_READER, AZ_SECURITY_READER, AZ_SENTINEL_READER, RECON_GRAPH_PERMISSIONS};
    use super::perception_ready::{readiness, Check};
    let sub = "/subscriptions/22222222-2222-2222-2222-222222222222";
    let arm = "797f4846-ba00-4fd7-ba43-dac1f8f63013";
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "workspaceId", LAB_WORKSPACE).unwrap();
    let lab = lab();
    let role = |role: &str, scope: &str| json!({"properties": {"roleDefinitionId": format!("{sub}/providers/Microsoft.Authorization/roleDefinitions/{role}"), "scope": scope}});
    let query = "law-e7lab-abc123/api/query?api-version=2020-08-01";
    let no_role = "The agent user of Recon Agent signs in to Azure but has no Azure role on the lab subscription, so it finds none of the lab's resources there, or only single ones. Give each account named here Reader on the lab subscription (Azure portal > Subscriptions > the lab subscription > Access control (IAM) > Add role assignment).";
    // The Recon Agent's identity holds everything the grant table asks, and its agent user (which the table gives nothing) signs in to Azure Resource Manager.
    let recon = |api: &FakeApi, held: Option<serde_json::Value>| {
        perception_tenant(api, json!([{"id": "sp-recon", "displayName": "Recon Agent", "accountEnabled": true}]), json!([{"id": "user-recon", "displayName": "Recon Agent", "accountEnabled": true, "identityParentId": "sp-recon"}]));
        let graph: Vec<_> = RECON_GRAPH_PERMISSIONS.iter().map(|p| json!({"value": p, "id": format!("r-{p}")})).collect();
        let granted: Vec<_> = RECON_GRAPH_PERMISSIONS.iter().map(|p| json!({"appRoleId": format!("r-{p}")})).collect();
        api.expect(Method::Get, "servicePrincipals(appId='00000003", 200, json!({"id": "graph-sp", "appRoles": graph}))
            .expect(Method::Get, "servicePrincipals/sp-recon/appRoleAssignments", 200, json!({"value": granted}))
            .expect(Method::Get, "principalId%20eq%20'sp-recon'", 200, json!({"value": [role(AZ_READER, sub), role(AZ_KEY_VAULT_READER, sub), role(AZ_LOG_ANALYTICS_READER, sub), role(AZ_SECURITY_READER, sub)]}))
            .expect(Method::Post, query, 200, sign_in_answer(json!([
                ["user-recon", "Azure Resource Manager", arm, 6, 0, hours_ago(3), null, ""],
                ["sp-recon", "Azure Resource Manager", arm, 40, 0, hours_ago(3), null, ""]])));
        match held {
            Some(held) => api.expect(Method::Get, "principalId%20eq%20'user-recon'", 200, json!({"value": held})),
            None => api.expect(Method::Get, "principalId%20eq%20'user-recon'", 403, json!({"error": {"code": "AuthorizationFailed", "message": "The client does not have authorization."}})),
        };
    };
    let last = |checks: &[Check]| checks.last().map(|c| (c.ok, c.line.clone())).expect("a line");
    let quiet = "The agents' sign-in records of the last 7 days show 2 account(s) signing in and none that still fails.";

    // Only a role on one resource or one resource group, or no role at all: named, with what to give it.
    for held in [json!([role(AZ_SENTINEL_READER, LAB_WORKSPACE)]), json!([role(AZ_READER, &format!("{sub}/resourceGroups/rg-e7lab-abc123"))]), json!([])] {
        let api = FakeApi::lenient();
        recon(&api, Some(held.clone()));
        let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-ready" };
        let checks = readiness(&ctx).await.unwrap();
        assert_eq!(last(&checks), (false, no_role.to_owned()), "{held}");
        assert_eq!(checks.iter().filter(|c| !c.ok).count(), 1, "{checks:?}");
        assert!(checks.iter().all(|c| !c.line.starts_with("Note that")), "{checks:?}");
        // Its roles are read on the subscription, as the grant step reads them. The identity's Azure roles are the grant check's to
        // judge: they are read once, by that check.
        assert_eq!(api.calls_matching(Method::Get, &format!("{sub}/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01&$filter=principalId%20eq%20'user-recon'")).len(), 1);
        assert_eq!(api.calls_matching(Method::Get, "principalId%20eq%20'sp-recon'").len(), 1);
        // Nothing is granted or recorded.
        assert!(api.calls.lock().unwrap().iter().all(|(m, u, _)| *m == Method::Get || u.contains("ResourceGraph") || u.contains("/api/query?")), "reads only");
        assert!(journal.open_entries("abc123").unwrap().is_empty());
    }

    // A role at the subscription itself, at a management group above it, or at the root: it reads the whole subscription.
    for scope in [sub, "/subscriptions/22222222-2222-2222-2222-222222222222/", "/providers/Microsoft.Management/managementGroups/mg-lab", "/"] {
        let api = FakeApi::lenient();
        recon(&api, Some(json!([role(AZ_SENTINEL_READER, LAB_WORKSPACE), role(AZ_READER, scope)])));
        let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-ready" };
        let checks = readiness(&ctx).await.unwrap();
        assert!(checks.iter().all(|c| c.ok), "{scope}: {checks:?}");
        assert_eq!(last(&checks), (true, quiet.to_owned()), "{scope}");
    }

    // Its roles could not be read: nothing is claimed about it.
    let api = FakeApi::lenient();
    recon(&api, None);
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-ready" };
    let checks = readiness(&ctx).await.unwrap();
    assert!(checks.iter().all(|c| c.ok), "{checks:?}");
    assert_eq!(last(&checks), (true, quiet.to_owned()));

    // The Web App Risk Reduction Agent's agent user is in the grant table with Azure Reader on the lab subscription:
    // the grant check judges it and names what is missing, and this check adds no line of its own.
    let api = FakeApi::lenient();
    perception_tenant(&api, json!([{"id": "sp-risk-web", "displayName": "Web App Risk Reduction Agent", "accountEnabled": true}]), json!([{"id": "user-risk-web", "displayName": "Web App Risk Reduction Agent", "accountEnabled": true, "identityParentId": "sp-risk-web"}]));
    api.expect(Method::Get, "roleManagement/defender/roleAssignments", 200, json!({"value": [{"displayName": "Agent", "principalIds": ["user-risk-web"]}]}))
        .expect(Method::Get, "principalId%20eq%20'sp-risk-web'", 200, json!({"value": [role(AZ_READER, sub)]}))
        .expect(Method::Get, "principalId%20eq%20'user-risk-web'", 200, json!({"value": []}))
        .expect(Method::Post, query, 200, sign_in_answer(json!([["user-risk-web", "Azure Resource Manager", arm, 4, 0, hours_ago(3), null, ""]])));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-ready" };
    let checks = readiness(&ctx).await.unwrap();
    let failing: Vec<&str> = checks.iter().filter(|c| !c.ok).map(|c| c.line.as_str()).collect();
    assert_eq!(failing, ["Still missing: Azure Reader on the lab subscription → Web App Risk Reduction Agent's agent user. Choose Continue hydrating: the step 'Give Perception's agents the access setup leaves out' gives it."]);
    assert_eq!(last(&checks), (true, "The agents' sign-in records of the last 7 days show 1 account(s) signing in and none that still fails.".to_owned()));
    assert_eq!(api.calls_matching(Method::Get, "principalId%20eq%20'user-risk-web'").len(), 1, "read once, by the grant check");
}

/// An agent user signs in to Azure to read what it has a role on: the lab's
/// Sentinel workspace, with the role the app gives the Attack Investigation
/// Agent there or the one Defender gives each agent user of a workspace that
/// is active in unified RBAC. The grant table asks no Azure role on the
/// subscription for these agents, so a lab that was ready stays ready: the
/// check notes the account, and fails nothing. With no Azure role in the
/// subscription at all the account reads nothing there, and that is named.
#[tokio::test]
async fn an_agent_user_that_reads_azure_with_a_role_on_the_workspace_alone_is_noted_and_stays_ready() {
    use super::perception::{AZ_READER, AZ_SENTINEL_READER, ENTRA_SECURITY_READER};
    use super::perception_ready::{readiness, Check, PerceptionReady};
    let sub = "/subscriptions/22222222-2222-2222-2222-222222222222";
    let arm = "797f4846-ba00-4fd7-ba43-dac1f8f63013";
    let urbac_reader = "78b7345a-1e1b-483a-ac62-62228c6ea89d";
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "workspaceId", LAB_WORKSPACE).unwrap();
    let lab = lab();
    let role = |role: &str, scope: &str| json!({"properties": {"principalId": "user-triage", "roleDefinitionId": format!("{sub}/providers/Microsoft.Authorization/roleDefinitions/{role}"), "scope": scope}});
    let query = "law-e7lab-abc123/api/query?api-version=2020-08-01";
    let last = |checks: &[Check]| checks.last().map(|c| (c.ok, c.line.clone())).expect("a line");
    let quiet = "The agents' sign-in records of the last 7 days show 2 account(s) signing in and none that still fails.";
    let note = "Note that the agent user of Triage Agent signs in to Azure without an Azure role on the whole lab subscription. If such an agent does not find the lab's resources in Azure, give that account Reader on the lab subscription (Azure portal > Subscriptions > the lab subscription > Access control (IAM) > Add role assignment).";
    // The Triage Agent's two accounts signed in: its agent user to Azure Resource Manager, its identity to Perception's own service.
    let triage = |api: &FakeApi, held: serde_json::Value| {
        perception_tenant(api, json!([{"id": "sp-triage", "displayName": "Triage Agent", "accountEnabled": true}]), json!([{"id": "user-triage", "displayName": "Triage Agent", "accountEnabled": true, "identityParentId": "sp-triage"}]));
        api.expect(Method::Get, "roleManagement/defender/roleAssignments", 200, json!({"value": [{"displayName": "Agent", "principalIds": ["user-triage"]}]}))
            .expect(Method::Get, "law-e7lab-abc123/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01&$filter=atScope()", 200, json!({"value": [role(urbac_reader, LAB_WORKSPACE)]}))
            .expect(Method::Post, query, 200, sign_in_answer(json!([
                ["user-triage", "Azure Resource Manager", arm, 6, 0, hours_ago(3), null, ""],
                ["sp-triage", "Security Copilot API", "app-copilot", 12, 0, hours_ago(2), null, ""]])))
            .expect(Method::Get, "principalId%20eq%20'user-triage'", 200, json!({"value": held}));
    };

    // No Azure role in the lab subscription at all: the account that signs in to Azure reads nothing of the lab there, so
    // the check names it and holds the step back.
    let api = FakeApi::lenient();
    triage(&api, json!([]));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-ready" };
    let checks = readiness(&ctx).await.unwrap();
    let no_role = "The agent user of Triage Agent signs in to Azure but has no Azure role on the lab subscription, so it finds none of the lab's resources there, or only single ones. Give each account named here Reader on the lab subscription (Azure portal > Subscriptions > the lab subscription > Access control (IAM) > Add role assignment).";
    assert_eq!(last(&checks), (false, no_role.to_owned()));
    assert_eq!(checks.iter().filter(|c| !c.ok).count(), 1, "{checks:?}");
    assert!(checks.iter().all(|c| !c.line.starts_with("Note that the agent user")), "{checks:?}");
    assert!(journal.open_entries("abc123").unwrap().is_empty());

    // Defender's own role on the workspace, or a role on the lab's resource group: ready, with the count of the accounts
    // and then the note.
    for held in [json!([role(urbac_reader, LAB_WORKSPACE)]), json!([role(AZ_READER, &format!("{sub}/resourceGroups/rg-e7lab-abc123"))])] {
        let api = FakeApi::lenient();
        triage(&api, held.clone());
        let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-ready" };
        let checks = readiness(&ctx).await.unwrap();
        assert!(checks.iter().all(|c| c.ok), "{held}: {checks:?}");
        assert_eq!(last(&checks), (true, note.to_owned()), "{held}");
        assert_eq!(checks[checks.len() - 2].line, quiet, "{held}");
        // Its roles are read on the subscription; the identity did not sign in to Azure, so its roles are not read. Nothing is granted or recorded.
        assert_eq!(api.calls_matching(Method::Get, &format!("{sub}/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01&$filter=principalId%20eq%20'user-triage'")).len(), 1);
        assert!(api.calls_matching(Method::Get, "principalId%20eq%20'sp-triage'").is_empty());
        assert!(api.calls.lock().unwrap().iter().all(|(m, u, _)| *m == Method::Get || u.contains("ResourceGraph") || u.contains("/api/query?")), "reads only");
        assert!(journal.open_entries("abc123").unwrap().is_empty());
    }
    // The step is done, and its evidence ends with the note.
    let api = FakeApi::lenient();
    triage(&api, json!([role(urbac_reader, LAB_WORKSPACE)]));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-ready" };
    match PerceptionReady.inspect(&ctx).await.unwrap() {
        Inspection::Done { evidence } => assert!(evidence.ends_with(&format!("No Conditional Access policy blocks the agents. {quiet} {note}")), "{evidence}"),
        other => panic!("{other:?}"),
    }

    // A role at the subscription or above it: no note.
    for scope in [sub, "/providers/Microsoft.Management/managementGroups/mg-lab"] {
        let api = FakeApi::lenient();
        triage(&api, json!([role(AZ_READER, scope)]));
        let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-ready" };
        assert_eq!(last(&readiness(&ctx).await.unwrap()), (true, quiet.to_owned()), "{scope}");
    }

    // The Attack Investigation Agent's agent user holds what the grant table gives it: Entra Security Reader, and Microsoft Sentinel
    // Reader on the lab's workspace. It signs in to Azure to read that workspace. The grant check judges its Azure role, so this
    // check reads none of its roles and has nothing to say about it.
    let api = FakeApi::lenient();
    perception_tenant(&api, json!([{"id": "sp-investigate", "displayName": "Attack Investigation Agent", "accountEnabled": true}]), json!([{"id": "user-investigate", "displayName": "Attack Investigation Agent", "accountEnabled": true, "identityParentId": "sp-investigate"}]));
    api.expect(Method::Get, "roleManagement/directory/roleAssignments?$filter=principalId%20eq%20'user-investigate'", 200, json!({"value": [{"roleDefinitionId": ENTRA_SECURITY_READER}]}))
        .expect(Method::Get, "Microsoft.Authorization/roleAssignments?api-version=2022-04-01&$filter=principalId%20eq%20'user-investigate'", 200, json!({"value": [role(AZ_SENTINEL_READER, LAB_WORKSPACE)]}))
        .expect(Method::Get, "roleManagement/defender/roleAssignments", 200, json!({"value": [{"displayName": "Agent", "principalIds": ["user-investigate"]}]}))
        .expect(Method::Get, "$filter=atScope()", 200, json!({"value": [{"properties": {"principalId": "user-investigate", "roleDefinitionId": format!("{sub}/providers/Microsoft.Authorization/roleDefinitions/{urbac_reader}"), "scope": LAB_WORKSPACE}}]}))
        .expect(Method::Post, query, 200, sign_in_answer(json!([["user-investigate", "Azure Resource Manager", arm, 9, 0, hours_ago(3), null, ""]])));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-ready" };
    let checks = readiness(&ctx).await.unwrap();
    assert!(checks.iter().all(|c| c.ok), "{checks:?}");
    assert_eq!(last(&checks), (true, "The agents' sign-in records of the last 7 days show 1 account(s) signing in and none that still fails.".to_owned()));
    assert_eq!(api.calls_matching(Method::Get, "principalId%20eq%20'user-investigate'").len(), 2, "its directory roles and its Azure roles, read once each by the grant check");
}

/// A colleague's agent identity that carries the name of one of Perception's
/// agents: the app cannot tell whose sign-ins are whose, so the records of
/// that name are not read and never hold readiness back.
#[tokio::test]
async fn the_sign_ins_of_a_name_two_identities_carry_do_not_hold_readiness_back() {
    use super::perception_ready::readiness;
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "workspaceId", LAB_WORKSPACE).unwrap();
    let lab = lab();
    let query = "law-e7lab-abc123/api/query?api-version=2020-08-01";
    let api = FakeApi::lenient();
    perception_tenant(
        &api,
        json!([
            {"id": "aaaa-0001", "displayName": "Triage Agent", "accountEnabled": true},
            {"id": "aaaa-0002", "displayName": "Triage Agent", "accountEnabled": true},
            {"id": "aaaa-0003", "displayName": "Threat Hunting Agent", "accountEnabled": true}]),
        json!([
            {"id": "bbbb-0001", "displayName": "Triage Agent", "accountEnabled": true, "identityParentId": "aaaa-0001"},
            {"id": "bbbb-0002", "displayName": "Triage Agent", "accountEnabled": true, "identityParentId": "aaaa-0002"},
            {"id": "bbbb-0003", "displayName": "Threat Hunting Agent", "accountEnabled": true, "identityParentId": "aaaa-0003"}]),
    );
    // Perception's own Triage Agent has its Defender role; the colleague's agent user fails to sign in and reads Azure with no role.
    api.expect(Method::Get, "roleManagement/defender/roleAssignments", 200, json!({"value": [{"displayName": "Agent", "principalIds": ["bbbb-0001", "bbbb-0003"]}]}))
        .expect(Method::Get, "$filter=atScope()", 200, json!({"value": []}))
        .expect(Method::Post, query, 200, sign_in_answer(json!([
            ["bbbb-0002", "Microsoft Graph", "app-graph", 0, 4, null, hours_ago(1), "53003"],
            ["bbbb-0002", "Azure Resource Manager", "797f4846-ba00-4fd7-ba43-dac1f8f63013", 5, 0, hours_ago(1), null, ""],
            ["bbbb-0003", "Microsoft Graph", "app-graph", 7, 0, hours_ago(1), null, ""]])));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-ready" };
    let checks = readiness(&ctx).await.unwrap();
    assert!(checks.iter().all(|c| c.ok), "{checks:?}");
    assert!(checks.iter().all(|c| !c.line.contains("could not sign in") && !c.line.contains("signs in to Azure")), "{checks:?}");
    // The query asks for the Threat Hunting Agent's two accounts only, and no Azure role of the other name is read.
    let sent = api.calls_matching(Method::Post, "api/query");
    let asked = sent[0].as_ref().unwrap()["query"].as_str().unwrap().to_owned();
    assert!(asked.starts_with("let ids = dynamic([\"aaaa-0003\",\"bbbb-0003\"]);"), "{asked}");
    assert!(api.calls.lock().unwrap().iter().all(|(_, url, _)| !url.contains("principalId%20eq%20'bbbb-0002'")));
}

/// A check that could not run says so in a sentence the window reads as one,
/// without the request's path: with the path in it, the window takes
/// everything after it for part of Microsoft's answer, and the lines on the
/// agents' sign-ins that follow would not be shown.
#[tokio::test]
async fn a_conditional_access_read_error_does_not_hide_the_lines_after_it() {
    use super::errors::readable_message;
    use super::perception_ready::{readiness, PerceptionReady};
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "workspaceId", LAB_WORKSPACE).unwrap();
    let lab = lab();
    let tenant = |api: &FakeApi| {
        api.expect(Method::Get, "agenticSecurity/playbookDefinitions", 200, json!({"value": [{"id": "pb-1", "displayName": "Triage alert"}]}))
            .expect(Method::Get, "microsoft.graph.agentIdentity", 200, json!({"value": [{"id": "sp-triage", "displayName": "Triage Agent", "accountEnabled": true}]}))
            .expect(Method::Get, "microsoft.graph.agentUser", 200, json!({"value": [{"id": "user-triage", "displayName": "Triage Agent", "accountEnabled": true, "identityParentId": "sp-triage"}]}))
            .expect(Method::Get, "roleManagement/defender/roleAssignments", 200, json!({"value": [{"displayName": "Agent", "principalIds": ["user-triage"]}]}))
            .expect(Method::Get, "$filter=atScope()", 200, json!({"value": [{"properties": {"principalId": "user-triage", "roleDefinitionId": "/providers/Microsoft.Authorization/roleDefinitions/78b7345a-1e1b-483a-ac62-62228c6ea89d", "scope": LAB_WORKSPACE}}]}))
            .expect(Method::Get, "conditionalAccess/policies", 503, json!({"error": {"code": "ServiceUnavailable", "message": "The service is unavailable."}}))
            .expect(Method::Post, "law-e7lab-abc123/api/query?api-version=2020-08-01", 200, sign_in_answer(json!([["user-triage", "Microsoft Graph", "app-graph", 0, 2, null, hours_ago(1), "53003"]])));
    };
    let api = FakeApi::lenient();
    tenant(&api);
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-ready" };
    let checks = readiness(&ctx).await.unwrap();
    let unread = checks.iter().find(|c| c.line.contains("Conditional Access")).expect("the Conditional Access line");
    assert_eq!((unread.ok, unread.line.as_str()), (false, "Could not read Conditional Access policies: Microsoft answered 503: The service is unavailable."));
    // The step's message as the window shows it: both lines, whole.
    let api = FakeApi::lenient();
    tenant(&api);
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "perception-ready" };
    let message = PerceptionReady.apply(&ctx).await.unwrap_err();
    let shown = readable_message(&message);
    assert_eq!(shown, message, "nothing in it for the window to cut at");
    assert!(shown.contains("Could not read Conditional Access policies: Microsoft answered 503: The service is unavailable. The agent user of Triage Agent could not sign in to Microsoft Graph (error 53003)."), "{shown}");
    assert!(shown.ends_with("a day after its last failed sign-in. This step turns done by itself once that is put right."), "{shown}");
}

/// The plan of a lab whose final Perception check passed before and does not
/// now. A run changes nothing at this step, so the plan does not promise
/// that it puts anything right: it gives the check's lines as the sentences
/// they are, each with where the person fixes it, and says that a run
/// checks again.
#[tokio::test]
async fn a_final_check_that_no_longer_passes_shows_its_lines_and_promises_no_repair() {
    use super::perception_ready::PerceptionReady;
    let journal = Journal::in_memory().unwrap();
    journal.set_step("abc123", "perception-ready", StepState::Done, "Verified.").unwrap();
    let api = FakeApi::lenient();
    api.expect(Method::Get, "agenticSecurity/playbookDefinitions", 200, json!({"value": [{"id": "pb-1", "displayName": "Triage alert"}]}))
        .expect(Method::Get, "microsoft.graph.agentIdentity", 200, json!({"value": [{"id": "sp-triage", "displayName": "Triage Agent", "accountEnabled": true}]}))
        .expect(Method::Get, "microsoft.graph.agentUser", 200, json!({"value": [{"id": "user-triage", "displayName": "Triage Agent", "accountEnabled": true, "identityParentId": "sp-triage"}]}))
        .expect(Method::Get, "roleManagement/defender/roleAssignments", 200, json!({"value": []}))
        .expect(Method::Get, "conditionalAccess/policies", 200, json!({"value": [{"displayName": "Block agents", "state": "enabled", "grantControls": {"builtInControls": ["block"]}, "conditions": {"clientApplications": {"includeAgentIdServicePrincipals": ["All"]}}}]}));
    let steps: Vec<Box<dyn Step>> = vec![Box::new(PerceptionReady)];
    let planned = plan(&lab(), &api, &journal, &steps).await.unwrap();
    assert_eq!(planned[0].state, StepState::Pending);
    assert_eq!(
        planned[0].message,
        "Changed since it was built. No Defender role for the agent user of Triage Agent. Perception gives each agent its Defender role when the agent is set up, and without it the agent cannot read Defender's alerts and data. In the Defender portal, a role named Agent under System > Permissions > Microsoft Defender XDR > Roles should hold the agent's user, and Perception > Agents shows the agent's setup. Conditional Access blocks the agents: Block agents. Exclude Perception's agents from it (Entra admin center > Conditional Access). Continue hydrating checks it again."
    );
    // No sentence ends twice, no two lines are joined as a list, and nothing is promised that a run does not do.
    assert!(!planned[0].message.contains("..") && !planned[0].message.contains(".; ") && !planned[0].message.contains("puts it right"), "{}", planned[0].message);
    // The step costs nothing, and its guide leads to each place a line names and to no other.
    assert!(remaining_cost(&planned, &[]).is_empty());
    let guide = &planned[0].guide;
    assert!(guide.iter().any(|item| item.url == Some("https://security.microsoft.com/mtp_roles") && item.control == Some("Agent")), "{guide:?}");
    assert!(guide.iter().any(|item| item.url.is_some_and(|url| url.contains("ConditionalAccess"))), "{guide:?}");
    assert!(!guide.iter().any(|item| item.control == Some("Entra ID > Sign-in logs") || item.url.is_some_and(|url| url.contains("portal.azure.com"))), "{guide:?}");
    assert_eq!(guide.last().unwrap().action, "Come back here. The app checks it by itself.");
}

/// While the check waits for the person it asks for what is missing now, not
/// for what the last run found, and its clicks belong to the same finding.
#[test]
fn a_check_that_waits_asks_for_what_is_missing_now() {
    use super::super::perception_ready::PerceptionReady;
    let found = Inspection::Needed { changes: vec!["Conditional Access blocks the agents: Block agents. Exclude Perception's agents from it (Entra admin center > Conditional Access).".into()] };
    let asked = PerceptionReady.asks(&found).unwrap();
    assert_eq!(asked, "Perception is not ready yet. Conditional Access blocks the agents: Block agents. Exclude Perception's agents from it (Entra admin center > Conditional Access). This step turns done by itself once that is put right.");
    assert!(PerceptionReady.guide(&lab(), &found)[0].url.unwrap().contains("ConditionalAccess"));
    // Done, or waiting for an earlier step: nothing to ask and nothing to click.
    let done = Inspection::Done { evidence: String::new() };
    assert!(PerceptionReady.asks(&done).is_none() && PerceptionReady.guide(&lab(), &done).is_empty());
    // The prerequisites step: what is done is not asked for, and what costs money is named as a choice.
    let lines = ["Already done: Perception API readable. Readable.", "Still missing: Lab workspace connected to the Defender portal. Finish the step 'Connect the workspace to the Defender portal'.", "Your choice: Defender CSPM plan. Off."].map(str::to_owned);
    let found = Inspection::Needed { changes: lines.to_vec() };
    let step = super::super::secops::PerceptionReadiness;
    let asked = step.asks(&found).unwrap();
    assert!(!asked.contains("Readable") && asked.contains("Still missing: Lab workspace") && asked.ends_with("Costs you decide on (not needed to go on): Your choice: Defender CSPM plan. Off.."), "{asked}");
    assert!(step.guide(&lab(), &found).iter().any(|item| item.control == Some("⋮ > Connect")) && step.guide(&lab(), &found).len() == 3);
}

/// Perception is off only when Microsoft says so: a read that failed is
/// said as such, never taken for a tenant without it.
#[tokio::test]
async fn a_perception_read_that_failed_is_not_perception_off() {
    for (status, answers) in [(200, Some(true)), (404, None), (403, Some(false)), (503, None), (401, None)] {
        let api = FakeApi::lenient();
        api.expect(Method::Get, "agenticSecurity/playbookDefinitions", status, json!({ "value": [{ "id": "p1" }] }));
        assert_eq!(secops::perception_answers(&api).await.ok(), answers, "{status}");
    }
    // An answer without a list says nothing either.
    let api = FakeApi::lenient();
    api.expect(Method::Get, "agenticSecurity/playbookDefinitions", 200, json!({ "items": [] }));
    assert!(secops::perception_answers(&api).await.unwrap_err().to_string().contains("in a form this version of the app does not know"));
    // A refusal says nothing about Perception while the lab app may not read it.
    for (granted, answers) in [("User.Read", None), ("Perception.Read.All", Some(false))] {
        let api = FakeApi::lenient();
        api.grant(granted);
        api.expect(Method::Get, "agenticSecurity/playbookDefinitions", 403, json!({}));
        assert_eq!(secops::perception_answers(&api).await.ok(), answers, "{granted}");
    }
}

/// Without a token nothing was asked: a step that reads or changes something
/// says that the sign-in ended, never that the lab app lacks a permission.
#[tokio::test]
async fn an_ended_sign_in_is_never_said_as_a_missing_permission() {
    struct SignedOut;
    #[async_trait::async_trait]
    impl crate::api::Api for SignedOut {
        async fn send(&self, _: Method, _: &str, _: Option<serde_json::Value>) -> Result<crate::api::ApiResponse, crate::api::ApiError> {
            Err(crate::api::ApiError::SignedOut(crate::state::signed_out_message().into()))
        }
    }
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", scenarios::SIGNALS_AT, "2026-12-24 10:00").unwrap();
    let mut lab = lab();
    lab.operator_upn = "admin@contoso.com".into();
    let ctx = StepCtx { lab: &lab, api: &SignedOut, journal: &journal, step_id: "perception-signals" };
    let said = [
        scenario_alerts::read(&SignedOut, &journal, "abc123").await.err().unwrap(),
        scenario_phish::send(&ctx).await.unwrap_err(),
        secops::perception_billing(&SignedOut).await.unwrap_err(),
        agentchat::readable("abc123", "t", &crate::api::ApiError::SignedOut(crate::state::signed_out_message().into())),
    ];
    for said in said {
        assert!(said.contains("You were signed out. Sign in on Connect, then run it again."), "{said}");
        assert!(!said.contains("Set up this tenant again") && !said.contains("Permission required"), "{said}");
    }
}

/// The setting being there is not enough: it has to send the lab's logs, to
/// the lab's workspace. Other logs you turned on in it stay on.
#[tokio::test]
async fn an_entra_log_setting_that_no_longer_sends_is_put_right() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "entra-diagnostics" };
    ctx.set_output("workspaceId", "/subscriptions/x/workspaces/ws").unwrap();
    let setting = |workspace: &str, audit: bool| json!({"properties": {"workspaceId": workspace, "logs": [
        {"category": "AuditLogs", "enabled": audit}, {"category": "SignInLogs", "enabled": true},
        {"category": "NonInteractiveUserSignInLogs", "enabled": true}, {"category": "ServicePrincipalSignInLogs", "enabled": true},
        {"category": "RiskyUsers", "enabled": true}]}});
    api.expect(Method::Get, "diagnosticSettings/", 404, json!({})).expect(Method::Put, "diagnosticSettings/", 200, json!({}));
    steps::EntraDiagnostics.apply(&ctx).await.unwrap();
    api.expect(Method::Get, "diagnosticSettings/", 200, setting("/SUBSCRIPTIONS/x/workspaces/ws", true));
    assert!(matches!(steps::EntraDiagnostics.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
    api.expect(Method::Get, "diagnosticSettings/", 200, setting("/subscriptions/x/workspaces/other", false));
    let Inspection::Needed { changes } = steps::EntraDiagnostics.inspect(&ctx).await.unwrap() else { panic!("sends elsewhere") };
    assert!(changes.len() == 2 && changes[0].contains("Stream AuditLogs to"), "{changes:?}");
    api.expect(Method::Get, "diagnosticSettings/", 200, setting("/subscriptions/x/workspaces/other", false)).expect(Method::Put, "diagnosticSettings/", 200, json!({}));
    steps::EntraDiagnostics.apply(&ctx).await.unwrap();
    let sent = api.calls_matching(Method::Put, "diagnosticSettings/")[1].clone().unwrap();
    assert_eq!(sent["properties"]["workspaceId"], "/subscriptions/x/workspaces/ws");
    assert_eq!(sent["properties"]["logs"].as_array().unwrap().len(), 5, "RiskyUsers stays: {sent}");
    // Azure refuses allLogs next to single logs, so it stays alone.
    let all = json!([{"categoryGroup": "allLogs", "enabled": true}]);
    api.expect(Method::Get, "diagnosticSettings/", 200, json!({"properties": {"workspaceId": "/subscriptions/x/workspaces/other", "logs": all}})).expect(Method::Put, "diagnosticSettings/", 200, json!({}));
    steps::EntraDiagnostics.apply(&ctx).await.unwrap();
    assert_eq!(api.calls_matching(Method::Put, "diagnosticSettings/")[2].clone().unwrap()["properties"]["logs"], all);
}

/// The policy alone keeps no prompt evidence on an older Defender.
#[tokio::test]
async fn the_ai_protection_step_says_when_defender_is_too_old_for_prompt_evidence() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let mut lab = lab();
    lab.options.include_vm = true;
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "defender-ai-protection" };
    ctx.set_output("groupId", "g1").unwrap();
    ctx.set_output("managedDeviceId", "d1").unwrap();
    let policy = json!({"value": [{"id": "p1", "name": super::ai_agents::protection_policy_name("abc123"), "assignments": [{"target": {"groupId": "g1"}}]}]});
    for (platform, engine, old) in [("4.18.26090.9", "1.1.26100.4", true), ("4.18.26100.7", "1.1.26090.1", true), ("4.18.26110.2", "1.1.26110.1", false)] {
        api.expect(Method::Get, "configurationPolicies", 200, policy.clone())
            .expect(Method::Get, "windowsProtectionState", 200, json!({"antiMalwareVersion": platform, "engineVersion": engine, "signatureVersion": "1.455.1.0"}));
        let Inspection::Done { evidence } = super::ai_agents::DefenderAiProtection.inspect(&ctx).await.unwrap() else { panic!("assigned") };
        assert_eq!(evidence.contains("keeps no prompt evidence yet"), old, "{platform} {engine}: {evidence}");
    }
}
