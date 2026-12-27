//! What the command line prints: JSON, the steps that wait for you, license
//! plans, chat answers, teardown headlines, DNS records and hunting queries.

use crate::AppState;
use crate::engine;
use crate::engine::journal::StepState;
use serde_json::Value;
/// The last sentence of a tenant setup that made a new registration, as the
/// Setup log words it and as the command line says it. The lab has another
/// id on each computer, so the command shows where the id goes.
const OTHER_COMPUTERS: (&str, &str) = (
    "On your other computers, choose Set up this tenant again once.",
    "On your other computers, run cli setup --lab <id> once (in the window: Set up this tenant again).",
);

/// A line of the window's tenant setup, printed while the command waits for
/// the window: only what it says about other computers becomes a command.
/// The rest of the line is about the window that does the work.
pub(super) fn setup_line_for_command_line(text: &str) -> String {
    text.replace(OTHER_COMPUTERS.0, OTHER_COMPUTERS.1)
}

/// Text written for the window, said for the command line: a button it
/// names becomes the command that does the same. `lab` fills the lab id in
/// where the command needs one.
pub(super) fn for_command_line(text: &str, lab: Option<&str>) -> String {
    let lab = lab.map_or(" --lab <id>".to_owned(), |id| format!(" --lab {id}"));
    let (sign_in, setup) = (format!("cli sign-in{lab} --remember"), format!("cli setup{lab}"));
    text.replace(
        "then choose Sign in again on Connect. Otherwise choose Sign in again and use the lab tenant's admin account.",
        &format!("then run {sign_in} again. Otherwise run it again and sign in with the lab tenant's admin account."),
    )
    // Connect's buttons, as the advice after a refused request names them. The
    // second button of "Choose Set up this tenant again on Connect …, then Sign
    // in again there." first: once the first is a command, "there" is nowhere.
    .replace(", then Sign in again there.", &format!(", then run {sign_in}."))
    .replace("Sign in again and check the app's delegated permissions", &format!("Run {sign_in} again and check the app's delegated permissions"))
    .replace("Sign in on Connect, then run it again", &format!("Run {sign_in}, then run it again"))
    .replace("Choose Sign in again on Connect", &format!("Run {sign_in}"))
    .replace("choose Sign in again on Connect", &format!("run {sign_in}"))
    .replace("Choose Set up this tenant again on Connect", &format!("Run {setup}"))
    .replace("choose Set up this tenant again on Connect", &format!("run {setup}"))
    .replace("choose Set up this tenant again there", &format!("run {setup}"))
    // A permission the lab app lacks (a device record it may not delete, a
    // permission added in a later version): set up again as a Global
    // Administrator, and the sign-in that may follow is a command too.
    .replace("On Connect, choose Set up this tenant again and sign in as a Global Administrator", &format!("Run {setup} and sign in as a Global Administrator"))
    .replace("; then choose Sign in again if the app asks.", &format!("; then run {sign_in} if a command asks for a sign-in."))
    // The lab's app registration is gone (auth::app_missing_message): the
    // window's one button is two commands here.
    .replace(
        "On Connect, choose Find the lab's sign-in app and sign in as a Global Administrator: the app finds the current one, or makes one, and then signs you in.",
        &format!("Run {setup} and sign in as a Global Administrator: it finds the current one, or makes one. Then run {sign_in}."),
    )
    .replace(OTHER_COMPUTERS.0, OTHER_COMPUTERS.1)
    // The computer check's buttons.
    .replace("In the app, open Readiness, choose Check this computer, then Fix everything", "Run cli prereqs")
    .replace("choose Install on its row to ask again", "run cli prereqs --only powershell to ask again")
    .replace("then try again in the app", "then run cli prereqs --only powershell")
    .replace("which is built into Windows. Choose Try again.", "which is built into Windows. To try again, run cli prereqs --only powershell.")
    .replace("choose Install on this row", "run cli prereqs --only powershell")
    // The module script's own row for a PC without PowerShell 7, as a check
    // alone words it. The row comes as a JSON line, in which Windows
    // PowerShell writes the apostrophe as \u0027.
    .replace("choose Install on its row in the app's computer check", "run cli prereqs --only powershell")
    .replace(r"choose Install on its row in the app\u0027s computer check", "run cli prereqs --only powershell")
    .replace("Install on this row updates it", "cli prereqs --only powershell updates it")
    .replace("Fix everything in the app", "cli prereqs")
    .replace("Fix everything", "cli prereqs")
    .replace("Choose Check again", "Run cli prereqs again")
    .replace("choose Check again", "run cli prereqs again")
    .replace("Press Try again when", "Run cli prereqs again when")
    .replace("Restart the app and check again.", "Run cli prereqs again.")
}

