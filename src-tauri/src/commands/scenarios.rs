//! Perception scenarios: the scenario view, sending the signals again or
//! resetting, the chat and what the scenario costs.

use super::options::initial_options;
use super::runs::run_steps;
use super::session::signed_in;
use crate::{activitylog, engine};
use crate::engine::journal::StepRecord;
use crate::engine::threat_articles::StartOn;
use crate::lablock::Work;
use crate::profiles::LabProfile;
use crate::state::{engine_api, ensure_idle, page_api, take_busy, AppState};
use tauri::State;

/// Perception scenarios: the playbooks and what the lab gives each one.
/// Reads only what the app recorded, so it needs no sign-in.
#[tauri::command]
pub(crate) fn scenario_view(lab_id: String, state: State<'_, AppState>) -> Result<engine::scenario_view::ScenarioView, String> {
    scenario_view_for(&state, &lab_id)
}

pub(crate) fn scenario_view_for(state: &AppState, lab_id: &str) -> Result<engine::scenario_view::ScenarioView, String> {
    let profile = state.profiles.get(lab_id)?;
    let options = profile.options.clone().unwrap_or_else(initial_options);
    engine::scenario_view::view(&state.journal, lab_id, &profile.subscription_id, &options)
}

/// Threat signals > Send the signals again ("signals") or Reset the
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
    let _busy = take_busy(&state, &app, &lab_id, Work::Hydrate, label.clone()).await?;
    if matches!(action.as_str(), "reset" | "waf-reset") {
        let lab = super::runs::lab_context(&state, &lab_id).await?;
        reset_target_there(&engine_api(&state, &lab_id, false), &state.journal, &lab, &action).await?;
    }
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

const NOT_IN_AZURE: &str = "It is not in Azure any more, so there is nothing to reset. Choose Continue hydrating on Hydrate: it shows the monthly cost first, then builds it again.";

const OTHER_TIER: &str = "Lab options asks for the other Azure Front Door tier, so a reset would build Front Door again. Choose Continue hydrating on Hydrate: it shows the monthly cost first. Or choose the tier the lab has in Lab options, then reset.";

/// The record can say built while Azure has it no more (deleted in the
/// portal, or by Save cost on another computer). A reset would then build it
/// all again without its cost shown, so it is asked for here; the command
/// line reads the plan and its cost before every run.
pub(crate) async fn reset_target_there(api: &dyn crate::api::Api, journal: &engine::journal::Journal, lab: &engine::LabContext, action: &str) -> Result<(), String> {
    use engine::juice_waf::{before_reset, BeforeReset};
    let (step, there) = match action {
        "waf-reset" => match before_reset(api, lab).await? {
            // The step stays as it is: the plan compares it with the options.
            BeforeReset::OtherTier => return Err(OTHER_TIER.into()),
            found => (engine::juice_waf::STEP, found == BeforeReset::Ready),
        },
        _ => (engine::scenarios::CLOUD_STEP, api.get_opt(&engine::scenarios::group_url(&lab.subscription_id, &lab.lab_id)).await?.is_some()),
    };
    if there {
        return Ok(());
    }
    journal.set_step(&lab.lab_id, step, engine::journal::StepState::Pending, NOT_IN_AZURE)?;
    Err(NOT_IN_AZURE.into())
}

/// Makes the step run again: new signals, or the resources set up wrong
/// again. The last set of signals stays on record until a new one is sent.
pub(crate) fn scenario_prepare(journal: &engine::journal::Journal, lab_id: &str, action: &str) -> Result<(), String> {
    match action {
        "signals" => {
            // A whole new set, also after one that was cut short.
            journal.delete_output(lab_id, engine::scenarios::SENT_SO_FAR)?;
            journal.set_output(lab_id, engine::scenarios::SEND_AGAIN, "1")
        }
        "waf-reset" => journal.set_output(lab_id, engine::juice_waf::RESET_KEY, "1"),
        "identity-signals" => journal.set_output(lab_id, engine::identity::SEND_AGAIN, "1"),
        "identity-reset" => journal.set_output(lab_id, engine::identity::RESET, "1"),
        _ => journal.set_output(lab_id, engine::scenarios::RESET, "1"),
    }
}

