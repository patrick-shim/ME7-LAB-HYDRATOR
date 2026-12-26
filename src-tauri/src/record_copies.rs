//! Copies of the lab journal, kept in `backups` next to it: one when a run
//! starts and one when it ends, the newest five. A journal that is damaged
//! (a full disk, a power cut) can be put back from the newest good one.
//! The question the window asks then is the system's own, outside the
//! window, so its texts are here as in [`crate::closing`].

use crate::closing::Question;
use chrono::NaiveDateTime;
use rusqlite::{Connection, ErrorCode, OpenFlags};
use std::path::{Path, PathBuf};

const FOLDER: &str = "backups";
const KEPT: usize = 5;
/// `journal-20261226-184501-123.db`: sorts by time.
const STAMP: &str = "%Y%m%d-%H%M%S-%3f";

pub(crate) fn journal() -> PathBuf {
    crate::profiles::data_dir().join("journal.db")
}

/// Whether SQLite says that an error means a damaged file, not a busy one or
/// a full disk.
fn says_damaged(e: &rusqlite::Error) -> bool {
    matches!(e.sqlite_error_code(), Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase))
}

/// Whether the file is there and is damaged. One that cannot be read now
/// (locked, no rights) is not called damaged.
pub(crate) fn damaged(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let check = || Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?.query_row("PRAGMA quick_check(1)", [], |row| row.get::<_, String>(0));
    match check() {
        Ok(said) => said != "ok",
        Err(e) => says_damaged(&e),
    }
}

/// The copies, newest first, with when each was made.
fn copies(path: &Path) -> Vec<(PathBuf, NaiveDateTime)> {
    let Some(folder) = path.parent().map(|dir| dir.join(FOLDER)) else { return vec![] };
    let mut found: Vec<_> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|file| {
            let name = file.file_name().into_string().ok()?;
            let at = name.strip_prefix("journal-")?.strip_suffix(".db")?;
            Some((file.path(), stamped(at)?))
        })
        .collect();
    found.sort_by_key(|(_, at)| std::cmp::Reverse(*at));
    found
}

fn stamped(text: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(text, "%Y%m%d-%H%M%S-%3f").ok()
}

/// Keeps a copy of the journal as it is now. Nothing is copied when it says
/// the same as the newest copy, or when it is damaged: a damaged one never
/// takes the place of a good one.
pub(crate) fn keep(path: &Path) -> Result<bool, String> {
    if !path.is_file() || damaged(path) {
        return Ok(false);
    }
    let folder = path.parent().ok_or(r"the journal has no folder")?.join(FOLDER);
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    // Made under another name first, so a cut-off copy is never taken for a whole one.
    let making = folder.join(format!("making-{}.tmp", uuid::Uuid::new_v4().simple()));
    let made = copy_to(path, &making).and_then(|()| {
        let same = copies(path).first().is_some_and(|(newest, _)| matches!((std::fs::read(newest), std::fs::read(&making)), (Ok(a), Ok(b)) if a == b));
        if same {
            return Ok(false);
        }
        let name = format!("journal-{}.db", chrono::Local::now().format(STAMP));
        std::fs::rename(&making, folder.join(name)).map_err(|e| e.to_string())?;
        Ok(true)
    });
    let _ = std::fs::remove_file(&making);
    for (old, _) in copies(path).into_iter().skip(KEPT) {
        let _ = std::fs::remove_file(old);
    }
    made
}

/// A whole copy of the database, also while another process writes to it.
fn copy_to(path: &Path, to: &Path) -> Result<(), String> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE).map_err(|e| e.to_string())?;
    conn.busy_timeout(std::time::Duration::from_secs(5)).map_err(|e| e.to_string())?;
    conn.execute("VACUUM INTO ?1", [to.to_string_lossy()]).map(|_| ()).map_err(|e| e.to_string())
}

/// [`keep`] for a run: a copy that fails is logged and stops nothing.
pub(crate) fn keep_for(lab_id: &str) {
    // Tests leave the data of an installed app alone.
    if cfg!(test) {
        return;
    }
    if let Err(e) = keep(&journal()) {
        crate::activitylog::write(lab_id, "error", "", &format!(r"The lab journal could not be copied to its backups folder: {e}"));
    }
}

