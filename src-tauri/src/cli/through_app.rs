//! Commands the open app runs: the window then shows them as if its button
//! were clicked.

use super::args::{step_list, Args};
use super::output::{agent_lines, headlines, print, tenant_wide_line, turns};
use super::until_ready::SUMMARY_LATER;
use crate::AppState;
use crate::engine;
use serde_json::{json, Value};

/// The open app's command for a command-line command, if it has one. The
/// window then shows the run as if its button were clicked.
pub(super) fn app_command(args: &Args) -> Option<&'static str> {
    Some(match args.command.as_str() {
        "plan" => "plan",
        // Set up this tenant again; --id (a registration that already exists) is stored here.
        "setup" if args.value("id").is_none() => "setup",
        // With --only or --step the window runs just those steps.
        "hydrate" | "retry" => "hydrate",
        "confirm" | "check" => "check",
        "portal" => "portal",
        "access-pass" => "access-pass",
        "vm" => "vm",
        "vm-access" => "vm-access",
        // cost: what the lab costs now, a month, as Save cost lists it.
        "billable" | "cost" => "billable",
        "remove-billable" | "save-cost" => "remove-billable",
        "scenario-signals" => "scenario-signals",
        "scenario-reset" => "scenario-reset",
        "waf-reset" => "waf-reset",
        "identity-signals" => "identity-signals",
        "identity-reset" => "identity-reset",
        // Without --yes it only lists what it would remove: read here.
        "identity-remove" if args.flag("yes") => "identity-remove",
        "dehydrate" => "dehydrate",
        "dehydrate-preview" => "dehydrate-preview",
        "tenant-wide" => "tenant-wide",
        "diagnostics" => "diagnostics",
        "sweep" => "sweep",
        "operation" => "operation",
        "session" => "session",
        "licenses" if args.flag("lenders") => "license-plan",
        "licenses" => "licenses",
        "readiness" => "readiness",
        "forget-lab" => "forget-lab",
        // Sign out: the window forgets the kept sign-in and is signed out too,
        // so it does not save the sign-in again at its next renewal.
        "forget-sign-in" => "sign-out",
        // The window's sign-in: no sign-in saved here needed.
        "agent-chat" => "agent-chat",
        "perception-cost" => "perception-cost",
        "scenario-alerts" => "scenario-alerts",
        "exposure" => "exposure",
        "permissions" => "permissions",
        // Dehydrate > Remove tenant setup and forget this lab, with the window's sign-in.
        "remove-setup" if !args.flag("check-only") => "remove-setup",
        _ => return None,
    })
}

/// Commands that only the open app can run (they need its Defender window
/// or simply are its buttons).
pub(super) const APP_ONLY: &[&str] = &["portal", "check", "session", "readiness"];

/// Which tenant-wide changes to undo: --undo-tenant-wide a,b, --keep-all or
/// --undo-all. With tenant-wide changes and no choice, lists them and stops:
/// they are never undone or kept without the user saying so.
pub(super) fn tenant_choice(args: &Args, items: &[crate::engine::TenantWideItem]) -> Result<Vec<String>, String> {
    if items.is_empty() || args.flag("keep-all") {
        return Ok(vec![]);
    }
    if args.flag("undo-all") {
        return Ok(items.iter().map(|i| i.step_id.clone()).collect());
    }
    if let Some(list) = args.value("undo-tenant-wide") {
        let mut chosen: Vec<String> = list.split(',').map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect();
        if let Some(unknown) = chosen.iter().find(|s| !items.iter().any(|i| &i.step_id == *s) && !engine::is_tenant_wide_step(s)) {
            return Err(format!("'{unknown}' is not one of this lab's tenant-wide changes: {}.", items.iter().map(|i| i.step_id.as_str()).collect::<Vec<_>>().join(", ")));
        }
        // Undone by an earlier Dehydrate: the same command can run again.
        chosen.retain(|id| {
            let left = items.iter().any(|i| &i.step_id == id);
            if !left {
                println!("NOTE {id}: already undone, nothing of it is left in this lab.");
            }
            left
        });
        return Ok(chosen);
    }
    for item in items {
        tenant_wide_line(item);
    }
    Err("These changes reach beyond the lab, or (juice-home, juice-waf-home) can be kept for next time. Choose: --undo-tenant-wide <step,step> (undo or remove those, keep the rest), --keep-all or --undo-all.".into())
}