/// Asks the lab's sample agent one thing (Agent chat).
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
            format!("Agent chat: {} answered in conversation {}.", reply.agent, reply.conversation)
        } else {
            format!("Agent chat: {} answered in conversation {}, using {}.", reply.agent, reply.conversation, tools.join(", "))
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
    let api = page_api(state, lab_id);
    engine::scenario_alerts::read(&api, &state.journal, lab_id).await
}

/// Defender hunting > Check the records: how many rows each case's queries
/// find, and one case's first rows when `case` names it. Read only.
#[tauri::command]
pub(crate) async fn hunting_records(lab_id: String, case: Option<String>, state: State<'_, AppState>) -> Result<Vec<engine::hunting_cases::CaseRecords>, String> {
    hunting_records_for(&state, &lab_id, case.as_deref()).await
}

pub(crate) async fn hunting_records_for(state: &AppState, lab_id: &str, case: Option<&str>) -> Result<Vec<engine::hunting_cases::CaseRecords>, String> {
    signed_in(state, lab_id).await?;
    let api = page_api(state, lab_id);
    engine::hunting_cases::records(&api, &hunting_cases_for(state, lab_id)?, case).await
}

pub(crate) fn hunting_cases_for(state: &AppState, lab_id: &str) -> Result<Vec<engine::hunting_cases::HuntingCase>, String> {
    let options = state.profiles.get(lab_id)?.options.unwrap_or_else(initial_options);
    engine::scenario_view::hunting_cases(&state.journal, lab_id, &options)
}

/// Perception's cost this month, from Cost Management where it bills. Read only.
#[tauri::command]
pub(crate) async fn perception_cost(lab_id: String, state: State<'_, AppState>) -> Result<engine::perception_cost::PerceptionCost, String> {
    perception_cost_for(&state, &lab_id).await
}

pub(crate) async fn perception_cost_for(state: &AppState, lab_id: &str) -> Result<engine::perception_cost::PerceptionCost, String> {
    let info = signed_in(state, lab_id).await?;
    let api = page_api(state, lab_id);
    let tenant = if info.default_domain.is_empty() { info.tenant_id } else { info.default_domain };
    engine::perception_cost::perception_cost(&api, &tenant).await
}

/// Web app attack and defense: what Defender EASM
/// found, who may be tested, the last Perception runs. Reads only.
#[tauri::command]
pub(crate) async fn exposure_view(lab_id: String, state: State<'_, AppState>) -> Result<engine::exposure::ExposureView, String> {
    exposure_view_for(&state, &lab_id).await
}

pub(crate) async fn exposure_view_for(state: &AppState, lab_id: &str) -> Result<engine::exposure::ExposureView, String> {
    let lab = super::runs::lab_context(state, lab_id).await?;
    let api = engine_api(state, lab_id, false);
    if !engine::easm::chosen(&lab.options) {
        // DVWA and WebGoat run, stop and start without it.
        let hosts = engine::exposure::targets_only(&api, &lab).await;
        if hosts.is_empty() {
            return Err("Turn on Defender EASM in Lab options first (it needs Juice Shop), then choose Continue hydrating.".into());
        }
        return Ok(engine::exposure::ExposureView { hosts, ..Default::default() });
    }
    let endpoint = state.journal.output(lab_id, engine::easm::ENDPOINT_KEY)?;
    Ok(engine::exposure::view(&api, &lab, endpoint).await)
}

/// Web app attack and defense's buttons: discover (Run
/// discovery again), set-aside (set aside what is not the lab's), pen-test
/// or protect on one host (starts a Perception session, billed), session
/// (one session's status now), stop or start (DVWA or WebGoat).
#[tauri::command]
pub(crate) async fn exposure_action(lab_id: String, action: String, host: Option<String>, session: Option<String>, state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    exposure_action_for(&state, &lab_id, &action, host.as_deref(), session.as_deref()).await
}

