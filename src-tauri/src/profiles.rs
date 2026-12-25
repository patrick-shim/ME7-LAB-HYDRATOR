//! Saved labs on this machine: one per tenant. Only identifiers
//! and choices are stored, never tokens or passwords.

use crate::engine::LabOptions;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LabProfile {
    pub lab_id: String,
    /// What the user typed: tenant GUID or verified domain.
    pub tenant: String,
    #[serde(default)]
    pub tenant_id: String,
    #[serde(default)]
    pub tenant_name: String,
    #[serde(default)]
    pub default_domain: String,
    /// The tenant's own app registration, created by tenant setup.
    #[serde(default)]
    pub client_id: String,
    #[serde(default)]
    pub subscription_id: String,
    #[serde(default)]
    pub subscription_name: String,
    #[serde(default)]
    pub options: Option<LabOptions>,
    /// Edge profile folder for this lab's sign-ins and portal pages
    /// ("default" = system browser; unset = the profile signed in to the tenant).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser_profile: Option<String>,
    pub created_at: String,
    /// Set when this computer took the lab over from another one: that
    /// computer's name, as the tenant recorded it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continued_from: Option<String>,
}

/// The folder of the app's data: `%LOCALAPPDATA%\ME7LabHydrator`, or
/// `~/Library/Application Support/ME7LabHydrator` on a Mac.
pub fn data_dir() -> PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let base = dirs::data_local_dir().unwrap_or_else(std::env::temp_dir);
        // Tests leave the data of an installed app alone.
        if cfg!(test) { base.join(DATA_FOLDER) } else { settled(&base, earlier_version_runs) }
    })
    .clone()
}

const DATA_FOLDER: &str = "ME7LabHydrator";
/// The folder's name up to 1.0.61.
const EARLIER_DATA_FOLDER: &str = "E7LabHydrator";
/// What Setup may have written before the app's first start.
const FROM_SETUP: [&str; 5] = ["ui-language", "logs/install.log", "logs/install.1.log", "logs/prerequisites.log", "logs/powershell7-msi.log"];

/// The data folder under `base`, after moving one that still has its earlier
/// name. The move is one rename, so the data is whole in one place at any
/// time. While an earlier version still runs it works in there: Windows
/// refuses the rename then, and a Mac is asked first (`in_use`). The app then
/// works in the earlier folder, and the next start tries again.
fn settled(base: &Path, in_use: impl FnOnce() -> bool) -> PathBuf {
    let (today, earlier) = (base.join(DATA_FOLDER), base.join(EARLIER_DATA_FOLDER));
    let has_labs = |dir: &Path| dir.join("labs.json").exists();
    // A journal without labs: the app worked in there, and the earlier
    // folder has no lab to bring over.
    let worked_in = |dir: &Path| dir.join("journal.db").exists();
    if !earlier.is_dir() || has_labs(&today) || (worked_in(&today) && !has_labs(&earlier)) {
        return today;
    }
    if !in_use() {
        if today.is_dir() {
            move_setup_files(&today, &earlier);
            // Only when empty: a folder that holds more is one the app worked in.
            let _ = std::fs::remove_dir(today.join("logs"));
            let _ = std::fs::remove_dir(&today);
        }
        if std::fs::rename(&earlier, &today).is_ok() {
            return today;
        }
    }
    if has_labs(&earlier) {
        return earlier;
    }
    move_setup_files(&earlier, &today);
    today
}

fn move_setup_files(from: &Path, to: &Path) {
    let _ = std::fs::create_dir_all(to.join("logs"));
    for file in FROM_SETUP {
        let _ = std::fs::rename(from.join(file), to.join(file));
    }
}

/// Whether a version up to 1.0.61 is open. Windows needs no answer: it does
/// not rename a folder with an open file in it.
fn earlier_version_runs() -> bool {
    cfg!(unix) && std::process::Command::new("/usr/bin/pgrep").args(["-x", "e7-lab-hydrator"]).output().is_ok_and(|found| found.status.success())
}

