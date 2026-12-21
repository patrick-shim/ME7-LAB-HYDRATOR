//! What the command line prints: JSON, the steps that wait for you, license
//! plans, chat answers, teardown headlines, DNS records and hunting queries.

use crate::AppState;
use crate::engine;
use crate::engine::journal::StepState;
use serde_json::Value;
/// Text written for the window, said for the command line: a button it
/// names becomes the command that does the same. `lab` fills the lab id in
/// where the command needs one.
pub(super) fn for_command_line(text: &str, lab: Option<&str>) -> String {
    let lab = lab.map_or(" --lab <id>".to_owned(), |id| format!(" --lab {id}"));
    text.replace(
        "then choose Sign in again on Connect. Otherwise choose Sign in again and use the lab tenant's admin account.",
        &format!("then run cli sign-in{lab} --remember again. Otherwise run it again and sign in with the lab tenant's admin account."),
    )
    .replace("In the app, open This computer and choose Fix everything", "Run cli prereqs")
    .replace("choose Fix everything to ask again", "run cli prereqs --only powershell to ask again")
    .replace("choose Install on this row", "run cli prereqs --only powershell")
    .replace("Install on this row updates it", "cli prereqs --only powershell updates it")
    .replace("Fix everything", "cli prereqs")
    .replace("Choose Check again", "Run cli prereqs again")
    .replace("choose Check again", "run cli prereqs again")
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
pub(super) fn tenant_wide_line(item: &engine::TenantWideItem) {
    println!("TENANT-WIDE {} ({}){}: {}", item.step_id, item.title, if item.billing { ", costs money" } else { "" }, item.affects);
    for change in &item.changes {
        println!("  UNDO WOULD REMOVE {change}");
    }
}

/// The closing lines of a teardown command, the same whether it ran here or
/// through the window, and an error (exit 1) when money may still be spent
/// or something could not be removed or checked.
pub(crate) fn headlines(command: &str, value: &Value) -> Result<(), String> {
    let mut problems: Vec<String> = vec![];
    match command {
        "dehydrate" | "remove-billable" | "remove-lab" | "identity-remove" => {
            use engine::ResidualKind as K;
            let residuals: Vec<engine::Residual> = value.get("residuals").cloned().and_then(|r| serde_json::from_value(r).ok()).unwrap_or_default();
            // The same classification as the window's (engine::Residual::kind).
            let of = |kind: K| residuals.iter().filter(move |r| r.kind() == kind);
            let line = |r: &engine::Residual| format!("{}: {}", r.label, r.reason);
            let still: Vec<String> = of(K::Bad).map(|r| r.label.clone()).collect();
            let failed: Vec<String> = of(K::Failed).map(line).collect();
            let deleting: Vec<String> = of(K::Pending).map(line).collect();
            let unknown: Vec<&engine::Residual> = of(K::Unknown).collect();
            let kept: Vec<String> = of(K::Kept).chain(of(K::KeptBilling)).map(line).collect();
            let kept_billing: Vec<String> = of(K::KeptBilling).map(|r| r.label.clone()).collect();
            let portal = of(K::Portal).count();
            for f in &failed {
                println!("NOT REMOVED {f}");
            }
            for d in &deleting {
                println!("STILL BEING DELETED {d}");
            }
            // Notes: found, not the lab's to remove (Perception billed elsewhere, say).
            for r in of(K::Note) {
                println!("LEFT AS IS {}", line(r));
            }
            for r in &unknown {
                if let Some(what) = r.label.strip_prefix(engine::UNCHECKED) {
                    println!("COULD NOT CHECK {what}: {}", r.reason);
                } else if r.label.starts_with("Billing check:") {
                    println!("COULD NOT CHECK {}", r.label);
                } else {
                    println!("COULD NOT CHECK {}", line(r));
                }
            }
            // Whether money may still be spent: the bill itself, or Perception out of view.
            let bill_unknown = unknown.iter().any(|r| !r.label.starts_with(engine::UNCHECKED));
            if !still.is_empty() {
                println!("STILL BILLING {}", still.join("; "));
                problems.push(format!("Still billing: {}", still.join("; ")));
            } else if !bill_unknown && command != "remove-lab" && command != "identity-remove" {
                // Kept on purpose and still billing (persona licenses, a Defender plan): never "nothing billable".
                if kept_billing.is_empty() {
                    println!("NOTHING BILLABLE LEFT");
                } else {
                    println!("KEPT BILLING what you chose to keep still costs money: {}", kept_billing.join("; "));
                }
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

/// Why a leftover stayed, as the command line should say it: the engine
/// names the app's button (the command went through the open app) or "the
/// same command again", and words the sentence for a button.
pub(super) fn sweep_reason(text: &str) -> String {
    ["Remove leftovers again", "the same command again"].iter().fold(text.to_owned(), |said, again| {
        said.replace(&format!("Choose {again}"), "Run the same command again")
            .replace(&format!("choose {again}"), "run the same command again")
            .replace(&format!(". {again} once"), ". Run the same command again once")
    })
}

/// One line per Juice Shop DNS record: its status, type, name and value,
/// then what to do.
pub(super) fn juice_lines(records: &[engine::juice::DnsRecord]) -> Vec<String> {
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
