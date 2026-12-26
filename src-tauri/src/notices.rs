//! Notices from the app's maintainer: what to know when Microsoft changes
//! something before a fixed version is out. A notice only tells; at most it
//! has named steps wait, and it always ends by its own date. It cannot
//! change a tenant, start anything or stop a removal.
//!
//! The file is an asset of this repository's release `notices`, signed with
//! the update key like every update. The last one read is kept, so a
//! computer that is offline still knows it.

use crate::engine::Inspection;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::RwLock;

const FILE_URL: &str = "https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/download/notices/notices.json";
/// What the signed file says it is: no other signed file passes for one.
const KIND: &str = "me7-lab-hydrator-notices";
/// A notice never lasts longer than this, whatever date it carries.
const LONGEST_DAYS: i64 = 90;
const READ_LIMIT: usize = 64 * 1024;
const START_DELAY_SECS: u64 = 8;
const EVERY_SECS: u64 = 6 * 60 * 60;

/// Why a step waits, for the plan and the run. The notice says the rest.
pub const PAUSED: &str = "This step waits because Microsoft changed something it uses. The notice from the app's maintainer says what changed. What is already built stays as it is, and the other steps go on. On App settings, choose Check for updates: a version that fixes it ends the wait.";

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct Text {
    pub en: String,
    pub ko: String,
    pub ja: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    pub id: String,
    /// The versions it is for, such as `<1.0.72`; empty for every version.
    #[serde(default)]
    pub versions: String,
    /// The day it ends (UTC).
    pub until: chrono::NaiveDate,
    /// The steps it is about.
    #[serde(default)]
    pub steps: Vec<String>,
    /// Those steps wait instead of running.
    #[serde(default)]
    pub pause: bool,
    pub text: Text,
}

#[derive(Debug, Deserialize)]
struct File {
    kind: String,
    /// Grows with every notice file: an older one is never taken again.
    serial: u64,
    notices: Vec<Notice>,
}

/// The last file read, with its signature: checked again at every start.
#[derive(Debug, Default, Deserialize, Serialize)]
struct Kept {
    content: String,
    signature: String,
}

static CURRENT: RwLock<Vec<Notice>> = RwLock::new(Vec::new());

fn kept_path() -> PathBuf {
    crate::profiles::data_dir().join("notices.json")
}

/// A file whose signature holds, read.
fn opened(content: &str, signature: &str) -> Result<File, String> {
    let (_, key) = crate::updater::config();
    crate::updater::verify(content.as_bytes(), signature, &key).map_err(|_| r"The notices are not signed with the project's key.".to_owned())?;
    read(content)
}

fn read(content: &str) -> Result<File, String> {
    let file: File = serde_json::from_str(content).map_err(|e| format!(r"The notices cannot be read: {e}"))?;
    if file.kind != KIND {
        return Err(r"The signed file is not a notice file.".into());
    }
    Ok(file)
}

/// The notices that hold for this version today.
fn that_hold(notices: Vec<Notice>, version: &str, today: chrono::NaiveDate) -> Vec<Notice> {
    let version = semver::Version::parse(version).ok();
    let meant = |notice: &Notice| {
        notice.versions.is_empty()
            || matches!((&version, semver::VersionReq::parse(&notice.versions)), (Some(version), Ok(range)) if range.matches(version))
    };
    notices.into_iter().filter(|n| n.until >= today && n.until <= today + chrono::Duration::days(LONGEST_DAYS) && meant(n)).collect()
}

fn set(notices: Vec<Notice>) {
    if let Ok(mut current) = CURRENT.write() {
        *current = that_hold(notices, env!("CARGO_PKG_VERSION"), chrono::Utc::now().date_naive());
    }
}

/// The notices that hold now, for the window and the command line.
pub fn current() -> Vec<Notice> {
    CURRENT.read().map(|c| c.clone()).unwrap_or_default()
}

fn kept_from(path: &Path) -> Option<(Kept, File)> {
    let kept: Kept = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    let file = opened(&kept.content, &kept.signature).ok()?;
    Some((kept, file))
}

/// Takes up the file the last look kept.
pub fn load_kept() {
    if let Some((_, file)) = kept_from(&kept_path()) {
        set(file.notices);
    }
}

/// Looks for a newer notice file. None published, no network or a file that
/// is not signed: what is known stays.
pub async fn look() {
    match fetched().await {
        Ok(Some((kept, file))) => {
            let path = kept_path();
            if kept_from(&path).is_some_and(|(_, known)| known.serial > file.serial) {
                crate::updater::log("notices", r"An older notice file was offered; keeping the newer one.");
                return;
            }
            if let Ok(text) = serde_json::to_string(&kept) {
                let _ = crate::profiles::replace(&path, &text);
            }
            set(file.notices);
        }
        Ok(None) => {}
        Err(e) => crate::updater::log("notices", &format!(r"Could not look for notices: {e}")),
    }
}

async fn fetched() -> Result<Option<(Kept, File)>, String> {
    let client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(10)).build().map_err(|e| e.to_string())?;
    let Some(content) = text_at(&client, FILE_URL).await? else { return Ok(None) };
    let Some(signature) = text_at(&client, &format!("{FILE_URL}.sig")).await? else { return Ok(None) };
    let file = opened(&content, &signature)?;
    Ok(Some((Kept { content, signature }, file)))
}

