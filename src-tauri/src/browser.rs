//! Opens sign-in and portal pages. A lab can use a specific Microsoft Edge
//! profile (for example the one already signed in as the lab tenant's admin),
//! so pages never open in the person's work profile by mistake, or an Edge
//! InPrivate window, which keeps no sign-in from any profile. Both work on
//! Windows and on a Mac with Edge installed. Otherwise, and when no choice
//! applies, the system default browser is used.

use serde::Serialize;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::RwLock;

/// The Edge profile directory (or INPRIVATE) for pages opened from now on;
/// None = default browser.
static CURRENT: RwLock<Option<String>> = RwLock::new(None);

/// Stored choice meaning "always use the system default browser".
pub const DEFAULT_BROWSER: &str = "default";

/// Stored choice meaning "a new Edge InPrivate window": no saved sign-in, no
/// profile's cookies, so each colleague signs in with the lab account.
pub const INPRIVATE: &str = "inprivate";

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EdgeProfile {
    /// Folder name under Edge's User Data, e.g. "Profile 1".
    pub directory: String,
    /// The name shown in Edge, e.g. "Lab".
    pub name: String,
    /// The account signed in to the profile, if any.
    pub user_name: String,
}

/// Edge's Local State file: %LOCALAPPDATA%\Microsoft\Edge\User Data on
/// Windows, ~/Library/Application Support/Microsoft Edge on a Mac.
fn local_state_path() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        dirs::data_dir().map(|d| d.join("Microsoft Edge").join("Local State"))
    } else {
        dirs::data_local_dir().map(|d| d.join("Microsoft").join("Edge").join("User Data").join("Local State"))
    }
}

/// Profiles listed in Edge's Local State file.
pub fn parse_profiles(local_state: &str) -> Vec<EdgeProfile> {
    let Ok(json) = serde_json::from_str::<Value>(local_state) else { return vec![] };
    let mut profiles: Vec<EdgeProfile> = json
        .pointer("/profile/info_cache")
        .and_then(Value::as_object)
        .map(|cache| {
            cache
                .iter()
                .map(|(dir, p)| EdgeProfile {
                    directory: dir.clone(),
                    name: p.get("name").and_then(Value::as_str).unwrap_or_default().to_owned(),
                    user_name: p.get("user_name").and_then(Value::as_str).unwrap_or_default().to_owned(),
                })
                .collect()
        })
        .unwrap_or_default();
    profiles.sort_by(|a, b| a.directory.cmp(&b.directory));
    profiles
}

pub fn edge_profiles() -> Vec<EdgeProfile> {
    if !cfg!(any(windows, target_os = "macos")) {
        return vec![];
    }
    local_state_path().and_then(|p| std::fs::read_to_string(p).ok()).map(|s| parse_profiles(&s)).unwrap_or_default()
}

/// The profile to use for a lab: the stored choice when it still exists,
/// else the profile signed in with an account of the lab tenant's domain.
pub fn choose(profiles: &[EdgeProfile], stored: Option<&str>, tenant_domains: &[&str]) -> Option<String> {
    match stored {
        Some(DEFAULT_BROWSER) => return None,
        Some(INPRIVATE) => return Some(INPRIVATE.to_owned()),
        Some(dir) if profiles.iter().any(|p| p.directory == dir) => return Some(dir.to_owned()),
        _ => {}
    }
    let domains: Vec<String> = tenant_domains.iter().filter(|d| d.contains('.')).map(|d| format!("@{}", d.to_ascii_lowercase())).collect();
    profiles
        .iter()
        .find(|p| {
            let user = p.user_name.to_ascii_lowercase();
            domains.iter().any(|d| user.ends_with(d))
        })
        .map(|p| p.directory.clone())
}

/// Use the right profile for this lab for every page opened from now on.
pub fn use_for_lab(profile: &crate::profiles::LabProfile) {
    let chosen = choose(&edge_profiles(), profile.browser_profile.as_deref(), &[&profile.default_domain, &profile.tenant]);
    *CURRENT.write().unwrap() = chosen;
}

pub fn current() -> Option<String> {
    CURRENT.read().unwrap().clone()
}

/// msedge.exe on Windows; the Microsoft Edge app bundle on a Mac.
fn edge_exe() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        let mut apps = vec![PathBuf::from("/Applications/Microsoft Edge.app")];
        if let Some(home) = dirs::home_dir() {
            apps.push(home.join("Applications").join("Microsoft Edge.app"));
        }
        return apps.into_iter().find(|p| p.exists());
    }
    ["ProgramFiles(x86)", "ProgramFiles"]
        .iter()
        .filter_map(std::env::var_os)
        .map(|base| PathBuf::from(base).join("Microsoft").join("Edge").join("Application").join("msedge.exe"))
        .find(|p| p.exists())
}

/// Whether Edge is installed, so a profile or InPrivate can be offered.
pub fn edge_installed() -> bool {
    edge_exe().is_some()
}

