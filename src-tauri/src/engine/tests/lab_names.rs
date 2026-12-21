//! Lab ids made from the date and local time (1.0.40): every name a dated
//! lab builds fits Azure's and Windows' limits, the names unique in all of
//! Azure differ between tenants, and labs made before keep their names.

use super::*;
use crate::engine::identity::{self, Role};
use crate::engine::{agentchat, foundry, hunting, mcp, scenarios};

const DATED: &str = "20261221-1930";
const TENANT: &str = "ff8b1e46-0000-4000-8000-000000000001";

fn dated_lab() -> LabContext {
    let mut lab = lab();
    lab.lab_id = DATED.into();
    lab.tenant_id = TENANT.into();
    lab
}

#[test]
fn dated_ids_are_told_apart_from_earlier_ones() {
    assert!(dated(DATED));
    for other in ["ccb502", "abc123", "2026122-1930", "20261221_1930", "20261221-193", "2026122a-1930", "20261221-1930-2"] {
        assert!(!dated(other), "{other}");
    }
    assert_eq!(short_id(DATED), "1221-1930");
    assert_eq!(short_id("ccb502"), "ccb502");
}

#[test]
fn a_dated_lab_names_what_it_builds_after_its_date_and_time() {
    let lab = dated_lab();
    assert_eq!(lab.resource_group(), "rg-e7lab-20261221-1930");
    assert_eq!(lab.group_name(), "LAB-E7-20261221-1930");
    assert_eq!(identity::domain_name(DATED), "e7lab-20261221-1930.internal");
    assert_eq!(identity::rg_name(DATED), "rg-e7lab-20261221-1930-identity");
    assert_eq!(scenarios::rg_name(DATED), "rg-e7lab-20261221-1930-scenario");
    assert_eq!(foundry::agent_name(DATED), "e7lab-20261221-1930-helpdesk");
    assert_eq!(foundry::published_name(DATED), "E7 Lab helpdesk 20261221-1930");
    assert_eq!(mcp::app_name(DATED), "e7lab-20261221-1930-weather");
}

#[test]
fn windows_names_of_a_dated_lab_fit_in_15_characters() {
    // The lab desktop: 12 at most, so a rebuild's -2 to -9 still fits.
    let vm = default_vm_name(DATED);
    assert_eq!(vm, "e7-1221-1930");
    assert!(vm.len() <= 12);
    assert_eq!(hunting::vm_prefix(DATED), "e7-1221-1930");
    // The domain's servers and its NetBIOS name.
    assert_eq!(identity::computer_name(DATED, Role::Dc), "e7dc-1221-1930");
    assert_eq!(identity::computer_name(DATED, Role::Ws), "e7ws-1221-1930");
    assert_eq!(identity::netbios_name(DATED), "E7LAB12211930");
    for name in [identity::computer_name(DATED, Role::Dc), identity::computer_name(DATED, Role::Ws), identity::netbios_name(DATED), format!("{vm}-9")] {
        assert!(name.len() <= 15, "{name}");
        assert!(name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'), "{name}");
        assert!(!name.chars().all(|c| c.is_ascii_digit() || c == '-'), "{name}");
    }
    // The servers' names never start like the desktop's, which Defender's
    // desktop queries match on.
    assert!(!identity::computer_name(DATED, Role::Dc).starts_with(&hunting::vm_prefix(DATED)));
}

#[test]
fn global_names_of_a_dated_lab_fit_azure_and_differ_between_tenants() {
    let lab = dated_lab();
    let account = foundry::account_name(DATED, TENANT);
    assert_eq!(account, "aif-e7lab-20261221-1930-ff8b");
    assert!(account.len() <= 64 && account.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'));
    assert_ne!(account, foundry::account_name(DATED, "0a1b2c3d-0000-4000-8000-000000000002"), "another tenant, same minute");
    let gateway = mcp::gateway_name(DATED, TENANT);
    assert_eq!(gateway, "aigw-e7lab-20261221-1930-ff8b");
    assert!(gateway.len() <= 50);
    assert_eq!(agentchat::project_endpoint(DATED, TENANT), "https://aif-e7lab-20261221-1930-ff8b.services.ai.azure.com/api/projects/lab-20261221-1930");
    assert_eq!(foundry::account_body(DATED, TENANT, "eastus2")["properties"]["customSubDomainName"], "aif-e7lab-20261221-1930-ff8b");
    assert_eq!(lab.tenant_id, TENANT);
    // Storage account (3 to 24 lowercase letters and digits) and key vault
    // (3 to 24 letters, digits and single hyphens, starting with a letter).
    for _ in 0..20 {
        let (storage, vault) = scenarios::new_names(DATED);
        assert!(storage.starts_with("ste7202612211930"), "{storage}");
        assert!((3..=24).contains(&storage.len()) && storage.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()), "{storage}");
        assert!(vault.starts_with("kv-e7-20261221-1930-"), "{vault}");
        assert!((3..=24).contains(&vault.len()) && !vault.contains("--") && vault.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'), "{vault}");
    }
    // Container Apps: an app name has 32 characters at most.
    assert!(mcp::app_name(DATED).len() <= 32);
}

#[test]
fn labs_made_before_keep_every_name() {
    assert_eq!(default_vm_name("ccb502"), "e7lab-ccb502");
    assert_eq!(identity::computer_name("ccb502", Role::Dc), "e7dc-ccb502");
    assert_eq!(identity::netbios_name("ccb502"), "E7LABCCB502");
    assert_eq!(foundry::account_name("ccb502", TENANT), "aif-e7lab-ccb502");
    assert_eq!(mcp::gateway_name("ccb502", TENANT), "aigw-e7lab-ccb502");
    let (storage, vault) = scenarios::new_names("ccb502");
    assert!(storage.starts_with("ste7ccb502") && storage.len() == 18, "{storage}");
    assert!(vault.starts_with("kv-e7lab-ccb502-") && vault.len() == 20, "{vault}");
    assert_eq!(global_tail("ccb502", TENANT), "");
}