pub(crate) async fn exposure_action_for(state: &AppState, lab_id: &str, action: &str, host: Option<&str>, session: Option<&str>) -> Result<serde_json::Value, String> {
    let lab = super::runs::lab_context(state, lab_id).await?;
    let api = engine_api(state, lab_id, true);
    if matches!(action, "stop" | "start") {
        let host = host.map(str::trim).filter(|h| !h.is_empty()).ok_or("Name the host to stop or start.")?;
        let said = engine::targets::stop_or_start(&api, &lab, host, action == "start").await?;
        activitylog::write(lab_id, "decision", "", &said);
        return Ok(serde_json::json!({ "message": said }));
    }
    if !engine::easm::chosen(&lab.options) {
        return Err("Turn on Defender EASM in Lab options first (it needs Juice Shop), then choose Continue hydrating.".into());
    }
    let recorded = state.journal.output(lab_id, engine::easm::ENDPOINT_KEY)?;
    let endpoint = || async {
        engine::easm::lab_endpoint(&api, &lab, recorded.clone()).await?.ok_or_else(|| "The Defender EASM workspace is not made yet: choose Continue hydrating on Hydrate, which shows its cost first.".to_owned())
    };
    match action {
        "discover" => {
            engine::easm::run(&api, &lab, &endpoint().await?).await?;
            activitylog::write(lab_id, "decision", "", "Started Defender EASM's discovery again.");
            Ok(serde_json::json!({ "started": true }))
        }
        "set-aside" => {
            let count = engine::easm::set_aside_outside(&api, &lab, &endpoint().await?).await?;
            activitylog::write(lab_id, "decision", "", &format!("Set aside {count} assets Defender EASM confirmed that are not the lab's."));
            Ok(serde_json::json!({ "setAside": count }))
        }
        "pen-test" | "protect" => {
            let host = host.map(|h| h.trim().to_ascii_lowercase()).filter(|h| !h.is_empty()).ok_or("Name the host to test.")?;
            // The lab's own hosts need no answer from EASM; any other host does.
            let discovery = if engine::exposure::allowed_host(&lab, None, &host) {
                None
            } else {
                match engine::easm::lab_endpoint(&api, &lab, recorded.clone()).await? {
                    Some(endpoint) => Some(engine::easm::discovery(&api, &lab, &endpoint).await.map_err(|e| format!("Defender EASM could not be read: {e}"))?),
                    None => None,
                }
            };
            let playbook = if action == "protect" { engine::exposure::PROTECT } else { engine::exposure::PEN_TEST };
            let run = engine::exposure::start(&api, &lab, playbook, &host, discovery.as_ref()).await?;
            activitylog::write(lab_id, "decision", "", &format!("Started Perception's {} on {host} (session {}).", engine::exposure::playbook_title(playbook), run.id));
            serde_json::to_value(run).map_err(|e| e.to_string())
        }
        "session" => serde_json::to_value(engine::exposure::session(&api, session.unwrap_or_default()).await?).map_err(|e| e.to_string()),
        _ => Err("The action must be discover, set-aside, own, pen-test, protect, session, stop or start.".into()),
    }
}

/// A lab whose options hold a new token, and what is left to do.
#[derive(serde::Serialize)]
pub(crate) struct OwnerProof {
    lab: LabProfile,
    #[serde(flatten)]
    proven: engine::ownership::Proven,
}

impl OwnerProof {
    pub(crate) fn message(&self) -> &str {
        &self.proven.message
    }
}

/// Web app attack and defense > Save the token: keeps the token Perception
/// shows for a host with the lab's options and, where the lab keeps the
/// DNS itself (DVWA and WebGoat), writes the TXT record at once.
#[tauri::command]
pub(crate) async fn prove_owner(lab_id: String, host: String, token: String, state: State<'_, AppState>) -> Result<OwnerProof, String> {
    prove_owner_for(&state, &lab_id, &host, &token).await
}

