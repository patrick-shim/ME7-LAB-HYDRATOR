//! Copies a secret (a Temporary Access Pass) to the clipboard and clears it a
//! minute later if the clipboard still holds it. Done here rather than in the
//! window: a web view may not read or write the clipboard while it is in the
//! background, which is exactly when the pass is being pasted elsewhere.
//! Windows clipboard history and cloud sync, and macOS clipboard managers
//! that honour the concealed type, are asked not to keep a copy.

use std::sync::Mutex;
use std::time::Duration;

/// Secrets copied and not yet cleared: cleared at once when the app exits.
static PENDING: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// How long a copied secret stays on the clipboard.
pub const CLEAR_AFTER: Duration = Duration::from_secs(60);

/// Another app can hold the clipboard for a moment: tries to clear it, one
/// second apart.
const CLEAR_TRIES: u32 = 10;

fn open() -> Result<arboard::Clipboard, String> {
    arboard::Clipboard::new().map_err(|e| format!("Could not open the clipboard: {e}"))
}

fn put(board: &mut arboard::Clipboard, value: &str) -> Result<(), arboard::Error> {
    #[cfg(windows)]
    {
        use arboard::SetExtWindows;
        board.set().exclude_from_history().exclude_from_cloud().exclude_from_monitoring().text(value)
    }
    #[cfg(target_os = "macos")]
    {
        use arboard::SetExtApple;
        board.set().exclude_from_history().text(value)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        board.set_text(value)
    }
}

/// Clears the clipboard if it still holds `value`. Something the user copied
/// since is left alone. False only when the clipboard could not be read or
/// cleared, so the secret may still be there.
pub fn clear_if_unchanged(value: &str) -> bool {
    match open() {
        Ok(mut board) => match board.get_text() {
            Ok(text) if text == value => board.clear().is_ok(),
            Ok(_) | Err(arboard::Error::ContentNotAvailable) => true,
            Err(_) => false,
        },
        Err(_) => false,
    }
}

/// On exit: clears every secret copied less than a minute ago.
pub fn clear_pending() {
    let pending = std::mem::take(&mut *PENDING.lock().unwrap_or_else(|e| e.into_inner()));
    for value in pending {
        clear_if_unchanged(&value);
    }
}

/// Copies `value` now. The caller decides how to wait for the clear: the app
/// starts a background thread; the command line waits in place.
pub fn copy(value: &str) -> Result<(), String> {
    let mut board = open()?;
    put(&mut board, value).map_err(|e| format!("Could not copy to the clipboard: {e}"))
}

/// Copies `value` and clears it after [`CLEAR_AFTER`] on a background thread.
pub fn copy_then_clear(value: String) -> Result<(), String> {
    copy(&value)?;
    PENDING.lock().unwrap_or_else(|e| e.into_inner()).push(value.clone());
    std::thread::spawn(move || {
        std::thread::sleep(CLEAR_AFTER);
        // One that could not be cleared stays on the list for the exit.
        if clear_in_tries(&value) {
            let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(at) = pending.iter().position(|v| *v == value) {
                pending.remove(at);
            }
        }
    });
    Ok(())
}

/// [`clear_if_unchanged`], tried again while another app holds the clipboard.
pub fn clear_in_tries(value: &str) -> bool {
    (1..=CLEAR_TRIES).any(|attempt| {
        let cleared = clear_if_unchanged(value);
        if !cleared && attempt < CLEAR_TRIES {
            std::thread::sleep(Duration::from_secs(1));
        }
        cleared
    })
}

/// Waits until the command line is stopped or its window goes away, so a
/// secret it copied is cleared on every way out: Ctrl+C everywhere; closing
/// the console window or Ctrl+Break on Windows; closing the Terminal tab
/// (hangup) or a kill (terminate) on a Mac. Windows gives a closing console a
/// few seconds, enough to clear.
pub async fn until_stopped() {
    #[cfg(windows)]
    {
        use tokio::signal::windows::{ctrl_break, ctrl_close};
        if let (Ok(mut close), Ok(mut brk)) = (ctrl_close(), ctrl_break()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = close.recv() => {}
                _ = brk.recv() => {}
            }
            return;
        }
    }
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        if let (Ok(mut hangup), Ok(mut terminate)) = (signal(SignalKind::hangup()), signal(SignalKind::terminate())) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = hangup.recv() => {}
                _ = terminate.recv() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}
