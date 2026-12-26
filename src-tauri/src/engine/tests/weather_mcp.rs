//! The weather MCP server, its gateway and the tool that calls it.

use super::*;

fn mcp_lab() -> LabContext {
    let mut lab = lab();
    lab.options.mcp_gateway = true;
    lab
}

#[tokio::test]
async fn the_mcp_steps_do_nothing_when_the_option_is_off() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    for step in [&super::mcp::McpServer as &dyn Step, &super::mcp::McpGateway, &super::mcp::McpAgentTool, &super::mcp::McpAgent365] {
        let ctx = StepCtx { lab: &lab(), api: &api, journal: &journal, step_id: step.info().id };
        assert!(matches!(step.inspect(&ctx).await.unwrap(), Inspection::Done { .. }), "{}", step.info().id);
    }
    assert!(api.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn the_weather_server_is_recorded_then_created_and_its_address_kept() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = mcp_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "mcp-server" };
    let env_id = "/subscriptions/s/resourceGroups/rg-e7lab-abc123/providers/Microsoft.App/managedEnvironments/cae-e7lab-abc123";
    api.expect(Method::Get, "providers/Microsoft.App?api-version", 200, json!({"registrationState": "Registered"}))
        .expect(Method::Get, "managedEnvironments/cae-e7lab-abc123", 404, json!({"error": {"code": "ResourceNotFound"}}))
        .expect(Method::Put, "managedEnvironments/cae-e7lab-abc123", 201, json!({}))
        .expect(Method::Get, "managedEnvironments/cae-e7lab-abc123", 200, json!({"id": env_id, "properties": {"provisioningState": "Succeeded"}}))
        .expect(Method::Get, "containerApps/e7lab-abc123-weather", 404, json!({"error": {"code": "ResourceNotFound"}}))
        .expect(Method::Put, "containerApps/e7lab-abc123-weather", 201, json!({}))
        .expect(Method::Get, "containerApps/e7lab-abc123-weather", 200, json!({"properties": {"provisioningState": "Succeeded", "configuration": {"ingress": {"fqdn": "weather.example.io"}}}}))
        .expect(Method::Post, "containerApps/e7lab-abc123-weather/listSecrets", 200, json!({"value": [{"name": "mcp-key", "value": "k1"}]}));
    super::mcp::McpServer.apply(&ctx).await.unwrap();
    let put = api.calls_matching(Method::Put, "containerApps/e7lab-abc123-weather");
    let body = put[0].as_ref().unwrap();
    assert_eq!(body["properties"]["environmentId"], env_id);
    assert_eq!(body["properties"]["template"]["scale"]["minReplicas"], 1, "always on: a server woken from zero answers Copilot too late");
    assert_eq!(ctx.output("mcpServerUrl").unwrap().as_deref(), Some("https://weather.example.io/mcp"));
    let open = journal.open_entries("abc123").unwrap();
    assert_eq!(open.len(), 2, "environment and app, recorded before they were made");
}

#[tokio::test]
async fn a_weather_server_from_an_earlier_version_is_updated_and_keeps_its_key() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = mcp_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "mcp-server" };
    let env_id = "/subscriptions/s/resourceGroups/rg-e7lab-abc123/providers/Microsoft.App/managedEnvironments/cae-e7lab-abc123";
    // What 1.0.24 wrote: running, but without this version's server.
    let mut earlier = super::mcp::app_body("abc123", "eastus2", env_id, "k1");
    earlier["properties"]["template"]["containers"][0]["env"].as_array_mut().unwrap().truncate(2);
    earlier["properties"]["template"]["scale"]["minReplicas"] = json!(0);
    earlier["properties"]["provisioningState"] = json!("Succeeded");
    earlier["properties"]["configuration"]["ingress"]["fqdn"] = json!("weather.example.io");
    api.expect(Method::Get, "containerApps/e7lab-abc123-weather", 200, earlier.clone());
    let Inspection::Needed { changes } = super::mcp::McpServer.inspect(&ctx).await.unwrap() else { panic!("expected Needed") };
    assert!(changes.len() == 1 && changes[0].contains("Update weather MCP server") && changes[0].contains("same address and key") && changes[0].contains("US$6 a month"), "{changes:?}");

    let mut current = super::mcp::app_body("abc123", "eastus2", env_id, "k1");
    current["properties"]["provisioningState"] = json!("Succeeded");
    current["properties"]["configuration"]["ingress"]["fqdn"] = json!("weather.example.io");
    api.expect(Method::Get, "providers/Microsoft.App?api-version", 200, json!({"registrationState": "Registered"}))
        .expect(Method::Get, "managedEnvironments/cae-e7lab-abc123", 200, json!({"id": env_id, "properties": {"provisioningState": "Succeeded"}}))
        .expect(Method::Get, "containerApps/e7lab-abc123-weather", 200, earlier)
        .expect(Method::Post, "containerApps/e7lab-abc123-weather/listSecrets", 200, json!({"value": [{"name": "mcp-key", "value": "k1"}]}))
        .expect(Method::Put, "containerApps/e7lab-abc123-weather", 200, json!({}))
        .expect(Method::Get, "containerApps/e7lab-abc123-weather", 200, current.clone())
        .expect(Method::Post, "containerApps/e7lab-abc123-weather/listSecrets", 200, json!({"value": [{"name": "mcp-key", "value": "k1"}]}));
    super::mcp::McpServer.apply(&ctx).await.unwrap();
    let put = api.calls_matching(Method::Put, "containerApps/e7lab-abc123-weather");
    let body = put[0].as_ref().unwrap();
    assert_eq!(body["properties"]["configuration"]["secrets"][0]["value"], "k1", "the gateway's copy of the key stays valid");
    assert!(super::mcp::runs_current_server(body));
    assert_eq!(body["properties"]["template"]["scale"]["minReplicas"], 1);
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1, "the lab's server is on this computer's record from here on");

    api.expect(Method::Get, "containerApps/e7lab-abc123-weather", 200, current);
    assert!(matches!(super::mcp::McpServer.inspect(&ctx).await.unwrap(), Inspection::Done { .. }));
}

