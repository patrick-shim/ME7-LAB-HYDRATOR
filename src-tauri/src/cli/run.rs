//! The commands, run on this computer without the window.

use super::args::{step_list, Args};
use super::output::{adopted_lines, agent_lines, borrow_lines, headlines, juice_lines, print, print_queries, steps_json, tenant_wide_line, turns};
use super::sign_in::{auth_config, connect, forget_refresh, load_refresh, resume, save_rotated};
use super::through_app::{app_command, tenant_choice, through_app, APP_ONLY};
use super::until_ready::{summary_line, until_ready, SUMMARY_LATER};
use super::updates::{prereqs, update};
use crate::{bootstrap, readiness, AppState};
use crate::auth::{self, AuthConfig, Resource};
use crate::engine::{self, StepUpdate};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

pub(super) async fn subscriptions(state: &AppState) -> Result<Vec<crate::models::Subscription>, String> {
    let (lab_id, tenant) = state.session.lock().await.as_ref().map(|s| (s.lab_id.clone(), s.info.tenant_id.clone())).ok_or("Not signed in.")?;
    let token = crate::state::session_token(&state.session, &lab_id, Resource::Azure).await.map_err(|why| why.user_message(Resource::Azure))?;
    let all = readiness::list_subscriptions(&state.client, &token).await?;
    Ok(all.into_iter().filter(|s| s.tenant_id.eq_ignore_ascii_case(&tenant)).collect())
}