/// A removal's error that came from the open app, which words the way on
/// for its button: on the command line the way on is the command.
pub(super) fn removal_for_command_line(text: &str, lab: &str) -> String {
    let command = format!("remove-setup --lab {lab} --yes again");
    text.replace("Choose Remove tenant setup and forget this lab again", &format!("Run {command}")).replace("choose Remove tenant setup and forget this lab again", &format!("run {command}"))
}

pub(super) fn print(value: &Value) {
    use std::io::IsTerminal;
    let text = serde_json::to_string_pretty(value).unwrap_or_default();
    // A pipe, a file or a PowerShell variable decodes the output with the
    // console's code page (949 on Korean Windows), not as UTF-8: JSON that
    // holds only ASCII reads the same in every one.
    println!("{}", if std::io::stdout().is_terminal() { text } else { ascii_json(&text) });
}

/// JSON with every character outside ASCII written as \uXXXX (two for one
/// outside the Basic Multilingual Plane). serde_json puts such characters
/// only inside strings, where the escape means the same character.
pub(super) fn ascii_json(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            let mut units = [0u16; 2];
            for unit in c.encode_utf16(&mut units) {
                out.push_str(&format!("\\u{unit:04x}"));
            }
        }
    }
    out
}

/// The steps of this run that wait for you (a portal step) or are blocked
/// by something only you can fix (a missing role or license), printed as
/// WAITING_FOR_USER and BLOCKED lines unless `print` is false. With --only,
/// only those steps: an older row of a step this run did not touch is not
/// this run's.
pub(super) fn turns(steps: &[crate::engine::journal::StepRecord], only: &[String], print: bool) -> Vec<String> {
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
            if *step == "licenses" && reason.contains("The app can borrow") {
                println!("NEXT licenses --lenders shows who could lend a license; options --borrow auto confirms them.");
            }
        }
    }
    waiting.into_iter().chain(blocked.into_iter().map(|(step, _)| step)).map(str::to_owned).collect()
}