#[tokio::test]
async fn the_gateway_publishes_the_server_with_its_key_and_grants_the_lab_and_you() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = mcp_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "mcp-gateway" };
    ctx.set_output("groupId", "g1").unwrap();
    api.expect(Method::Get, "providers/Microsoft.ApiManagement?api-version", 200, json!({"registrationState": "Registered"}))
        .expect(Method::Get, "aigateways/aigw-e7lab-abc123?", 404, json!({"error": {"code": "ResourceNotFound"}}))
        // Another gateway in the subscription shares the free requests: the app says so.
        .expect(Method::Get, "providers/Microsoft.ApiManagement/aigateways?", 200, json!({"value": [{"name": "aigw-e7lab-abc123"}, {"name": "team-gateway"}]}))
        .expect(Method::Put, "aigateways/aigw-e7lab-abc123?", 201, json!({}))
        .expect(Method::Get, "aigateways/aigw-e7lab-abc123?", 200, json!({"properties": {"provisioningState": "Active", "gatewayUrl": "https://gw.example"}}))
        // The server's address comes from its Container App, so any computer can continue.
        .expect(Method::Get, "containerApps/e7lab-abc123-weather?", 200, json!({"properties": {"provisioningState": "Succeeded", "configuration": {"ingress": {"fqdn": "weather.example.io"}}}}))
        .expect(Method::Post, "containerApps/e7lab-abc123-weather/listSecrets", 200, json!({"value": [{"name": "mcp-key", "value": "k1"}]}))
        .expect(Method::Get, "toolServers/weather?", 404, json!({"error": {"code": "ResourceNotFound"}}))
        // The gateway refuses the newer rate-limit spelling once: the older one is sent.
        .expect(Method::Put, "toolServers/weather?", 400, json!({"error": {"code": "InvalidPolicy"}}))
        .expect(Method::Put, "toolServers/weather?", 200, json!({"properties": {"provisioningState": "Succeeded"}}))
        .expect(Method::Get, "toolServers/weather?", 200, json!({"properties": {"provisioningState": "Succeeded"}}))
        .expect(Method::Get, "/v1.0/me?", 200, json!({"id": "me1"}))
        .expect(Method::Get, "roleAssignments/", 404, json!({"error": {"code": "RoleAssignmentNotFound"}}))
        .expect(Method::Put, "roleAssignments/", 201, json!({}))
        .expect(Method::Get, "roleAssignments/", 404, json!({"error": {"code": "RoleAssignmentNotFound"}}))
        .expect(Method::Put, "roleAssignments/", 201, json!({}));
    let done = super::mcp::McpGateway.apply(&ctx).await.unwrap();
    assert!(done.contains("https://gw.example/default/toolservers/weather/mcp"), "{done}");
    let tool_puts = api.calls_matching(Method::Put, "toolServers/weather?");
    let sent = tool_puts[1].as_ref().unwrap();
    assert_eq!(sent["properties"]["endpoints"][0]["authentication"]["headers"][0]["value"], "k1");
    assert_eq!(sent["properties"]["policies"][0]["periodSeconds"], 300);
    assert_eq!(sent["properties"]["endpoints"][0]["mcp"]["endpoint"]["url"], "https://weather.example.io/mcp");
    let gateway_put = api.calls_matching(Method::Put, "aigateways/aigw-e7lab-abc123?");
    assert_eq!(gateway_put[0].as_ref().unwrap()["location"], "eastus2");
    let roles: Vec<(String, Option<serde_json::Value>)> = api.calls.lock().unwrap().iter().filter(|(m, u, _)| *m == Method::Put && u.contains("roleAssignments/")).map(|(_, u, b)| (u.clone(), b.clone())).collect();
    assert_eq!(roles.len(), 2);
    for (url, body) in roles {
        assert!(url.contains("/toolServers/weather/providers/Microsoft.Authorization/roleAssignments/"), "{url}");
        assert!(body.unwrap()["properties"]["roleDefinitionId"].as_str().unwrap().ends_with(super::mcp::TOOLS_USER));
    }
    assert_eq!(ctx.output("mcpEndpoint").unwrap().as_deref(), Some("https://gw.example/default/toolservers/weather/mcp"));
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 4, "gateway, tool server and two role assignments");
    assert!(ctx.output("mcpGatewayKeyPrint").unwrap().is_some_and(|p| !p.contains("k1")));
}

