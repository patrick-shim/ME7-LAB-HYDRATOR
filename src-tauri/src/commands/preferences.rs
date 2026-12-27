//! Help links, the Edge profile a lab signs in with, and the window's
//! language.

use crate::{browser, profiles};
use crate::profiles::LabProfile;
use crate::state::AppState;
use tauri::State;
use url::Url;

/// Cloudflare's own link to the DNS records of a domain: it asks which one.
/// The same address as in src/components/WebAddresses.tsx.
const CLOUDFLARE_DNS: &str = "https://dash.cloudflare.com/?to=/:account/:zone/dns/records";

pub(super) fn validate_external_url(value: &str) -> Result<Url, String> {
    const HOSTS: &[&str] = &[
        "learn.microsoft.com", "portal.azure.com", "entra.microsoft.com",
        "intune.microsoft.com", "admin.microsoft.com", "security.microsoft.com",
        "purview.microsoft.com", "ai.azure.com", "aifoundry.microsoft.com",
        "myaccount.microsoft.com", "windows.cloud.microsoft", "admin.cloud.microsoft", "aka.ms", "ai.gateway.azure.com",
        "m365.cloud.microsoft", "teams.microsoft.com",
    ];
    let url = Url::parse(value).map_err(|_| "Invalid help URL.")?;
    // The app's own release page, for downloading the newest version by hand,
    // and its documents, which the release notes link to.
    let own_pages = url.host_str() == Some("github.com")
        && ["/patrick-shim/ME7-LAB-HYDRATOR/releases", "/patrick-shim/ME7-LAB-HYDRATOR/blob/main/docs/"].iter().any(|p| url.path().starts_with(p));
    // Where the DNS card sends you when your domain is at Cloudflare.
    let cloudflare_dns = url.as_str() == CLOUDFLARE_DNS;
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some()
        || url.port_or_known_default() != Some(443)
        || !(own_pages || cloudflare_dns || url.host_str().is_some_and(|host| HOSTS.contains(&host))) {
        return Err("Only approved Microsoft HTTPS help and admin portals can be opened.".into());
    }
    Ok(url)
}

/// Whether `value` is the front page of a vulnerable web app of a lab saved
/// on this computer.
pub(super) fn is_a_labs_site(value: &str, labs: &[LabProfile]) -> bool {
    let sites = labs.iter().filter_map(|lab| lab.options.as_ref()).flat_map(|o| {
        let juice_shops = [crate::engine::juice::host_name(o), crate::engine::juice_waf::host_name(o)];
        juice_shops.into_iter().flatten().chain(crate::engine::targets::hosts(o).into_iter().map(|(_, host)| host))
    });
    let value = value.trim_end_matches('/').to_ascii_lowercase();
    sites.into_iter().any(|host| value == format!("https://{host}"))
}

/// Edge profiles on this computer, the choice this lab uses (None = default
/// browser, "inprivate" = an Edge InPrivate window) and whether Edge is installed.
#[tauri::command]
pub(crate) fn browser_profiles(lab_id: String, state: State<'_, AppState>) -> Result<(Vec<browser::EdgeProfile>, Option<String>, bool), String> {
    state.profiles.get(&lab_id)?;
    Ok((browser::edge_profiles(), browser::current(), browser::edge_installed()))
}

/// Pick the Edge profile for a lab's sign-ins and portal pages ("default" =
/// system browser, "inprivate" = an Edge InPrivate window).
#[tauri::command]
pub(crate) fn set_browser_profile(lab_id: String, directory: String, state: State<'_, AppState>) -> Result<LabProfile, String> {
    let mut profile = state.profiles.get(&lab_id)?;
    profile.browser_profile = Some(directory);
    state.profiles.upsert(profile)
}

/// The languages of the window (the command line stays in English).
pub(crate) const UI_LANGUAGES: [&str; 3] = ["en", "ko", "ja"];

fn ui_language_file() -> std::path::PathBuf {
    profiles::data_dir().join("ui-language")
}

/// The window's language as last chosen in the window, on the command line or
/// in the Windows installer; None until one of them chose (the window then
/// follows the computer's language).
pub(crate) fn saved_ui_language() -> Option<String> {
    let text = std::fs::read_to_string(ui_language_file()).ok()?;
    let lang = text.trim().trim_start_matches('\u{feff}').to_ascii_lowercase();
    UI_LANGUAGES.contains(&lang.as_str()).then_some(lang)
}

pub(crate) fn save_ui_language(lang: &str) -> Result<(), String> {
    let lang = lang.trim().to_ascii_lowercase();
    if !UI_LANGUAGES.contains(&lang.as_str()) {
        return Err(format!("Unknown language '{lang}': choose en, ko or ja."));
    }
    let file = ui_language_file();
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Could not save the language in {}: {e}", dir.display()))?;
    }
    std::fs::write(&file, &lang).map_err(|e| format!("Could not save the language in {}: {e}", file.display()))
}

/// The language the window shows when none was chosen, as it says when it opens.
static COMPUTER_LANGUAGE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// The language the window shows.
pub(crate) fn window_language() -> Option<String> {
    saved_ui_language().or_else(|| COMPUTER_LANGUAGE.lock().ok()?.clone())
}

#[tauri::command]
pub(crate) fn ui_language(system: Option<String>) -> Option<String> {
    if let Ok(mut language) = COMPUTER_LANGUAGE.lock() {
        *language = system;
    }
    saved_ui_language()
}

#[tauri::command]
pub(crate) fn set_ui_language(lang: String) -> Result<(), String> {
    save_ui_language(&lang)
}

#[tauri::command]
pub(crate) fn open_external(url: String, state: State<'_, AppState>) -> Result<(), String> {
    open_page(&url, &state.profiles)
}

pub(crate) fn open_page(url: &str, profiles: &profiles::ProfileStore) -> Result<(), String> {
    // Microsoft's pages open even when the saved labs cannot be read.
    match validate_external_url(url) {
        Ok(page) => browser::open(page.as_str()),
        Err(_) if is_a_labs_site(url, &profiles.load()?) => browser::open(url),
        Err(why) => Err(why),
    }
}
