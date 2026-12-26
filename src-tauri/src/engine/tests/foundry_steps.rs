//! Foundry: the resource, the project, the sample and its publishing.

use super::*;

#[tokio::test]
async fn a_foundry_agent_from_an_earlier_try_is_reused_not_posted_again() {
    use super::foundry::FoundryAgent;
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let agent = json!({"name": "e7lab-abc123-helpdesk", "instance_identity": {"principal_id": "sp1"}});
    api.expect(Method::Get, "agents/e7lab-abc123-helpdesk", 200, agent.clone())
        .expect(Method::Get, "agents/e7lab-abc123-helpdesk", 200, agent)
        .expect(Method::Get, "servicePrincipals/sp1", 200, json!({"id": "sp1", "displayName": "helpdesk identity"}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "foundry-agent" };
    let message = FoundryAgent.apply(&ctx).await.unwrap();
    assert!(api.calls_matching(Method::Post, "agents").is_empty(), "no second POST");
    assert!(message.contains("helpdesk identity"));
    assert_eq!(journal.output("abc123", "agentIdentityId").unwrap().as_deref(), Some("sp1"));
}

/// Foundry can finish the agent's identity after the step's own wait, and
/// another computer can have made the agent: the identity is kept when the
/// agent is next seen done. Without it the publish step took the agent for
/// another one and published it again on every run.
#[tokio::test]
async fn an_agent_seen_done_keeps_its_identity_for_the_publish_step() {
    use super::foundry::FoundryAgent;
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let agent = json!({"name": "e7lab-abc123-helpdesk", "instance_identity": {"principal_id": "sp1"}});
    api.expect(Method::Get, "agents/e7lab-abc123-helpdesk", 200, agent.clone());
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "foundry-agent" };
    FoundryAgent.found_done(&ctx, "").await.unwrap();
    assert_eq!(journal.output("abc123", "agentIdentityId").unwrap().as_deref(), Some("sp1"));
    // No identity yet, or the agent cannot be read: nothing kept, nothing failed.
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, "agents/e7lab-abc123-helpdesk", 200, json!({"name": "e7lab-abc123-helpdesk"}))
        .expect(Method::Get, "agents/e7lab-abc123-helpdesk", 500, json!({"error": {"code": "InternalServerError"}}));
    let ctx = StepCtx { journal: &journal, ..ctx };
    FoundryAgent.found_done(&ctx, "").await.unwrap();
    FoundryAgent.found_done(&ctx, "").await.unwrap();
    assert!(journal.output("abc123", "agentIdentityId").unwrap().is_none());
}

#[tokio::test]
async fn creating_the_foundry_agent_waits_while_the_role_can_read_but_not_yet_write() {
    use super::foundry::FoundryAgent;
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let agent = json!({"name": "e7lab-abc123-helpdesk", "instance_identity": {"principal_id": "sp1"}});
    api.expect(Method::Get, "agents/e7lab-abc123-helpdesk", 404, json!({"error": {"code": "NotFound"}}))
        // Reading already works; creating is still refused for a while.
        .expect(Method::Post, "agents?", 403, json!({"error": {"code": "UserError", "message": "does not have permissions for Microsoft.CognitiveServices/accounts/AIServices/agents/write actions"}}))
        .expect(Method::Post, "agents?", 201, json!({"name": "e7lab-abc123-helpdesk"}))
        .expect(Method::Get, "agents/e7lab-abc123-helpdesk", 200, agent)
        .expect(Method::Get, "servicePrincipals/sp1", 200, json!({"id": "sp1", "displayName": "helpdesk identity"}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "foundry-agent" };
    let message = FoundryAgent.apply(&ctx).await.unwrap();
    assert_eq!(api.calls_matching(Method::Post, "agents?").len(), 2, "the refused create is sent again");
    assert!(message.contains("helpdesk identity"), "{message}");
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1, "the agent is recorded once");
}

#[tokio::test]
async fn a_foundry_403_waits_for_the_role_and_only_401_asks_for_consent() {
    use super::foundry::FoundryAgent;
    let journal = Journal::in_memory().unwrap();
    let api = FakeApi::new();
    let built = json!({"properties": {"provisioningState": "Succeeded"}});
    api.expect(Method::Get, "projects/lab-abc123?api-version=2025", 200, built.clone())
        .expect(Method::Get, "agents/", 403, json!({"error": {"code": "PermissionDenied"}}))
        .expect(Method::Get, "projects/lab-abc123?api-version=2025", 200, built)
        .expect(Method::Get, "agents/", 401, json!({"error": {"code": "Unauthorized"}}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "foundry-agent" };
    assert!(matches!(FoundryAgent.inspect(&ctx).await.unwrap(), Inspection::Unread { otherwise, .. } if otherwise[0].contains("take effect")));
    assert!(matches!(FoundryAgent.inspect(&ctx).await.unwrap(), Inspection::Blocked { reason } if reason.contains("Set up this tenant again")));
}

/// An agent built before is not "changed" because Azure or Foundry does not
/// answer: the plan keeps it built and says why it could not look.
#[tokio::test]
async fn an_agent_that_cannot_be_read_now_stays_built_in_the_plan() {
    use super::foundry::FoundryAgent;
    let steps: Vec<Box<dyn Step>> = vec![Box::new(FoundryAgent)];
    let project = |status: u16| {
        let api = FakeApi::new();
        api.expect(Method::Get, "projects/lab-abc123?api-version=2025", status, json!({"properties": {"provisioningState": "Succeeded"}}));
        api
    };
    let refused = project(200);
    refused.expect(Method::Get, "agents/", 403, json!({"error": {"code": "PermissionDenied"}}));
    for api in [project(503), refused] {
        let journal = Journal::in_memory().unwrap();
        journal.set_step("abc123", "foundry-agent", StepState::Done, "ok").unwrap();
        let planned = plan(&lab(), &api, &journal, &steps).await.unwrap();
        assert_eq!((&planned[0].state, planned[0].message.as_str()), (&StepState::Done, ""));
        assert!(matches!(&planned[0].inspection, Inspection::Done { evidence } if evidence.starts_with("Built; could not check it again just now: ")), "{:?}", planned[0].inspection);
    }
}

#[tokio::test]
async fn the_agent_step_waits_for_its_foundry_resource_and_its_new_address() {
    use super::foundry::FoundryAgent;
    let journal = Journal::in_memory().unwrap();
    let api = FakeApi::new();
    // No Foundry project yet: the resource's own address is never asked.
    api.expect(Method::Get, "projects/lab-abc123?api-version=2025", 404, json!(null))
        .expect(Method::Get, "projects/lab-abc123?api-version=2025", 200, json!({"properties": {"provisioningState": "Succeeded"}}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "foundry-agent" };
    assert!(matches!(FoundryAgent.inspect(&ctx).await.unwrap(), Inspection::Needed { changes } if changes[0].contains("once the Foundry project is ready")));
    assert!(api.calls_matching(Method::Get, "services.ai.azure.com").is_empty());
    // Built, but its new name has not reached DNS: a wait, not a lost network.
    struct NoDns<'a>(&'a FakeApi);
    #[async_trait::async_trait]
    impl crate::api::Api for NoDns<'_> {
        async fn send(&self, method: Method, url: &str, body: Option<serde_json::Value>) -> Result<crate::api::ApiResponse, crate::api::ApiError> {
            if url.contains("services.ai.azure.com") {
                return Err(crate::api::ApiError::failed(format!("Microsoft could not be reached (could not connect) at {}.", "https://aif-e7lab-abc123.services.ai.azure.com")));
            }
            self.0.send(method, url, body).await
        }
    }
    let no_dns = NoDns(&api);
    let ctx = StepCtx { lab: &lab(), api: &no_dns, journal: &journal, step_id: "foundry-agent" };
    let Inspection::Unread { why, otherwise: changes } = FoundryAgent.inspect(&ctx).await.unwrap() else { panic!("a wait") };
    assert_eq!(changes, [why]);
    assert!(changes[0].contains("does not answer yet") && !changes[0].contains("Microsoft could not be reached"), "{changes:?}");
}