/// The newest copy that is whole, and when it was made.
pub(crate) fn newest_good(path: &Path) -> Option<(PathBuf, NaiveDateTime)> {
    copies(path).into_iter().find(|(copy, _)| !damaged(copy))
}

/// Puts `copy` in the journal's place. The damaged one stays in the folder
/// under another name. Returns that name.
pub(crate) fn restore(path: &Path, copy: &Path) -> Result<PathBuf, String> {
    let aside = path.with_file_name(format!("journal-damaged-{}.db", chrono::Local::now().format("%Y%m%d-%H%M%S")));
    // The copy is ready beside the journal before anything moves.
    let ready = path.with_file_name("journal-restoring.tmp");
    std::fs::copy(copy, &ready).map_err(|e| format!(r"The copy could not be read: {e}"))?;
    let beside = |of: &Path, end: &str| PathBuf::from(format!("{}{end}", of.display()));
    if let Err(e) = std::fs::rename(path, &aside) {
        let _ = std::fs::remove_file(&ready);
        return Err(format!(r"The damaged journal could not be moved ({e}). Close every window and command of the app, then try again."));
    }
    // What SQLite kept beside the damaged file must not be read into the copy.
    for end in ["-wal", "-shm"] {
        let side = beside(path, end);
        if side.exists() && std::fs::rename(&side, beside(&aside, end)).is_err() {
            let _ = std::fs::rename(&aside, path);
            let _ = std::fs::remove_file(&ready);
            return Err(format!(r"{} is in use. Close every window and command of the app, then try again.", side.display()));
        }
    }
    if let Err(e) = std::fs::rename(&ready, path) {
        // Without a journal the next start would begin an empty one: the
        // damaged one goes back, so the app asks again.
        let _ = std::fs::rename(&aside, path);
        let _ = std::fs::remove_file(&ready);
        return Err(format!(r"The copy could not be put in place ({e}). It is still in {}.", copy.display()));
    }
    Ok(aside)
}

/// Asked before the window opens, when the journal is damaged and a good
/// copy is there.
pub(crate) fn question(lang: Option<&str>, made: NaiveDateTime, system_buttons: bool) -> Question {
    let at = made.format("%Y-%m-%d %H:%M");
    let (broken, yes, no, does, keeps, after) = match lang {
        Some("ko") => (
            format!("이 컴퓨터에 있는 랩 기록이 손상되었습니다. {at}에 저장한 복사본이 있습니다."),
            if system_buttons { "예" } else { "복원" },
            if system_buttons { "아니요" } else { "닫기" },
            "그 복사본으로 복원하고 앱을 엽니다. 손상된 파일은 같은 폴더에 남겨 둡니다.",
            "아무것도 바꾸지 않고 앱을 닫습니다.",
            "그 뒤에 바뀐 내용은 복사본에 없습니다. 복원한 다음 [구축 계속]을 선택하면 앱이 이미 있는 것을 확인하고 이어서 합니다.",
        ),
        Some("ja") => (
            format!("このコンピューターにあるラボの記録が壊れています。{at} に保存したコピーがあります。"),
            if system_buttons { "はい" } else { "復元" },
            if system_buttons { "いいえ" } else { "閉じる" },
            "そのコピーから復元して、アプリを開きます。壊れたファイルは同じフォルダーに残します。",
            "何も変更せずに、アプリを閉じます。",
            "その後の変更はコピーに含まれません。復元後に [構築を続ける] を選ぶと、アプリが既にあるものを確認して続けます。",
        ),
        _ => (
            format!(r"The lab record on this computer is damaged. A copy from {at} is there."),
            if system_buttons { "Yes" } else { "Restore" },
            if system_buttons { "No" } else { "Close" },
            r"restore that copy and open the app. The damaged file stays in the same folder.",
            r"close the app and change nothing.",
            r"Changes made after that are not in the copy. Once it is restored, choose Continue hydrating: the app checks what exists and goes on.",
        ),
    };
    Question { text: format!("{broken}\n\n{yes}: {does}\n{no}: {keeps}\n\n{after}"), yes, no }
}

