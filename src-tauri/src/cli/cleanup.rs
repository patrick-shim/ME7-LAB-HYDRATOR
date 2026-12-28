//! Dehydrate, Save cost and what a cleanup looks at first.

use super::args::Args;
use super::output::{adopted_lines, headlines, print, tenant_wide_line};
use super::sign_in::{resume, save_rotated};
use super::through_app::tenant_choice;
use crate::engine;
use crate::lablock::{LabWork, Work};
use crate::AppState;
use serde_json::json;

/// `cli other-labs`.
pub(super) async fn other_labs(state: &AppState, args: &Args, id: String) -> Result<(), String> {
    let ctx = crate::lab_context(state, &id).await?;
    if let Some(other) = args.value("remove-lab") {
        if !args.flag("yes") {
            return Err(format!("This deletes the objects of lab {other}. Pass --yes."));
        }
        // Held like any other removal: a window run on this lab waits, and an update does not start under it.
        let _work = LabWork::start(&id, Work::Sweep, &format!("Removing the objects of lab {other}"))?;
        let api: std::sync::Arc<dyn crate::api::Api> = std::sync::Arc::new(crate::engine_api(state, &id, true));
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
        let api = crate::engine_api(state, &id, false);
        let found = crate::other_labs(&ctx, &api, &state.journal).await?;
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
    Ok(())
}

/// `cli sweep`.
pub(super) async fn sweep(state: &AppState, args: &Args, id: String) -> Result<(), String> {
    let remove = args.flag("remove");
    if remove && !args.flag("yes") {
        return Err("Removing leftovers deletes them. Pass --remove --yes.".into());
    }
    let _work = LabWork::start(&id, Work::Sweep, &if remove { format!("Removing leftovers of lab {id}") } else { format!("Looking for leftovers of lab {id}") })?;
    let ctx = crate::lab_context(state, &id).await?;
    let api = crate::engine_api(state, &id, true);
    // Refused while another computer runs the lab (see the window's sweep).
    let mark = if remove { Some(crate::mark_run(state, &id, "Remove leftovers").await?) } else { None };
    let mut findings = match crate::engine::sweep::find(&ctx, &api, &state.journal).await {
        Ok(findings) => findings,
        Err(e) => {
            if let Some(mark) = mark {
                mark.end().await;
            }
            return Err(e);
        }
    };
    crate::hold_live_lab(state, &id, &mut findings)?;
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
    Ok(())
}

/// `cli tenant-wide`.
pub(super) async fn tenant_wide(state: &AppState, id: String) -> Result<(), String> {
    // With a remembered sign-in, the grants this lab gave on another
    // computer are recorded first, as the window does, so the list
    // is the one dehydrate --undo-all acts on.
    match resume(state, &id).await {
        Ok(()) => {
            match crate::lab_context(state, &id).await {
                Ok(ctx) => {
                    let api = crate::engine_api(state, &id, true);
                    for line in adopted_lines(&engine::adopt_lab_grants(&ctx, &api, &state.journal).await, &id) {
                        println!("{line}");
                    }
                }
                Err(e) => println!("NOTE {e} Grants this lab made on another computer may be missing from this list."),
            }
            save_rotated(state, &id).await?;
        }
        Err(e) => println!("NOTE Not signed in ({e}), so grants this lab made on another computer may be missing from this list."),
    }
    let items = engine::tenant_wide_items(&state.journal, &id, &engine::steps::catalog())?;
    for item in &items {
        tenant_wide_line(item);
    }
    print(&serde_json::to_value(items).unwrap_or_default());
    Ok(())
}

/// `cli dehydrate`.
pub(super) async fn dehydrate(state: &AppState, args: &Args, id: String) -> Result<(), String> {
    if !args.flag("yes") {
        return Err("Dehydrate deletes the lab's resources. Pass --yes.".into());
    }
    let _work = LabWork::start(&id, Work::Dehydrate, &format!("Dehydrating lab {id}"))?;
    let ctx = crate::lab_context(state, &id).await?;
    let api = crate::engine_api(state, &id, true);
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
    let keep = engine::kept_steps(&items, Some(&tenant_choice(args, &items)?));
    // Unread permissions hold nothing back: a removal that lacks one says so itself.
    for gap in crate::lab_app_gaps(state, Some("dehydrate")).await.unwrap_or_default() {
        // The activity log keeps the window's words; the line here names the commands.
        crate::activitylog::write(&id, "undo", "", &gap);
        println!("WARN {}", super::output::for_command_line(&gap, Some(&id)));
    }
    let mark = crate::mark_run(state, &id, "Dehydrate").await?;
    let mark = crate::once_off(None, mark, crate::turn_threat_articles_off(state, &id)).await?;
    let progress = |m: String| {
        crate::activitylog::write(&id, "undo", "", &m);
        println!("UNDO {m}")
    };
    let report = crate::dehydrate_everything(&ctx, &api, &state.journal, &keep, crate::unread_before(&adopted), progress).await;
    mark.end().await;
    save_rotated(state, &id).await?;
    let report = report.inspect_err(|e| crate::activitylog::write(&id, "error", "", &format!("Stopped: {e}")))?;
    let mut report = crate::after_dehydrate(&ctx, &api, &state.journal, report).await?;
    let _ = crate::portal_sign_in::forget(&ctx.lab_id);
    // The engine words each reason for the window: here the way on is a command, in the result and in the closing lines.
    super::output::cleanup_said_here(&mut report, "dehydrate", &id);
    let value = serde_json::to_value(report).unwrap_or_default();
    print(&value);
    headlines("dehydrate", &value)?;
    Ok(())
}

/// `cli billable`.
pub(super) async fn billable(state: &AppState, id: String) -> Result<(), String> {
    // As the window counts them: the personas holding the lab's license,
    // read with the kept sign-in when there is one; without it, every
    // persona the lab gave a license (at most that many).
    let signed_in = resume(state, &id).await.is_ok();
    let licensed = crate::commands::save_cost::license_holders(state, &id).await?.len();
    if signed_in {
        save_rotated(state, &id).await?;
    }
    print(&serde_json::to_value(engine::billable_preview(&state.journal, &id, &engine::steps::catalog(), licensed)?).unwrap_or_default());
    Ok(())
}

/// `cli remove-billable`.
pub(super) async fn remove_billable(state: &AppState, args: &Args, id: String) -> Result<(), String> {
    if !args.flag("yes") {
        return Err("This deletes the lab's billable Azure resources. Pass --yes.".into());
    }
    let _work = LabWork::start(&id, Work::RemoveBillable, &format!("Removing billable resources of lab {id}"))?;
    let ctx = crate::lab_context(state, &id).await?;
    let api = crate::engine_api(state, &id, true);
    let users: Vec<String> = if args.flag("keep-licenses") {
        vec![]
    } else {
        state.journal.outputs(&id)?.into_iter().filter(|(k, _)| k.starts_with("user:")).map(|(_, v)| v).collect()
    };
    let mark = crate::mark_run(state, &id, "Save cost").await?;
    let mark = crate::once_off(None, mark, crate::turn_threat_articles_off(state, &id)).await?;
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
    save_rotated(state, &id).await?;
    let mut report = report.inspect_err(|e| crate::activitylog::write(&id, "error", "", &format!("Stopped: {e}")))?;
    report.residuals.extend(adopted.residuals(engine::unchecked_billing, "Choose Save cost again."));
    crate::nothing_billable_left(&ctx, &api, &state.journal, &mut report, args.flag("keep-licenses")).await;
    // The engine words each reason for the window: here the way on is a command, in the result and in the closing lines.
    super::output::cleanup_said_here(&mut report, "remove-billable", &id);
    let value = serde_json::to_value(report).unwrap_or_default();
    print(&value);
    headlines("remove-billable", &value)?;
    Ok(())
}

/// Dehydrate > Remove Active Directory: without --yes, what it would remove.
pub(super) async fn identity_remove(state: &AppState, args: &Args, id: String) -> Result<(), String> {
    if !args.flag("yes") {
        match engine::identity::removal(&state.journal, &id)? {
            Some(removal) => engine::identity::removal_lines(&removal).iter().for_each(|line| println!("{line}")),
            None => println!("NOTHING ON RECORD this computer built nothing of the Active Directory of lab {id}. With --yes the app still looks for resource group {} in Azure.", engine::identity::rg_name(&id)),
        }
        return Err("Remove Active Directory deletes the lab's domain controller and member server. Pass --yes.".into());
    }
    let _work = LabWork::start(&id, Work::IdentityRemove, &format!("Removing the Active Directory of lab {id}"))?;
    resume(state, &id).await?;
    let ctx = crate::lab_context(state, &id).await?;
    let api = crate::engine_api(state, &id, true);
    // Refused while another computer works on the lab: the option stays as it is.
    let mark = crate::mark_run(state, &id, "Remove Active Directory").await?;
    let mark = crate::once_off(None, mark, crate::turn_identity_off(state, &id)).await?;
    let report = engine::remove_identity(&ctx, &api, &state.journal, |m| {
        crate::activitylog::write(&id, "undo", "", &m);
        println!("UNDO {m}")
    })
    .await;
    mark.end().await;
    save_rotated(state, &id).await?;
    let mut report = report.inspect_err(|e| crate::activitylog::write(&id, "error", "", &format!("Stopped: {e}")))?;
    // The engine words each reason for the window: here the way on is a command, in the result and in the closing lines.
    super::output::cleanup_said_here(&mut report, "identity-remove", &id);
    let value = serde_json::to_value(report).unwrap_or_default();
    print(&value);
    println!("NOTE Active Directory and Defender for Identity is off in Lab options: options --identity on, then hydrate, builds a new domain.");
    headlines("identity-remove", &value)?;
    Ok(())
}