#[tokio::test]
async fn a_soft_deleted_foundry_resource_is_purged_before_it_is_created_again() {
    use super::foundry::FoundryAccount;
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, "providers/Microsoft.CognitiveServices?", 200, json!({"registrationState": "NotRegistered"}))
        .expect(Method::Post, "providers/Microsoft.CognitiveServices/register", 200, json!({}))
        .expect(Method::Get, "providers/Microsoft.CognitiveServices?", 200, json!({"registrationState": "Registered"}))
        .expect(Method::Get, "accounts/aif-e7lab-abc123", 404, json!(null))
        .expect(Method::Get, "deletedAccounts/aif-e7lab-abc123", 200, json!({"id": "x"}))
        .expect(Method::Delete, "deletedAccounts/aif-e7lab-abc123", 202, json!(null))
        .expect(Method::Get, "deletedAccounts/aif-e7lab-abc123", 404, json!(null))
        .expect(Method::Get, "accounts/aif-e7lab-abc123", 404, json!(null))
        .expect(Method::Put, "accounts/aif-e7lab-abc123", 201, json!({}))
        .expect(Method::Get, "accounts/aif-e7lab-abc123", 200, json!({"properties": {"provisioningState": "Succeeded"}}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "foundry-account" };
    FoundryAccount.apply(&ctx).await.unwrap();
    assert_eq!(api.calls_matching(Method::Delete, "deletedAccounts").len(), 1);
    assert_eq!(api.remaining(), 0);
}

#[tokio::test]
async fn a_foundry_resource_an_interrupted_run_is_still_building_is_waited_for_not_sent_again() {
    use super::foundry::FoundryAccount;
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, "providers/Microsoft.CognitiveServices?", 200, json!({"registrationState": "Registered"}))
        .expect(Method::Get, "accounts/aif-e7lab-abc123", 200, json!({"properties": {"provisioningState": "Creating"}}))
        .expect(Method::Get, "accounts/aif-e7lab-abc123", 200, json!({"properties": {"provisioningState": "Creating"}}))
        .expect(Method::Get, "accounts/aif-e7lab-abc123", 200, json!({"properties": {"provisioningState": "Succeeded"}}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "foundry-account" };
    FoundryAccount.apply(&ctx).await.unwrap();
    assert!(api.calls_matching(Method::Put, "accounts").is_empty(), "no second create while Azure builds the first");
    // On the record once, so Dehydrate removes it.
    let entries = journal.open_entries("abc123").unwrap();
    assert_eq!(entries.len(), 1);
}

#[tokio::test]
async fn foundry_access_gives_you_foundry_user_on_the_project_and_on_the_foundry_resource() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "foundry-access" };
    ctx.set_output("groupId", "g1").unwrap();
    api.expect(Method::Get, "/v1.0/me?", 200, json!({"id": "me1"}));
    for _ in 0..4 {
        api.expect(Method::Get, "roleAssignments/", 404, json!({"error": {"code": "RoleAssignmentNotFound"}}))
            .expect(Method::Put, "roleAssignments/", 201, json!({}));
    }
    super::foundry::FoundryAccess.apply(&ctx).await.unwrap();
    let puts: Vec<(String, Value)> = api
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|(m, _, _)| *m == Method::Put)
        .map(|(_, u, b)| (u.clone(), b.clone().unwrap()))
        .collect();
    let mine: Vec<&(String, Value)> = puts
        .iter()
        .filter(|(_, b)| b["properties"]["principalId"] == "me1" && b["properties"]["roleDefinitionId"].as_str().unwrap().ends_with(super::foundry::FOUNDRY_USER))
        .collect();
    assert_eq!(mine.len(), 2, "{puts:?}");
    assert!(mine.iter().any(|(u, _)| u.contains("/projects/lab-abc123/providers/Microsoft.Authorization")), "on the project");
    assert!(mine.iter().any(|(u, _)| u.contains("/accounts/aif-e7lab-abc123/providers/Microsoft.Authorization")), "on the Foundry resource");
    let name = |u: &str| u.split("roleAssignments/").nth(1).unwrap().split('?').next().unwrap().to_owned();
    assert_ne!(name(&mine[0].0), name(&mine[1].0), "the same role at two scopes needs two assignment names");
    let labels: Vec<String> = journal.open_entries("abc123").unwrap().iter().map(|e| e.change.label().to_owned()).collect();
    assert!(labels.contains(&"Foundry User on the Foundry resource for you (operator)".to_string()), "{labels:?}");
}

/// The publish step's look at what earlier agents left: nothing.
fn nothing_left_behind(api: &FakeApi) {
    api.expect(Method::Get, "/v1.0/appCatalogs/teamsApps?$filter=distributionMethod eq 'organization'&$expand=appDefinitions($expand=bot)", 200, json!({"value": []}))
        .expect(Method::Get, "/v1.0/servicePrincipals/", 200, json!({"id": "agent-sp"}));
}

