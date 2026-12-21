//! Tests of the command line: parsing and usage, exit codes, teardown
//! headlines, --until-ready, the remembered sign-in's chunks, and that every
//! window action, command and documented option has its counterpart.

use super::{exit_code, main};
use super::args::{check_usage, parse_args, step_list, FLAG_OPTIONS, VALUE_OPTIONS};
use super::help::PARITY;
use super::output::{ascii_json, headlines, juice_lines, print_queries, turns};
use super::run::{needs_session, COMMANDS};
use super::sign_in::{checksum, parse_manifest, split_secret, WriteOrder};
use super::through_app::{app_command, WINDOW_NOT_SIGNED_IN};
use super::until_ready::{is_refusal, summary, summary_line};
use crate::engine;
use crate::engine::journal::StepState;

/// The command line's source, all its files.
fn cli_source() -> String {
    [include_str!("mod.rs"), include_str!("args.rs"), include_str!("help.rs"), include_str!("output.rs"), include_str!("run.rs"), include_str!("sign_in.rs"), include_str!("through_app.rs"), include_str!("until_ready.rs"), include_str!("updates.rs"), include_str!("tests.rs")].concat()
}

#[test]
fn teardown_headlines_fail_while_money_may_still_be_spent() {
    use serde_json::json;
    let clean = json!({"removed": ["x"], "residuals": [{"label": "TAP policy", "reason": "Kept: you chose to leave it.", "portalUrl": null}]});
    assert!(headlines("dehydrate", &clean).is_ok());
    let billing = json!({"removed": [], "residuals": [{"label": "Azure resource group rg", "reason": "Still costs money. Run sweep.", "portalUrl": null}]});
    assert!(headlines("dehydrate", &billing).unwrap_err().starts_with("Still billing"));
    let unknown = json!({"removed": [], "residuals": [{"label": "Billing check: could not check (Azure resources: 403)", "reason": "Could not check", "portalUrl": null}]});
    assert!(headlines("remove-billable", &unknown).is_err());
    let failed = json!({"removed": [], "residuals": [{"label": "Group", "reason": "HTTP 500", "portalUrl": null}]});
    assert!(headlines("dehydrate", &failed).is_err());
    // Removing another lab's objects ends with the same verdicts, and fails when anything is left.
    assert!(headlines("remove-lab", &unknown).is_err());
    assert!(headlines("remove-lab", &json!({"removed": ["x"], "residuals": []})).is_ok());
    // Remove Active Directory: a sensor record left to the portal is clean; a group not deleted is not.
    let portal = json!({"removed": ["Active Directory resource group rg-e7lab-abc123-identity"], "residuals": [{"label": "Defender for Identity sensor record of e7dc-abc123", "reason": "Delete it in the Defender portal.", "portalUrl": "https://security.microsoft.com/settings/identities?tabid=sensor"}]});
    assert!(headlines("identity-remove", &portal).is_ok());
    assert!(headlines("identity-remove", &failed).is_err());
    // Perception may bill where nobody can read: not confirmed clean, never "nothing billable".
    let out_of_view = json!({"removed": [], "residuals": [{"label": "Perception", "reason": format!("{} (it may be a subscription you cannot read).", crate::engine::PERCEPTION_OUT_OF_VIEW_START), "portalUrl": "https://security.microsoft.com/"}]});
    assert!(headlines("dehydrate", &out_of_view).unwrap_err().starts_with("Could not check whether anything still costs money"));
    // Kept on purpose and still billing: clean, said honestly.
    let kept_billing = json!({"removed": [], "residuals": [{"label": "Defender CSPM", "reason": crate::engine::KEPT_BILLING, "portalUrl": null}]});
    assert!(headlines("dehydrate", &kept_billing).is_ok());
    assert!(headlines("sweep", &json!({"leftovers": [], "unchecked": []})).is_ok());
    assert!(headlines("sweep", &json!({"leftovers": [], "unchecked": ["Intune scripts: 403"]})).is_err());
    assert!(headlines("sweep", &json!({"leftovers": [{"kind": "k", "name": "n"}], "unchecked": [], "report": {"removed": [], "left": [["k n", "403"]]}})).is_err());
    // Azure still at a delete: nothing failed, and nothing is confirmed gone
    // either. As after Dehydrate, the command does not end as done.
    let deleting = headlines("sweep", &json!({"leftovers": [{"kind": "k", "name": "n"}], "unchecked": [], "report": {"removed": [], "left": [], "deleting": [["k n", "Still being deleted:"]]}})).unwrap_err();
    assert_eq!(deleting, "Azure is still deleting some of the leftovers.");
    assert_eq!(headlines("dehydrate", &json!({"removed": [], "residuals": [{"label": "Resource group", "reason": format!("{} Azure is still deleting it.", crate::engine::STILL_DELETING), "portalUrl": null}]})).unwrap_err(), "Azure is still deleting some of the lab.");
}