#[tokio::test]
async fn the_plan_says_when_other_gateways_share_the_free_requests() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = mcp_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "mcp-gateway" };
    api.expect(Method::Get, "aigateways/aigw-e7lab-abc123?", 404, json!({"error": {"code": "ResourceNotFound"}}))
        .expect(Method::Get, "providers/Microsoft.ApiManagement/aigateways?", 200, json!({"value": [{"name": "aigw-e7lab-abc123"}, {"name": "team-gateway"}]}));
    let Inspection::Needed { changes } = super::mcp::McpGateway.inspect(&ctx).await.unwrap() else { panic!("expected Needed") };
    assert!(changes.iter().any(|c| c.contains("team-gateway") && c.contains("10,000")), "{changes:?}");
    assert!(changes.iter().all(|c| !c.contains("aigw-e7lab-abc123)")), "the lab's own gateway is not counted as another");
}

#[tokio::test]
async fn a_failed_gateway_is_written_again_and_a_refused_tool_server_leaves_no_record() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = mcp_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "mcp-gateway" };
    ctx.set_output("groupId", "g1").unwrap();
    api.expect(Method::Get, "providers/Microsoft.ApiManagement?api-version", 200, json!({"registrationState": "Registered"}))
        .expect(Method::Get, "aigateways/aigw-e7lab-abc123?", 200, json!({"properties": {"provisioningState": "Failed"}}))
        .expect(Method::Put, "aigateways/aigw-e7lab-abc123?", 200, json!({}))
        .expect(Method::Get, "aigateways/aigw-e7lab-abc123?", 200, json!({"properties": {"provisioningState": "Active", "gatewayUrl": "https://gw.example"}}))
        .expect(Method::Get, "containerApps/e7lab-abc123-weather?", 200, json!({"properties": {"provisioningState": "Succeeded", "configuration": {"ingress": {"fqdn": "weather.example.io"}}}}))
        .expect(Method::Post, "containerApps/e7lab-abc123-weather/listSecrets", 200, json!({"value": [{"name": "mcp-key", "value": "k1"}]}))
        .expect(Method::Get, "toolServers/weather?", 404, json!({"error": {"code": "ResourceNotFound"}}))
        .expect(Method::Put, "toolServers/weather?", 400, json!({"error": {"code": "InvalidPolicy", "message": "first"}}))
        .expect(Method::Put, "toolServers/weather?", 400, json!({"error": {"code": "InvalidPolicy", "message": "second"}}));
    let error = super::mcp::McpGateway.apply(&ctx).await.unwrap_err();
    assert!(error.contains("first") && error.contains("second"), "both refusals are shown: {error}");
    assert_eq!(api.calls_matching(Method::Put, "aigateways/aigw-e7lab-abc123?").len(), 1, "the failed gateway was written again");
    assert!(journal.open_entries("abc123").unwrap().iter().all(|e| !e.change.label().contains("tool server")), "a refused tool server is not on the record");
}

