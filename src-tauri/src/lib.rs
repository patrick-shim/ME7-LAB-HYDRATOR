mod api;
mod auth;
mod bootstrap;
mod browser;
mod edge_window;
mod closing;
pub mod cli;
mod computer;
mod portal;
mod portal_sign_in;
pub mod engine;
pub mod models;
pub(crate) mod profiles;
pub mod activitylog;
pub mod control;
mod diagnostics;
mod lablock;
mod nextlab;
mod notices;
mod one_window;
mod tenantlab;
mod tenantsetup;
mod prereqs;
mod purview;
mod readiness;
mod record_copies;
mod secretclip;
mod signin_wait;
mod timezone;
mod updater;
mod wire;
mod commands;
mod state;

// What the command line, the updater and the engine use of the app's state
// and of the window's actions.
pub(crate) use commands::dehydrate::{after_dehydrate, dehydrate_everything, drop_after_setup_removal, nothing_billable_left, refuse_if_not_clean, unread_before};
pub(crate) use commands::labs::forget_here;
pub(crate) use commands::leftovers::{hold_live_lab, other_labs, remove_other};
pub(crate) use commands::options::{license_plan_for, license_skus, new_lab_options, persona_catalog, validate_options};
pub(crate) use commands::preferences::{open_page, save_ui_language, saved_ui_language, window_language, UI_LANGUAGES};
pub(crate) use commands::runs::{lab_context, mark_run, refuse_if_billing, step_catalog};
pub(crate) use commands::save_cost::{once_off, turn_identity_off, turn_threat_articles_off};
pub(crate) use commands::scenarios::{agent_chat_for, exposure_action_for, exposure_view_for, hunting_records_for, let_tool_in_for, perception_cost_for, playbook_offer_for, playbook_runs_for, playbook_start_for, prove_owner_for, threat_article_for, scenario_alerts_for, scenario_allowed, scenario_prepare, scenario_ready, scenario_step, scenario_view_for};
pub(crate) use commands::session::{continue_tenant_lab, ensure_access, lab_app_gaps, registration_refusal, signed_in, Ask};
pub(crate) use commands::status::{issue_access_pass_for, vm_power_for};
pub(crate) use commands::web_addresses::{after_run, answer_web_addresses_for, save_dns_file_for, save_web_address_code_for, save_web_address_domain_for, web_addresses_for};
pub(crate) use state::{engine_api, AppState, ConnectedSession, Operation};
// The tests start their labs from these options.
#[cfg(test)]
pub(crate) use commands::options::initial_options;

use serde_json::json;
use tauri::{Emitter, Manager};

/// Writes a panic to the log folder (crash.log), with secrets removed, so a
/// crash leaves a trace even when no window could show it.
pub fn install_panic_log() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let place = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        let what = info.payload().downcast_ref::<&str>().map(|s| (*s).to_owned()).or_else(|| info.payload().downcast_ref::<String>().cloned()).unwrap_or_default();
        let line = format!("{} panic at {place}: {}\n", chrono::Local::now().to_rfc3339(), activitylog::redact(&what));
        let dir = activitylog::dir();
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("crash.log")) {
            use std::io::Write;
            let _ = f.write_all(line.as_bytes());
        }
        previous(info);
    }));
}

/// The window was asked to close while a run works: stop it safely and close
/// once it has stopped, or keep the window open.
fn close_during_run(app: tauri::AppHandle, op: Operation) {
    // Only Hydrate stops part-way; a cleanup finishes what it started.
    let stoppable = op.kind.stoppable();
    let asked = closing::Question::new(window_language().as_deref(), &op, cfg!(windows));
    if !ask_yes_no(&asked) {
        return;
    }
    if stoppable && engine::stop::request(&op.lab_id).is_err() {
        return;
    }
    let _ = app.emit("closing-after-run", op.label.clone());
    activitylog::write(
        &op.lab_id,
        "decision",
        "",
        if stoppable { "Window closed during the run: stopping after the change under way, then closing." } else { "Window closed during the run: closing when it finishes." },
    );
    // Close once the run has let go of the lab (at most a few minutes: steps
    // check for a stop at every wait).
    loop {
        std::thread::sleep(std::time::Duration::from_millis(500));
        let busy = app.state::<AppState>().busy.lock().map(|slot| slot.is_some()).unwrap_or(false);
        if !busy {
            app.exit(0);
            return;
        }
    }
}

