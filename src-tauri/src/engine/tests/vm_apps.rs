//! The desktop apps the lab VM gets for Defender's discovery: installed by
//! Intune or directly, and checked on the VM.

use super::*;

fn agents_lab() -> LabContext {
    let mut lab = lab();
    lab.options.include_vm = true;
    lab.options.vm_agents = true;
    lab
}

const ALL_THERE: &str = r#"{"claude":"1.0.3.0","node":"v24.17.0","openclaw":"OpenClaw 2026.12.12 (a1b2c3d)","task":true,"gateway":"ok"}"#;

const NOTHING: &str = r#"{"claude":"","node":"","openclaw":"","task":false,"gateway":""}"#;

fn expect_agents_script(api: &FakeApi) {
    use base64::Engine as _;
    api.expect(Method::Get, "deviceManagementScripts?$select=id,displayName", 200, json!({"value": []}))
        .expect(Method::Post, "deviceManagementScripts", 201, json!({"id": "sc9"}))
        .expect(Method::Post, "deviceManagementScripts/sc9/assign", 200, json!({}))
        .expect(Method::Get, "deviceManagementScripts/sc9", 200, json!({"scriptContent": base64::engine::general_purpose::STANDARD.encode(super::vm_agents::INSTALL_SCRIPT)}))
        .expect(Method::Get, "virtualMachines/e7lab-abc123/instanceView", 200, json!({"statuses": [{"code": "ProvisioningState/succeeded"}, {"code": "PowerState/running"}], "vmAgent": {"statuses": [{"displayStatus": "Ready"}]}}));
}

#[tokio::test]
async fn agents_installed_by_intune_are_checked_on_the_vm() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "groupId", "g1").unwrap();
    expect_agents_script(&api);
    expect_run(&api, "checking", NOTHING);
    api.expect(Method::Get, "sc9/deviceRunStates", 200, json!({"value": [{"runState": "success", "managedDevice": {"deviceName": "E7LAB-ABC123"}}]}));
    expect_run(&api, "checking", ALL_THERE);
    let lab = agents_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "vm-agents" };
    let message = super::vm_agents::VmAgents.apply(&ctx).await.unwrap();
    assert!(message.contains("installed by Intune") && message.contains("OpenClaw 2026.12.12") && !message.contains("OpenClaw OpenClaw"), "{message}");
    assert_eq!(api.remaining(), 0);
    let run = api.calls_matching(Method::Put, "runCommands/")[0].clone().unwrap();
    assert_eq!(run["location"], "eastus2");
    assert!(run["properties"]["source"]["script"].as_str().unwrap().contains("ConvertTo-Json"), "the check, not the install");
}

#[tokio::test]
async fn agents_are_installed_directly_when_intune_has_not_run() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "groupId", "g1").unwrap();
    expect_agents_script(&api);
    expect_run(&api, "checking", NOTHING);
    api.expect(Method::Get, "sc9/deviceRunStates", 200, json!({"value": []}));
    expect_run(&api, "installing", "Claude Desktop: installed for every user.");
    expect_run(&api, "checking", ALL_THERE);
    let lab = agents_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "vm-agents" };
    let message = super::vm_agents::VmAgents.apply(&ctx).await.unwrap();
    assert!(message.contains("with Azure Run Command"), "{message}");
    assert_eq!(api.remaining(), 0);
    assert_eq!(journal.open_entries("abc123").unwrap().len(), 1, "the Intune script is on the record for Dehydrate");

    // Checked on this VM: done. A VM rebuilt since then starts empty: to do again.
    let assigned = json!({"value": [{"id": "sc9", "displayName": "E7 Lab abc123 AI agents (Claude Desktop and OpenClaw)", "assignments": [{"target": {"groupId": "g1"}}]}]});
    let api = FakeApi::new();
    api.expect(Method::Get, "deviceManagementScripts?", 200, assigned.clone());
    assert!(matches!(super::vm_agents::VmAgents.inspect(&StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "vm-agents" }).await.unwrap(), Inspection::Done { .. }));
    journal.set_output("abc123", super::hunting::VM_BUILT_AT, &(chrono::Utc::now() + chrono::Duration::minutes(5)).to_rfc3339()).unwrap();
    let api = FakeApi::new();
    api.expect(Method::Get, "deviceManagementScripts?", 200, assigned);
    assert!(matches!(super::vm_agents::VmAgents.inspect(&StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "vm-agents" }).await.unwrap(), Inspection::Needed { .. }));
}

#[tokio::test]
async fn a_failed_install_says_what_is_missing_and_where_the_log_is() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "groupId", "g1").unwrap();
    expect_agents_script(&api);
    expect_run(&api, "checking", NOTHING);
    api.expect(Method::Get, "sc9/deviceRunStates", 200, json!({"value": [{"runState": "fail", "managedDevice": {"deviceName": "e7lab-abc123"}}]}));
    api.expect(Method::Put, "runCommands/e7lab-installing", 201, json!({}))
        .expect(Method::Get, "runCommands/e7lab-installing", 200, json!({"properties": {"instanceView": {"executionState": "Failed", "exitCode": 1, "output": "Claude Desktop: installed for every user.", "error": "npm could not install OpenClaw (exit code 1)"}}}))
        .expect(Method::Delete, "runCommands/e7lab-installing", 200, json!({}));
    let lab = agents_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "vm-agents" };
    let err = super::vm_agents::VmAgents.apply(&ctx).await.unwrap_err();
    assert!(err.contains("npm could not install OpenClaw") && err.contains("agents-install.log") && err.contains("Continue hydrating"), "{err}");

    // The option off, or no VM: nothing to do.
    let mut off = agents_lab();
    off.options.vm_agents = false;
    let api = FakeApi::new();
    assert!(matches!(super::vm_agents::VmAgents.inspect(&StepCtx { lab: &off, api: &api, journal: &journal, step_id: "vm-agents" }).await.unwrap(), Inspection::Done { .. }));
}