/// Replaces a file as a whole: after a crash, a full disk or a power loss it
/// holds the old text or the new one, never a part of either.
pub(crate) fn replace(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // A name of its own: the window and the command line may both save now.
    let tmp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let written = std::fs::File::create(&tmp).and_then(|mut file| {
        file.write_all(text.as_bytes())?;
        file.sync_all()
    });
    let replaced = written.and_then(|()| std::fs::rename(&tmp, path));
    if replaced.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    replaced
}

/// The labs in a file; none when there is no file yet.
fn labs_in(path: &Path) -> Result<Vec<LabProfile>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text).map_err(|_| {
            format!("The file {} on this computer is damaged. Rename it, then add your tenant again and sign in: the app then continues the lab the tenant holds.", path.display())
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(format!("Could not read the file {}: {e}", path.display())),
    }
}

pub struct ProfileStore {
    path: PathBuf,
}

impl ProfileStore {
    pub fn new(dir: &Path) -> Self {
        Self { path: dir.join("labs.json") }
    }

    pub fn load(&self) -> Result<Vec<LabProfile>, String> {
        labs_in(&self.path)
    }

    /// Held from reading the lists to saving them, so a change the window and
    /// the command line make at the same moment is not lost. The system frees
    /// it when the process ends.
    fn changing(&self) -> Result<std::fs::File, String> {
        let failed = |e: std::io::Error| format!("Could not save labs: {e}");
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir).map_err(failed)?;
        }
        let lock = std::fs::File::create(self.path.with_file_name("labs.lock")).map_err(failed)?;
        lock.lock().map_err(failed)?;
        Ok(lock)
    }

    fn save(&self, labs: &[LabProfile]) -> Result<(), String> {
        replace(&self.path, &serde_json::to_string_pretty(labs).unwrap()).map_err(|e| format!("Could not save labs: {e}"))
    }

    pub fn get(&self, lab_id: &str) -> Result<LabProfile, String> {
        self.load()?
            .into_iter()
            .find(|l| l.lab_id == lab_id)
            .inspect(crate::browser::use_for_lab)
            .ok_or_else(|| "That lab is not saved on this computer. Add its tenant on Labs to continue it.".into())
    }

    pub fn upsert(&self, profile: LabProfile) -> Result<LabProfile, String> {
        let _changing = self.changing()?;
        self.put(profile)
    }

    /// [`Self::upsert`], under the lock of the caller.
    fn put(&self, profile: LabProfile) -> Result<LabProfile, String> {
        let mut labs = self.load()?;
        let known = labs.iter().position(|l| l.lab_id == profile.lab_id);
        match known {
            Some(at) => labs[at] = profile.clone(),
            None => labs.push(profile.clone()),
        }
        self.save(&labs)?;
        // Forgotten no more, and only now that it is saved again.
        if known.is_none() {
            // The lab is saved by now, so a list that cannot be read or
            // written does not make this fail: it only names a lab too many.
            if let Err(error) = self.forget_forgotten(&profile.lab_id) {
                crate::activitylog::note(&profile.lab_id, "", &error);
            }
        }
        crate::browser::use_for_lab(&profile);
        Ok(profile)
    }

    /// Changes the saved lab as it is now: for a write after a long wait (a
    /// browser sign-in), so a change made meanwhile, such as a Lab options
    /// change from the command line, is kept.
    pub fn update(&self, lab_id: &str, change: impl FnOnce(&mut LabProfile)) -> Result<LabProfile, String> {
        let _changing = self.changing()?;
        let mut profile = self.get(lab_id)?;
        change(&mut profile);
        self.put(profile)
    }

    pub fn remove(&self, lab_id: &str) -> Result<(), String> {
        let _changing = self.changing()?;
        let mut labs = self.load()?;
        labs.retain(|l| l.lab_id != lab_id);
        self.save(&labs)
    }

    /// The app registrations the other labs saved on this computer sign in
    /// with: removing one lab's tenant setup leaves them in place.
    pub fn client_ids_of_other_labs(&self, lab_id: &str) -> Result<Vec<String>, String> {
        Ok(self.load()?.into_iter().filter(|l| !l.lab_id.eq_ignore_ascii_case(lab_id) && !l.client_id.is_empty()).map(|l| l.client_id).collect())
    }

    /// A new lab for a tenant, or the existing one if this tenant is already
    /// saved, or the lab forgotten for it whose changes are still in the tenant.
    pub fn for_tenant(&self, tenant: &str) -> Result<LabProfile, String> {
        let tenant = tenant.trim().to_ascii_lowercase();
        // Typed as its domain or its id, it is the same tenant.
        let same = |l: &LabProfile| l.tenant == tenant || l.tenant_id == tenant || l.default_domain.eq_ignore_ascii_case(&tenant);
        if let Some(existing) = self.load()?.into_iter().find(same) {
            return Ok(existing);
        }
        let forgotten = self.forgotten()?.into_iter().find(same);
        if let Some(lab) = forgotten {
            return Ok(lab);
        }
        Ok(LabProfile {
            lab_id: self.fresh_id()?,
            tenant,
            tenant_id: String::new(),
            tenant_name: String::new(),
            default_domain: String::new(),
            client_id: String::new(),
            subscription_id: String::new(),
            subscription_name: String::new(),
            options: None,
            browser_profile: None,
            created_at: chrono::Utc::now().to_rfc3339(),
            continued_from: None,
        })
    }

    fn forgotten_path(&self) -> PathBuf {
        self.path.with_file_name("forgotten-labs.json")
    }

    fn forgotten(&self) -> Result<Vec<LabProfile>, String> {
        labs_in(&self.forgotten_path())
    }

    fn save_forgotten(&self, labs: &[LabProfile]) -> Result<(), String> {
        replace(&self.forgotten_path(), &serde_json::to_string_pretty(labs).unwrap()).map_err(|e| format!("Could not save the forgotten labs: {e}"))
    }

    /// A lab forgotten while the record of what it made in the tenant stays:
    /// adding its tenant again brings the same lab back, so its Dehydrate
    /// still removes everything (`for_tenant`).
    pub fn keep_forgotten(&self, profile: &LabProfile) -> Result<(), String> {
        let _changing = self.changing()?;
        let mut labs = self.forgotten()?;
        labs.retain(|l| l.lab_id != profile.lab_id);
        labs.push(profile.clone());
        self.save_forgotten(&labs)
    }

    /// A lab forgotten here whose record this computer kept, by its id.
    pub fn forgotten_lab(&self, lab_id: &str) -> Result<Option<LabProfile>, String> {
        Ok(self.forgotten()?.into_iter().find(|l| l.lab_id.eq_ignore_ascii_case(lab_id)))
    }

    /// Once nothing of a forgotten lab is left, adding its tenant again
    /// starts a new lab.
    pub fn drop_forgotten(&self, lab_id: &str) -> Result<(), String> {
        let _changing = self.changing()?;
        self.forget_forgotten(lab_id)
    }

    fn forget_forgotten(&self, lab_id: &str) -> Result<(), String> {
        let mut labs = self.forgotten()?;
        let before = labs.len();
        labs.retain(|l| !l.lab_id.eq_ignore_ascii_case(lab_id));
        if labs.len() == before {
            return Ok(());
        }
        self.save_forgotten(&labs)
    }

    fn used_path(&self) -> PathBuf {
        self.path.with_file_name("lab-ids.json")
    }

    fn renamed_path(&self) -> PathBuf {
        self.path.with_file_name("renamed-labs.json")
    }

    /// An id for a new lab: the date and local time now (`new_lab_id_at`),
    /// never one this computer handed out before, so a new lab never meets
    /// the record of an earlier one.
    pub fn fresh_id(&self) -> Result<String, String> {
        let _changing = self.changing()?;
        let id = self.id_now()?;
        let mut used = self.used();
        used.push(id.clone());
        replace(&self.used_path(), &serde_json::to_string(&used).unwrap()).map_err(|e| format!("Could not save the new lab's id: {e}"))?;
        Ok(id)
    }

    /// The id [`Self::fresh_id`] would hand out now, without handing it out.
    pub fn id_now(&self) -> Result<String, String> {
        let mut taken = self.used();
        taken.extend(self.load()?.into_iter().map(|l| l.lab_id));
        taken.extend(self.forgotten()?.into_iter().map(|l| l.lab_id));
        Ok(new_lab_id_at(chrono::Local::now(), &taken))
    }

    fn used(&self) -> Vec<String> {
        std::fs::read_to_string(self.used_path()).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
    }

    /// The saved lab gets a new id (a Hydrate that starts a new lab after a
    /// Dehydrate removed the last one: `nextlab`). Tenant, app registration,
    /// subscription, options and browser stay. The old id is remembered, so
    /// a command naming it reaches the lab under its new id (`resolve`).
    pub fn rename(&self, old: &str, new_id: &str) -> Result<LabProfile, String> {
        let _changing = self.changing()?;
        let mut labs = self.load()?;
        let lab = labs.iter_mut().find(|l| l.lab_id == old).ok_or("That lab is not saved on this computer. Add its tenant on Labs to continue it.")?;
        lab.lab_id = new_id.to_owned();
        lab.created_at = chrono::Utc::now().to_rfc3339();
        let lab = lab.clone();
        self.save(&labs)?;
        let mut renamed: std::collections::BTreeMap<String, String> =
            std::fs::read_to_string(self.renamed_path()).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        renamed.insert(old.to_owned(), new_id.to_owned());
        // The lab has its new id by now: without this list only a command that
        // still names the old one misses it.
        if let Err(e) = replace(&self.renamed_path(), &serde_json::to_string_pretty(&renamed).unwrap()) {
            crate::activitylog::note(new_id, "", &format!("Could not save that lab {old} is now lab {new_id}: {e}"));
        }
        crate::browser::use_for_lab(&lab);
        Ok(lab)
    }

    /// The id a lab has now: `lab_id` itself while a lab of that id is
    /// saved, else the id it was renamed to, if any.
    pub fn resolve(&self, lab_id: &str) -> String {
        if self.load().is_ok_and(|labs| labs.iter().any(|l| l.lab_id == lab_id)) {
            return lab_id.to_owned();
        }
        let renamed: std::collections::BTreeMap<String, String> =
            std::fs::read_to_string(self.renamed_path()).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        let mut id = lab_id.to_owned();
        // A lab renamed more than once: follow each step, at most a few.
        for _ in 0..8 {
            match renamed.get(&id) {
                Some(next) if next != &id => id = next.clone(),
                _ => break,
            }
        }
        id
    }

    /// This computer continues the tenant's lab: the saved lab takes the
    /// tenant lab's id (and its options and subscription, when the tenant
    /// recorded them). Tenant, app registration and browser stay as they are.
    pub fn rekey(&self, old: &str, new_id: &str, options: Option<LabOptions>, subscription: (String, String), from: &str) -> Result<LabProfile, String> {
        let _changing = self.changing()?;
        let mut labs = self.load()?;
        let mut lab = labs.iter().find(|l| l.lab_id == old).cloned().ok_or("That lab is not saved on this computer. Add its tenant on Labs to continue it.")?;
        labs.retain(|l| l.lab_id != old && l.lab_id != new_id);
        lab.lab_id = new_id.to_owned();
        if options.is_some() {
            lab.options = options;
        }
        if !subscription.0.is_empty() {
            (lab.subscription_id, lab.subscription_name) = subscription;
        }
        lab.continued_from = Some(if from.trim().is_empty() { "another computer".into() } else { from.trim().to_owned() });
        labs.push(lab.clone());
        self.save(&labs)?;
        crate::browser::use_for_lab(&lab);
        Ok(lab)
    }
}

