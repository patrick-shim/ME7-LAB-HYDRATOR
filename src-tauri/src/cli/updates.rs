//! Updates and the computer check (`update`, `prereqs`).

use super::args::Args;
use super::output::print;
use serde_json::{json, Value};

/// `update`: the window's "Check for updates" and its "Install updates by
/// themselves" switch. With the app open it installs there (the window
/// restarts); without it, Windows downloads, checks the signature and starts
/// the installer.
pub(super) async fn update(args: &Args) -> Result<(), String> {
    use crate::updater;
    // As the app does at start, so both report the same setting.
    updater::bring_defaults_up_to_date();
    let action = if args.value("auto").is_some() { "auto" } else if args.flag("check-only") { "check" } else { "install" };
    match action {
        "auto" => {
            let on = match args.value("auto").unwrap_or_default() {
                "on" | "true" | "yes" => true,
                "off" | "false" | "no" => false,
                other => return Err(format!("--auto takes on or off, not '{other}'.")),
            };
            updater::set_auto(on)?;
            print(&serde_json::to_value(updater::status()).unwrap_or_default());
            println!("AUTO UPDATE {}", if on { "ON" } else { "OFF" });
            Ok(())
        }
        "check" => {
            let client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(30)).build().map_err(|e| e.to_string())?;
            let latest = updater::fetch_latest(&client).await?;
            let current = env!("CARGO_PKG_VERSION");
            let newer = updater::is_newer(&latest.version, current);
            print(&json!({ "current": current, "latest": latest.version, "newer": newer, "auto": updater::auto_enabled(), "platform": updater::platform_key() }));
            println!("{} {}", if newer { "UPDATE AVAILABLE" } else { "UP TO DATE" }, if newer { latest.version.as_str() } else { current });
            Ok(())
        }
        "update" | "install" => {
            if !args.flag("local") {
                if let Some(endpoint) = crate::control::find() {
                    // On Windows the app ends itself to let the installer in, often
                    // before it can answer: that is the update starting, not a failure.
                    let client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(30)).build().map_err(|e| e.to_string())?;
                    let coming = updater::fetch_latest(&client).await.ok().filter(|l| updater::is_newer(&l.version, env!("CARGO_PKG_VERSION"))).map(|l| l.version);
                    let status = match crate::control::send(&endpoint, "update", json!({})).await {
                        Ok(status) => status,
                        Err(e) if coming.is_some() && updater::closed_for_install(&e) => {
                            println!("INSTALLING {}: the app closed to install it and starts again by itself.", coming.unwrap_or_default());
                            return Ok(());
                        }
                        Err(e) => return Err(e),
                    };
                    print(&status);
                    if let Some(message) = status.get("message").and_then(Value::as_str) {
                        println!("{message}");
                    }
                    return Ok(());
                }
            }
            if let Some((_, held)) = crate::lablock::held_elsewhere().into_iter().next() {
                return Err(format!("{} is still running. Update when it ends.", held.label));
            }
            let client = updater::download_client()?;
            let latest = updater::fetch_latest(&client).await?;
            if !updater::is_newer(&latest.version, env!("CARGO_PKG_VERSION")) {
                println!("UP TO DATE {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            println!("{}", updater::install_headless(&client, &latest).await?);
            Ok(())
        }
        _ => unreachable!(),
    }
}

/// What `prereqs` says instead of installing while something runs on this
/// computer. `--check-only` installs nothing, so it never waits.
pub(super) fn waits_for_a_run(check_only: bool, running: Option<&str>) -> Option<String> {
    let label = running.filter(|_| !check_only)?;
    Some(format!("{} is running on this computer, and installing modules under a running step could break it. Run cli prereqs again when it has ended, or add --check-only to look without installing.", label))
}

/// The window's computer check: PowerShell 7, the modules and the network,
/// fixed (with retries) unless --check-only. --skip-powershell runs only the
/// module script, as the silent Windows installer does.
pub(super) async fn prereqs(args: &Args) -> Result<(), String> {
    // As in the window: installing modules under a running step could break
    // that step. This comes before every way the command installs.
    let running = crate::lablock::held_elsewhere().into_iter().next().map(|(_, held)| held.label);
    if let Some(refusal) = waits_for_a_run(args.flag("check-only"), running.as_deref()) {
        return Err(refusal);
    }
    if args.flag("skip-powershell") {
        let mut result = crate::prereqs::run(args.flag("check-only"), true, |line| eprintln!("PREREQS: {}", said_here(&line))).await.map_err(|e| said_here(&e))?;
        details_said_here(&mut result);
        print(&result);
        let (ready, line) = crate::prereqs::summary(&result, cfg!(windows));
        let line = said_here(&line);
        println!("{} {line}", if ready { "READY" } else { "NOT READY" });
        return if ready { Ok(()) } else { Err(format!("Not ready: {line}")) };
    }
    let client = reqwest::Client::builder().user_agent(concat!("ME7LabHydrator/", env!("CARGO_PKG_VERSION"))).build().map_err(|e| e.to_string())?;
    let mut emit = |event: crate::computer::Event| match event {
        crate::computer::Event::Item(item) => {
            crate::activitylog::write("computer", "item", "", &format!("{}: {:?} {}", item.label, item.state, item.detail));
            // A row still being checked has no detail yet: no dangling colon.
            if item.detail.trim().is_empty() {
                eprintln!("ITEM {:?} {}", item.state, item.label)
            } else {
                eprintln!("ITEM {:?} {}: {}", item.state, item.label, said_here(&item.detail))
            }
        }
        crate::computer::Event::Line(line) => {
            crate::activitylog::write("computer", "line", "", &line);
            eprintln!("PREREQS: {}", said_here(&line))
        }
    };
    let mut report = crate::computer::check(&client, !args.flag("check-only"), args.value("only"), &mut emit).await.map_err(|e| said_here(&e))?;
    for item in &mut report.items {
        item.detail = said_here(&item.detail);
    }
    print(&serde_json::to_value(&report).map_err(|e| e.to_string())?);
    let line = said_here(&crate::computer::summary(&report));
    println!("{} {line}", if report.ready { "READY" } else { "NOT READY" });
    if report.ready { Ok(()) } else { Err(format!("Not ready: {line}")) }
}

/// A computer check's words name the window's buttons; here they name the command.
fn said_here(text: &str) -> String {
    super::output::for_command_line(text, None)
}

/// The module script's own words about each item (its result's `details`),
/// said for the command line like the rows of the full check.
pub(super) fn details_said_here(result: &mut Value) {
    for detail in result.get_mut("details").and_then(Value::as_object_mut).into_iter().flat_map(|details| details.values_mut()) {
        if let Some(said) = detail.as_str().map(said_here) {
            *detail = Value::String(said);
        }
    }
}