const QUIT_MENU_ID: &str = "me7-quit";

/// The Mac's default menu with its Quit (⌘Q) replaced by one that asks first
/// while a run is under way, as closing the window does. (The system's own
/// Quit would end the app mid-change without asking.)
#[cfg(target_os = "macos")]
fn mac_menu(handle: &tauri::AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{Menu, MenuItem, MenuItemKind};
    let menu = Menu::default(handle)?;
    if let Some(MenuItemKind::Submenu(app_menu)) = menu.items()?.into_iter().next() {
        let quit = app_menu
            .items()?
            .iter()
            .position(|item| matches!(item, MenuItemKind::Predefined(p) if p.text().is_ok_and(|t| t.starts_with("Quit"))));
        if let Some(position) = quit {
            app_menu.remove_at(position)?;
            let name = handle.package_info().name.clone();
            let item = MenuItem::with_id(handle, QUIT_MENU_ID, format!("Quit {name}"), true, Some("CmdOrCtrl+Q"))?;
            app_menu.insert(&item, position)?;
        }
    }
    Ok(menu)
}

/// Quit from the menu: at once when idle, otherwise the same question as
/// closing the window during a run.
fn quit_or_ask(app: tauri::AppHandle) {
    let running = app.state::<AppState>().busy.lock().ok().and_then(|slot| slot.clone());
    match running.filter(|op| op.kind != lablock::Work::Update) {
        Some(op) => {
            std::thread::spawn(move || close_during_run(app, op));
        }
        None => app.exit(0),
    }
}

/// Yes / No on Windows, which names those buttons itself; on the Mac, the
/// question's own two.
fn ask_yes_no(asked: &closing::Question) -> bool {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        extern "system" {
            fn MessageBoxW(hwnd: *mut std::ffi::c_void, text: *const u16, caption: *const u16, kind: u32) -> i32;
        }
        let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
        let (body, caption) = (wide(&asked.text), wide("Microsoft ME7 Lab Hydrator"));
        // MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2 | MB_TOPMOST; IDYES = 6.
        // SAFETY: plain Win32 call with NUL-terminated UTF-16 strings that outlive it.
        unsafe { MessageBoxW(std::ptr::null_mut(), body.as_ptr(), caption.as_ptr(), 0x4 | 0x30 | 0x100 | 0x40000) == 6 }
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new("osascript")
            .args(["-e", &format!(r"display dialog {:?} buttons {{{:?}, {:?}}} default button {:?} with icon caution", asked.text, asked.no, asked.yes, asked.no)])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).contains(asked.yes))
            .unwrap_or(false)
    }
}

/// An error before any window exists: shown, and kept in the log folder.
fn startup_error(message: &str) {
    let text = format!("Microsoft ME7 Lab Hydrator could not start.\n\n{message}");
    let _ = std::fs::create_dir_all(activitylog::dir());
    let _ = std::fs::write(activitylog::dir().join("startup-error.txt"), &text);
    message_box(&text);
}