/// Runs a command through the open app, printing the lab's activity log
/// while it works.
pub(super) async fn through_app(endpoint: &crate::control::Endpoint, args: &Args, command: &str) -> Result<(), String> {
    // First, because what follows waits for the window.
    println!("APP E7 Lab Hydrator window (version {}, process {}): {command}", endpoint.version, endpoint.pid);
    // A lab that started over as a new lab is found by its old id too.
    let saved = AppState::new().ok();
    let resolve = |l: &str| saved.as_ref().map(|s| s.profiles.resolve(l)).unwrap_or_else(|| l.to_owned());
    let mut lab = args.value("lab").map(resolve);
    let mut undo = Value::Null;
    if command == "dehydrate" {
        let items: Vec<crate::engine::TenantWideItem> = serde_json::from_value(crate::control::send(endpoint, "tenant-wide", json!({ "lab": lab })).await?).map_err(|e| e.to_string())?;
        undo = json!(tenant_choice(args, &items)?);
    }
    // hydrate --only a,b and retry --step a: the window runs just those steps.
    let only: Vec<String> = if command == "hydrate" { args.value("only").or(args.value("step")).map(step_list).unwrap_or_default() } else { vec![] };
    if matches!(command, "hydrate") && !args.flag("yes") {
        // What the chosen steps start, as when the command runs here.
        let cost = crate::control::send(endpoint, "cost", json!({ "lab": lab, "only": only })).await?;
        let items = cost.as_array().ok_or("The app did not say what this run would cost, so nothing was started.")?;
        if !items.is_empty() {
            let total: u64 = items.iter().filter_map(|i| i["usd"].as_u64()).sum();
            for item in items {
                println!("COST {}: about US${} a month", item["title"].as_str().unwrap_or(""), item["usd"]);
            }
            return Err(format!("This run starts about US${total} a month in Azure charges. Run again with --yes to go ahead."));
        }
    }
    if matches!(command, "dehydrate") && !args.flag("yes") {
        return Err("Dehydrate deletes the lab's resources. Pass --yes.".into());
    }
    if matches!(command, "remove-billable") && !args.flag("yes") {
        return Err("Save cost deletes the lab's billable resources. Pass --yes.".into());
    }
    if matches!(command, "remove-setup") && !args.flag("yes") {
        return Err(super::setup::REMOVE_SETUP_NEEDS_YES.into());
    }
    let request = json!({
        "lab": lab,
        "only": only,
        "step": args.value("step"),
        "alias": args.value("alias"),
        "action": args.value("action"),
        "keepLicenses": args.flag("keep-licenses"),
        "yes": args.flag("yes"),
        "remove": args.flag("remove"),
        // confirm = I've done it; check = Check now (or check --done).
        "done": args.command == "confirm" || args.flag("done"),
        "undo": undo,
        // access-pass --copy: the window copies the pass and never returns it.
        "copy": args.flag("copy"),
        "changes": command == "plan",
        "message": args.value("message"),
        "conversation": args.value("conversation"),
        "host": args.value("host"),
        "session": args.value("session"),
    });
    let print_line = |v: &Value| println!("LOG {} {} {}: {}", v["t"].as_str().unwrap_or(""), v["kind"].as_str().unwrap_or(""), v["step"].as_str().unwrap_or(""), super::output::setup_line_for_command_line(v["text"].as_str().unwrap_or("")));
    let mut seen = lab.as_deref().map(|l| crate::activitylog::read(l, None).len()).unwrap_or(0);
    let started = chrono::Utc::now();
    let call = crate::control::send(endpoint, command, request);
    tokio::pin!(call);
    let result = loop {
        tokio::select! {
            result = &mut call => break result,
            _ = tokio::time::sleep(std::time::Duration::from_secs(2)) => {
                // Hydrate may start a new lab with a new id: follow its log.
                if let Some(now) = lab.as_deref().map(resolve).filter(|now| Some(now.as_str()) != lab.as_deref()) {
                    println!("NEW LAB {now}: the window builds lab {} as a new lab, {now}.", lab.as_deref().unwrap_or("?"));
                    lab = Some(now);
                    seen = 0;
                }
                if let Some(l) = lab.as_deref() {
                    let all = crate::activitylog::read(l, None);
                    if all.len() < seen { seen = 0; }
                    all.iter().skip(seen).for_each(print_line);
                    seen = all.len();
                }
            }
        }
    };
    if let Some(now) = lab.as_deref().map(resolve).filter(|now| Some(now.as_str()) != lab.as_deref()) {
        println!("NEW LAB {now}: the window built lab {} as a new lab, {now}.", lab.as_deref().unwrap_or("?"));
        lab = Some(now);
        seen = 0;
    }
    if let Some(l) = lab.as_deref() {
        crate::activitylog::read(l, None).iter().skip(seen).for_each(print_line);
    }
    // The window, not this command, needs the sign-in: say so, and how to
    // use the one saved by cli sign-in --remember instead.
    let result = result.map_err(|e| {
        if e.starts_with("Sign in to this lab's tenant first.") {
            format!("{WINDOW_NOT_SIGNED_IN} {}. Sign in there on Connect, or add --local to run here with the sign-in saved by cli sign-in --remember.", lab.as_deref().unwrap_or("?"))
        } else if command == "remove-setup" {
            // The app worded the way on for its button.
            super::output::removal_for_command_line(&e, lab.as_deref().unwrap_or("<id>"))
        } else {
            e
        }
    });
    if command == "hydrate" {
        // The same lines and exit code as a run here, also when a step failed
        // (the window then answers with the error alone: read the record).
        let mut steps: Vec<crate::engine::journal::StepRecord> = match &result {
            Ok(value) => serde_json::from_value(value.clone()).unwrap_or_default(),
            Err(_) => match (lab.as_deref(), AppState::new()) {
                (Some(l), Ok(state)) => state.journal.steps(l).unwrap_or_default(),
                _ => vec![],
            },
        };
        // Only rows this run wrote: a run refused before it started (busy,
        // another computer, sign-in) has no steps of its own.
        steps.retain(|s| chrono::DateTime::parse_from_rfc3339(&s.updated_at).is_ok_and(|t| t >= started));
        if let Ok(value) = &result {
            print(value);
        }
        let yours = turns(&steps, &only, !args.flag(SUMMARY_LATER));
        // The whole lab's record, not only this run's rows: a step built
        // before and left as it was counts as done.
        if !args.flag(SUMMARY_LATER) {
            if let (Some(l), Ok(state)) = (lab.as_deref(), AppState::new()) {
                if let Ok(line) = super::until_ready::summary_line(&state.journal, l, &only) {
                    println!("{line}");
                }
            }
        }
        result?;
        return if yours.is_empty() { Ok(()) } else { Err(format!("Waiting for you on: {}", yours.join(", "))) };
    }
    let value = result?;
    // The same lines as a run here (an older window answers with the plan alone).
    if let (true, Some(changes)) = (command == "plan", value.get("changes").and_then(Value::as_array)) {
        print(&value["plan"]);
        for line in changes {
            println!("{}", line.as_str().unwrap_or_default());
        }
        return Ok(());
    }
    // The same lines as when remove-setup runs here.
    if let (true, Some(kept)) = (command == "remove-setup", value.as_str()) {
        if kept.is_empty() {
            println!("Tenant setup removed.");
            println!("{}", super::setup::REMOVED_SETUP_NOTE);
        } else {
            println!("KEPT {kept}");
        }
        println!("FORGOTTEN {}", lab.as_deref().unwrap_or_default());
        return Ok(());
    }
    if let (true, Some(message)) = (command == "forget-lab", value.as_str()) {
        println!("FORGOTTEN {}", lab.as_deref().unwrap_or_default());
        println!("NOTE {message}");
        return Ok(());
    }
    if command == "check" && value == Value::Bool(false) {
        let step = args.value("step").unwrap_or_default();
        let message = lab
            .as_deref()
            .and_then(|l| AppState::new().ok().and_then(|state| state.journal.steps(l).ok()))
            .and_then(|rows| rows.into_iter().find(|r| r.step_id == step).map(|r| r.message))
            .unwrap_or_default();
        return Err(format!("Not confirmed yet: {message}"));
    }
    if command == "access-pass" && value.get("copied").and_then(Value::as_bool) == Some(true) {
        println!("COPIED the access pass for {}. The app clears it from the clipboard in {} seconds.", args.value("alias").unwrap_or_default(), value["clearedAfterSeconds"]);
        return Ok(());
    }
    // The same lines as when the command runs here.
    if command == "agent-chat" {
        let reply: engine::agentchat::AgentReply = serde_json::from_value(value).map_err(|e| e.to_string())?;
        for line in agent_lines(&reply) {
            println!("{line}");
        }
        return Ok(());
    }
    if command == "exposure" {
        if args.value("action").is_none() {
            let view: engine::exposure::ExposureView = serde_json::from_value(value).map_err(|e| e.to_string())?;
            for line in engine::exposure::lines(&view) {
                println!("{line}");
            }
        } else {
            println!("{value}");
        }
        return Ok(());
    }
    if command == "scenario-alerts" {
        let alerts: engine::scenario_alerts::SignalAlerts = serde_json::from_value(value).map_err(|e| e.to_string())?;
        for line in engine::scenario_alerts::lines(&alerts) {
            println!("{line}");
        }
        return Ok(());
    }
    if command == "perception-cost" {
        let cost: engine::perception_cost::PerceptionCost = serde_json::from_value(value).map_err(|e| e.to_string())?;
        for line in engine::perception_cost::cost_lines(&cost) {
            println!("{line}");
        }
        return Ok(());
    }
    if command == "permissions" {
        let gaps: Vec<String> = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
        for gap in &gaps {
            println!("MISSING {gap}");
        }
        if gaps.is_empty() {
            println!("LAB APP PERMISSIONS OK");
        }
    }
    if command == "tenant-wide" {
        for item in serde_json::from_value::<Vec<engine::TenantWideItem>>(value.clone()).map_err(|e| e.to_string())? {
            tenant_wide_line(&item);
        }
    }
    // An access pass is shown once and never logged.
    print(&value);
    // The same headlines and exit code as when the command runs here.
    headlines(command, &value)
}

/// Starts the answer when the open window has no sign-in for the lab.
pub(super) const WINDOW_NOT_SIGNED_IN: &str = "The E7 Lab Hydrator window is open but not signed in to lab";
