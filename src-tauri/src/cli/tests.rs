//! Tests of the command line: parsing and usage, exit codes, teardown
//! headlines, --until-ready, the remembered sign-in's chunks, and that every
//! window action, command and documented option has its counterpart.

use super::{exit_code, main};
use super::args::{check_usage, parse_args, step_list, FLAG_OPTIONS, VALUE_OPTIONS};
use super::help::PARITY;
use super::output::{ascii_json, headlines, juice_lines, print_queries, turns};
use super::run::{needs_session, COMMANDS};
use super::sign_in::{checksum, first_error, parse_manifest, split_secret, WriteOrder};
use super::through_app::{app_command, needs_yes, WINDOW_NOT_SIGNED_IN};
use super::until_ready::{is_refusal, summary, summary_line};
use crate::engine;
use crate::engine::journal::StepState;

/// One function of a source file: from its name to the end of its body.
fn function(source: &str, name: &str) -> String {
    let source = source.replace("\r\n", "\n");
    let from = source.find(&format!("fn {name}(")).unwrap_or_else(|| panic!("{name}"));
    let end = source[from..].find("\n}\n").unwrap_or_else(|| panic!("the end of {name}"));
    source[from..from + end].to_owned()
}

/// The command line's source, all its files.
fn cli_source() -> String {
    [include_str!("mod.rs"), include_str!("args.rs"), include_str!("help.rs"), include_str!("output.rs"), include_str!("run.rs"), include_str!("setup.rs"), include_str!("options.rs"), include_str!("runs.rs"), include_str!("cleanup.rs"), include_str!("pages.rs"), include_str!("sign_in.rs"), include_str!("through_app.rs"), include_str!("until_ready.rs"), include_str!("updates.rs"), include_str!("tests.rs")].concat()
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
    let (lines, problems) = super::output::cleanup_lines("dehydrate", &kept_billing);
    assert_eq!((lines.as_slice(), problems.len()), (["KEPT BILLING what you chose to keep still costs money: Defender CSPM".to_owned(), format!("KEPT Defender CSPM: {}", crate::engine::KEPT_BILLING), "CLEAN apart from 1 change(s) kept on purpose".to_owned()].as_slice(), 0));
    // A setting you turned on yourself for the lab that is still on (Defender
    // for Servers for the subscription): no failure, but never "nothing billable".
    let left_on = json!({"removed": ["x"], "residuals": [{"label": crate::engine::identity::PLAN_REMINDER, "reason": crate::engine::identity::PLAN_LEFT_ON, "portalUrl": "https://portal.azure.com/"}]});
    for command in ["dehydrate", "remove-billable", "identity-remove"] {
        let (lines, problems) = super::output::cleanup_lines(command, &left_on);
        assert!(problems.is_empty(), "{command}: {problems:?}");
        assert!(!lines.iter().any(|l| l.contains("NOTHING BILLABLE")), "{command}: {lines:?}");
        assert_eq!(lines[0], "LEFT ON Defender for Servers turned on for the subscription: you turned Defender for Servers on for the whole subscription when the lab's Active Directory servers needed it, and it bills every server in the subscription while it is on. If nothing else needs it, turn it off: Azure portal > Microsoft Defender for Cloud > Environment settings > the lab's subscription > Servers: Off.", "{command}");
        assert_eq!(lines.get(1).map(String::as_str), (command != "remove-billable").then_some("CLEAN"), "{command}: {lines:?}");
    }
    assert_eq!(super::output::cleanup_lines("dehydrate", &json!({"removed": ["x"], "residuals": []})).0, ["NOTHING BILLABLE LEFT", "CLEAN"]);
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

/// remove-setup run through the open app gets the app's words, which name
/// its button: the command line says the command, as a run here does.
#[test]
fn a_removal_run_through_the_app_names_the_command_not_the_button() {
    use super::output::removal_for_command_line;
    for error in [
        crate::auth::SETUP_SIGN_IN_TIMED_OUT,
        "Could not open your default browser. Check your default browser settings and retry sign-in.",
        "Microsoft did not let you in (Microsoft said: access_denied). Check that you picked the lab tenant's admin account, not your everyday work account, and finish any extra verification Microsoft asks for. Then sign in again.",
        "Microsoft did not finish the sign-in. Could not reach login.microsoftonline.com (network, proxy or timeout). Check the network connection (Wi-Fi, VPN or proxy), then sign in again.",
        "Could not read the callback address.",
        "Tenant setup finished without a result. Look at the Setup log for the error, then choose Set up tenant again.",
    ] {
        // What the app answers, and what a run on the command line itself says.
        let window = crate::bootstrap::removal_message(error, None);
        let here = crate::bootstrap::removal_message(error, Some("20261221-2100"));
        assert_eq!(removal_for_command_line(&window, "20261221-2100"), here, "from: {window}");
    }
}

/// Every sentence the engine puts a leftover removal's retry in reads as a
/// command line instruction: the engine words it for a button, which the
/// command line does not have.
#[test]
fn a_leftover_s_reason_names_the_command_not_a_button() {
    use super::output::{reason_here, sweep_reason};
    use crate::engine::cleanup_reason;
    let lab = "20261221-2100";
    // What Microsoft answers, as the API client words it.
    let refused = |status: u16, code: &str| format!("Permission required: DELETE /v1.0/groups/g1 returned {status} ({code}): Not allowed.");
    // Through the open app ("Remove leftovers again"), run here ("the same command again"), and another lab's objects.
    for again in ["Remove leftovers again", "the same command again", "Remove lab 20270102-0900's objects again"] {
        let said = |reason: &str| if again.starts_with("Remove leftovers") { sweep_reason(reason) } else { reason_here(reason, again, lab) };
        for (reason, here) in [
            (format!("Still being deleted: Azure is still deleting it. Choose {again} in 15 minutes to confirm it is gone."), "Still being deleted: Azure is still deleting it. Run the same command again in 15 minutes to confirm it is gone."),
            (format!("Microsoft answered 409: wait a few minutes, then choose {again}."), "Microsoft answered 409: wait a few minutes, then run the same command again."),
            (format!("Not tried: the network was lost. {again} once that is fixed."), "Not tried: the network was lost. Run the same command again once that is fixed."),
            (format!("Not tried: the network was lost. They stay on the record: {again} once that is fixed, and it picks up from there."), "Not tried: the network was lost. They stay on the record: run the same command again once that is fixed, and it picks up from there."),
            (format!("Azure took the delete, but the network or your sign-in was lost before the app could read whether it is gone. Choose {again} once Azure can be read: it looks again."), "Azure took the delete, but the network or your sign-in was lost before the app could read whether it is gone. Run the same command again once Azure can be read: it looks again."),
            // A copy left in the recycle bin, and a persona whose roles were taken off.
            (cleanup_reason("Deleted, but it is still in the recycle bin. Choose Dehydrate lab again to purge it.", again), "Deleted, but it is still in the recycle bin. Run the same command again to purge it."),
            (cleanup_reason("Deleted, but could not purge it (HTTP 400). Choose Dehydrate lab again to purge it.", again), "Deleted, but could not purge it (HTTP 400). Run the same command again to purge it."),
            (cleanup_reason("Its 2 admin role(s) were taken off; choose Dehydrate lab again in a few minutes.", again), "Its 2 admin role(s) were taken off; run the same command again in a few minutes."),
        ] {
            assert_eq!(said(&reason), here, "from: {reason}");
            // Said once, it stays as it is: the closing lines go over a reason again.
            assert_eq!(sweep_reason(here), here);
        }
        // A refused sign-in and a missing permission: Connect's buttons are the window's.
        let signed_out = said(&cleanup_reason(&refused(401, "InvalidAuthenticationToken"), again));
        let no_permission = said(&cleanup_reason(&refused(403, "Authorization_RequestDenied"), again));
        if again.starts_with("Remove leftovers") {
            // The open app ran it, and its window has Connect.
            assert!(signed_out.ends_with("Choose Sign in again on Connect, then run the same command again."), "{signed_out}");
            assert!(no_permission.ends_with("or choose Set up this tenant again on Connect, then run the same command again."), "{no_permission}");
        } else {
            assert!(signed_out.ends_with("Run cli sign-in --lab 20261221-2100 --remember, then run the same command again."), "{signed_out}");
            assert!(no_permission.ends_with("or run cli setup --lab 20261221-2100, then run the same command again."), "{no_permission}");
        }
        for reason in [&signed_out, &no_permission] {
            assert!(!reason.contains(again) || again == "the same command again", "{reason}");
            assert!(!reason.contains("hoose the same") && !reason.contains(", then the same") && !reason.contains("Run run") && !reason.contains("run run"), "{reason}");
        }
    }
    // A sign-in that ended while a removal ran here: the sentences that name Connect name the commands.
    let lost = "Not tried: the network or your sign-in was lost (Microsoft refused the sign-in token for https://graph.microsoft.com, also a fresh one. If your sign-in expired or was revoked, choose Sign in again on Connect; if the lab app lacks a permission, choose Set up this tenant again there. Then run it again). the same command again once that is fixed.";
    let said = reason_here(lost, "the same command again", lab);
    assert!(said.contains("run cli sign-in --lab 20261221-2100 --remember; if the lab app lacks a permission, run cli setup --lab 20261221-2100. Then run it again). Run the same command again once that is fixed."), "{said}");
    let signed_out = reason_here("Not tried: the network or your sign-in was lost (Permission required: You were signed out. Sign in on Connect, then run it again). the same command again once that is fixed.", "the same command again", lab);
    assert!(signed_out.contains("You were signed out. Run cli sign-in --lab 20261221-2100 --remember, then run it again). Run the same command again"), "{signed_out}");
    // A renewal Microsoft refused: both of Connect's buttons become commands, not only the first.
    for (advice, here) in [
        ("Choose Set up this tenant again on Connect, then Sign in again there.", "Run cli setup --lab 20261221-2100, then run cli sign-in --lab 20261221-2100 --remember."),
        ("Choose Set up this tenant again on Connect so the lab app has its write permissions, then Sign in again there.", "Run cli setup --lab 20261221-2100 so the lab app has its write permissions, then run cli sign-in --lab 20261221-2100 --remember."),
        ("Choose Set up this tenant again on Connect so the lab app can create Foundry agents, then Sign in again there.", "Run cli setup --lab 20261221-2100 so the lab app can create Foundry agents, then run cli sign-in --lab 20261221-2100 --remember."),
        ("Sign in again and check the app's delegated permissions, admin consent, and Conditional Access requirements.", "Run cli sign-in --lab 20261221-2100 --remember again and check the app's delegated permissions, admin consent, and Conditional Access requirements."),
    ] {
        // Every sentence the sign-in writes for it, so a reworded one fails here.
        assert!(include_str!("../auth.rs").contains(advice), "auth.rs no longer writes: {advice}");
        let refused = format!("Permission required: For Microsoft Graph (write), access was refused for this sign-in. {advice} AADSTS65001: The user or administrator has not consented.");
        let said = reason_here(&cleanup_reason(&refused, "the same command again"), "the same command again", lab);
        assert!(said.contains(here), "{said}");
        assert!(!said.contains("Sign in again there") && !said.contains("on Connect"), "{said}");
    }
}

/// The closing lines of a cleanup say a retry as the command, like the
/// lines of a leftover removal: the engine words it for the window's button.
#[test]
fn a_cleanup_s_closing_lines_name_the_command_not_a_button() {
    use serde_json::json;
    for (command, button) in [("dehydrate", "Dehydrate lab again"), ("remove-billable", "Save cost again"), ("identity-remove", "Remove Active Directory again")] {
        // A lab resource group that could not be read, as the engine words it.
        let unread = engine::unread_group("Active Directory resource group rg-e7lab-identity", "timed out", &format!("Choose {button}."));
        assert_eq!(unread.reason, format!("Not read (timed out), so the app cannot tell whether this lab still has it. If it does, it still costs money. Choose {button}."));
        let value = json!({"removed": [], "residuals": [
            {"label": "Key vault kv-e7lab", "reason": format!("Deleted, but it is still in the recycle bin. Choose {button} to purge it."), "portalUrl": null},
            {"label": "Azure resource group rg-e7lab", "reason": format!("Still being deleted: Azure is still deleting it. Choose {button} in 15 minutes to confirm it is gone."), "portalUrl": null},
            unread,
        ]});
        let (lines, problems) = super::output::cleanup_lines(command, &value);
        assert!(lines.contains(&"NOT REMOVED Key vault kv-e7lab: Deleted, but it is still in the recycle bin. Run the same command again to purge it.".to_owned()), "{command}: {lines:?}");
        assert!(lines.contains(&"STILL BEING DELETED Azure resource group rg-e7lab: Still being deleted: Azure is still deleting it. Run the same command again in 15 minutes to confirm it is gone.".to_owned()), "{command}: {lines:?}");
        assert!(lines.iter().any(|line| line.starts_with("COULD NOT CHECK Active Directory resource group rg-e7lab-identity: ") && line.ends_with("Run the same command again.")), "{command}: {lines:?}");
        assert!(lines.iter().all(|line| !line.contains(button) && !line.contains("hoose")), "{command}: {lines:?}");
        // The group costs money if it is still there, and nothing else answers for it: never "nothing billable".
        assert!(!lines.iter().any(|line| line.contains("NOTHING BILLABLE")), "{command}: {lines:?}");
        assert!(problems.iter().any(|problem| problem == "Could not check whether anything still costs money."), "{command}: {problems:?}");
    }
    // What you chose to keep still bills, and that much is known whatever else could not be read.
    // Its line stays next to a lab resource group that was not read (Save cost keeping the licenses).
    let licenses = engine::Residual { label: "User Alex Kim holds a license".into(), reason: "Kept: you chose to keep the persona licenses, and they still cost money. To return them, run Save cost again with Also take the license back ticked (command line: save-cost without --keep-licenses).".into(), portal_url: None };
    assert_eq!(licenses.kind(), engine::ResidualKind::KeptBilling);
    let unread = engine::unread_group("Azure Front Door resource group rg-e7lab-juice-waf", "timed out", "Choose Save cost again.");
    let (lines, problems) = super::output::cleanup_lines("remove-billable", &json!({"removed": [], "residuals": [unread, licenses]}));
    assert!(lines[0].starts_with("COULD NOT CHECK Azure Front Door resource group rg-e7lab-juice-waf: ") && lines[0].ends_with("If it does, it still costs money. Run the same command again."), "{lines:?}");
    assert_eq!(lines[1..], [
        "KEPT BILLING what you chose to keep still costs money: User Alex Kim holds a license",
        "KEPT User Alex Kim holds a license: Kept: you chose to keep the persona licenses, and they still cost money. To return them, run save-cost --yes without --keep-licenses.",
        "NOT CONFIRMED CLEAN",
    ]);
    assert_eq!(problems, ["Could not check whether anything still costs money.", "Could not search every place that may hold the lab's objects."]);
    // It stays next to a bill that could not be read too (Dehydrate leaving a Defender plan).
    let value = json!({"removed": [], "residuals": [
        {"label": "Billing check: could not check (Azure resources: 403)", "reason": "Could not check", "portalUrl": null},
        {"label": "Defender CSPM", "reason": engine::KEPT_BILLING, "portalUrl": null},
    ]});
    let (lines, problems) = super::output::cleanup_lines("dehydrate", &value);
    assert_eq!(lines, [
        "COULD NOT CHECK Billing check: could not check (Azure resources: 403)".to_owned(),
        "KEPT BILLING what you chose to keep still costs money: Defender CSPM".to_owned(),
        format!("KEPT Defender CSPM: {}", engine::KEPT_BILLING),
        "NOT CONFIRMED CLEAN".to_owned(),
    ]);
    assert_eq!(problems, ["Could not check whether anything still costs money."]);
    // Grants that could not be checked cost nothing: the bill was read, and the line about it stays.
    let grants = json!({"removed": [], "residuals": [engine::unchecked_grants("Could not read the lab's list of grants.")]});
    let (lines, problems) = super::output::cleanup_lines("dehydrate", &grants);
    assert!(lines.contains(&"NOTHING BILLABLE LEFT".to_owned()) && lines.contains(&"NOT CONFIRMED CLEAN".to_owned()), "{lines:?}");
    assert_eq!(problems, ["Could not check every grant this lab made on another computer."]);
    // What Save cost could not read of the settings this lab turned on from another computer is not so:
    // a Defender plan may still be on, and the billing check finds a plan only through the lab's record.
    let settings = json!({"removed": [], "residuals": [engine::unchecked_billing("Could not read the lab's list of grants.")]});
    let (lines, problems) = super::output::cleanup_lines("remove-billable", &settings);
    assert!(lines[0].starts_with("COULD NOT CHECK settings this lab may have turned on from another computer: Could not read the lab's list of grants. Defender CSPM and Defender for Key Vault may still be on for the subscription"), "{lines:?}");
    assert_eq!(lines[1..], ["NOT CONFIRMED CLEAN"], "never nothing billable: {lines:?}");
    assert_eq!(problems, ["Could not check whether anything still costs money.", "Could not search every place that may hold the lab's objects."]);
    // Nor is the Active Directory group that could not be read at the end of a cleanup, as the
    // engine words it there: the sensor's record stays because the lab's servers may still be in Azure.
    let sensor_stays = "so the app did not delete Defender for Identity's record of the sensor: it stays while the lab's servers may still be in Azure.";
    assert!(include_str!("../engine/teardown.rs").contains(sensor_stays), "the cleanup no longer writes: {sensor_stays}");
    for (command, button) in [("dehydrate", "Dehydrate lab again"), ("remove-billable", "Save cost again"), ("identity-remove", "Remove Active Directory again")] {
        let unread = json!({"removed": [], "residuals": [{"label": "Could not check: Active Directory resource group rg-e7lab-abc123-identity", "reason": format!("Not read (timed out), {sensor_stays} Choose {button}."), "portalUrl": null}]});
        let (lines, problems) = super::output::cleanup_lines(command, &unread);
        assert_eq!(lines, [format!("COULD NOT CHECK Active Directory resource group rg-e7lab-abc123-identity: Not read (timed out), {sensor_stays} Run the same command again."), "NOT CONFIRMED CLEAN".to_owned()], "{command}");
        assert_eq!(problems, ["Could not check whether anything still costs money.", "Could not search every place that may hold the lab's objects."], "{command}");
    }
}

/// Save cost keeps only what still bills: a Defender plan or Front Door
/// that another lab still uses, the licenses of personas another lab shares.
/// Its closing lines then name what was kept and never say that nothing
/// billable is left, as the window does not. Dehydrate also keeps settings
/// that cost nothing, so a line it kept does not take that sentence away.
#[test]
fn save_cost_that_kept_something_for_another_lab_does_not_say_nothing_billable_is_left() {
    use super::output::cleanup_lines;
    use serde_json::json;
    // How Save cost words the two lines: a reworded one fails here.
    let save_cost = include_str!("../engine/billable.rs");
    assert!(save_cost.contains("\"Kept: lab {other} still uses it. Save cost or Dehydrate of lab {other} turns it off.\"") && save_cost.contains("\"Kept: another lab in this tenant still uses these personas.\""));
    for (label, reason) in [
        ("Defender for Cloud plan Servers", "Kept: lab def456 still uses it. Save cost or Dehydrate of lab def456 turns it off."),
        ("Persona licenses", "Kept: another lab in this tenant still uses these personas."),
    ] {
        let kept = engine::Residual { label: label.into(), reason: reason.into(), portal_url: None };
        assert_eq!(kept.kind(), engine::ResidualKind::Kept, "{reason}");
        let (lines, problems) = cleanup_lines("remove-billable", &json!({"removed": ["x"], "residuals": [kept]}));
        assert_eq!(lines, [format!("KEPT {label}: {reason}")]);
        assert!(problems.is_empty(), "nothing failed: {problems:?}");
    }
    // Save cost that kept nothing still says it, and so does a Dehydrate that kept a setting for another lab.
    assert_eq!(cleanup_lines("remove-billable", &json!({"removed": ["x"], "residuals": []})).0, ["NOTHING BILLABLE LEFT"]);
    let shared = json!({"removed": ["x"], "residuals": [{"label": "Group LAB", "reason": "Kept: still used by lab def456. It is removed when you dehydrate def456.", "portalUrl": null}]});
    assert_eq!(cleanup_lines("dehydrate", &shared).0, ["NOTHING BILLABLE LEFT", "KEPT Group LAB: Kept: still used by lab def456. It is removed when you dehydrate def456.", "CLEAN apart from 1 change(s) kept on purpose"]);
}

/// What was kept stays kept when the same command runs again: its line
/// names the command that removes it, not a retry and not the window's
/// choice, whether the cleanup ran here or in the open app.
#[test]
fn a_kept_line_names_the_command_that_removes_it() {
    use super::output::cleanup_lines;
    use crate::engine::{juice, juice_waf, Residual};
    use serde_json::json;
    let item = |label: String, reason: &str| Residual { label, reason: reason.to_owned(), portal_url: None };
    // How the engine ends these lines: a reworded sentence fails here.
    let choice = "To remove it, choose Dehydrate lab again and Remove.";
    for reason in [juice::HOME_KEPT, juice_waf::HOME_KEPT, juice_waf::HOME_KEPT_BILLING] {
        assert!(reason.ends_with(choice), "{reason}");
    }
    let value = json!({"removed": [], "residuals": [item(juice::Home::open_to("abc123", "")[0].label(), juice::HOME_KEPT), item(juice_waf::FrontDoor::open_to("abc123", "")[0].label(), juice_waf::HOME_KEPT)]});
    let (lines, problems) = cleanup_lines("dehydrate", &value);
    assert!(problems.is_empty(), "{problems:?}");
    assert!(lines.contains(&format!("KEPT {}: {}", juice::Home::open_to("abc123", "")[0].label(), juice::HOME_KEPT.replace(choice, "To remove it, run dehydrate --yes --undo-tenant-wide juice-home."))), "{lines:?}");
    assert!(lines.contains(&format!("KEPT {}: {}", juice_waf::FrontDoor::open_to("abc123", "")[0].label(), juice_waf::HOME_KEPT.replace(choice, "To remove it, run dehydrate --yes --undo-tenant-wide juice-waf-home."))), "{lines:?}");
    assert_eq!(lines.last().map(String::as_str), Some("CLEAN apart from 2 change(s) kept on purpose"));
    // Front Door once the billing check found it still there.
    let billing = json!({"removed": [], "residuals": [item(juice_waf::FrontDoor::open_to("abc123", "")[0].label(), juice_waf::HOME_KEPT_BILLING)]});
    let (billing, _) = cleanup_lines("dehydrate", &billing);
    assert_eq!(billing[0], format!("KEPT BILLING what you chose to keep still costs money: {}", juice_waf::FrontDoor::open_to("abc123", "")[0].label()));
    assert!(billing[1].starts_with("KEPT ") && billing[1].ends_with("To remove it, run dehydrate --yes --undo-tenant-wide juice-waf-home."), "{billing:?}");
    // Save cost told to keep the persona licenses.
    let ticked = "To return them, run Save cost again with Also take the license back ticked (command line: save-cost without --keep-licenses).";
    assert!(include_str!("../commands/dehydrate.rs").contains(ticked), "Save cost no longer writes: {ticked}");
    let licenses = json!({"removed": [], "residuals": [item("User Alex Kim holds a license".into(), &format!("Kept: you chose to keep the persona licenses, and they still cost money. {ticked}"))]});
    let (licenses, problems) = cleanup_lines("remove-billable", &licenses);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(licenses, ["KEPT BILLING what you chose to keep still costs money: User Alex Kim holds a license", "KEPT User Alex Kim holds a license: Kept: you chose to keep the persona licenses, and they still cost money. To return them, run save-cost --yes without --keep-licenses."]);
    for line in lines.iter().chain(&billing).chain(&licenses) {
        assert!(!line.contains("the same command again") && !line.contains("hoose") && !line.contains("ticked"), "{line}");
    }
    // What a kept line says without such a choice stays as written, and another item's retry is still the command.
    let mixed = json!({"removed": [], "residuals": [
        item("TAP policy".into(), "Kept: you chose to leave it. It applies to everyone. You can undo it later from Dehydrate."),
        item("Key vault kv-e7lab".into(), "Deleted, but it is still in the recycle bin. Choose Dehydrate lab again to purge it."),
    ]});
    let (mixed, _) = cleanup_lines("dehydrate", &mixed);
    assert!(mixed.contains(&"KEPT TAP policy: Kept: you chose to leave it. It applies to everyone. You can undo it later from Dehydrate.".to_owned()), "{mixed:?}");
    assert!(mixed.contains(&"NOT REMOVED Key vault kv-e7lab: Deleted, but it is still in the recycle bin. Run the same command again to purge it.".to_owned()), "{mixed:?}");
}

/// Dehydrate, Save cost and Remove Active Directory, run here, say every
/// reason of their result as commands: the retry, Connect's buttons and
/// what removes a kept item. Each item stays the kind it was, and the
/// closing lines made from the result say the same words.
#[test]
fn a_cleanup_that_runs_here_says_its_result_as_commands() {
    use super::output::{cleanup_lines, cleanup_said_here};
    use crate::engine::{cleanup_reason, juice, DehydrateReport, Residual, ResidualKind};
    let lab = "20261221-2100";
    let item = |label: &str, reason: String| Residual { label: label.to_owned(), reason, portal_url: None };
    // What Microsoft answers, as the API client words it.
    let refused = |status: u16, code: &str| format!("Permission required: DELETE /v1.0/groups/g1 returned {status} ({code}): Not allowed.");
    for (command, button) in [("dehydrate", "Dehydrate lab again"), ("remove-billable", "Save cost again"), ("identity-remove", "Remove Active Directory again")] {
        let mut report = DehydrateReport {
            removed: vec![],
            residuals: vec![
                item("Group E7 Lab one", cleanup_reason(&refused(401, "InvalidAuthenticationToken"), button)),
                item("Group E7 Lab two", cleanup_reason(&refused(403, "Authorization_RequestDenied"), button)),
                item("Key vault kv-e7lab", cleanup_reason("Deleted, but it is still in the recycle bin. Choose Dehydrate lab again to purge it.", button)),
                item(&juice::Home::open_to("abc123", "")[0].label(), juice::HOME_KEPT.to_owned()),
            ],
        };
        // As the window gets them: its buttons, by name.
        assert!(report.residuals[..3].iter().all(|r| r.reason.contains(button)), "{:?}", report.residuals);
        let kinds: Vec<ResidualKind> = report.residuals.iter().map(Residual::kind).collect();
        cleanup_said_here(&mut report, command, lab);
        let said: Vec<&str> = report.residuals.iter().map(|r| r.reason.as_str()).collect();
        assert!(said[0].ends_with("Run cli sign-in --lab 20261221-2100 --remember, then run the same command again."), "{command}: {}", said[0]);
        assert!(said[1].ends_with("or run cli setup --lab 20261221-2100, then run the same command again."), "{command}: {}", said[1]);
        assert_eq!(said[2], "Deleted, but it is still in the recycle bin. Run the same command again to purge it.", "{command}");
        assert!(said[3].ends_with("To remove it, run dehydrate --yes --undo-tenant-wide juice-home."), "{command}: {}", said[3]);
        for reason in &said {
            assert!(!reason.contains(button) && !reason.contains("on Connect") && !reason.contains("hoose"), "{command}: {reason}");
        }
        assert_eq!(report.residuals.iter().map(Residual::kind).collect::<Vec<_>>(), kinds, "{command}");
        // Nothing is left for the closing lines to say differently.
        let (lines, _) = cleanup_lines(command, &serde_json::to_value(&report).unwrap());
        for residual in &report.residuals {
            assert!(lines.iter().any(|line| line.ends_with(&format!("{}: {}", residual.label, residual.reason))), "{command}: {} in {lines:?}", residual.reason);
        }
    }
    // Every kind of item the window tells apart, and the engine's fixed texts
    // that decide a kind: said for the command line, each is the kind it was.
    #[derive(serde::Deserialize)]
    struct Row {
        label: String,
        reason: String,
        #[serde(rename = "portalUrl")]
        portal_url: Option<String>,
    }
    let rows: Vec<Row> = serde_json::from_str(include_str!("../testdata/residual-kinds.json")).unwrap();
    let mut items: Vec<Residual> = rows.into_iter().map(|row| Residual { label: row.label, reason: row.reason, portal_url: row.portal_url }).collect();
    items.extend([
        Residual { label: "Device e7lab-vm".into(), reason: engine::DEVICE_DELETE_REFUSED.into(), portal_url: Some(engine::ENTRA_DEVICES.into()) },
        Residual { label: engine::identity::PLAN_REMINDER.into(), reason: engine::identity::PLAN_LEFT_ON.into(), portal_url: Some("https://portal.azure.com/".into()) },
        item("Perception", engine::perception_kept(true)),
        item("Perception", engine::perception_kept(false)),
        item(&engine::juice_waf::FrontDoor::open_to("abc123", "")[0].label(), engine::juice_waf::HOME_KEPT.to_owned()),
        item(&engine::juice_waf::FrontDoor::open_to("abc123", "")[0].label(), engine::juice_waf::HOME_KEPT_BILLING.to_owned()),
        engine::unchecked_grants("Microsoft refused the sign-in (401). Choose Sign in again on Connect, then Dehydrate lab again."),
        engine::unchecked_billing("Microsoft refused the sign-in (401). Choose Sign in again on Connect, then Save cost again."),
    ]);
    for (command, button) in [("dehydrate", "Dehydrate lab again"), ("remove-billable", "Save cost again"), ("identity-remove", "Remove Active Directory again")] {
        let mut report = DehydrateReport { removed: vec![], residuals: items.clone() };
        report.residuals.push(engine::unread_group("Active Directory resource group rg-e7lab-identity", "timed out", &format!("Choose {button}.")));
        let before = report.clone();
        cleanup_said_here(&mut report, command, lab);
        for (was, now) in before.residuals.iter().zip(&report.residuals) {
            assert_eq!(now.kind(), was.kind(), "{command}: {} became {}", was.reason, now.reason);
            assert_eq!((&now.label, &now.portal_url), (&was.label, &was.portal_url));
        }
        // A device record Microsoft refused to delete: Connect's button is the setup command, and
        // the line is still a removal that failed, not a change left to a portal for its link.
        let devices: Vec<&Residual> = before.residuals.iter().zip(&report.residuals).filter(|(was, _)| was.reason == engine::DEVICE_DELETE_REFUSED).map(|(_, now)| now).collect();
        assert_eq!(devices.len(), 2, "the shared table's row and the engine's own text: {devices:?}");
        for now in devices {
            assert_eq!(now.kind(), ResidualKind::Failed, "{command}: {}", now.reason);
            assert!(now.reason.contains("Run cli setup --lab 20261221-2100 and sign in as a Global Administrator, then Dehydrate again. Or delete it yourself in Entra > Devices."), "{command}: {}", now.reason);
            assert!(!now.reason.contains("On Connect") && !now.reason.contains("hoose"), "{command}: {}", now.reason);
        }
        // The verdict is the one the window's words give.
        let verdict = |report: &DehydrateReport| cleanup_lines(command, &serde_json::to_value(report).unwrap()).1;
        assert_eq!(verdict(&report), verdict(&before), "{command}");
    }
}

/// other-labs --remove-lab and sweep --remove, run here, say why something
/// stayed through the same words, in their lines and in their result.
#[test]
fn removals_that_run_here_say_their_reasons_as_commands() {
    // Up to the command's last line, which says the verdict.
    let arm = |name: &str, last: &str| {
        let body = function(include_str!("cleanup.rs"), name);
        body[..body.find(last).unwrap_or_else(|| panic!("{last}"))].to_owned()
    };
    let other = arm("other_labs", "headlines(\"remove-lab\"");
    assert!(other.contains("residual.reason = super::output::reason_here(&residual.reason, &again, &id)") && other.contains("println!(\"SWEEP {}\", super::output::reason_here(&m, &again, &id))"), "{other}");
    assert!(other.contains("format!(\"Remove lab {}'s objects again\", other.trim().to_ascii_lowercase())"), "the retry as Other labs names it, with the id as the removal words it: {other}");
    let sweep = arm("sweep", "headlines(\"sweep\"");
    assert!(sweep.contains("*reason = super::output::reason_here(reason, again, &id)"), "{sweep}");
    // Dehydrate, Save cost and Remove Active Directory: the whole result, before it is printed and closed.
    for command in ["dehydrate", "remove-billable", "identity-remove"] {
        let body = arm(&command.replace('-', "_"), &format!("headlines(\"{command}\""));
        let said = body.find(&format!("super::output::cleanup_said_here(&mut report, \"{command}\", &id);")).unwrap_or_else(|| panic!("{command} says its result as commands: {body}"));
        let printed = body.find("let value = serde_json::to_value(report)").unwrap_or_else(|| panic!("{command} prints its result: {body}"));
        assert!(said < printed, "{command}: the result is said as commands before it is printed");
    }
}

/// A grant that could not be checked from another computer: the line says
/// what, Microsoft's answer in words, and any advice in it as a command.
#[test]
fn a_warning_about_unchecked_grants_names_the_command_not_a_button() {
    let adopted = engine::Adoption {
        unchecked: Some("Could not check the lab subscription's role assignments. Microsoft is throttling requests to this tenant (429): wait a few minutes, then choose Continue hydrating.".into()),
        ..Default::default()
    };
    assert_eq!(
        super::output::adopted_lines(&adopted, "20261221-2100"),
        ["WARN Not every grant this lab made on another computer could be checked. Could not check the lab subscription's role assignments. Microsoft is throttling requests to this tenant (429): wait a few minutes, then run the same command again."]
    );
    // The window's log names the cleanup that is running.
    assert!(adopted.warnings("Save cost again")[0].ends_with("wait a few minutes, then choose Save cost again."), "{:?}", adopted.warnings("Save cost again"));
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
    assert!(is_refusal(&crate::lablock::acquire("refusal-test", crate::lablock::Work::Hydrate, "Hydrate").and_then(|_l| crate::lablock::acquire("refusal-test", crate::lablock::Work::Hydrate, "Hydrate").map(|_| ())).unwrap_err()));
    assert!(!is_refusal("VM deployment is still running after 50 minutes. Choose Continue hydrating later to check again."));
    assert!(!is_refusal("Sign in first."));
    assert!(is_refusal("Sign in to this lab's tenant first."));
    assert!(is_refusal(&format!("{} abc123. Sign in there on Connect.", WINDOW_NOT_SIGNED_IN)));
    assert!(is_refusal("The stored sign-in could not be resumed. Sign in again: choose Sign in on Connect in the app window, or run cli sign-in --lab <id> --remember on the command line. AADSTS700082: expired."));
    assert!(!is_refusal("The stored sign-in could not be resumed. Sign in again: choose Sign in on Connect in the app window, or run cli sign-in --lab <id> --remember on the command line. Could not reach login.microsoftonline.com (network, proxy or timeout)."));
    assert!(!is_refusal("The app did not answer."));
    // The Personas block that ends a run: waiting and running again changes nothing.
    assert!(is_refusal("megan@contoso.onmicrosoft.com belongs to lab 20261220-0900, which another computer made in this tenant. Two labs cannot share the personas, so this run built nothing more. Choose Sign in again on Connect (command line: sign-in): this computer then continues lab 20261220-0900."));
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
    assert!(parse_args(&v(&["juice-dns", "--lab", "abc123", "--targets", "--wait"])).is_ok());
    assert!(parse_args(&v(&["options", "--lab", "abc123", "--dvwa", "on", "--webgoat", "off", "--targets-name", "lab", "--targets-callback", "none", "--dvwa-token", "tok", "--lab-domain", "contoso-lab.net", "--lab-domain-email", "admin@contoso-lab.net", "--lab-domain-org", "Contoso Lab"])).is_ok());
    assert!(needs_session("juice-dns"));
    let options = engine::LabOptions { juice_shop: true, juice_domain: "contoso.com".into(), juice_host: "juice".into(), ..crate::initial_options() };
    let lines = juice_lines(&engine::juice::expected_records(&options, "app.azurecontainerapps.io", ""));
    assert!(lines[0].starts_with("WAITING") && lines[0].contains("CNAME") && lines[0].contains("app.azurecontainerapps.io"), "{}", lines[0]);
    assert!(lines[1].contains("(not known yet)") && lines[2].contains("(optional)"));
    let docs = include_str!("../../../docs/cli.md");
    assert!(parse_args(&v(&["web-addresses", "--lab", "abc123", "--domain", "contoso.com", "--juice-host", "juice"])).is_ok());
    assert!(parse_args(&v(&["exposure", "--lab", "abc123", "--action", "tool-address", "--address", "none"])).is_ok());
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
fn hydrate_and_retry_run_only_the_step_they_name() {
    for line in [&["hydrate", "--step", "easm-workspace"][..], &["retry", "--step", "easm-workspace"], &["hydrate", "--only", "easm-workspace"]] {
        let mut args = parse_args(&v(line)).unwrap();
        super::run::as_engine_command(&mut args).unwrap();
        assert_eq!((args.command.as_str(), args.value("only")), ("hydrate", Some("easm-workspace")), "{line:?}");
    }
    let mut whole = parse_args(&v(&["hydrate", "--yes"])).unwrap();
    super::run::as_engine_command(&mut whole).unwrap();
    assert_eq!(whole.value("only"), None);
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
    let write = |what: &'static str| { let log = &log; move || { log.lock().unwrap().push(what); Ok(true) } };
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
    // A renewal that found no kept sign-in wrote nothing: an earlier save still goes in.
    let (first, renewal) = (order.ticket(), order.ticket());
    assert_eq!(order.store("9f01aa", renewal, || Ok(false)), Ok(false));
    assert_eq!(order.store("9f01aa", first, write("first save")), Ok(true));
}

#[test]
fn forgetting_goes_through_all_and_says_the_first_that_failed() {
    let tried = std::cell::Cell::new(0);
    let results = [Ok(()), Err("first".to_string()), Err("second".to_string()), Ok(())];
    let said = first_error(results.into_iter().inspect(|_| tried.set(tried.get() + 1)));
    assert_eq!((said, tried.get()), (Err("first".into()), 4));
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
    assert!(parse_args(&v(&["plan", "--not-an-option", "x"])).is_err());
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
        ("PowerShell 7 is optional: choose Install on its row to ask again, or carry on without it.", "run cli prereqs --only powershell to ask again"),
        ("In the app, open Readiness, choose Check this computer, then Fix everything (it installs Microsoft's signed PowerShell 7 package).", "Run cli prereqs (it installs"),
        // A Mac whose password prompt was closed, and one where the installer left PowerShell 7 not found.
        ("The password prompt was closed, so PowerShell 7 was not installed. Press Try again when you or an administrator can type the password.", "Run cli prereqs again when you or an administrator can type the password."),
        ("The installer finished, but PowerShell 7 was not found. Restart the app and check again.", "was not found. Run cli prereqs again."),
        // The module script's own rows, which --skip-powershell prints.
        ("PowerShell 7 was not installed: another installation is running. It is optional: the app uses Windows PowerShell, which is built into Windows. Choose Try again.", "To try again, run cli prereqs --only powershell."),
        ("Not installed (optional): its installer stopped, often because a restart is pending; restart the PC, then try again in the app. The app uses Windows PowerShell, which is built into Windows.", "restart the PC, then run cli prereqs --only powershell."),
        ("The app's window needs the Microsoft Edge WebView2 Runtime. Fix everything (or the installer) adds it, or install it from Company Portal.", "cli prereqs (or the installer) adds it"),
        ("The Microsoft Graph module is too old. Fix everything adds a version that works, for your user account; the one there stays as it is.", "cli prereqs adds a version that works"),
        ("PowerShell 7 is optional: only the Purview check uses it. Fix everything in the app installs it, or with Homebrew run: brew install powershell.", "cli prereqs installs it, or with Homebrew"),
        // A check alone on a PC without PowerShell 7: the row as the script words it, and as
        // Windows PowerShell writes it in the row's JSON line (the apostrophe as \u0027).
        ("PowerShell 7 is optional: the app uses Windows PowerShell, which is built into Windows. To add it, choose Install on its row in the app's computer check (Windows asks for administrator approval).", "To add it, run cli prereqs --only powershell (Windows asks for administrator approval)."),
        (
            r#"ME7LAB-ITEM: {"id":"powershell","label":"PowerShell 7","state":"missing","detail":"PowerShell 7 is optional: the app uses Windows PowerShell, which is built into Windows. To add it, choose Install on its row in the app\u0027s computer check (Windows asks for administrator approval).","attempt":1,"of":3}"#,
            "To add it, run cli prereqs --only powershell (Windows asks for administrator approval).\",\"attempt\":1",
        ),
    ] {
        let said = for_command_line(window, None);
        assert!(said.contains(command), "{said}");
        assert!(!said.contains("on this row") && !said.contains("on its row") && !said.contains("Fix everything") && !said.contains("Check again") && !said.contains("Try again") && !said.contains("Restart the app"), "{said}");
    }
    // The script still words that row so (in PowerShell, '' is one apostrophe inside a string).
    assert!(crate::prereqs::SCRIPT.contains("To add it, choose Install on its row in the app''s computer check (Windows asks for administrator approval)."), "the module script's row for a PC without PowerShell 7");
    // Words that name no button stay as they are.
    assert_eq!(for_command_line("Version 7.4.6.", None), "Version 7.4.6.");
}

/// permissions, run here, says why the lab app's permissions could not be
/// read with the commands that fix it: Connect's buttons are the window's.
#[test]
fn unread_permissions_name_commands_when_the_command_runs_here() {
    use super::output::for_command_line;
    use crate::auth::{user_message, RefreshError, Resource};
    // Microsoft refused the renewal for want of consent, as the read of the permissions passes it on.
    let consent = RefreshError::Refused(" Microsoft said: AADSTS65001: The user or administrator has not consented to use the application.".into());
    let unread = format!("The lab app's permissions could not be read just now, so the app cannot tell whether one is missing. {}", user_message(&consent, Resource::GraphWrite));
    assert!(unread.contains("Choose Set up this tenant again on Connect so the lab app has its write permissions, then Sign in again there."), "{unread}");
    let said = for_command_line(&unread, Some("20261221-2100"));
    assert!(said.contains("Run cli setup --lab 20261221-2100 so the lab app has its write permissions, then run cli sign-in --lab 20261221-2100 --remember."), "{said}");
    assert!(!said.contains("Connect") && !said.contains("Sign in again there"), "{said}");
    // The sentence before the reason is the one the read writes.
    assert!(include_str!("../commands/session.rs").contains("\"The lab app's permissions could not be read just now, so the app cannot tell whether one is missing.\""));
}

/// A permission the lab app lacks is said with the commands that add it
/// when the command runs here: permissions prints each one (in its MISSING
/// line and in the JSON after the lines), and dehydrate warns about those
/// it needs.
#[test]
fn a_missing_permission_names_commands_when_the_command_runs_here() {
    use super::output::for_command_line;
    // The advice the read of the permissions ends each gap with.
    let advice = "On Connect, choose Set up this tenant again and sign in as a Global Administrator; then choose Sign in again if the app asks.";
    assert!(include_str!("../commands/session.rs").contains(&format!("{{why}}. {advice}\")")), "session.rs no longer writes: {advice}");
    for (scope, why, _) in crate::auth::LATER_WRITE_SCOPES {
        let said = for_command_line(&format!("The lab app in this tenant lacks {scope}: {why}. {advice}"), Some("20261221-2100"));
        assert_eq!(said, format!("The lab app in this tenant lacks {scope}: {why}. Run cli setup --lab 20261221-2100 and sign in as a Global Administrator; then run cli sign-in --lab 20261221-2100 --remember if a command asks for a sign-in."));
    }
    // Both commands print a gap through those words, and permissions prints its JSON from the same list.
    let permissions = function(include_str!("pages.rs"), "permissions");
    let said = permissions.find("let gaps: Vec<String> = gaps.iter().map(|gap| super::output::for_command_line(gap, Some(&id))).collect();").unwrap_or_else(|| panic!("permissions says each gap as commands: {permissions}"));
    for printed in ["println!(\"MISSING {gap}\")", "print(&json!(gaps))"] {
        assert!(permissions.find(printed).is_some_and(|at| at > said), "{printed} comes after the gaps are said as commands: {permissions}");
    }
    let dehydrate = function(include_str!("cleanup.rs"), "dehydrate");
    assert!(dehydrate.contains("println!(\"WARN {}\", super::output::for_command_line(&gap, Some(&id)))"), "{dehydrate}");
    // The activity log keeps the window's words: the window shows it.
    assert!(dehydrate.contains("crate::activitylog::write(&id, \"undo\", \"\", &gap);"), "{dehydrate}");
}

/// sign-in can end on another lab id: this computer goes on with the lab
/// the tenant already has, and the id it started with is saved no more.
/// The notes after it name commands, so they carry the id from then on.
#[test]
fn sign_in_names_the_lab_it_ended_on_in_the_commands_it_suggests() {
    use super::setup::kept_sign_in_note;
    let note = kept_sign_in_note("20261221-2100", false, false).expect("a sign-in that is not kept says so");
    assert!(note.contains("run cli sign-in --lab 20261221-2100 --remember"), "{note}");
    let replaced = kept_sign_in_note("20261221-2100", true, true).expect("a kept sign-in that was replaced says so");
    assert!(replaced.contains("for lab 20261221-2100 was replaced"), "{replaced}");
    assert_eq!(kept_sign_in_note("20261221-2100", false, true), None);
    // The lab is continued before any line names a command, and each such line takes the id from then on.
    let arm = function(include_str!("setup.rs"), "sign_in");
    let continued = arm.find("continue_tenant_lab(").expect("the tenant's lab is continued");
    for line in ["kept_sign_in_note(&now,", "for_command_line(&warning, Some(&now))"] {
        assert!(arm.find(line).is_some_and(|at| at > continued), "{line} must come after the lab is continued, with its id from then on");
    }
    assert!(!arm[continued..].contains("--lab {id}") && !arm[continued..].contains("Some(&id)"), "a command named after the lab is continued must not carry the id from before");
}

/// prereqs --skip-powershell prints the module script's lines and its
/// result: both name the command, as the rows of the full check do.
#[test]
fn the_module_only_check_names_the_command_in_its_lines_and_its_details() {
    use super::updates::details_said_here;
    let mut result = serde_json::json!({
        "powershell": "present",
        "modules": { "Microsoft.Graph.Authentication": "missing" },
        "details": { "Microsoft.Graph.Authentication": "Not installed. Fix everything installs it for your user account.", "webview2": "Fix everything (or the installer) adds it." },
    });
    details_said_here(&mut result);
    assert_eq!(result["details"]["Microsoft.Graph.Authentication"], "Not installed. cli prereqs installs it for your user account.");
    assert_eq!(result["details"]["webview2"], "cli prereqs (or the installer) adds it.");
    // What is not a detail stays as the script wrote it, and a result without details is left alone.
    assert_eq!(result["modules"]["Microsoft.Graph.Authentication"], "missing");
    let mut bare = serde_json::json!({ "powershell": "present" });
    details_said_here(&mut bare);
    assert_eq!(bare, serde_json::json!({ "powershell": "present" }));
    // The script's progress lines go through the same words, not out as they came.
    let source = include_str!("updates.rs");
    let body = &source[source.find("args.flag(\"skip-powershell\")").expect("the module-only way")..];
    let branch = &body[..body.find("return if ready").expect("the end of the module-only way")];
    assert!(branch.contains("eprintln!(\"PREREQS: {}\", said_here(&line))") && branch.contains("details_said_here(&mut result)"), "{branch}");
}

/// The lab's app registration is gone: the window's one button is two
/// commands here, with the lab's id where the command knows it.
#[test]
fn a_missing_app_registration_names_the_two_commands() {
    use super::output::for_command_line;
    use crate::auth::{app_disabled_message, app_missing_message, is_app_missing, AuthConfig};
    let config = AuthConfig { tenant: "contoso.onmicrosoft.com".into(), client_id: "12345678-1234-4321-9876-123456789abc".into() };
    let said = for_command_line(&app_missing_message(&config), Some("20261221-2100"));
    assert_eq!(
        said,
        "The sign-in app this computer uses for the lab (client ID 12345678-1234-4321-9876-123456789abc) is no longer in tenant contoso.onmicrosoft.com. It was probably removed with Remove tenant setup on another computer, or in the Entra admin center. Your lab and what it built are not affected. Run cli setup --lab 20261221-2100 and sign in as a Global Administrator: it finds the current one, or makes one. Then run cli sign-in --lab 20261221-2100 --remember."
    );
    // Still the same state after the conversion, and converting twice changes nothing.
    assert!(is_app_missing(&said) && !said.contains("hoose Find") && !said.contains("On Connect"), "{said}");
    assert_eq!(for_command_line(&said, None), said);
    // Without a lab in hand (an error that ends a command), the commands show where the id goes.
    let general = for_command_line(&app_missing_message(&config), None);
    assert!(general.ends_with("Run cli setup --lab <id> and sign in as a Global Administrator: it finds the current one, or makes one. Then run cli sign-in --lab <id> --remember."), "{general}");
    // Setup's last line after it made a new registration: the other
    // computers get a command too, with their own lab id to fill in.
    let made = "Made a new sign-in app for the lab. Its client ID is 12345678-1234-4321-9876-123456789abc. On your other computers, choose Set up this tenant again once.";
    let made_here = "Made a new sign-in app for the lab. Its client ID is 12345678-1234-4321-9876-123456789abc. On your other computers, run cli setup --lab <id> once (in the window: Set up this tenant again).";
    assert_eq!(for_command_line(made, Some("20261221-2100")), made_here, "another computer's lab has another id");
    assert_eq!(for_command_line(made, None), made_here);
    assert_eq!(super::output::setup_line_for_command_line(&format!("Set up this tenant: {made}")), format!("Set up this tenant: {made_here}"));
    // Any other line of the window's work stays as the window said it.
    let other = "Choose Sign in again on Connect.";
    assert_eq!(super::output::setup_line_for_command_line(other), other);
    let run = include_str!("setup.rs");
    assert!(run.contains("|step| eprintln!(\"SETUP: {}\", super::output::for_command_line(&step, None))"), "setup's lines here");
    assert!(include_str!("through_app.rs").contains("super::output::setup_line_for_command_line(v[\"text\"].as_str().unwrap_or(\"\"))"), "setup's lines from the window");
    // A disabled app names no button, so nothing in it changes.
    let disabled = app_disabled_message(&config);
    assert_eq!(for_command_line(&disabled, Some("20261221-2100")), disabled);
    // A command that resumes the kept sign-in, and the last line of any command, say it this way.
    let resume = include_str!("sign_in.rs");
    assert!(resume.contains("AuthSession::resume(auth_config(state, lab_id)?, token).await.map_err(|e| super::output::for_command_line(&e, Some(lab_id)))?;"));
    let main = include_str!("mod.rs");
    assert!(main.contains("if crate::auth::is_app_missing(&error) { output::for_command_line(&error, None) } else { error }"));
}

/// remove-setup deletes what other computers sign in with: its refusal
/// without --yes, and the line after a removal, say what that means there.
#[test]
fn remove_setup_says_what_it_means_for_other_computers() {
    use super::setup::REMOVE_SETUP_NEEDS_YES;
    assert!(REMOVE_SETUP_NEEDS_YES.contains("Other computers that use the same tenant setup can no longer sign in to the lab until you run setup on each of them again."), "{REMOVE_SETUP_NEEDS_YES}");
    assert!(REMOVE_SETUP_NEEDS_YES.contains("--check-only") && REMOVE_SETUP_NEEDS_YES.ends_with("To remove it, pass --yes."));
    let arm = function(include_str!("setup.rs"), "remove_setup");
    use super::setup::REMOVED_SETUP_NOTE;
    assert!(REMOVED_SETUP_NOTE.starts_with("NOTE Other computers that used this tenant setup can no longer sign in to this tenant.") && REMOVED_SETUP_NOTE.ends_with("run cli setup --lab <id> there once."), "{REMOVED_SETUP_NOTE}");
    let removed = arm.find("println!(\"Tenant setup removed.\");").expect("the removal's line");
    assert!(arm[removed..].contains("println!(\"{REMOVED_SETUP_NOTE}\");"), "{arm}");
    // The same after a removal the open window did for the command.
    let window = include_str!("through_app.rs");
    let removed = window.find("println!(\"Tenant setup removed.\");").expect("the removal's line through the window");
    let after = &window[removed..];
    let note = after.find("println!(\"{}\", super::setup::REMOVED_SETUP_NOTE);").expect("the note through the window");
    assert!(note < after.find("KEPT").expect("a registration that was kept"), "only when it was deleted");
}

/// A scenario command that stops at its question (busy, or the cost without
/// --yes) leaves no mark for the next Hydrate to reset or send anything.
#[test]
fn a_scenario_is_marked_to_run_again_only_once_it_runs() {
    assert!(!include_str!("run.rs").contains("scenario_prepare("));
    let runs = include_str!("runs.rs");
    let marked = runs.find("scenario_prepare(").expect("the run marks it");
    for before in ["LabWork::start(&id, Work::Hydrate", "args.flag(\"yes\")", "mark_run(state, &id, \"Hydrate\")"] {
        assert!(runs.find(before).is_some_and(|at| at < marked), "{before}");
    }
}

/// The window that is open may be an earlier version, which does not ask.
#[tokio::test]
async fn what_starts_a_billed_session_waits_for_yes_before_the_window_is_asked() {
    let endpoint = crate::control::Endpoint { port: 1, key: String::new(), pid: 0, version: "1.0.53".into() };
    for (action, asks) in [(Some("pen-test"), true), (Some("protect"), true), (Some("discover"), false), (None, false)] {
        assert_eq!(needs_yes(&endpoint, "exposure", action, &None, &[]).await.is_err(), asks, "{action:?}");
    }
}

#[test]
fn a_command_without_cli_in_front_runs_and_only_no_command_opens_the_window() {
    let asked = |words: &[&str]| super::command_in(words.iter().map(|w| w.to_string()).collect());
    assert_eq!(asked(&["cli", "get", "--write"]).unwrap(), ["get", "--write"]);
    assert_eq!(asked(&["get", "--write"]).unwrap(), ["get", "--write"]);
    assert_eq!(asked(&["cli"]).unwrap(), Vec::<String>::new());
    assert!(asked(&["--version"]).is_some());
    assert_eq!(asked(&[]), None);
    assert_eq!(asked(&["-psn_0_12345"]), None, "macOS may add this at a start from the Finder");
}
