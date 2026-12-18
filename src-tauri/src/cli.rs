//! Headless mode for end-to-end testing: `e7-lab-hydrator cli <command> ...`.
//!
//! `sign-in --remember` keeps the refresh token in the system keychain (Windows Credential Manager, macOS Keychain)
//! (target "E7LabHydrator", user "refresh:<lab>") so later commands run without
//! a browser. `forget-sign-in` deletes it. Tokens are never printed.

use crate::auth::{self, AuthConfig, AuthSession, Resource};
use crate::engine::journal::StepState;
use crate::engine::{self, StepUpdate};
use crate::{bootstrap, readiness, AppState, ConnectedSession};
use serde_json::{json, Value};
use std::collections::HashMap;
use tokio_util::sync::CancellationToken;

const KEYRING_SERVICE: &str = "E7LabHydrator";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Args {
    pub command: String,
    pub values: HashMap<String, String>,
    pub flags: Vec<String>,
}

impl Args {
    fn value(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }
    fn flag(&self, name: &str) -> bool {
        self.flags.iter().any(|f| f == name)
    }
    fn require(&self, name: &str) -> Result<&str, String> {
        self.value(name).ok_or_else(|| format!("Missing --{name}."))
    }
}

const VALUE_OPTIONS: &[&str] = &["url", "lab", "tenant", "id", "personas", "license", "budget", "region", "only", "step", "browser-profile", "desktop", "mcp", "agents", "juice", "juice-domain", "juice-host", "juice-token", "borrow", "since", "alias", "action", "undo-tenant-wide", "remove-lab", "auto", "vm", "vm-size", "shutdown", "time-zone", "agent-share", "message", "conversation", "set", "scenarios"];
const FLAG_OPTIONS: &[&str] = &["remember", "no-vm", "yes", "keep-licenses", "write", "follow", "local", "until-ready", "remove", "done", "keep-all", "undo-all", "check-only", "skip-powershell", "copy", "wait", "lenders"];

pub(crate) fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut iter = args.iter();
    let command = iter.next().ok_or("Missing command.")?.clone();
    let mut values = HashMap::new();
    let mut flags = Vec::new();
    while let Some(arg) = iter.next() {
        let name = arg.strip_prefix("--").ok_or_else(|| format!("Unexpected argument {arg}."))?;
        if VALUE_OPTIONS.contains(&name) {
            let value = iter.next().ok_or_else(|| format!("--{name} needs a value."))?;
            values.insert(name.to_owned(), value.clone());
        } else if FLAG_OPTIONS.contains(&name) {
            flags.push(name.to_owned());
        } else {
            return Err(format!("Unknown option --{name}."));
        }
    }
    Ok(Args { command, values, flags })
}

fn print(value: &Value) {
    println!("{}", serde_json::to_string_pretty(value).unwrap_or_default());
}

/// Credential Manager holds at most 2560 bytes per entry, and Entra refresh
/// tokens are often longer, so the token is split over numbered entries.
const CHUNK: usize = 2000;
const MAX_CHUNKS: usize = 16;

fn keyring_entry(lab_id: &str, part: usize) -> Result<keyring::Entry, String> {
    keyring::Entry::new(KEYRING_SERVICE, &format!("refresh:{lab_id}:{part}")).map_err(|e| format!("System credential store: {e}"))
}

/// Two sets of chunks ("generations") and a manifest naming the complete
/// one: an interrupted save leaves the previous token whole.
fn generation_entry(lab_id: &str, generation: u8, part: usize) -> Result<keyring::Entry, String> {
    keyring::Entry::new(KEYRING_SERVICE, &format!("refresh:{lab_id}:g{generation}:{part}")).map_err(|e| format!("System credential store: {e}"))
}

fn manifest_entry(lab_id: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(KEYRING_SERVICE, &format!("refresh:{lab_id}:manifest")).map_err(|e| format!("System credential store: {e}"))
}

/// FNV-1a: detects a token assembled from mixed or missing chunks.
pub(crate) fn checksum(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x100000001b3))
}

/// "generation:count:checksum"
pub(crate) fn parse_manifest(text: &str) -> Option<(u8, usize, u64)> {
    let mut parts = text.split(':');
    let generation = parts.next()?.parse().ok()?;
    let count = parts.next()?.parse().ok()?;
    let sum = parts.next()?.parse().ok()?;
    (generation <= 1 && count > 0 && count < MAX_CHUNKS).then_some((generation, count, sum))
}

pub(crate) fn split_secret(secret: &str) -> Vec<&[u8]> {
    secret.as_bytes().chunks(CHUNK).collect()
}

fn store_refresh(lab_id: &str, session: &AuthSession) -> Result<(), String> {
    let Some(token) = session.export_refresh_token() else { return Ok(()) };
    store_refresh_token(lab_id, &token)
}

/// A sign-in remembered for one lab id now serves another: this computer
/// continues the tenant's lab under that lab's id.
pub(crate) fn move_refresh(from: &str, to: &str) {
    if let Ok(Some(token)) = load_refresh(from) {
        if store_refresh_token(to, &token).is_ok() {
            let _ = forget_refresh(from);
        }
    }
}

/// macOS: one Keychain item, which has no size limit. The app is not signed
/// with an Apple Developer ID, so after each update macOS asks once per item
/// before the new version may read it: one item means one question.
fn mac_entry(lab_id: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(KEYRING_SERVICE, &format!("refresh:{lab_id}:mac")).map_err(|e| format!("System credential store: {e}"))
}

/// Said when the Keychain holds the sign-in but would not hand it over.
pub(crate) const KEYCHAIN_REFUSED: &str = "macOS did not let the command line read its saved sign-in from your Keychain. After each app update macOS asks again, because the app is not signed with an Apple Developer ID. Run the command in Terminal on the Mac itself and choose Always Allow, or run cli sign-in --lab <id> --remember again.";

fn store_refresh_token(lab_id: &str, token: &str) -> Result<(), String> {
    if cfg!(target_os = "macos") {
        mac_entry(lab_id)?.set_password(token).map_err(|e| format!("System credential store: {e}"))?;
        // The split form of an earlier version, if any, goes.
        if manifest_entry(lab_id)?.get_password().is_ok() || keyring_entry(lab_id, 0)?.get_secret().is_ok() {
            forget_chunks(lab_id)?;
        }
        return Ok(());
    }
    let parts = split_secret(token);
    if parts.len() >= MAX_CHUNKS {
        return Err("The sign-in token is too large to store.".into());
    }
    let current = manifest_entry(lab_id)?.get_password().ok().as_deref().and_then(parse_manifest).map(|(g, _, _)| g);
    let next = match current { Some(0) => 1, _ => 0 };
    for (i, part) in parts.iter().enumerate() {
        generation_entry(lab_id, next, i)?.set_secret(part).map_err(|e| format!("System credential store: {e}"))?;
    }
    // The switch: only now does the new token count.
    manifest_entry(lab_id)?
        .set_password(&format!("{next}:{}:{}", parts.len(), checksum(token.as_bytes())))
        .map_err(|e| format!("System credential store: {e}"))?;
    for i in 0..MAX_CHUNKS {
        let _ = generation_entry(lab_id, 1 - next, i)?.delete_credential();
        let _ = keyring_entry(lab_id, i)?.delete_credential();
    }
    for i in parts.len()..MAX_CHUNKS {
        let _ = generation_entry(lab_id, next, i)?.delete_credential();
    }
    Ok(())
}

/// The remembered sign-in: None when there is none, an error when the
/// credential store has one but refused it.
fn load_refresh(lab_id: &str) -> Result<Option<String>, String> {
    if cfg!(target_os = "macos") {
        match mac_entry(lab_id)?.get_password() {
            Ok(token) if !token.is_empty() => return Ok(Some(token)),
            Ok(_) | Err(keyring::Error::NoEntry) => {}
            Err(_) => return Err(KEYCHAIN_REFUSED.into()),
        }
    }
    Ok(load_chunks(lab_id))
}

fn load_chunks(lab_id: &str) -> Option<String> {
    if let Some((generation, count, sum)) = manifest_entry(lab_id).ok()?.get_password().ok().as_deref().and_then(parse_manifest) {
        let mut bytes = Vec::new();
        for i in 0..count {
            bytes.extend(generation_entry(lab_id, generation, i).ok()?.get_secret().ok()?);
        }
        return (checksum(&bytes) == sum).then(|| String::from_utf8(bytes).ok()).flatten().filter(|t| !t.is_empty());
    }
    // Stored before 0.3.18: one set of chunks.
    let mut bytes = Vec::new();
    for i in 0..MAX_CHUNKS {
        match keyring_entry(lab_id, i).ok()?.get_secret() {
            Ok(part) => bytes.extend(part),
            Err(_) => break,
        }
    }
    String::from_utf8(bytes).ok().filter(|t| !t.is_empty())
}

pub(crate) fn forget_refresh(lab_id: &str) -> Result<(), String> {
    if cfg!(target_os = "macos") {
        let _ = mac_entry(lab_id)?.delete_credential();
    }
    forget_chunks(lab_id)
}

fn forget_chunks(lab_id: &str) -> Result<(), String> {
    let _ = manifest_entry(lab_id)?.delete_credential();
    for i in 0..MAX_CHUNKS {
        let _ = keyring_entry(lab_id, i)?.delete_credential();
        let _ = generation_entry(lab_id, 0, i)?.delete_credential();
        let _ = generation_entry(lab_id, 1, i)?.delete_credential();
    }
    Ok(())
}

async fn connect(state: &AppState, lab_id: &str, mut auth: AuthSession, remember: bool) -> Result<Value, String> {
    let graph = auth.access_token(Resource::Graph).await?;
    let info = readiness::get_profile(&state.client, &graph, auth.requested_tenant()).await?;
    if remember {
        store_refresh(lab_id, &auth)?;
    }
    let mut profile = state.profiles.get(lab_id)?;
    profile.tenant_id = info.tenant_id.clone();
    profile.tenant_name = info.tenant_name.clone();
    profile.default_domain = info.default_domain.clone();
    state.profiles.upsert(profile)?;
    let summary = json!({ "user": info.user_principal_name, "tenantId": info.tenant_id, "defaultDomain": info.default_domain });
    *state.session.lock().await = Some(ConnectedSession { lab_id: lab_id.into(), auth, info });
    Ok(summary)
}

fn auth_config(state: &AppState, lab_id: &str) -> Result<AuthConfig, String> {
    let profile = state.profiles.get(lab_id)?;
    if profile.client_id.is_empty() {
        return Err("Run setup first.".into());
    }
    Ok(AuthConfig { tenant: profile.tenant, client_id: profile.client_id })
}

async fn resume(state: &AppState, lab_id: &str) -> Result<(), String> {
    let token = load_refresh(lab_id)?.ok_or("No stored sign-in for this lab. Run: cli sign-in --lab <id> --remember")?;
    let auth = AuthSession::resume(auth_config(state, lab_id)?, token).await?;
    connect(state, lab_id, auth, true).await.map(|_| ())
}

/// Store the rotated refresh token after work that may have refreshed it.
async fn save_rotated(state: &AppState, lab_id: &str) -> Result<(), String> {
    if let Some(session) = state.session.lock().await.as_ref() {
        store_refresh(lab_id, &session.auth)?;
    }
    Ok(())
}

async fn subscriptions(state: &AppState) -> Result<Vec<crate::models::Subscription>, String> {
    let mut guard = state.session.lock().await;
    let session = guard.as_mut().ok_or("Not signed in.")?;
    let token = session.auth.access_token(Resource::Azure).await?;
    let tenant = session.info.tenant_id.clone();
    drop(guard);
    let all = readiness::list_subscriptions(&state.client, &token).await?;
    Ok(all.into_iter().filter(|s| s.tenant_id.eq_ignore_ascii_case(&tenant)).collect())
}

/// Set by --until-ready on each run: its summary prints the steps that wait
/// for you once, at the end.
const SUMMARY_LATER: &str = "summary-later";

/// The steps of this run that wait for you (a portal step) or are blocked
/// by something only you can fix (a missing role or license), printed as
/// WAITING_FOR_USER and BLOCKED lines unless `print` is false. With --only,
/// only those steps: an older row of a step this run did not touch is not
/// this run's.
fn turns(steps: &[crate::engine::journal::StepRecord], only: &[String], print: bool) -> Vec<String> {
    let this_run = |id: &str| only.is_empty() || only.iter().any(|o| o == id);
    let waiting: Vec<&str> = steps.iter().filter(|s| s.state == StepState::WaitingForUser && this_run(&s.step_id)).map(|s| s.step_id.as_str()).collect();
    let blocked: Vec<(&str, &str)> = steps
        .iter()
        .filter(|s| s.state == StepState::Pending && this_run(&s.step_id))
        .filter_map(|s| s.message.strip_prefix(engine::BLOCKED).map(|reason| (s.step_id.as_str(), reason)))
        .collect();
    if print {
        if !waiting.is_empty() {
            println!("WAITING_FOR_USER: {}", waiting.join(","));
        }
        for (step, reason) in &blocked {
            println!("BLOCKED {step}: {reason}");
            if *step == "licenses" && reason.contains("Borrow licenses") {
                println!("NEXT licenses --lenders shows who could lend a license; options --borrow auto confirms them.");
            }
        }
    }
    waiting.into_iter().chain(blocked.into_iter().map(|(step, _)| step)).map(str::to_owned).collect()
}