/// A new lab's id: the date and local time `now`, `YYMMDD-HHMM` (see
/// `engine::dated`), or the next minute that is not `taken`. The names the
/// lab builds carry it, so you can tell which lab a resource belongs to and
/// when that lab was made.
pub fn new_lab_id_at(now: chrono::DateTime<chrono::Local>, taken: &[String]) -> String {
    let mut at = now;
    loop {
        let id = at.format("%y%m%d-%H%M").to_string();
        if !taken.iter().any(|t| t.eq_ignore_ascii_case(&id)) {
            return id;
        }
        at += chrono::Duration::minutes(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_under_the_earlier_name_moves_over_as_a_whole() {
        let base = std::env::temp_dir().join(format!("me7-data-{}", uuid::Uuid::new_v4().simple()));
        let (today, earlier) = (base.join(DATA_FOLDER), base.join(EARLIER_DATA_FOLDER));
        let write = |dir: &Path, file: &str, text: &str| {
            std::fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
            std::fs::write(dir.join(file), text).unwrap();
        };
        let read = |file: &str| std::fs::read_to_string(today.join(file)).unwrap();
        assert_eq!(settled(&base, || false), today, "a new computer");
        assert!(!today.exists(), "nothing is made by asking");

        // An update: Setup wrote its log and the language first.
        write(&earlier, "labs.json", "[]");
        write(&earlier, "journal/lab.json", "steps");
        write(&earlier, "ui-language", "en");
        write(&today, "ui-language", "ko");
        write(&today, "logs/install.log", "setup");
        assert_eq!(settled(&base, || false), today);
        assert_eq!((read("labs.json"), read("journal/lab.json"), read("ui-language"), read("logs/install.log")), ("[]".into(), "steps".into(), "ko".into(), "setup".into()));
        assert!(!earlier.exists());
        assert_eq!(settled(&base, || false), today, "and stays");

        // An earlier version, started again, begins a folder of its own.
        write(&earlier, "labs.json", "other");
        assert_eq!(settled(&base, || false), today);
        assert_eq!(read("labs.json"), "[]", "today's data wins");

        // Today's folder is in use for something else and holds no lab: the
        // labs are read from where they are.
        std::fs::remove_file(today.join("labs.json")).unwrap();
        assert_eq!(settled(&base, || false), earlier);
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn data_an_open_earlier_version_uses_stays_until_it_is_closed() {
        let base = std::env::temp_dir().join(format!("e7test-{}", uuid::Uuid::new_v4().simple()));
        let (today, earlier) = (base.join(DATA_FOLDER), base.join(EARLIER_DATA_FOLDER));
        std::fs::create_dir_all(today.join("logs")).unwrap();
        std::fs::create_dir_all(&earlier).unwrap();
        // What Setup wrote, with PowerShell 7 newly installed.
        std::fs::write(today.join("ui-language"), "ko").unwrap();
        std::fs::write(today.join("logs/powershell7-msi.log"), "ok").unwrap();
        std::fs::write(earlier.join("updates.json"), "{}").unwrap();
        // No lab yet: today's folder is used, with the language chosen in Setup.
        assert_eq!(settled(&base, || true), today);
        assert_eq!(std::fs::read_to_string(today.join("ui-language")).unwrap(), "ko");
        std::fs::write(earlier.join("labs.json"), "[]").unwrap();
        assert_eq!(settled(&base, || true), earlier);
        assert_eq!(settled(&base, || false), today, "moved once it is closed");
        assert!(!earlier.exists() && today.join("updates.json").exists() && today.join("logs/powershell7-msi.log").exists());
        std::fs::remove_dir_all(&base).unwrap();
    }

    /// Before each release: the labs an earlier version built are found,
    /// named and listed for removal as that version left them.
    #[test]
    #[ignore = "reads a copy of an earlier version's data folder, named in ME7_EARLIER_DATA"]
    fn labs_of_an_earlier_version_open_in_this_one() {
        let from = PathBuf::from(std::env::var_os("ME7_EARLIER_DATA").expect("ME7_EARLIER_DATA names the copy"));
        let base = std::env::temp_dir().join(format!("me7-earlier-{}", uuid::Uuid::new_v4().simple()));
        let earlier = base.join(EARLIER_DATA_FOLDER);
        std::fs::create_dir_all(&earlier).unwrap();
        for file in std::fs::read_dir(from).unwrap().flatten().filter(|f| f.path().is_file()) {
            std::fs::copy(file.path(), earlier.join(file.file_name())).unwrap();
        }
        let dir = settled(&base, || false);
        assert_eq!(dir, base.join(DATA_FOLDER));
        let journal = crate::engine::journal::Journal::open(&dir.join("journal.db")).unwrap();
        let steps = crate::commands::runs::step_catalog();
        let labs = ProfileStore::new(&dir).load().unwrap();
        assert!(!labs.is_empty(), "no lab in the copy");
        for lab in labs {
            let id = lab.lab_id.as_str();
            let options = lab.options.expect("its options are read");
            let recorded = journal.steps(id).unwrap();
            let open = crate::engine::dehydrate_preview(&journal, id).unwrap();
            println!("lab {id}: {} steps, {} to remove", recorded.len(), open.len());
            for step in &recorded {
                assert!(steps.iter().any(|s| s.id == step.step_id), "{id}: step {} is known", step.step_id);
            }
            let view = crate::engine::scenario_view::view(&journal, id, &lab.subscription_id, &options).unwrap();
            let shown = serde_json::to_string(&view).unwrap();
            assert!(!shown.contains("me7lab-") && !shown.contains("LAB-ME7"), "{id} keeps its names: {shown}");
            let removes = serde_json::to_string(&open).unwrap();
            assert!(!removes.contains("me7lab-") && !removes.contains("LAB-ME7"), "{id} removes what it made");
            for name in [format!("rg-me7lab-{id}"), format!("LAB-ME7-{id}")] {
                let name = crate::engine::naming::named(id, name);
                println!("  {name}: {}", if removes.contains(&name) { "to remove" } else { "NOT on record" });
            }
        }
        drop(journal); // Windows deletes no open file.
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn profiles_round_trip_and_tenant_lookup_reuses_lab() {
        let dir = std::env::temp_dir().join(format!("e7test-{}", uuid::Uuid::new_v4().simple()));
        let store = ProfileStore::new(&dir);
        assert!(store.load().unwrap().is_empty());
        let mut lab = store.for_tenant(" Contoso.onmicrosoft.com ").unwrap();
        assert_eq!(lab.tenant, "contoso.onmicrosoft.com");
        lab.client_id = "c".into();
        store.upsert(lab.clone()).unwrap();
        assert_eq!(store.for_tenant("contoso.onmicrosoft.com").unwrap().lab_id, lab.lab_id);
        assert_ne!(store.for_tenant("fabrikam.onmicrosoft.com").unwrap().lab_id, lab.lab_id);
        // A sign-in that ends after Lab options changed elsewhere keeps that change.
        let mut options = crate::initial_options();
        options.perception_scenarios = true;
        let mut changed = store.get(&lab.lab_id).unwrap();
        changed.options = Some(options);
        store.upsert(changed).unwrap();
        let signed_in = store.update(&lab.lab_id, |p| p.default_domain = "contoso.onmicrosoft.com".into()).unwrap();
        assert!(signed_in.options.is_some_and(|o| o.perception_scenarios));
        assert_eq!(store.get(&lab.lab_id).unwrap().default_domain, "contoso.onmicrosoft.com");
        store.remove(&lab.lab_id).unwrap();
        assert!(store.load().unwrap().is_empty());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_continued_lab_takes_the_tenant_labs_id_options_and_subscription() {
        let dir = std::env::temp_dir().join(format!("e7test-{}", uuid::Uuid::new_v4().simple()));
        let store = ProfileStore::new(&dir);
        let mut lab = store.for_tenant("contoso.onmicrosoft.com").unwrap();
        lab.client_id = "app".into();
        store.upsert(lab.clone()).unwrap();
        let mut options = crate::initial_options();
        options.region = "japaneast".into();
        let continued = store.rekey(&lab.lab_id, "abc123", Some(options.clone()), ("sub-1".into(), "Lab".into()), "MAC-1").unwrap();
        assert_eq!((continued.lab_id.as_str(), continued.client_id.as_str(), continued.subscription_id.as_str()), ("abc123", "app", "sub-1"));
        assert_eq!(continued.options, Some(options));
        assert_eq!(continued.continued_from.as_deref(), Some("MAC-1"));
        assert_eq!(store.load().unwrap().len(), 1, "the old id is gone");
        assert_eq!(store.for_tenant("contoso.onmicrosoft.com").unwrap().lab_id, "abc123");
        // Nothing recorded by the tenant: this computer's own choices stay.
        let again = store.rekey("abc123", "abc123", None, (String::new(), String::new()), "").unwrap();
        assert_eq!((again.subscription_id.as_str(), again.continued_from.as_deref()), ("sub-1", Some("another computer")));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_forgotten_lab_with_changes_in_the_tenant_comes_back_with_its_tenant() {
        let dir = std::env::temp_dir().join(format!("e7test-{}", uuid::Uuid::new_v4().simple()));
        let store = ProfileStore::new(&dir);
        let mut lab = store.for_tenant("contoso.onmicrosoft.com").unwrap();
        lab.tenant_id = "11111111-2222-3333-4444-555555555555".into();
        lab.client_id = "app".into();
        store.upsert(lab.clone()).unwrap();
        store.keep_forgotten(&lab).unwrap();
        store.remove(&lab.lab_id).unwrap();
        // Added again by its id: the same lab, ready to sign in.
        let back = store.for_tenant("11111111-2222-3333-4444-555555555555").unwrap();
        assert_eq!((back.lab_id.as_str(), back.client_id.as_str()), (lab.lab_id.as_str(), "app"));
        // Until it is saved it stays on the list: a save that failed loses nothing.
        assert_eq!(store.for_tenant("contoso.onmicrosoft.com").unwrap().lab_id, lab.lab_id);
        store.upsert(back).unwrap();
        assert!(store.forgotten_lab(&lab.lab_id).unwrap().is_none());
        store.remove(&lab.lab_id).unwrap();
        // Only once: a lab added again after that is a new one.
        assert_ne!(store.for_tenant("contoso.onmicrosoft.com").unwrap().lab_id, lab.lab_id);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_tenant_typed_by_its_id_or_its_domain_is_one_lab() {
        let dir = std::env::temp_dir().join(format!("e7test-{}", uuid::Uuid::new_v4().simple()));
        let store = ProfileStore::new(&dir);
        let mut lab = store.for_tenant("11111111-2222-3333-4444-555555555555").unwrap();
        lab.tenant_id = "11111111-2222-3333-4444-555555555555".into();
        lab.default_domain = "Contoso.onmicrosoft.com".into();
        store.upsert(lab.clone()).unwrap();
        assert_eq!(store.for_tenant("contoso.onmicrosoft.com").unwrap().lab_id, lab.lab_id);
        assert_ne!(store.for_tenant("fabrikam.onmicrosoft.com").unwrap().lab_id, lab.lab_id);
        std::fs::remove_dir_all(dir).ok();
    }

    /// The window and the command line may both save now: no change is lost.
    #[test]
    fn changes_made_at_the_same_moment_are_all_kept() {
        let dir = std::env::temp_dir().join(format!("e7test-{}", uuid::Uuid::new_v4().simple()));
        let lab = ProfileStore::new(&dir).for_tenant("contoso.onmicrosoft.com").unwrap();
        std::thread::scope(|all| {
            for n in 0..16 {
                let (dir, lab) = (&dir, &lab);
                all.spawn(move || ProfileStore::new(dir).upsert(LabProfile { lab_id: format!("lab-{n}"), ..lab.clone() }).unwrap());
            }
        });
        assert_eq!(ProfileStore::new(&dir).load().unwrap().len(), 16);
        assert!(std::fs::read_dir(&dir).unwrap().all(|f| f.unwrap().path().extension().is_none_or(|e| e != "tmp")));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_damaged_list_of_labs_is_named_and_never_written_over() {
        let dir = std::env::temp_dir().join(format!("e7test-{}", uuid::Uuid::new_v4().simple()));
        let store = ProfileStore::new(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("forgotten-labs.json");
        std::fs::write(&file, "[{\"labId\": ").unwrap();
        let said = store.for_tenant("contoso.onmicrosoft.com").unwrap_err();
        assert!(said.contains("forgotten-labs.json") && said.contains("damaged"), "{said}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "[{\"labId\": ");
        // A lab that is saved is saved, whatever the list of forgotten ones holds.
        std::fs::remove_file(&file).unwrap();
        let lab = store.for_tenant("contoso.onmicrosoft.com").unwrap();
        std::fs::write(&file, "[{\"labId\": ").unwrap();
        store.upsert(lab.clone()).unwrap();
        assert_eq!(store.get(&lab.lab_id).unwrap().tenant, lab.tenant);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn lab_ids_are_the_date_and_local_time_and_never_handed_out_twice() {
        use chrono::TimeZone;
        let at = chrono::Local.with_ymd_and_hms(2026, 12, 21, 19, 30, 12).unwrap();
        assert_eq!(new_lab_id_at(at, &[]), "261221-1930");
        assert!(crate::engine::dated("261221-1930"));
        // Taken: the next free minute, across the day's end too.
        assert_eq!(new_lab_id_at(at, &["261221-1930".into(), "261221-1931".into()]), "261221-1932");
        let late = chrono::Local.with_ymd_and_hms(2026, 12, 31, 23, 59, 0).unwrap();
        assert_eq!(new_lab_id_at(late, &["261231-2359".into()]), "270101-0000");
        let dir = std::env::temp_dir().join(format!("e7test-{}", uuid::Uuid::new_v4().simple()));
        let store = ProfileStore::new(&dir);
        let ids: Vec<String> = (0..3).map(|_| store.fresh_id().unwrap()).collect();
        assert!(ids.iter().all(|id| crate::engine::dated(id)), "{ids:?}");
        assert!(ids[0] != ids[1] && ids[1] != ids[2] && ids[0] != ids[2], "{ids:?}");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_renamed_lab_keeps_everything_and_its_old_id_still_finds_it() {
        let dir = std::env::temp_dir().join(format!("e7test-{}", uuid::Uuid::new_v4().simple()));
        let store = ProfileStore::new(&dir);
        let mut lab = store.for_tenant("contoso.onmicrosoft.com").unwrap();
        lab.lab_id = "ccb502".into();
        lab.client_id = "app".into();
        lab.subscription_id = "sub-1".into();
        lab.options = Some(crate::initial_options());
        store.upsert(lab.clone()).unwrap();
        let renamed = store.rename("ccb502", "20261221-2210").unwrap();
        assert_eq!((renamed.client_id.as_str(), renamed.subscription_id.as_str(), renamed.tenant.as_str()), ("app", "sub-1", "contoso.onmicrosoft.com"));
        assert_eq!(renamed.options, lab.options);
        assert!(store.get("ccb502").is_err());
        assert_eq!(store.resolve("ccb502"), "20261221-2210");
        assert_eq!(store.resolve("20261221-2210"), "20261221-2210");
        store.rename("20261221-2210", "20261222-0900").unwrap();
        assert_eq!(store.resolve("ccb502"), "20261222-0900");
        assert_eq!(store.resolve("nothing"), "nothing");
        std::fs::remove_dir_all(dir).ok();
    }
}