/// The license plan in lines: what is free, who needs one, and who could lend one.
pub(super) fn borrow_lines(plan: &engine::licenses::LicensePlan) -> Vec<String> {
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
pub(super) fn agent_lines(reply: &engine::agentchat::AgentReply) -> Vec<String> {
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

pub(super) fn steps_json(state: &AppState, lab_id: &str) -> Result<Value, String> {
    Ok(serde_json::to_value(state.journal.steps(lab_id)?).unwrap_or_default())
}

/// One tenant-wide change, with what Undo would remove.
/// What was found on other computers before a cleanup, a line each: grants
/// and resource groups are counted apart, and what could not be read is a
/// warning under its own name.
pub(super) fn adopted_lines(adopted: &engine::Adoption, lab: &str) -> Vec<String> {
    let mut lines = vec![];
    if adopted.grants > 0 {
        lines.push(format!("NOTE {} grant(s) this lab made on another computer are now on this computer's record.", adopted.grants));
    }
    if adopted.groups > 0 {
        lines.push(format!("NOTE {} resource(s) this lab built from another computer are now on this computer's record.", adopted.groups));
    }
    // Advice in Microsoft's answer is said as a command here: no window, no buttons.
    lines.extend(adopted.warnings(SAME_COMMAND).into_iter().map(|warning| format!("WARN {}", reason_here(&warning, SAME_COMMAND, lab))));
    lines
}

pub(super) fn tenant_wide_line(item: &engine::TenantWideItem) {
    println!("TENANT-WIDE {} ({}){}: {}", item.step_id, item.title, if item.billing { ", costs money" } else { "" }, item.affects);
    for change in &item.changes {
        println!("  UNDO WOULD REMOVE {change}");
    }
}

/// A cleanup's retry as the engine names it, for the window's button
/// ("Choose Dehydrate lab again to purge it."). Removing another lab's
/// objects has none here: its retry carries that lab's id.
fn retry_button(command: &str) -> Option<&'static str> {
    match command {
        "dehydrate" => Some("Dehydrate lab again"),
        "remove-billable" => Some("Save cost again"),
        "identity-remove" => Some("Remove Active Directory again"),
        _ => None,
    }
}

/// How Dehydrate ends the line of a home that stays (Juice Shop's, Front
/// Door): the way on is a choice on the window's Dehydrate page.
const HOME_REMOVE_CHOICE: &str = "To remove it, choose Dehydrate lab again and Remove.";
/// How Save cost ends the line of the persona licenses it was told to keep.
const LICENSES_RETURN_CHOICE: &str = "To return them, run Save cost again with Also take the license back ticked (command line: save-cost without --keep-licenses).";
/// What the line of a lab resource group that could not be read says of
/// its cost (engine::unread_group): nothing else answers for that group.
const UNREAD_MAY_BILL: &str = "If it does, it still costs money.";
/// How the label goes on, after engine::UNCHECKED, of what Save cost could
/// not read of the settings this lab turned on from another computer
/// (engine::unchecked_billing): a Defender plan may still be on, and the
/// billing check finds a plan only through the lab's record.
const UNREAD_SETTINGS: &str = "settings ";
/// The same for the lab's Active Directory resource group, whichever line
/// names it as not read: its servers may still be in Azure.
const UNREAD_IDENTITY_GROUP: &str = "Active Directory resource group ";

/// A kept line's way on is another choice, not a retry: the same command
/// would keep the thing again, so the command that removes it is named.
fn kept_advice(reason: &str) -> String {
    let removes = |home: &str| reason.replace(HOME_REMOVE_CHOICE, &format!("To remove it, run dehydrate --yes --undo-tenant-wide {home}."));
    if reason == engine::juice::HOME_KEPT || reason == engine::targets::ZONE_KEPT {
        removes(engine::juice::HOME_STEP)
    } else if reason == engine::juice_waf::HOME_KEPT || reason == engine::juice_waf::HOME_KEPT_BILLING {
        removes(engine::juice_waf::HOME_STEP)
    } else {
        reason.replace(LICENSES_RETURN_CHOICE, "To return them, run save-cost --yes without --keep-licenses.")
    }
}

/// One reason of a cleanup's result as the command line says it: what was
/// kept names the command that removes it, and anything else names its
/// retry (`again`, as the engine words it) as the same command.
fn cleanup_said(residual: &engine::Residual, again: Option<&str>) -> String {
    use engine::ResidualKind as K;
    match (residual.kind(), again) {
        (K::Kept | K::KeptBilling, _) => kept_advice(&residual.reason),
        (_, Some(again)) => run_again(&residual.reason, again),
        (_, None) => residual.reason.clone(),
    }
}

/// The closing lines of a cleanup (Dehydrate, Save cost, Remove Active
/// Directory, another lab's objects) and what keeps it from being clean.
pub(crate) fn cleanup_lines(command: &str, value: &Value) -> (Vec<String>, Vec<String>) {
    use engine::ResidualKind as K;
    let mut lines: Vec<String> = vec![];
    let mut problems: Vec<String> = vec![];
    let residuals: Vec<engine::Residual> = value.get("residuals").cloned().and_then(|r| serde_json::from_value(r).ok()).unwrap_or_default();
    // The same classification as the window's (engine::Residual::kind).
    let of = |kind: K| residuals.iter().filter(move |r| r.kind() == kind);
    // The engine words each reason for the window: on the command line a
    // retry is this command, and what was kept names the command that removes it.
    let again = retry_button(command);
    let said = |r: &engine::Residual| cleanup_said(r, again);
    let line = |r: &engine::Residual| format!("{}: {}", r.label, said(r));
    let still: Vec<String> = of(K::Bad).map(|r| r.label.clone()).collect();
    let failed: Vec<String> = of(K::Failed).map(line).collect();
    let deleting: Vec<String> = of(K::Pending).map(line).collect();
    let unknown: Vec<&engine::Residual> = of(K::Unknown).collect();
    let kept: Vec<String> = of(K::Kept).chain(of(K::KeptBilling)).map(line).collect();
    let kept_billing: Vec<String> = of(K::KeptBilling).map(|r| r.label.clone()).collect();
    let portal = of(K::Portal).count();
    // Turned on by you for the lab, and only yours to turn off: it costs money while it is on.
    let left_on: Vec<String> = of(K::LeftOn).map(|r| format!("{}: {}", r.label, r.reason.strip_prefix(engine::LEFT_ON).unwrap_or(&r.reason).trim_start())).collect();
    for f in &failed {
        lines.push(format!("NOT REMOVED {f}"));
    }
    for d in &deleting {
        lines.push(format!("STILL BEING DELETED {d}"));
    }
    // Notes: found, not the lab's to remove (Perception billed elsewhere, say).
    for r in of(K::Note) {
        lines.push(format!("LEFT AS IS {}", line(r)));
    }
    for r in &unknown {
        if let Some(what) = r.label.strip_prefix(engine::UNCHECKED) {
            lines.push(format!("COULD NOT CHECK {what}: {}", said(r)));
        } else if r.label.starts_with("Billing check:") {
            lines.push(format!("COULD NOT CHECK {}", r.label));
        } else {
            lines.push(format!("COULD NOT CHECK {}", line(r)));
        }
    }
    // Whether money may still be spent: the bill itself, Perception out of view, a lab
    // resource group that could not be read (its line says it costs money if it is still
    // there; the Active Directory group's may say instead that its servers may still be in
    // Azure), or the settings the lab turned on from another computer that Save cost could not read.
    let may_bill = |r: &engine::Residual| {
        let what = r.label.strip_prefix(engine::UNCHECKED).unwrap_or_default();
        r.reason.contains(UNREAD_MAY_BILL) || what.starts_with(UNREAD_SETTINGS) || what.starts_with(UNREAD_IDENTITY_GROUP)
    };
    let bill_unknown = unknown.iter().any(|r| !r.label.starts_with(engine::UNCHECKED) || may_bill(r));
    if !still.is_empty() {
        lines.push(format!("STILL BILLING {}", still.join("; ")));
        problems.push(format!("Still billing: {}", still.join("; ")));
    } else if command != "remove-lab" && command != "identity-remove" {
        // Kept on purpose and still billing (persona licenses, a Defender plan): that much is
        // known, whatever else could not be checked. With it, with a setting you turned on for
        // the lab that is still on, or while the bill could not be checked: never "nothing billable".
        // Nor after Save cost kept anything: it keeps only what still bills, for another lab or
        // by your choice, and its KEPT line says which.
        if !kept_billing.is_empty() {
            lines.push(format!("KEPT BILLING what you chose to keep still costs money: {}", kept_billing.join("; ")));
        } else if !bill_unknown && left_on.is_empty() && !(command == "remove-billable" && !kept.is_empty()) {
            lines.push("NOTHING BILLABLE LEFT".into());
        }
    }
    for item in &left_on {
        lines.push(format!("LEFT ON {item}"));
    }
    if bill_unknown {
        problems.push("Could not check whether anything still costs money.".into());
    }
    if unknown.iter().any(|r| r.label.starts_with(&format!("{}grants", engine::UNCHECKED))) {
        problems.push("Could not check every grant this lab made on another computer.".into());
    }
    if unknown.iter().any(|r| r.label.starts_with(engine::UNCHECKED) && !r.label.starts_with(&format!("{}grants", engine::UNCHECKED))) {
        problems.push("Could not search every place that may hold the lab's objects.".into());
    }
    if !failed.is_empty() {
        problems.push(format!("{} change(s) could not be undone.", failed.len()));
    }
    for k in &kept {
        lines.push(format!("KEPT {k}"));
    }
    let apart: Vec<String> = [
        (portal > 0).then(|| format!("{portal} change(s) only you can undo in a Microsoft portal")),
        (!kept.is_empty()).then(|| format!("{} change(s) kept on purpose", kept.len())),
    ]
    .into_iter()
    .flatten()
    .collect();
    if !problems.is_empty() {
        lines.push(if failed.is_empty() && still.is_empty() { "NOT CONFIRMED CLEAN" } else { "NOT CLEAN" }.into());
    } else if !deleting.is_empty() {
        lines.push(format!("ALMOST CLEAN: Azure is still deleting {} item(s). Run the same command again in 15 minutes to confirm they are gone.", deleting.len()));
        problems.push("Azure is still deleting some of the lab.".into());
    } else if command != "remove-billable" && !apart.is_empty() {
        lines.push(format!("CLEAN apart from {}", apart.join(" and ")));
    } else if command != "remove-billable" {
        lines.push("CLEAN".into());
    }
    (lines, problems)
}

/// The closing lines of a teardown command, the same whether it ran here or
/// through the window, and an error (exit 1) when money may still be spent
/// or something could not be removed or checked.
pub(crate) fn headlines(command: &str, value: &Value) -> Result<(), String> {
    let mut problems: Vec<String> = vec![];
    match command {
        "dehydrate" | "remove-billable" | "remove-lab" | "identity-remove" => {
            let (lines, found) = cleanup_lines(command, value);
            for line in lines {
                println!("{line}");
            }
            problems = found;
        }
        "sweep" => {
            let leftovers = value.get("leftovers").and_then(Value::as_array).cloned().unwrap_or_default();
            let unchecked: Vec<String> = value.get("unchecked").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
            // A look alone (no --remove): what Azure is already deleting is
            // not a leftover to remove, and is said as --remove says it.
            let looked_only = value.get("report").is_none();
            let found: Vec<String> = leftovers.iter().map(|item| found_line(item, looked_only)).collect();
            for line in &found {
                println!("{line}");
            }
            for why in &unchecked {
                println!("COULD NOT CHECK {why}");
            }
            let left = value.pointer("/report/left").and_then(Value::as_array).cloned().unwrap_or_default();
            for pair in &left {
                println!("LEFT {}: {}", pair[0].as_str().unwrap_or(""), sweep_reason(pair[1].as_str().unwrap_or("")));
            }
            let deleting = value.pointer("/report/deleting").and_then(Value::as_array).cloned().unwrap_or_default();
            for pair in &deleting {
                println!("STILL BEING DELETED {}: {}", pair[0].as_str().unwrap_or(""), sweep_reason(pair[1].as_str().unwrap_or("")));
            }
            if leftovers.is_empty() && unchecked.is_empty() {
                println!("CLEAN Nothing of the lab is left outside its record.");
            } else if leftovers.is_empty() {
                println!("NONE FOUND in the places that could be read.");
            } else if looked_only {
                let being_deleted = found.iter().filter(|line| line.starts_with("STILL BEING DELETED ")).count();
                for line in look_advice(leftovers.len() - being_deleted, being_deleted, unchecked.is_empty()) {
                    println!("{line}");
                }
            }
            if !unchecked.is_empty() {
                problems.push(format!("Could not check {} source(s).", unchecked.len()));
            }
            if !left.is_empty() {
                problems.push(format!("{} leftover(s) were not removed.", left.len()));
            }
            // Azure is at it and nothing failed, but nothing has confirmed
            // it gone either: as after Dehydrate, the command does not end
            // as done, so a script does not go on to forget the lab.
            if !deleting.is_empty() {
                if left.is_empty() && unchecked.is_empty() {
                    println!("ALMOST CLEAN: Azure is still deleting {} item(s). Run sweep --remove --yes again in 15 minutes to confirm they are gone.", deleting.len());
                }
                problems.push("Azure is still deleting some of the leftovers.".into());
            }
        }
        _ => {}
    }
    if problems.is_empty() { Ok(()) } else { Err(problems.join(" ")) }
}

/// One line for something a sweep found. `looked_only`: no --remove, so
/// the line is all the command says about it.
pub(super) fn found_line(item: &Value, looked_only: bool) -> String {
    let text = |key: &str| item.get(key).and_then(Value::as_str).unwrap_or_default();
    let (kind, name) = (text("kind"), text("name"));
    // As engine::sweep::Leftover marks it: Azure is at it, and the app has no way to delete it.
    if looked_only && text("deleteUrl").is_empty() && kind.contains("being deleted") {
        return format!("STILL BEING DELETED {}: {name}", kind.replace(" (being deleted)", "").replace(", being deleted)", ")"));
    }
    let billable = item.get("billable").and_then(Value::as_bool).unwrap_or(false);
    format!("LEFTOVER {kind}{}: {name}", if billable { " (costs money)" } else { "" })
}

/// What a look says to do next. `to_remove`: leftovers that are still
/// there; `being_deleted`: those Azure is already deleting, which
/// --remove could do nothing about.
pub(super) fn look_advice(to_remove: usize, being_deleted: usize, all_read: bool) -> Vec<String> {
    let mut lines = Vec::new();
    if to_remove > 0 {
        lines.push("Run again with --remove --yes to delete them.".to_owned());
    }
    if being_deleted > 0 && to_remove == 0 && all_read {
        lines.push(format!("ALMOST CLEAN: Azure is still deleting {being_deleted} item(s), and nothing else is left. Run sweep again in 15 minutes to confirm they are gone."));
    } else if being_deleted > 0 {
        lines.push(format!("Azure is still deleting {being_deleted} item(s): there is nothing to do for those but look again in 15 minutes."));
    }
    lines
}

/// What the engine calls a leftover removal's retry: the app's button (the
/// command went through the open app) or, run here, "the same command again".
/// A cleanup's retry where no window is, as the engine is told to name it.
pub(super) const SAME_COMMAND: &str = "the same command again";
const SWEEP_AGAIN: [&str; 2] = ["Remove leftovers again", SAME_COMMAND];

/// Why a leftover stayed, as the command line should say it: the engine
/// names the retry and words each sentence for a button. Connect's buttons
/// stay: a text that still names them came from the open app, whose window
/// has them.
pub(super) fn sweep_reason(text: &str) -> String {
    SWEEP_AGAIN.iter().fold(text.to_owned(), |said, again| run_again(&said, again))
}

/// Why something stayed after a removal that ran here, where no window is:
/// its retry (`again`, as the engine names it) is the same command, and
/// Connect's buttons are the commands that do the same for lab `lab`.
pub(super) fn reason_here(text: &str, again: &str, lab: &str) -> String {
    for_command_line(&run_again(text, again), Some(lab))
}

/// The result of a cleanup that ran here, where no window is: every reason
/// names commands (the retry, Connect's buttons, what removes a kept item),
/// so the JSON and the closing lines made from it say the same.
pub(super) fn cleanup_said_here(report: &mut engine::DehydrateReport, command: &str, lab: &str) {
    let again = retry_button(command);
    for residual in &mut report.residuals {
        residual.reason = for_command_line(&cleanup_said(residual, again), Some(lab));
    }
}

/// A cleanup's retry said as a command, in every sentence the engine puts
/// it in: after "Choose" or "choose" (worded for a button), at the start of
/// a sentence ("… . X once that is fixed.") or inside one ("…, then X.",
/// "They stay on the record: X once …").
fn run_again(text: &str, again: &str) -> String {
    let mut pieces = text.split(again);
    let mut said = pieces.next().unwrap_or_default().to_owned();
    for rest in pieces {
        let (keep, verb) = match () {
            _ if said.ends_with("Choose ") => (said.len() - "Choose ".len(), "Run "),
            _ if said.ends_with("choose ") => (said.len() - "choose ".len(), "run "),
            // Said as a command already.
            _ if said.ends_with("Run ") || said.ends_with("run ") => (said.len(), ""),
            _ if said.is_empty() || said.ends_with(". ") => (said.len(), "Run "),
            _ => (said.len(), "run "),
        };
        said.truncate(keep);
        said.push_str(verb);
        said.push_str("the same command again");
        said.push_str(rest);
    }
    said
}

/// One line per Juice Shop DNS record: its status, type, name and value,
/// then what to do.
pub(super) fn juice_lines(records: &[engine::dns::DnsRecord]) -> Vec<String> {
    records
        .iter()
        .map(|r| {
            let status = serde_json::to_value(r.status).ok().and_then(|v| v.as_str().map(str::to_ascii_uppercase)).unwrap_or_default();
            let value = if r.value.is_empty() { "(not known yet)" } else { r.value.as_str() };
            format!("{status:<9} {:<5} {:<32} {value}  {}{}", r.kind, r.name, if r.required { "" } else { "(optional) " }, r.note)
        })
        .collect()
}

/// The lab's web apps at your domain: the provider, each host's code, every
/// record, and what is next.
pub(super) fn web_address_lines(found: &engine::web_addresses::WebAddresses) -> Vec<String> {
    use engine::web_addresses::Phase;
    if found.phase == Phase::Domain {
        return vec![
            format!(r"WAITING   {} of {} steps wait for your domain; the others go on.", found.waiting, found.steps),
            r"NEXT web-addresses --domain <your domain>. Without a domain: web-addresses --domain none (Juice Shop then answers at its Azure address, and what needs a domain is turned off).".into(),
        ];
    }
    if found.hosts.is_empty() {
        return vec![r"No web app of the lab has a host name at your domain. Set one: options --juice on, then web-addresses --domain <your domain>.".into()];
    }
    let mut lines = vec![format!(r"DOMAIN {} DNS at {}", found.domain, found.provider.as_ref().map_or(r"(not known)", |p| p.name.as_str()))];
    lines.extend(found.hosts.iter().map(|h| {
        let code = if h.code.is_empty() { if h.skipped { r"left out" } else { r"no code yet" } } else { h.code.as_str() };
        format!(r"HOST {} code: {code}{}", h.host, if h.verified { r" (verified)" } else { "" })
    }));
    for group in &found.groups {
        if group.records.is_empty() {
            lines.push(format!(r"WAITING   records for {}: Azure has not given their values yet", group.host));
        }
        lines.extend(juice_lines(&group.records));
    }
    lines.push(match found.phase {
        Phase::Domain => "",
        Phase::Codes => r"NEXT In Perception > Agents > Web App Pen Test Agent > Approved targets, add each HOST with no code yet, then web-addresses --host <host> --token <its verification token>. Without the pen test: web-addresses --answer skip.",
        Phase::Dns => r"NEXT Add the records that are not FOUND at your DNS provider. A CNAME must not go through a proxy. web-addresses --file saves them as one file to import.",
        Phase::Verify => r"NEXT In Perception > Approved targets, use Verify on each HOST with a code, then web-addresses --answer verified.",
        Phase::Done => r"READY Nothing here waits for you.",
    }.into());
    lines
}

/// Prints each step's advanced hunting queries: a QUERY line with the step
/// and title, what it is for, then the query and a blank line.
/// `identity`: the lab's id when its Active Directory option is on.
pub(super) fn print_queries(step: Option<&str>, vms: Option<&engine::hunting::LabVms>, identity: Option<&str>) -> Result<(), String> {
    let steps: Vec<&'static str> = match step {
        Some(step) => vec![crate::step_catalog().into_iter().find(|s| s.id == step).ok_or_else(|| format!("Unknown step {step}. See `steps`."))?.id],
        None => crate::step_catalog().into_iter().map(|s| s.id).collect(),
    };
    let mut any = false;
    for id in steps {
        let mut queries = engine::hunting::for_step(id, vms);
        queries.extend(identity.map(|lab| engine::identity::step_queries(id, lab)).unwrap_or_default());
        for query in queries {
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