/// The license plan in lines: what is free, who needs one, and who could lend one.
fn borrow_lines(plan: &engine::licenses::LicensePlan) -> Vec<String> {
    if plan.sku_id.is_empty() {
        return vec!["LICENSES none: lab users get no license (options --license <skuId> chooses one).".into()];
    }
    if !plan.problem.is_empty() {
        return vec![format!("BLOCKED licenses: {}", plan.problem)];
    }
    let free = plan.free.map_or_else(|| "unknown".to_owned(), |f| f.to_string());
    let mut lines = vec![format!("LICENSES {}: {free} free, {} lab user(s) still need one, {} short", plan.name, plan.need.len(), plan.short)];
    if plan.short == 0 {
        return lines;
    }
    if !plan.lenders_error.is_empty() || plan.lenders.len() < plan.short {
        lines.push(format!("BLOCKED licenses: {}", engine::licenses::shortage(plan)));
    }
    for lender in &plan.lenders {
        let mark = if plan.chosen.contains(&lender.id) { "LEND" } else { "COULD_LEND" };
        let blocked = if lender.enabled { "" } else { " (sign-in blocked)" };
        lines.push(format!("{mark} {} {} ({}){blocked}", lender.id, lender.display_name, lender.upn));
    }
    if plan.confirmed {
        lines.push("CONFIRMED the lab borrows the LEND users' licenses on the next Hydrate; Dehydrate gives them back.".into());
    } else if plan.chosen.len() >= plan.short {
        lines.push(format!("NEXT options --borrow auto (the LEND users) or --borrow <id,id> confirms who lends. {}", engine::licenses::MAILBOX_NOTE));
    }
    lines
}

/// The agent's answer as the command line prints it: each tool call, any
/// problem, the answer, and the conversation to go on with.
fn agent_lines(reply: &engine::agentchat::AgentReply) -> Vec<String> {
    let mut lines = Vec::new();
    for tool in &reply.tools {
        if tool.error.is_empty() {
            lines.push(format!("TOOL {} (server {}) answered: {}", tool.tool, tool.server, tool.output));
        } else {
            lines.push(format!("TOOL_FAILED {} (server {}): {}", tool.tool, tool.server, tool.error));
        }
    }
    for problem in &reply.problems {
        lines.push(format!("PROBLEM {problem}"));
    }
    lines.push(format!("AGENT {}: {}", reply.agent, reply.text));
    lines.push(format!("CONVERSATION {} (pass --conversation {} to go on)", reply.conversation, reply.conversation));
    lines
}

fn steps_json(state: &AppState, lab_id: &str) -> Result<Value, String> {
    Ok(serde_json::to_value(state.journal.steps(lab_id)?).unwrap_or_default())
}

/// The open app's command for a command-line command, if it has one. The
/// window then shows the run as if its button were clicked.
fn app_command(args: &Args) -> Option<&'static str> {
    Some(match args.command.as_str() {
        "plan" => "plan",
        // With --only or --step the window runs just those steps.
        "hydrate" | "retry" => "hydrate",
        "confirm" | "check" => "check",
        "portal" => "portal",
        "access-pass" => "access-pass",
        "vm" => "vm",
        "vm-access" => "vm-access",
        "billable" => "billable",
        "remove-billable" | "save-cost" => "remove-billable",
        "scenario-signals" => "scenario-signals",
        "scenario-reset" => "scenario-reset",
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
        // The window's sign-in: no sign-in saved here needed.
        "agent-chat" => "agent-chat",
        "perception-cost" => "perception-cost",
        _ => return None,
    })
}

/// Commands that only the open app can run (they need its Defender window
/// or simply are its buttons).
const APP_ONLY: &[&str] = &["portal", "check", "session", "readiness"];

/// Every action of the app window (its commands, as lib.rs registers them)
/// and the command-line command that does the same. A test fails the build
/// when the window gains an action without a command here.
pub(crate) const PARITY: &[(&str, &str)] = &[
    ("browser_profiles", "browser-profile"),
    ("set_browser_profile", "browser-profile --browser-profile <name>"),
    ("vm_access", "vm-access"),
    ("agent_chat", "agent-chat --message <text> [--conversation <id>]"),
    ("perception_cost", "perception-cost"),
    ("scenario_view", "scenarios"),
    ("scenario_run", "scenario-signals (or scenario-reset)"),
    ("get_session", "session"),
    ("current_operation", "operation"),
    ("save_diagnostics", "diagnostics"),
    ("tenant_wide_preview", "tenant-wide"),
    ("sweep_lab", "sweep [--remove --yes]"),
    ("list_labs", "labs"),
    ("ui_language", "language"),
    ("set_ui_language", "language --set en|ko|ja"),
    ("start_lab", "add-lab --tenant <domain>"),
    ("forget_lab", "forget-lab"),
    ("setup_tenant", "setup"),
    ("set_client_id", "setup --id <app id>"),
    ("sign_in", "sign-in"),
    ("cancel_sign_in", "sign-in (Ctrl+C cancels)"),
    ("cancel_access_sign_in", "sign-in (Ctrl+C stops waiting for a browser sign-in)"),
    ("cancel_setup", "setup (Ctrl+C cancels)"),
    ("sign_out", "forget-sign-in"),
    ("list_subscriptions", "subscriptions"),
    ("select_subscription", "subscription --id <subscription>"),
    ("list_license_skus", "licenses"),
    ("license_plan", "licenses --lenders"),
    ("persona_catalog", "personas"),
    ("default_options", "options"),
    ("time_zones", "time-zones"),
    ("save_options", "options --personas/--license/--budget/--region/--vm/--vm-size/--shutdown/--time-zone/--desktop/--mcp/--agents/--agent-share/--juice/--juice-domain/--juice-host/--juice-token/--borrow/--scenarios"),
    ("scan_readiness", "readiness"),
    ("step_catalog", "steps"),
    ("plan_lab", "plan"),
    ("hydrate_lab", "hydrate --yes"),
    ("verify_guided", "check --step <step>"),
    ("run_in_portal", "portal --step <step>"),
    ("lab_status", "status"),
    ("issue_access_pass", "access-pass --alias <persona>"),
    ("copy_secret", "access-pass --alias <persona> --copy"),
    ("vm_power", "vm --action start|deallocate"),
    ("dehydrate_preview", "dehydrate-preview"),
    ("dehydrate_lab", "dehydrate --yes"),
    ("lab_app_permission_gaps", "permissions"),
    ("find_other_labs", "other-labs"),
    ("remove_other_lab", "other-labs --remove-lab <id> --yes"),
    ("billable_preview", "billable"),
    ("remove_billable", "save-cost --yes [--keep-licenses]"),
    ("remove_tenant_setup", "remove-setup"),
    ("setup_removal_blocker", "remove-setup --check-only"),
    ("grants_checked", "grants-checked"),
    ("open_external", "open --url <Microsoft page>"),
    ("stop_operation", "stop"),
    ("update_status", "update --check-only"),
    ("check_for_updates", "update"),
    ("set_auto_update", "update --auto on|off"),
    ("computer_check", "prereqs [--check-only] [--only <item>]"),
    ("computer_status", "prereqs --check-only"),
];

/// Runs a command through the open app, printing the lab's activity log
/// while it works.
/// Which tenant-wide changes to undo: --undo-tenant-wide a,b, --keep-all or
/// --undo-all. With tenant-wide changes and no choice, lists them and stops:
/// they are never undone or kept without the user saying so.
fn tenant_choice(args: &Args, items: &[crate::engine::TenantWideItem]) -> Result<Vec<String>, String> {
    if items.is_empty() || args.flag("keep-all") {
        return Ok(vec![]);
    }
    if args.flag("undo-all") {
        return Ok(items.iter().map(|i| i.step_id.clone()).collect());
    }
    if let Some(list) = args.value("undo-tenant-wide") {
        let chosen: Vec<String> = list.split(',').map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect();
        if let Some(unknown) = chosen.iter().find(|s| !items.iter().any(|i| &i.step_id == *s)) {
            return Err(format!("'{unknown}' is not one of this lab's tenant-wide changes: {}.", items.iter().map(|i| i.step_id.as_str()).collect::<Vec<_>>().join(", ")));
        }
        return Ok(chosen);
    }
    for item in items {
        tenant_wide_line(item);
    }
    Err("These changes reach beyond the lab, or (juice-home) are kept for next time. Choose: --undo-tenant-wide <step,step> (undo or remove those, keep the rest), --keep-all or --undo-all.".into())
}

/// One tenant-wide change, with what Undo would remove.
fn tenant_wide_line(item: &engine::TenantWideItem) {
    println!("TENANT-WIDE {} ({}){}: {}", item.step_id, item.title, if item.billing { ", costs money" } else { "" }, item.affects);
    for change in &item.changes {
        println!("  UNDO WOULD REMOVE {change}");
    }
}