#[tokio::test]
async fn a_tool_server_with_an_earlier_lower_limit_is_raised_and_keeps_its_key() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = mcp_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "mcp-gateway" };
    ctx.set_output("groupId", "g1").unwrap();
    // What 1.0.24 registered: 20 calls every 5 minutes, about three questions.
    let earlier = json!({"properties": {"provisioningState": "Succeeded",
        "endpoints": [{"mcp": {"endpoint": {"url": "https://weather.example.io/mcp"}, "transport": "streamableHttp"}}],
        "policies": [{"type": "requestRateLimit", "scope": "resource", "callsPerPeriod": 20, "periodSeconds": 300}]}});
    let gateway = json!({"properties": {"provisioningState": "Active", "gatewayUrl": "https://gw.example"}});
    let app = json!({"properties": {"provisioningState": "Succeeded", "configuration": {"ingress": {"fqdn": "weather.example.io"}}}});
    api.expect(Method::Get, "aigateways/aigw-e7lab-abc123?", 200, gateway.clone())
        .expect(Method::Get, "toolServers/weather?", 200, earlier.clone())
        .expect(Method::Get, "containerApps/e7lab-abc123-weather?", 200, app.clone())
        .expect(Method::Get, "/v1.0/me?", 200, json!({"id": "me1"}))
        .expect(Method::Get, "roleAssignments/", 200, json!({}))
        .expect(Method::Get, "roleAssignments/", 200, json!({}));
    let Inspection::Needed { changes } = super::mcp::McpGateway.inspect(&ctx).await.unwrap() else { panic!("expected Needed") };
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert!(changes[0].contains("Allow 60 calls every 5 minutes") && changes[0].contains("now 20"), "{changes:?}");

    api.expect(Method::Get, "providers/Microsoft.ApiManagement?api-version", 200, json!({"registrationState": "Registered"}))
        .expect(Method::Get, "aigateways/aigw-e7lab-abc123?", 200, gateway)
        .expect(Method::Get, "containerApps/e7lab-abc123-weather?", 200, app)
        .expect(Method::Post, "containerApps/e7lab-abc123-weather/listSecrets", 200, json!({"value": [{"name": "mcp-key", "value": "k1"}]}))
        .expect(Method::Get, "toolServers/weather?", 200, earlier)
        .expect(Method::Put, "toolServers/weather?", 200, json!({"properties": {"provisioningState": "Succeeded"}}))
        .expect(Method::Get, "toolServers/weather?", 200, json!({"properties": {"provisioningState": "Succeeded"}}))
        .expect(Method::Get, "/v1.0/me?", 200, json!({"id": "me1"}))
        .expect(Method::Get, "roleAssignments/", 200, json!({}))
        .expect(Method::Get, "roleAssignments/", 200, json!({}));
    super::mcp::McpGateway.apply(&ctx).await.unwrap();
    let put = api.calls_matching(Method::Put, "toolServers/weather?");
    let sent = put[0].as_ref().unwrap();
    assert_eq!(sent["properties"]["policies"][0]["count"], 60);
    assert_eq!(sent["properties"]["endpoints"][0]["authentication"]["headers"][0]["value"], "k1", "the same key");
    assert!(journal.open_entries("abc123").unwrap().is_empty(), "nothing new to remove");
}

#[tokio::test]
async fn the_gateway_notices_when_the_server_has_a_new_key_or_address() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = mcp_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "mcp-gateway" };
    ctx.set_output("groupId", "g1").unwrap();
    ctx.set_output("mcpGatewayKeyPrint", "oldprint").unwrap();
    api.expect(Method::Get, "aigateways/aigw-e7lab-abc123?", 200, json!({"properties": {"provisioningState": "Active", "gatewayUrl": "https://gw.example"}}))
        .expect(Method::Get, "toolServers/weather?", 200, json!({"properties": {"provisioningState": "Succeeded", "endpoints": [{"mcp": {"endpoint": {"url": "https://old.example.io/mcp"}}}]}}))
        .expect(Method::Get, "containerApps/e7lab-abc123-weather?", 200, json!({"properties": {"provisioningState": "Succeeded", "configuration": {"ingress": {"fqdn": "weather.example.io"}}}}))
        .expect(Method::Post, "containerApps/e7lab-abc123-weather/listSecrets", 200, json!({"value": [{"name": "mcp-key", "value": "k2"}]}))
        .expect(Method::Get, "/v1.0/me?", 200, json!({"id": "me1"}))
        .expect(Method::Get, "roleAssignments/", 200, json!({}))
        .expect(Method::Get, "roleAssignments/", 200, json!({}));
    let Inspection::Needed { changes } = super::mcp::McpGateway.inspect(&ctx).await.unwrap() else { panic!("expected Needed") };
    assert!(changes.iter().any(|c| c.contains("current address https://weather.example.io/mcp")), "{changes:?}");
    assert!(changes.iter().any(|c| c.contains("current key")), "{changes:?}");
    assert!(changes.iter().all(|c| !c.contains("k2")), "the key is never shown");
}

#[tokio::test]
async fn the_agent_tool_reads_the_gateway_and_the_agents_identity_from_azure() {
    // Continued on another computer: no saved endpoint or identity.
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = mcp_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "mcp-agent-tool" };
    api.expect(Method::Get, "aigateways/aigw-e7lab-abc123?", 200, json!({"properties": {"provisioningState": "Active", "gatewayUrl": "https://gw.example"}}))
        .expect(Method::Get, "toolServers/weather?", 200, json!({"properties": {"provisioningState": "Succeeded"}}))
        .expect(Method::Get, "connections/e7lab-abc123-weather-mcp", 404, json!({"error": {"code": "NotFound"}}))
        .expect(Method::Put, "connections/e7lab-abc123-weather-mcp", 200, json!({}))
        .expect(Method::Get, "/agents/", 200, json!({"instance_identity": {"principal_id": "agent-sp-1"}}))
        .expect(Method::Get, "roleAssignments/", 404, json!({"error": {"code": "RoleAssignmentNotFound"}}))
        .expect(Method::Put, "roleAssignments/", 201, json!({}))
        .expect(Method::Post, "/versions?api-version=v1", 200, json!({}))
        .expect(Method::Post, "/endpoint/protocols/openai/conversations", 200, json!({"id": "conv_1"}))
        .expect(Method::Post, "/endpoint/protocols/openai/responses", 200, weather_answer());
    let message = super::mcp::McpAgentTool.apply(&ctx).await.unwrap();
    assert!(message.contains("Weather check passed") && message.contains("7 °C"), "{message}");
    let role = api.calls_matching(Method::Put, "roleAssignments/");
    assert_eq!(role[0].as_ref().unwrap()["properties"]["principalId"], "agent-sp-1");
    assert_eq!(role[0].as_ref().unwrap()["properties"]["principalType"], "ServicePrincipal");
    let version = api.calls_matching(Method::Post, "/versions?api-version=v1");
    assert_eq!(version[0].as_ref().unwrap()["definition"]["tools"][0]["server_url"], "https://gw.example/default/toolservers/weather/mcp");
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 2, "the connection and the role");
}

