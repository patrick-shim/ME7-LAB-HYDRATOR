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
        .expect(Method::Get, "deviceManagementScripts/sc9", 200, json!({"scriptContent": base64::engine::general_purpose::STANDARD.encode(super::naming::named("abc123", super::vm_agents::INSTALL_SCRIPT))}))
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
    // The run above made and recorded the script, so Intune is asked whether it is still there (here: gone).
    let api = FakeApi::new();
    api.expect(Method::Get, "deviceManagementScripts", 200, json!({"value": []}));
    assert!(matches!(super::vm_agents::VmAgents.inspect(&StepCtx { lab: &off, api: &api, journal: &journal, step_id: "vm-agents" }).await.unwrap(), Inspection::Done { evidence } if evidence.ends_with("on the VM is off.")));
}

fn expect_cut_short(api: &FakeApi, verb: &str) {
    let command = format!("runCommands/e7lab-{verb}");
    api.expect(Method::Put, &command, 201, json!({}))
        .expect(Method::Get, &command, 200, json!({"properties": {"instanceView": {"executionState": "Failed", "exitCode": 1, "output": "", "error": ""}}}))
        .expect(Method::Delete, &command, 200, json!({}));
}

/// Seen 2026-12-25: someone restarted the lab VM from its Start menu during
/// the install, and Azure reported exit code 1 with no output.
#[tokio::test]
async fn an_install_cut_short_by_a_restart_of_the_vm_runs_once_more() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "groupId", "g1").unwrap();
    expect_agents_script(&api);
    expect_run(&api, "checking", NOTHING);
    api.expect(Method::Get, "sc9/deviceRunStates", 200, json!({"value": []}));
    expect_cut_short(&api, "installing");
    vm_running(&api);
    expect_run(&api, "installing", "Claude Desktop: already installed for every user.");
    expect_run(&api, "checking", ALL_THERE);
    let lab = agents_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "vm-agents" };
    let message = super::vm_agents::VmAgents.apply(&ctx).await.unwrap();
    assert!(message.contains("with Azure Run Command"), "{message}");
    assert_eq!(api.remaining(), 0);
}

#[tokio::test]
async fn a_second_cut_ends_the_step_and_says_the_vm_restarted() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "groupId", "g1").unwrap();
    expect_agents_script(&api);
    expect_run(&api, "checking", NOTHING);
    api.expect(Method::Get, "sc9/deviceRunStates", 200, json!({"value": []}));
    expect_cut_short(&api, "installing");
    vm_running(&api);
    expect_cut_short(&api, "installing");
    let lab = agents_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "vm-agents" };
    let err = super::vm_agents::VmAgents.apply(&ctx).await.unwrap_err();
    assert!(err.contains("restarts in the middle") && err.contains("Continue hydrating") && !err.contains("no output"), "{err}");
    assert_eq!(api.remaining(), 0);
}

const OLD_PLATFORM: &str = "4.18.25080.5";

fn expect_protection(api: &FakeApi, version: &str) {
    api.expect(Method::Get, "managedDevices/dev1/windowsProtectionState", 200, json!({"antiMalwareVersion": version, "realTimeProtectionEnabled": true}));
}

#[tokio::test]
async fn an_old_defender_platform_is_updated_on_the_vm_by_the_app() {
    use super::ai_agents::{LocalAgents, PLATFORM_KEY};
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "managedDeviceId", "dev1").unwrap();
    expect_protection(&api, OLD_PLATFORM);
    api.expect(Method::Get, "virtualMachines/e7lab-abc123/instanceView", 200, json!({"statuses": [{"code": "PowerState/running"}], "vmAgent": {"statuses": [{"displayStatus": "Ready"}]}}));
    expect_run(&api, "updating", "INSTALLED 2\nPLATFORM 4.18.26100.3");
    // Intune still reports the old platform for a few hours: the version read on the VM counts.
    expect_protection(&api, OLD_PLATFORM);
    let lab = agents_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "local-agents" };
    let message = LocalAgents.apply(&ctx).await.unwrap();
    assert!(message.starts_with("Sign in to the lab VM once"), "the platform is no longer the gap: {message}");
    assert_eq!(api.remaining(), 0);
    let script = api.calls_matching(Method::Put, "runCommands/")[0].clone().unwrap()["properties"]["source"]["script"].as_str().unwrap().to_owned();
    assert!(script.contains("KB4052623") && script.contains("EulaAccepted") && !script.contains("AcceptEula"), "installs only updates with no terms to accept");
    assert!(journal.output("abc123", PLATFORM_KEY).unwrap().unwrap().starts_with("e7lab-abc123|4.18.26100.3|"));
}

