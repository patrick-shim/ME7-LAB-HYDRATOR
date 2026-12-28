//! Lab options and licenses, as on the window's Lab options.

use super::args::Args;
use super::output::{borrow_lines, print};
use super::sign_in::{resume, save_rotated};
use crate::engine::{self, LabOptions};
use crate::AppState;

/// Sets a switch from `--name on|off`; without it the switch stays.
fn on_off(args: &Args, name: &str, switch: &mut bool) -> Result<(), String> {
    match args.value(name) {
        Some("on") => *switch = true,
        Some("off") => *switch = false,
        Some(_) => return Err(format!("--{name} must be on or off.")),
        None => {}
    }
    Ok(())
}

/// `cli options`: the flags given change the saved options, the rest stay.
pub(super) async fn set(state: &AppState, args: &Args, id: String) -> Result<(), String> {
    let mut profile = state.profiles.get(&id)?;
    let new_lab = profile.options.is_none();
    let mut options = profile.options.clone().unwrap_or_else(|| crate::new_lab_options(None));
    apply(args, &mut options)?;
    let borrow_note = match args.value("borrow") {
        Some(wanted) => borrow(state, &id, wanted, &mut options).await?,
        None => None,
    };
    let license_note = if new_lab && args.value("license").is_none() { Some(first_license(state, &id, &mut options).await?) } else { None };
    // As in the window: an option turned on gets a free name, unless you name it here.
    let named = ["juice-host", "juice-waf-host", "targets-name"].iter().any(|flag| args.value(flag).is_some());
    let given = options.clone();
    if !named {
        options = engine::web_addresses::free_names(&options, profile.options.as_ref());
    }
    let names_note = (options != given).then(|| "A host name was taken already or could not be used, so the option turned on got a free one: see juiceWafHost and targetsLabel above. Choose another with --juice-waf-host or --targets-name.".to_owned());
    crate::validate_options(&options)?;
    let shutdown = (new_lab && options.include_vm && args.value("time-zone").is_none()).then(|| {
        let (hour, minute) = options.shutdown_time.split_at(2);
        format!("The VM switches itself off every day at {hour}:{minute} {}. Change it with --shutdown HHMM and --time-zone <ID>.", options.time_zone)
    });
    profile.options = Some(options);
    print(&serde_json::to_value(state.profiles.upsert(profile)?).unwrap_or_default());
    for note in [license_note, borrow_note, names_note, shutdown].into_iter().flatten() {
        println!("NOTE {note}");
    }
    Ok(())
}