#[tokio::test]
async fn the_sample_agent_is_published_for_you_then_again_when_shared_with_the_organization() {
    use super::foundry::{AgentApproval, AgentPublish, PUBLISHED_KEY};
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let mut lab = lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "agent-publish" };
    ctx.set_output("agentIdentityId", "agent-sp-1").unwrap();
    let Inspection::Needed { changes } = AgentPublish.inspect(&ctx).await.unwrap() else { panic!("not published yet") };
    assert!(changes[0].contains("for you"), "{changes:?}");
    api.expect(Method::Get, "/agents/e7lab-abc123-helpdesk?api-version=v1", 200, json!({"instance_identity": {"principal_id": "agent-sp-1"}}))
        .expect(Method::Post, "/agents/e7lab-abc123-helpdesk/microsoft365/publish?api-version=v1", 400, json!({"error": {"code": "BadRequest", "message": "The version already exists."}}))
        .expect(Method::Post, "/microsoft365/publish", 200, json!({"titleId": "T_1"}));
    nothing_left_behind(&api);
    let message = AgentPublish.apply(&ctx).await.unwrap();
    assert!(message.contains("Your agents") && message.contains("E7 Lab helpdesk abc123") && !message.contains("older"), "{message}");
    let sent = api.calls_matching(Method::Post, "/microsoft365/publish");
    assert_eq!(sent[1].as_ref().unwrap()["publishScope"], "Shared");
    // The E7 icons go with it: 192x192 in color and a 32x32 outline, as PNG.
    use base64::Engine as _;
    for (field, size) in [("colorIconBase64", 192), ("outlineIconBase64", 32)] {
        let png = base64::engine::general_purpose::STANDARD.decode(sent[1].as_ref().unwrap()[field].as_str().unwrap()).unwrap();
        assert_eq!(&png[1..4], b"PNG", "{field}");
        let (w, h) = (u32::from_be_bytes(png[16..20].try_into().unwrap()), u32::from_be_bytes(png[20..24].try_into().unwrap()));
        assert_eq!((w, h), (size, size), "{field}");
    }
    assert_ne!(sent[0].as_ref().unwrap()["appVersion"], sent[1].as_ref().unwrap()["appVersion"], "a version Microsoft has seen is not sent again");
    assert!(journal.output("abc123", PUBLISHED_KEY).unwrap().unwrap().starts_with("Shared|agent-sp-1|T_1|1."));
    nothing_left_behind(&api);
    let Inspection::Done { evidence } = AgentPublish.inspect(&ctx).await.unwrap() else { panic!("published") };
    assert!(evidence.contains("for you"), "{evidence}");
    let reminders = journal.open_entries("abc123").unwrap();
    assert!(matches!(&reminders[0].change, Change::Manual { undo_hint, .. } if undo_hint.contains("takes 'E7 Lab helpdesk abc123' out of Teams")));
    // Not chosen: the approval step has nothing to do.
    let approval = StepCtx { step_id: "agent-approval", ..ctx };
    assert!(matches!(AgentApproval.inspect(&approval).await.unwrap(), Inspection::Done { .. }));

    lab.options.agent_org_share = true;
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "agent-publish" };
    let Inspection::Needed { changes } = AgentPublish.inspect(&ctx).await.unwrap() else { panic!("shared with the organization now") };
    assert!(changes[0].contains("everyone in your organization"), "{changes:?}");
    api.expect(Method::Get, "/agents/e7lab-abc123-helpdesk?api-version=v1", 200, json!({"instance_identity": {"principal_id": "agent-sp-1"}}))
        .expect(Method::Post, "/microsoft365/publish", 200, json!({"titleId": "T_1"}));
    nothing_left_behind(&api);
    assert!(AgentPublish.apply(&ctx).await.unwrap().contains("approval"));
    assert_eq!(api.calls_matching(Method::Post, "/microsoft365/publish")[2].as_ref().unwrap()["publishScope"], "Tenant");
    let approval = StepCtx { step_id: "agent-approval", ..ctx };
    let Inspection::Needed { changes } = AgentApproval.inspect(&approval).await.unwrap() else { panic!("waits for your approval") };
    assert!(changes[0].contains("Agents > Requests") && changes[0].contains("the newest"), "{changes:?}");
    super::secops::attest(&approval).unwrap();
    assert!(matches!(AgentApproval.inspect(&approval).await.unwrap(), Inspection::Done { .. }));
    // Approved: the publish step no longer says "once you approve it".
    nothing_left_behind(&api);
    let Inspection::Done { evidence } = AgentPublish.inspect(&ctx).await.unwrap() else { panic!("published") };
    assert!(evidence.contains("and approved: everyone finds it") && !evidence.contains("Once you approve"), "{evidence}");
    // A new agent (new identity) is published again, as a new app version
    // that waits for its own approval.
    ctx.set_output("agentIdentityId", "agent-sp-2").unwrap();
    assert!(matches!(AgentPublish.inspect(&ctx).await.unwrap(), Inspection::Needed { changes } if changes[0].contains("made again")));
    api.expect(Method::Get, "/agents/e7lab-abc123-helpdesk?api-version=v1", 200, json!({"instance_identity": {"principal_id": "agent-sp-2"}}))
        .expect(Method::Post, "/microsoft365/publish", 200, json!({"titleId": "T_1"}));
    nothing_left_behind(&api);
    AgentPublish.apply(&ctx).await.unwrap();
    assert!(matches!(AgentApproval.inspect(&approval).await.unwrap(), Inspection::Needed { .. }), "the approval you gave was for the version before");
}

#[tokio::test]
async fn a_refused_publish_names_the_role_and_how_to_publish_by_hand() {
    use super::foundry::AgentPublish;
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "agent-publish" };
    api.expect(Method::Get, "/agents/e7lab-abc123-helpdesk?api-version=v1", 200, json!({"instance_identity": {"principal_id": "agent-sp-1"}}))
        .expect(Method::Post, "/microsoft365/publish", 403, json!({"error": {"code": "PermissionDenied"}}));
    let error = AgentPublish.apply(&ctx).await.unwrap_err();
    assert!(error.contains("Foundry User") && error.contains("Publish > Microsoft 365 Copilot and Teams"), "{error}");
    assert!(journal.open_entries("abc123").unwrap().is_empty(), "nothing published, nothing to remind about");
    api.expect(Method::Get, "/agents/e7lab-abc123-helpdesk?api-version=v1", 404, json!({}));
    assert!(AgentPublish.apply(&ctx).await.unwrap_err().contains("not there yet"));
}

#[tokio::test]
async fn creating_the_foundry_agent_waits_for_a_new_project_to_reach_the_agent_service() {
    use super::foundry::FoundryAgent;
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let agent = json!({"name": "e7lab-abc123-helpdesk", "instance_identity": {"principal_id": "sp1"}});
    api.expect(Method::Get, "agents/e7lab-abc123-helpdesk", 404, json!({"error": {"code": "NotFound"}}))
        // Seen live: the project was made seconds before and the agent service did not know it yet.
        .expect(Method::Post, "agents?", 404, json!({"error": {"code": "NotFound", "message": "Project not found"}}))
        .expect(Method::Post, "agents?", 404, json!({"error": {"code": "NotFound", "message": "Project not found"}}))
        .expect(Method::Post, "agents?", 201, json!({"name": "e7lab-abc123-helpdesk"}))
        .expect(Method::Get, "agents/e7lab-abc123-helpdesk", 200, agent)
        .expect(Method::Get, "servicePrincipals/sp1", 200, json!({"id": "sp1", "displayName": "helpdesk identity"}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "foundry-agent" };
    let message = FoundryAgent.apply(&ctx).await.unwrap();
    assert_eq!(api.calls_matching(Method::Post, "agents?").len(), 3, "the create is sent again until the project is known");
    assert!(message.contains("helpdesk identity"), "{message}");
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1, "the agent is recorded once");
}

#[tokio::test]
async fn a_create_that_answered_not_found_but_made_the_agent_is_continued_not_failed() {
    use super::foundry::FoundryAgent;
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let agent = json!({"name": "e7lab-abc123-helpdesk", "instance_identity": {"principal_id": "sp1"}});
    api.expect(Method::Get, "agents/e7lab-abc123-helpdesk", 404, json!({"error": {"code": "NotFound"}}))
        // Seen live on 1.0.30: the first create answered 404 yet made the agent,
        // and the next try answered 409.
        .expect(Method::Post, "agents?", 404, json!({"error": {"code": "NotFound", "message": "Project not found"}}))
        .expect(Method::Post, "agents?", 409, json!({"error": {"code": "conflict", "message": "Agent 'e7lab-abc123-helpdesk' already exists."}}))
        .expect(Method::Get, "agents/e7lab-abc123-helpdesk", 200, agent.clone())
        .expect(Method::Get, "agents/e7lab-abc123-helpdesk", 200, agent)
        .expect(Method::Get, "servicePrincipals/sp1", 200, json!({"id": "sp1", "displayName": "helpdesk identity"}));
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "foundry-agent" };
    let message = FoundryAgent.apply(&ctx).await.unwrap();
    assert!(message.contains("helpdesk identity"), "{message}");
    assert_eq!(api.calls_matching(Method::Post, "agents?").len(), 2, "no third create");
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1, "the agent is recorded, so Dehydrate removes it");
}

/// Foundry's answer for the lab's project, made at 18:57:05Z on 18 Dec 2026.
fn project_made_at_1857() -> serde_json::Value {
    json!({"properties": {"provisioningState": "Succeeded"}, "systemData": {"createdAt": "2026-12-18T18:57:05.1234567Z"}})
}