const PLATFORM_LAST: &str = "LAST 2 Update for Microsoft Defender Antivirus antimalware platform - KB4052623 (Version 4.18.26110.10) - Current Channel (Broad)";

fn vm_running(api: &FakeApi) {
    api.expect(Method::Get, "virtualMachines/e7lab-abc123/instanceView", 200, json!({"statuses": [{"code": "PowerState/running"}], "vmAgent": {"statuses": [{"displayStatus": "Ready"}]}}));
}

/// Defender keeps 30 days: a desktop left off for longer drops out of its
/// list, and that is no change on the desktop.
#[tokio::test]
async fn a_desktop_that_is_switched_off_has_not_lost_its_agents() {
    use super::ai_agents::LocalAgents;
    let journal = Journal::in_memory().unwrap();
    let lab = agents_lab();
    for (power, off) in [("PowerState/deallocated", true), ("PowerState/running", false)] {
        let api = FakeApi::new();
        api.expect(Method::Post, "security/runHuntingQuery", 200, json!({ "results": [] }));
        api.expect(Method::Get, "virtualMachines/e7lab-abc123/instanceView", 200, json!({"statuses": [{"code": power}]}));
        let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "local-agents" };
        let found = LocalAgents.inspect(&ctx).await.unwrap();
        assert!(matches!(found.clone().settled(false), Ok(Inspection::Needed { changes }) if changes[0].starts_with("Sign in to the lab VM once")), "{found:?}");
        assert_eq!(found.settled(true).is_err(), off, "{power}");
        assert_eq!(api.remaining(), 0);
    }
}

#[tokio::test]
async fn a_platform_update_waiting_for_a_restart_is_finished_by_restarting_the_vm_nobody_uses() {
    use super::ai_agents::{LocalAgents, PLATFORM_KEY};
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "managedDeviceId", "dev1").unwrap();
    expect_protection(&api, OLD_PLATFORM);
    vm_running(&api);
    // Installed, but held back until a restart (Endpoint DLP watches processes).
    expect_run(&api, "updating", &format!("NONE OFFERED\n{PLATFORM_LAST}\nRESTART PENDING\nDESKTOPS 0\nPLATFORM 4.18.25080.5"));
    api.expect(Method::Post, "virtualMachines/e7lab-abc123/restart", 202, json!(null));
    vm_running(&api);
    expect_run(&api, "updating", &format!("NONE OFFERED\n{PLATFORM_LAST}\nDESKTOPS 0\nPLATFORM 4.18.26110.10"));
    expect_protection(&api, OLD_PLATFORM);
    let lab = agents_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "local-agents" };
    let message = LocalAgents.apply(&ctx).await.unwrap();
    assert!(message.starts_with("Sign in to the lab VM once"), "the platform is no longer the gap: {message}");
    assert!(journal.output("abc123", PLATFORM_KEY).unwrap().unwrap().starts_with("e7lab-abc123|4.18.26110.10|"));
    assert_eq!(api.remaining(), 0);
}

#[tokio::test]
async fn a_vm_someone_is_signed_in_to_is_not_restarted_for_the_platform() {
    use super::ai_agents::{LocalAgents, PLATFORM_KEY};
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "managedDeviceId", "dev1").unwrap();
    expect_protection(&api, OLD_PLATFORM);
    vm_running(&api);
    expect_run(&api, "updating", &format!("INSTALLED 2\n{PLATFORM_LAST}\nDESKTOPS 1\nPLATFORM 4.18.25080.5"));
    expect_protection(&api, OLD_PLATFORM);
    let lab = agents_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "local-agents" };
    let message = LocalAgents.apply(&ctx).await.unwrap();
    assert!(message.contains("Someone is signed in to e7lab-abc123, so the app did not restart it"), "{message}");
    assert!(api.calls_matching(Method::Post, "/restart").is_empty());
    assert_eq!(journal.output("abc123", PLATFORM_KEY).unwrap(), None, "read again after your restart");
    assert_eq!(api.remaining(), 0);
}

