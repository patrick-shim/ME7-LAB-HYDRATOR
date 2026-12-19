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

/// The window's computer check: PowerShell 7, the modules and the network,
/// fixed (with retries) unless --check-only. --skip-powershell runs only the
/// module script, as the silent Windows installer does.
pub(super) async fn prereqs(args: &Args) -> Result<(), String> {
    if args.flag("skip-powershell") {
        let result = crate::prereqs::run(args.flag("check-only"), true, |line| eprintln!("PREREQS: {line}")).await?;
        print(&result);
        let (ready, line) = crate::prereqs::summary(&result, cfg!(windows));
        println!("{} {line}", if ready { "READY" } else { "NOT READY" });
        return if ready { Ok(()) } else { Err(format!("Not ready: {line}")) };
    }
    let client = reqwest::Client::builder().user_agent(concat!("E7LabHydrator/", env!("CARGO_PKG_VERSION"))).build().map_err(|e| e.to_string())?;
    let mut emit = |event: crate::computer::Event| match event {
        crate::computer::Event::Item(item) => {
            crate::activitylog::write("computer", "item", "", &format!("{}: {:?} {}", item.label, item.state, item.detail));
            // A row still being checked has no detail yet: no dangling colon.
            if item.detail.trim().is_empty() {
                eprintln!("ITEM {:?} {}", item.state, item.label)
            } else {
                eprintln!("ITEM {:?} {}: {}", item.state, item.label, item.detail)
            }
        }
        crate::computer::Event::Line(line) => {
            crate::activitylog::write("computer", "line", "", &line);
            eprintln!("PREREQS: {line}")
        }
    };
    let report = crate::computer::check(&client, !args.flag("check-only"), args.value("only"), &mut emit).await?;
    print(&serde_json::to_value(&report).map_err(|e| e.to_string())?);
    let line = crate::computer::summary(&report);
    println!("{} {line}", if report.ready { "READY" } else { "NOT READY" });
    if report.ready { Ok(()) } else { Err(format!("Not ready: {line}")) }
}