#[tokio::test]
async fn an_agent_left_from_an_earlier_project_is_marked_to_be_made_again() {
    // Seen live: Foundry kept the agent through Dehydrate, tied to the old project.
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = mcp_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "mcp-agent-tool" };
    let refused = json!({"error": {"code": "conflict", "message": "The project workspace identity changed during version creation. Read the current agent and retry."}});
    api.expect(Method::Get, "aigateways/aigw-e7lab-abc123?", 200, json!({"properties": {"provisioningState": "Active", "gatewayUrl": "https://gw.example"}}))
        .expect(Method::Get, "toolServers/weather?", 200, json!({"properties": {"provisioningState": "Succeeded"}}))
        .expect(Method::Get, "connections/e7lab-abc123-weather-mcp", 200, json!({"properties": {"target": "https://gw.example/default/toolservers/weather/mcp"}}))
        .expect(Method::Get, "/agents/", 200, json!({"instance_identity": {"principal_id": "agent-sp-1"}}))
        .expect(Method::Get, "roleAssignments/", 200, json!({}))
        .expect(Method::Post, "/versions?api-version=v1", 409, refused);
    let error = super::mcp::McpAgentTool.apply(&ctx).await.unwrap_err();
    assert!(error.starts_with("Foundry refuses changes to agent e7lab-abc123-helpdesk") && error.contains("Choose Continue hydrating") && error.contains("identity changed"), "{error}");
    assert_eq!(journal.output("abc123", super::foundry::LEFT_BEHIND_KEY).unwrap().as_deref(), Some("e7lab-abc123-helpdesk"));
    assert_eq!(api.remaining(), 0);
}

fn weather_answer() -> serde_json::Value {
    json!({"status": "completed", "output": [
        {"type": "mcp_call", "server_label": "weather", "name": "weather_get_current_weather", "arguments": "{}", "output": "Redmond, Washington, United States at 2026-12-18T10:00 local time: overcast, 7 °C, humidity 88%, wind 9 km/h. Weather data by Open-Meteo.com (CC BY 4.0)."},
        {"type": "message", "content": [{"type": "output_text", "text": "It is 7 °C in Redmond (Open-Meteo)."}]}
    ]})
}

/// The agent tool step with everything already in place, up to the weather check.
fn agent_tool_in_place(api: &FakeApi) {
    api.expect(Method::Get, "aigateways/aigw-e7lab-abc123?", 200, json!({"properties": {"provisioningState": "Active", "gatewayUrl": "https://gw.example"}}))
        .expect(Method::Get, "toolServers/weather?", 200, json!({"properties": {"provisioningState": "Succeeded"}}))
        .expect(Method::Get, "connections/e7lab-abc123-weather-mcp", 200, json!({"properties": {"target": "https://gw.example/default/toolservers/weather/mcp"}}))
        .expect(Method::Get, "/agents/", 200, json!({"instance_identity": {"principal_id": "agent-sp-1"}, "versions": {"latest": {"definition": {"tools": [{"type": "mcp", "server_url": "https://gw.example/default/toolservers/weather/mcp"}]}}}}))
        .expect(Method::Get, "roleAssignments/", 200, json!({}));
}

#[tokio::test]
async fn an_agent_foundry_does_not_show_now_does_not_lose_its_tool_in_the_plan() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = mcp_lab();
    api.expect(Method::Get, "aigateways/aigw-e7lab-abc123?", 200, json!({"properties": {"provisioningState": "Active", "gatewayUrl": "https://gw.example"}}))
        .expect(Method::Get, "toolServers/weather?", 200, json!({"properties": {"provisioningState": "Succeeded"}}))
        .expect(Method::Get, "connections/e7lab-abc123-weather-mcp", 200, json!({"properties": {"target": "https://gw.example/default/toolservers/weather/mcp"}}))
        .expect(Method::Get, "/agents/", 403, json!({"error": {"code": "PermissionDenied"}}));
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "mcp-agent-tool" };
    let found = super::mcp::McpAgentTool.inspect(&ctx).await.unwrap();
    assert!(matches!(&found, Inspection::Unread { why, otherwise } if why.starts_with("The app could not read agent ") && otherwise.len() == 1), "{found:?}");
    assert!(found.clone().settled(true).unwrap_err().starts_with("The app could not read agent "));
    assert!(matches!(found.settled(false), Ok(Inspection::Needed { changes }) if changes[0].contains("Add the weather tool")));
}