/// Why the journal cannot be opened, and the way on, for the command line
/// and for a window with no copy to offer.
pub(crate) fn advice(path: &Path) -> String {
    let folder = path.parent().unwrap_or(path).display();
    match newest_good(path) {
        Some((_, made)) => format!(
            r"The lab journal {} is damaged. A copy from {} is there: open the app window and choose to restore it, or run restore-record --yes. The damaged file is kept.",
            path.display(),
            made.format("%Y-%m-%d %H:%M")
        ),
        None => format!(
            r"The lab journal {} is damaged and no copy of it is there. Move journal.db, and journal.db-wal and journal.db-shm if they are there, out of {folder}, then start the app again: it starts a new journal. Sign in, and the app offers the lab it finds in the tenant.",
            path.display()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::journal::{Change, Journal};

    struct Folder(PathBuf);
    impl Folder {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("me7lab-copies-{}", uuid::Uuid::new_v4().simple()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn journal(&self) -> PathBuf {
            self.0.join("journal.db")
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn made(label: &str) -> Change {
        Change::Created { label: label.into(), delete_url: format!("https://graph.microsoft.com/v1.0/groups/{label}"), purge_url: None }
    }

    fn spoil(path: &Path) {
        let _ = std::fs::remove_file(PathBuf::from(format!("{}-wal", path.display())));
        std::fs::write(path, vec![b'x'; 9000]).unwrap();
    }

    #[test]
    fn a_copy_is_kept_when_something_changed_and_only_the_newest_five_stay() {
        let folder = Folder::new();
        let path = folder.journal();
        assert!(!keep(&path).unwrap(), "no journal yet");
        let journal = Journal::open(&path).unwrap();
        for n in 0..7 {
            journal.record("lab", "lab-group", &made(&format!("g{n}"))).unwrap();
            assert!(keep(&path).unwrap());
            assert!(!keep(&path).unwrap(), "the same journal is not copied twice");
        }
        let all = copies(&path);
        assert_eq!(all.len(), KEPT);
        let newest = Journal::open(&all[0].0).unwrap();
        assert_eq!(newest.open_entries("lab").unwrap().len(), 7, "what is still in the write-ahead log is in the copy");
    }

    #[test]
    fn a_damaged_journal_is_put_back_from_the_newest_good_copy() {
        let folder = Folder::new();
        let path = folder.journal();
        {
            let journal = Journal::open(&path).unwrap();
            journal.record("lab", "lab-group", &made("first")).unwrap();
            keep(&path).unwrap();
            journal.record("lab", "lab-group", &made("second")).unwrap();
            keep(&path).unwrap();
        }
        assert!(!damaged(&path));
        spoil(&path);
        assert!(damaged(&path));
        assert!(Journal::open(&path).err().unwrap().contains("restore-record --yes"));
        assert!(!keep(&path).unwrap(), "a damaged journal is not copied over a good copy");
        spoil(&copies(&path)[0].0);
        let (copy, _) = newest_good(&path).unwrap();
        let aside = restore(&path, &copy).unwrap();
        assert!(aside.is_file(), "the damaged file is kept");
        let entries = Journal::open(&path).unwrap().open_entries("lab").unwrap();
        assert_eq!(entries.iter().map(|e| e.change.label().to_owned()).collect::<Vec<_>>(), ["first"]);
    }

    #[test]
    fn without_a_copy_the_way_on_is_a_new_journal() {
        let folder = Folder::new();
        spoil(&folder.journal());
        assert!(newest_good(&folder.journal()).is_none());
        assert!(advice(&folder.journal()).contains("no copy of it is there"));
    }

    #[test]
    fn the_question_says_when_the_copy_was_made_in_each_language() {
        let at = stamped("20261226-184501-123").unwrap();
        for (lang, button) in [(None, "Restore"), (Some("ko"), "복원"), (Some("ja"), "復元")] {
            let asked = question(lang, at, false);
            assert!(asked.text.contains("2026-12-26 18:45"), "{}", asked.text);
            assert_eq!(asked.yes, button);
            assert!(asked.text.contains(&format!("{button}: ")));
        }
        assert_eq!(question(Some("ko"), at, true).yes, "예");
    }
}
