//! Hydrate, its steps, and the lab's virtual machine and agent.

use super::args::{step_list, Args};
use super::output::{agent_lines, print, steps_json, turns};
use super::sign_in::save_rotated;
use super::until_ready::{summary_line, SUMMARY_LATER};
use crate::engine::{self, StepUpdate};
use crate::lablock::{self, LabWork, Work};
use crate::AppState;
use serde_json::{json, Value};

/// `cli stop`.
pub(super) fn stop(id: String) -> Result<(), String> {
    let Some(held) = lablock::held_in(&crate::profiles::data_dir().join("locks"), &id) else {
        return Err(format!("Nothing is running on lab {id}."));
    };
    // Only Hydrate stops part-way, as in the window: a cleanup finishes what it started.
    if !held.kind.stoppable() {
        return Err(format!("{} cannot be stopped part-way: it finishes what it started. Wait for it to end.", held.label));
    }
    crate::engine::stop::request(&id)?;
    crate::activitylog::write(&id, "decision", "", "Stop asked for from the command line; the run stops after the change under way.");
    println!("STOPPING {id}: the run stops after the change under way.");
    Ok(())
}

/// `cli plan`.
pub(super) async fn plan(state: &AppState, id: String) -> Result<(), String> {
    notices().await;
    let (ctx, record) = crate::nextlab::planned(state, crate::lab_context(state, &id).await?).await?;
    let api = crate::engine_api(state, &id, true);
    let plan = engine::plan(&ctx, &api, record.as_ref().unwrap_or(&state.journal), &engine::steps::catalog()).await?;
    print(&serde_json::to_value(&plan).unwrap_or_default());
    for line in engine::change_summary(&plan) {
        println!("{line}");
    }
    for preview in engine::previews::all().iter().filter(|p| plan.iter().any(|step| step.previews.contains(&p.name.as_str()))) {
        println!("PREVIEW {} (can change without notice): {}", preview.name, preview.steps.join(", "));
    }
    Ok(())
}

/// What the app's maintainer says about a change at Microsoft: the kept
/// notices, after a look for newer ones unless automatic updates are off.
async fn notices() {
    crate::notices::load_kept();
    if crate::updater::auto_enabled() {
        crate::notices::look().await;
    }
    for notice in crate::notices::current() {
        println!("NOTICE {}", notice.text.en);
        if notice.pause {
            println!("PAUSED {}", notice.steps.join(", "));
        }
    }
}

/// `cli hydrate`.
pub(super) async fn hydrate(state: &AppState, args: &Args, mut id: String, scenario: Option<&str>) -> Result<(), String> {
    // A whole Hydrate, not chosen steps (retry, a scenario action).
    if args.value("only").is_none() {
        if let Some(renamed) = crate::nextlab::before_hydrate(state, &id).await? {
            println!("NEW LAB {}: {}", renamed.to, renamed.message);
            id = renamed.to;
        }
    }
    let _work = LabWork::start(&id, Work::Hydrate, &format!("Hydrating lab {id}"))?;
    // Before the plan: a notice may have a step wait.
    notices().await;
    let ctx = crate::lab_context(state, &id).await?;
    // Stop ends this run's waits too.
    let api = crate::engine_api(state, &id, true).stoppable();
    let only: Vec<String> = args.value("only").map(step_list).unwrap_or_default();
    // Same rule as the window: show what starts billing and ask first.
    let plan = engine::plan(&ctx, &api, &state.journal, &engine::steps::catalog()).await?;
    // The tenant first, as in the window: what it saw comes with the
    // question, the settings of the whole tenant it would change here.
    if let Some(engine::Inspection::Blocked { reason }) = plan.iter().find(|p| p.info.id == engine::preflight::STEP_ID).map(|p| &p.inspection) {
        if reason.starts_with(engine::preflight::ASK) {
            for step in plan.iter().filter(|p| p.tenant_wide && p.effect == engine::Effect::TenantWide) {
                println!("TENANT-WIDE {}", step.info.title);
            }
            return Err(reason.clone());
        }
    }
    let costed = engine::remaining_cost(&plan, &only);
    if !costed.is_empty() && !args.flag("yes") {
        let total: u32 = costed.iter().map(|(_, usd)| usd).sum();
        for (title, usd) in &costed {
            println!("COST {title}: about US${usd} a month");
        }
        return Err(format!("This run starts about US${total} a month in Azure charges. Run again with --yes to go ahead."));
    }
    let mark = crate::mark_run(state, &id, "Hydrate").await?;
    if let Some(action) = scenario {
        if let Err(e) = crate::scenario_prepare(&state.journal, &id, action) {
            mark.end().await;
            return Err(e);
        }
    }
    let saved = || state.profiles.get(&id).ok().and_then(|profile| profile.options);
    let result = engine::hydrate_asking(&ctx, &saved, &api, &state.journal, &engine::steps::catalog(), &only, |u: StepUpdate| {
        crate::activitylog::write(&id, "step", &u.step_id, &format!("{:?}: {}", u.state, u.message));
        println!("STEP {} {:?}: {}", u.step_id, u.state, u.message);
    })
    .await;
    crate::after_run(state, &ctx).await;
    mark.end().await;
    save_rotated(state, &id).await?;
    print(&steps_json(state, &id)?);
    let yours = turns(&state.journal.steps(&id)?, &only, !args.flag(SUMMARY_LATER));
    if !args.flag(SUMMARY_LATER) {
        println!("{}", summary_line(&state.journal, &id, &only)?);
    }
    result.inspect_err(|e| crate::activitylog::write(&id, "error", "", &format!("Stopped: {e}")))?;
    // Nothing failed but steps wait for you: exit 3, as with --until-ready.
    if !yours.is_empty() {
        return Err(format!("Waiting for you on: {}", yours.join(", ")));
    }
    Ok(())
}

