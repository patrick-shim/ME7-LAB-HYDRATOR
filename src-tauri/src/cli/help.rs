//! The help text: every action of the app window and the command that does
//! the same.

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
    ("scenario_run", "scenario-signals (or scenario-reset, waf-reset, identity-signals, identity-reset)"),
    ("scenario_alerts", "scenario-alerts"),
    ("hunting_records", "hunting-records [--name <case>] (hunting lists the cases)"),
    ("web_addresses", "web-addresses"),
    ("save_web_address_domain", "web-addresses --domain <your domain>|none [--juice-host <name>] [--juice-waf-host <name>] [--targets-name <name>]"),
    ("save_web_address_code", "web-addresses --host <host> --token <Perception's code>"),
    ("answer_web_addresses", "web-addresses --answer skip|verified"),
    ("save_dns_file", "web-addresses --file"),
    ("exposure_view", "exposure"),
    ("prove_owner", "exposure --action own --host <host> --token <Perception's token>"),
    ("let_tool_in", "exposure --action tool-address --address <public IPv4 address>|none"),
    ("exposure_action", "exposure --action discover|set-aside|session [--session <id>] (or stop|start --host <host>, or pen-test|protect --host <host> --yes)"),
    ("threat_article_look", "threat-article [--yes]"),
    ("playbook_runs", "playbook"),
    ("playbook_offer", "playbook --name <playbook>"),
    ("playbook_start", "playbook --name <playbook> [--target <value>] --yes"),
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
    ("resume_sign_in", "sign-in --remember (keeps it; every later command resumes it)"),
    ("cancel_sign_in", "sign-in (Ctrl+C cancels)"),
    ("cancel_setup", "setup (Ctrl+C cancels)"),
    ("waiting_sign_in", "sign-in (says that it waits for the browser)"),
    ("cancel_waiting_sign_in", "sign-in (Ctrl+C stops waiting for a browser sign-in)"),
    ("show_sign_in", "sign-in (run it again to open the sign-in once more)"),
    ("sign_out", "forget-sign-in"),
    ("list_subscriptions", "subscriptions"),
    ("select_subscription", "subscription --id <subscription>"),
    ("list_license_skus", "licenses"),
    ("license_plan", "licenses --lenders"),
    ("persona_catalog", "personas"),
    ("default_options", "options"),
    ("time_zones", "time-zones"),
    ("save_options", "options --personas/--license/--budget/--region/--vm/--vm-size/--shutdown/--time-zone/--desktop/--mcp/--agents/--agent-share/--juice/--juice-domain/--juice-host/--juice-token/--juice-waf/--juice-waf-host/--juice-waf-tier/--juice-waf-token/--dvwa/--webgoat/--targets-name/--targets-callback/--dvwa-token/--webgoat-token/--easm/--lab-domain/--lab-domain-email/--lab-domain-org/--threat-articles/--lab-tenant/--borrow/--scenarios/--identity"),
    ("scan_readiness", "readiness"),
    ("step_catalog", "steps"),
    ("plan_lab", "plan"),
    ("notices", "plan (its NOTICE lines)"),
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
    ("identity_removal", "identity-remove (lists what it would remove)"),
    ("remove_identity", "identity-remove --yes"),
    ("remove_tenant_setup", "remove-setup --yes"),
    ("setup_removal_blocker", "remove-setup --check-only"),
    ("grants_checked", "grants-checked"),
    ("open_external", "open --url <Microsoft page>"),
    ("stop_operation", "stop"),
    ("update_status", "update --check-only"),
    ("check_for_updates", "update"),
    ("set_auto_update", "update --auto on|off"),
    ("computer_check", "prereqs [--check-only] [--only <item>]"),
];

/// The command list: on stdout when asked for (`help`, so it pipes into
/// `more` or `Select-String`), on stderr after a usage error.
pub(super) fn usage(asked: bool) {
    let mut text = String::from("Every app action has a command (all but labs, language, add-lab, steps, personas, time-zones, open, session, forget-sign-ins, update, prereqs, restore-record and version take --lab <id>):\n");
    for (action, command) in PARITY {
        text.push_str(&format!("  {command:<70} {}\n", action.replace('_', " ")));
    }
    text.push_str("Also: confirm --step <step> (I've done it), forget-sign-ins (every lab on this computer), cost (same as billable), prereqs [--check-only] [--only <item>] [--skip-powershell] (PowerShell 7, modules, network), update [--check-only] [--auto on|off], version, restore-record --yes (a damaged lab journal, from its newest copy), hydrate --yes --until-ready, hydrate --yes --only <step,step> (just those steps), retry [--step <step>], log [--since 30m] [--follow], queries [--step <step>], juice-dns [--waf|--targets] [--wait], identity (the lab's Active Directory: 0 watched, 3 waiting, 1 failed or off), get --url [--write], check-edr-api, sign-in --remember.\n");
    text.push_str("While the app is open, these run through its window (you see them there); --local runs here instead. portal, session and readiness need the open window.");
    if asked {
        println!("{text}");
    } else {
        eprintln!("{text}");
    }
}