async fn text_at(client: &reqwest::Client, url: &str) -> Result<Option<String>, String> {
    let response = client.get(url).send().await.map_err(|_| r"no answer from GitHub".to_owned())?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !response.status().is_success() {
        return Err(format!(r"GitHub answered {}", response.status()));
    }
    if response.content_length().is_some_and(|n| n > READ_LIMIT as u64) {
        return Err(r"the file is too large".into());
    }
    let bytes = response.bytes().await.map_err(|_| r"the answer was cut off".to_owned())?;
    if bytes.len() > READ_LIMIT {
        return Err(r"the file is too large".into());
    }
    String::from_utf8(bytes.to_vec()).map(Some).map_err(|_| r"the file is not text".into())
}

/// While the app is open: what was kept at once, then a look now and every
/// few hours. With automatic updates off, the app looks only when Check for
/// updates is chosen.
pub fn on_start(app: tauri::AppHandle) {
    load_kept();
    tauri::async_runtime::spawn(async move {
        use tauri::Emitter;
        if cfg!(debug_assertions) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_secs(START_DELAY_SECS)).await;
        loop {
            if crate::updater::auto_enabled() {
                look().await;
                let _ = app.emit("notices", current());
            }
            tokio::time::sleep(std::time::Duration::from_secs(EVERY_SECS)).await;
        }
    });
}

/// What reading a step found, unless a notice has the step wait. A step that
/// is in place stays done.
pub fn hold(step_id: &str, read: Result<Inspection, String>) -> Result<Inspection, String> {
    hold_by(&current(), step_id, read)
}

fn hold_by(notices: &[Notice], step_id: &str, read: Result<Inspection, String>) -> Result<Inspection, String> {
    let waits = notices.iter().any(|n| n.pause && n.steps.iter().any(|s| s == step_id));
    if waits && !matches!(read, Ok(Inspection::Done { .. })) {
        return Ok(Inspection::Blocked { reason: PAUSED.into() });
    }
    read
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(until: &str, versions: &str) -> Notice {
        serde_json::from_value(serde_json::json!({
            "id": "n1", "until": until, "versions": versions, "steps": ["gsa-tenant"], "pause": true,
            "text": {"en": "e", "ko": "k", "ja": "j"}
        }))
        .unwrap()
    }

    #[test]
    fn a_notice_holds_for_its_versions_until_its_day_and_never_for_long() {
        let day = |text: &str| text.parse::<chrono::NaiveDate>().unwrap();
        let held = |n: Notice| that_hold(vec![n], "1.0.70", day("2027-01-10")).len();
        assert_eq!(held(notice("2027-01-10", "")), 1);
        assert_eq!(held(notice("2027-01-09", "")), 0);
        assert_eq!(held(notice("2027-06-01", "")), 0, "longer than a notice may last");
        assert_eq!(held(notice("2027-02-01", "<1.0.71")), 1);
        assert_eq!(held(notice("2027-02-01", "<1.0.70")), 0);
        assert_eq!(held(notice("2027-02-01", "not a range")), 0);
    }

    #[test]
    fn a_paused_step_waits_unless_it_is_in_place() {
        let notices = [notice("2027-02-01", "")];
        let done = Ok(Inspection::Done { evidence: "On.".into() });
        assert!(matches!(hold_by(&notices, "gsa-tenant", done), Ok(Inspection::Done { .. })));
        for read in [Ok(Inspection::Needed { changes: vec![] }), Err("404".to_owned())] {
            assert!(matches!(hold_by(&notices, "gsa-tenant", read), Ok(Inspection::Blocked { reason }) if reason == PAUSED));
        }
        assert!(matches!(hold_by(&notices, "personas", Ok(Inspection::Needed { changes: vec![] })), Ok(Inspection::Needed { .. })));
        let told = [Notice { pause: false, ..notices[0].clone() }];
        assert!(hold_by(&told, "gsa-tenant", Err("404".into())).is_err(), "a notice that only tells holds nothing");
    }

    #[test]
    fn only_a_file_signed_with_the_projects_key_is_taken() {
        assert!(opened("{}", "bm90IGEgc2lnbmF0dXJl").unwrap_err().contains("not signed"));
        assert!(read(r#"{"kind":"something else","serial":1,"notices":[]}"#).is_err());
    }

    /// The file in the repository is what the workflow signs: it must be one
    /// the app reads, and its steps must exist.
    #[test]
    fn the_file_in_the_repository_is_one_the_app_reads() {
        let file = read(include_str!("../../notices/notices.json")).unwrap();
        let ids: Vec<&str> = crate::engine::steps::catalog().iter().map(|s| s.info().id).collect();
        for notice in &file.notices {
            assert!(notice.steps.iter().all(|s| ids.contains(&s.as_str())), "{}: {:?}", notice.id, notice.steps);
            assert!(!notice.steps.iter().any(|s| s == crate::engine::preflight::STEP_ID), "the first check never waits");
            assert!(notice.versions.is_empty() || semver::VersionReq::parse(&notice.versions).is_ok(), "{}: {}", notice.id, notice.versions);
            assert!([&notice.text.en, &notice.text.ko, &notice.text.ja].iter().all(|t| !t.trim().is_empty()), "{}: its text in three languages", notice.id);
        }
        let workflow = include_str!("../../.github/workflows/notices.yml");
        assert!(workflow.contains("npm ci --ignore-scripts") && workflow.contains("workflow_dispatch") && !workflow.contains("schedule:") && !workflow.contains("push:"), "a notice goes out only by hand");
    }
}
