//! Perception scenarios: the scenario view, sending the signals again or
//! resetting, the chat and what the scenario costs.

use super::options::initial_options;
use super::runs::run_steps;
use super::session::signed_in;
use crate::{activitylog, engine};
use crate::engine::journal::StepRecord;
use crate::state::{engine_api, take_busy, AppState};
use tauri::State;

/// Perception scenarios: the playbooks and what the lab gives each one.
/// Reads only what the app recorded, so it needs no sign-in.
#[tauri::command]
pub(crate) fn scenario_view(lab_id: String, state: State<'_, AppState>) -> Result<engine::scenarios::ScenarioView, String> {
    scenario_view_for(&state, &lab_id)
}

pub(crate) fn scenario_view_for(state: &AppState, lab_id: &str) -> Result<engine::scenarios::ScenarioView, String> {
    let profile = state.profiles.get(lab_id)?;
    let options = profile.options.clone().unwrap_or_else(initial_options);
    engine::scenarios::view(&state.journal, lab_id, &profile.subscription_id, &options)
}

/// Perception scenarios > Send the signals again ("signals") or Reset the
/// scenario ("reset"): runs that one step again, as Hydrate would.
#[tauri::command]
pub(crate) async fn scenario_run(lab_id: String, action: String, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<Vec<StepRecord>, String> {
    let step = scenario_step(&action)?;
    scenario_allowed(state.profiles.get(&lab_id)?.options.as_ref(), &action)?;
    let label = match action.as_str() {
        "reset" => format!("Resetting the Perception scenario of lab {lab_id}"),
        "waf-reset" => format!("Putting the WAF policy of lab {lab_id} back as it started"),
        "identity-signals" => format!("Sending Active Directory signals for lab {lab_id}"),
        "identity-reset" => format!("Setting up the weak spots of the Active Directory of lab {lab_id} again"),
        _ => format!("Sending Perception signals for lab {lab_id}"),
    };
    scenario_ready(&state.journal, &lab_id, &action)?;
    let _busy = take_busy(&state, &app, &lab_id, "hydrate", label.clone())?;
    scenario_prepare(&state.journal, &lab_id, &action)?;
    activitylog::write(&lab_id, "decision", "", &format!("{label}."));
    run_steps(&lab_id, &[step.to_owned()], &app, &state).await
}

/// The step a scenario action runs again.
pub(crate) fn scenario_step(action: &str) -> Result<&'static str, String> {
    match action {
        "signals" => Ok(engine::scenarios::SIGNALS_STEP),
        "reset" => Ok(engine::scenarios::CLOUD_STEP),
        // Reset WAF: Juice Shop behind WAF's step puts the policy back.
        "waf-reset" => Ok(engine::juice_waf::STEP),
        // Active Directory and Defender for Identity: its signals, or its
        // weak spots set up again (the domain step does that).
        "identity-signals" => Ok(engine::identity::SIGNALS_STEP),
        "identity-reset" => Ok(engine::identity::DOMAIN_STEP),
        _ => Err("The action must be signals, reset, waf-reset, identity-signals or identity-reset.".into()),
    }
}

/// Whether the lab's options let the action run: the signals and the reset
/// need Perception scenarios, Reset WAF needs Juice Shop behind WAF, the
/// Active Directory's need Active Directory and Defender for Identity.
pub(crate) fn scenario_allowed(options: Option<&engine::LabOptions>, action: &str) -> Result<(), String> {
    match action {
        "waf-reset" if !options.is_some_and(|o| o.juice_waf && o.juice_shop) => {
            Err("Turn on Juice Shop behind Azure WAF in Lab options first, then choose Continue hydrating.".into())
        }
        "waf-reset" => Ok(()),
        "identity-signals" | "identity-reset" if !options.is_some_and(|o| o.identity) => {
            Err("Turn on Active Directory and Defender for Identity in Lab options first, then choose Continue hydrating.".into())
        }
        "identity-signals" | "identity-reset" => Ok(()),
        _ if !options.is_some_and(|o| o.perception_scenarios) => Err("Turn on Perception scenarios in Lab options first, then choose Continue hydrating.".into()),
        _ => Ok(()),
    }
}