#[tokio::test]
async fn an_agent_left_from_an_earlier_project_is_deleted_and_made_again() {
    // Seen live: Dehydrate deleted the account and project, Foundry kept the
    // agent (last version 08:33:22Z), and Hydrate made the project again.
    use super::foundry::{FoundryAgent, LEFT_BEHIND_KEY};
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let url = "https://aif-e7lab-abc123.services.ai.azure.com/api/projects/lab-abc123/agents/e7lab-abc123-helpdesk?api-version=v1";
    // The run before took it over as this lab's: the new agent keeps that one entry.
    journal.record("abc123", "foundry-agent", &Change::Created { label: "Foundry agent e7lab-abc123-helpdesk".into(), delete_url: url.into(), purge_url: None }).unwrap();
    let old = json!({"name": "e7lab-abc123-helpdesk", "versions": {"latest": {"version": "2", "created_at": 1_797_582_802}}, "instance_identity": {"principal_id": "old-sp"}});
    let new = json!({"name": "e7lab-abc123-helpdesk", "versions": {"latest": {"version": "1", "created_at": 1_797_640_000}}, "instance_identity": {"principal_id": "sp2"}});
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "foundry-agent" };
    api.expect(Method::Get, "projects/lab-abc123?", 200, project_made_at_1857())
        .expect(Method::Get, "agents/e7lab-abc123-helpdesk", 200, old.clone());
    let Inspection::Needed { changes } = FoundryAgent.inspect(&ctx).await.unwrap() else { panic!("the agent is from the earlier project") };
    assert!(changes[0].starts_with("Make agent e7lab-abc123-helpdesk again"), "{changes:?}");

    api.expect(Method::Get, "agents/e7lab-abc123-helpdesk", 200, old)
        .expect(Method::Get, "projects/lab-abc123?", 200, project_made_at_1857())
        .expect(Method::Delete, "agents/e7lab-abc123-helpdesk", 204, json!(null))
        .expect(Method::Get, "agents/e7lab-abc123-helpdesk", 404, json!({"error": {"code": "NotFound"}}))
        .expect(Method::Post, "agents?", 200, new.clone())
        .expect(Method::Get, "agents/e7lab-abc123-helpdesk", 200, new)
        .expect(Method::Get, "servicePrincipals/sp2", 200, json!({"id": "sp2", "displayName": "new helpdesk identity"}));
    let message = FoundryAgent.apply(&ctx).await.unwrap();
    assert!(message.contains("new helpdesk identity"), "{message}");
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1, "one entry for the one agent");
    assert_eq!(journal.output("abc123", "agentIdentityId").unwrap().as_deref(), Some("sp2"), "so the agent is published again");
    assert_eq!(api.remaining(), 0);

    // Marked by the weather tool's step after Foundry refused a change: made again too.
    journal.set_output("abc123", LEFT_BEHIND_KEY, "e7lab-abc123-helpdesk").unwrap();
    let marked = json!({"name": "e7lab-abc123-helpdesk", "instance_identity": {"principal_id": "sp2"}});
    api.expect(Method::Get, "agents/e7lab-abc123-helpdesk", 200, marked)
        .expect(Method::Delete, "agents/e7lab-abc123-helpdesk", 204, json!(null))
        .expect(Method::Get, "agents/e7lab-abc123-helpdesk", 404, json!({"error": {"code": "NotFound"}}))
        .expect(Method::Post, "agents?", 200, json!({}))
        .expect(Method::Get, "agents/e7lab-abc123-helpdesk", 200, json!({"instance_identity": {"principal_id": "sp3"}}))
        .expect(Method::Get, "servicePrincipals/sp3", 200, json!({"id": "sp3", "displayName": "third identity"}));
    FoundryAgent.apply(&ctx).await.unwrap();
    assert_eq!(journal.output("abc123", LEFT_BEHIND_KEY).unwrap(), None, "the mark goes once the agent is new");
    assert_eq!(api.remaining(), 0);
}

