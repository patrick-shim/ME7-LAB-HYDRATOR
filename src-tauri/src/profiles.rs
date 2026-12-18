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

pub struct ProfileStore {
    path: PathBuf,
}

impl ProfileStore {
    pub fn new(dir: &Path) -> Self {
        Self { path: dir.join("labs.json") }
    }

    pub fn load(&self) -> Result<Vec<LabProfile>, String> {
        match std::fs::read_to_string(&self.path) {
            Ok(text) => serde_json::from_str(&text).map_err(|_| "Saved labs file is unreadable.".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
            Err(_) => Err("Could not read saved labs.".into()),
        }
    }

    fn save(&self, labs: &[LabProfile]) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|_| "Could not create the app data folder.")?;
        }
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(labs).unwrap()).map_err(|_| "Could not save labs.")?;
        std::fs::rename(&tmp, &self.path).map_err(|_| "Could not save labs.".into())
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
        match labs.iter_mut().find(|l| l.lab_id == profile.lab_id) {
            Some(existing) => *existing = profile.clone(),
            None => labs.push(profile.clone()),
        }
        self.save(&labs)?;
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
        if let Some(forgotten) = self.take_forgotten(&tenant)? {
            return Ok(forgotten);
        }
        Ok(LabProfile {
            lab_id: new_lab_id(),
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

    fn forgotten(&self) -> Vec<LabProfile> {
        std::fs::read_to_string(self.forgotten_path()).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
    }

    /// A lab forgotten while the record of what it made in the tenant stays:
    /// adding its tenant again brings the same lab back, so its Dehydrate
    /// still removes everything (`for_tenant`).
    pub fn keep_forgotten(&self, profile: &LabProfile) -> Result<(), String> {
        let mut labs = self.forgotten();
        labs.retain(|l| l.lab_id != profile.lab_id);
        labs.push(profile.clone());
        let tmp = self.forgotten_path().with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(&labs).unwrap()).map_err(|_| "Could not save the forgotten lab's id.")?;
        std::fs::rename(&tmp, self.forgotten_path()).map_err(|_| "Could not save the forgotten lab's id.".into())
    }

    /// A lab forgotten here whose record this computer kept, by its id.
    pub fn forgotten_lab(&self, lab_id: &str) -> Option<LabProfile> {
        self.forgotten().into_iter().find(|l| l.lab_id.eq_ignore_ascii_case(lab_id))
    }

    /// Once nothing of a forgotten lab is left, adding its tenant again
    /// starts a new lab.
    pub fn drop_forgotten(&self, lab_id: &str) -> Result<(), String> {
        let mut labs = self.forgotten();
        let before = labs.len();
        labs.retain(|l| !l.lab_id.eq_ignore_ascii_case(lab_id));
        if labs.len() == before {
            return Ok(());
        }
        std::fs::write(self.forgotten_path(), serde_json::to_string_pretty(&labs).unwrap()).map_err(|_| "Could not update the forgotten labs.".into())
    }

    fn take_forgotten(&self, tenant: &str) -> Result<Option<LabProfile>, String> {
        let mut labs = self.forgotten();
        let Some(position) = labs.iter().position(|l| l.tenant == tenant || l.tenant_id == tenant || l.default_domain.eq_ignore_ascii_case(tenant)) else {
            return Ok(None);
        };
        let lab = labs.remove(position);
        std::fs::write(self.forgotten_path(), serde_json::to_string_pretty(&labs).unwrap()).map_err(|_| "Could not update the forgotten labs.")?;
        Ok(Some(lab))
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

/// Six lowercase letters and digits: short enough for VM names, random enough not to collide.
pub fn new_lab_id() -> String {
    let raw = uuid::Uuid::new_v4().simple().to_string();
    let mut id: String = raw.chars().filter(|c| c.is_ascii_alphanumeric()).take(6).collect();
    if id.starts_with(|c: char| c.is_ascii_digit()) {
        id.replace_range(0..1, "l");
    }
    id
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
        // Only once: a lab added again after that is a new one.
        assert_ne!(store.for_tenant("contoso.onmicrosoft.com").unwrap().lab_id, lab.lab_id);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn lab_ids_are_short_and_start_with_a_letter() {
        for _ in 0..50 {
            let id = new_lab_id();
            assert_eq!(id.len(), 6);
            assert!(id.chars().next().unwrap().is_ascii_alphabetic());
        }
    }
}