pub(super) async fn run(mut args: Args) -> Result<(), String> {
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
    let state = AppState::new()?;
    crate::engine::activity::set_sink(Box::new(|_lab, step_id, message| println!("LOG {step_id}: {message}")));
    // A lab that started over as a new lab is found by its old id too.
    let lab = args.value("lab").map(|l| state.profiles.resolve(l));
    let lab_id = || lab.clone().ok_or_else(|| super::MISSING_LAB.to_string());
    if let Some(action) = scenario {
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
                let changed = !profile.client_id.eq_ignore_ascii_case(&checked.client_id);
                profile.client_id = checked.client_id;
                print(&serde_json::to_value(state.profiles.upsert(profile)?).unwrap_or_default());
                new_registration_note(&id, changed)?;
                return Ok(());
            }
            let scopes: Vec<&str> = auth::GRAPH_SCOPES.iter().chain(auth::GRAPH_WRITE_SCOPES.iter()).copied().collect();
            let result = bootstrap::run(&profile.tenant, &scopes, None, Some(&profile.client_id), &[], &CancellationToken::new(), |step| eprintln!("SETUP: {}", super::output::for_command_line(&step, None))).await?;
            // With permissions it may have lacked: the next Hydrate tries again what it could not delete.
            let _ = state.journal.delete_output(&id, engine::published::TIDY_KEY);
            // The sign-in service may not know a new registration for a minute or
            // two, whether this run made it or found one made a moment ago.
            if result.fresh {
                auth::note_registration_made(&result.app_id);
            }
            let changed = !profile.client_id.eq_ignore_ascii_case(&result.app_id);
            profile.client_id = result.app_id;
            if !result.tenant_id.is_empty() {
                profile.tenant_id = result.tenant_id;
            }
            if !result.tenant_name.is_empty() {
                profile.tenant_name = result.tenant_name;
            }
            print(&serde_json::to_value(state.profiles.upsert(profile)?).unwrap_or_default());
            new_registration_note(&id, changed)?;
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
            // Before the browser opens: with a registration that is gone,
            // Microsoft shows its own error page and the command would wait.
            let config = auth_config(&state, &id)?;
            if let Some(message) = crate::registration_refusal(&config, auth::app_registration_state(&config).await) {
                return Err(super::output::for_command_line(&message, Some(&id)));
            }
            eprintln!("Opening the browser for sign-in (5 minute limit)...");
            let auth = auth::sign_in(config, CancellationToken::new(), |url| {
                crate::browser::open(url)
            })
            .await?;
            // A sign-in kept earlier is replaced by this one: left as it was,
            // an expired one would fail every later command again.
            let kept = !args.flag("remember") && matches!(super::sign_in::load_refresh(&id), Ok(Some(_)));
            let remember = args.flag("remember") || kept;
            let mut summary = connect(&state, &id, auth, remember).await?;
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
            // One tenant, one lab: this computer may continue the lab another one
            // made, under that lab's id. First, so that the lines below name the
            // id the lab has from now on: a command with the old one would fail.
            let notice = crate::continue_tenant_lab(&state, &id).await?;
            let now = notice.as_ref().filter(|notice| notice.continued).map_or_else(|| id.clone(), |notice| notice.tenant_lab.clone());
            // After the lab was continued: the kept sign-in has moved to that id,
            // and the line this prints when the store refuses names a command.
            if remember {
                save_rotated(&state, &now).await?;
            }
            if let Some(notice) = &notice {
                println!("{} {}", if notice.continued { "CONTINUED" } else { "NOTE" }, notice.message);
                if notice.continued {
                    println!("LAB {now} (use --lab {now} from now on)");
                }
                summary["labId"] = json!(now);
                summary["notice"] = serde_json::to_value(notice).unwrap_or_default();
            }
            if let Some(note) = kept_sign_in_note(&now, kept, remember) {
                println!("NOTE {note}");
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
                // The window's buttons are not here: name the command.
                let warning = super::output::for_command_line(&warning, Some(&now));
                println!("NOTE {warning}");
                summary["roleWarning"] = json!(warning);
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
            if let Some(why) = engine::subscription_switch_blocker(&state.journal, &id, &profile.subscription_id, &sub.id)? {
                return Err(why);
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
            match args.value("identity") {
                Some("on") => options.identity = true,
                Some("off") => options.identity = false,
                Some(_) => return Err("--identity must be on or off.".into()),
                None => {}
            }
            match args.value("juice") {
                Some("on") => options.juice_shop = true,
                // As in the window: WAF and EASM go with it (--juice-waf on or --easm on is then refused).
                Some("off") => {
                    options.juice_shop = false;
                    options.juice_waf = false;
                    options.easm = false;
                }
                Some(_) => return Err("--juice must be on or off.".into()),
                None => {}
            }
            // none clears a field (an empty value too, where the shell passes one on).
            let cleared = |v: &str| if v.trim().eq_ignore_ascii_case("none") { String::new() } else { v.trim().to_owned() };
            if let Some(d) = args.value("juice-domain") {
                options.juice_domain = cleared(d).trim_end_matches('.').to_ascii_lowercase();
            }
            if let Some(h) = args.value("juice-host") {
                options.juice_host = cleared(h).to_ascii_lowercase();
            }
            if let Some(t) = args.value("juice-token") {
                options.juice_token = cleared(t);
            }
            match args.value("juice-waf") {
                Some("on") => options.juice_waf = true,
                Some("off") => options.juice_waf = false,
                Some(_) => return Err("--juice-waf must be on or off.".into()),
                None => {}
            }
            if let Some(h) = args.value("juice-waf-host") {
                options.juice_waf_host = cleared(h).to_ascii_lowercase();
            }
            match args.value("juice-waf-tier").map(|t| t.trim().to_ascii_lowercase()) {
                Some(t) if t == "standard" || t == "premium" => options.juice_waf_tier = t,
                Some(_) => return Err("--juice-waf-tier must be standard or premium.".into()),
                None => {}
            }
            if let Some(t) = args.value("juice-waf-token") {
                options.juice_waf_token = cleared(t);
            }
            match args.value("easm") {
                Some("on") => options.easm = true,
                Some("off") => options.easm = false,
                Some(_) => return Err("--easm must be on or off.".into()),
                None => {}
            }
            if let Some(d) = args.value("lab-tenant") {
                options.lab_tenant = cleared(d).to_ascii_lowercase();
            }
            if new_lab && options.juice_shop && (options.juice_waf || options.easm) && engine::juice::host_name(&options).is_none() {
                return Err("A new lab starts with every option on, and Juice Shop behind Azure WAF and Defender EASM need your own domain. Add --juice-domain contoso.com --juice-host juice, or, with no domain, --juice-waf off --easm off.".into());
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
            let mut id = lab_id()?;
            // A whole Hydrate, not chosen steps (retry, a scenario action).
            if args.value("only").is_none() {
                if let Some(renamed) = crate::nextlab::before_hydrate(&state, &id).await? {
                    println!("NEW LAB {}: {}", renamed.to, renamed.message);
                    id = renamed.to;
                }
            }
            let _lock = crate::lablock::acquire(&id, &format!("Hydrating lab {id}"))?;
            // An old stop request must not stop this run.
            engine::stop::clear(&id);
            let ctx = crate::lab_context(&state, &id).await?;
            // Stop ends this run's waits too.
            let api = crate::engine_api(&state, &id, true).stoppable();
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
            if !args.flag(SUMMARY_LATER) {
                println!("{}", summary_line(&state.journal, &id, &only)?);
            }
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
            let already = state.journal.step_state(&id, step_id)? == engine::journal::StepState::Done;
            let ok = engine::confirm_guided(&ctx, &api, &state.journal, step.as_ref(), done).await?;
            if !ok {
                let message = state.journal.steps(&id)?.into_iter().find(|r| r.step_id == step_id).map(|r| r.message).unwrap_or_default();
                return Err(format!("Not confirmed yet: {message}"));
            }
            println!("CONFIRMED {step_id}{}", if already { " (already done)" } else { "" });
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
                // Held like any other removal: a window run on this lab waits, and an update does not start under it.
                let _lock = crate::lablock::acquire(&id, &format!("Removing the objects of lab {other}"))?;
                let api: std::sync::Arc<dyn crate::api::Api> = std::sync::Arc::new(crate::engine_api(&state, &id, true));
                let saved: Vec<String> = state.profiles.load()?.into_iter().map(|p| p.lab_id).collect();
                let forgotten = state.profiles.forgotten_lab(other)?.map(|p| p.tenant_id);
                // Other labs words the way on for its button ("Remove lab <id>'s
                // objects again"): here it is this command, in the lines as it
                // works and in the result. The activity log keeps the window's words.
                // The removal words every reason with the id trimmed and in lower case.
                let again = format!("Remove lab {}'s objects again", other.trim().to_ascii_lowercase());
                let mut report = crate::remove_other(&ctx, api, &state.journal, &saved, forgotten.as_deref(), other, |m| {
                    crate::activitylog::write(&id, "sweep", "", &m);
                    println!("SWEEP {}", super::output::reason_here(&m, &again, &id))
                })
                .await?;
                for residual in &mut report.residuals {
                    residual.reason = super::output::reason_here(&residual.reason, &again, &id);
                }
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
            // An error when they could not be read: that is not "OK". Its advice names commands here.
            let gaps = crate::lab_app_gaps(&state, None).await.map_err(|e| super::output::for_command_line(&e, Some(&id)))?;
            // So does each gap's, in its line and in the JSON after the lines.
            let gaps: Vec<String> = gaps.iter().map(|gap| super::output::for_command_line(gap, Some(&id))).collect();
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
                let again = "the same command again";
                let mut report = crate::engine::sweep::remove(&api, &id, &findings.leftovers, again, |m| {
                    crate::activitylog::write(&id, "sweep", "", &m);
                    println!("UNDO {m}");
                })
                .await;
                // The engine words why something stayed for a button: here the way on is a command.
                for (_, reason) in report.left.iter_mut().chain(report.deleting.iter_mut()) {
                    *reason = super::output::reason_here(reason, again, &id);
                }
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
                println!("COPIED the access pass for {alias}. It is cleared from the clipboard in {} seconds, or at once with Ctrl+C or when you close this window.", crate::secretclip::CLEAR_AFTER.as_secs());
                tokio::select! {
                    _ = tokio::time::sleep(crate::secretclip::CLEAR_AFTER) => {}
                    _ = crate::secretclip::until_stopped() => {}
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
                            for line in adopted_lines(&engine::adopt_lab_grants(&ctx, &api, &state.journal).await, &id) {
                                println!("{line}");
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
            // --waf: the records of Juice Shop behind Azure WAF instead.
            let id = lab_id()?;
            let ctx = crate::lab_context(&state, &id).await?;
            let api = crate::engine_api(&state, &id, true);
            let waf = args.flag("waf");
            let step_id = if waf { engine::juice_waf::DNS_STEP } else { "juice-dns" };
            let step = engine::StepCtx { lab: &ctx, api: &api, journal: &state.journal, step_id };
            loop {
                let records = if waf { engine::juice_waf::current_records(&step).await? } else { engine::juice::current_records(&step).await? };
                if records.is_empty() {
                    println!("{}", if waf {
                        "Juice Shop behind Azure WAF is off in Lab options. Turn it on: options --juice on --juice-domain <your domain> --juice-host <name> --juice-waf on."
                    } else {
                        "No Juice Shop host name in Lab options. Set one: options --juice on --juice-domain <your domain> --juice-host <name>."
                    });
                    break;
                }
                for line in juice_lines(&records) {
                    println!("{line}");
                }
                if records.iter().filter(|r| r.required).all(|r| r.status == engine::juice::RecordStatus::Found) {
                    println!("{}", if waf {
                        "READY: the required records are there. Continue hydrating (hydrate --yes, or retry --step juice-waf-domain) waits for Front Door's certificate, from a few minutes up to an hour; the host name opens in a browser only once that step is done."
                    } else {
                        "READY: the required records are there. Continue hydrating (hydrate --yes, or retry --step juice-domain) connects the host name and gets its certificate, usually 5 to 15 minutes; the host name opens in a browser only once that step is done."
                    });
                    break;
                }
                if !args.flag("wait") {
                    return Err(format!("Waiting for you on: {step_id}"));
                }
                tokio::time::sleep(std::time::Duration::from_secs(20)).await;
            }
        }
        "queries" => {
            // The advanced hunting queries the window shows with a Copy
            // button, as plain text to paste into Defender.
            let id = lab_id()?;
            let options = state.profiles.get(&id)?.options;
            let include_vm = options.as_ref().map(|o| o.include_vm).unwrap_or(true);
            let vms = if include_vm { Some(engine::hunting::LabVms::of(&state.journal, &id)?) } else { None };
            let identity = options.as_ref().is_some_and(|o| o.identity).then_some(id.as_str());
            print_queries(args.value("step"), vms.as_ref(), identity)?;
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
        "identity" => {
            // The lab's Active Directory and Defender for Identity, as the
            // Perception scenarios page shows it: 0 when the sensor watches
            // the domain, 3 while it waits, 1 when a step failed or it is off.
            let id = lab_id()?;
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
                return Err(format!("Waiting for you on: {next} (choose hydrate --yes; Microsoft can take up to an hour to switch the sensor on)"));
            }
        }
        "exposure" => {
            let id = lab_id()?;
            match args.value("action") {
                None => {
                    let view = crate::exposure_view_for(&state, &id).await;
                    save_rotated(&state, &id).await?;
                    for line in engine::exposure::lines(&view?) {
                        println!("{line}");
                    }
                }
                Some(action) => {
                    if ["pen-test", "protect"].contains(&action) && !args.flag("yes") {
                        return Err(format!("{action} starts a Perception session, which Perception bills. Pass --yes."));
                    }
                    let done = crate::exposure_action_for(&state, &id, action, args.value("host"), args.value("session")).await;
                    save_rotated(&state, &id).await?;
                    println!("{}", done?);
                }
            }
        }
        "scenario-alerts" => {
            let id = lab_id()?;
            let alerts = crate::scenario_alerts_for(&state, &id).await;
            save_rotated(&state, &id).await?;
            for line in engine::scenario_alerts::lines(&alerts?) {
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
        "open" => crate::open_page(args.require("url")?, &state.profiles)?,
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
            let adopted = engine::adopt_lab_grants(&ctx, &api, &state.journal).await;
            for line in adopted_lines(&adopted, &id) {
                println!("{line}");
            }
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
            // Unread permissions hold nothing back: a removal that lacks one says so itself.
            for gap in crate::lab_app_gaps(&state, Some("dehydrate")).await.unwrap_or_default() {
                // The activity log keeps the window's words; the line here names the commands.
                crate::activitylog::write(&id, "undo", "", &gap);
                println!("WARN {}", super::output::for_command_line(&gap, Some(&id)));
            }
            let mark = crate::mark_run(&state, &id, "Dehydrate").await?;
            let progress = |m: String| {
                crate::activitylog::write(&id, "undo", "", &m);
                println!("UNDO {m}")
            };
            let report = crate::dehydrate_everything(&ctx, &api, &state.journal, &keep, progress).await;
            mark.end().await;
            save_rotated(&state, &id).await?;
            let report = report.inspect_err(|e| crate::activitylog::write(&id, "error", "", &format!("Stopped: {e}")))?;
            let mut report = crate::after_dehydrate(&ctx, &api, &state.journal, report, &adopted).await?;
            // The engine words each reason for the window: here the way on is a command, in the result and in the closing lines.
            super::output::cleanup_said_here(&mut report, "dehydrate", &id);
            let value = serde_json::to_value(report).unwrap_or_default();
            print(&value);
            headlines("dehydrate", &value)?;
        }
        "billable" => {
            let id = lab_id()?;
            // As the window counts them: the personas holding the lab's license,
            // read with the kept sign-in when there is one; without it, every
            // persona the lab gave a license (at most that many).
            let signed_in = resume(&state, &id).await.is_ok();
            let licensed = crate::commands::save_cost::license_holders(&state, &id).await?.len();
            if signed_in {
                save_rotated(&state, &id).await?;
            }
            print(&serde_json::to_value(engine::billable_preview(&state.journal, &id, &engine::steps::catalog(), licensed)?).unwrap_or_default());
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
            let adopted = engine::adopt_lab_grants(&ctx, &api, &state.journal).await;
            for line in adopted_lines(&adopted, &id) {
                println!("{line}");
            }
            let report = engine::remove_billable(&ctx, &api, &state.journal, &users, |m| {
                crate::activitylog::write(&id, "undo", "", &m);
                println!("UNDO {m}")
            }).await;
            mark.end().await;
            save_rotated(&state, &id).await?;
            let mut report = report.inspect_err(|e| crate::activitylog::write(&id, "error", "", &format!("Stopped: {e}")))?;
            report.residuals.extend(adopted.residuals(engine::unchecked_billing, "Choose Save cost again."));
            crate::nothing_billable_left(&ctx, &api, &state.journal, &mut report, args.flag("keep-licenses")).await;
            // The engine words each reason for the window: here the way on is a command, in the result and in the closing lines.
            super::output::cleanup_said_here(&mut report, "remove-billable", &id);
            let value = serde_json::to_value(report).unwrap_or_default();
            print(&value);
            headlines("remove-billable", &value)?;
        }
        // Dehydrate > Remove Active Directory: without --yes, what it would remove.
        "identity-remove" => {
            let id = lab_id()?;
            if !args.flag("yes") {
                match engine::identity::removal(&state.journal, &id)? {
                    Some(removal) => engine::identity::removal_lines(&removal).iter().for_each(|line| println!("{line}")),
                    None => println!("NOTHING ON RECORD this computer built nothing of the Active Directory of lab {id}. With --yes the app still looks for resource group {} in Azure.", engine::identity::rg_name(&id)),
                }
                return Err("Remove Active Directory deletes the lab's domain controller and member server. Pass --yes.".into());
            }
            let _lock = crate::lablock::acquire(&id, &format!("Removing the Active Directory of lab {id}"))?;
            resume(&state, &id).await?;
            let ctx = crate::lab_context(&state, &id).await?;
            crate::turn_identity_off(&state, &id)?;
            let api = crate::engine_api(&state, &id, true);
            let mark = crate::mark_run(&state, &id, "Remove Active Directory").await?;
            let report = engine::remove_identity(&ctx, &api, &state.journal, |m| {
                crate::activitylog::write(&id, "undo", "", &m);
                println!("UNDO {m}")
            })
            .await;
            mark.end().await;
            save_rotated(&state, &id).await?;
            let mut report = report.inspect_err(|e| crate::activitylog::write(&id, "error", "", &format!("Stopped: {e}")))?;
            // The engine words each reason for the window: here the way on is a command, in the result and in the closing lines.
            super::output::cleanup_said_here(&mut report, "identity-remove", &id);
            let value = serde_json::to_value(report).unwrap_or_default();
            print(&value);
            println!("NOTE Active Directory and Defender for Identity is off in Lab options: options --identity on, then hydrate, builds a new domain.");
            headlines("identity-remove", &value)?;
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
                Ok(()) => println!("READY: nothing of lab {id} is left on this computer's record apart from tenant-wide changes you kept, and nothing of it still bills. Run remove-setup --lab {id} --yes to remove the tenant setup."),
            }
        }
        "remove-setup" => {
            let id = lab_id()?;
            if !args.flag("yes") {
                return Err(REMOVE_SETUP_NEEDS_YES.into());
            }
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
                let keep = state.profiles.client_ids_of_other_labs(&id)?;
                kept = bootstrap::run(&profile.tenant, &[], Some(&profile.client_id), None, &keep, &CancellationToken::new(), |step| eprintln!("SETUP: {step}"))
                    .await
                    .map_err(|e| bootstrap::removal_message(&e, Some(&id)))?
                    .kept;
            }
            forget_refresh(&id)?;
            // As in the window: the lab leaves this PC with its setup.
            crate::drop_after_setup_removal(&state, &id)?;
            if kept.is_empty() {
                println!("Tenant setup removed.");
                println!("{REMOVED_SETUP_NOTE}");
            } else {
                println!("KEPT {kept}");
            }
            println!("FORGOTTEN {id}");
        }
        other => return Err(format!("Unknown command {other}.")),
    }
    Ok(())
}

/// What `sign-in` says about keeping the sign-in on this computer. `lab`
/// is the id the lab has once the sign-in is done: another one when this
/// computer went on with the tenant's lab, and the only one the command
/// named here works with.
pub(super) fn kept_sign_in_note(lab: &str, kept: bool, remember: bool) -> Option<String> {
    if kept {
        Some(format!("The sign-in kept on this computer for lab {lab} was replaced with this one (cli forget-sign-in removes it)."))
    } else if !remember {
        Some(format!("This sign-in was not kept: it ends with this command. For other commands with the app closed, run cli sign-in --lab {lab} --remember (the app window keeps its own sign-in)."))
    } else {
        None
    }
}

/// After `setup` stored another app registration: a sign-in kept for the
/// command line was made with the old one and cannot be resumed with the
/// new one, so it is forgotten and the way on is said (the window does the
/// same after its own setup).
fn new_registration_note(lab_id: &str, changed: bool) -> Result<(), String> {
    if !changed {
        return Ok(());
    }
    let kept = load_refresh(lab_id).ok().flatten().is_some();
    forget_refresh(lab_id)?;
    if kept {
        println!("NOTE Lab {lab_id} now uses another app registration, so the sign-in kept on this computer no longer fits and was removed. Run cli sign-in --lab {lab_id} --remember before other commands.");
    } else {
        println!("NOTE Lab {lab_id} now uses this app registration. Run cli sign-in --lab {lab_id} --remember before other commands.");
    }
    Ok(())
}

/// Said after remove-setup deleted the app registration, here and through the window.
pub(crate) const REMOVED_SETUP_NOTE: &str = "NOTE Other computers that used this tenant setup can no longer sign in to this tenant. To use it from one of them again, run cli setup --lab <id> there once.";

/// Said when remove-setup comes without --yes, here and through the window.
pub(crate) const REMOVE_SETUP_NEEDS_YES: &str = "remove-setup deletes the lab's app registration in the tenant and forgets the lab on this computer. Other computers that use the same tenant setup can no longer sign in to the lab until you run setup on each of them again. To see first whether it can be removed, add --check-only. To remove it, pass --yes.";

/// Every command name `run` answers, aliases included.
pub(crate) const COMMANDS: &[&str] = &[
    "access-pass", "add-lab", "agent-chat", "billable", "browser-profile", "check", "check-edr-api", "confirm", "cost", "dehydrate", "dehydrate-preview",
    "diagnostics", "forget-lab", "forget-sign-in", "forget-sign-ins", "get", "grants-checked", "hydrate", "juice-dns", "labs", "language", "licenses", "log",
    "open", "operation", "options", "other-labs", "perception-cost", "permissions", "personas", "plan", "portal", "prereqs", "queries", "readiness",
    "exposure", "scenario-alerts", "scenario-reset", "scenario-signals", "scenarios", "waf-reset", "identity", "identity-signals", "identity-reset", "identity-remove",
    "remove-billable", "remove-setup", "retry", "save-cost", "session", "setup", "sign-in", "status", "steps", "stop", "subscription",
    "subscriptions", "sweep", "tenant-wide", "time-zones", "update", "vm", "vm-access",
];

/// Commands that work without signing in to the lab (and some without --lab).
pub(super) fn needs_session(command: &str) -> bool {
    !matches!(
        command,
        "labs" | "language" | "add-lab" | "setup" | "sign-in" | "browser-profile" | "forget-sign-in" | "forget-sign-ins" | "options" | "status" | "log" | "diagnostics" | "steps" | "queries" | "personas" | "time-zones" | "open" | "remove-setup" | "grants-checked" | "billable" | "tenant-wide" | "dehydrate-preview" | "operation" | "forget-lab" | "stop" | "scenarios" | "identity" | "identity-remove"
    )
}

/// Save the lab's Edge profile, given by Edge's display name, folder,
/// "default" (system browser) or "inprivate" (an Edge InPrivate window).
pub(super) fn set_browser_profile(state: &AppState, lab_id: &str, wanted: &str) -> Result<(), String> {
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
