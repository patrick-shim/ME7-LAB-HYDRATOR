//! The commands, run on this computer without the window.

use super::args::Args;
use super::{cleanup, options, pages, runs, setup};
use super::output::print;
use super::sign_in::{forget_refresh, resume, save_rotated};
use super::through_app::{app_command, through_app, APP_ONLY};
use super::until_ready::until_ready;
use super::updates::{prereqs, update};
use crate::AppState;
use crate::auth::AuthConfig;
use crate::engine;
use serde_json::json;

pub(super) async fn run(mut args: Args) -> Result<(), String> {
    if matches!(args.command.as_str(), "hydrate" | "retry") && args.flag("until-ready") {
        return until_ready(args).await;
    }
    match args.command.as_str() {
        "update" => return update(&args).await,
        "prereqs" => return prereqs(&args).await,
        "restore-record" => return setup::restore_record(&args),
        _ => {}
    }
    if let Some(command) = app_command(&args) {
        if !args.flag("local") {
            if let Some(endpoint) = crate::control::find() {
                return through_app(&endpoint, &args, command).await;
            }
        }
        if APP_ONLY.contains(&command) && !matches!(args.command.as_str(), "confirm" | "check") {
            return Err(format!("{} needs the app window: open Microsoft ME7 Lab Hydrator, then run this again.", args.command));
        }
    }
    // Settings a running operation reads: never changed under it.
    if matches!(args.command.as_str(), "setup" | "browser-profile" | "forget-sign-in" | "subscription" | "options") {
        if let Some(running) = args.value("lab").and_then(crate::lablock::holder) {
            return Err(format!("{running} is still running. Wait for it to finish, then try again."));
        }
    }
    let scenario = as_engine_command(&mut args)?;
    let state = AppState::new()?;
    crate::engine::activity::set_sink(Box::new(|_lab, step_id, message| println!("LOG {step_id}: {message}")));
    // A lab that started over as a new lab is found by its old id too.
    let lab = args.value("lab").map(|l| state.profiles.resolve(l));
    let lab_id = || lab.clone().ok_or_else(|| super::MISSING_LAB.to_string());
    if let Some(action) = scenario {
        // Only checked here: the run marks the step to run again (runs.rs).
        let id = lab_id()?;
        let options = state.profiles.get(&id)?.options;
        if crate::scenario_allowed(options.as_ref(), action).is_err() {
            return Err(if action == "waf-reset" {
                "Turn on Juice Shop behind Azure WAF first: options --juice-waf on, then hydrate.".into()
            } else if action.starts_with("identity") {
                "Turn on Active Directory and Defender for Identity first: options --identity on, then hydrate.".into()
            } else {
                "Turn on Perception scenarios first: options --scenarios on, then hydrate.".into()
            });
        }
        crate::scenario_ready(&state.journal, &id, action)?;
    }
    if needs_session(&args.command) {
        resume(&state, &lab_id()?).await?;
    }
    match args.command.as_str() {
        "labs" => print(&serde_json::to_value(state.profiles.load()?).unwrap_or_default()),
        "language" => setup::language(&args)?,
        "forget-sign-ins" => setup::forget_sign_ins(&state)?,
        "add-lab" => {
            let tenant = args.require("tenant")?;
            let checked = AuthConfig { tenant: tenant.into(), client_id: "12345678-1234-4321-9876-123456789abc".into() }.validate()?;
            let profile = state.profiles.for_tenant(&checked.tenant)?;
            print(&serde_json::to_value(state.profiles.upsert(profile)?).unwrap_or_default());
        }
        "setup" => setup::setup(&state, &args, lab_id()?).await?,
        "browser-profile" => setup::browser_profile(&state, &args, lab_id()?)?,
        "sign-in" => setup::sign_in(&state, &args, lab_id()?).await?,
        "stop" => runs::stop(lab_id()?)?,
        "forget-sign-in" => {
            forget_refresh(&lab_id()?)?;
            println!("Stored sign-in removed.");
        }
        "subscriptions" => print(&serde_json::to_value(setup::subscriptions(&state).await?).unwrap_or_default()),
        "subscription" => setup::subscription(&state, &args, lab_id()?).await?,
        "options" => options::set(&state, &args, lab_id()?).await?,
        "plan" => runs::plan(&state, lab_id()?).await?,
        "hydrate" => runs::hydrate(&state, &args, lab_id()?, scenario).await?,
        "confirm" => runs::confirm(&state, &args, lab_id()?).await?,
        "check-edr-api" => runs::check_edr_api(&state, lab_id()?).await?,
        "get" => runs::get(&state, &args, lab_id()?).await?,
        "other-labs" => cleanup::other_labs(&state, &args, lab_id()?).await?,
        "permissions" => pages::permissions(&state, lab_id()?).await?,
        "status" => pages::status(&state, lab_id()?)?,
        "sweep" => cleanup::sweep(&state, &args, lab_id()?).await?,
        "dehydrate-preview" => print(&serde_json::to_value(engine::dehydrate_preview(&state.journal, &lab_id()?)?).unwrap_or_default()),
        "operation" => print(&json!({ "running": crate::lablock::holder(&lab_id()?) })),
        "forget-lab" => setup::forget_lab(&state, lab_id()?).await?,
        "access-pass" => runs::access_pass(&state, &args, lab_id()?).await?,
        "vm" => runs::vm(&state, &args, lab_id()?).await?,
        "vm-access" => runs::vm_access(&state, lab_id()?).await?,
        "tenant-wide" => cleanup::tenant_wide(&state, lab_id()?).await?,
        "steps" => print(&serde_json::to_value(crate::step_catalog()).unwrap_or_default()),
        "web-addresses" => pages::web_addresses(&state, &args, lab_id()?).await?,
        "juice-dns" => pages::juice_dns(&state, &args, lab_id()?).await?,
        "queries" => pages::queries(&state, &args, lab_id()?)?,
        "personas" => print(&serde_json::to_value(crate::persona_catalog()).unwrap_or_default()),
        // The Windows IDs --time-zone takes, as the window's Time zone list shows them.
        "time-zones" => {
            for zone in crate::timezone::list() {
                println!("ZONE {:<34} {}", zone.id, zone.label);
            }
        }
        "agent-chat" => runs::agent_chat(&state, &args, lab_id()?).await?,
        "scenarios" => pages::scenarios(&state, lab_id()?)?,
        "identity" => pages::identity(&state, lab_id()?)?,
        "exposure" => pages::exposure(&state, &args, lab_id()?).await?,
        "threat-article" => pages::threat_article(&state, &args, lab_id()?).await?,
        "playbook" => pages::playbook(&state, &args, lab_id()?).await?,
        "hunting" => pages::hunting(&state, lab_id()?)?,
        "hunting-records" => pages::hunting_records(&state, &args, lab_id()?).await?,
        "scenario-alerts" => pages::scenario_alerts(&state, lab_id()?).await?,
        "perception-cost" => pages::perception_cost(&state, lab_id()?).await?,
        "licenses" if args.flag("lenders") => options::lenders(&state, lab_id()?).await?,
        "licenses" => {
            let id = lab_id()?;
            let list = crate::license_skus(&state, &id).await?;
            save_rotated(&state, &id).await?;
            print(&serde_json::to_value(list).unwrap_or_default());
        }
        "open" => crate::open_page(args.require("url")?, &state.profiles)?,
        "diagnostics" => {
            // Without --lab: this computer's check, install and update logs.
            let id = lab.clone().unwrap_or_default();
            let path = crate::diagnostics::save(&state.journal, &state.profiles, &id, None)?;
            println!("Saved {}", path.display());
        }
        "log" => pages::log(&args, lab_id()?).await?,
        "dehydrate" => cleanup::dehydrate(&state, &args, lab_id()?).await?,
        "billable" => cleanup::billable(&state, lab_id()?).await?,
        "remove-billable" => cleanup::remove_billable(&state, &args, lab_id()?).await?,
        "identity-remove" => cleanup::identity_remove(&state, &args, lab_id()?).await?,
        "grants-checked" => {
            let id = lab_id()?;
            state.journal.delete_output(&id, engine::journal::GRANTS_TO_CHECK)?;
            crate::activitylog::write(&id, "undo", "", "You checked the grants Dehydrate could not check: it no longer asks about them.");
            println!("NOTED: Dehydrate no longer asks about the grants it could not check for lab {id}.");
        }
        "remove-setup" if args.flag("check-only") => setup::check_remove_setup(&state, lab_id()?).await?,
        "remove-setup" => setup::remove_setup(&state, &args, lab_id()?).await?,
        other => return Err(format!("Unknown command {other}.")),
    }
    Ok(())
}

