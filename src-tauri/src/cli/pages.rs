//! What the window's pages show, as lines and JSON.

use super::args::Args;
use super::output::{juice_lines, print, print_queries, steps_json, web_address_lines};
use super::sign_in::save_rotated;
use crate::engine;
use crate::engine::threat_articles::StartOn;
use crate::engine::web_addresses::{Names, Phase};
use crate::AppState;
use serde_json::{json, Value};

/// `cli permissions`.
pub(super) async fn permissions(state: &AppState, id: String) -> Result<(), String> {
    // Permissions added in later versions that this tenant's lab app lacks.
    crate::signed_in(state, &id).await?;
    // An error when they could not be read: that is not "OK". Its advice names commands here.
    let gaps = crate::lab_app_gaps(state, None).await.map_err(|e| super::output::for_command_line(&e, Some(&id)))?;
    // So does each gap's, in its line and in the JSON after the lines.
    let gaps: Vec<String> = gaps.iter().map(|gap| super::output::for_command_line(gap, Some(&id))).collect();
    for gap in &gaps {
        println!("MISSING {gap}");
    }
    if gaps.is_empty() {
        println!("LAB APP PERMISSIONS OK");
    }
    print(&json!(gaps));
    Ok(())
}

/// `cli status`.
pub(super) fn status(state: &AppState, id: String) -> Result<(), String> {
    let outputs: serde_json::Map<String, Value> = state.journal.outputs(&id)?.into_iter().map(|(k, v)| (k, Value::String(v))).collect();
    print(&json!({
        "appVersion": env!("CARGO_PKG_VERSION"),
        "running": crate::lablock::holder(&id),
        "profile": state.profiles.get(&id)?,
        "steps": steps_json(state, &id)?,
        "openEntries": state.journal.open_entries(&id)?,
        "outputs": outputs,
    }));
    Ok(())
}

/// `cli web-addresses`: the lab's web apps at your domain as one task, as
/// the Hydrate page shows it.
pub(super) async fn web_addresses(state: &AppState, args: &Args, id: String) -> Result<(), String> {
    if let Some(domain) = args.value("domain") {
        let name = |flag: &str| args.value(flag).map(str::to_owned);
        let names = Names { juice: name("juice-host"), waf: name("juice-waf-host"), targets: name("targets-name") };
        let domain = if domain.trim().eq_ignore_ascii_case("none") { "" } else { domain };
        crate::save_web_address_domain_for(state, &id, domain, &names)?;
        println!("{}", if domain.is_empty() { "Saved: the lab goes on without a domain." } else { "Saved the domain. A Hydrate that is running builds the steps that waited for it; otherwise run hydrate --yes." });
        let built = if domain.is_empty() { crate::engine::web_addresses::built_already(&state.journal, &id)? } else { vec![] };
        if !built.is_empty() {
            println!("NOTE Built already: {}. This stays and keeps costing money until save-cost or dehydrate removes it.", built.join(", "));
        }
    }
    if let Some(host) = args.value("host") {
        let saved = crate::save_web_address_code_for(state, &id, host, args.require("token")?).await;
        save_rotated(state, &id).await?;
        saved?;
        println!("Saved the code for {host}.");
    }
    if let Some(answer) = args.value("answer") {
        crate::answer_web_addresses_for(state, &id, answer)?;
    }
    if args.flag("file") {
        let saved = crate::save_dns_file_for(state, &id).await;
        save_rotated(state, &id).await?;
        println!("Saved {}", saved?);
    }
    loop {
        let found = crate::web_addresses_for(state, &id).await;
        save_rotated(state, &id).await?;
        let found = found?;
        for line in web_address_lines(&found) {
            println!("{line}");
        }
        match found.phase {
            Phase::Done => return Ok(()),
            // Only the records come by themselves: codes and Verify are yours.
            Phase::Dns if args.flag("wait") => tokio::time::sleep(std::time::Duration::from_secs(20)).await,
            _ => return Err(format!("Waiting for you on: {id}")),
        }
    }
}

