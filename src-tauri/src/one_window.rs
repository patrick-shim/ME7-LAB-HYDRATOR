//! One open app on a computer, whatever its version: two windows would each
//! hold a sign-in of their own, and the command line would find only one.
//! From 1.0.59 on (1.0.65 on a Mac) the versions know each other: starting
//! the app again brings the open window forward, and the second start ends.
//! An older version does not answer that call, so this one says it is open
//! and ends instead.

use std::time::Duration;
use tauri::{plugin::TauriPlugin, Wry};

/// How long an app that is just closing (an update restarts it) has to go.
const GOING: Duration = Duration::from_secs(5);

/// Has to be the first plugin: a second start ends here, before it opens
/// anything.
#[cfg(any(windows, target_os = "macos"))]
pub fn show_the_open_one() -> TauriPlugin<Wry> {
    tauri_plugin_single_instance::init(|app, _args, _folder| {
        use tauri::Manager;
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.unminimize();
            let _ = window.set_focus();
        }
    })
}

/// The second plugin: comes here only when no open app answered the first.
pub fn refuse_beside_an_older_one() -> TauriPlugin<Wry> {
    tauri::plugin::Builder::new("one-window")
        .setup(|_app, _api| {
            if let Some(open) = still_open(GOING) {
                crate::message_box(&already_open(crate::window_language().as_deref(), &open.version));
                std::process::exit(0);
            }
            Ok(())
        })
        .build()
}

/// The app that is open, once it had `going` to close.
fn still_open(going: Duration) -> Option<crate::control::Endpoint> {
    let until = std::time::Instant::now() + going;
    loop {
        let open = crate::control::find()?;
        if std::time::Instant::now() >= until {
            return Some(open);
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Shown before there is a window, so its texts are here and not in the
/// window's translations: raw strings, not texts the window lists.
fn already_open(lang: Option<&str>, version: &str) -> String {
    match lang {
        Some("ko") => format!(r"Microsoft ME7 Lab Hydrator {version}이(가) 이미 열려 있습니다. 앱은 한 번에 하나만 실행할 수 있습니다. 열려 있는 앱을 닫은 다음 다시 여세요."),
        Some("ja") => format!(r"Microsoft ME7 Lab Hydrator {version} が既に開いています。アプリは一度に 1 つしか実行できません。開いているアプリを閉じてから、もう一度開いてください。"),
        _ => format!(r"Microsoft ME7 Lab Hydrator {version} is already open. Only one can run at a time: close it, then open this one again."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_message_names_the_open_version_in_each_language() {
        let said: std::collections::HashSet<String> = [None, Some("ko"), Some("ja")].into_iter().map(|lang| already_open(lang, "1.0.58")).collect();
        assert_eq!(said.len(), 3);
        assert!(said.iter().all(|s| s.contains("Hydrator 1.0.58")));
    }
}
