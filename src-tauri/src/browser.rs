//! Opens sign-in and portal pages. On Windows a lab can use a specific Microsoft
//! Edge profile (for example the one already signed in as the lab tenant's
//! admin), so pages never open in the person's work profile by mistake.
//! Elsewhere, and when no profile applies, the system default browser is used.

use serde::Serialize;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::RwLock;

/// The Edge profile directory for pages opened from now on; None = default browser.
static CURRENT: RwLock<Option<String>> = RwLock::new(None);

/// Stored choice meaning "always use the system default browser".
pub const DEFAULT_BROWSER: &str = "default";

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

fn local_state_path() -> Option<PathBuf> {
    dirs::data_local_dir().map(|d| d.join("Microsoft").join("Edge").join("User Data").join("Local State"))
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
    if !cfg!(windows) {
        return vec![];
    }
    local_state_path().and_then(|p| std::fs::read_to_string(p).ok()).map(|s| parse_profiles(&s)).unwrap_or_default()
}

/// The profile to use for a lab: the stored choice when it still exists,
/// else the profile signed in with an account of the lab tenant's domain.
pub fn choose(profiles: &[EdgeProfile], stored: Option<&str>, tenant_domains: &[&str]) -> Option<String> {
    match stored {
        Some(DEFAULT_BROWSER) => return None,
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

fn edge_exe() -> Option<PathBuf> {
    ["ProgramFiles(x86)", "ProgramFiles"]
        .iter()
        .filter_map(std::env::var_os)
        .map(|base| PathBuf::from(base).join("Microsoft").join("Edge").join("Application").join("msedge.exe"))
        .find(|p| p.exists())
}

/// Open a URL in the lab's Edge profile, or the default browser.
pub fn open(url: &str) -> Result<(), String> {
    if let (Some(dir), Some(exe)) = (current(), edge_exe()) {
        let launched = std::process::Command::new(exe).arg(format!("--profile-directory={dir}")).arg(url).spawn();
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
    }
}