/// `cli confirm`.
pub(super) async fn confirm(state: &AppState, args: &Args, id: String) -> Result<(), String> {
    let _lock = lablock::acquire(&id, Work::Other, &format!("Confirming a step of lab {id}"))?;
    let step_id = args.require("step")?;
    let ctx = crate::lab_context(state, &id).await?;
    let api = crate::engine_api(state, &id, true);
    let catalog = engine::steps::catalog();
    let step = catalog.iter().find(|s| s.info().id == step_id).ok_or("Unknown step.")?;
    let done = !args.flag("check-only");
    let already = state.journal.step_state(&id, step_id)? == engine::journal::StepState::Done;
    let ok = engine::confirm_guided(&ctx, &api, &state.journal, step.as_ref(), done).await?;
    if !ok {
        let message = state.journal.steps(&id)?.into_iter().find(|r| r.step_id == step_id).map(|r| r.message).unwrap_or_default();
        return Err(format!("Not confirmed yet: {message}"));
    }
    println!("CONFIRMED {step_id}{}", if already { " (already done)" } else { "" });
    Ok(())
}

/// `cli check-edr-api`.
pub(super) async fn check_edr_api(state: &AppState, id: String) -> Result<(), String> {
    // Creates an unassigned EDR policy by API, reads it back, deletes it.
    let api = crate::engine_api(state, &id, true);
    let base = format!("{}/beta/deviceManagement/configurationPolicies", crate::api::GRAPH);
    let body = engine::steps::edr_policy_body(&format!("{} (api check)", engine::steps::edr_policy_name(&id)));
    let created = crate::api::Api::call(&api, crate::api::Method::Post, &base, Some(body)).await.map_err(|e| e.to_string())?;
    let pid = created.get("id").and_then(Value::as_str).unwrap_or_default().to_owned();
    let settings = crate::api::Api::get(&api, &format!("{base}/{pid}/settings")).await.map_err(|e| e.to_string())?;
    let state_of_secret = settings.to_string().contains("encryptedValueToken");
    crate::api::Api::delete(&api, &format!("{base}/{pid}")).await.map_err(|e| e.to_string())?;
    print(&json!({ "created": pid, "connectorSecretStoredEncrypted": state_of_secret, "deleted": true }));
    Ok(())
}

/// `cli get`.
pub(super) async fn get(state: &AppState, args: &Args, id: String) -> Result<(), String> {
    // Read-only diagnostics: GET a Graph or ARM URL with the lab's read
    // token, or with --write the token the lab steps apply with.
    let url = args.require("url")?;
    let api = crate::engine_api(state, &id, args.flag("write"));
    let response = crate::api::Api::send(&api, crate::api::Method::Get, url, None).await.map_err(|e| e.to_string())?;
    print(&json!({ "status": response.status, "body": response.body }));
    Ok(())
}

/// `cli access-pass`.
pub(super) async fn access_pass(state: &AppState, args: &Args, id: String) -> Result<(), String> {
    let alias = args.require("alias")?;
    let pass = &crate::issue_access_pass_for(state, &id, alias).await?;
    if args.flag("copy") {
        // Copied, never printed or logged, and cleared after a minute.
        crate::secretclip::copy(pass)?;
        println!("COPIED the access pass for {alias}. It is cleared from the clipboard in {} seconds, or at once with Ctrl+C or when you close this window.", crate::secretclip::CLEAR_AFTER.as_secs());
        tokio::select! {
            _ = tokio::time::sleep(crate::secretclip::CLEAR_AFTER) => {}
            _ = crate::secretclip::until_stopped() => {}
        }
        if crate::secretclip::clear_in_tries(pass) {
            println!("CLEARED");
        } else {
            return Err("Could not clear the clipboard: copy something else over the access pass now.".into());
        }
    } else {
        // Shown here once; never written to the log.
        println!("{pass}");
    }
    Ok(())
}

/// `cli vm`.
pub(super) async fn vm(state: &AppState, args: &Args, id: String) -> Result<(), String> {
    println!("{}", crate::vm_power_for(state, &id, args.require("action")?).await?);
    Ok(())
}

/// `cli vm-access`.
pub(super) async fn vm_access(state: &AppState, id: String) -> Result<(), String> {
    let ctx = crate::lab_context(state, &id).await?;
    let api = crate::engine_api(state, &id, false);
    let vm_name = engine::steps::lab_vm_name(&api, &ctx, &state.journal).await?;
    print(&serde_json::to_value(engine::steps::desktop_access(&api, &ctx, &vm_name).await?).unwrap_or_default());
    Ok(())
}

/// `cli agent-chat`.
pub(super) async fn agent_chat(state: &AppState, args: &Args, id: String) -> Result<(), String> {
    // One message; --conversation <id> from the last answer goes on with it.
    let reply = crate::agent_chat_for(state, &id, args.value("conversation"), args.require("message")?).await;
    save_rotated(state, &id).await?;
    for line in agent_lines(&reply?) {
        println!("{line}");
    }
    Ok(())
}