#[tokio::test]
async fn the_weather_check_waits_for_the_gateway_role_then_says_what_is_still_refused() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = mcp_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "mcp-agent-tool" };
    agent_tool_in_place(&api);
    let Inspection::Needed { changes } = super::mcp::McpAgentTool.inspect(&ctx).await.unwrap() else { panic!("the check has not run yet") };
    assert!(changes.len() == 1 && changes[0].contains("weather once"), "{changes:?}");
    agent_tool_in_place(&api);
    let refused = json!({"output": [{"type": "mcp_list_tools", "server_label": "weather", "error": {"message": "403 Forbidden"}}, {"type": "message", "content": [{"type": "output_text", "text": "I can't."}]}]});
    for _ in 0..7 {
        api.expect(Method::Post, "/conversations", 200, json!({"id": "c"})).expect(Method::Post, "/responses", 200, refused.clone());
    }
    let error = super::mcp::McpAgentTool.apply(&ctx).await.unwrap_err();
    assert!(error.contains("403 Forbidden") && error.contains("30 minutes") && error.ends_with("on Agent chat."), "{error}");
    assert!(error.starts_with(super::SETTLING), "a role still settling: the run asks again at its end: {error}");
    assert!(!error.contains("Continue hydrating"), "the run says when it asks again: these words name no button the run has locked: {error}");
    assert_eq!(api.calls_matching(Method::Post, "/responses").len(), 7, "asked again for a few minutes");

    // It passes on a later run, and is not asked again after that.
    agent_tool_in_place(&api);
    api.expect(Method::Post, "/conversations", 200, json!({"id": "c"})).expect(Method::Post, "/responses", 200, weather_answer());
    super::mcp::McpAgentTool.apply(&ctx).await.unwrap();
    agent_tool_in_place(&api);
    let Inspection::Done { evidence } = super::mcp::McpAgentTool.inspect(&ctx).await.unwrap() else { panic!("checked") };
    assert!(evidence.contains("weather check passed"), "{evidence}");
}

#[tokio::test]
async fn a_weather_server_that_cannot_reach_open_meteo_fails_the_check_and_says_where_to_look() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = mcp_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "mcp-agent-tool" };
    agent_tool_in_place(&api);
    // What the agent got from 1.0.24's server: an answer from the tool, but not the weather.
    let unreached = json!({"output": [
        {"type": "mcp_call", "server_label": "weather", "name": "weather_get_current_weather", "arguments": "{\"city\":\"Seattle\"}",
         "output": "Open-Meteo could not be reached: <urlopen error [SSL: CERTIFICATE_VERIFY_FAILED] certificate verify failed: unable to get local issuer certificate (_ssl.c:1006)>"},
        {"type": "message", "content": [{"type": "output_text", "text": "I couldn't retrieve the current weather for Seattle right now."}]}
    ]});
    for _ in 0..7 {
        api.expect(Method::Post, "/conversations", 200, json!({"id": "c"})).expect(Method::Post, "/responses", 200, unreached.clone());
    }
    let error = super::mcp::McpAgentTool.apply(&ctx).await.unwrap_err();
    assert!(error.contains("CERTIFICATE_VERIFY_FAILED") && error.contains("could not reach Open-Meteo") && error.contains("Log stream"), "{error}");
    assert!(!error.starts_with(super::SETTLING), "not something Microsoft settles: {error}");
    assert!(!error.contains("30 minutes"), "not a role that is still settling: {error}");
    assert!(ctx.output("mcpWeatherCheck").unwrap().is_none(), "not passed");
}

#[tokio::test]
async fn a_weather_server_that_fails_every_call_fails_the_step_without_asking_again_at_the_end() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = mcp_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "mcp-agent-tool" };
    agent_tool_in_place(&api);
    let broken = json!({"output": [
        {"type": "mcp_call", "server_label": "weather", "name": "weather_get_current_weather", "arguments": "{\"city\":\"Seattle\"}", "error": {"message": "500 Internal Server Error"}},
        {"type": "message", "content": [{"type": "output_text", "text": "The weather service failed."}]}
    ]});
    for _ in 0..7 {
        api.expect(Method::Post, "/conversations", 200, json!({"id": "c"})).expect(Method::Post, "/responses", 200, broken.clone());
    }
    let error = super::mcp::McpAgentTool.apply(&ctx).await.unwrap_err();
    assert!(error.contains("500 Internal Server Error") && error.contains("Continue hydrating"), "{error}");
    assert!(!error.starts_with(super::SETTLING), "a failing server is not something Microsoft settles: the run does not wait for it at its end: {error}");
}