#[tokio::test]
async fn an_agent_foundry_cannot_delete_is_left_and_the_lab_moves_to_a_new_name() {
    // Seen live on 19 Dec: the agent left from an earlier project answered
    // every delete with 404 "Subdomain does not map to a resource", while
    // Foundry went on listing it.
    use super::foundry::{AgentPublish, FoundryAgent, AGENT_NAME_KEY, LEFT_BEHIND_KEY};
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let old_url = "https://aif-e7lab-abc123.services.ai.azure.com/api/projects/lab-abc123/agents/e7lab-abc123-helpdesk?api-version=v1";
    journal.record("abc123", "foundry-agent", &Change::Created { label: "Foundry agent e7lab-abc123-helpdesk".into(), delete_url: old_url.into(), purge_url: None }).unwrap();
    journal.set_output("abc123", LEFT_BEHIND_KEY, "e7lab-abc123-helpdesk").unwrap();
    let old = json!({"name": "e7lab-abc123-helpdesk", "versions": {"latest": {"version": "2", "created_at": 1_797_582_802}}, "instance_identity": {"principal_id": "old-sp"}});
    let new = json!({"name": "e7lab-abc123-helpdesk-2612181857", "versions": {"latest": {"version": "1", "created_at": 1_797_640_000}}, "instance_identity": {"principal_id": "sp2"}});
    let unmapped = json!({"error": {"code": "ResourceNotFound", "message": "Subdomain does not map to a resource."}});
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "foundry-agent" };
    api.expect(Method::Get, "agents/e7lab-abc123-helpdesk?", 200, old);
    for _ in 0..6 {
        api.expect(Method::Delete, "agents/e7lab-abc123-helpdesk?", 404, unmapped.clone());
    }
    api.expect(Method::Get, "projects/lab-abc123?", 200, project_made_at_1857())
        .expect(Method::Get, "agents/e7lab-abc123-helpdesk-2612181857?", 404, json!({"error": {"code": "not_found"}}))
        .expect(Method::Post, "agents?", 200, new.clone())
        .expect(Method::Get, "agents/e7lab-abc123-helpdesk-2612181857?", 200, new.clone())
        .expect(Method::Get, "servicePrincipals/sp2", 200, json!({"id": "sp2", "displayName": "new helpdesk identity"}));
    let message = FoundryAgent.apply(&ctx).await.unwrap();
    assert!(message.contains("Agent e7lab-abc123-helpdesk-2612181857 has Entra agent identity 'new helpdesk identity'"), "{message}");
    assert_eq!(api.calls_matching(Method::Post, "agents?")[0].as_ref().unwrap()["name"], "e7lab-abc123-helpdesk-2612181857");
    assert_eq!(journal.output("abc123", AGENT_NAME_KEY).unwrap().as_deref(), Some("e7lab-abc123-helpdesk-2612181857"));
    assert_eq!(journal.output("abc123", LEFT_BEHIND_KEY).unwrap(), None);
    let open = journal.open_entries("abc123").unwrap();
    assert_eq!(open.len(), 1, "the agent Foundry cannot delete leaves the record, so Dehydrate does not try it forever");
    assert!(matches!(&open[0].change, Change::Created { delete_url, .. } if delete_url.contains("/agents/e7lab-abc123-helpdesk-2612181857?")));
    assert_eq!(api.remaining(), 0);

    // The next run finds the agent under its new name, and publishing uses it.
    api.expect(Method::Get, "projects/lab-abc123?", 200, project_made_at_1857())
        .expect(Method::Get, "agents/e7lab-abc123-helpdesk-2612181857?", 200, new.clone())
        .expect(Method::Get, "servicePrincipals/sp2", 200, json!({"id": "sp2", "displayName": "new helpdesk identity"}));
    assert!(matches!(FoundryAgent.inspect(&ctx).await.unwrap(), Inspection::Done { evidence } if evidence.starts_with("Agent e7lab-abc123-helpdesk-2612181857 exists")));
    let publish = StepCtx { step_id: "agent-publish", ..ctx };
    api.expect(Method::Get, "agents/e7lab-abc123-helpdesk-2612181857?", 200, new)
        .expect(Method::Post, "/agents/e7lab-abc123-helpdesk-2612181857/microsoft365/publish?api-version=v1", 200, json!({"titleId": "T_2"}))
        // Seen live: the agents before this one keep their Teams app (one
        // still waiting for approval) and, here, an agent blueprint.
        .expect(Method::Get, "/v1.0/appCatalogs/teamsApps?", 200, json!({"value": [
            {"id": "app-old", "externalId": "002ce765-0000", "displayName": "E7 Lab helpdesk abc123", "appDefinitions": [
                {"id": "def-1", "version": "1.20261218.83337", "publishingState": "published", "bot": {"id": "sp1"}},
                {"id": "def-2", "version": "1.20261218.234755", "publishingState": "submitted", "bot": null}
            ]},
            // The new agent's app, listed before its new version is: its id tells it apart.
            {"id": "app-new", "externalId": "F6F74C83-0000", "displayName": "E7 Lab helpdesk abc123", "appDefinitions": [
                {"id": "def-3", "version": "1.20261219.1", "publishingState": "submitted", "bot": null}
            ]},
            {"id": "app-other", "displayName": "E7 Lab helpdesk zzz999", "appDefinitions": [{"id": "def-4", "version": "1.0.0", "publishingState": "published", "bot": {"id": "x"}}]}
        ]}))
        .expect(Method::Get, "/v1.0/servicePrincipals/sp2/microsoft.graph.agentIdentity?$select=id,agentIdentityBlueprintId", 200, json!({"id": "sp2", "agentIdentityBlueprintId": "bp-new"}))
        .expect(Method::Get, "/v1.0/applications/microsoft.graph.agentIdentityBlueprint?", 200, json!({"value": [
            {"id": "bp-old-object", "appId": "bp-old", "displayName": "aif-e7lab-abc123-lab-abc123-e7lab-abc123-helpdesk-002ce-AgentIdentityBlueprint"},
            {"id": "bp-new", "appId": "bp-new", "displayName": "aif-e7lab-abc123-lab-abc123-e7lab-abc123-helpdesk-2612181857-f6f74-AgentIdentityBlueprint"},
            {"id": "bp-project", "appId": "bp-project", "displayName": "aif-e7lab-abc123-lab-abc123-AgentIdentityBlueprint"},
            {"id": "bp-else", "appId": "bp-else", "displayName": "aif-e7lab-abc1234-lab-abc1234-e7lab-abc1234-helpdesk-11111-AgentIdentityBlueprint"}
        ]}))
        // Only the lab's older ones go: not the new agent's, not the project's, not another lab's.
        .expect(Method::Delete, "/v1.0/applications/bp-old-object/microsoft.graph.agentIdentityBlueprint", 204, json!(null))
        .expect(Method::Delete, "/v1.0/appCatalogs/teamsApps/app-old", 204, json!(null));
    let message = AgentPublish.apply(&publish).await.unwrap();
    assert!(message.contains("Its Entra agent blueprint is aif-e7lab-abc123-lab-abc123-e7lab-abc123-helpdesk-2612181857-f6f74-AgentIdentityBlueprint."), "{message}");
    assert!(
        message.contains("Deleted what agents this lab had before left behind: Entra agent blueprint aif-e7lab-abc123-lab-abc123-e7lab-abc123-helpdesk-002ce-AgentIdentityBlueprint; Teams app 'E7 Lab helpdesk abc123' (app versions 1.20261218.83337, 1.20261218.234755)."),
        "{message}"
    );
    assert!(!message.contains("abc1234") && !message.contains("zzz999") && !message.contains("Could not"), "{message}");
    assert_eq!(journal.output("abc123", super::published::TIDY_KEY).unwrap().as_deref(), Some(format!("deleted|app-old,bp-old-object|{}", chrono::Utc::now().format("%Y-%m-%d")).as_str()));
    assert_eq!(api.remaining(), 0);

    // Microsoft still listing them a moment later: not deleted again, and said so.
    api.expect(Method::Get, "/v1.0/appCatalogs/teamsApps?", 200, json!({"value": [
            {"id": "app-old", "externalId": "002ce765-0000", "displayName": "E7 Lab helpdesk abc123", "appDefinitions": [{"id": "def-1", "version": "1.20261218.83337", "publishingState": "published", "bot": {"id": "sp1"}}]}
        ]}))
        .expect(Method::Get, "/v1.0/servicePrincipals/sp2/microsoft.graph.agentIdentity?", 200, json!({"id": "sp2", "agentIdentityBlueprintId": "bp-new"}))
        .expect(Method::Get, "/v1.0/applications/microsoft.graph.agentIdentityBlueprint?", 200, json!({"value": [
            {"id": "bp-old-object", "appId": "bp-old", "displayName": "aif-e7lab-abc123-lab-abc123-e7lab-abc123-helpdesk-002ce-AgentIdentityBlueprint"},
            {"id": "bp-new", "appId": "bp-new", "displayName": "aif-e7lab-abc123-lab-abc123-e7lab-abc123-helpdesk-2612181857-f6f74-AgentIdentityBlueprint"}
        ]}));
    let Inspection::Done { evidence } = AgentPublish.inspect(&publish).await.unwrap() else { panic!("already tried") };
    assert!(evidence.contains("Hydrate deleted these already"), "{evidence}");
    assert_eq!(api.remaining(), 0);
}

#[tokio::test]
async fn an_agent_made_for_this_project_is_kept() {
    use super::foundry::FoundryAgent;
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "foundry-agent" };
    let agent = json!({"name": "e7lab-abc123-helpdesk", "versions": {"latest": {"created_at": 1_797_640_000}}, "instance_identity": {"principal_id": "sp1"}});
    api.expect(Method::Get, "agents/e7lab-abc123-helpdesk", 200, agent.clone())
        .expect(Method::Get, "projects/lab-abc123?", 200, project_made_at_1857())
        .expect(Method::Get, "agents/e7lab-abc123-helpdesk", 200, agent)
        .expect(Method::Get, "servicePrincipals/sp1", 200, json!({"id": "sp1", "displayName": "helpdesk identity"}));
    FoundryAgent.apply(&ctx).await.unwrap();
    assert!(api.calls_matching(Method::Delete, "agents/").is_empty() && api.calls_matching(Method::Post, "agents?").is_empty());
}

#[tokio::test]
async fn a_foundry_project_that_never_reaches_the_agent_service_says_to_continue_later() {
    use super::foundry::FoundryAgent;
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    api.expect(Method::Get, "agents/e7lab-abc123-helpdesk", 404, json!({"error": {"code": "NotFound"}}));
    for _ in 0..40 {
        api.expect(Method::Post, "agents?", 404, json!({"error": {"code": "NotFound", "message": "Project not found"}}));
    }
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "foundry-agent" };
    let error = FoundryAgent.apply(&ctx).await.unwrap_err();
    assert!(error.contains("not ready for agents yet") && error.contains("Continue hydrating"), "{error}");
    assert_eq!(api.calls_matching(Method::Post, "agents?").len(), 31, "about five minutes of tries, then a clear message");
    assert!(journal.open_entries("abc123").unwrap().is_empty(), "nothing recorded when nothing was made");
}