/// The window's button names, run here without the window: turns the command
/// into the one that does it. Returns the scenario action, when it is one.
pub(super) fn as_engine_command(args: &mut Args) -> Result<Option<&'static str>, String> {
    let mut scenario = None;
    match args.command.as_str() {
        // --step names one step for hydrate too, as it does through the window.
        "hydrate" | "retry" => {
            args.command = "hydrate".into();
            if let Some(steps) = args.value("only").or(args.value("step")).map(str::to_owned) {
                args.values.insert("only".into(), steps);
            }
        }
        // Perception scenarios: that one step again, as the window's buttons do.
        "scenario-signals" | "scenario-reset" | "waf-reset" | "identity-signals" | "identity-reset" => {
            let action = match args.command.as_str() {
                "scenario-reset" => "reset",
                "waf-reset" => "waf-reset",
                "identity-signals" => "identity-signals",
                "identity-reset" => "identity-reset",
                _ => "signals",
            };
            scenario = Some(action);
            args.command = "hydrate".into();
            args.values.insert("only".into(), crate::scenario_step(action)?.to_owned());
        }
        "save-cost" => args.command = "remove-billable".into(),
        // What the lab costs now, a month: the same list as Save cost shows.
        "cost" => args.command = "billable".into(),
        "check" => {
            args.command = "confirm".into();
            if !args.flag("done") {
                args.flags.push("check-only".into());
            }
        }
        _ => {}
    }
    Ok(scenario)
}