#[tokio::test]
async fn an_agent_that_cannot_be_asked_fails_the_check_and_is_asked_again_next_time() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = mcp_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "mcp-agent-tool" };
    agent_tool_in_place(&api);
    api.expect(Method::Post, "/conversations", 400, json!({"error": {"code": "BadRequest", "message": "unsupported"}}));
    let error = super::mcp::McpAgentTool.apply(&ctx).await.unwrap_err();
    assert!(error.contains("could not ask agent e7lab-abc123-helpdesk") && error.contains("unsupported") && error.contains("Continue hydrating"), "{error}");
    assert!(!error.starts_with(super::SETTLING), "{error}");
    assert_eq!(api.calls_matching(Method::Post, "/conversations").len(), 1, "not a role or deployment that settles: not asked again");
    // Only a passed check makes the step done, also for a check 1.0.30 kept as skipped.
    agent_tool_in_place(&api);
    assert!(matches!(super::mcp::McpAgentTool.inspect(&ctx).await.unwrap(), Inspection::Needed { .. }));
    let mark = "https://gw.example/default/toolservers/weather/mcp|agent-sp-1|".to_owned() + &super::mcp::server_version();
    ctx.set_output("mcpWeatherCheck", &format!("skipped|{mark}")).unwrap();
    agent_tool_in_place(&api);
    let Inspection::Needed { changes } = super::mcp::McpAgentTool.inspect(&ctx).await.unwrap() else { panic!("asked again") };
    assert!(changes.len() == 1 && changes[0].contains("weather once"), "{changes:?}");
}

#[tokio::test]
async fn a_model_deployment_foundry_does_not_serve_yet_is_waited_for() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let lab = mcp_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "mcp-agent-tool" };
    agent_tool_in_place(&api);
    // Seen live five minutes after the deployment was made: the agent is there, its model is not served yet.
    let not_served = json!({"error": {"code": "DeploymentNotFound", "message": "The API deployment for this resource does not exist. If you created the deployment within the last 5 minutes, please wait a moment and try again."}});
    for _ in 0..2 {
        api.expect(Method::Post, "/conversations", 200, json!({"id": "c"}))
            .expect(Method::Post, "/responses", 404, not_served.clone())
            .expect(Method::Get, "/agents/e7lab-abc123-helpdesk?", 200, json!({"name": "e7lab-abc123-helpdesk"}));
    }
    api.expect(Method::Post, "/conversations", 200, json!({"id": "c"})).expect(Method::Post, "/responses", 200, weather_answer());
    let message = super::mcp::McpAgentTool.apply(&ctx).await.unwrap();
    assert!(message.contains("Weather check passed"), "{message}");
    assert_eq!(api.calls_matching(Method::Post, "/responses").len(), 3, "asked again while the deployment settled");
    assert!(ctx.output("mcpWeatherCheck").unwrap().is_some_and(|c| c.starts_with("passed|")));

    // Still not served after the last try: the step fails and says where to look.
    let journal = Journal::in_memory().unwrap();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "mcp-agent-tool" };
    agent_tool_in_place(&api);
    for _ in 0..7 {
        api.expect(Method::Post, "/conversations", 200, json!({"id": "c"}))
            .expect(Method::Post, "/responses", 404, not_served.clone())
            .expect(Method::Get, "/agents/e7lab-abc123-helpdesk?", 200, json!({"name": "e7lab-abc123-helpdesk"}));
    }
    let error = super::mcp::McpAgentTool.apply(&ctx).await.unwrap_err();
    assert!(error.contains("model deployment") && error.contains("Models + endpoints") && !error.contains("Continue hydrating"), "{error}");
    assert!(error.starts_with(super::SETTLING), "{error}");
    assert!(ctx.output("mcpWeatherCheck").unwrap().is_none(), "not passed");
}

#[tokio::test]
async fn turning_the_option_off_says_what_an_earlier_run_left() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let on = mcp_lab();
    let ctx = StepCtx { lab: &on, api: &api, journal: &journal, step_id: "mcp-server" };
    ctx.record(Change::Created {
        label: "Weather MCP server e7lab-abc123-weather".into(),
        delete_url: format!("{}/providers/Microsoft.App/containerApps/e7lab-abc123-weather?api-version=2024-03-01", on.rg_url()),
        purge_url: None,
    })
    .unwrap();
    let off = lab();
    let ctx = StepCtx { lab: &off, api: &api, journal: &journal, step_id: "mcp-server" };
    let Inspection::Done { evidence } = super::mcp::McpServer.inspect(&ctx).await.unwrap() else { panic!("expected Done") };
    assert!(evidence.contains("still in the lab") && evidence.contains("Dehydrate"), "{evidence}");
    assert!(api.calls.lock().unwrap().is_empty());
}

