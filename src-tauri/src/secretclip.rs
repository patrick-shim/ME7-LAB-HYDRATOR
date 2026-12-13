//! Copies a secret (a Temporary Access Pass) to the clipboard and clears it a
//! minute later if the clipboard still holds it. Done here rather than in the
//! window: a web view may not read or write the clipboard while it is in the
//! background, which is exactly when the pass is being pasted elsewhere.
//! Windows clipboard history and cloud sync, and macOS clipboard managers
//! that honour the concealed type, are asked not to keep a copy.

use std::time::Duration;

/// How long a copied secret stays on the clipboard.
pub const CLEAR_AFTER: Duration = Duration::from_secs(60);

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
/// since is left alone.
pub fn clear_if_unchanged(value: &str) {
    if let Ok(mut board) = open() {
        if board.get_text().ok().as_deref() == Some(value) {
            let _ = board.clear();
        }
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
    std::thread::spawn(move || {
        std::thread::sleep(CLEAR_AFTER);
        clear_if_unchanged(&value);
    });
    Ok(())
}
