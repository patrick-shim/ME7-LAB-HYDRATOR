//! The subscription, licenses, personas and lab options, and the readiness
//! scan of a subscription.

use super::session::{ensure_access, signed_in, Ask};
use crate::{activitylog, engine, readiness, timezone};
use crate::api::{Api, GRAPH, NO_ANSWER, PAGE_PATIENCE};
use crate::auth::Resource;
use crate::engine::{LabContext, LabOptions};
use crate::models::{ScanReport, SubscriptionList};
use crate::profiles::LabProfile;
use crate::state::{ensure_idle, page_api, session_token, AppState};
use serde::Serialize;
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::time::Duration;
use tauri::{Emitter, State};
use tokio::time::timeout;

#[tauri::command]
pub(crate) async fn list_subscriptions(interactive: Option<bool>, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<SubscriptionList, String> {
    let generation = state.generation.load(Ordering::SeqCst);
    // Azure may ask for extra verification the Graph sign-in did not. The
    // browser opens for it only when you chose Refresh; opening Connect
    // says so instead of opening a browser by itself.
    let lab_id = state.session.lock().await.as_ref().map(|s| s.lab_id.clone()).ok_or("Sign in before listing subscriptions.")?;
    let notify = |message: &str| {
        activitylog::note(&lab_id, "", message);
        let _ = app.emit("lab-activity", json!({ "labId": lab_id, "stepId": "", "message": message }));
    };
    let ask = Ask {
        browser: interactive.unwrap_or(false),
        run: false,
        strict: true,
        again: "Choose Refresh beside the subscription list and sign in when the browser opens.",
        cancel: "choose Cancel sign-in in the app to stop waiting.",
    };
    let access = ensure_access(&state, &lab_id, Resource::Azure, &notify, &ask);
    // A person needs time in the browser; without one the page stops waiting.
    let access = if ask.browser { access.await } else { timeout(PAGE_PATIENCE, access).await.unwrap_or_else(|_| Err(NO_ANSWER.into())) };
    if let Err(error) = access {
        state.ensure_current(generation)?;
        return Ok(SubscriptionList { subscriptions: vec![], warning: Some(error) });
    }
    let tenant_id = signed_in(&state, &lab_id).await?.tenant_id;
    let read = async {
        let token = session_token(&state.session, &lab_id, Resource::Azure).await.map_err(|why| why.user_message(Resource::Azure))?;
        readiness::list_subscriptions(&state.client, &token).await
    };
    let result = match timeout(PAGE_PATIENCE, read).await.unwrap_or_else(|_| Err(NO_ANSWER.into())) {
        Ok(subscriptions) => {
            let subscriptions: Vec<_> = subscriptions.into_iter().filter(|s| s.tenant_id.eq_ignore_ascii_case(&tenant_id)).collect();
            // Azure lists only subscriptions where the account holds a role.
            let warning = subscriptions.is_empty().then(|| NO_SUBSCRIPTION.to_owned());
            SubscriptionList { subscriptions, warning }
        }
        Err(error) => SubscriptionList { subscriptions: vec![], warning: Some(error) },
    };
    state.ensure_current(generation)?;
    Ok(result)
}

#[tauri::command]
pub(crate) async fn select_subscription(lab_id: String, subscription_id: String, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<LabProfile, String> {
    ensure_idle(&state)?;
    let info = signed_in(&state, &lab_id).await?;
    uuid::Uuid::parse_str(&subscription_id).map_err(|_| "Select a valid Azure subscription.")?;
    let list = list_subscriptions(Some(false), app, state.clone()).await?;
    // Azure could not be read (a sign-in it asks for): say that, not "not enabled".
    if let (true, Some(warning)) = (list.subscriptions.is_empty(), list.warning.as_ref()) {
        return Err(warning.clone());
    }
    let subscription = list
        .subscriptions
        .into_iter()
        .find(|s| s.id.eq_ignore_ascii_case(&subscription_id) && s.state.eq_ignore_ascii_case("Enabled"))
        .ok_or("That subscription is not an enabled subscription in the signed-in tenant.")?;
    let mut profile = state.profiles.get(&lab_id)?;
    if let Some(why) = engine::subscription_switch_blocker(&state.journal, &lab_id, &profile.subscription_id, &subscription.id)? {
        return Err(why);
    }
    profile.subscription_id = subscription.id;
    profile.subscription_name = subscription.display_name;
    profile.tenant_id = info.tenant_id;
    state.profiles.upsert(profile)
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LicenseSku {
    pub(crate) sku_id: String,
    pub(crate) sku_part_number: String,
    pub(crate) available: i64,
    pub(crate) recommended: bool,
}

#[tauri::command]
pub(crate) async fn list_license_skus(lab_id: String, state: State<'_, AppState>) -> Result<Vec<LicenseSku>, String> {
    license_skus(&state, &lab_id).await
}

/// How well a license covers the lab: E7 first, then an E5 suite, then an
/// Agent 365 add-on (which alone turns on no Defender, Intune or Purview).
pub(super) fn license_rank(part: &str, has_agent_365: bool) -> u8 {
    let part = part.to_ascii_uppercase();
    if part.contains("E7") {
        0
    } else if part.contains("E5") && !part.contains("SECURITY") && !part.contains("COMPLIANCE") {
        1
    } else if has_agent_365 {
        2
    } else {
        3
    }
}

/// The tenant's enabled licenses, best for the lab first (E7, then E5, then
/// an Agent 365 add-on), then by free seats. Only the best kind the tenant
/// has is recommended. The window's license list and `cli licenses` show it.
pub(crate) async fn license_skus(state: &AppState, lab_id: &str) -> Result<Vec<LicenseSku>, String> {
    signed_in(state, lab_id).await?;
    let api = page_api(state, lab_id);
    let skus = api.list(&format!("{GRAPH}/v1.0/subscribedSkus?$select=skuId,skuPartNumber,prepaidUnits,consumedUnits,capabilityStatus,servicePlans")).await?;
    let mut ranked: Vec<(u8, LicenseSku)> = skus
        .iter()
        .filter(|s| s.get("capabilityStatus").and_then(Value::as_str) == Some("Enabled"))
        .map(|s| {
            let part = s.get("skuPartNumber").and_then(Value::as_str).unwrap_or_default().to_owned();
            let enabled = s.pointer("/prepaidUnits/enabled").and_then(Value::as_i64).unwrap_or(0);
            let consumed = s.get("consumedUnits").and_then(Value::as_i64).unwrap_or(0);
            let has_agent_365 = s
                .get("servicePlans")
                .and_then(Value::as_array)
                .is_some_and(|plans| plans.iter().any(|p| p.get("servicePlanName").and_then(Value::as_str) == Some("AGENT_365")));
            let rank = license_rank(&part, has_agent_365);
            (rank, LicenseSku { sku_id: s.get("skuId").and_then(Value::as_str).unwrap_or_default().to_owned(), recommended: false, sku_part_number: part, available: (enabled - consumed).max(0) })
        })
        .collect();
    ranked.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.available.cmp(&a.1.available)));
    let best = ranked.first().map(|(rank, _)| *rank).filter(|rank| *rank < 3);
    Ok(ranked.into_iter().map(|(rank, mut sku)| {
        sku.recommended = Some(rank) == best;
        sku
    }).collect())
}

/// Connect's advice when no subscription in the tenant gives your account a role.
const NO_SUBSCRIPTION: &str = "No Azure subscription in this tenant gives your account access. The lab's VM, logs and AI resources need one where you are Owner. If the tenant has one you cannot see, a Global Administrator can allow themselves in: Azure portal > Microsoft Entra ID > Manage > Properties > Access management for Azure resources > Yes > Save. Otherwise start one while signed in as this tenant's admin (Azure portal > Subscriptions > Add), or move one you own into this tenant (signed in with that subscription's account: Azure portal > Subscriptions > the subscription > Change directory; the move removes its role assignments). Then choose Refresh; if it still does not show, choose Sign in again.";

/// The lab's license plan: free seats of the chosen license, the lab users
/// that still need one, and, when they are short, the sample users who could
/// lend theirs. Read before anything is borrowed: Lab options and the
/// Licenses step show it, and nothing is borrowed until you confirm who.
/// `options` are the window's unsaved options; without them, the saved ones.
#[tauri::command]
pub(crate) async fn license_plan(lab_id: String, options: Option<LabOptions>, state: State<'_, AppState>) -> Result<engine::licenses::LicensePlan, String> {
    license_plan_for(&state, &lab_id, options).await
}

pub(crate) async fn license_plan_for(state: &AppState, lab_id: &str, options: Option<LabOptions>) -> Result<engine::licenses::LicensePlan, String> {
    let info = signed_in(state, lab_id).await?;
    let profile = state.profiles.get(lab_id)?;
    let options = options.or(profile.options).ok_or("Choose the lab options first.")?;
    if info.default_domain.is_empty() {
        return Err("Could not read the tenant's default domain. Sign in again.".into());
    }
    let lab = LabContext {
        lab_id: profile.lab_id,
        tenant_id: info.tenant_id,
        default_domain: info.default_domain,
        operator_id: info.user_id,
        operator_upn: info.user_principal_name,
        subscription_id: profile.subscription_id,
        options,
        other_labs: vec![],
    };
    let api = page_api(state, lab_id);
    let ctx = engine::StepCtx { lab: &lab, api: &api, journal: &state.journal, step_id: "licenses" };
    engine::licenses::plan(&ctx).await
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PersonaInfo {
    alias: String,
    display_name: String,
    purpose: String,
    directory_roles: Vec<String>,
}

#[tauri::command]
pub(crate) fn persona_catalog() -> Vec<PersonaInfo> {
    engine::steps::PERSONAS
        .iter()
        .map(|p| PersonaInfo {
            alias: p.alias.into(),
            display_name: p.display_name.into(),
            purpose: p.purpose.into(),
            directory_roles: p.directory_roles.iter().map(|r| (*r).into()).collect(),
        })
        .collect()
}

/// The options a new lab starts with: the defaults, with the shutdown in
/// this computer's time zone. `browser_zone` is the IANA zone the window
/// reports; Windows' own zone is used when the list has no match for it.
/// Empty when neither is known, so the user picks one before saving.
pub(crate) fn new_lab_options(browser_zone: Option<&str>) -> LabOptions {
    let zone = browser_zone.and_then(timezone::from_iana).map(str::to_owned).or_else(timezone::local).unwrap_or_default();
    LabOptions { time_zone: zone, ..initial_options() }
}

#[tauri::command]
pub(crate) fn default_options(browser_zone: Option<String>) -> LabOptions {
    new_lab_options(browser_zone.as_deref())
}

#[tauri::command]
pub(crate) fn time_zones() -> Vec<timezone::TimeZone> {
    timezone::list()
}

pub(crate) fn initial_options() -> LabOptions {
    LabOptions {
        region: "eastus2".into(),
        vm_size: "Standard_D4s_v5".into(),
        license_sku_id: String::new(),
        personas: engine::steps::PERSONAS.iter().map(|p| p.alias.to_owned()).collect(),
        shutdown_time: "1900".into(),
        // Replaced by the computer's own zone for a new lab (new_lab_options).
        time_zone: "UTC".into(),
        // A little above what a lab with every option on costs in a normal month.
        budget_usd: 500,
        include_vm: true,
        // New labs get the desktop that runs every ME7 feature, the GSA client included.
        single_session: true,
        // New labs start with every option on. The Hydrate page asks for the
        // domain, and only the steps that need it wait. A saved lab keeps what
        // it was saved with.
        mcp_gateway: true,
        // New labs give Defender AI agents to discover without a manual install.
        vm_agents: true,
        juice_shop: true,
        juice_domain: String::new(),
        juice_host: String::new(),
        no_domain: false,
        juice_token: String::new(),
        juice_waf: true,
        juice_waf_host: String::new(),
        juice_waf_tier: String::new(),
        juice_waf_token: String::new(),
        license_lenders: vec![],
        agent_org_share: true,
        perception_scenarios: true,
        identity: true,
        easm: true,
        // Off until you choose them: apps made to be broken into, on the internet.
        dvwa: false,
        webgoat: false,
        targets_label: String::new(),
        targets_callback: String::new(),
        dvwa_token: String::new(),
        webgoat_token: String::new(),
        // Off until you choose it: it starts Perception runs by itself, and Perception bills each one.
        threat_articles: false,
        lab_tenant: String::new(),
        lab_domain: String::new(),
        lab_domain_email: String::new(),
        lab_domain_org: String::new(),
    }
}

pub(crate) fn validate_options(options: &LabOptions) -> Result<(), String> {
    let region_ok = !options.region.is_empty() && options.region.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    if !region_ok {
        return Err("Pick an Azure region such as eastus2.".into());
    }
    if !options.vm_size.starts_with("Standard_") || !options.vm_size.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err("Pick a VM size such as Standard_D4s_v5.".into());
    }
    if !options.license_sku_id.is_empty() {
        uuid::Uuid::parse_str(&options.license_sku_id).map_err(|_| "Pick a license from the list.")?;
    }
    let clock = options.shutdown_time.as_bytes();
    let shutdown_ok = clock.len() == 4 && clock.iter().all(u8::is_ascii_digit) && &options.shutdown_time[..2] < "24" && clock[2] < b'6';
    if !shutdown_ok {
        return Err("The daily shutdown must be a time such as 19:00.".into());
    }
    // The zone only schedules the VM's shutdown.
    if options.include_vm && options.time_zone.trim().is_empty() {
        return Err("Choose a time zone for the shutdown schedule.".into());
    }
    if !options.time_zone.is_empty() && !timezone::plausible(&options.time_zone) {
        return Err(format!("{} is not a Windows time zone ID such as Pacific Standard Time.", options.time_zone));
    }
    if options.personas.is_empty() {
        return Err("Pick at least one persona.".into());
    }
    if options.personas.iter().any(|a| !engine::steps::PERSONAS.iter().any(|p| p.alias == a)) {
        return Err("Unknown persona selected.".into());
    }
    if !(10..=5000).contains(&options.budget_usd) {
        return Err("Budget must be between 10 and 5000 US dollars.".into());
    }
    engine::juice::check_options(options)?;
    engine::juice_waf::check_options(options)?;
    engine::targets::check_options(options)?;
    engine::easm::check_options(options)
}

#[tauri::command]
pub(crate) fn save_options(lab_id: String, options: LabOptions, state: State<'_, AppState>) -> Result<LabProfile, String> {
    ensure_idle(&state)?;
    let before = state.profiles.get(&lab_id)?.options;
    // The page asks for no name, so one that is taken is the app's to change.
    let options = engine::web_addresses::free_names(&options, before.as_ref());
    validate_options(&options)?;
    state.profiles.update(&lab_id, |profile| profile.options = Some(options))
}

/// How long Readiness waits for all its checks.
const SCAN_PATIENCE: Duration = Duration::from_secs(180);

#[tauri::command]
pub(crate) async fn scan_readiness(subscription_id: Option<String>, state: State<'_, AppState>) -> Result<ScanReport, String> {
    if let Some(id) = subscription_id.as_ref() {
        uuid::Uuid::parse_str(id).map_err(|_| "Select a valid Azure subscription ID.")?;
    }
    let generation = state.generation.load(Ordering::SeqCst);
    let (lab_id, info) = state.session.lock().await.as_ref().map(|s| (s.lab_id.clone(), s.info.clone())).ok_or("Sign in before running a scan.")?;
    let token = |resource| {
        let (session, lab_id) = (&state.session, &lab_id);
        async move { session_token(session, lab_id, resource).await.map_err(|why| why.user_message(resource)) }
    };
    let read = async {
        let graph_token = token(Resource::Graph).await?;
        let mut arm_token = token(Resource::Azure).await;
        if let (Some(id), Ok(token)) = (subscription_id.as_deref(), arm_token.as_ref()) {
            match readiness::list_subscriptions(&state.client, token).await {
                Ok(subscriptions) if subscriptions.iter().any(|s| s.id.eq_ignore_ascii_case(id) && s.tenant_id.eq_ignore_ascii_case(&info.tenant_id) && s.state.eq_ignore_ascii_case("Enabled")) => {}
                Ok(_) => return Err("The selected subscription is not an enabled subscription in the signed-in tenant.".to_owned()),
                // Azure did not answer: the checks of the tenant still show.
                Err(e) => arm_token = Err(e),
            }
        }
        state.ensure_current(generation)?;
        readiness::scan(&state.client, &graph_token, arm_token, &info, subscription_id.as_deref()).await
    };
    let report = timeout(SCAN_PATIENCE, read).await.unwrap_or_else(|_| Err("The checks did not finish within 3 minutes, because Microsoft answered too slowly. Check the network connection, then run them again.".into()))?;
    state.ensure_current(generation)?;
    Ok(report)
}
