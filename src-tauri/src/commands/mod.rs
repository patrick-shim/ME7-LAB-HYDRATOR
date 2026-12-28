//! The window's actions (Tauri commands), one file per area. `run` registers
//! each one by its path here, and the window invokes it by its function name.
//! The open app answers the command line's requests through the same
//! functions (`control_command`).

pub(crate) mod app;
pub(crate) mod dehydrate;
pub(crate) mod labs;
pub(crate) mod leftovers;
pub(crate) mod options;
pub(crate) mod preferences;
pub(crate) mod runs;
pub(crate) mod save_cost;
pub(crate) mod scenarios;
pub(crate) mod session;
pub(crate) mod status;
pub(crate) mod web_addresses;

use app::{check_for_updates, current_operation, save_diagnostics, update_status};
use dehydrate::{dehydrate_lab, dehydrate_preview, remove_tenant_setup, tenant_wide_preview};
use labs::{forget_lab, setup_tenant};
use leftovers::sweep_lab;
use options::{license_plan, list_license_skus, scan_readiness};
use runs::{hydrate_lab, hydrate_only, plan_lab, run_in_portal, verify_guided};
use save_cost::{billable_preview, remove_billable, remove_identity};
use scenarios::{agent_chat, exposure_action, exposure_view, hunting_records, let_tool_in, perception_cost, playbook_offer, playbook_runs, playbook_start, prove_owner, scenario_alerts, scenario_run, threat_article_for};
use session::{get_session, lab_app_permission_gaps, sign_in, sign_out, stop_operation};
use status::{issue_access_pass, lab_status, vm_access, vm_power};
use crate::{control, engine, secretclip};
use crate::state::AppState;
use serde::Serialize;
use serde_json::{json, Value};
use tauri::{Emitter, Manager};

fn value<T: Serialize>(result: Result<T, String>) -> Result<Value, String> {
    result.and_then(|x| serde_json::to_value(x).map_err(|e| e.to_string()))
}

/// The steps a command line run was limited to (hydrate --only, retry --step); none means the whole lab.
fn only_steps(args: &Value) -> Vec<String> {
    args.get("only").and_then(Value::as_array).map(|ids| ids.iter().filter_map(Value::as_str).map(str::to_owned).collect()).unwrap_or_default()
}

