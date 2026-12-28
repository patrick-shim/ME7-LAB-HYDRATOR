//! The Defender window's sign-in, kept on this computer for each lab, so the
//! window asks once and not on every use.
//!
//! The browser keeps it, in a folder of the lab's own beside the app's data,
//! apart from Edge and from every other lab. It goes when the lab's sign-in is
//! forgotten (sign-out, forgetting the lab, removing its tenant setup) and
//! when the lab is dehydrated. The browser lets go of the files a moment after
//! its window closed, and the command line may forget a sign-in while the app
//! is open: a mark beside the folder says it has to go, and nothing signs in
//! with a marked folder.

use std::path::{Path, PathBuf};
use std::time::Duration;

fn root() -> PathBuf {
    crate::profiles::data_dir().join("defender")
}

fn mark(root: &Path, lab_id: &str) -> PathBuf {
    root.join(format!("{lab_id}.forget"))
}

/// The folder to sign in with: none while an earlier one still has to go, or
/// when it cannot be made. The window is private then and keeps nothing.
pub(crate) fn folder(lab_id: &str) -> Option<PathBuf> {
    folder_in(&root(), lab_id)
}

fn folder_in(root: &Path, lab_id: &str) -> Option<PathBuf> {
    if mark(root, lab_id).exists() {
        return None;
    }
    let folder = root.join(lab_id);
    std::fs::create_dir_all(&folder).ok()?;
    Some(folder)
}

/// The sign-in has to go. Without the app, so the command line does the same;
/// [`sweep`] removes what is still in use now.
pub(crate) fn forget(lab_id: &str) -> Result<(), String> {
    forget_in(&root(), lab_id)
}

fn forget_in(root: &Path, lab_id: &str) -> Result<(), String> {
    let folder = root.join(lab_id);
    if !folder.exists() {
        return Ok(());
    }
    std::fs::write(mark(root, lab_id), "").map_err(|e| format!("Could not forget the sign-in of the Defender window: {e}"))?;
    // On a Mac the system keeps it, under the id in this folder.
    if !cfg!(target_os = "macos") {
        remove(root, lab_id);
    }
    Ok(())
}

/// Removes a marked folder, then its mark. Whether it is gone.
fn remove(root: &Path, lab_id: &str) -> bool {
    let folder = root.join(lab_id);
    let gone = !folder.exists() || std::fs::remove_dir_all(&folder).is_ok();
    gone && std::fs::remove_file(mark(root, lab_id)).is_ok()
}

fn marked(root: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(root) else { return vec![] };
    entries.flatten().filter_map(|e| e.file_name().to_str()?.strip_suffix(".forget").map(str::to_owned)).collect()
}

/// Removes every marked sign-in, trying again while the browser still holds one.
pub(crate) async fn sweep(app: &tauri::AppHandle) {
    let root = root();
    for _ in 0..20 {
        let left = marked(&root);
        if left.is_empty() {
            return;
        }
        for lab_id in left {
            if system_let_go(app, &root.join(&lab_id)).await {
                remove(&root, &lab_id);
            }
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

#[cfg(target_os = "macos")]
async fn system_let_go(app: &tauri::AppHandle, folder: &Path) -> bool {
    match store_id(folder, false) {
        Some(id) => app.remove_profile(id).await.is_ok(),
        None => true,
    }
}

#[cfg(not(target_os = "macos"))]
async fn system_let_go(_app: &tauri::AppHandle, _folder: &Path) -> bool {
    true
}

/// macOS keeps a web page's data itself, under an id: kept in the lab's folder.
#[cfg(target_os = "macos")]
fn store_id(folder: &Path, make: bool) -> Option<[u8; 16]> {
    let file = folder.join("store-id");
    if let Some(id) = std::fs::read_to_string(&file).ok().and_then(|text| uuid::Uuid::parse_str(text.trim()).ok()) {
        return Some(id.into_bytes());
    }
    let id = make.then(uuid::Uuid::new_v4)?;
    std::fs::write(&file, id.to_string()).ok()?;
    Some(id.into_bytes())
}

type Builder<'a> = tauri::WebviewWindowBuilder<'a, tauri::Wry, tauri::AppHandle>;

/// The window with the lab's kept sign-in, or private when there is no place for one.
#[cfg(target_os = "macos")]
pub(crate) fn sign_in_with<'a>(window: Builder<'a>, folder: Option<&Path>) -> Builder<'a> {
    // Before macOS 14 a page can only use the data of the whole app: private instead.
    let separate = || std::process::Command::new("/usr/bin/sw_vers").arg("-productVersion").output().ok().and_then(|o| String::from_utf8_lossy(&o.stdout).split('.').next()?.trim().parse::<u32>().ok()).is_some_and(|major| major >= 14);
    match folder.filter(|_| separate()).and_then(|folder| store_id(folder, true)) {
        Some(id) => window.profile_identifier(id),
        None => window.incognito(true),
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn sign_in_with<'a>(window: Builder<'a>, folder: Option<&Path>) -> Builder<'a> {
    match folder {
        Some(folder) => window.data_directory(folder.to_owned()),
        None => window.incognito(true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_forgotten_sign_in_is_never_used_again_and_only_the_labs_own_goes() {
        let root = std::env::temp_dir().join(format!("me7-defender-{}", uuid::Uuid::new_v4().simple()));
        // Nothing kept: nothing to forget, and no mark.
        forget_in(&root, "abc123").unwrap();
        assert!(marked(&root).is_empty());
        let (kept, other) = (folder_in(&root, "abc123").unwrap(), folder_in(&root, "zzz999").unwrap());
        std::fs::write(kept.join("Cookies"), "x").unwrap();
        // Still in use: marked, and no window signs in with it.
        std::fs::write(mark(&root, "abc123"), "").unwrap();
        assert_eq!(folder_in(&root, "abc123"), None);
        assert_eq!(marked(&root), ["abc123"]);
        assert!(remove(&root, "abc123") && !kept.exists() && other.exists());
        // The next sign-in starts empty.
        assert!(std::fs::read_dir(folder_in(&root, "abc123").unwrap()).unwrap().next().is_none());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