#[tokio::test]
async fn a_published_lab_deletes_what_earlier_agents_left_without_publishing_again() {
    use super::foundry::{AgentPublish, PUBLISHED_KEY};
    use super::published::TIDY_KEY;
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let mut lab = lab();
    lab.options.agent_org_share = true;
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "agent-publish" };
    ctx.set_output("agentIdentityId", "sp2").unwrap();
    ctx.set_output(PUBLISHED_KEY, "Tenant|sp2|T_2|1.20261219.60803").unwrap();
    ctx.set_output(super::foundry::ICON_KEY, super::foundry::ICON_MARK).unwrap();
    // `old_blueprint`: Entra still lists the blueprint of the agent before.
    let listed = |api: &FakeApi, old_blueprint: bool| {
        let mut blueprints = vec![json!({"id": "bp-new", "appId": "bp-new", "displayName": "aif-e7lab-abc123-lab-abc123-e7lab-abc123-helpdesk-f6f74-AgentIdentityBlueprint"})];
        if old_blueprint {
            blueprints.push(json!({"id": "bp-old", "appId": "bp-old-app", "displayName": "aif-e7lab-abc123-lab-abc123-e7lab-abc123-helpdesk-002ce-AgentIdentityBlueprint"}));
        }
        api.expect(Method::Get, "/v1.0/appCatalogs/teamsApps?", 200, json!({"value": [
                {"id": "app-old", "externalId": "002ce765", "displayName": "E7 Lab helpdesk abc123", "appDefinitions": [{"id": "def-1", "version": "1.20261218.83337", "publishingState": "published", "bot": {"id": "sp1"}}]}
            ]}))
            .expect(Method::Get, "/v1.0/servicePrincipals/sp2/microsoft.graph.agentIdentity?", 200, json!({"id": "sp2", "agentIdentityBlueprintId": "bp-new"}))
            .expect(Method::Get, "/v1.0/applications/microsoft.graph.agentIdentityBlueprint?", 200, json!({"value": blueprints}));
    };
    listed(&api, true);
    let Inspection::Needed { changes } = AgentPublish.inspect(&ctx).await.unwrap() else { panic!("an older copy to delete") };
    assert_eq!(changes, [
        "Delete Teams app 'E7 Lab helpdesk abc123' (app version 1.20261218.83337): a copy for an agent this lab had before, which never answers",
        "Delete Entra agent blueprint aif-e7lab-abc123-lab-abc123-e7lab-abc123-helpdesk-002ce-AgentIdentityBlueprint of an agent this lab had before, with its agent identity",
    ]);
    // The blueprint goes; the Teams copy needs a permission the lab app was set up without.
    listed(&api, true);
    api.expect(Method::Delete, "/v1.0/applications/bp-old/microsoft.graph.agentIdentityBlueprint", 204, json!(null))
        .expect(Method::Delete, "/v1.0/appCatalogs/teamsApps/app-old", 403, json!({"error": {"code": "Forbidden", "message": "Insufficient privileges."}}));
    let message = AgentPublish.apply(&ctx).await.unwrap();
    assert!(api.calls_matching(Method::Post, "/microsoft365/publish").is_empty(), "published already: not again");
    assert!(message.starts_with("'E7 Lab helpdesk abc123' is published (app version 1.20261219.60803). Its Entra agent blueprint is"), "{message}");
    assert!(message.contains("Deleted what agents this lab had before left behind: Entra agent blueprint aif-e7lab-abc123-lab-abc123-e7lab-abc123-helpdesk-002ce-AgentIdentityBlueprint."), "{message}");
    assert!(message.contains("Could not delete Teams app 'E7 Lab helpdesk abc123' (app version 1.20261218.83337): Microsoft refused to delete it: that needs the lab app's AppCatalog.ReadWrite.All permission and a Global Administrator or Teams Administrator role."), "{message}");
    assert!(message.contains("Set up this tenant again") && message.contains("'E7 Lab helpdesk abc123', the one whose app version is 1.20261218.83337 (check it: the lab's apps share that name) > Actions > Delete"), "{message}");
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    assert_eq!(journal.output("abc123", TIDY_KEY).unwrap(), Some(format!("refused|app-old,bp-old|{today}")));
    // Done, with what is left: the step does not fail over what went through and is no longer listed.
    listed(&api, false);
    let Inspection::Done { evidence } = AgentPublish.inspect(&ctx).await.unwrap() else { panic!("tried already") };
    assert!(evidence.contains("Teams also lists an older copy") && evidence.contains("Hydrate could not delete the Teams copies") && evidence.contains("Set up this tenant again"), "{evidence}");
    assert!(evidence.contains("the one whose app version is 1.20261218.83337 (not 1.20261219.60803: that is the agent in use, with the same name) > Actions > Delete"), "{evidence}");
    assert!(!evidence.contains("agent blueprints"), "the blueprint went: {evidence}");
    // Not tried again either while Entra still lists the deleted blueprint for a while.
    listed(&api, true);
    assert!(matches!(AgentPublish.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
    // Set up this tenant again forgets the attempt: the next Hydrate tries again.
    journal.delete_output("abc123", TIDY_KEY).unwrap();
    listed(&api, false);
    assert!(matches!(AgentPublish.inspect(&ctx).await.unwrap(), Inspection::Needed { .. }));
    // Something new to delete is tried, though the rest was tried before.
    ctx.set_output(TIDY_KEY, "refused|app-old").unwrap();
    listed(&api, true);
    assert!(matches!(AgentPublish.inspect(&ctx).await.unwrap(), Inspection::Needed { .. }));
    assert_eq!(api.remaining(), 0);
}

#[tokio::test]
async fn teams_copies_refused_for_a_missing_permission_are_tried_again_once_the_token_has_it() {
    use super::foundry::{AgentPublish, PUBLISHED_KEY};
    use super::published::TIDY_KEY;
    /// A Graph token that has the Teams permission, or lacks it.
    struct Scoped<'a>(&'a FakeApi, bool);
    #[async_trait::async_trait]
    impl crate::api::Api for Scoped<'_> {
        async fn send(&self, method: Method, url: &str, body: Option<serde_json::Value>) -> Result<crate::api::ApiResponse, crate::api::ApiError> {
            self.0.send(method, url, body).await
        }
        async fn has_scope(&self, scope: &'static str) -> Option<bool> {
            assert_eq!(scope, "AppCatalog.ReadWrite.All");
            Some(self.1)
        }
    }
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let mut lab = lab();
    lab.options.agent_org_share = true;
    let listed = |api: &FakeApi| {
        api.expect(Method::Get, "/v1.0/appCatalogs/teamsApps?", 200, json!({"value": [
                {"id": "app-old", "externalId": "002ce765", "displayName": "E7 Lab helpdesk abc123", "appDefinitions": [{"id": "def-1", "version": "1.20261218.83337", "publishingState": "published", "bot": {"id": "sp1"}}]}
            ]}))
            .expect(Method::Get, "/v1.0/servicePrincipals/sp2/microsoft.graph.agentIdentity?", 200, json!({"id": "sp2", "agentIdentityBlueprintId": "bp-new"}))
            .expect(Method::Get, "/v1.0/applications/microsoft.graph.agentIdentityBlueprint?", 200, json!({"value": [
                {"id": "bp-new", "appId": "bp-new", "displayName": "aif-e7lab-abc123-lab-abc123-e7lab-abc123-helpdesk-f6f74-AgentIdentityBlueprint"}
            ]}));
    };
    let missing = json!({"error": {"code": "Forbidden", "message": "Missing scope permissions on the request. API requires one of 'AppCatalog.ReadWrite.All, Directory.ReadWrite.All'."}});
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    // Refused while the token lacked the permission, and it still lacks it: not tried again that day.
    let lacks = Scoped(&api, false);
    let ctx = StepCtx { lab: &lab, api: &lacks, journal: &journal, step_id: "agent-publish" };
    ctx.set_output("agentIdentityId", "sp2").unwrap();
    ctx.set_output(PUBLISHED_KEY, "Tenant|sp2|T_2|1.20261219.60803").unwrap();
    ctx.set_output(super::foundry::ICON_KEY, super::foundry::ICON_MARK).unwrap();
    ctx.set_output(TIDY_KEY, &format!("refused|app-old|{today}")).unwrap();
    listed(&api);
    let Inspection::Done { evidence } = AgentPublish.inspect(&ctx).await.unwrap() else { panic!("tried already") };
    assert!(evidence.contains("Set up this tenant again"), "{evidence}");
    // Granted since (Set up this tenant again in another window, say): tried again.
    let has = Scoped(&api, true);
    let ctx = StepCtx { lab: &lab, api: &has, journal: &journal, step_id: "agent-publish" };
    listed(&api);
    assert!(matches!(AgentPublish.inspect(&ctx).await.unwrap(), Inspection::Needed { .. }));
    // Refused again though the token has it: the account's role, said as such, and not tried again.
    listed(&api);
    api.expect(Method::Delete, "/v1.0/appCatalogs/teamsApps/app-old", 403, missing.clone());
    let message = AgentPublish.apply(&ctx).await.unwrap();
    assert!(message.contains("Microsoft refused to delete it, though the lab app has the AppCatalog.ReadWrite.All permission: that needs a Global Administrator or Teams Administrator role on your account."), "{message}");
    assert!(!message.contains("Set up this tenant again"), "{message}");
    assert_eq!(journal.output("abc123", TIDY_KEY).unwrap(), Some(format!("denied-again|app-old|{today}")));
    listed(&api);
    let Inspection::Done { evidence } = AgentPublish.inspect(&ctx).await.unwrap() else { panic!("tried already") };
    assert!(evidence.contains("though the lab app has the AppCatalog.ReadWrite.All permission") && !evidence.contains("Set up this tenant again"), "{evidence}");
    // Refused for the permission once more though the token reads as having it: not listed again.
    ctx.set_output(TIDY_KEY, &format!("refused-again|app-old|{today}")).unwrap();
    listed(&api);
    assert!(matches!(AgentPublish.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
    // Refused for the permission, which the token has by the next run: deleted then.
    ctx.set_output(TIDY_KEY, &format!("refused|app-old|{today}")).unwrap();
    listed(&api);
    api.expect(Method::Delete, "/v1.0/appCatalogs/teamsApps/app-old", 204, json!(null));
    let message = AgentPublish.apply(&ctx).await.unwrap();
    assert!(message.contains("Deleted what agents this lab had before left behind: Teams app 'E7 Lab helpdesk abc123' (app version 1.20261218.83337)."), "{message}");
    assert_eq!(journal.output("abc123", TIDY_KEY).unwrap(), Some(format!("deleted|app-old|{today}")));
    assert_eq!(api.remaining(), 0);
}

#[tokio::test]
async fn a_teams_copy_microsoft_cannot_delete_is_named_as_such_and_not_listed_again() {
    use super::foundry::{AgentPublish, PUBLISHED_KEY};
    use super::published::TIDY_KEY;
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let mut lab = lab();
    lab.options.agent_org_share = true;
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "agent-publish" };
    ctx.set_output("agentIdentityId", "sp2").unwrap();
    ctx.set_output(PUBLISHED_KEY, "Tenant|sp2|T_2|1.20261219.60803").unwrap();
    ctx.set_output(super::foundry::ICON_KEY, super::foundry::ICON_MARK).unwrap();
    let listed = |api: &FakeApi| {
        api.expect(Method::Get, "/v1.0/appCatalogs/teamsApps?", 200, json!({"value": [
                {"id": "app-old", "externalId": "741d04fa", "displayName": "E7 Lab helpdesk abc123", "appDefinitions": [{"id": "def-1", "version": "1.20261218.55141", "publishingState": "published", "bot": {"id": "sp1"}}]}
            ]}))
            .expect(Method::Get, "/v1.0/servicePrincipals/sp2/microsoft.graph.agentIdentity?", 200, json!({"id": "sp2", "agentIdentityBlueprintId": "bp-new"}))
            .expect(Method::Get, "/v1.0/applications/microsoft.graph.agentIdentityBlueprint?", 200, json!({"value": [
                {"id": "bp-new", "appId": "bp-new", "displayName": "aif-e7lab-abc123-lab-abc123-e7lab-abc123-helpdesk-f6f74-AgentIdentityBlueprint"}
            ]}));
    };
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    // Microsoft's own trouble on an earlier day (or before the day was kept): once more.
    ctx.set_output(TIDY_KEY, "failed|app-old|2026-01-01").unwrap();
    listed(&api);
    assert!(matches!(AgentPublish.inspect(&ctx).await.unwrap(), Inspection::Needed { .. }));
    ctx.set_output(TIDY_KEY, "failed|app-old").unwrap();
    listed(&api);
    assert!(matches!(AgentPublish.inspect(&ctx).await.unwrap(), Inspection::Needed { .. }));
    // Refused for your account's role, even days ago: said, not listed again.
    ctx.set_output(TIDY_KEY, "denied|app-old|2026-01-01").unwrap();
    listed(&api);
    assert!(matches!(AgentPublish.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
    ctx.set_output(TIDY_KEY, "failed|app-old|2026-01-01").unwrap();
    // Microsoft lists the app but its delete service finds no tenant on it, as a whole or by version.
    let orphan = json!({"error": {"code": "Forbidden", "message": "Current user's tenant id does not match the app definition's tenant id. ExternalId: '', appDefinitionItem.TenantId: ''"}});
    listed(&api);
    api.expect(Method::Delete, "/v1.0/appCatalogs/teamsApps/app-old", 403, orphan.clone())
        .expect(Method::Delete, "/v1.0/appCatalogs/teamsApps/app-old/appDefinitions/def-1", 403, orphan);
    let message = AgentPublish.apply(&ctx).await.unwrap();
    assert!(message.contains("Could not delete Teams app 'E7 Lab helpdesk abc123' (app version 1.20261218.55141): Microsoft's Teams service could not delete it: it reports that the app's tenant does not match yours"), "{message}");
    assert!(message.contains("Leave it: it never answers and costs nothing.") && !message.contains("Administrator role") && !message.contains("Set up this tenant again") && !message.contains("Actions > Delete"), "{message}");
    assert_eq!(journal.output("abc123", TIDY_KEY).unwrap(), Some(format!("orphaned-again|app-old|{today}")));
    // Tried again once: not on later days.
    listed(&api);
    let Inspection::Done { evidence } = AgentPublish.inspect(&ctx).await.unwrap() else { panic!("tried twice") };
    assert!(evidence.contains("could not delete the older copies Hydrate tried last") && evidence.contains("Leave them: they never answer and cost nothing.") && !evidence.contains("support"), "{evidence}");
    // No way by hand that the admin center cannot take: its app of that name is the agent in use.
    assert!(!evidence.contains("Actions > Delete"), "{evidence}");
    // A first try stands too, on the same day or any later one: no role changes it.
    ctx.set_output(TIDY_KEY, &format!("orphaned|app-old|{today}")).unwrap();
    listed(&api);
    assert!(matches!(AgentPublish.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
    ctx.set_output(TIDY_KEY, "orphaned|app-old|2026-01-01").unwrap();
    listed(&api);
    assert!(matches!(AgentPublish.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
    assert_eq!(api.remaining(), 0);
}

#[tokio::test]
async fn an_agent_published_before_the_e7_icons_is_published_again_once() {
    use super::foundry::{AgentPublish, ICON_KEY, ICON_MARK, PUBLISHED_KEY};
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let mut lab = lab();
    lab.options.agent_org_share = true;
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "agent-publish" };
    ctx.set_output("agentIdentityId", "sp2").unwrap();
    ctx.set_output(PUBLISHED_KEY, "Tenant|sp2|T_2|1.20261219.60803").unwrap();
    let Inspection::Needed { changes } = AgentPublish.inspect(&ctx).await.unwrap() else { panic!("published without the icons") };
    assert!(changes[0].contains("again as 'E7 Lab helpdesk abc123' with the lab's icon") && changes[0].contains("waits for your approval again"), "{changes:?}");
    api.expect(Method::Get, "/agents/e7lab-abc123-helpdesk?api-version=v1", 200, json!({"instance_identity": {"principal_id": "sp2"}}))
        .expect(Method::Post, "/microsoft365/publish", 200, json!({"titleId": "T_2"}));
    nothing_left_behind(&api);
    AgentPublish.apply(&ctx).await.unwrap();
    let sent = api.calls_matching(Method::Post, "/microsoft365/publish");
    assert_eq!(sent.len(), 1, "published again");
    assert!(sent[0].as_ref().unwrap()["colorIconBase64"].as_str().is_some_and(|s| !s.is_empty()));
    assert_eq!(journal.output("abc123", ICON_KEY).unwrap().as_deref(), Some(ICON_MARK));
    nothing_left_behind(&api);
    assert!(matches!(AgentPublish.inspect(&ctx).await.unwrap(), Inspection::Done { .. }), "once only");
    assert_eq!(api.remaining(), 0);
}

#[tokio::test]
async fn icons_microsoft_refuses_do_not_stop_the_publish() {
    use super::foundry::{AgentPublish, ICON_KEY};
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "agent-publish" };
    ctx.set_output("agentIdentityId", "agent-sp-1").unwrap();
    api.expect(Method::Get, "/agents/e7lab-abc123-helpdesk?api-version=v1", 200, json!({"instance_identity": {"principal_id": "agent-sp-1"}}))
        .expect(Method::Post, "/microsoft365/publish", 400, json!({"error": {"code": "BadRequest", "message": "colorIconBase64 must be a 192x192 PNG."}}))
        .expect(Method::Post, "/microsoft365/publish", 200, json!({"titleId": "T_1"}));
    nothing_left_behind(&api);
    let message = AgentPublish.apply(&ctx).await.unwrap();
    assert!(message.contains("Microsoft refused the lab's icon"), "{message}");
    let sent = api.calls_matching(Method::Post, "/microsoft365/publish");
    assert!(sent[0].as_ref().unwrap().get("colorIconBase64").is_some());
    assert!(sent[1].as_ref().unwrap().get("colorIconBase64").is_none() && sent[1].as_ref().unwrap().get("outlineIconBase64").is_none());
    assert!(journal.output("abc123", ICON_KEY).unwrap().is_some(), "not published again for the icon");
    assert_eq!(api.remaining(), 0);
}

/// A model deployment refused for quota fails the same way on every
/// Continue: the error says what changes it, and that only the agent steps
/// wait for it.
#[tokio::test]
async fn a_model_deployment_refused_for_quota_says_what_to_do() {
    use super::foundry::FoundryModel;
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "foundryAccount", "e7lab-abc123-foundry").unwrap();
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "foundry-model" };
    let refused = json!({"error": {"code": "InsufficientQuota", "message": "This operation require 10 new capacity in quota Tokens Per Minute (thousands) - gpt-5.4-mini - GlobalStandard, which is bigger than the current available capacity 0."}});
    api.expect(Method::Get, "/deployments/", 404, json!(null)).expect(Method::Put, "/deployments/", 400, refused);
    let error = FoundryModel.apply(&ctx).await.unwrap_err();
    assert!(error.contains("no quota left for this model") && error.contains("Quota page") && error.contains("Continue hydrating"), "{error}");
    assert!(error.contains("The agent steps wait for this model; the rest of the lab does not."), "{error}");
    assert_eq!(crate::engine::readable_message(&error), error, "shown as it is written");
    assert!(journal.open_entries("abc123").unwrap().is_empty(), "nothing was built");
    // A model the region does not give: the advice does not say where the
    // resource is (the region option may have changed since it was made).
    let not_here = json!({"error": {"code": "DeploymentModelNotSupported", "message": "The model is not supported in this region."}});
    api.expect(Method::Get, "/deployments/", 404, json!(null)).expect(Method::Put, "/deployments/", 400, not_here);
    let error = FoundryModel.apply(&ctx).await.unwrap_err();
    assert!(error.contains("in the region of the lab's Foundry resource. To use another region, Dehydrate this lab, choose the region in Lab options and hydrate again. The agent steps wait"), "{error}");
    assert_eq!(crate::engine::readable_message(&error), error, "shown as it is written");
    // Any other failure stays as Azure worded it.
    api.expect(Method::Get, "/deployments/", 404, json!(null)).expect(Method::Put, "/deployments/", 409, json!({"error": {"code": "RequestConflict", "message": "Another operation is being performed."}}));
    let other = FoundryModel.apply(&ctx).await.unwrap_err();
    assert!(!other.contains("Quota page") && !other.contains("another region"), "{other}");
}

/// A Foundry resource Azure is deleting: waited for, then said to be gone.
#[tokio::test]
async fn a_foundry_resource_deleted_while_the_app_waits_says_to_continue_later() {
    use super::foundry::FoundryAccount;
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let deleting = json!({"properties": {"provisioningState": "Deleting"}});
    let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: "foundry-account" };
    api.expect(Method::Get, "accounts/aif-e7lab-abc123", 200, deleting.clone());
    let Inspection::Needed { changes } = FoundryAccount.inspect(&ctx).await.unwrap() else { panic!("expected Needed") };
    assert!(changes[0].starts_with("Wait for Azure to finish deleting it, then: Create Foundry resource"), "{changes:?}");
    api.expect(Method::Get, "providers/Microsoft.CognitiveServices?", 200, json!({"registrationState": "Registered"}))
        .expect(Method::Get, "accounts/aif-e7lab-abc123", 200, deleting.clone())
        .expect(Method::Get, "accounts/aif-e7lab-abc123", 200, deleting);
    let error = FoundryAccount.apply(&ctx).await.unwrap_err();
    assert!(error.contains("was deleted by Azure while the app waited for it") && error.contains("Continue hydrating"), "{error}");
}

/// An agent published for you alone is taken back by Dehydrate; one of the
/// whole organization cannot be, and a refusal says where to remove it.
#[tokio::test]
async fn dehydrate_takes_back_what_was_published_for_you() {
    use super::foundry::{unpublish, PUBLISHED_KEY};
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = lab();
    journal.set_output("abc123", PUBLISHED_KEY, "Tenant|sp|T_1|1.2.3").unwrap();
    assert!(!unpublish(&api, &lab, &journal).await.unwrap());
    journal.set_output("abc123", PUBLISHED_KEY, "Shared|sp|T_1|1.2.3").unwrap();
    api.expect(Method::Post, "/agents/e7lab-abc123-helpdesk/microsoft365/unpublish?api-version=v1", 403, json!({"error": {"code": "Forbidden"}}));
    assert!(unpublish(&api, &lab, &journal).await.is_err());
    assert!(journal.output("abc123", PUBLISHED_KEY).unwrap().is_some(), "still published");

    let api = FakeApi::lenient();
    // As a lab from before 1.0.68 recorded it.
    journal.record("abc123", "agent-publish", &Change::Manual { label: "Agent 'E7 Lab helpdesk abc123' in Teams and Microsoft 365 Copilot (you)".into(), undo_hint: "Microsoft offers no way for an app to take a published agent back.".into(), portal_url: "https://m365.cloud.microsoft".into() }).unwrap();
    api.expect(Method::Post, "/microsoft365/unpublish?api-version=v1", 204, json!({}));
    let mut teardown = super::teardown::Teardown::start(&journal, "abc123").unwrap();
    teardown.undo(&lab, &api, &journal, &[], &mut |_| {}, super::teardown::Pass::Lab).await.unwrap();
    assert!(teardown.report.removed.iter().any(|r| r.contains("in Teams and Microsoft 365 Copilot (you)")), "{:?}", teardown.report);
    assert_eq!(journal.output("abc123", PUBLISHED_KEY).unwrap(), None);
}