#[tokio::test]
async fn a_platform_package_waiting_for_your_restart_is_not_downloaded_again_only_read() {
    use super::ai_agents::{LocalAgents, PLATFORM_KEY};
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "managedDeviceId", "dev1").unwrap();
    expect_protection(&api, OLD_PLATFORM);
    vm_running(&api);
    expect_run(&api, "updating", &format!("NONE OFFERED\nPACKAGE 0\nDESKTOPS 1\nPLATFORM {OLD_PLATFORM}"));
    expect_protection(&api, OLD_PLATFORM);
    let lab = agents_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "local-agents" };
    let message = LocalAgents.apply(&ctx).await.unwrap();
    assert!(message.contains("Someone is signed in to e7lab-abc123, so the app did not restart it"), "{message}");
    assert!(journal.output("abc123", PLATFORM_KEY).unwrap().unwrap().ends_with("|package|restart"), "the package is not run again on every pass");

    // Continue hydrating before the restart: the VM is only read.
    expect_protection(&api, OLD_PLATFORM);
    vm_running(&api);
    expect_run(&api, "reading", &format!("BOOT 2026-01-01T00:00:00.0000000Z\nDESKTOPS 1\nPLATFORM {OLD_PLATFORM}"));
    expect_protection(&api, OLD_PLATFORM);
    let again = LocalAgents.apply(&ctx).await.unwrap();
    assert!(again.contains("takes effect after a restart") && again.contains("Power > Restart"), "{again}");
    let script = api.calls_matching(Method::Put, "runCommands/").last().cloned().unwrap().unwrap()["properties"]["source"]["script"].as_str().unwrap().to_owned();
    assert!(script.contains("LastBootUpTime") && !script.contains("Microsoft.Update.Session") && !script.contains("Invoke-WebRequest"), "only reads: {script}");

    // After your restart the new platform is read and kept.
    expect_protection(&api, OLD_PLATFORM);
    vm_running(&api);
    let booted = (chrono::Utc::now() + chrono::Duration::minutes(1)).to_rfc3339();
    expect_run(&api, "reading", &format!("BOOT {booted}\nDESKTOPS 1\nPLATFORM 4.18.26110.10"));
    expect_protection(&api, OLD_PLATFORM);
    let after = LocalAgents.apply(&ctx).await.unwrap();
    assert!(after.starts_with("Sign in to the lab VM once"), "the platform is no longer the gap: {after}");
    assert!(journal.output("abc123", PLATFORM_KEY).unwrap().unwrap().starts_with("e7lab-abc123|4.18.26110.10|"));
    assert_eq!(api.calls_matching(Method::Put, "runCommands/e7lab-updating").len(), 1, "the package ran once");
    assert_eq!(api.remaining(), 0);
}

#[tokio::test]
async fn a_platform_update_with_terms_to_accept_is_left_to_you() {
    use super::ai_agents::LocalAgents;
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "managedDeviceId", "dev1").unwrap();
    expect_protection(&api, OLD_PLATFORM);
    vm_running(&api);
    expect_run(&api, "updating", "TERMS Update for Microsoft Defender Antivirus antimalware platform - KB4052623 (Version 4.18.26110.10)\nDESKTOPS 0\nPLATFORM 4.18.25080.5");
    expect_protection(&api, OLD_PLATFORM);
    let lab = agents_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "local-agents" };
    let message = LocalAgents.apply(&ctx).await.unwrap();
    assert!(message.starts_with("Windows Update on e7lab-abc123 offers the Defender platform update with license terms to accept"), "{message}");
    assert!(api.calls_matching(Method::Post, "/restart").is_empty());
}

#[tokio::test]
async fn a_platform_windows_update_does_not_offer_is_asked_of_you_and_not_retried_the_same_day() {
    use super::ai_agents::LocalAgents;
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "managedDeviceId", "dev1").unwrap();
    expect_protection(&api, OLD_PLATFORM);
    api.expect(Method::Get, "virtualMachines/e7lab-abc123/instanceView", 200, json!({"statuses": [{"code": "PowerState/running"}], "vmAgent": {"statuses": [{"displayStatus": "Ready"}]}}));
    expect_run(&api, "updating", "NONE OFFERED\nPACKAGE 3\nDESKTOPS 0\nPLATFORM 4.18.25080.5");
    expect_protection(&api, OLD_PLATFORM);
    let lab = agents_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "local-agents" };
    let message = LocalAgents.apply(&ctx).await.unwrap();
    assert!(message.starts_with("Windows Update on e7lab-abc123 does not offer a newer Defender platform yet.") && message.contains("KB4052623"), "{message}");
    assert!(message.contains("Microsoft's Defender platform package ended with code 3 on e7lab-abc123.") && message.contains(super::ai_agents::PLATFORM_PACKAGE_URL), "{message}");
    // Continue hydrating again the same day: no second Windows Update run.
    expect_protection(&api, OLD_PLATFORM);
    expect_protection(&api, OLD_PLATFORM);
    let again = LocalAgents.apply(&ctx).await.unwrap();
    assert!(again.contains("already asked Windows Update"), "{again}");
    assert_eq!(api.calls_matching(Method::Put, "runCommands/").len(), 1);
    assert_eq!(api.remaining(), 0);
}

