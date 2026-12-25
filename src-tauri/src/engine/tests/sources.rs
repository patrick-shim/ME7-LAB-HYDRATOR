//! Checks over the app's own sources and installer: portal guides, button names, the data folder.

use super::*;

#[test]
fn every_step_that_can_wait_for_the_user_has_a_portal_guide() {
    // Every step that can hand over to the user: Guided ones, and those whose
    // source sends NEEDS_PORTAL.
    let sources = [include_str!("../steps/mod.rs"), include_str!("../steps/personas.rs"), include_str!("../steps/roles.rs"), include_str!("../steps/azure.rs"), include_str!("../steps/session_host.rs"), include_str!("../steps/intune.rs"), include_str!("../steps/tests.rs"), include_str!("../secops.rs"), include_str!("../gsa.rs"), include_str!("../ai_agents.rs"), include_str!("../foundry.rs")].concat();
    let mut ids: Vec<&str> = steps::catalog().iter().filter(|s| s.info().mode == StepMode::Guided).map(|s| s.info().id).collect();
    ids.extend(["defender-intune", "mde-onboarding", "defender-portal", "gsa-tenant", "operator-roles"]);
    assert!(sources.matches("{NEEDS_PORTAL}").count() <= ids.len() + 3, "a new NEEDS_PORTAL emitter needs its id listed here and a guide");
    for id in ids {
        let guide = guides::for_step(id);
        assert!(guide.len() >= 3, "{id} needs a guide");
        assert!(guide[0].url.is_some(), "{id}: the first item opens the page");
    }
}

#[test]
fn engine_strings_name_real_buttons() {
    for src in [include_str!("../mod.rs"), include_str!("../plan.rs"), include_str!("../runner.rs"), include_str!("../errors.rs"), include_str!("../teardown.rs"), include_str!("../tenant_wide.rs"), include_str!("../billable.rs"), include_str!("../undo.rs"), include_str!("../steps/mod.rs"), include_str!("../steps/personas.rs"), include_str!("../steps/roles.rs"), include_str!("../steps/azure.rs"), include_str!("../steps/session_host.rs"), include_str!("../steps/intune.rs"), include_str!("../steps/tests.rs"), include_str!("../secops.rs"), include_str!("../gsa.rs"), include_str!("../foundry.rs"), include_str!("../ai_agents.rs"), include_str!("../guides.rs"), include_str!("../../lib.rs"), include_str!("../../state.rs"), include_str!("../../commands/mod.rs"), include_str!("../../commands/app.rs"), include_str!("../../commands/labs.rs"), include_str!("../../commands/session.rs"), include_str!("../../commands/options.rs"), include_str!("../../commands/runs.rs"), include_str!("../../commands/scenarios.rs"), include_str!("../../commands/status.rs"), include_str!("../../commands/dehydrate.rs"), include_str!("../../commands/save_cost.rs"), include_str!("../../commands/leftovers.rs"), include_str!("../../commands/preferences.rs"), include_str!("../../commands/tests.rs"), include_str!("../../cli/mod.rs"), include_str!("../../cli/args.rs"), include_str!("../../cli/help.rs"), include_str!("../../cli/output.rs"), include_str!("../../cli/run.rs"), include_str!("../../cli/setup.rs"), include_str!("../../cli/options.rs"), include_str!("../../cli/runs.rs"), include_str!("../../cli/cleanup.rs"), include_str!("../../cli/pages.rs"), include_str!("../../cli/sign_in.rs"), include_str!("../../cli/through_app.rs"), include_str!("../../cli/until_ready.rs"), include_str!("../../cli/updates.rs"), include_str!("../../cli/tests.rs")] {
        assert!(!src.contains("choose Verify"), "the button is Check now");
        assert!(!src.contains("verify again"), "the button is Check now");
        assert!(!src.contains("I've done it, verify"), "the button is I've done it");
        assert!(!src.contains("Workloads settings"), "the portal label is Workload settings");
    }
}

/// A few texts the engine writes are too short to read as text on their
/// own: what a script policy stops and a subscription without a name, both
/// put into a sentence as a value, and the word a step shows while it is
/// checked. The window shows them in the user's language only when the list
/// of the engine's texts names them.
#[test]
fn the_short_texts_the_engine_writes_are_listed_for_translation() {
    let listed = include_str!("../../../../scripts/i18n-extract.mjs");
    for (source, text) in [(include_str!("../../purview.rs"), "the Purview check"), (include_str!("../preflight.rs"), "the lab subscription"), (include_str!("../runner.rs"), "Verifying…")] {
        let literal = format!("\"{text}\"");
        assert!(source.contains(&literal), "the engine no longer writes {literal}: take it off the list");
        assert!(listed.contains(&literal), "scripts/i18n-extract.mjs must name {literal} in VALUES");
    }
}

/// The notes of the wait for Defender for Endpoint name the servers still
/// to onboard through `identity::listed`: an "and" put between two names
/// would stay English in a note the window otherwise shows in the user's
/// language.
#[test]
fn the_notes_of_the_wait_for_defender_for_endpoint_name_the_servers_as_a_plain_list() {
    let source = include_str!("../identity.rs");
    for note in ["itself: it keeps waiting for Defender for Servers to do it.\", listed(&names)", "min so far, up to {MDE_WAIT})…\", listed(&names)"] {
        assert!(source.contains(note), "the note must name its servers with listed(&names): {note}");
    }
}

#[test]
fn uninstalling_with_delete_app_data_removes_the_labs_folder() {
    let nsi = include_str!("../../../installer/installer.nsi");
    let folder = crate::profiles::data_dir();
    let name = folder.file_name().unwrap().to_string_lossy().to_string();
    assert!(nsi.contains(&format!("RmDir /r \"$LOCALAPPDATA\\{name}\"")), "installer.nsi must remove {name}");
}

/// A choice in Lab options that no code reads would change nothing.
#[test]
fn the_app_reads_every_lab_option() {
    fn sources(folder: &std::path::Path, into: &mut String) {
        for entry in std::fs::read_dir(folder).unwrap().map(|e| e.unwrap().path()) {
            if entry.is_dir() && !entry.ends_with("tests") {
                sources(&entry, into);
            } else if entry.extension().is_some_and(|e| e == "rs") && !entry.ends_with("tests.rs") {
                into.push_str(&std::fs::read_to_string(entry).unwrap());
            }
        }
    }
    let mut app = String::new();
    sources(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut app);
    let options = include_str!("../mod.rs").split_once("pub struct LabOptions {").unwrap().1.split_once("\n}").unwrap().0;
    let fields: Vec<&str> = options.lines().filter_map(|l| l.trim().strip_prefix("pub ")?.split(':').next()).collect();
    assert!(fields.len() > 25, "{fields:?}");
    for field in fields {
        // Read as a value, not only set.
        let read = format!(".{field}");
        let reads = |line: &str| !line.contains("&mut ") && line.match_indices(&read).any(|(at, _)| !line[at + read.len()..].starts_with(|c: char| c == '_' || c.is_alphanumeric()));
        assert!(app.lines().any(reads), "nothing reads {field}");
    }
}