#[test]
fn the_gateway_step_states_the_limit_the_gateway_is_built_with() {
    let why = super::mcp::McpGateway.info().why;
    let minutes = super::mcp::LIMIT_SECONDS / 60;
    assert!(why.contains(&format!("limited to {} every {minutes} minutes", super::mcp::CALL_LIMIT)), "{why}");
}

/// The running server's key could not be read: a new one would lock the
/// gateway out, so the update waits.
#[tokio::test]
async fn a_key_that_cannot_be_read_is_never_replaced_on_a_running_server() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let lab = mcp_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "mcp-server" };
    api.expect(Method::Get, "providers/Microsoft.App?api-version", 200, json!({"registrationState": "Registered"}))
        .expect(Method::Get, "managedEnvironments/cae-e7lab-abc123", 200, json!({"id": "/env", "properties": {"provisioningState": "Succeeded"}}))
        .expect(Method::Get, "containerApps/e7lab-abc123-weather", 200, json!({"properties": {"provisioningState": "Succeeded"}}))
        .expect(Method::Post, "containerApps/e7lab-abc123-weather/listSecrets", 503, json!({"error": {"code": "ServiceUnavailable", "message": "Try later."}}));
    let error = super::mcp::McpServer.apply(&ctx).await.unwrap_err();
    assert!(error.contains("503"), "{error}");
    assert!(api.calls_matching(Method::Put, "containerApps/").is_empty());
}

/// A lab continued on another computer has no record of the key the gateway
/// holds: it gives it the server's, once.
#[tokio::test]
async fn a_gateway_whose_key_is_not_on_record_is_given_the_servers() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let lab = mcp_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "mcp-gateway" };
    ctx.set_output("groupId", "g1").unwrap();
    for _ in 0..2 {
        api.expect(Method::Get, "providers/Microsoft.ApiManagement?api-version", 200, json!({"registrationState": "Registered"}))
            .expect(Method::Get, "aigateways/aigw-e7lab-abc123?", 200, json!({"properties": {"provisioningState": "Active", "gatewayUrl": "https://gw.example"}}))
            .expect(Method::Get, "containerApps/e7lab-abc123-weather?", 200, json!({"properties": {"provisioningState": "Succeeded", "configuration": {"ingress": {"fqdn": "weather.example.io"}}}}))
            .expect(Method::Post, "containerApps/e7lab-abc123-weather/listSecrets", 200, json!({"value": [{"name": "mcp-key", "value": "k1"}]}))
            .expect(Method::Get, "toolServers/weather?", 200, json!({"properties": {"provisioningState": "Succeeded", "endpoints": [{"mcp": {"endpoint": {"url": "https://weather.example.io/mcp"}}}]}}))
            .expect(Method::Get, "/v1.0/me?", 200, json!({"id": "me1"}))
            .expect(Method::Get, "roleAssignments/", 200, json!({}))
            .expect(Method::Get, "roleAssignments/", 200, json!({}));
    }
    api.expect(Method::Put, "toolServers/weather?", 200, json!({"properties": {"provisioningState": "Succeeded"}}));
    // The first run writes the tool server and reads it back with what is scripted for the second.
    super::mcp::McpGateway.apply(&ctx).await.unwrap();
    assert_eq!(api.calls_matching(Method::Put, "toolServers/weather?").len(), 1);
}

/// A running server that has no key at all gets a new one with its update,
/// and the gateway's step then sees that it holds another.
#[tokio::test]
async fn a_server_without_a_key_gets_one_and_the_gateway_is_told() {
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    let lab = mcp_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "mcp-server" };
    ctx.set_output("mcpGatewayKeyPrint", "oldprint").unwrap();
    api.expect(Method::Get, "providers/Microsoft.App?api-version", 200, json!({"registrationState": "Registered"}))
        .expect(Method::Get, "managedEnvironments/cae-e7lab-abc123", 200, json!({"id": "/env", "properties": {"provisioningState": "Succeeded"}}))
        .expect(Method::Get, "containerApps/e7lab-abc123-weather", 200, json!({"properties": {"provisioningState": "Succeeded"}}))
        .expect(Method::Post, "containerApps/e7lab-abc123-weather/listSecrets", 200, json!({"value": []}))
        .expect(Method::Put, "containerApps/e7lab-abc123-weather", 400, json!({"error": {"code": "BadRequest", "message": "Stop here."}}));
    super::mcp::McpServer.apply(&ctx).await.unwrap_err();
    let put = api.calls_matching(Method::Put, "containerApps/e7lab-abc123-weather")[0].clone().unwrap();
    assert!(put["properties"]["configuration"]["secrets"][0]["value"].as_str().is_some_and(|key| key.len() > 20));
    assert_eq!(ctx.output("mcpGatewayKeyPrint").unwrap().as_deref(), Some(""));
}