#[tokio::test]
async fn a_platform_windows_update_does_not_offer_comes_from_microsofts_signed_package() {
    use super::ai_agents::{LocalAgents, EVIDENCE_PLATFORM, PLATFORM_KEY, PLATFORM_PACKAGE_URL};
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "managedDeviceId", "dev1").unwrap();
    // Tried by 1.0.30 (Windows Update only) an hour ago: tried again at once, with the package.
    journal.set_output("abc123", PLATFORM_KEY, &format!("e7lab-abc123|{OLD_PLATFORM}|{}", (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339())).unwrap();
    expect_protection(&api, OLD_PLATFORM);
    vm_running(&api);
    expect_run(&api, "updating", "NONE OFFERED\nPACKAGE 0\nDESKTOPS 0\nPLATFORM 4.18.26110.10");
    expect_protection(&api, OLD_PLATFORM);
    let lab = agents_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "local-agents" };
    let message = LocalAgents.apply(&ctx).await.unwrap();
    assert!(message.starts_with("Sign in to the lab VM once"), "the platform is no longer the gap: {message}");
    let script = api.calls_matching(Method::Put, "runCommands/")[0].clone().unwrap()["properties"]["source"]["script"].as_str().unwrap().to_owned();
    assert!(script.contains(PLATFORM_PACKAGE_URL) && script.contains(&format!("[version]'{EVIDENCE_PLATFORM}'")) && !script.contains("__"), "{script}");
    assert!(script.contains("Get-AuthenticodeSignature") && script.contains("O=Microsoft Corporation"), "runs the package only when Microsoft signed it");
    assert!(journal.output("abc123", PLATFORM_KEY).unwrap().unwrap().ends_with("|package"));
    assert_eq!(api.remaining(), 0);
}

#[tokio::test]
async fn a_platform_package_without_microsofts_signature_is_not_run_and_said() {
    use super::ai_agents::LocalAgents;
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "managedDeviceId", "dev1").unwrap();
    expect_protection(&api, OLD_PLATFORM);
    vm_running(&api);
    expect_run(&api, "updating", "NONE OFFERED\nPACKAGE UNSIGNED HashMismatch\nDESKTOPS 0\nPLATFORM 4.18.25080.5");
    expect_protection(&api, OLD_PLATFORM);
    let lab = agents_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "local-agents" };
    let message = LocalAgents.apply(&ctx).await.unwrap();
    assert!(message.contains("did not carry a valid Microsoft signature (HashMismatch), so the app did not run it."), "{message}");
    assert!(api.calls_matching(Method::Post, "/restart").is_empty(), "a package that did not run is no reason to restart");
}