pub(crate) async fn prove_owner_for(state: &AppState, lab_id: &str, host: &str, token: &str) -> Result<OwnerProof, String> {
    ensure_idle(state)?;
    let mut context = super::runs::lab_context(state, lab_id).await?;
    let host = host.trim().to_ascii_lowercase();
    let options = engine::ownership::with_token(&context.options, &host, token)?;
    super::options::validate_options(&options)?;
    let lab = state.profiles.update(lab_id, |profile| profile.options = Some(options.clone()))?;
    context.options = options;
    let api = engine_api(state, lab_id, true);
    let ctx = engine::StepCtx { lab: &context, api: &api, journal: &state.journal, step_id: engine::ownership::step_of(&context.options, &host) };
    let proven = engine::ownership::prove(&ctx, &host).await?;
    activitylog::write(lab_id, "decision", "", &proven.message);
    Ok(OwnerProof { lab, proven })
}

/// A lab whose options hold the pen test tool's address, and what came of it.
#[derive(serde::Serialize)]
pub(crate) struct ToolLetIn {
    lab: LabProfile,
    pub(crate) message: String,
}

/// Web app attack and defense > the address another pen test tool needs
/// DVWA and WebGoat to call back; empty: none.
#[tauri::command]
pub(crate) async fn let_tool_in(lab_id: String, address: String, state: State<'_, AppState>) -> Result<ToolLetIn, String> {
    let_tool_in_for(&state, &lab_id, &address).await
}

pub(crate) async fn let_tool_in_for(state: &AppState, lab_id: &str, address: &str) -> Result<ToolLetIn, String> {
    ensure_idle(state)?;
    let mut context = super::runs::lab_context(state, lab_id).await?;
    if !engine::targets::chosen(&context.options) {
        return Err("Turn on DVWA or WebGoat in Lab options first.".into());
    }
    context.options.targets_callback = address.trim().to_owned();
    super::options::validate_options(&context.options)?;
    let api = engine_api(state, lab_id, true);
    let ctx = engine::StepCtx { lab: &context, api: &api, journal: &state.journal, step_id: engine::targets::NETWORK_STEP };
    // Azure first: what the lab keeps is then what the network does.
    let message = engine::targets::let_tool_in(&ctx).await?;
    let lab = state.profiles.update(lab_id, |profile| {
        if let Some(options) = profile.options.as_mut() {
            options.targets_callback = address.trim().to_owned();
        }
    })?;
    activitylog::write(lab_id, "decision", "", &message);
    Ok(ToolLetIn { lab, message })
}

/// One start at a time: each run is billed, and a second start or look must
/// see the run the first one started.
static STARTING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Lab option New threat articles: the window asks every hour while it is
/// open and signed in. Starts Perception's Protect against a threat when a
/// new article came out and the playbook is due (billed).
#[tauri::command]
pub(crate) async fn threat_article_look(lab_id: String, state: State<'_, AppState>) -> Result<engine::threat_articles::Look, String> {
    if !threat_articles_on(&state, &lab_id) {
        return Err("Turn on New threat articles in Lab options first.".into());
    }
    let look = threat_article_for(&state, &lab_id, StartOn::WhenDue).await;
    // You signed out while it looked (a look takes up to half a minute): that
    // is no error, and the window looks again once you are signed in.
    if let Err(e) = look.as_ref() {
        if signed_in(&state, &lab_id).await.is_ok() {
            activitylog::write(&lab_id, "error", "", &format!("New threat articles: {e}"));
        }
    }
    look
}

fn threat_articles_on(state: &AppState, lab_id: &str) -> bool {
    state.profiles.get(lab_id).is_ok_and(|profile| profile.options.is_some_and(|o| o.threat_articles))
}