/// Every command name `run` answers, aliases included.
pub(crate) const COMMANDS: &[&str] = &[
    "access-pass", "add-lab", "agent-chat", "billable", "browser-profile", "check", "check-edr-api", "confirm", "cost", "dehydrate", "dehydrate-preview",
    "diagnostics", "forget-lab", "forget-sign-in", "forget-sign-ins", "get", "grants-checked", "hunting", "hunting-records", "hydrate", "juice-dns", "web-addresses", "labs", "language", "licenses", "log",
    "open", "operation", "options", "other-labs", "perception-cost", "permissions", "personas", "plan", "playbook", "portal", "prereqs", "queries", "readiness",
    "exposure", "scenario-alerts", "scenario-reset", "scenario-signals", "scenarios", "waf-reset", "identity", "identity-signals", "identity-reset", "identity-remove",
    "remove-billable", "remove-setup", "restore-record", "retry", "save-cost", "session", "setup", "sign-in", "status", "steps", "stop", "subscription",
    "subscriptions", "sweep", "tenant-wide", "threat-article", "time-zones", "update", "vm", "vm-access",
];

/// Commands that work without signing in to the lab (and some without --lab).
pub(super) fn needs_session(command: &str) -> bool {
    !matches!(
        command,
        "labs" | "language" | "add-lab" | "setup" | "sign-in" | "browser-profile" | "forget-sign-in" | "forget-sign-ins" | "options" | "status" | "log" | "diagnostics" | "steps" | "queries" | "hunting" | "personas" | "time-zones" | "open" | "remove-setup" | "grants-checked" | "billable" | "tenant-wide" | "dehydrate-preview" | "operation" | "forget-lab" | "stop" | "scenarios" | "identity" | "identity-remove"
    )
}