/// Where a page opens: a tab, or a small window of its own (Edge only).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    Tab,
    Popup,
}

/// Edge's arguments for a choice: a profile folder, or an InPrivate window.
pub(crate) fn edge_args(choice: &str, url: &str, place: Place) -> Vec<String> {
    let first = if choice == INPRIVATE { "--inprivate".to_owned() } else { format!("--profile-directory={choice}") };
    vec![first, if place == Place::Popup { format!("--app={url}") } else { url.to_owned() }]
}

/// How the window names where a sign-in opened: the Edge profile's name,
/// "inprivate", or none for the default browser.
pub fn shown_name(choice: Option<&str>) -> Option<String> {
    let choice = choice.filter(|_| edge_installed())?;
    if choice == INPRIVATE {
        return Some(choice.to_owned());
    }
    Some(edge_profiles().into_iter().find(|p| p.directory == choice).map_or(choice.to_owned(), |p| p.name))
}

/// Open a URL in the lab's Edge profile or an InPrivate window, or else the
/// default browser.
pub fn open(url: &str) -> Result<(), String> {
    open_in(url, Place::Tab, current().as_deref())
}

/// Open a Microsoft sign-in: in Edge as a small window of its own, in front,
/// with the profile's saved accounts and passkeys. As a tab it can stay
/// unseen in an Edge window behind the app.
pub fn open_sign_in(url: &str) -> Result<(), String> {
    open_sign_in_with(url, current().as_deref())
}

/// `open_sign_in` in a browser chosen earlier.
pub fn open_sign_in_with(url: &str, choice: Option<&str>) -> Result<(), String> {
    #[cfg(windows)]
    crate::prereqs::allow_next_window_to_front();
    open_in(url, Place::Popup, choice)
}

fn open_in(url: &str, place: Place, choice: Option<&str>) -> Result<(), String> {
    if let (Some(choice), Some(edge)) = (choice, edge_exe()) {
        let args = edge_args(choice, url, place);
        let launched = if cfg!(target_os = "macos") {
            // A new instance hands the window to a running Edge with these arguments.
            std::process::Command::new("open").arg("-na").arg(&edge).arg("--args").args(&args).spawn()
        } else {
            std::process::Command::new(&edge).args(&args).spawn()
        };
        if launched.is_ok() {
            return Ok(());
        }
    }
    webbrowser::open(url).map(|_| ()).map_err(|_| "Could not open your default browser.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATE: &str = r#"{"profile":{"info_cache":{
        "Default":{"name":"Work","user_name":"someone@contoso.com"},
        "Profile 1":{"name":"Lab","user_name":"admin@lab123.onmicrosoft.com"},
        "Profile 3":{"name":"Empty","user_name":""}}}}"#;

    #[test]
    fn reads_edge_profiles() {
        let p = parse_profiles(STATE);
        assert_eq!(p.len(), 3);
        assert_eq!(p[1], EdgeProfile { directory: "Profile 1".into(), name: "Lab".into(), user_name: "admin@lab123.onmicrosoft.com".into() });
        assert!(parse_profiles("not json").is_empty());
    }

    #[test]
    fn picks_the_profile_signed_in_to_the_lab_tenant() {
        let p = parse_profiles(STATE);
        assert_eq!(choose(&p, None, &["lab123.onmicrosoft.com", "guid-without-dot"]), Some("Profile 1".into()));
        assert_eq!(choose(&p, None, &["other.onmicrosoft.com"]), None, "no match: default browser");
        assert_eq!(choose(&p, Some("Profile 3"), &["lab123.onmicrosoft.com"]), Some("Profile 3".into()), "the stored choice wins");
        assert_eq!(choose(&p, Some(DEFAULT_BROWSER), &["lab123.onmicrosoft.com"]), None);
        assert_eq!(choose(&p, Some("Profile 9"), &["lab123.onmicrosoft.com"]), Some("Profile 1".into()), "a removed profile falls back");
        assert_eq!(choose(&p, Some(INPRIVATE), &["lab123.onmicrosoft.com"]), Some(INPRIVATE.into()), "InPrivate wins over a matching profile");
        assert_eq!(choose(&[], Some(INPRIVATE), &[]), Some(INPRIVATE.into()), "InPrivate needs no profile");
    }

    #[test]
    fn inprivate_opens_a_private_window_and_a_profile_its_folder() {
        assert_eq!(edge_args(INPRIVATE, "https://login.microsoftonline.com/x", Place::Tab), vec!["--inprivate".to_owned(), "https://login.microsoftonline.com/x".to_owned()]);
        assert_eq!(edge_args("Profile 1", "https://x", Place::Tab), vec!["--profile-directory=Profile 1".to_owned(), "https://x".to_owned()]);
        assert_eq!(edge_args("Profile 1", "https://x?a=b&c=d", Place::Popup), vec!["--profile-directory=Profile 1".to_owned(), "--app=https://x?a=b&c=d".to_owned()]);
    }
}