pub(crate) async fn threat_article_for(state: &AppState, lab_id: &str, on: StartOn) -> Result<engine::threat_articles::Look, String> {
    signed_in(state, lab_id).await?;
    let _one = STARTING.lock().await;
    let api = engine_api(state, lab_id, on != StartOn::Nothing);
    let article = engine::threat_articles::newest_articles().await?.remove(0);
    // Turned off, or the lab cleaned up, while this look was reading.
    let still_wanted = || on == StartOn::Now || threat_articles_on(state, lab_id);
    let look = engine::threat_articles::look(&api, &state.journal, lab_id, article, on, chrono::Utc::now(), &still_wanted).await?;
    if !look.session_id.is_empty() {
        activitylog::write(lab_id, "decision", "", &format!("Started Perception's Protect against a threat on the article {} (session {}).", look.article.link, look.session_id));
    }
    if !look.problem.is_empty() {
        activitylog::write(lab_id, "error", "", &format!("New threat articles: {}", look.problem));
    }
    Ok(look)
}

/// Perception playbooks: each one's last run in this tenant. Reads only.
#[tauri::command]
pub(crate) async fn playbook_runs(lab_id: String, state: State<'_, AppState>) -> Result<Vec<engine::playbooks::PlaybookRun>, String> {
    playbook_runs_for(&state, &lab_id).await
}

pub(crate) async fn playbook_runs_for(state: &AppState, lab_id: &str) -> Result<Vec<engine::playbooks::PlaybookRun>, String> {
    signed_in(state, lab_id).await?;
    engine::playbooks::runs(&page_api(state, lab_id)).await
}

/// What a playbook can work on in this lab and about what a run costs, asked
/// before it starts. Reads only.
#[tauri::command]
pub(crate) async fn playbook_offer(lab_id: String, playbook: String, state: State<'_, AppState>) -> Result<engine::playbooks::Offer, String> {
    playbook_offer_for(&state, &lab_id, &playbook).await
}

pub(crate) async fn playbook_offer_for(state: &AppState, lab_id: &str, name: &str) -> Result<engine::playbooks::Offer, String> {
    let playbook = engine::playbooks::find(name)?;
    let lab = super::runs::lab_context(state, lab_id).await?;
    // A playbook the lab has nothing for would only cost money.
    let view = scenario_view_for(state, lab_id)?;
    if let Some(waits) = view.playbooks.iter().find(|p| p.name == playbook.name && !matches!(p.state, "ready" | "partly")) {
        return Err(waits.how.clone());
    }
    let mut articles = if playbook.takes == engine::playbooks::Takes::Article { engine::threat_articles::newest_articles().await? } else { vec![] };
    articles.truncate(5);
    engine::playbooks::offer(&page_api(state, lab_id), &lab, playbook, &articles, view.waf.is_some()).await
}

/// Starts a playbook on one of its offer's targets (billed).
#[tauri::command]
pub(crate) async fn playbook_start(lab_id: String, playbook: String, target: Option<String>, state: State<'_, AppState>) -> Result<engine::playbooks::PlaybookRun, String> {
    playbook_start_for(&state, &lab_id, &playbook, target.as_deref()).await
}

pub(crate) async fn playbook_start_for(state: &AppState, lab_id: &str, name: &str, target: Option<&str>) -> Result<engine::playbooks::PlaybookRun, String> {
    let offer = playbook_offer_for(state, lab_id, name).await?;
    let playbook = engine::playbooks::find(name)?;
    let lab = super::runs::lab_context(state, lab_id).await?;
    let _one = STARTING.lock().await;
    let started = engine::playbooks::start(&engine_api(state, lab_id, true), &lab, playbook, &offer, target.unwrap_or_default()).await;
    // Also when no session came back: Perception may have started one all the same.
    let run = started.inspect_err(|e| activitylog::write(lab_id, "error", "", &format!("{}: {e}", playbook.name)))?;
    activitylog::write(lab_id, "decision", "", &format!("Started Perception's {} (session {}).", playbook.name, run.run.id));
    Ok(run)
}
