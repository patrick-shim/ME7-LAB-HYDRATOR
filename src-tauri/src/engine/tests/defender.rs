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