/// A reset puts back what is there. It never builds what Hydrate has not
/// built yet or Save cost removed: only Hydrate shows the monthly cost first.
pub(crate) fn scenario_ready(journal: &engine::journal::Journal, lab_id: &str, action: &str) -> Result<(), String> {
    let (step, what) = match action {
        "reset" => (engine::scenarios::CLOUD_STEP, "The Perception scenario"),
        "waf-reset" => (engine::juice_waf::STEP, "Juice Shop behind Azure WAF"),
        "identity-reset" => (engine::identity::DOMAIN_STEP, "The lab's Active Directory domain"),
        _ => return Ok(()),
    };
    // Built, or built and left unfinished by a reset or by the web
    // server's set-up: the reset puts back what is there.
    if engine::has_built(journal, lab_id, step)? || engine::scenarios::still_there(journal, lab_id, step)? {
        return Ok(());
    }
    Err(format!("{what} is not built: Hydrate has not built it yet, or Save cost removed it, so there is nothing to reset. Choose Continue hydrating on Hydrate (command line: hydrate): it shows the monthly cost first, then builds it."))
}

/// Makes the step run again: new signals, or the resources set up wrong
/// again. The last set of signals stays on record until a new one is sent.
pub(crate) fn scenario_prepare(journal: &engine::journal::Journal, lab_id: &str, action: &str) -> Result<(), String> {
    match action {
        "signals" => journal.set_output(lab_id, engine::scenarios::SEND_AGAIN, "1"),
        "waf-reset" => journal.set_output(lab_id, engine::juice_waf::RESET_KEY, "1"),
        "identity-signals" => journal.set_output(lab_id, engine::identity::SEND_AGAIN, "1"),
        "identity-reset" => journal.set_output(lab_id, engine::identity::RESET, "1"),
        _ => journal.set_output(lab_id, engine::scenarios::RESET, "1"),
    }
}

/// Asks the lab's sample agent one thing (Lab overview > Try the agent).
/// Without a conversation, starts one; pass the reply's back to go on.
#[tauri::command]
pub(crate) async fn agent_chat(lab_id: String, conversation: Option<String>, message: String, state: State<'_, AppState>) -> Result<engine::agentchat::AgentReply, String> {
    agent_chat_for(&state, &lab_id, conversation.as_deref(), &message).await
}

pub(crate) async fn agent_chat_for(state: &AppState, lab_id: &str, conversation: Option<&str>, message: &str) -> Result<engine::agentchat::AgentReply, String> {
    let info = signed_in(state, lab_id).await?;
    if state.journal.step_state(lab_id, "foundry-agent")? != engine::journal::StepState::Done {
        return Err("The lab's sample agent is not built yet: Hydrate makes it (step 'Create a sample agent with its own Entra Agent ID').".into());
    }
    let api = engine_api(state, lab_id, false);
    let name = engine::foundry::lab_agent_name(&state.journal, lab_id)?;
    let agent = engine::agentchat::LabAgent { lab_id, tenant_id: &info.tenant_id, name: &name };
    let reply = engine::agentchat::chat(&api, agent, conversation, message).await.map_err(String::from)?;
    let tools: Vec<String> = reply.tools.iter().map(|t| if t.error.is_empty() { t.tool.clone() } else { format!("{} (failed)", t.tool) }).collect();
    activitylog::write(
        lab_id,
        "info",
        "",
        &if tools.is_empty() {
            format!("Try the agent: {} answered in conversation {}.", reply.agent, reply.conversation)
        } else {
            format!("Try the agent: {} answered in conversation {}, using {}.", reply.agent, reply.conversation, tools.join(", "))
        },
    );
    Ok(reply)
}

/// Which alerts the last set of signals raised so far, from Defender
/// advanced hunting. Read only.
#[tauri::command]
pub(crate) async fn scenario_alerts(lab_id: String, state: State<'_, AppState>) -> Result<engine::scenario_alerts::SignalAlerts, String> {
    scenario_alerts_for(&state, &lab_id).await
}

pub(crate) async fn scenario_alerts_for(state: &AppState, lab_id: &str) -> Result<engine::scenario_alerts::SignalAlerts, String> {
    signed_in(state, lab_id).await?;
    let api = engine_api(state, lab_id, false);
    engine::scenario_alerts::read(&api, &state.journal, lab_id).await
}

/// Perception's cost this month, from Cost Management where it bills. Read only.
#[tauri::command]
pub(crate) async fn perception_cost(lab_id: String, state: State<'_, AppState>) -> Result<engine::perception_cost::PerceptionCost, String> {
    perception_cost_for(&state, &lab_id).await
}

pub(crate) async fn perception_cost_for(state: &AppState, lab_id: &str) -> Result<engine::perception_cost::PerceptionCost, String> {
    let info = signed_in(state, lab_id).await?;
    let api = engine_api(state, lab_id, false);
    let tenant = if info.default_domain.is_empty() { info.tenant_id } else { info.default_domain };
    engine::perception_cost::perception_cost(&api, &tenant).await
}