/// A message box of the system's own, for when there is no window.
fn message_box(text: &str) {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        extern "system" {
            fn MessageBoxW(hwnd: *mut std::ffi::c_void, text: *const u16, caption: *const u16, kind: u32) -> i32;
        }
        let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
        let (body, caption) = (wide(text), wide("Microsoft ME7 Lab Hydrator"));
        // SAFETY: plain Win32 call with NUL-terminated UTF-16 strings that outlive it.
        unsafe {
            MessageBoxW(std::ptr::null_mut(), body.as_ptr(), caption.as_ptr(), 0x30);
        }
    }
    #[cfg(not(windows))]
    {
        // The text goes in as an argument, never as part of the script.
        let _ = std::process::Command::new("osascript")
            .args(["-e", "on run argv", "-e", r#"display alert "Microsoft ME7 Lab Hydrator" message (item 1 of argv) as warning"#, "-e", "end run", text])
            .status();
        eprintln!("{text}");
    }
}

/// Up to 1.0.61 the app was "E7 Lab Hydrator.app". Its updater puts a new
/// version where the old one was, so the first start takes today's name and
/// opens the app again from there. Where it may not be renamed (a disk image,
/// a folder of an administrator's), it runs as it is.
#[cfg(target_os = "macos")]
fn take_todays_name() {
    let Ok(program) = std::env::current_exe() else { return };
    // <name>.app/Contents/MacOS/<program>
    let Some(bundle) = program.ancestors().nth(3).filter(|b| b.file_name().is_some_and(|name| name == "E7 Lab Hydrator.app")) else { return };
    let today = bundle.with_file_name("Microsoft ME7 Lab Hydrator.app");
    if today.exists() || std::fs::rename(bundle, &today).is_err() {
        return;
    }
    if std::process::Command::new("/usr/bin/open").arg("-n").arg(&today).status().is_ok_and(|s| s.success()) {
        std::process::exit(0);
    }
}

/// A damaged journal with a good copy: asks whether to restore it. No closes
/// the app; without a copy the start fails below and says what to do.
fn offer_a_copy_of_the_journal() {
    let path = record_copies::journal();
    if !record_copies::damaged(&path) {
        return;
    }
    let Some((copy, made)) = record_copies::newest_good(&path) else { return };
    if !ask_yes_no(&record_copies::question(window_language().as_deref(), made, cfg!(windows))) {
        std::process::exit(0);
    }
    match record_copies::restore(&path, &copy) {
        Ok(aside) => activitylog::write("", "decision", "", &format!(r"The damaged lab journal was put back from the copy of {made}; the damaged file is {}.", aside.display())),
        Err(e) => {
            startup_error(&e);
            std::process::exit(1);
        }
    }
}

pub fn run() {
    #[cfg(target_os = "macos")]
    take_todays_name();
    install_panic_log();
    offer_a_copy_of_the_journal();
    let state = match AppState::new() {
        Ok(state) => state,
        Err(e) => {
            startup_error(&e);
            std::process::exit(1);
        }
    };
    let builder = tauri::Builder::default();
    #[cfg(any(windows, target_os = "macos"))]
    let builder = builder.plugin(one_window::show_the_open_one());
    let builder = builder.plugin(one_window::refuse_beside_an_older_one());
    // Windows has no menu bar; the Mac keeps its default menu, with Quit
    // asking first during a run.
    #[cfg(target_os = "macos")]
    let builder = builder.menu(mac_menu);
    let built = builder
        .manage(state)
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .on_menu_event(|app, event| {
            if event.id() == QUIT_MENU_ID {
                quit_or_ask(app.clone());
            }
        })
        .on_window_event(|window, event| {
            // Only the main window guards a run: the Defender window simply closes
            // (the portal action sees that and stops).
            if window.label() != "main" {
                return;
            }
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle().clone();
                let running = app.state::<AppState>().busy.lock().ok().and_then(|slot| slot.clone());
                // An update download may simply stop: the next start tries again.
                if let Some(op) = running.filter(|op| op.kind != lablock::Work::Update) {
                    // Never close in the middle of a change without asking.
                    api.prevent_close();
                    std::thread::spawn(move || close_during_run(app, op));
                }
            }
            // The hidden Defender window would keep the app running with no
            // window at all: it goes with the main window.
            if let tauri::WindowEvent::Destroyed = event {
                portal::close(window.app_handle());
            }
        })
        .setup(|app| {
            let handle = app.handle().clone();
            let shown = handle.clone();
            signin_wait::watch(move |now, answered| {
                let _ = shown.emit("sign-in-waiting", now);
                // The browser is done: back to the app, which goes on.
                if answered {
                    if let Some(window) = shown.get_webview_window("main") {
                        let _ = window.unminimize();
                        let _ = window.set_focus();
                    }
                }
            });
            engine::activity::set_sink(Box::new(move |lab_id, step_id, message| {
                let _ = handle.emit("lab-activity", json!({ "labId": lab_id, "stepId": step_id, "message": message }));
            }));
            let control_app = app.handle().clone();
            control::serve(move |command, args| commands::control_command(control_app.clone(), command, args));
            // The version in the title bar, so it is never a guess which one runs.
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.set_title(&format!("Microsoft ME7 Lab Hydrator {}", env!("CARGO_PKG_VERSION")));
                // Owner of the PowerShell 7 approval prompt (Fix everything).
                #[cfg(windows)]
                if let Ok(hwnd) = window.hwnd() {
                    prereqs::OWNER_WINDOW.store(hwnd.0 as isize, std::sync::atomic::Ordering::Relaxed);
                }
            }
            updater::on_start(app.handle().clone());
            notices::on_start(app.handle().clone());
            // A Defender sign-in forgotten while its files were still in use.
            let sweeping = app.handle().clone();
            tauri::async_runtime::spawn(async move { portal_sign_in::sweep(&sweeping).await });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::labs::copy_secret, commands::labs::list_labs, commands::labs::start_lab, commands::labs::forget_lab, commands::labs::setup_tenant, commands::labs::set_client_id,
            commands::session::lab_app_permission_gaps, commands::session::get_session, commands::session::sign_in, commands::session::resume_sign_in, commands::session::cancel_sign_in, commands::session::cancel_setup, commands::session::waiting_sign_in, commands::session::show_sign_in, commands::session::cancel_waiting_sign_in, commands::session::sign_out, commands::session::stop_operation,
            commands::options::list_subscriptions, commands::options::select_subscription, commands::options::list_license_skus, commands::options::license_plan, commands::options::persona_catalog, commands::options::default_options, commands::options::time_zones, commands::options::save_options, commands::options::scan_readiness,
            commands::runs::step_catalog, commands::runs::plan_lab, commands::runs::hydrate_lab, commands::runs::verify_guided, commands::runs::run_in_portal,
            commands::scenarios::agent_chat, commands::scenarios::perception_cost, commands::scenarios::scenario_alerts, commands::scenarios::hunting_records, commands::scenarios::exposure_view, commands::scenarios::exposure_action, commands::scenarios::prove_owner, commands::scenarios::let_tool_in, commands::scenarios::threat_article_look, commands::scenarios::playbook_runs, commands::scenarios::playbook_offer, commands::scenarios::playbook_start, commands::scenarios::scenario_view, commands::scenarios::scenario_run,
            commands::status::vm_access, commands::status::lab_status, commands::status::issue_access_pass, commands::status::vm_power,
            commands::web_addresses::web_addresses, commands::web_addresses::save_web_address_code, commands::web_addresses::save_web_address_domain, commands::web_addresses::answer_web_addresses, commands::web_addresses::save_dns_file,
            commands::dehydrate::tenant_wide_preview, commands::dehydrate::dehydrate_preview, commands::dehydrate::dehydrate_lab, commands::dehydrate::remove_tenant_setup, commands::dehydrate::setup_removal_blocker, commands::dehydrate::grants_checked,
            commands::save_cost::billable_preview, commands::save_cost::remove_billable, commands::save_cost::identity_removal, commands::save_cost::remove_identity,
            commands::leftovers::find_other_labs, commands::leftovers::remove_other_lab, commands::leftovers::sweep_lab,
            commands::preferences::browser_profiles, commands::preferences::set_browser_profile, commands::preferences::open_external, commands::preferences::ui_language, commands::preferences::set_ui_language,
            commands::app::current_operation, commands::app::save_diagnostics, commands::app::update_status, commands::app::notices, commands::app::check_for_updates, commands::app::set_auto_update, commands::app::computer_check,
        ])
        .build(tauri::generate_context!());
    let app = match built {
        Ok(app) => app,
        Err(e) => {
            // On Windows the usual cause is a missing WebView2 runtime (for
            // example Windows 10 LTSC, or a PC where IT never approved it).
            let hint = if cfg!(windows) {
                "\n\nThe app's window needs the Microsoft Edge WebView2 Runtime. If this PC does not have it, install \"Microsoft Edge WebView2 Runtime\" from Company Portal, ask IT, or run Microsoft's installer from https://go.microsoft.com/fwlink/p/?LinkId=2124703. Then start Microsoft ME7 Lab Hydrator again."
            } else {
                ""
            };
            startup_error(&format!("The window could not be created: {e}{hint}"));
            std::process::exit(1);
        }
    };
    app.run(|app, event| match event {
        // A request to end the app (not ours: app.exit passes a code) waits
        // for the same question while a run is under way.
        tauri::RunEvent::ExitRequested { api, code: None, .. } => {
            let running = app.state::<AppState>().busy.lock().ok().and_then(|slot| slot.clone());
            if let Some(op) = running.filter(|op| op.kind != lablock::Work::Update) {
                api.prevent_exit();
                let app = app.clone();
                std::thread::spawn(move || close_during_run(app, op));
            }
        }
        tauri::RunEvent::Exit => {
            control::forget();
            // A copied access pass never outlives the app.
            secretclip::clear_pending();
        }
        _ => {}
    });
}