/// `cli juice-dns`.
pub(super) async fn juice_dns(state: &AppState, args: &Args, id: String) -> Result<(), String> {
    // The DNS records the window lists with Copy buttons, with what public
    // DNS shows for each; --wait checks every 20 seconds until the required
    // ones are there. Juice Shop's, or --waf: those of Juice Shop behind
    // Azure WAF, or --targets: those of DVWA and WebGoat. For each: its step,
    // what to say when the option is off, and once the records are there.
    let ctx = crate::lab_context(state, &id).await?;
    let api = crate::engine_api(state, &id, true);
    let (dns, off, ready): (&dyn engine::Step, _, _) = if args.flag("targets") {
        (
            &engine::targets::TargetsDns,
            "DVWA and WebGoat are off in Lab options, or their DNS zone is not made yet. Turn them on: options --juice on --dvwa on --webgoat on; then web-addresses --domain <your domain>, and hydrate --yes makes the zone.",
            "READY: the NS records are there. Continue hydrating (hydrate --yes) builds the apps and writes their other DNS records itself.",
        )
    } else if args.flag("waf") {
        (
            &engine::juice_waf::JuiceWafDns,
            "Juice Shop behind Azure WAF is off in Lab options. Turn it on: options --juice on --juice-waf on; then web-addresses --domain <your domain>.",
            "READY: the required records are there. Continue hydrating (hydrate --yes, or retry --step juice-waf-domain) waits for Front Door's certificate, from a few minutes up to an hour; the host name opens in a browser only once that step is done.",
        )
    } else {
        (
            &engine::juice::JuiceDns,
            "The lab has no domain yet. Turn Juice Shop on (options --juice on), then: web-addresses --domain <your domain>.",
            "READY: the required records are there. Continue hydrating (hydrate --yes, or retry --step juice-domain) connects the host name and gets its certificate, usually 5 to 15 minutes; the host name opens in a browser only once that step is done.",
        )
    };
    let step_id = dns.info().id;
    let step = engine::StepCtx { lab: &ctx, api: &api, journal: &state.journal, step_id };
    loop {
        let records = dns.records(&step).await?;
        if records.is_empty() {
            println!("{off}");
            break;
        }
        for line in juice_lines(&records) {
            println!("{line}");
        }
        if records.iter().filter(|r| r.required).all(|r| r.status == engine::dns::RecordStatus::Found) {
            println!("{ready}");
            break;
        }
        if !args.flag("wait") {
            return Err(format!("Waiting for you on: {step_id}"));
        }
        tokio::time::sleep(std::time::Duration::from_secs(20)).await;
    }
    Ok(())
}

/// `cli queries`.
pub(super) fn queries(state: &AppState, args: &Args, id: String) -> Result<(), String> {
    // The advanced hunting queries the window shows with a Copy
    // button, as plain text to paste into Defender.
    let options = state.profiles.get(&id)?.options;
    let include_vm = options.as_ref().map(|o| o.include_vm).unwrap_or(true);
    let vms = if include_vm { Some(engine::hunting::LabVms::of(&state.journal, &id)?) } else { None };
    let identity = options.as_ref().is_some_and(|o| o.identity).then_some(id.as_str());
    print_queries(args.value("step"), vms.as_ref(), identity)?;
    Ok(())
}

/// `cli scenarios`.
pub(super) fn scenarios(state: &AppState, id: String) -> Result<(), String> {
    let view = crate::scenario_view_for(state, &id)?;
    print(&serde_json::to_value(&view).unwrap_or_default());
    for line in engine::scenario_view::view_lines(&view) {
        println!("{line}");
    }
    Ok(())
}

/// `cli identity`.
pub(super) fn identity(state: &AppState, id: String) -> Result<(), String> {
    // The lab's Active Directory and Defender for Identity, as the
    // Active Directory page shows it: 0 when the sensor watches
    // the domain, 3 while it waits, 1 when a step failed or it is off.
    let options = state.profiles.get(&id)?.options;
    if !options.as_ref().is_some_and(|o| o.identity) {
        return Err("Active Directory and Defender for Identity is off in Lab options. Turn it on: options --identity on, then hydrate.".into());
    }
    let view = engine::identity::view(&state.journal, &id)?;
    print(&serde_json::to_value(&view).unwrap_or_default());
    for line in engine::identity::view_lines(&view) {
        println!("{line}");
    }
    let steps = state.journal.steps(&id)?;
    if let Some(failed) = steps.iter().find(|r| engine::identity::STEPS.contains(&r.step_id.as_str()) && r.state == engine::journal::StepState::Failed) {
        return Err(format!("Failed: {}: {}", failed.step_id, failed.message));
    }
    if !view.watched {
        let next = engine::identity::STEPS.iter().find(|s| !steps.iter().any(|r| r.step_id == **s && r.state == engine::journal::StepState::Done)).copied().unwrap_or(engine::identity::SENSOR_STEP);
        return Err(format!("Waiting for you on: {next} (run hydrate --yes; Microsoft can take up to an hour to switch the sensor on)"));
    }
    Ok(())
}

