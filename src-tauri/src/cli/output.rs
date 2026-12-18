//! What the command line prints: JSON, the steps that wait for you, license
//! plans, chat answers, teardown headlines, DNS records and hunting queries.

use crate::AppState;
use crate::engine;
use crate::engine::journal::StepState;
use serde_json::Value;

pub(super) fn print(value: &Value) {
    println!("{}", serde_json::to_string_pretty(value).unwrap_or_default());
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
            if *step == "licenses" && reason.contains("Borrow licenses") {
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
pub(super) fn print_queries(step: Option<&str>, vms: Option<&engine::hunting::LabVms>) -> Result<(), String> {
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