#[test]
fn a_look_says_what_azure_is_deleting_and_never_to_remove_it() {
    use super::output::{found_line, look_advice};
    use serde_json::json;
    let group = json!({"kind": "Azure resource group (being deleted)", "name": "rg-e7lab-20261221-2100", "deleteUrl": null, "billable": true});
    let resource = json!({"kind": "Azure resource (Microsoft.Cdn/profiles, being deleted)", "name": "afd-e7lab", "deleteUrl": null, "billable": true});
    let script = json!({"kind": "Intune script", "name": "E7 Lab 20261221-2100 onboarding", "deleteUrl": "https://graph.microsoft.com/beta/x", "billable": false});
    assert_eq!(found_line(&group, true), "STILL BEING DELETED Azure resource group: rg-e7lab-20261221-2100");
    assert_eq!(found_line(&resource, true), "STILL BEING DELETED Azure resource (Microsoft.Cdn/profiles): afd-e7lab");
    assert_eq!(found_line(&script, true), "LEFTOVER Intune script: E7 Lab 20261221-2100 onboarding");
    // With --remove the report says what became of it; the list stays what was found.
    assert_eq!(found_line(&group, false), "LEFTOVER Azure resource group (being deleted) (costs money): rg-e7lab-20261221-2100");
    // Only what Azure is deleting: nothing to remove, so no advice to remove.
    let only = look_advice(0, 2, true);
    assert_eq!(only.len(), 1, "{only:?}");
    assert!(only[0].starts_with("ALMOST CLEAN: Azure is still deleting 2 item(s)") && !only[0].contains("--remove"), "{only:?}");
    // Something else is left, or a place was not read: not almost clean.
    let mixed = look_advice(1, 1, true);
    assert_eq!(mixed[0], "Run again with --remove --yes to delete them.");
    assert!(mixed[1].starts_with("Azure is still deleting 1 item(s)") && !mixed[1].contains("ALMOST CLEAN"), "{mixed:?}");
    assert!(!look_advice(0, 1, false).iter().any(|line| line.contains("ALMOST CLEAN") || line.contains("--remove")));
    assert_eq!(look_advice(3, 0, true), ["Run again with --remove --yes to delete them."]);
    // A look that worked ends as done; the lines above say what is left.
    assert!(headlines("sweep", &json!({"leftovers": [group], "unchecked": []})).is_ok());
}

#[test]
fn a_leftover_s_reason_names_the_command_not_a_button() {
    use super::output::sweep_reason;
    for again in ["Remove leftovers again", "the same command again"] {
        assert_eq!(sweep_reason(&format!("Still being deleted: Azure is still deleting it. Choose {again} in 15 minutes to confirm it is gone.")), "Still being deleted: Azure is still deleting it. Run the same command again in 15 minutes to confirm it is gone.");
        assert_eq!(sweep_reason(&format!("Microsoft answered 409: wait a few minutes, then choose {again}.")), "Microsoft answered 409: wait a few minutes, then run the same command again.");
        assert_eq!(sweep_reason(&format!("Not tried: the network was lost. {again} once that is fixed.")), "Not tried: the network was lost. Run the same command again once that is fixed.");
    }
}