/// `cli exposure`.
pub(super) async fn exposure(state: &AppState, args: &Args, id: String) -> Result<(), String> {
    match args.value("action") {
        None => {
            let view = crate::exposure_view_for(state, &id).await;
            save_rotated(state, &id).await?;
            for line in engine::exposure::lines(&view?) {
                println!("{line}");
            }
        }
        Some("own") => {
            let proof = crate::prove_owner_for(state, &id, args.require("host")?, args.require("token")?).await;
            save_rotated(state, &id).await?;
            println!("{}", proof?.message());
        }
        Some("tool-address") => {
            let done = crate::let_tool_in_for(state, &id, tool_address(args.require("address")?)).await;
            save_rotated(state, &id).await?;
            println!("{}", done?.message);
        }
        Some(action) => {
            if engine::exposure::starts_a_session(action) && !args.flag("yes") {
                return Err(engine::exposure::needs_yes(action));
            }
            let done = crate::exposure_action_for(state, &id, action, args.value("host"), args.value("session")).await;
            save_rotated(state, &id).await?;
            println!("{}", done?);
        }
    }
    Ok(())
}

/// The pen test tool's address as typed; none clears it.
fn tool_address(value: &str) -> &str {
    if value.trim().eq_ignore_ascii_case("none") { "" } else { value }
}

/// `cli threat-article`: the newest one; --yes starts the playbook on it.
pub(super) async fn threat_article(state: &AppState, args: &Args, id: String) -> Result<(), String> {
    let look = crate::threat_article_for(state, &id, if args.flag("yes") { StartOn::Now } else { StartOn::Nothing }).await;
    save_rotated(state, &id).await?;
    for line in engine::threat_articles::lines(&look?)? {
        println!("{line}");
    }
    Ok(())
}

/// `cli scenario-alerts`.
pub(super) async fn scenario_alerts(state: &AppState, id: String) -> Result<(), String> {
    let alerts = crate::scenario_alerts_for(state, &id).await;
    save_rotated(state, &id).await?;
    for line in engine::scenario_alerts::lines(&alerts?) {
        println!("{line}");
    }
    Ok(())
}

/// `cli hunting`: Defender hunting's cases, with their queries and answers,
/// and what connects Defender EASM to Exposure Management.
pub(super) fn hunting(state: &AppState, id: String) -> Result<(), String> {
    let view = crate::scenario_view_for(state, &id)?;
    let connect = view.easm.as_ref().map(engine::exposure_graph::lines).unwrap_or_default();
    for line in connect.into_iter().chain(engine::hunting_cases::lines(&view.hunting)) {
        println!("{line}");
    }
    Ok(())
}

/// `cli hunting-records`: how many rows each case's queries find; --name
/// <case> prints that case's first rows.
pub(super) async fn hunting_records(state: &AppState, args: &Args, id: String) -> Result<(), String> {
    let records = crate::hunting_records_for(state, &id, args.value("name")).await;
    save_rotated(state, &id).await?;
    for line in engine::hunting_cases::record_lines(&records?) {
        println!("{line}");
    }
    Ok(())
}

/// `cli perception-cost`.
pub(super) async fn perception_cost(state: &AppState, id: String) -> Result<(), String> {
    let cost = crate::perception_cost_for(state, &id).await;
    save_rotated(state, &id).await?;
    for line in engine::perception_cost::cost_lines(&cost?) {
        println!("{line}");
    }
    Ok(())
}

/// `cli log`.
pub(super) async fn log(args: &Args, id: String) -> Result<(), String> {
    // The lab's activity log, as the app window shows it; --follow
    // keeps printing new lines until stopped.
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
    Ok(())
}

/// `cli playbook`: the last runs; --name shows what a run would be, --yes starts it.
pub(super) async fn playbook(state: &AppState, args: &Args, id: String) -> Result<(), String> {
    match args.value("name") {
        None => {
            let runs = crate::playbook_runs_for(state, &id).await;
            save_rotated(state, &id).await?;
            runs?.iter().for_each(|run| println!("{}", engine::playbooks::run_line(run)));
        }
        Some(name) if !args.flag("yes") => {
            let offer = crate::playbook_offer_for(state, &id, name).await;
            save_rotated(state, &id).await?;
            engine::playbooks::offer_lines(&offer?).iter().for_each(|line| println!("{line}"));
        }
        Some(name) => {
            let run = crate::playbook_start_for(state, &id, name, args.value("target")).await;
            save_rotated(state, &id).await?;
            println!("{}", engine::playbooks::run_line(&run?));
        }
    }
    Ok(())
}
