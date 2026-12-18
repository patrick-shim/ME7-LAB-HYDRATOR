//! Checks over the app's own sources and installer: portal guides, button names, the data folder.

use super::*;

#[test]
fn every_step_that_can_wait_for_the_user_has_a_portal_guide() {
    // Every step that can hand over to the user: Guided ones, and those whose
    // source sends NEEDS_PORTAL.
    let sources = [include_str!("../steps/mod.rs"), include_str!("../steps/personas.rs"), include_str!("../steps/roles.rs"), include_str!("../steps/azure.rs"), include_str!("../steps/session_host.rs"), include_str!("../steps/intune.rs"), include_str!("../steps/tests.rs"), include_str!("../secops.rs"), include_str!("../gsa.rs"), include_str!("../ai_agents.rs"), include_str!("../foundry.rs")].concat();
    let mut ids: Vec<&str> = steps::catalog().iter().filter(|s| s.info().mode == StepMode::Guided).map(|s| s.info().id).collect();
    ids.extend(["defender-intune", "mde-onboarding", "defender-portal", "gsa-tenant", "operator-roles", "perception-readiness"]);
    assert!(sources.matches("{NEEDS_PORTAL}").count() <= ids.len() + 2, "a new NEEDS_PORTAL emitter needs its id listed here and a guide");
    for id in ids {
        let guide = guides::for_step(id);
        assert!(guide.len() >= 3, "{id} needs a guide");
        assert!(guide[0].url.is_some(), "{id}: the first item opens the page");
    }
}

#[test]
fn engine_strings_name_real_buttons() {
    for src in [include_str!("../mod.rs"), include_str!("../plan.rs"), include_str!("../runner.rs"), include_str!("../errors.rs"), include_str!("../teardown.rs"), include_str!("../tenant_wide.rs"), include_str!("../billable.rs"), include_str!("../undo.rs"), include_str!("../steps/mod.rs"), include_str!("../steps/personas.rs"), include_str!("../steps/roles.rs"), include_str!("../steps/azure.rs"), include_str!("../steps/session_host.rs"), include_str!("../steps/intune.rs"), include_str!("../steps/tests.rs"), include_str!("../secops.rs"), include_str!("../gsa.rs"), include_str!("../foundry.rs"), include_str!("../ai_agents.rs"), include_str!("../guides.rs"), include_str!("../../lib.rs"), include_str!("../../state.rs"), include_str!("../../commands/mod.rs"), include_str!("../../commands/app.rs"), include_str!("../../commands/labs.rs"), include_str!("../../commands/session.rs"), include_str!("../../commands/options.rs"), include_str!("../../commands/runs.rs"), include_str!("../../commands/scenarios.rs"), include_str!("../../commands/status.rs"), include_str!("../../commands/dehydrate.rs"), include_str!("../../commands/save_cost.rs"), include_str!("../../commands/leftovers.rs"), include_str!("../../commands/preferences.rs"), include_str!("../../commands/tests.rs"), include_str!("../../cli/mod.rs"), include_str!("../../cli/args.rs"), include_str!("../../cli/help.rs"), include_str!("../../cli/output.rs"), include_str!("../../cli/run.rs"), include_str!("../../cli/sign_in.rs"), include_str!("../../cli/through_app.rs"), include_str!("../../cli/until_ready.rs"), include_str!("../../cli/updates.rs"), include_str!("../../cli/tests.rs")] {
        assert!(!src.contains("choose Verify"), "the button is Check now");
        assert!(!src.contains("verify again"), "the button is Check now");
        assert!(!src.contains("I've done it, verify"), "the button is I've done it");
        assert!(!src.contains("Workloads settings"), "the portal label is Workload settings");
    }
}

#[test]
fn uninstalling_with_delete_app_data_removes_the_labs_folder() {
    let nsi = include_str!("../../../installer/installer.nsi");
    let folder = crate::profiles::data_dir();
    let name = folder.file_name().unwrap().to_string_lossy().to_string();
    assert!(nsi.contains(&format!("RmDir /r \"$LOCALAPPDATA\\{name}\"")), "installer.nsi must remove {name}");
}