/// Puts the flags given into the options.
fn apply(args: &Args, options: &mut LabOptions) -> Result<(), String> {
    if args.flag("no-vm") {
        options.include_vm = false;
    }
    on_off(args, "vm", &mut options.include_vm)?;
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
    on_off(args, "mcp", &mut options.mcp_gateway)?;
    on_off(args, "agents", &mut options.vm_agents)?;
    match args.value("agent-share") {
        Some("me") => options.agent_org_share = false,
        Some("org") => options.agent_org_share = true,
        Some(_) => return Err("--agent-share must be me or org.".into()),
        None => {}
    }
    on_off(args, "scenarios", &mut options.perception_scenarios)?;
    on_off(args, "identity", &mut options.identity)?;
    match args.value("juice") {
        Some("on") => options.juice_shop = true,
        // As in the window: what needs its domain goes with it (--juice-waf on or --easm on is then refused).
        Some("off") => {
            options.juice_shop = false;
            options.juice_waf = false;
            options.dvwa = false;
            options.webgoat = false;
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
    if args.value("juice-domain").is_some() {
        // A domain here is the answer Hydrate would ask for; none asks again.
        options.no_domain = false;
    }
    if let Some(h) = args.value("juice-host") {
        options.juice_host = cleared(h).to_ascii_lowercase();
    }
    if let Some(t) = args.value("juice-token") {
        options.juice_token = cleared(t);
    }
    on_off(args, "juice-waf", &mut options.juice_waf)?;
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
    on_off(args, "dvwa", &mut options.dvwa)?;
    on_off(args, "webgoat", &mut options.webgoat)?;
    if let Some(n) = args.value("targets-name") {
        options.targets_label = cleared(n).to_ascii_lowercase();
    }
    if let Some(a) = args.value("targets-callback") {
        options.targets_callback = cleared(a);
    }
    if let Some(t) = args.value("dvwa-token") {
        options.dvwa_token = cleared(t);
    }
    if let Some(t) = args.value("webgoat-token") {
        options.webgoat_token = cleared(t);
    }
    on_off(args, "easm", &mut options.easm)?;
    if let Some(d) = args.value("lab-domain") {
        options.lab_domain = cleared(d).trim_end_matches('.').to_ascii_lowercase();
        if options.lab_domain.is_empty() {
            // The other two are of its registration.
            options.lab_domain_email.clear();
            options.lab_domain_org.clear();
        }
    }
    if let Some(e) = args.value("lab-domain-email") {
        options.lab_domain_email = cleared(e).to_ascii_lowercase();
    }
    if let Some(o) = args.value("lab-domain-org") {
        options.lab_domain_org = cleared(o);
    }
    on_off(args, "threat-articles", &mut options.threat_articles)?;
    if let Some(d) = args.value("lab-tenant") {
        options.lab_tenant = cleared(d).to_ascii_lowercase();
    }
    Ok(())
}

/// The sample users who may lend their license: the ones listed, none, or
/// (auto) those `licenses --lenders` suggests. Returns what to say about it.
async fn borrow(state: &AppState, id: &str, wanted: &str, options: &mut LabOptions) -> Result<Option<String>, String> {
    match wanted.trim() {
        "" | "none" => options.license_lenders = vec![],
        "auto" => {
            resume(state, id).await?;
            let plan = crate::license_plan_for(state, id, Some(options.clone())).await;
            save_rotated(state, id).await?;
            let plan = plan?;
            if !plan.problem.is_empty() {
                return Err(plan.problem);
            }
            if plan.short > 0 && plan.chosen.len() < plan.short {
                return Err(engine::licenses::shortage(&plan));
            }
            let names: Vec<String> = plan.chosen.iter().filter_map(|c| plan.lenders.iter().find(|l| &l.id == c)).map(|l| format!("{} ({})", l.display_name, l.upn)).collect();
            options.license_lenders = plan.chosen;
            return Ok(Some(if names.is_empty() {
                format!("No license needs borrowing: {} {} license(s) are free for {} lab user(s).", plan.free.unwrap_or(0), plan.name, plan.need.len())
            } else {
                format!("The lab borrows the {} license of {}. Dehydrate gives them back. {}", plan.name, names.join(", "), engine::licenses::MAILBOX_NOTE)
            }));
        }
        list => options.license_lenders = list.split(',').map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect(),
    }
    Ok(None)
}

/// A new lab gets the license the window would pick: the tenant's E7 (else
/// E5, else Agent 365) license, read with the remembered sign-in. Returns
/// what to say about it.
async fn first_license(state: &AppState, id: &str, options: &mut LabOptions) -> Result<String, String> {
    let skus = match resume(state, id).await {
        Ok(()) => {
            let list = crate::license_skus(state, id).await;
            save_rotated(state, id).await?;
            list
        }
        Err(e) => Err(e),
    };
    Ok(match skus.as_ref().map(|list| list.iter().find(|sku| sku.recommended)) {
        Ok(Some(sku)) => {
            options.license_sku_id = sku.sku_id.clone();
            format!("Lab users get {} ({} free). --license none assigns no license.", sku.sku_part_number, sku.available)
        }
        Ok(None) => "The tenant has no E7, E5 or Agent 365 license, so no license is assigned. Run licenses, then options --license <skuId> to choose one.".into(),
        Err(e) => format!("No license is assigned: the app could not read the tenant's licenses ({e}). Run licenses, then options --license <skuId>."),
    })
}

/// `cli licenses --lenders`: who could lend a license, and who is suggested.
pub(super) async fn lenders(state: &AppState, id: String) -> Result<(), String> {
    let plan = crate::license_plan_for(state, &id, None).await;
    save_rotated(state, &id).await?;
    let plan = plan?;
    print(&serde_json::to_value(&plan).unwrap_or_default());
    for line in borrow_lines(&plan) {
        println!("{line}");
    }
    Ok(())
}