/// Runs one command-line request in the open app, through the same code as
/// its buttons, so the window shows it as if clicked.
pub(crate) async fn control_command(app: tauri::AppHandle, command: String, args: Value) -> Result<Value, String> {
    let text = |name: &str| args.get(name).and_then(Value::as_str).map(str::to_owned);
    let lab = || text("lab").ok_or_else(|| crate::cli::MISSING_LAB.to_string());
    let step = || text("step").ok_or_else(|| "Missing --step.".to_string());
    let state = || app.state::<AppState>();
    match command.as_str() {
        "ping" => Ok(json!({ "version": env!("CARGO_PKG_VERSION"), "pid": std::process::id() })),
        "operation" => value(Ok(current_operation(state()))),
        "update" => value(check_for_updates(app.clone()).await),
        "update-status" => value(Ok(update_status())),
        "session" => value(get_session(state()).await),
        "sign-in" => value(sign_in(lab()?, app.clone(), state()).await),
        // Connect > Set up this tenant again: never under a running operation.
        "setup" => {
            crate::state::ensure_idle(&state())?;
            value(setup_tenant(lab()?, app.clone(), state()).await)
        }
        "plan" => {
            let plan = plan_lab(lab()?, app.clone(), state()).await?;
            // The command line prints the CHANGES lines a run here prints.
            if args.get("changes").and_then(Value::as_bool) == Some(true) {
                let changes = engine::change_summary(&plan);
                Ok(json!({ "plan": plan, "changes": changes }))
            } else {
                value(Ok(plan))
            }
        }
        "cost" => {
            let plan = plan_lab(lab()?, app.clone(), state()).await?;
            Ok(json!(engine::remaining_cost(&plan, &only_steps(&args)).into_iter().map(|(title, usd)| json!({ "title": title, "usd": usd })).collect::<Vec<_>>()))
        }
        "hydrate" => {
            // The cost gate lives here too, not only in the window and the command line.
            if args.get("yes").and_then(Value::as_bool) != Some(true) {
                let plan = plan_lab(lab()?, app.clone(), state()).await?;
                // Only what this run builds: chosen steps start their own cost, not the whole lab's.
                let costed = engine::remaining_cost(&plan, &only_steps(&args));
                if !costed.is_empty() {
                    let total: u32 = costed.iter().map(|(_, usd)| usd).sum();
                    return Err(format!("This run starts about US${total} a month in Azure charges. Run again with --yes to go ahead."));
                }
            }
            let only = only_steps(&args);
            if only.is_empty() {
                value(hydrate_lab(lab()?, None, app.clone(), state()).await)
            } else {
                value(hydrate_only(lab()?, only, app.clone(), state()).await)
            }
        }
        "check" => value(verify_guided(lab()?, step()?, args.get("done").and_then(Value::as_bool), None, app.clone(), state()).await),
        "portal" => value(run_in_portal(lab()?, step()?, app.clone(), state()).await),
        "status" => value(lab_status(lab()?, state())),
        "access-pass" => {
            let pass = issue_access_pass(lab()?, text("alias").ok_or("Missing --alias.")?, state()).await?;
            if args.get("copy").and_then(Value::as_bool) == Some(true) {
                // Copied here and cleared after a minute: the pass never goes back to the command line.
                secretclip::copy_then_clear(pass)?;
                Ok(json!({ "copied": true, "clearedAfterSeconds": secretclip::CLEAR_AFTER.as_secs() }))
            } else {
                value(Ok(pass))
            }
        }
        "vm" => value(vm_power(lab()?, text("action").ok_or("Missing --action start|deallocate.")?, state()).await),
        "vm-access" => value(vm_access(lab()?, state()).await),
        "billable" => value(billable_preview(lab()?, state()).await),
        "remove-billable" | "dehydrate" | "identity-remove" if args.get("yes").and_then(Value::as_bool) != Some(true) => {
            Err("This deletes lab resources. Pass --yes.".into())
        }
        "identity-remove" => value(remove_identity(lab()?, app.clone(), state()).await),
        "remove-billable" => value(remove_billable(lab()?, !args.get("keepLicenses").and_then(Value::as_bool).unwrap_or(false), app.clone(), state()).await),
        "scenario-signals" => value(scenario_run(lab()?, "signals".into(), app.clone(), state()).await),
        "scenario-reset" => value(scenario_run(lab()?, "reset".into(), app.clone(), state()).await),
        "waf-reset" => value(scenario_run(lab()?, "waf-reset".into(), app.clone(), state()).await),
        "identity-signals" => value(scenario_run(lab()?, "identity-signals".into(), app.clone(), state()).await),
        "identity-reset" => value(scenario_run(lab()?, "identity-reset".into(), app.clone(), state()).await),
        "dehydrate-preview" => value(dehydrate_preview(lab()?, state())),
        "tenant-wide" => value(tenant_wide_preview(lab()?, state()).await),
        "dehydrate" => {
            // The caller must have chosen for every tenant-wide change: never undone or kept silently.
            let undo: Vec<String> = serde_json::from_value(args.get("undo").cloned().ok_or("Choose what to do with the tenant-wide changes (undo).")?)
                .map_err(|_| "undo must be a list of step ids.".to_string())?;
            value(dehydrate_lab(lab()?, Some(undo), None, app.clone(), state()).await)
        }
        "diagnostics" => value(save_diagnostics(text("lab").unwrap_or_default(), state())),
        "sweep" => {
            let remove = args.get("remove").and_then(Value::as_bool).unwrap_or(false);
            if remove && args.get("yes").and_then(Value::as_bool) != Some(true) {
                return Err("Removing leftovers deletes them. Pass --remove --yes.".into());
            }
            sweep_lab(lab()?, remove, Some(remove), app.clone(), state()).await
        }
        "licenses" => value(list_license_skus(lab()?, state()).await),
        "license-plan" => value(license_plan(lab()?, None, state()).await),
        // The window passes the subscription it shows; the command line, the lab's own.
        "readiness" => {
            let lab_subscription = text("lab").and_then(|id| state().profiles.get(&id).ok()).map(|p| p.subscription_id).filter(|s| !s.is_empty());
            value(scan_readiness(text("subscription").or(lab_subscription), state()).await)
        }
        // The window's lab list follows (see "lab-forgotten" in App.tsx).
        "remove-setup" if args.get("yes").and_then(Value::as_bool) != Some(true) => Err(crate::cli::REMOVE_SETUP_NEEDS_YES.into()),
        "forget-lab" | "remove-setup" => {
            let id = lab()?;
            let done = if command == "forget-lab" { forget_lab(id.clone(), app.clone(), state()).await } else { remove_tenant_setup(id.clone(), app.clone(), state()).await };
            if done.is_ok() {
                let _ = app.emit("lab-forgotten", &id);
            }
            value(done)
        }
        "agent-chat" => value(agent_chat(lab()?, text("conversation"), text("message").ok_or("Missing --message.")?, state()).await),
        "perception-cost" => value(perception_cost(lab()?, state()).await),
        "hunting-records" => value(hunting_records(lab()?, text("playbook"), state()).await),
        "scenario-alerts" => value(scenario_alerts(lab()?, state()).await),
        // Web app attack and defense: what the page shows, or one of its buttons (--action).
        "exposure" => match text("action") {
            None => value(exposure_view(lab()?, state()).await),
            Some(action) if crate::engine::exposure::starts_a_session(&action) && args.get("yes").and_then(Value::as_bool) != Some(true) => Err(crate::engine::exposure::needs_yes(&action)),
            Some(action) if action == "own" => value(prove_owner(lab()?, text("host").ok_or("Name the host the token is for.")?, text("token").ok_or("Paste the token Perception shows for the host name.")?, state()).await),
            Some(action) if action == "tool-address" => value(let_tool_in(lab()?, text("address").filter(|a| !a.trim().eq_ignore_ascii_case("none")).unwrap_or_default(), state()).await),
            Some(action) => exposure_action(lab()?, action, text("host"), text("session"), state()).await,
        },
        // Without yes: the newest threat article, and whether the playbook is due on it.
        "threat-article" => {
            let now = args.get("yes").and_then(Value::as_bool) == Some(true);
            value(threat_article_for(&state(), &lab()?, if now { engine::threat_articles::StartOn::Now } else { engine::threat_articles::StartOn::Nothing }).await)
        },
        // The playbooks' last runs; with a playbook, what a run would be; with yes, starts it.
        "playbook" => match text("playbook") {
            None => value(playbook_runs(lab()?, state()).await),
            Some(playbook) if args.get("yes").and_then(Value::as_bool) != Some(true) => value(playbook_offer(lab()?, playbook, state()).await),
            Some(playbook) => value(playbook_start(lab()?, playbook, text("target"), state()).await),
        },
        // Not signed in here: say so, never "nothing missing".
        "permissions" => {
            session::signed_in(&state(), &lab()?).await?;
            value(lab_app_permission_gaps(lab()?, None, state()).await)
        }
        "sign-out" => {
            let lab = lab()?;
            let here = state().session.lock().await.as_ref().map(|s| s.lab_id.clone());
            if here.as_deref() != Some(lab.as_str()) {
                // The window is on another lab (or signed out): only this lab's kept sign-in goes.
                crate::portal::forget(&app, &lab)?;
                crate::cli::forget_refresh(&lab)?;
                return Ok(json!({ "signedOut": false, "forgotten": lab }));
            }
            sign_out(app.clone(), lab.clone(), state()).await?;
            let _ = app.emit("session-ended", json!({ "labId": lab, "reason": "Signed out from the command line; the sign-in kept on this computer is forgotten." }));
            Ok(json!({ "signedOut": true, "forgotten": lab }))
        }
        "stop" => value(stop_operation(lab()?)),
        other => Err(format!("Unknown app command {other}. Commands: {}", control::COMMANDS.iter().map(|(c, _)| *c).collect::<Vec<_>>().join(", "))),
    }
}

#[cfg(test)]
mod tests;