async fn through_app(endpoint: &crate::control::Endpoint, args: &Args, command: &str) -> Result<(), String> {
    let lab = args.value("lab").map(str::to_owned);
    let mut undo = Value::Null;
    if command == "dehydrate" {
        let items: Vec<crate::engine::TenantWideItem> = serde_json::from_value(crate::control::send(endpoint, "tenant-wide", json!({ "lab": lab })).await?).map_err(|e| e.to_string())?;
        undo = json!(tenant_choice(args, &items)?);
    }
    if matches!(command, "hydrate") && !args.flag("yes") {
        let cost = crate::control::send(endpoint, "cost", json!({ "lab": lab })).await?;
        let items = cost.as_array().cloned().unwrap_or_default();
        if !items.is_empty() {
            let total: u64 = items.iter().filter_map(|i| i["usd"].as_u64()).sum();
            for item in &items {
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
    // hydrate --only a,b and retry --step a: the window runs just those steps.
    let only: Vec<String> = if command == "hydrate" { args.value("only").or(args.value("step")).map(step_list).unwrap_or_default() } else { vec![] };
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
    });
    println!("APP E7 Lab Hydrator window (version {}, process {}): {command}", endpoint.version, endpoint.pid);
    let print_line = |v: &Value| println!("LOG {} {} {}: {}", v["t"].as_str().unwrap_or(""), v["kind"].as_str().unwrap_or(""), v["step"].as_str().unwrap_or(""), v["text"].as_str().unwrap_or(""));
    let mut seen = lab.as_deref().map(|l| crate::activitylog::read(l, None).len()).unwrap_or(0);
    let started = chrono::Utc::now();
    let call = crate::control::send(endpoint, command, request);
    tokio::pin!(call);
    let result = loop {
        tokio::select! {
            result = &mut call => break result,
            _ = tokio::time::sleep(std::time::Duration::from_secs(2)) => {
                if let Some(l) = lab.as_deref() {
                    let all = crate::activitylog::read(l, None);
                    if all.len() < seen { seen = 0; }
                    all.iter().skip(seen).for_each(print_line);
                    seen = all.len();
                }
            }
        }
    };
    if let Some(l) = lab.as_deref() {
        crate::activitylog::read(l, None).iter().skip(seen).for_each(print_line);
    }
    // The window, not this command, needs the sign-in: say so, and how to
    // use the one saved by cli sign-in --remember instead.
    let result = result.map_err(|e| {
        if e.starts_with("Sign in to this lab's tenant first.") {
            format!("{WINDOW_NOT_SIGNED_IN} {}. Sign in there on Connect, or add --local to run here with the sign-in saved by cli sign-in --remember.", lab.as_deref().unwrap_or("?"))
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
        let yours = turns(&steps, &only, !args.flag(SUMMARY_LATER));
        print(&result?);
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
    if command == "perception-cost" {
        let cost: engine::perception_cost::PerceptionCost = serde_json::from_value(value).map_err(|e| e.to_string())?;
        for line in engine::perception_cost::cost_lines(&cost) {
            println!("{line}");
        }
        return Ok(());
    }
    if command == "tenant-wide" {
        for item in serde_json::from_value::<Vec<engine::TenantWideItem>>(value.clone()).unwrap_or_default() {
            tenant_wide_line(&item);
        }
    }
    // An access pass is shown once and never logged.
    print(&value);
    // The same headlines and exit code as when the command runs here.
    headlines(command, &value)
}

/// The closing lines of a teardown command, the same whether it ran here or
/// through the window, and an error (exit 1) when money may still be spent
/// or something could not be removed or checked.
pub(crate) fn headlines(command: &str, value: &Value) -> Result<(), String> {
    let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_owned();
    let mut problems: Vec<String> = vec![];
    match command {
        "dehydrate" | "remove-billable" | "remove-lab" => {
            let residuals = value.get("residuals").and_then(Value::as_array).cloned().unwrap_or_default();
            let still: Vec<String> = residuals.iter().filter(|r| text(r, "reason").starts_with("Still costs money")).map(|r| text(r, "label")).collect();
            let unknown: Vec<String> = residuals.iter().filter(|r| text(r, "label").starts_with("Billing check: could not check")).map(|r| text(r, "label")).collect();
            // Grants made on another computer that could not be checked.
            let unchecked: Vec<String> = residuals.iter().filter(|r| text(r, "label").starts_with(engine::UNCHECKED)).map(|r| format!("{}: {}", text(r, "label"), text(r, "reason"))).collect();
            // A refused device delete carries a portal link but is still not removed.
            let refused = |r: &Value| text(r, "reason").starts_with("Costs nothing, but kept on the list");
            let failed: Vec<String> = residuals
                .iter()
                .filter(|r| r.get("portalUrl").is_none_or(Value::is_null) || refused(r))
                .filter(|r| !text(r, "label").starts_with(engine::UNCHECKED))
                .filter(|r| {
                    let (reason, label) = (text(r, "reason"), text(r, "label"));
                    !(reason.starts_with("Kept:") || reason.starts_with("Left as is") || reason.starts_with("Still costs money") || reason.starts_with(engine::STILL_DELETING) || label.starts_with("Billing check:"))
                })
                .map(|r| format!("{}: {}", text(r, "label"), text(r, "reason")))
                .collect();
            // Azure accepted the delete and is still at it: not failed, not done.
            let deleting: Vec<String> = residuals.iter().filter(|r| text(r, "reason").starts_with(engine::STILL_DELETING)).map(|r| format!("{}: {}", text(r, "label"), text(r, "reason"))).collect();
            for f in &failed {
                println!("NOT REMOVED {f}");
            }
            for d in &deleting {
                println!("STILL BEING DELETED {d}");
            }
            // Notes: found, not the lab's to remove (Perception billed elsewhere, say).
            for r in residuals.iter().filter(|r| text(r, "reason").starts_with("Left as is")) {
                println!("LEFT AS IS {}: {}", text(r, "label"), text(r, "reason"));
            }
            for u in &unknown {
                println!("COULD NOT CHECK {u}");
            }
            for u in &unchecked {
                println!("COULD NOT CHECK {}", u.trim_start_matches(engine::UNCHECKED));
            }
            if !still.is_empty() {
                println!("STILL BILLING {}", still.join("; "));
                problems.push(format!("Still billing: {}", still.join("; ")));
            } else if unknown.is_empty() && command != "remove-lab" {
                // Persona licenses kept on purpose still cost money: never "nothing billable".
                if residuals.iter().any(|r| text(r, "reason").starts_with("Kept:") && text(r, "reason").contains("still cost money")) {
                    println!("KEPT BILLING the persona licenses you chose to keep still cost money");
                } else {
                    println!("NOTHING BILLABLE LEFT");
                }
            }
            if !unknown.is_empty() {
                problems.push("Could not check whether anything still costs money.".into());
            }
            if unchecked.iter().any(|u| u.starts_with(&format!("{}grants", engine::UNCHECKED))) {
                problems.push("Could not check every grant this lab made on another computer.".into());
            }
            if unchecked.iter().any(|u| !u.starts_with(&format!("{}grants", engine::UNCHECKED))) {
                problems.push("Could not search every place that may hold the lab's objects.".into());
            }
            if !failed.is_empty() {
                problems.push(format!("{} change(s) could not be undone.", failed.len()));
            }
            // Reminders for changes only a Microsoft portal can undo.
            let portal = residuals
                .iter()
                .filter(|r| !r.get("portalUrl").is_none_or(Value::is_null) && !refused(r) && !text(r, "label").starts_with(engine::UNCHECKED))
                .filter(|r| !(text(r, "reason").starts_with("Kept:") || text(r, "reason").starts_with("Left as is")))
                .count();
            // Kept on purpose: chosen Leave as is, or still used by another lab.
            let kept: Vec<String> = residuals.iter().filter(|r| text(r, "reason").starts_with("Kept:")).map(|r| format!("{}: {}", text(r, "label"), text(r, "reason"))).collect();
            for k in &kept {
                println!("KEPT {k}");
            }
            let apart: Vec<String> = [
                (portal > 0).then(|| format!("{portal} change(s) only you can undo in a Microsoft portal")),
                (!kept.is_empty()).then(|| format!("{} change(s) kept on purpose", kept.len())),
            ]
            .into_iter()
            .flatten()
            .collect();
            if !problems.is_empty() {
                println!("{}", if failed.is_empty() && still.is_empty() { "NOT CONFIRMED CLEAN" } else { "NOT CLEAN" });
            } else if !deleting.is_empty() {
                println!("ALMOST CLEAN: Azure is still deleting {} item(s). Run {command} again in 15 minutes to confirm they are gone.", deleting.len());
                problems.push("Azure is still deleting some of the lab.".into());
            } else if command != "remove-billable" && !apart.is_empty() {
                println!("CLEAN apart from {}", apart.join(" and "));
            } else if command != "remove-billable" {
                println!("CLEAN");
            }
        }
        "sweep" => {
            let leftovers = value.get("leftovers").and_then(Value::as_array).cloned().unwrap_or_default();
            let unchecked: Vec<String> = value.get("unchecked").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
            for item in &leftovers {
                let billable = item.get("billable").and_then(Value::as_bool).unwrap_or(false);
                println!("LEFTOVER {}{}: {}", text(item, "kind"), if billable { " (costs money)" } else { "" }, text(item, "name"));
            }
            for why in &unchecked {
                println!("COULD NOT CHECK {why}");
            }
            let left = value.pointer("/report/left").and_then(Value::as_array).cloned().unwrap_or_default();
            for pair in &left {
                println!("LEFT {}: {}", pair[0].as_str().unwrap_or(""), pair[1].as_str().unwrap_or(""));
            }
            if leftovers.is_empty() && unchecked.is_empty() {
                println!("CLEAN Nothing of the lab is left outside its record.");
            } else if leftovers.is_empty() {
                println!("NONE FOUND in the places that could be read.");
            } else if value.get("report").is_none() {
                println!("Run again with --remove --yes to delete them.");
            }
            if !unchecked.is_empty() {
                problems.push(format!("Could not check {} source(s).", unchecked.len()));
            }
            if !left.is_empty() {
                problems.push(format!("{} leftover(s) were not removed.", left.len()));
            }
        }
        _ => {}
    }
    if problems.is_empty() { Ok(()) } else { Err(problems.join(" ")) }
}

/// Steps in each state, from the lab's journal.
type StepList = Vec<(String, String)>;

/// With `only` (--only, retry --step), just those steps: an older row of a
/// step the run did not touch is not this run's.
fn summary(journal: &crate::engine::journal::Journal, lab_id: &str, only: &[String]) -> Result<(usize, StepList, StepList), String> {
    let steps: Vec<_> = journal.steps(lab_id)?.into_iter().filter(|s| only.is_empty() || only.contains(&s.step_id)).collect();
    let done = steps.iter().filter(|s| s.state == StepState::Done).count();
    let of = |state: StepState| steps.iter().filter(|s| s.state == state).map(|s| (s.step_id.clone(), s.message.clone())).collect::<Vec<_>>();
    Ok((done, of(StepState::WaitingForUser), of(StepState::Failed)))
}

/// hydrate --until-ready: runs up to three times (failed steps retried twice) with
/// a growing pause, and ends with what is done, what waits for you and
/// what failed (and why).
async fn until_ready(mut args: Args) -> Result<(), String> {
    args.flags.retain(|f| f != "until-ready");
    args.flags.push(SUMMARY_LATER.into());
    let lab = args.require("lab")?.to_owned();
    let only: Vec<String> = args.value("only").or(args.value("step")).map(step_list).unwrap_or_default();
    let state = AppState::new()?;
    const PAUSES: [u64; 2] = [30, 90];
    let mut attempt = 0;
    let mut last_error: Option<String>;
    loop {
        attempt += 1;
        println!("RUN attempt {attempt} of {}", PAUSES.len() + 1);
        let outcome = Box::pin(run(args.clone())).await;
        // Steps that wait for you (a portal step, a missing role or license) are
        // not a failed run: trying again changes nothing, and the summary lists them.
        last_error = outcome.as_ref().err().filter(|e| !e.starts_with("Waiting for you on:")).cloned();
        if let Some(e) = &last_error {
            println!("RUN ended: {e}");
            if is_refusal(e) {
                // Cost not agreed, or another run going: nothing ran, nothing to retry.
                return outcome;
            }
        }
        let (_, _, failed) = summary(&state.journal, &lab, &only)?;
        // A run error that left no failed step (sign-in, network, app did not answer) is a failed attempt too.
        let retry = !failed.is_empty() || last_error.is_some();
        if !retry || attempt > PAUSES.len() {
            break;
        }
        let pause = PAUSES[attempt - 1];
        let what = if failed.is_empty() { "the run".to_owned() } else { failed.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>().join(", ") };
        println!("RETRY in {pause} s: {what}");
        tokio::time::sleep(std::time::Duration::from_secs(pause)).await;
    }
    let (done, mut waiting, failed) = summary(&state.journal, &lab, &only)?;
    // A step blocked by a missing role or license is your turn too.
    let blocked: StepList = crate::engine::blocked_steps(&state.journal, &lab)?.into_iter().filter(|(id, _)| only.is_empty() || only.contains(id)).collect();
    let total = if only.is_empty() { crate::engine::steps::catalog().len() } else { only.len() };
    println!("SUMMARY {done} of {total} steps done, {} waiting for you, {} failed", waiting.len() + blocked.len(), failed.len());
    for (id, message) in &waiting {
        println!("YOUR TURN {id}: {message}");
    }
    for (id, reason) in &blocked {
        println!("BLOCKED {id}: {reason}");
        if id == "licenses" && reason.contains("Borrow licenses") {
            println!("NEXT licenses --lenders shows who could lend a license; options --borrow auto confirms them.");
        }
    }
    waiting.extend(blocked);
    for (id, message) in &failed {
        println!("FAILED {id}: {message}");
    }
    if !failed.is_empty() {
        Err(format!("Failed after {attempt} attempts: {}", failed.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>().join(", ")))
    } else if let Some(e) = last_error {
        Err(format!("The run did not finish after {attempt} attempts: {e}"))
    } else if !waiting.is_empty() {
        Err(format!("Waiting for you on: {}", waiting.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>().join(", ")))
    } else if done < total {
        Err(format!("{} step(s) are not built yet (waiting on an earlier step or not reached).", total - done))
    } else if !only.is_empty() {
        // Only the chosen steps were run: the rest of the lab is not checked.
        println!("DONE {}", only.join(", "));
        Ok(())
    } else {
        println!("READY Your lab is ready.");
        Ok(())
    }
}

/// Refusals before anything ran: the exact wordings of the cost gate and
/// the one-run-per-lab lock. Anything else is a run error and is retried.
pub(crate) fn is_refusal(e: &str) -> bool {
    e.ends_with("Run again with --yes to go ahead.")
        || e.contains(" is already running on lab ")
        || e.ends_with(" is still running. Wait for it to finish, then try again.")
        || e.ends_with("It continues on its own; this page shows its progress.")
        || crate::engine::stop::is_stopped(e)
        // Not set up on this computer: retrying cannot fix it.
        || e.starts_with("No stored sign-in for this lab")
        || e == "That lab is not saved on this machine."
        || e == "Run setup first."
        // The pre-flight found what only you can fix (a role, the subscription).
        || e.starts_with(crate::engine::preflight::STOP)
        // Another lab holds the tenant: a sign-in or a Dehydrate decides.
        || e.starts_with("This tenant already has lab ")
        || e.starts_with("This tenant also has lab ")
        // Only a sign-in fixes these: the window's, or a new cli sign-in.
        || e.starts_with("Sign in to this lab's tenant first.")
        || e.starts_with(WINDOW_NOT_SIGNED_IN)
        || e.contains("needs a browser sign-in, and it did not finish")
        || e.contains("asks for a browser sign-in")
        || (e.contains("could not be resumed") && !e.contains("Could not reach login.microsoftonline.com"))
}

/// Starts the answer when the open window has no sign-in for the lab.
const WINDOW_NOT_SIGNED_IN: &str = "The E7 Lab Hydrator window is open but not signed in to lab";

/// `update`: the window's "Check for updates" and its "Install updates by
/// themselves" switch. With the app open it installs there (the window
/// restarts); without it, Windows downloads, checks the signature and starts
/// the installer.
async fn update(args: &Args) -> Result<(), String> {
    use crate::updater;
    // As the app does at start, so both report the same setting.
    updater::bring_defaults_up_to_date();
    let action = if args.value("auto").is_some() { "auto" } else if args.flag("check-only") { "check" } else { "install" };
    match action {
        "auto" => {
            let on = match args.value("auto").unwrap_or_default() {
                "on" | "true" | "yes" => true,
                "off" | "false" | "no" => false,
                other => return Err(format!("--auto takes on or off, not '{other}'.")),
            };
            updater::set_auto(on)?;
            print(&serde_json::to_value(updater::status()).unwrap_or_default());
            println!("AUTO UPDATE {}", if on { "ON" } else { "OFF" });
            Ok(())
        }
        "check" => {
            let client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(30)).build().map_err(|e| e.to_string())?;
            let latest = updater::fetch_latest(&client).await?;
            let current = env!("CARGO_PKG_VERSION");
            let newer = updater::is_newer(&latest.version, current);
            print(&json!({ "current": current, "latest": latest.version, "newer": newer, "auto": updater::auto_enabled(), "platform": updater::platform_key() }));
            println!("{} {}", if newer { "UPDATE AVAILABLE" } else { "UP TO DATE" }, if newer { latest.version.as_str() } else { current });
            Ok(())
        }
        "update" | "install" => {
            if !args.flag("local") {
                if let Some(endpoint) = crate::control::find() {
                    // On Windows the app ends itself to let the installer in, often
                    // before it can answer: that is the update starting, not a failure.
                    let client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(30)).build().map_err(|e| e.to_string())?;
                    let coming = updater::fetch_latest(&client).await.ok().filter(|l| updater::is_newer(&l.version, env!("CARGO_PKG_VERSION"))).map(|l| l.version);
                    let status = match crate::control::send(&endpoint, "update", json!({})).await {
                        Ok(status) => status,
                        Err(e) if coming.is_some() && updater::closed_for_install(&e) => {
                            println!("INSTALLING {}: the app closed to install it and starts again by itself.", coming.unwrap_or_default());
                            return Ok(());
                        }
                        Err(e) => return Err(e),
                    };
                    print(&status);
                    if let Some(message) = status.get("message").and_then(Value::as_str) {
                        println!("{message}");
                    }
                    return Ok(());
                }
            }
            if let Some((_, held)) = crate::lablock::held_elsewhere().into_iter().next() {
                return Err(format!("{} is still running. Update when it ends.", held.label));
            }
            let client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(600)).build().map_err(|e| e.to_string())?;
            let latest = updater::fetch_latest(&client).await?;
            if !updater::is_newer(&latest.version, env!("CARGO_PKG_VERSION")) {
                println!("UP TO DATE {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            println!("{}", updater::install_headless(&client, &latest).await?);
            Ok(())
        }
        _ => unreachable!(),
    }
}

/// The window's computer check: PowerShell 7, the modules and the network,
/// fixed (with retries) unless --check-only. --skip-powershell runs only the
/// module script, as the silent Windows installer does.
async fn prereqs(args: &Args) -> Result<(), String> {
    if args.flag("skip-powershell") {
        let result = crate::prereqs::run(args.flag("check-only"), true, |line| eprintln!("PREREQS: {line}")).await?;
        print(&result);
        let (ready, line) = crate::prereqs::summary(&result, cfg!(windows));
        println!("{} {line}", if ready { "READY" } else { "NOT READY" });
        return if ready { Ok(()) } else { Err(format!("Not ready: {line}")) };
    }
    let client = reqwest::Client::builder().user_agent(concat!("E7LabHydrator/", env!("CARGO_PKG_VERSION"))).build().map_err(|e| e.to_string())?;
    let mut emit = |event: crate::computer::Event| match event {
        crate::computer::Event::Item(item) => {
            crate::activitylog::write("computer", "item", "", &format!("{}: {:?} {}", item.label, item.state, item.detail));
            eprintln!("ITEM {:?} {}: {}", item.state, item.label, item.detail)
        }
        crate::computer::Event::Line(line) => {
            crate::activitylog::write("computer", "line", "", &line);
            eprintln!("PREREQS: {line}")
        }
    };
    let report = crate::computer::check(&client, !args.flag("check-only"), args.value("only"), &mut emit).await?;
    print(&serde_json::to_value(&report).map_err(|e| e.to_string())?);
    let line = crate::computer::summary(&report);
    println!("{} {line}", if report.ready { "READY" } else { "NOT READY" });
    if report.ready { Ok(()) } else { Err(format!("Not ready: {line}")) }
}

async fn run(mut args: Args) -> Result<(), String> {
    if matches!(args.command.as_str(), "hydrate" | "retry") && args.flag("until-ready") {
        return until_ready(args).await;
    }
    match args.command.as_str() {
        "update" => return update(&args).await,
        "prereqs" => return prereqs(&args).await,
        _ => {}
    }
    if let Some(command) = app_command(&args) {
        if !args.flag("local") {
            if let Some(endpoint) = crate::control::find() {
                return through_app(&endpoint, &args, command).await;
            }
        }
        if APP_ONLY.contains(&command) && !matches!(args.command.as_str(), "confirm" | "check") {
            return Err(format!("{} needs the app window: open E7 Lab Hydrator, then run this again.", args.command));
        }
    }
    // Settings a running operation reads: never changed under it.
    if matches!(args.command.as_str(), "setup" | "browser-profile" | "forget-sign-in" | "subscription" | "options") {
        if let Some(running) = args.value("lab").and_then(crate::lablock::holder) {
            return Err(format!("{running} is still running. Wait for it to finish, then try again."));
        }
    }
    // Same names as the window's buttons, run here without the window.
    let mut scenario: Option<&str> = None;
    match args.command.as_str() {
        "retry" => {
            args.command = "hydrate".into();
            if let Some(step) = args.value("step").map(str::to_owned) {
                args.values.insert("only".into(), step);
            }
        }
        // Perception scenarios: that one step again, as the window's buttons do.
        "scenario-signals" | "scenario-reset" => {
            let action = if args.command == "scenario-reset" { "reset" } else { "signals" };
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
    let state = AppState::new()?;
    crate::engine::activity::set_sink(Box::new(|_lab, step_id, message| println!("LOG {step_id}: {message}")));
    let lab = args.value("lab").map(str::to_owned);
    let lab_id = || lab.clone().ok_or_else(|| "Missing --lab.".to_string());
    if let Some(action) = scenario {
        let id = lab_id()?;
        if !state.profiles.get(&id)?.options.is_some_and(|o| o.perception_scenarios) {
            return Err("Turn on Perception scenarios first: options --scenarios on, then hydrate.".into());
        }
        crate::scenario_prepare(&state.journal, &id, action)?;
    }
    if needs_session(&args.command) {
        resume(&state, &lab_id()?).await?;
    }
    match args.command.as_str() {
        "labs" => print(&serde_json::to_value(state.profiles.load()?).unwrap_or_default()),
        // The window's language; the command line itself stays in English.
        "language" => {
            if let Some(lang) = args.value("set") {
                crate::save_ui_language(lang)?;
            }
            let saved = crate::saved_ui_language();
            print(&serde_json::json!({ "language": saved.as_deref().unwrap_or("system"), "choices": crate::UI_LANGUAGES }));
            if args.value("set").is_some() {
                eprintln!("The window shows this language the next time it opens.");
            }
        }
        // The uninstaller runs this when you choose to delete the app's data:
        // no remembered sign-in stays in Credential Manager or the Keychain.
        "forget-sign-ins" => {
            let labs = state.profiles.load()?;
            for lab in &labs {
                forget_refresh(&lab.lab_id)?;
            }
            println!("FORGOTTEN the remembered sign-in of {} lab(s) on this computer.", labs.len());
        }
        "add-lab" => {
            let tenant = args.require("tenant")?;
            let checked = AuthConfig { tenant: tenant.into(), client_id: "12345678-1234-4321-9876-123456789abc".into() }.validate()?;
            let profile = state.profiles.for_tenant(&checked.tenant)?;
            print(&serde_json::to_value(state.profiles.upsert(profile)?).unwrap_or_default());
        }
        "setup" => {
            let id = lab_id()?;
            let mut profile = state.profiles.get(&id)?;
            if let Some(client_id) = args.value("id") {
                // An existing app registration: check the ids and store it. No browser, no admin consent.
                let checked = auth::AuthConfig { tenant: profile.tenant.clone(), client_id: client_id.to_owned() }.validate()?;
                profile.client_id = checked.client_id;
                print(&serde_json::to_value(state.profiles.upsert(profile)?).unwrap_or_default());
                return Ok(());
            }
            let scopes: Vec<&str> = auth::GRAPH_SCOPES.iter().chain(auth::GRAPH_WRITE_SCOPES.iter()).copied().collect();
            let result = bootstrap::run(&profile.tenant, &scopes, None, Some(&profile.client_id), &CancellationToken::new(), |step| eprintln!("SETUP: {step}")).await?;
            profile.client_id = result.app_id;
            if !result.tenant_id.is_empty() {
                profile.tenant_id = result.tenant_id;
            }
            if !result.tenant_name.is_empty() {
                profile.tenant_name = result.tenant_name;
            }
            print(&serde_json::to_value(state.profiles.upsert(profile)?).unwrap_or_default());
        }
        "browser-profile" => {
            let id = lab_id()?;
            if let Some(wanted) = args.value("browser-profile") {
                set_browser_profile(&state, &id, wanted)?;
            }
            state.profiles.get(&id)?;
            print(&serde_json::json!({ "profiles": crate::browser::edge_profiles(), "using": crate::browser::current(), "edgeInstalled": crate::browser::edge_installed(), "choices": ["default", "inprivate", "<profile name, folder or account>"] }));
        }
        "sign-in" => {
            let id = lab_id()?;
            if let Some(wanted) = args.value("browser-profile") {
                set_browser_profile(&state, &id, wanted)?;
            }
            state.profiles.get(&id)?;
            match crate::browser::current() {
                Some(choice) if choice == crate::browser::INPRIVATE => eprintln!("Using an Edge InPrivate window."),
                Some(dir) => eprintln!("Using Edge profile {dir}."),
                None => {}
            }
            eprintln!("Opening the browser for sign-in (5 minute limit)...");
            let auth = auth::sign_in(auth_config(&state, &id)?, CancellationToken::new(), |url| {
                crate::browser::open(url)
            })
            .await?;
            let mut summary = connect(&state, &id, auth, args.flag("remember")).await?;
            // Azure (or write access) may ask for a verification the first
            // sign-in did not: do it now, while you are at the browser, not as
            // a failed step later.
            let ask = crate::Ask {
                browser: true,
                run: false,
                strict: false,
                again: "Run cli sign-in again to finish it.",
                cancel: "press Ctrl+C to stop waiting.",
                shown: &|_: Option<&str>| {},
            };
            for resource in [Resource::GraphWrite, Resource::Azure, Resource::Foundry, Resource::Exchange] {
                if let Err(error) = crate::ensure_access(&state, &id, resource, &|message: &str| eprintln!("{message}"), &ask).await {
                    println!("NOTE {error}");
                }
            }
            if args.flag("remember") {
                save_rotated(&state, &id).await?;
            }
            // As in the window: say so when the account is not an active Global Administrator.
            let warning = {
                let mut guard = state.session.lock().await;
                match guard.as_mut() {
                    Some(session) => match session.auth.access_token(Resource::Graph).await {
                        Ok(token) => readiness::admin_role_warning(&state.client, &token, &session.info).await,
                        Err(_) => None,
                    },
                    None => None,
                }
            };
            if let Some(warning) = warning {
                println!("NOTE {warning}");
                summary["roleWarning"] = json!(warning);
            }
            // One tenant, one lab: this computer may continue the lab another one made.
            if let Some(notice) = crate::continue_tenant_lab(&state, &id).await? {
                let now = if notice.continued { notice.tenant_lab.clone() } else { id.clone() };
                println!("{} {}", if notice.continued { "CONTINUED" } else { "NOTE" }, notice.message);
                if notice.continued {
                    println!("LAB {now} (use --lab {now} from now on)");
                }
                summary["labId"] = json!(now);
                summary["notice"] = serde_json::to_value(&notice).unwrap_or_default();
            }
            print(&summary);
        }
        "stop" => {
            let id = lab_id()?;
            let Some(held) = crate::lablock::held_in(&crate::profiles::data_dir().join("locks"), &id) else {
                return Err(format!("Nothing is running on lab {id}."));
            };
            // Only Hydrate stops part-way, as in the window: a cleanup finishes what it started.
            if held.kind != "hydrate" {
                return Err(format!("{} cannot be stopped part-way: it finishes what it started. Wait for it to end.", held.label));
            }
            crate::engine::stop::request(&id)?;
            crate::activitylog::write(&id, "decision", "", "Stop asked for from the command line; the run stops after the change under way.");
            println!("STOPPING {id}: the run stops after the change under way.");
        }
        "forget-sign-in" => {
            forget_refresh(&lab_id()?)?;
            println!("Stored sign-in removed.");
        }
        "subscriptions" => print(&serde_json::to_value(subscriptions(&state).await?).unwrap_or_default()),
        "subscription" => {
            let id = lab_id()?;
            let wanted = args.require("id")?;
            let sub = subscriptions(&state)
                .await?
                .into_iter()
                .find(|s| s.id.eq_ignore_ascii_case(wanted) && s.state.eq_ignore_ascii_case("Enabled"))
                .ok_or("That subscription is not an enabled subscription in the signed-in tenant.")?;
            let mut profile = state.profiles.get(&id)?;
            // Same guard as the window: a lab's resources live in one subscription.
            if !state.journal.open_entries(&id)?.is_empty() && !profile.subscription_id.is_empty() && !profile.subscription_id.eq_ignore_ascii_case(&sub.id) {
                return Err("This lab already has resources in another subscription. Dehydrate it before switching.".into());
            }
            profile.subscription_id = sub.id;
            profile.subscription_name = sub.display_name;
            print(&serde_json::to_value(state.profiles.upsert(profile)?).unwrap_or_default());
        }
        "options" => {
            let id = lab_id()?;
            let mut profile = state.profiles.get(&id)?;
            let new_lab = profile.options.is_none();
            let mut options = profile.options.clone().unwrap_or_else(|| crate::new_lab_options(None));
            if args.flag("no-vm") {
                options.include_vm = false;
            }
            match args.value("vm") {
                Some("on") => options.include_vm = true,
                Some("off") => options.include_vm = false,
                Some(_) => return Err("--vm must be on or off.".into()),
                None => {}
            }
            if let Some(size) = args.value("vm-size") {
                options.vm_size = size.trim().to_owned();
            }
            if let Some(time) = args.value("shutdown") {
                // 1900 or 19:00.
                options.shutdown_time = time.trim().replace(':', "");
            }
            if let Some(zone) = args.value("time-zone") {
                let local = crate::timezone::local();
                options.time_zone = match crate::timezone::known(zone) {
                    Some(id) => id.to_owned(),
                    None if local.as_deref().is_some_and(|l| l.eq_ignore_ascii_case(zone.trim())) => local.unwrap_or_default(),
                    None => return Err(format!("Unknown time zone {zone}. Run time-zones for the IDs, for example --time-zone \"Pacific Standard Time\".")),
                };
            }
            if options.include_vm && options.time_zone.is_empty() {
                return Err("The app could not tell this computer's time zone. Add --time-zone with the zone for the VM's daily shutdown (run time-zones for the IDs).".into());
            }
            if let Some(p) = args.value("personas") {
                options.personas = p.split(',').map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect();
            }
            if let Some(l) = args.value("license") {
                options.license_sku_id = if l == "none" { String::new() } else { l.to_owned() };
            }
            if let Some(b) = args.value("budget") {
                options.budget_usd = b.parse().map_err(|_| "--budget must be a number.")?;
            }
            if let Some(r) = args.value("region") {
                options.region = r.to_owned();
            }
            match args.value("desktop") {
                Some("single") => options.single_session = true,
                Some("multi") => options.single_session = false,
                Some(_) => return Err("--desktop must be single or multi.".into()),
                None => {}
            }
            match args.value("mcp") {
                Some("on") => options.mcp_gateway = true,
                Some("off") => options.mcp_gateway = false,
                Some(_) => return Err("--mcp must be on or off.".into()),
                None => {}
            }
            match args.value("agents") {
                Some("on") => options.vm_agents = true,
                Some("off") => options.vm_agents = false,
                Some(_) => return Err("--agents must be on or off.".into()),
                None => {}
            }
            match args.value("agent-share") {
                Some("me") => options.agent_org_share = false,
                Some("org") => options.agent_org_share = true,
                Some(_) => return Err("--agent-share must be me or org.".into()),
                None => {}
            }
            match args.value("scenarios") {
                Some("on") => options.perception_scenarios = true,
                Some("off") => options.perception_scenarios = false,
                Some(_) => return Err("--scenarios must be on or off.".into()),
                None => {}
            }
            match args.value("juice") {
                Some("on") => options.juice_shop = true,
                Some("off") => options.juice_shop = false,
                Some(_) => return Err("--juice must be on or off.".into()),
                None => {}
            }
            // An empty value clears the field.
            if let Some(d) = args.value("juice-domain") {
                options.juice_domain = d.trim().trim_end_matches('.').to_ascii_lowercase();
            }
            if let Some(h) = args.value("juice-host") {
                options.juice_host = h.trim().to_ascii_lowercase();
            }
            if let Some(t) = args.value("juice-token") {
                options.juice_token = t.trim().to_owned();
            }
            // The sample users who may lend their license: the ones listed,
            // none, or (auto) those licenses --lenders suggests.
            let mut borrow_note = None;
            if let Some(b) = args.value("borrow") {
                options.license_lenders = match b.trim() {
                    "" | "none" => vec![],
                    "auto" => {
                        resume(&state, &id).await?;
                        let plan = crate::license_plan_for(&state, &id, Some(options.clone())).await;
                        save_rotated(&state, &id).await?;
                        let plan = plan?;
                        if !plan.problem.is_empty() {
                            return Err(plan.problem);
                        }
                        if plan.short > 0 && plan.chosen.len() < plan.short {
                            return Err(engine::licenses::shortage(&plan));
                        }
                        let names: Vec<String> = plan.chosen.iter().filter_map(|c| plan.lenders.iter().find(|l| &l.id == c)).map(|l| format!("{} ({})", l.display_name, l.upn)).collect();
                        borrow_note = Some(if names.is_empty() {
                            format!("No license needs borrowing: {} {} license(s) are free for {} lab user(s).", plan.free.unwrap_or(0), plan.name, plan.need.len())
                        } else {
                            format!("The lab borrows the {} license of {}. Dehydrate gives them back. {}", plan.name, names.join(", "), engine::licenses::MAILBOX_NOTE)
                        });
                        plan.chosen
                    }
                    list => list.split(',').map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect(),
                };
            }
            // A new lab gets the license the window would pick: the tenant's
            // E7 (else E5, else Agent 365) license, read with the remembered sign-in.
            let mut license_note = None;
            if new_lab && args.value("license").is_none() {
                let skus = match resume(&state, &id).await {
                    Ok(()) => {
                        let list = crate::license_skus(&state, &id).await;
                        save_rotated(&state, &id).await?;
                        list
                    }
                    Err(e) => Err(e),
                };
                match skus.as_ref().map(|list| list.iter().find(|sku| sku.recommended)) {
                    Ok(Some(sku)) => {
                        options.license_sku_id = sku.sku_id.clone();
                        license_note = Some(format!("Lab users get {} ({} free). --license none assigns no license.", sku.sku_part_number, sku.available));
                    }
                    Ok(None) => license_note = Some("The tenant has no E7, E5 or Agent 365 license, so no license is assigned. Run licenses, then options --license <skuId> to choose one.".into()),
                    Err(e) => license_note = Some(format!("No license is assigned: the app could not read the tenant's licenses ({e}). Run licenses, then options --license <skuId>.")),
                }
            }
            crate::validate_options(&options)?;
            let zone = (options.time_zone.clone(), options.shutdown_time.clone(), options.include_vm);
            profile.options = Some(options);
            print(&serde_json::to_value(state.profiles.upsert(profile)?).unwrap_or_default());
            if let Some(note) = license_note {
                println!("NOTE {note}");
            }
            if let Some(note) = borrow_note {
                println!("NOTE {note}");
            }
            if new_lab && zone.2 && args.value("time-zone").is_none() {
                println!("NOTE The VM switches itself off every day at {}:{} {}. Change it with --shutdown HHMM and --time-zone <ID>.", &zone.1[..2], &zone.1[2..], zone.0);
            }
        }
        "plan" => {
            let id = lab_id()?;
            let ctx = crate::lab_context(&state, &id).await?;
            let api = crate::engine_api(&state, &id, true);
            let plan = engine::plan(&ctx, &api, &state.journal, &engine::steps::catalog()).await?;
            print(&serde_json::to_value(&plan).unwrap_or_default());
            for line in engine::change_summary(&plan) {
                println!("{line}");
            }
        }
        "hydrate" => {
            let id = lab_id()?;
            let _lock = crate::lablock::acquire(&id, &format!("Hydrating lab {id}"))?;
            // An old stop request must not stop this run.
            engine::stop::clear(&id);
            let ctx = crate::lab_context(&state, &id).await?;
            // Stop ends this run's waits too.
            let api = crate::engine_api(&state, &id, true).stoppable();
            let only: Vec<String> = args.value("only").map(step_list).unwrap_or_default();
            // Same rule as the window: show what starts billing and ask first.
            let plan = engine::plan(&ctx, &api, &state.journal, &engine::steps::catalog()).await?;
            let costed = engine::remaining_cost(&plan, &only);
            if !costed.is_empty() && !args.flag("yes") {
                let total: u32 = costed.iter().map(|(_, usd)| usd).sum();
                for (title, usd) in &costed {
                    println!("COST {title}: about US${usd} a month");
                }
                return Err(format!("This run starts about US${total} a month in Azure charges. Run again with --yes to go ahead."));
            }
            let mark = crate::mark_run(&state, &id, "Hydrate").await?;
            let result = engine::hydrate(&ctx, &api, &state.journal, &engine::steps::catalog(), &only, |u: StepUpdate| {
                crate::activitylog::write(&id, "step", &u.step_id, &format!("{:?}: {}", u.state, u.message));
                println!("STEP {} {:?}: {}", u.step_id, u.state, u.message);
            })
            .await;
            mark.end().await;
            save_rotated(&state, &id).await?;
            print(&steps_json(&state, &id)?);
            let yours = turns(&state.journal.steps(&id)?, &only, !args.flag(SUMMARY_LATER));
            result.inspect_err(|e| crate::activitylog::write(&id, "error", "", &format!("Stopped: {e}")))?;
            // Nothing failed but steps wait for you: exit 3, as with --until-ready.
            if !yours.is_empty() {
                return Err(format!("Waiting for you on: {}", yours.join(", ")));
            }
        }
        "confirm" => {
            let id = lab_id()?;
            let _lock = crate::lablock::acquire(&id, &format!("Confirming a step of lab {id}"))?;
            let step_id = args.require("step")?;
            let ctx = crate::lab_context(&state, &id).await?;
            let api = crate::engine_api(&state, &id, true);
            let catalog = engine::steps::catalog();
            let step = catalog.iter().find(|s| s.info().id == step_id).ok_or("Unknown step.")?;
            let done = !args.flag("check-only");
            let ok = engine::confirm_guided(&ctx, &api, &state.journal, step.as_ref(), done).await?;
            if !ok {
                let message = state.journal.steps(&id)?.into_iter().find(|r| r.step_id == step_id).map(|r| r.message).unwrap_or_default();
                return Err(format!("Not confirmed yet: {message}"));
            }
            println!("CONFIRMED {step_id}");
        }
        "check-edr-api" => {
            // Creates an unassigned EDR policy by API, reads it back, deletes it.
            let id = lab_id()?;
            let api = crate::engine_api(&state, &id, true);
            let base = format!("{}/beta/deviceManagement/configurationPolicies", crate::api::GRAPH);
            let body = engine::steps::edr_policy_body(&format!("E7 Lab {id} EDR onboarding (api check)"));
            let created = crate::api::Api::call(&api, crate::api::Method::Post, &base, Some(body)).await.map_err(|e| e.to_string())?;
            let pid = created.get("id").and_then(Value::as_str).unwrap_or_default().to_owned();
            let settings = crate::api::Api::get(&api, &format!("{base}/{pid}/settings")).await.map_err(|e| e.to_string())?;
            let state_of_secret = settings.to_string().contains("encryptedValueToken");
            crate::api::Api::delete(&api, &format!("{base}/{pid}")).await.map_err(|e| e.to_string())?;
            print(&json!({ "created": pid, "connectorSecretStoredEncrypted": state_of_secret, "deleted": true }));
        }
        "get" => {
            // Read-only diagnostics: GET a Graph or ARM URL with the lab's read
            // token, or with --write the token the lab steps apply with.
            let id = lab_id()?;
            let url = args.require("url")?;
            let api = crate::engine_api(&state, &id, args.flag("write"));
            let response = crate::api::Api::send(&api, crate::api::Method::Get, url, None).await.map_err(|e| e.to_string())?;
            print(&json!({ "status": response.status, "body": response.body }));
        }
        "other-labs" => {
            let id = lab_id()?;
            let ctx = crate::lab_context(&state, &id).await?;
            if let Some(other) = args.value("remove-lab") {
                if !args.flag("yes") {
                    return Err(format!("This deletes the objects of lab {other}. Pass --yes."));
                }
                let api: std::sync::Arc<dyn crate::api::Api> = std::sync::Arc::new(crate::engine_api(&state, &id, true));
                let saved: Vec<String> = state.profiles.load()?.into_iter().map(|p| p.lab_id).collect();
                let forgotten = state.profiles.forgotten_lab(other).map(|p| p.tenant_id);
                let report = crate::remove_other(&ctx, api, &state.journal, &saved, forgotten.as_deref(), other, |m| {
                    crate::activitylog::write(&id, "sweep", "", &m);
                    println!("SWEEP {m}")
                })
                .await?;
                if crate::engine::not_removed(&report) == 0 && state.journal.open_entries(&other.to_ascii_lowercase())?.is_empty() {
                    state.profiles.drop_forgotten(other)?;
                }
                for label in &report.removed {
                    println!("REMOVED {label}");
                }
                // The verdict last, worded as the window words it; exit 1 when anything is left.
                let value = serde_json::to_value(report).unwrap_or_default();
                print(&value);
                headlines("remove-lab", &value)?;
            } else {
                let api = crate::engine_api(&state, &id, false);
                let found = crate::tenantlab::others(&api, &id, &ctx.default_domain).await;
                for lab in &found.labs {
                    println!("OTHER LAB {}{}: {}", lab.lab_id, if lab.running.is_some() { " (in use)" } else { "" }, lab.seen.join("; "));
                }
                for why in &found.unchecked {
                    println!("COULD NOT CHECK {why}");
                }
                if found.labs.is_empty() && found.unchecked.is_empty() {
                    println!("NO OTHER LABS");
                }
                print(&serde_json::to_value(found).unwrap_or_default());
            }
        }
        "permissions" => {
            // Permissions added in later versions that this tenant's lab app lacks.
            let id = lab_id()?;
            crate::signed_in(&state, &id).await?;
            let gaps = crate::lab_app_gaps(&state).await;
            for gap in &gaps {
                println!("MISSING {gap}");
            }
            if gaps.is_empty() {
                println!("LAB APP PERMISSIONS OK");
            }
            print(&json!(gaps));
        }
        "status" => {
            let id = lab_id()?;
            let outputs: serde_json::Map<String, Value> = state.journal.outputs(&id)?.into_iter().map(|(k, v)| (k, Value::String(v))).collect();
            print(&json!({
                "appVersion": env!("CARGO_PKG_VERSION"),
                "running": crate::lablock::holder(&id),
                "profile": state.profiles.get(&id)?,
                "steps": steps_json(&state, &id)?,
                "openEntries": state.journal.open_entries(&id)?,
                "outputs": outputs,
            }));
        }
        "sweep" => {
            let id = lab_id()?;
            let remove = args.flag("remove");
            if remove && !args.flag("yes") {
                return Err("Removing leftovers deletes them. Pass --remove --yes.".into());
            }
            let _lock = crate::lablock::acquire(&id, &if remove { format!("Removing leftovers of lab {id}") } else { format!("Looking for leftovers of lab {id}") })?;
            let ctx = crate::lab_context(&state, &id).await?;
            let api = crate::engine_api(&state, &id, true);
            // Refused while another computer runs the lab (see the window's sweep).
            let mark = if remove { Some(crate::mark_run(&state, &id, "Remove leftovers").await?) } else { None };
            let mut findings = match crate::engine::sweep::find(&ctx, &api, &state.journal).await {
                Ok(findings) => findings,
                Err(e) => {
                    if let Some(mark) = mark {
                        mark.end().await;
                    }
                    return Err(e);
                }
            };
            crate::hold_live_lab(&state, &id, &mut findings)?;
            crate::activitylog::write(&id, "sweep", "", &format!("Found {} leftover(s)", findings.leftovers.len()));
            let mut value = json!({ "leftovers": findings.leftovers, "unchecked": findings.unchecked });
            if remove && !findings.leftovers.is_empty() {
                let report = crate::engine::sweep::remove(&api, &id, &findings.leftovers, "the same command again", |m| {
                    crate::activitylog::write(&id, "sweep", "", &m);
                    println!("UNDO {m}");
                })
                .await;
                value["report"] = serde_json::to_value(&report).unwrap_or_default();
            }
            if let Some(mark) = mark {
                mark.end().await;
            }
            print(&value);
            headlines("sweep", &value)?;
        }
        "dehydrate-preview" => print(&serde_json::to_value(engine::dehydrate_preview(&state.journal, &lab_id()?)?).unwrap_or_default()),
        "operation" => print(&json!({ "running": crate::lablock::holder(&lab_id()?) })),
        "forget-lab" => {
            let id = lab_id()?;
            let _lock = crate::lablock::acquire(&id, &format!("Forgetting lab {id} on this computer"))?;
            let message = crate::forget_here(&state, &id).await?;
            println!("FORGOTTEN {id}");
            println!("NOTE {message}");
        }
        "access-pass" => {
            let id = lab_id()?;
            let alias = args.require("alias")?;
            let user_id = state.journal.output(&id, &format!("user:{alias}"))?.ok_or("That persona has not been created yet.")?;
            let api = crate::engine_api(&state, &id, true);
            let tap = engine::steps::issue_access_pass(&api, &user_id).await?;
            let pass = tap.as_str();
            if args.flag("copy") {
                // Copied, never printed or logged, and cleared after a minute.
                crate::secretclip::copy(pass)?;
                println!("COPIED the access pass for {alias}. It is cleared from the clipboard in {} seconds (or at once with Ctrl+C); keep this window open until then.", crate::secretclip::CLEAR_AFTER.as_secs());
                tokio::select! {
                    _ = tokio::time::sleep(crate::secretclip::CLEAR_AFTER) => {}
                    _ = tokio::signal::ctrl_c() => {}
                }
                if crate::secretclip::clear_if_unchanged(pass) {
                    println!("CLEARED");
                } else {
                    return Err("Could not clear the clipboard: copy something else over the access pass now.".into());
                }
            } else {
                // Shown here once; never written to the log.
                println!("{pass}");
            }
        }
        "vm" => {
            let id = lab_id()?;
            let verb = match args.require("action")? {
                "start" => "start",
                "deallocate" => "deallocate",
                _ => return Err("--action is start or deallocate.".into()),
            };
            let _lock = crate::lablock::acquire(&id, &format!("Changing the power of lab {id}'s VM"))?;
            let ctx = crate::lab_context(&state, &id).await?;
            let api = crate::engine_api(&state, &id, false);
            let vm_name = engine::steps::lab_vm_name(&api, &ctx, &state.journal).await?;
            crate::api::Api::call(&api, crate::api::Method::Post, &format!("{}/providers/Microsoft.Compute/virtualMachines/{vm_name}/{verb}?api-version=2024-03-01", ctx.rg_url()), None)
                .await
                .map_err(|e| crate::vm_power_error(e, &vm_name))?;
            println!("{}", if verb == "start" { "Starting the VM. It takes a few minutes." } else { "Deallocating the VM. Compute charges stop once it shows Stopped (deallocated)." });
        }
        "vm-access" => {
            let id = lab_id()?;
            let ctx = crate::lab_context(&state, &id).await?;
            let api = crate::engine_api(&state, &id, false);
            let vm_name = engine::steps::lab_vm_name(&api, &ctx, &state.journal).await?;
            print(&serde_json::to_value(engine::steps::desktop_access(&api, &ctx, &vm_name).await?).unwrap_or_default());
        }
        "tenant-wide" => {
            let id = lab_id()?;
            // With a remembered sign-in, the grants this lab gave on another
            // computer are recorded first, as the window does, so the list
            // is the one dehydrate --undo-all acts on.
            match resume(&state, &id).await {
                Ok(()) => {
                    match crate::lab_context(&state, &id).await {
                        Ok(ctx) => {
                            let api = crate::engine_api(&state, &id, true);
                            match engine::adopt_lab_grants(&ctx, &api, &state.journal).await {
                                Ok(0) => {}
                                Ok(n) => println!("NOTE {n} grant(s) this lab made on another computer are now on this computer's record."),
                                Err(e) => println!("WARN Not every grant this lab made on another computer could be checked: {e}"),
                            }
                        }
                        Err(e) => println!("NOTE {e} Grants this lab made on another computer may be missing from this list."),
                    }
                    save_rotated(&state, &id).await?;
                }
                Err(e) => println!("NOTE Not signed in ({e}), so grants this lab made on another computer may be missing from this list."),
            }
            let items = engine::tenant_wide_items(&state.journal, &id, &engine::steps::catalog())?;
            for item in &items {
                tenant_wide_line(item);
            }
            print(&serde_json::to_value(items).unwrap_or_default());
        }
        "steps" => print(&serde_json::to_value(crate::step_catalog()).unwrap_or_default()),
        "juice-dns" => {
            // The Juice Shop DNS records the window lists with Copy buttons,
            // with what public DNS shows for each; --wait checks every 20
            // seconds until the required ones are there.
            let id = lab_id()?;
            let ctx = crate::lab_context(&state, &id).await?;
            let api = crate::engine_api(&state, &id, true);
            let step = engine::StepCtx { lab: &ctx, api: &api, journal: &state.journal, step_id: "juice-dns" };
            loop {
                let records = engine::juice::current_records(&step).await?;
                if records.is_empty() {
                    println!("No Juice Shop host name in Lab options. Set one: options --juice on --juice-domain <your domain> --juice-host <name>.");
                    break;
                }
                for line in juice_lines(&records) {
                    println!("{line}");
                }
                if records.iter().filter(|r| r.required).all(|r| r.status == engine::juice::RecordStatus::Found) {
                    println!("READY: the required records are there. Continue hydrating (hydrate --yes, or retry --step juice-domain) connects the host name and gets its certificate, usually 5 to 15 minutes; the host name opens in a browser only once that step is done.");
                    break;
                }
                if !args.flag("wait") {
                    return Err("Waiting for you on: juice-dns".into());
                }
                tokio::time::sleep(std::time::Duration::from_secs(20)).await;
            }
        }
        "queries" => {
            // The advanced hunting queries the window shows with a Copy
            // button, as plain text to paste into Defender.
            let id = lab_id()?;
            let include_vm = state.profiles.get(&id)?.options.map(|o| o.include_vm).unwrap_or(true);
            let vms = if include_vm { Some(engine::hunting::LabVms::of(&state.journal, &id)?) } else { None };
            print_queries(args.value("step"), vms.as_ref())?;
        }
        "personas" => print(&serde_json::to_value(crate::persona_catalog()).unwrap_or_default()),
        // The Windows IDs --time-zone takes, as the window's Time zone list shows them.
        "time-zones" => {
            for zone in crate::timezone::list() {
                println!("ZONE {:<34} {}", zone.id, zone.label);
            }
        }
        "agent-chat" => {
            // One message; --conversation <id> from the last answer goes on with it.
            let id = lab_id()?;
            let reply = crate::agent_chat_for(&state, &id, args.value("conversation"), args.require("message")?).await;
            save_rotated(&state, &id).await?;
            for line in agent_lines(&reply?) {
                println!("{line}");
            }
        }
        "scenarios" => {
            let id = lab_id()?;
            let view = crate::scenario_view_for(&state, &id)?;
            print(&serde_json::to_value(&view).unwrap_or_default());
            for line in engine::scenarios::view_lines(&view) {
                println!("{line}");
            }
        }
        "perception-cost" => {
            let id = lab_id()?;
            let cost = crate::perception_cost_for(&state, &id).await;
            save_rotated(&state, &id).await?;
            for line in engine::perception_cost::cost_lines(&cost?) {
                println!("{line}");
            }
        }
        "licenses" if args.flag("lenders") => {
            let id = lab_id()?;
            let plan = crate::license_plan_for(&state, &id, None).await;
            save_rotated(&state, &id).await?;
            let plan = plan?;
            print(&serde_json::to_value(&plan).unwrap_or_default());
            for line in borrow_lines(&plan) {
                println!("{line}");
            }
        }
        "licenses" => {
            let id = lab_id()?;
            let list = crate::license_skus(&state, &id).await?;
            save_rotated(&state, &id).await?;
            print(&serde_json::to_value(list).unwrap_or_default());
        }
        "open" => crate::open_external(args.require("url")?.to_owned())?,
        "diagnostics" => {
            // Without --lab: this computer's check, install and update logs.
            let id = lab.clone().unwrap_or_default();
            let path = crate::diagnostics::save(&state.journal, &state.profiles, &id, None)?;
            println!("Saved {}", path.display());
        }
        "log" => {
            // The lab's activity log, as the app window shows it; --follow
            // keeps printing new lines until stopped.
            let id = lab_id()?;
            let since: Option<i64> = args.value("since").map(|m| m.trim_end_matches('m').parse().map_err(|_| "--since takes minutes, such as 30m.")).transpose()?;
            let print_line = |v: &Value| println!("{} {:<9} {:<22} {}", v["t"].as_str().unwrap_or(""), v["kind"].as_str().unwrap_or(""), v["step"].as_str().unwrap_or(""), v["text"].as_str().unwrap_or(""));
            let lines = crate::activitylog::read(&id, since);
            lines.iter().for_each(print_line);
            if args.flag("follow") {
                let mut seen = crate::activitylog::read(&id, None).len();
                loop {
                    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                    let all = crate::activitylog::read(&id, None);
                    // A rotated file starts again from zero.
                    if all.len() < seen {
                        seen = 0;
                    }
                    all.iter().skip(seen).for_each(print_line);
                    seen = all.len();
                }
            }
        }
        "dehydrate" => {
            if !args.flag("yes") {
                return Err("Dehydrate deletes the lab's resources. Pass --yes.".into());
            }
            let id = lab_id()?;
            let ctx = crate::lab_context(&state, &id).await?;
            let api = crate::engine_api(&state, &id, true);
            // Roles this lab gave on another computer are recorded here before
            // the tenant-wide choice, so they are listed and chosen like the rest.
            let offered = engine::tenant_wide_entries(&state.journal, &id)?;
            let unchecked = match engine::adopt_lab_grants(&ctx, &api, &state.journal).await {
                Ok(0) => None,
                Ok(n) => {
                    println!("NOTE {n} grant(s) this lab made on another computer are now on this computer's record.");
                    None
                }
                Err(e) => {
                    println!("WARN Not every grant this lab made on another computer could be checked: {e}");
                    Some(e)
                }
            };
            let items = engine::tenant_wide_items(&state.journal, &id, &engine::steps::catalog())?;
            // Found only now, so never listed: a choice made before cannot cover it.
            let unasked = engine::unasked(&state.journal, &id, &offered)?;
            if !unasked.is_empty() && (args.flag("undo-all") || args.value("undo-tenant-wide").is_some()) {
                for item in &items {
                    tenant_wide_line(item);
                }
                return Err(format!("Dehydrate found tenant-wide changes this lab made on another computer: {}. Nothing was removed. They are listed above: run dehydrate again with your choice.", unasked.join("; ")));
            }
            let keep = engine::kept_steps(&items, Some(&tenant_choice(&args, &items)?));
            let _lock = crate::lablock::acquire(&id, &format!("Dehydrating lab {id}"))?;
            for gap in crate::lab_app_gaps(&state).await {
                crate::activitylog::write(&id, "undo", "", &gap);
                println!("WARN {gap}");
            }
            let mark = crate::mark_run(&state, &id, "Dehydrate").await?;
            let progress = |m: String| {
                crate::activitylog::write(&id, "undo", "", &m);
                println!("UNDO {m}")
            };
            let report = crate::dehydrate_everything(&ctx, &api, &state.journal, &keep, progress).await;
            mark.end().await;
            save_rotated(&state, &id).await?;
            let mut report = report.inspect_err(|e| crate::activitylog::write(&id, "error", "", &format!("Stopped: {e}")))?;
            if let Some(e) = &unchecked {
                report.residuals.push(engine::unchecked_grants(e));
            }
            crate::nothing_billable_left(&ctx, &api, &state.journal, &mut report, false).await;
            state.journal.set_output(&id, engine::NOT_REMOVED_KEY, &engine::not_removed(&report).to_string())?;
            let value = serde_json::to_value(report).unwrap_or_default();
            print(&value);
            headlines("dehydrate", &value)?;
        }
        "billable" => {
            let id = lab_id()?;
            let users = state.journal.outputs(&id)?.into_iter().filter(|(k, _)| k.starts_with("user:")).count();
            print(&serde_json::to_value(engine::billable_preview(&state.journal, &id, &engine::steps::catalog(), users)?).unwrap_or_default());
        }
        "remove-billable" => {
            if !args.flag("yes") {
                return Err("This deletes the lab's billable Azure resources. Pass --yes.".into());
            }
            let id = lab_id()?;
            let _lock = crate::lablock::acquire(&id, &format!("Removing billable resources of lab {id}"))?;
            let ctx = crate::lab_context(&state, &id).await?;
            let api = crate::engine_api(&state, &id, true);
            let users: Vec<String> = if args.flag("keep-licenses") {
                vec![]
            } else {
                state.journal.outputs(&id)?.into_iter().filter(|(k, _)| k.starts_with("user:")).map(|(_, v)| v).collect()
            };
            let mark = crate::mark_run(&state, &id, "Save cost").await?;
            // What this lab turned on from another computer: recorded here first.
            let unchecked = engine::adopt_lab_grants(&ctx, &api, &state.journal).await.err();
            let report = engine::remove_billable(&ctx, &api, &state.journal, &users, |m| {
                crate::activitylog::write(&id, "undo", "", &m);
                println!("UNDO {m}")
            }).await;
            mark.end().await;
            save_rotated(&state, &id).await?;
            let mut report = report.inspect_err(|e| crate::activitylog::write(&id, "error", "", &format!("Stopped: {e}")))?;
            if let Some(e) = unchecked {
                report.residuals.push(engine::unchecked_billing(&e));
            }
            crate::nothing_billable_left(&ctx, &api, &state.journal, &mut report, args.flag("keep-licenses")).await;
            let value = serde_json::to_value(report).unwrap_or_default();
            print(&value);
            headlines("remove-billable", &value)?;
        }
        "grants-checked" => {
            let id = lab_id()?;
            state.journal.delete_output(&id, engine::journal::GRANTS_TO_CHECK)?;
            crate::activitylog::write(&id, "undo", "", "You checked the grants Dehydrate could not check: it no longer asks about them.");
            println!("NOTED: Dehydrate no longer asks about the grants it could not check for lab {id}.");
        }
        "remove-setup" if args.flag("check-only") => {
            let id = lab_id()?;
            if let Some(why) = engine::setup_removal_blocker(&state.journal, &id)? {
                println!("NOT YET: {why}");
                return Ok(());
            }
            // What still bills is read from Azure, with the remembered sign-in.
            if load_refresh(&id)?.is_none() {
                println!("READY: nothing of lab {id} is left on this computer's record apart from tenant-wide changes you kept. remove-setup also checks that nothing of the lab still bills.");
                return Ok(());
            }
            resume(&state, &id).await?;
            let billing = crate::refuse_if_billing(&state, &id).await;
            save_rotated(&state, &id).await?;
            match billing {
                Err(why) => println!("NOT YET: {why}"),
                Ok(()) => println!("READY: nothing of lab {id} is left on this computer's record apart from tenant-wide changes you kept, and nothing of it still bills. Run remove-setup to remove the tenant setup."),
            }
        }
        "remove-setup" => {
            let id = lab_id()?;
            let _lock = crate::lablock::acquire(&id, &format!("Removing the tenant setup of lab {id}"))?;
            if let Some(why) = engine::setup_removal_blocker(&state.journal, &id)? {
                return Err(why);
            }
            resume(&state, &id).await?;
            crate::refuse_if_not_clean(&state.journal, &id)?;
            crate::refuse_if_billing(&state, &id).await?;
            let profile = state.profiles.get(&id)?;
            let mut kept = String::new();
            if !profile.client_id.is_empty() {
                kept = bootstrap::run(&profile.tenant, &[], Some(&profile.client_id), None, &CancellationToken::new(), |step| eprintln!("SETUP: {step}")).await?.kept;
            }
            forget_refresh(&id)?;
            // As in the window: the lab leaves this PC with its setup.
            crate::drop_after_setup_removal(&state, &id)?;
            if kept.is_empty() {
                println!("Tenant setup removed.");
            } else {
                println!("KEPT {kept}");
            }
            println!("FORGOTTEN {id}");
        }
        other => return Err(format!("Unknown command {other}.")),
    }
    Ok(())
}

/// Every command name `run` answers, aliases included.
pub(crate) const COMMANDS: &[&str] = &[
    "access-pass", "add-lab", "agent-chat", "billable", "browser-profile", "check", "check-edr-api", "confirm", "cost", "dehydrate", "dehydrate-preview",
    "diagnostics", "forget-lab", "forget-sign-in", "forget-sign-ins", "get", "grants-checked", "hydrate", "juice-dns", "labs", "language", "licenses", "log",
    "open", "operation", "options", "other-labs", "perception-cost", "permissions", "personas", "plan", "portal", "prereqs", "queries", "readiness",
    "scenario-reset", "scenario-signals", "scenarios",
    "remove-billable", "remove-setup", "retry", "save-cost", "session", "setup", "sign-in", "status", "steps", "stop", "subscription",
    "subscriptions", "sweep", "tenant-wide", "time-zones", "update", "vm", "vm-access",
];

fn usage() {
    eprintln!("Every app action has a command (all but labs/language/add-lab/steps/personas/time-zones take --lab <id>):");
    for (action, command) in PARITY {
        eprintln!("  {command:<70} {}", action.replace('_', " "));
    }
    eprintln!("Also: prereqs [--check-only] [--only <item>] [--skip-powershell] (PowerShell 7, modules, network), update [--check-only] [--auto on|off], hydrate --yes --until-ready, hydrate --yes --only <step,step> (just those steps), retry [--step <step>], log [--since 30m] [--follow], queries [--step <step>], juice-dns [--wait], get --url [--write], check-edr-api, sign-in --remember.");
    eprintln!("While the app is open, these run through its window (you see them there); --local runs here instead.");
}

/// Usage mistakes found before anything signs in or runs: an unknown
/// command, or a step id that is not one of the app's steps.
fn check_usage(args: &Args) -> Result<(), String> {
    if !COMMANDS.contains(&args.command.as_str()) {
        return Err(format!("Unknown command {}.", args.command));
    }
    for key in ["only", "step"] {
        // prereqs --only takes a row of the computer check, which names an unknown one itself.
        if key == "only" && args.command == "prereqs" {
            continue;
        }
        if let Some(list) = args.value(key) {
            let ids = step_list(list);
            if ids.is_empty() {
                return Err(format!("Missing --{key} value: give a step id. See `steps`."));
            }
            let catalog: Vec<&str> = crate::step_catalog().into_iter().map(|s| s.id).collect();
            if let Some(unknown) = ids.iter().find(|id| !catalog.contains(&id.as_str())) {
                return Err(format!("Unknown step {unknown}. See `steps`."));
            }
        }
    }
    Ok(())
}

/// A comma-separated step list, trimmed, without empty items.
fn step_list(list: &str) -> Vec<String> {
    list.split(',').map(str::trim).filter(|id| !id.is_empty()).map(str::to_owned).collect()
}

/// Entry point for `e7-lab-hydrator cli ...`. Returns the process exit code.
pub fn main(args: Vec<String>) -> i32 {
    if args.first().is_some_and(|a| matches!(a.as_str(), "help" | "--help" | "-h" | "/?")) {
        usage();
        return 0;
    }
    let parsed = match parse_args(&args).and_then(|parsed| check_usage(&parsed).map(|()| parsed)) {
        Ok(parsed) => parsed,
        Err(error) => {
            eprintln!("ERROR: {error}");
            usage();
            return 2;
        }
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(_) => {
            eprintln!("ERROR: could not start the async runtime.");
            return 1;
        }
    };
    crate::install_panic_log();
    match runtime.block_on(run(parsed)) {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("ERROR: {error}");
            exit_code(&error)
        }
    }
}

/// One line per Juice Shop DNS record: its status, type, name and value,
/// then what to do.
fn juice_lines(records: &[engine::juice::DnsRecord]) -> Vec<String> {
    records
        .iter()
        .map(|r| {
            let status = serde_json::to_value(r.status).ok().and_then(|v| v.as_str().map(str::to_ascii_uppercase)).unwrap_or_default();
            let value = if r.value.is_empty() { "(not known yet)" } else { r.value.as_str() };
            format!("{status:<9} {:<5} {:<32} {value}  {}{}", r.kind, r.name, if r.required { "" } else { "(optional) " }, r.note)
        })
        .collect()
}

/// Prints each step's advanced hunting queries: a QUERY line with the step
/// and title, what it is for, then the query and a blank line.
fn print_queries(step: Option<&str>, vms: Option<&engine::hunting::LabVms>) -> Result<(), String> {
    let steps: Vec<&'static str> = match step {
        Some(step) => vec![crate::step_catalog().into_iter().find(|s| s.id == step).ok_or_else(|| format!("Unknown step {step}. See `steps`."))?.id],
        None => crate::step_catalog().into_iter().map(|s| s.id).collect(),
    };
    let mut any = false;
    for id in steps {
        for query in engine::hunting::for_step(id, vms) {
            any = true;
            println!("QUERY {id}: {}\n// {}\n{}\n", query.title, query.purpose, query.text);
        }
    }
    if !any {
        println!("NO QUERIES{}", step.map(|s| format!(" for {s}")).unwrap_or_default());
    }
    println!("Paste one into {} and choose Run query.", engine::hunting::ADVANCED_HUNTING);
    Ok(())
}

/// Commands that work without signing in to the lab (and some without --lab).
fn needs_session(command: &str) -> bool {
    !matches!(
        command,
        "labs" | "language" | "add-lab" | "setup" | "sign-in" | "browser-profile" | "forget-sign-in" | "forget-sign-ins" | "options" | "status" | "log" | "diagnostics" | "steps" | "queries" | "personas" | "time-zones" | "open" | "remove-setup" | "grants-checked" | "billable" | "tenant-wide" | "dehydrate-preview" | "operation" | "forget-lab" | "stop" | "scenarios"
    )
}

/// 0 done or ready, 1 failed, 2 usage, 3 waiting for you (a portal step, a
/// check not visible yet, built steps waiting on an earlier one, a pre-flight
/// stop).
fn exit_code(error: &str) -> i32 {
    if error.starts_with("Unknown command ") || error.starts_with("Missing --") || error.starts_with("Unknown step ") || error.starts_with("Unknown item ") {
        2
    } else if error.starts_with("Waiting for you on:")
        || error.starts_with("Not confirmed yet:")
        || error.contains("are not built yet (waiting on an earlier step")
        // The pre-flight found what only you can fix: your turn, not a failure.
        || error.starts_with(crate::engine::preflight::STOP)
    {
        3
    } else {
        1
    }
}

/// Save the lab's Edge profile, given by Edge's display name, folder,
/// "default" (system browser) or "inprivate" (an Edge InPrivate window).
fn set_browser_profile(state: &AppState, lab_id: &str, wanted: &str) -> Result<(), String> {
    let directory = if wanted.eq_ignore_ascii_case(crate::browser::DEFAULT_BROWSER) {
        crate::browser::DEFAULT_BROWSER.to_owned()
    } else if wanted.eq_ignore_ascii_case(crate::browser::INPRIVATE) {
        if !crate::browser::edge_installed() {
            return Err("InPrivate needs Microsoft Edge, which is not installed here.".into());
        }
        crate::browser::INPRIVATE.to_owned()
    } else {
        crate::browser::edge_profiles()
            .into_iter()
            .find(|p| p.directory == wanted || p.name == wanted || p.user_name.eq_ignore_ascii_case(wanted))
            .map(|p| p.directory)
            .ok_or_else(|| format!("No Edge profile named {wanted}. Run: cli browser-profile --lab <id> to list them."))?
    };
    let mut profile = state.profiles.get(lab_id)?;
    profile.browser_profile = Some(directory);
    state.profiles.upsert(profile)?;
    Ok(())
}


#[cfg(test)]
mod tests {
    #[test]
    fn teardown_headlines_fail_while_money_may_still_be_spent() {
        use serde_json::json;
        let clean = json!({"removed": ["x"], "residuals": [{"label": "TAP policy", "reason": "Kept: you chose to leave it.", "portalUrl": null}]});
        assert!(super::headlines("dehydrate", &clean).is_ok());
        let billing = json!({"removed": [], "residuals": [{"label": "Azure resource group rg", "reason": "Still costs money. Run sweep.", "portalUrl": null}]});
        assert!(super::headlines("dehydrate", &billing).unwrap_err().starts_with("Still billing"));
        let unknown = json!({"removed": [], "residuals": [{"label": "Billing check: could not check (Azure resources: 403)", "reason": "Could not check", "portalUrl": null}]});
        assert!(super::headlines("remove-billable", &unknown).is_err());
        let failed = json!({"removed": [], "residuals": [{"label": "Group", "reason": "HTTP 500", "portalUrl": null}]});
        assert!(super::headlines("dehydrate", &failed).is_err());
        // Removing another lab's objects ends with the same verdicts, and fails when anything is left.
        assert!(super::headlines("remove-lab", &unknown).is_err());
        assert!(super::headlines("remove-lab", &json!({"removed": ["x"], "residuals": []})).is_ok());
        assert!(super::headlines("sweep", &json!({"leftovers": [], "unchecked": []})).is_ok());
        assert!(super::headlines("sweep", &json!({"leftovers": [], "unchecked": ["Intune scripts: 403"]})).is_err());
        assert!(super::headlines("sweep", &json!({"leftovers": [{"kind": "k", "name": "n"}], "unchecked": [], "report": {"removed": [], "left": [["k n", "403"]]}})).is_err());
    }

    #[test]
    fn commands_the_uninstaller_runs_need_no_lab_and_no_sign_in() {
        // The uninstaller runs `cli forget-sign-ins` with no --lab.
        assert!(!super::needs_session("forget-sign-ins"));
        assert!(!super::needs_session("forget-sign-in"));
        assert!(super::needs_session("access-pass"));
        let installer = include_str!("../installer/installer.nsi");
        assert!(installer.contains("cli forget-sign-ins'"), "the uninstaller still runs forget-sign-ins");
    }

    #[test]
    fn waiting_for_you_has_its_own_exit_code() {
        assert_eq!(super::exit_code("Waiting for you on: defender-portal"), 3);
        assert_eq!(super::exit_code("Not confirmed yet: Finish this step in the portal"), 3);
        assert_eq!(super::exit_code(&format!("{} You are not a Global Administrator.", crate::engine::preflight::STOP)), 3);
        assert_eq!(super::exit_code("Failed after 3 attempts: foundry-account"), 1);
        assert_eq!(super::exit_code("Unknown command hydrat."), 2);
        assert_eq!(super::exit_code("Missing --lab."), 2);
        assert_eq!(super::exit_code("Unknown step sentinal. See `steps`."), 2);
    }

    #[test]
    fn mistakes_are_named_before_anything_signs_in() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let check = |a: &[&str]| super::check_usage(&super::parse_args(&v(a)).unwrap());
        assert_eq!(check(&["dehydate", "--lab", "abc123"]).unwrap_err(), "Unknown command dehydate.");
        assert_eq!(check(&["retry", "--lab", "abc123", "--step", "sentinal"]).unwrap_err(), "Unknown step sentinal. See `steps`.");
        assert!(check(&["hydrate", "--lab", "abc123", "--only", "sentinel, gsa-client"]).is_ok(), "spaces after commas are fine");
        assert!(check(&["hydrate", "--lab", "abc123", "--only", " , "]).unwrap_err().starts_with("Missing --only"));
        assert_eq!(super::step_list("sentinel, gsa-client,"), ["sentinel", "gsa-client"]);
        assert!(check(&["save-cost", "--lab", "abc123", "--yes"]).is_ok());
        assert!(check(&["prereqs", "--only", "module:ExchangeOnlineManagement"]).is_ok(), "a computer check row, not a step");
        assert_eq!(super::main(v(&["--help"])), 0);
        assert_eq!(super::main(v(&["helpp"])), 2);
        // Every command the code answers is known, and every known one is answered.
        let source = include_str!("cli.rs");
        let start = source.find("async fn run(mut args: Args)").unwrap();
        let body = &source[start..source[start..].find("\n/// Every command name").unwrap() + start];
        for command in super::COMMANDS {
            let quoted = format!("\"{command}\"");
            assert!(body.contains(&quoted) || source.contains(&format!("{quoted} =>")), "{command} is not handled");
        }
        for line in body.lines().filter(|l| l.starts_with("        \"") && l.contains("=>")) {
            for name in line.split("=>").next().unwrap().split('|').map(|n| n.trim().trim_matches('"')).filter(|n| !n.contains(' ') && !n.is_empty()) {
                assert!(super::COMMANDS.contains(&name) || name == "other", "{name} is handled but not in COMMANDS");
            }
        }
    }

    #[test]
    fn the_steps_that_wait_for_you_are_this_runs_only() {
        use crate::engine::journal::StepRecord;
        let row = |id: &str, state: StepState, message: &str| StepRecord { step_id: id.into(), state, message: message.into(), updated_at: String::new() };
        let steps = vec![
            row("lab-group", StepState::Done, ""),
            row("gsa-tenant", StepState::Pending, "Blocked: License missing."),
            row("gsa-client", StepState::Pending, "Waiting for 'gsa-tenant'."),
            row("defender-portal", StepState::WaitingForUser, "Finish this step in the portal"),
        ];
        let yours = super::turns(&steps, &[], false);
        assert_eq!(yours, vec!["defender-portal", "gsa-tenant"]);
        assert_eq!(super::exit_code(&format!("Waiting for you on: {}", yours.join(", "))), 3);
        // retry --step sentinel: an old blocked row of another step is not this run's.
        assert!(super::turns(&steps, &["sentinel".to_owned()], false).is_empty());
        assert_eq!(super::turns(&steps, &["gsa-tenant".to_owned()], false), vec!["gsa-tenant"]);
        // The window's answer reads back as the same rows.
        let value = serde_json::to_value(&steps).unwrap();
        let read: Vec<StepRecord> = serde_json::from_value(value).unwrap();
        assert_eq!(super::turns(&read, &[], false), yours);
    }

    #[test]
    fn until_ready_sums_up_only_the_steps_it_ran() {
        let journal = crate::engine::journal::Journal::in_memory().unwrap();
        journal.set_step("abc123", "lab-group", StepState::Failed, "Old failure").unwrap();
        journal.set_step("abc123", "sentinel", StepState::Done, "").unwrap();
        let (done, waiting, failed) = super::summary(&journal, "abc123", &["sentinel".to_owned()]).unwrap();
        assert_eq!((done, waiting.len(), failed.len()), (1, 0, 0));
        let (_, _, failed) = super::summary(&journal, "abc123", &[]).unwrap();
        assert_eq!(failed.len(), 1);
    }

    #[test]
    fn only_real_refusals_stop_until_ready_and_a_slow_vm_is_retried() {
        assert!(super::is_refusal("This run starts about US$90 a month in Azure charges. Run again with --yes to go ahead."));
        assert!(super::is_refusal(&crate::lablock::acquire("refusal-test", "Hydrate").and_then(|_l| crate::lablock::acquire("refusal-test", "Hydrate").map(|_| ())).unwrap_err()));
        assert!(!super::is_refusal("VM deployment is still running after 50 minutes. Choose Continue hydrating later to check again."));
        assert!(!super::is_refusal("Sign in first."));
        assert!(super::is_refusal("Sign in to this lab's tenant first."));
        assert!(super::is_refusal(&format!("{} abc123. Sign in there on Connect.", super::WINDOW_NOT_SIGNED_IN)));
        assert!(super::is_refusal("The stored sign-in could not be resumed; run sign-in again. AADSTS700082: expired."));
        assert!(!super::is_refusal("The stored sign-in could not be resumed; run sign-in again. Could not reach login.microsoftonline.com (network, proxy or timeout)."));
        assert!(!super::is_refusal("The app did not answer."));
    }

    use super::*;

    /// Every window action has a command-line command, and every command
    /// named in the table is one the command line understands.
    #[test]
    fn every_window_action_has_a_command_line_command() {
        let lib = include_str!("lib.rs");
        let start = lib.find("generate_handler![").expect("handler list") + "generate_handler![".len();
        let end = start + lib[start..].find(']').unwrap();
        let actions: Vec<&str> = lib[start..end].split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
        assert!(actions.len() > 30);
        for action in &actions {
            assert!(PARITY.iter().any(|(a, _)| a == action), "The window action {action} has no command-line command: add one and a row to PARITY.");
        }
        let cli = include_str!("cli.rs");
        for (action, command) in PARITY {
            assert!(actions.contains(action), "PARITY names {action}, which the window no longer has.");
            let name = command.split_whitespace().next().unwrap();
            assert!(cli.contains(&format!("\"{name}\" =>")) || cli.contains(&format!("\"{name}\" |")) || cli.contains(&format!("| \"{name}\"")), "{name} is not a command-line command.");
        }
    }

    #[test]
    fn every_command_is_in_the_command_line_guide() {
        let guide = include_str!("../../docs/cli.md");
        for (_, command) in PARITY {
            let name = command.split_whitespace().next().unwrap();
            assert!(guide.contains(&format!("`{name}")), "docs/cli.md has no row for {name}.");
        }
        assert!(guide.contains("`forget-sign-ins`"));
    }

    #[test]
    fn button_names_reach_the_same_commands() {
        let args = parse_args(&v(&["retry", "--lab", "abc123", "--step", "gsa-client"])).unwrap();
        assert_eq!(app_command(&args), Some("hydrate"), "a single-step retry runs in the open window too, just that step");
        assert_eq!(app_command(&parse_args(&v(&["hydrate", "--lab", "abc123", "--yes", "--only", "scenario-cloud,scenario-signals"])).unwrap()), Some("hydrate"));
        assert_eq!(app_command(&parse_args(&v(&["retry", "--lab", "abc123"])).unwrap()), Some("hydrate"));
        assert_eq!(app_command(&parse_args(&v(&["save-cost", "--lab", "abc123", "--yes"])).unwrap()), Some("remove-billable"));
        assert_eq!(app_command(&parse_args(&v(&["portal", "--lab", "abc123", "--step", "defender-portal"])).unwrap()), Some("portal"));
        assert_eq!(app_command(&parse_args(&v(&["status", "--lab", "abc123"])).unwrap()), None, "status reads files and needs no app");
        // With the window's sign-in, no sign-in saved here needed.
        assert_eq!(app_command(&parse_args(&v(&["agent-chat", "--lab", "abc123", "--message", "Weather in Seoul?"])).unwrap()), Some("agent-chat"));
        assert_eq!(app_command(&parse_args(&v(&["perception-cost", "--lab", "abc123"])).unwrap()), Some("perception-cost"));
        assert!(crate::control::COMMANDS.iter().any(|(c, _)| *c == "agent-chat") && crate::control::COMMANDS.iter().any(|(c, _)| *c == "perception-cost"));
        // The playbook list reads only what the app recorded.
        assert!(!needs_session("scenarios"));
    }

    #[test]
    fn juice_shop_has_its_options_and_a_dns_command() {
        assert!(parse_args(&v(&["options", "--lab", "abc123", "--juice", "on", "--juice-domain", "contoso.com", "--juice-host", "juice", "--juice-token", "tok"])).is_ok());
        assert!(parse_args(&v(&["juice-dns", "--lab", "abc123", "--wait"])).is_ok());
        assert!(needs_session("juice-dns"));
        let options = engine::LabOptions { juice_shop: true, juice_domain: "contoso.com".into(), juice_host: "juice".into(), ..crate::initial_options() };
        let lines = juice_lines(&engine::juice::expected_records(&options, "app.azurecontainerapps.io", ""));
        assert!(lines[0].starts_with("WAITING") && lines[0].contains("CNAME") && lines[0].contains("app.azurecontainerapps.io"), "{}", lines[0]);
        assert!(lines[1].contains("(not known yet)") && lines[2].contains("(optional)"));
        let docs = include_str!("../../docs/cli.md");
        assert!(docs.contains("`juice-dns") && docs.contains("--juice-domain"));
    }

    #[test]
    fn queries_need_no_sign_in_and_know_the_steps() {
        assert!(!needs_session("queries"));
        assert!(parse_args(&v(&["queries", "--lab", "abc123", "--step", "local-agents"])).is_ok());
        assert!(print_queries(Some("no-such-step"), None).unwrap_err().contains("Unknown step"));
        assert!(print_queries(Some("local-agents"), Some(&engine::hunting::LabVms::new("abc123", None))).is_ok());
        assert!(include_str!("../../docs/cli.md").contains("`queries"));
    }

    fn v(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    /// Every option the guides name can be parsed, so a documented option
    /// never answers "Unknown option".
    #[test]
    fn every_documented_option_is_accepted() {
        let auto = parse_args(&v(&["update", "--auto", "off"])).unwrap();
        assert_eq!(auto.value("auto"), Some("off"));
        let options = parse_args(&v(&["options", "--lab", "abc123", "--vm", "on", "--vm-size", "Standard_D2s_v5", "--shutdown", "18:30", "--time-zone", "Romance Standard Time"])).unwrap();
        assert_eq!((options.value("vm"), options.value("time-zone")), (Some("on"), Some("Romance Standard Time")));
        let guides = [include_str!("../../docs/cli.md"), include_str!("../../docs/support.md"), include_str!("../../README.md")];
        for guide in guides {
            for (index, _) in guide.match_indices("--") {
                // Only `--name` as a word: not a table rule (|---|) or a dash inside a word.
                if guide[..index].chars().next_back().is_some_and(|c| c.is_ascii_alphanumeric() || c == '-') {
                    continue;
                }
                let name: String = guide[index + 2..].chars().take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-').collect();
                // `cli --help` is the one option of its own the guides name.
                if name.is_empty() || name.starts_with('-') || name == "help" {
                    continue;
                }
                assert!(VALUE_OPTIONS.contains(&name.as_str()) || FLAG_OPTIONS.contains(&name.as_str()), "a guide names --{name}, which the command line does not accept");
            }
        }
    }

    #[test]
    fn parses_values_and_flags() {
        let args = parse_args(&v(&["options", "--lab", "bdc805", "--no-vm", "--personas", "lab-user1,lab-user2"])).unwrap();
        assert_eq!(args.command, "options");
        assert_eq!(args.value("lab"), Some("bdc805"));
        assert_eq!(args.value("personas"), Some("lab-user1,lab-user2"));
        assert!(args.flag("no-vm"));
        assert!(!args.flag("yes"));
    }

    #[test]
    fn a_token_from_mixed_chunks_is_refused() {
        let token = "a".repeat(2500);
        let sum = checksum(token.as_bytes());
        assert_eq!(parse_manifest(&format!("1:2:{sum}")), Some((1, 2, sum)));
        let mixed = format!("{}{}", "a".repeat(2000), "b".repeat(500));
        assert_ne!(checksum(mixed.as_bytes()), sum, "an interrupted save is detected");
        assert!(parse_manifest("2:2:1").is_none() && parse_manifest("0:0:1").is_none() && parse_manifest("junk").is_none());
    }

    #[test]
    fn long_secrets_split_into_entries_under_the_platform_limit() {
        let token = "x".repeat(4500);
        let parts = split_secret(&token);
        assert_eq!(parts.len(), 3);
        assert!(parts.iter().all(|p| p.len() <= 2560));
        assert_eq!(parts.concat(), token.as_bytes());
    }

    #[test]
    fn rejects_unknown_and_incomplete_arguments() {
        assert!(parse_args(&[]).is_err());
        assert!(parse_args(&v(&["plan", "--lab"])).is_err());
        assert!(parse_args(&v(&["plan", "--token", "x"])).is_err());
        assert!(parse_args(&v(&["plan", "stray"])).is_err());
    }

    #[test]
    fn browser_profile_takes_a_value() {
        let args: Vec<String> = ["sign-in", "--lab", "l1", "--browser-profile", "Profile 1"].iter().map(|s| s.to_string()).collect();
        assert_eq!(parse_args(&args).unwrap().value("browser-profile"), Some("Profile 1"));
    }
}