#[test]
fn commands_the_uninstaller_runs_need_no_lab_and_no_sign_in() {
    // The uninstaller runs `cli forget-sign-ins` with no --lab.
    assert!(!needs_session("forget-sign-ins"));
    assert!(!needs_session("forget-sign-in"));
    assert!(needs_session("access-pass"));
    let installer = include_str!("../../installer/installer.nsi");
    assert!(installer.contains("cli forget-sign-ins'"), "the uninstaller still runs forget-sign-ins");
}

#[test]
fn waiting_for_you_has_its_own_exit_code() {
    assert_eq!(exit_code("Waiting for you on: defender-portal"), 3);
    assert_eq!(exit_code("Not confirmed yet: Finish this step in the portal"), 3);
    assert_eq!(exit_code(&format!("{} You are not a Global Administrator.", crate::engine::preflight::STOP)), 3);
    assert_eq!(exit_code("Failed after 3 attempts: foundry-account"), 1);
    assert_eq!(exit_code("Unknown command hydrat."), 2);
    assert_eq!(exit_code("Missing --lab."), 2);
    assert_eq!(exit_code("Unknown step sentinal. See `steps`."), 2);
}

#[test]
fn a_missing_lab_names_the_labs_to_choose_from() {
    let dir = std::env::temp_dir().join(format!("e7lab-missing-lab-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    let store = crate::profiles::ProfileStore::new(&dir);
    let none = super::missing_lab(&store);
    assert!(none.starts_with("Missing --lab.") && none.contains("add-lab --tenant"), "{none}");
    let profile = store.for_tenant("contoso.onmicrosoft.com").unwrap();
    let id = store.upsert(profile).unwrap().lab_id;
    let some = super::missing_lab(&store);
    assert!(some.contains(&format!("{id} (contoso.onmicrosoft.com)")) && some.ends_with("Add --lab <id>."), "{some}");
    assert_eq!(exit_code(&some), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mistakes_are_named_before_anything_signs_in() {
    let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let check = |a: &[&str]| check_usage(&parse_args(&v(a)).unwrap());
    assert_eq!(check(&["dehydate", "--lab", "abc123"]).unwrap_err(), "Unknown command dehydate.");
    assert_eq!(check(&["retry", "--lab", "abc123", "--step", "sentinal"]).unwrap_err(), "Unknown step sentinal. See `steps`.");
    assert!(check(&["hydrate", "--lab", "abc123", "--only", "sentinel, gsa-client"]).is_ok(), "spaces after commas are fine");
    assert!(check(&["hydrate", "--lab", "abc123", "--only", " , "]).unwrap_err().starts_with("Missing --only"));
    assert_eq!(step_list("sentinel, gsa-client,"), ["sentinel", "gsa-client"]);
    assert!(check(&["save-cost", "--lab", "abc123", "--yes"]).is_ok());
    assert!(check(&["prereqs", "--only", "module:ExchangeOnlineManagement"]).is_ok(), "a computer check row, not a step");
    assert_eq!(main(v(&["--help"])), 0);
    assert_eq!(main(v(&["version"])), 0);
    assert_eq!(main(v(&["--version"])), 0);
    assert_eq!(main(v(&["helpp"])), 2);
    // Every command the code answers is known, and every known one is answered.
    let source = cli_source();
    let start = source.find("async fn run(mut args: Args)").unwrap();
    let body = &source[start..source[start..].find("\n/// Every command name").unwrap() + start];
    for command in COMMANDS {
        let quoted = format!("\"{command}\"");
        assert!(body.contains(&quoted) || source.contains(&format!("{quoted} =>")), "{command} is not handled");
    }
    for line in body.lines().filter(|l| l.starts_with("        \"") && l.contains("=>")) {
        for name in line.split("=>").next().unwrap().split('|').map(|n| n.trim().trim_matches('"')).filter(|n| !n.contains(' ') && !n.is_empty()) {
            assert!(COMMANDS.contains(&name) || name == "other", "{name} is handled but not in COMMANDS");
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
    let yours = turns(&steps, &[], false);
    assert_eq!(yours, vec!["defender-portal", "gsa-tenant"]);
    assert_eq!(exit_code(&format!("Waiting for you on: {}", yours.join(", "))), 3);
    // retry --step sentinel: an old blocked row of another step is not this run's.
    assert!(turns(&steps, &["sentinel".to_owned()], false).is_empty());
    assert_eq!(turns(&steps, &["gsa-tenant".to_owned()], false), vec!["gsa-tenant"]);
    // The window's answer reads back as the same rows.
    let value = serde_json::to_value(&steps).unwrap();
    let read: Vec<StepRecord> = serde_json::from_value(value).unwrap();
    assert_eq!(turns(&read, &[], false), yours);
}

#[test]
fn until_ready_sums_up_only_the_steps_it_ran() {
    let journal = crate::engine::journal::Journal::in_memory().unwrap();
    journal.set_step("abc123", "lab-group", StepState::Failed, "Old failure").unwrap();
    journal.set_step("abc123", "sentinel", StepState::Done, "").unwrap();
    let (done, waiting, failed) = summary(&journal, "abc123", &["sentinel".to_owned()]).unwrap();
    assert_eq!((done, waiting.len(), failed.len()), (1, 0, 0));
    let (_, _, failed) = summary(&journal, "abc123", &[]).unwrap();
    assert_eq!(failed.len(), 1);
    // A plain hydrate ends with the same line; a blocked step waits for you too.
    journal.set_step("abc123", "licenses", StepState::Pending, &format!("{}No free license.", crate::engine::BLOCKED)).unwrap();
    let total = crate::engine::steps::catalog().len();
    assert_eq!(summary_line(&journal, "abc123", &[]).unwrap(), format!("SUMMARY 1 of {total} steps done, 1 waiting for you, 1 failed"));
    assert_eq!(summary_line(&journal, "abc123", &["sentinel".to_owned()]).unwrap(), "SUMMARY 1 of 1 step done, 0 waiting for you, 0 failed");
}

#[test]
fn only_real_refusals_stop_until_ready_and_a_slow_vm_is_retried() {
    assert!(is_refusal("This run starts about US$90 a month in Azure charges. Run again with --yes to go ahead."));
    assert!(is_refusal(&crate::lablock::acquire("refusal-test", "Hydrate").and_then(|_l| crate::lablock::acquire("refusal-test", "Hydrate").map(|_| ())).unwrap_err()));
    assert!(!is_refusal("VM deployment is still running after 50 minutes. Choose Continue hydrating later to check again."));
    assert!(!is_refusal("Sign in first."));
    assert!(is_refusal("Sign in to this lab's tenant first."));
    assert!(is_refusal(&format!("{} abc123. Sign in there on Connect.", WINDOW_NOT_SIGNED_IN)));
    assert!(is_refusal("The stored sign-in could not be resumed. Sign in again: choose Sign in on Connect in the app window, or run cli sign-in --lab <id> --remember on the command line. AADSTS700082: expired."));
    assert!(!is_refusal("The stored sign-in could not be resumed. Sign in again: choose Sign in on Connect in the app window, or run cli sign-in --lab <id> --remember on the command line. Could not reach login.microsoftonline.com (network, proxy or timeout)."));
    assert!(!is_refusal("The app did not answer."));
}

/// Every window action has a command-line command, and every command
/// named in the table is one the command line understands.
#[test]
fn every_window_action_has_a_command_line_command() {
    let lib = include_str!("../lib.rs");
    let start = lib.find("generate_handler![").expect("handler list") + "generate_handler![".len();
    let end = start + lib[start..].find(']').unwrap();
    // Registered by their path under commands/; the window calls them by name.
    let actions: Vec<&str> = lib[start..end].split(',').map(|s| s.rsplit("::").next().unwrap().trim()).filter(|s| !s.is_empty()).collect();
    assert!(actions.len() > 30);
    for action in &actions {
        assert!(PARITY.iter().any(|(a, _)| a == action), "The window action {action} has no command-line command: add one and a row to PARITY.");
    }
    let cli = cli_source();
    for (action, command) in PARITY {
        assert!(actions.contains(action), "PARITY names {action}, which the window no longer has.");
        let name = command.split_whitespace().next().unwrap();
        assert!(cli.contains(&format!("\"{name}\" =>")) || cli.contains(&format!("\"{name}\" |")) || cli.contains(&format!("| \"{name}\"")), "{name} is not a command-line command.");
    }
}

#[test]
fn every_command_is_in_the_command_line_guide() {
    let guide = include_str!("../../../docs/cli.md");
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
    // cost is Save cost's list: with the window open, the window counts its licenses.
    assert_eq!(app_command(&parse_args(&v(&["cost", "--lab", "abc123"])).unwrap()), Some("billable"));
    assert_eq!(app_command(&parse_args(&v(&["save-cost", "--lab", "abc123", "--yes"])).unwrap()), Some("remove-billable"));
    // Remove Active Directory runs in the open window; without --yes it only lists, here.
    assert_eq!(app_command(&parse_args(&v(&["identity-remove", "--lab", "abc123", "--yes"])).unwrap()), Some("identity-remove"));
    assert_eq!(app_command(&parse_args(&v(&["identity-remove", "--lab", "abc123"])).unwrap()), None);
    assert!(crate::control::COMMANDS.iter().any(|(c, _)| *c == "identity-remove"));
    assert_eq!(app_command(&parse_args(&v(&["portal", "--lab", "abc123", "--step", "defender-portal"])).unwrap()), Some("portal"));
    assert_eq!(app_command(&parse_args(&v(&["status", "--lab", "abc123"])).unwrap()), None, "status reads files and needs no app");
    assert_eq!(app_command(&parse_args(&v(&["forget-sign-in", "--lab", "abc123"])).unwrap()), Some("sign-out"), "the open window is signed out too, so it does not keep the sign-in again");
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
    // PowerShell drops an empty "": the next option is never taken as the value.
    assert_eq!(parse_args(&v(&["options", "--lab", "abc123", "--juice-token", "--local"])).unwrap_err(), "--juice-token needs a value.");
    assert_eq!(parse_args(&v(&["options", "--juice-token", "--lab", "abc123"])).unwrap_err(), "--juice-token needs a value.");
    // Free text may still start with dashes.
    assert_eq!(parse_args(&v(&["agent-chat", "--lab", "abc123", "--message", "--what is this?"])).unwrap().value("message"), Some("--what is this?"));
    assert!(parse_args(&v(&["juice-dns", "--lab", "abc123", "--wait"])).is_ok());
    assert!(needs_session("juice-dns"));
    let options = engine::LabOptions { juice_shop: true, juice_domain: "contoso.com".into(), juice_host: "juice".into(), ..crate::initial_options() };
    let lines = juice_lines(&engine::juice::expected_records(&options, "app.azurecontainerapps.io", ""));
    assert!(lines[0].starts_with("WAITING") && lines[0].contains("CNAME") && lines[0].contains("app.azurecontainerapps.io"), "{}", lines[0]);
    assert!(lines[1].contains("(not known yet)") && lines[2].contains("(optional)"));
    let docs = include_str!("../../../docs/cli.md");
    assert!(docs.contains("`juice-dns") && docs.contains("--juice-domain"));
}

#[test]
fn queries_need_no_sign_in_and_know_the_steps() {
    assert!(!needs_session("queries"));
    assert!(parse_args(&v(&["queries", "--lab", "abc123", "--step", "local-agents"])).is_ok());
    assert!(print_queries(Some("no-such-step"), None, None).unwrap_err().contains("Unknown step"));
    assert!(print_queries(Some("local-agents"), Some(&engine::hunting::LabVms::new("abc123", None)), None).is_ok());
    assert!(print_queries(Some("identity-signals"), None, Some("abc123")).is_ok());
    // The signals step's queries, wherever the window and the command line show them.
    let queries = engine::identity::step_queries("identity-signals", "abc123");
    assert_eq!(queries.len(), 2);
    assert!(queries.iter().all(|q| q.text.contains("e7dc-abc123")), "{queries:?}");
    assert!(engine::identity::step_queries("identity-sensor", "abc123").is_empty());
    assert!(include_str!("../../../docs/cli.md").contains("`queries"));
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
    let guides = [
        include_str!("../../../docs/cli.md"),
        include_str!("../../../docs/support.md"),
        include_str!("../../../README.md"),
        include_str!("../../../docs/guide.md"),
        include_str!("../../../docs/lab-reference.md"),
        include_str!("../../../docs/perception.md"),
        include_str!("../../../docs/install-for-colleagues.md"),
        include_str!("../../../docs/setup.md"),
        include_str!("../../../docs/follow-up-guide.md"),
    ];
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
fn saves_of_the_kept_sign_in_run_one_at_a_time_and_the_newest_wins() {
    let order = WriteOrder::new();
    let log = std::sync::Mutex::new(Vec::new());
    let write = |what: &'static str| { let log = &log; move || { log.lock().unwrap().push(what); Ok(()) } };
    // A renewal saved off the async thread waits; Sign out comes after it was asked for.
    let renewed = order.ticket();
    let signed_out = order.ticket();
    assert_eq!(order.store("ccb502", signed_out, write("forget")), Ok(true));
    assert_eq!(order.store("ccb502", renewed, write("old token")), Ok(false), "a late save does not bring the sign-in back");
    // Another lab keeps its own order; a newer save goes in.
    assert_eq!(order.store("bdc805", renewed, write("other lab")), Ok(true));
    let newer = order.ticket();
    assert_eq!(order.store("ccb502", newer, write("new sign-in")), Ok(true));
    assert_eq!(*log.lock().unwrap(), vec!["forget", "other lab", "new sign-in"]);
    // A failed write leaves the last good one as the newest.
    let failed = order.ticket();
    assert!(order.store("ccb502", failed, || Err("locked".to_string())).is_err());
    assert_eq!(order.store("ccb502", newer, write("again")), Ok(true));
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

#[test]
fn remove_setup_runs_in_the_open_window_and_a_repeated_dehydrate_names_what_is_already_undone() {
    use super::through_app::tenant_choice;
    // The window has the sign-in; --check-only stays here (it reads only this computer's record).
    assert_eq!(app_command(&parse_args(&v(&["remove-setup", "--lab", "abc123"])).unwrap()), Some("remove-setup"));
    assert_eq!(app_command(&parse_args(&v(&["remove-setup", "--lab", "abc123", "--check-only"])).unwrap()), None);
    assert!(crate::control::COMMANDS.iter().any(|(c, _)| *c == "remove-setup"));

    let home = engine::TenantWideItem { step_id: "juice-home".into(), title: "Juice Shop home".into(), affects: String::new(), billing: false, default_undo: false, changes: vec![] };
    let args = parse_args(&v(&["dehydrate", "--lab", "abc123", "--yes", "--undo-tenant-wide", "mdm-scope,perception-agents"])).unwrap();
    assert_eq!(tenant_choice(&args, std::slice::from_ref(&home)).unwrap(), Vec::<String>::new(), "undone by the last Dehydrate: run again, keep the rest");
    let args = parse_args(&v(&["dehydrate", "--lab", "abc123", "--yes", "--undo-tenant-wide", "mdm-scope,juice-home"])).unwrap();
    assert_eq!(tenant_choice(&args, std::slice::from_ref(&home)).unwrap(), vec!["juice-home"]);
    let args = parse_args(&v(&["dehydrate", "--lab", "abc123", "--yes", "--undo-tenant-wide", "mdm-scop"])).unwrap();
    assert!(tenant_choice(&args, std::slice::from_ref(&home)).unwrap_err().starts_with("'mdm-scop' is not one of"), "a typo is still refused");
}

/// Seen live on Korean Windows: a script that kept the JSON in a variable
/// read it in code page 949 and could not parse it. Written for a pipe, it
/// holds only ASCII and parses back to the same text.
#[test]
fn json_for_a_pipe_holds_only_ascii_and_means_the_same() {
    let value = serde_json::json!({"shortDescription": "시스템 관리자용 앱", "ja": "日本語のアプリ", "emoji": "🙂", "quote": "\"a\\b\"", "plain": "E7 Lab helpdesk"});
    let text = ascii_json(&serde_json::to_string_pretty(&value).unwrap());
    assert!(text.is_ascii(), "{text}");
    assert!(text.contains("\\ud83d\\ude42"), "a character outside the BMP is a surrogate pair: {text}");
    assert_eq!(serde_json::from_str::<serde_json::Value>(&text).unwrap(), value);
}

#[test]
fn prereqs_waits_for_a_running_step_before_every_way_it_installs() {
    use super::updates::waits_for_a_run;
    let said = waits_for_a_run(false, Some("Hydrate of lab 20261221-2100")).expect("a run holds the install back");
    assert!(said.starts_with("Hydrate of lab 20261221-2100 is running on this computer") && said.contains("--check-only"), "{said}");
    assert_eq!(crate::engine::readable_message(&said), said);
    // Looking installs nothing, and with nothing running there is nothing to wait for.
    assert_eq!(waits_for_a_run(true, Some("Hydrate of lab 20261221-2100")), None);
    assert_eq!(waits_for_a_run(false, None), None);
    // --skip-powershell runs the module script, which installs too: the wait comes first.
    let source = include_str!("updates.rs");
    let body = &source[source.find("pub(super) async fn prereqs(").expect("the prereqs command")..];
    let (wait, skip) = (body.find("waits_for_a_run(").expect("the wait"), body.find("args.flag(\"skip-powershell\")").expect("the module-only way"));
    assert!(wait < skip, "the wait for a running step must come before --skip-powershell");
}

#[test]
fn the_command_line_names_commands_where_the_window_names_buttons() {
    use super::output::for_command_line;
    let role = "If the role is eligible for you in Privileged Identity Management, activate it (Entra admin center > Identity governance > Privileged Identity Management > My roles), then choose Sign in again on Connect. Otherwise choose Sign in again and use the lab tenant's admin account.";
    let said = for_command_line(role, Some("20261221-2100"));
    assert!(said.contains("then run cli sign-in --lab 20261221-2100 --remember again") && !said.contains("Connect") && !said.contains("choose"), "{said}");
    for (window, command) in [
        ("To add PowerShell 7, choose Install on this row (Windows asks for administrator approval).", "run cli prereqs --only powershell"),
        ("Optional: Install on this row updates it (Windows asks for administrator approval).", "cli prereqs --only powershell updates it"),
        ("Not installed. Fix everything installs it for your user account.", "cli prereqs installs it"),
        ("This check did not get an answer for it. Choose Check again.", "Run cli prereqs again."),
        ("PowerShell 7 is optional: choose Fix everything to ask again, or carry on without it.", "run cli prereqs --only powershell to ask again"),
        ("In the app, open This computer and choose Fix everything (it installs Microsoft's signed PowerShell 7 package).", "Run cli prereqs (it installs"),
    ] {
        let said = for_command_line(window, None);
        assert!(said.contains(command), "{said}");
        assert!(!said.contains("on this row") && !said.contains("Fix everything") && !said.contains("Check again"), "{said}");
    }
    // Words that name no button stay as they are.
    assert_eq!(for_command_line("Version 7.4.6.", None), "Version 7.4.6.");
}