/// Turning an option off removes nothing. When an earlier run left its
/// Intune script assigned, the step says so and where to delete it, instead
/// of a plain "not chosen" while Intune goes on installing.
#[tokio::test]
async fn an_option_turned_off_says_when_its_intune_script_is_still_assigned() {
    let api = FakeApi::new();
    let journal = Journal::in_memory().unwrap();
    let mut off = lab();
    off.options.include_vm = true;
    off.options.vm_agents = false;
    off.options.single_session = false;
    let evidence = |inspection: Inspection| match inspection {
        Inspection::Done { evidence } => evidence,
        other => panic!("{other:?}"),
    };
    let agents = StepCtx { lab: &off, api: &api, journal: &journal, step_id: "vm-agents" };
    let client = StepCtx { step_id: "gsa-client", ..agents };
    // Never built: only that it is not chosen.
    assert_eq!(evidence(super::vm_agents::VmAgents.inspect(&agents).await.unwrap()), "Not chosen: Lab options > Install Claude Desktop and OpenClaw on the VM is off.");
    assert_eq!(evidence(super::gsa::GsaClient.inspect(&client).await.unwrap()), super::gsa::MULTI_SESSION_REASON);
    assert!(api.calls.lock().unwrap().is_empty(), "nothing recorded: Intune is not asked");
    // Built by an earlier run: Intune is read, and it is said only while the script is still assigned there.
    journal.set_output("abc123", "groupId", "g1").unwrap();
    let names = [super::vm_agents::script_name("abc123"), super::gsa::script_name("abc123")];
    for name in &names {
        agents.record(Change::Created { label: format!("Intune script {name}"), delete_url: format!("https://graph.microsoft.com/beta/deviceManagement/deviceManagementScripts/{}", name.len()), purge_url: None }).unwrap();
    }
    let listed = json!({"value": names.iter().map(|name| json!({"id": "s", "displayName": name, "assignments": [{"target": {"groupId": "g1"}}]})).collect::<Vec<_>>()});
    api.expect(Method::Get, "deviceManagementScripts", 200, listed.clone()).expect(Method::Get, "deviceManagementScripts", 200, listed);
    let said = evidence(super::vm_agents::VmAgents.inspect(&agents).await.unwrap());
    assert!(said.starts_with("Not chosen") && said.contains("from an earlier run is still assigned to LAB-E7-abc123") && said.contains("Platform scripts"), "{said}");
    let said = evidence(super::gsa::GsaClient.inspect(&client).await.unwrap());
    assert!(said.starts_with("Not chosen") && said.contains("Global Secure Access client' from an earlier run is still assigned") && said.contains("Dehydrate removes it too"), "{said}");

    // Deleted in the Intune admin center, as those words say to (or no longer assigned to the lab group):
    // the record still holds it until Dehydrate, and the step no longer says it is assigned.
    let elsewhere = json!({"value": names.iter().map(|name| json!({"id": "s", "displayName": name, "assignments": [{"target": {"groupId": "another-group"}}]})).collect::<Vec<_>>()});
    api.expect(Method::Get, "deviceManagementScripts", 200, json!({"value": []})).expect(Method::Get, "deviceManagementScripts", 200, elsewhere);
    assert_eq!(evidence(super::vm_agents::VmAgents.inspect(&agents).await.unwrap()), "Not chosen: Lab options > Install Claude Desktop and OpenClaw on the VM is off.");
    assert_eq!(evidence(super::gsa::GsaClient.inspect(&client).await.unwrap()), super::gsa::MULTI_SESSION_REASON);

    // Intune cannot be read: the step stays done and says what the record holds, not what Intune holds.
    api.expect(Method::Get, "deviceManagementScripts", 503, json!({})).expect(Method::Get, "deviceManagementScripts", 403, json!({}));
    let said = evidence(super::vm_agents::VmAgents.inspect(&agents).await.unwrap());
    assert!(said.contains("An earlier run assigned the Intune script") && said.contains("could not be read just now") && !said.contains("is still assigned") && said.contains("Platform scripts"), "{said}");
    let said = evidence(super::gsa::GsaClient.inspect(&client).await.unwrap());
    assert!(said.contains("An earlier run assigned the Intune script") && said.contains("could not be read just now") && !said.contains("is still assigned") && said.contains("Dehydrate removes it too"), "{said}");
    assert_eq!(api.remaining(), 0);
}

/// Whoever was signed in has signed out since: the app restarts the VM now
/// instead of still asking for it.
#[tokio::test]
async fn a_vm_everyone_left_is_restarted_for_the_waiting_platform() {
    use super::ai_agents::{LocalAgents, PLATFORM_KEY};
    let api = FakeApi::lenient();
    let journal = Journal::in_memory().unwrap();
    journal.set_output("abc123", "managedDeviceId", "dev1").unwrap();
    let asked = chrono::Utc::now().to_rfc3339();
    journal.set_output("abc123", PLATFORM_KEY, &format!("e7lab-abc123|{OLD_PLATFORM}|{asked}|package|restart")).unwrap();
    expect_protection(&api, OLD_PLATFORM);
    vm_running(&api);
    expect_run(&api, "reading", &format!("BOOT 2026-01-01T00:00:00.0000000Z\nDESKTOPS 0\nPLATFORM {OLD_PLATFORM}"));
    api.expect(Method::Post, "virtualMachines/e7lab-abc123/restart?", 200, json!({}));
    vm_running(&api);
    vm_running(&api);
    expect_run(&api, "reading", "BOOT 2026-01-02T00:00:00.0000000Z\nDESKTOPS 0\nPLATFORM 4.18.26110.10");
    expect_protection(&api, OLD_PLATFORM);
    let lab = agents_lab();
    let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "local-agents" };
    let message = LocalAgents.apply(&ctx).await.unwrap();
    assert!(!message.contains("Someone is signed in"), "{message}");
    assert_eq!(api.calls_matching(Method::Post, "/restart?").len(), 1);
    assert!(journal.output("abc123", PLATFORM_KEY).unwrap().unwrap().starts_with("e7lab-abc123|4.18.26110.10|"));
}
