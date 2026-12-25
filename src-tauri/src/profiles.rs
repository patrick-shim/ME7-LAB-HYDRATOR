//! Saved labs on this machine: one per tenant + subscription. Only identifiers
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

pub fn data_dir() -> PathBuf {
    dirs::data_local_dir().unwrap_or_else(std::env::temp_dir).join("E7LabHydrator")
}

/// Replaces a file as a whole: after a crash, a full disk or a power loss it
/// holds the old text or the new one, never a part of either.
fn replace(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    let mut file = std::fs::File::create(&tmp)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&tmp, path)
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

    fn save(&self, labs: &[LabProfile]) -> Result<(), String> {
        replace(&self.path, &serde_json::to_string_pretty(labs).unwrap()).map_err(|e| format!("Could not save labs: {e}"))
    }

    pub fn get(&self, lab_id: &str) -> Result<LabProfile, String> {
        self.load()?
            .into_iter()
            .find(|l| l.lab_id == lab_id)
            .inspect(crate::browser::use_for_lab)
            .ok_or_else(|| "That lab is not saved on this machine.".into())
    }

    pub fn upsert(&self, profile: LabProfile) -> Result<LabProfile, String> {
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
            if let Err(error) = self.drop_forgotten(&profile.lab_id) {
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
        let mut profile = self.get(lab_id)?;
        change(&mut profile);
        self.upsert(profile)
    }

    pub fn remove(&self, lab_id: &str) -> Result<(), String> {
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
        if let Some(existing) = self.load()?.into_iter().find(|l| l.tenant == tenant || l.tenant_id == tenant) {
            return Ok(existing);
        }
        let forgotten = self.forgotten()?.into_iter().find(|l| l.tenant == tenant || l.tenant_id == tenant || l.default_domain.eq_ignore_ascii_case(&tenant));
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
        let mut used: Vec<String> = std::fs::read_to_string(self.used_path()).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        let mut taken = used.clone();
        taken.extend(self.load()?.into_iter().map(|l| l.lab_id));
        taken.extend(self.forgotten()?.into_iter().map(|l| l.lab_id));
        let id = new_lab_id_at(chrono::Local::now(), &taken);
        used.push(id.clone());
        replace(&self.used_path(), &serde_json::to_string(&used).unwrap()).map_err(|e| format!("Could not save the new lab's id: {e}"))?;
        Ok(id)
    }

    /// The saved lab gets a new id (a Hydrate that starts a new lab after a
    /// Dehydrate removed the last one: `nextlab`). Tenant, app registration,
    /// subscription, options and browser stay. The old id is remembered, so
    /// a command naming it reaches the lab under its new id (`resolve`).
    pub fn rename(&self, old: &str, new_id: &str) -> Result<LabProfile, String> {
        let mut labs = self.load()?;
        let lab = labs.iter_mut().find(|l| l.lab_id == old).ok_or("That lab is not saved on this machine.")?;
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
        let mut labs = self.load()?;
        let mut lab = labs.iter().find(|l| l.lab_id == old).cloned().ok_or("That lab is not saved on this machine.")?;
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

/// A new lab's id: the date and local time `now`, `YYYYMMDD-HHMM` (see
/// `engine::dated`), or the next minute that is not `taken`. The names the
/// lab builds carry it, so you can tell which lab a resource belongs to and
/// when that lab was made.
pub fn new_lab_id_at(now: chrono::DateTime<chrono::Local>, taken: &[String]) -> String {
    let mut at = now;
    loop {
        let id = at.format("%Y%m%d-%H%M").to_string();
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
        assert_eq!(new_lab_id_at(at, &[]), "20261221-1930");
        assert!(crate::engine::dated("20261221-1930"));
        // Taken: the next free minute, across the day's end too.
        assert_eq!(new_lab_id_at(at, &["20261221-1930".into(), "20261221-1931".into()]), "20261221-1932");
        let late = chrono::Local.with_ymd_and_hms(2026, 12, 31, 23, 59, 0).unwrap();
        assert_eq!(new_lab_id_at(late, &["20261231-2359".into()]), "20270101-0000");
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
