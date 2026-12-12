//! Saved labs on this machine: one per tenant + subscription. Only identifiers
//! and choices are stored, never tokens or passwords.

use crate::engine::LabOptions;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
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

    pub fn remove(&self, lab_id: &str) -> Result<(), String> {
        let mut labs = self.load()?;
        labs.retain(|l| l.lab_id != lab_id);
        self.save(&labs)
    }

    /// A new lab for a tenant, or the existing one if this tenant is already saved.
    pub fn for_tenant(&self, tenant: &str) -> Result<LabProfile, String> {
        let tenant = tenant.trim().to_ascii_lowercase();
        if let Some(existing) = self.load()?.into_iter().find(|l| l.tenant == tenant || l.tenant_id == tenant) {
            return Ok(existing);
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
        })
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
        store.remove(&lab.lab_id).unwrap();
        assert!(store.load().unwrap().is_empty());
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
