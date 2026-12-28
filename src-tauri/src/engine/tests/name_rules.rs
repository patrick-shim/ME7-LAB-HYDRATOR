//! Every name the app builds from a lab's id, checked against the rule of
//! the service that gets it (length and characters, from Microsoft's naming
//! rules for Azure resources and each service's own limits), for the ids of
//! today and for those of labs made before 1.0.62 and before 1.0.40.
//!
//! A new name made from the lab id goes in `names` below, and a new name in
//! an ARM template goes in `TEMPLATE_NAMES`: a template name with no rule
//! fails the test, so no name reaches Azure unchecked.

use super::*;
use crate::engine::identity::{self, Role};
use crate::engine::steps::session_host;
use crate::engine::{easm, easm_seeds, foundry, mcp, scenarios, targets};

const TENANTS: [&str; 2] = ["ff8b1e46-0000-4000-8000-000000000001", "0a1b2c3d-0000-4000-8000-000000000002"];
/// Ids of today, the latest minute of a year among them, and of the two
/// earlier forms.
const IDS: [&str; 8] = ["261226-0930", "261231-2359", "270101-0000", "20261221-2100", "20261231-2359", "20270101-0000", "ccb502", "a1b2c3"];

#[derive(Clone, Copy)]
struct Rule {
    what: &'static str,
    min: usize,
    max: usize,
    chars: fn(char) -> bool,
    first: fn(char) -> bool,
    last: fn(char) -> bool,
    /// Two hyphens in a row are refused.
    no_double_hyphen: bool,
}

fn any(_: char) -> bool {
    true
}
fn alnum(c: char) -> bool {
    c.is_ascii_alphanumeric()
}
fn letter(c: char) -> bool {
    c.is_ascii_alphabetic()
}
fn lower_alnum(c: char) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit()
}
fn lower_alnum_hyphen(c: char) -> bool {
    lower_alnum(c) || c == '-'
}
fn lower_letter(c: char) -> bool {
    c.is_ascii_lowercase()
}
fn alnum_hyphen(c: char) -> bool {
    alnum(c) || c == '-'
}
fn alnum_hyphen_underscore(c: char) -> bool {
    alnum_hyphen(c) || c == '_'
}
fn arm_name(c: char) -> bool {
    alnum_hyphen_underscore(c) || c == '.'
}
fn arm_last(c: char) -> bool {
    alnum(c) || c == '_'
}
fn rg_chars(c: char) -> bool {
    arm_name(c) || c == '(' || c == ')'
}
fn not_period(c: char) -> bool {
    c != '.'
}
fn not_hyphen_or_period(c: char) -> bool {
    c != '-' && c != '.'
}
fn printable(c: char) -> bool {
    !c.is_control()
}
fn mail_nickname(c: char) -> bool {
    c.is_ascii() && !c.is_ascii_control() && !"@()\\[]\";:<>, ".contains(c)
}

const fn rule(what: &'static str, min: usize, max: usize, chars: fn(char) -> bool, first: fn(char) -> bool, last: fn(char) -> bool) -> Rule {
    Rule { what, min, max, chars, first, last, no_double_hyphen: false }
}

// Azure: https://learn.microsoft.com/azure/azure-resource-manager/management/resource-name-rules
const RESOURCE_GROUP: Rule = rule("resource group (1-90, letters, digits, _ - . ( ), no period at the end)", 1, 90, rg_chars, any, not_period);
/// A Windows computer name (the VM's host name): 15 characters, NetBIOS.
const WINDOWS_COMPUTER: Rule = rule("Windows computer name (1-15 letters, digits, hyphens; not ending in a hyphen)", 1, 15, alnum_hyphen, alnum, alnum);
const LINUX_COMPUTER: Rule = rule("Linux host name (1-64, no period or hyphen at the end)", 1, 64, alnum_hyphen, alnum, not_hyphen_or_period);
/// The VM resource's own name, when its host name is set apart (64).
const VM_RESOURCE: Rule = rule("virtual machine resource (1-64, no period, not ending in a hyphen)", 1, 64, alnum_hyphen_underscore, alnum, arm_last);
const NETBIOS_DOMAIN: Rule = rule("NetBIOS domain name (1-15 letters and digits)", 1, 15, alnum, letter, alnum);
/// A user's or group's sAMAccountName: `New-ADUser` refuses a longer one.
const AD_ACCOUNT: Rule = rule("Active Directory account (1-20)", 1, 20, alnum_hyphen, letter, alnum);
const DNS_LABEL: Rule = rule("DNS label of the AD domain (1-63, letters, digits, hyphens inside)", 1, 63, alnum_hyphen, alnum, alnum);
const STORAGE: Rule = rule("storage account (3-24 lowercase letters and digits)", 3, 24, lower_alnum, lower_alnum, lower_alnum);
const KEY_VAULT: Rule = Rule { no_double_hyphen: true, ..rule("key vault (3-24, letters, digits, single hyphens, starting with a letter)", 3, 24, alnum_hyphen, letter, alnum) };
const NSG: Rule = rule("network security group (1-80)", 1, 80, arm_name, alnum, arm_last);
const NIC: Rule = rule("network interface (1-80)", 1, 80, arm_name, alnum, arm_last);
const PUBLIC_IP: Rule = rule("public IP address (1-80)", 1, 80, arm_name, alnum, arm_last);
const VNET: Rule = rule("virtual network (2-64)", 2, 64, arm_name, alnum, arm_last);
const PRIVATE_ENDPOINT: Rule = rule("private endpoint (2-64)", 2, 64, arm_name, alnum, arm_last);
const DISK: Rule = rule("managed disk (1-80)", 1, 80, arm_name, alnum, arm_last);
const MANAGED_IDENTITY: Rule = rule("user-assigned managed identity (3-128, letters, digits, - _)", 3, 128, alnum_hyphen_underscore, alnum, any);
const AVD: Rule = rule("Azure Virtual Desktop host pool, application group or workspace (3-64)", 3, 64, arm_name, alnum, any);
const LOG_ANALYTICS: Rule = rule("Log Analytics workspace (4-63, letters, digits, hyphens inside)", 4, 63, alnum_hyphen, alnum, alnum);
const BUDGET: Rule = rule("budget (1-63, letters, digits, - _)", 1, 63, alnum_hyphen_underscore, alnum, any);
/// EASM documents no rule: as strict as the names it has taken so far.
const EASM_GROUP: Rule = rule("Defender EASM discovery group", 1, 63, lower_alnum_hyphen, lower_letter, lower_alnum);
const DIAGNOSTIC_SETTING: Rule = rule("diagnostic setting (1-260)", 1, 260, alnum_hyphen_underscore, alnum, any);
const SCHEDULE: Rule = rule("auto-shutdown schedule (shutdown-computevm-<VM>)", 1, 80, arm_name, alnum, any);
/// Foundry resource: also its custom subdomain, one DNS label.
const FOUNDRY_ACCOUNT: Rule = rule("Foundry resource and its subdomain (2-63, letters, digits, hyphens inside)", 2, 63, alnum_hyphen, alnum, alnum);
const FOUNDRY_PROJECT: Rule = rule("Foundry project (2-64, letters, digits, - _ .)", 2, 64, arm_name, alnum, alnum);
const FOUNDRY_AGENT: Rule = rule("Foundry agent (1-63, letters, digits, hyphens inside)", 1, 63, alnum_hyphen, alnum, alnum);
const FOUNDRY_CONNECTION: Rule = rule("Foundry connection (3-128, ^[a-zA-Z0-9][a-zA-Z0-9_-]{2,127}$)", 3, 128, alnum_hyphen_underscore, alnum, any);
const CONTAINER_APP: Rule = Rule { no_double_hyphen: true, ..rule("container app (2-32 lowercase letters, digits, hyphens; starts with a letter)", 2, 32, lower_alnum_hyphen, lower_letter, lower_alnum) };
const CONTAINER_ENV: Rule = Rule { no_double_hyphen: true, ..rule("Container Apps environment (2-60 lowercase letters, digits, hyphens)", 2, 60, lower_alnum_hyphen, lower_letter, lower_alnum) };
const MANAGED_CERTIFICATE: Rule = Rule { no_double_hyphen: true, ..rule("Container Apps managed certificate (1-60 lowercase letters, digits, hyphens)", 1, 60, lower_alnum_hyphen, lower_letter, lower_alnum) };
const REGISTRY: Rule = rule("container registry (5-50 letters and digits)", 5, 50, alnum, alnum, alnum);
/// Microsoft.ApiManagement/aigateways, as Azure answered on 21 Dec 2026:
/// "AI Gateway name must be 3-24 characters long and can contain only
/// lowercase letters, numbers and hyphens."
const AI_GATEWAY: Rule = Rule { no_double_hyphen: true, ..rule("Azure AI Gateway (3-24 lowercase letters, digits, hyphens)", 3, 24, lower_alnum_hyphen, lower_letter, lower_alnum) };
/// Teams app manifest: name.short has 30 characters at most.
const TEAMS_SHORT_NAME: Rule = rule("Teams app short name (1-30)", 1, 30, printable, alnum, any);
const GROUP_MAIL_NICKNAME: Rule = rule("Entra group mailNickname (1-64 ASCII, no @ ( ) \\ [ ] \" ; : < > , space)", 1, 64, mail_nickname, any, any);
const DISPLAY_TEXT: Rule = rule("display name or description (1-256)", 1, 256, printable, any, any);

fn check(name: &str, rule: Rule, failures: &mut Vec<String>) {
    let len = name.chars().count();
    let mut why = vec![];
    if len < rule.min || len > rule.max {
        why.push(format!("{len} characters"));
    }
    if let Some(c) = name.chars().find(|c| !(rule.chars)(*c)) {
        why.push(format!("character {c:?}"));
    }
    if name.chars().next().is_some_and(|c| !(rule.first)(c)) {
        why.push("first character".to_owned());
    }
    if name.chars().last().is_some_and(|c| !(rule.last)(c)) {
        why.push("last character".to_owned());
    }
    if rule.no_double_hyphen && name.contains("--") {
        why.push("two hyphens in a row".to_owned());
    }
    if !why.is_empty() {
        failures.push(format!("{name:?} breaks the rule for a {}: {}", rule.what, why.join(", ")));
    }
}

/// Every name built in Rust from the lab id (and tenant), with its rule.
fn names(lab_id: &str, tenant_id: &str) -> Vec<(String, Rule)> {
    let mut lab = lab();
    lab.lab_id = lab_id.into();
    lab.tenant_id = tenant_id.into();
    let vm = lab.vm_name();
    let base = crate::engine::vm_name_base(lab_id);
    let named = |name: String| naming::named(lab_id, name);
    let mut names = vec![
        (lab.resource_group(), RESOURCE_GROUP),
        (identity::rg_name(lab_id), RESOURCE_GROUP),
        (scenarios::rg_name(lab_id), RESOURCE_GROUP),
        (vm.clone(), WINDOWS_COMPUTER),
        // A rebuild that finds the name taken tries its first characters with -2 to -9.
        (format!("{base}-9"), WINDOWS_COMPUTER),
        (format!("{vm}-nic"), NIC),
        (format!("{vm}-osdisk"), DISK),
        (format!("shutdown-computevm-{vm}"), SCHEDULE),
        (identity::netbios_name(lab_id), NETBIOS_DOMAIN),
        (scenarios::vm_name(lab_id), VM_RESOURCE),
        (scenarios::identity_name(lab_id), MANAGED_IDENTITY),
        (foundry::account_name(lab_id, tenant_id), FOUNDRY_ACCOUNT),
        (foundry::project_name(lab_id), FOUNDRY_PROJECT),
        (foundry::agent_name(lab_id), FOUNDRY_AGENT),
        (foundry::new_agent_name(lab_id, chrono::Utc::now()), FOUNDRY_AGENT),
        (foundry::published_name(lab_id), TEAMS_SHORT_NAME),
        (mcp::environment_name(lab_id), CONTAINER_ENV),
        (mcp::app_name(lab_id), CONTAINER_APP),
        (mcp::gateway_name(lab_id, tenant_id), AI_GATEWAY),
        (mcp::connection_name(lab_id), FOUNDRY_CONNECTION),
        (targets::rg_name(lab_id), RESOURCE_GROUP),
        (targets::infrastructure_group(lab_id), RESOURCE_GROUP),
        (targets::environment_name(lab_id), CONTAINER_ENV),
        (targets::security_group_name(lab_id), NSG),
        (targets::network_name(lab_id), VNET),
        (targets::identity_name(lab_id), MANAGED_IDENTITY),
        (targets::registry_name(lab_id, tenant_id), REGISTRY),
        // The longest host name a certificate allows, and a usual one.
        (targets::certificate_name(lab_id, &format!("webgoat.lab.{}.com", "contoso-".repeat(6).trim_end_matches('-'))), MANAGED_CERTIFICATE),
        (targets::certificate_name(lab_id, "dvwa.lab.contoso.com"), MANAGED_CERTIFICATE),
        (easm::group_name(lab_id), EASM_GROUP),
        (easm::targets_group_name(lab_id), EASM_GROUP),
        (easm_seeds::block_group_name(lab_id), EASM_GROUP),
        (easm_seeds::domain_group_name(lab_id), EASM_GROUP),
        (scenarios::computer_name(lab_id), LINUX_COMPUTER),
        (lab.group_name(), DISPLAY_TEXT),
        (lab.group_name().to_lowercase(), GROUP_MAIL_NICKNAME),
        // Built in place: steps/azure.rs and secops.rs (workspace, budget,
        // Entra diagnostic setting), steps/session_host.rs (AVD).
        (named(format!("law-me7lab-{lab_id}")), LOG_ANALYTICS),
        (named(format!("me7lab-{lab_id}")), BUDGET),
        (named(format!("me7lab-{lab_id}")), DIAGNOSTIC_SETTING),
        (named(format!("hp-me7lab-{lab_id}")), AVD),
        (named(format!("dag-me7lab-{lab_id}")), AVD),
        (named(format!("ws-me7lab-{lab_id}")), AVD),
    ];
    names.extend(targets::Target::all().map(|target| (target.app_name(lab_id), CONTAINER_APP)));
    for role in [Role::Dc, Role::Ws] {
        let vm = identity::vm_name(lab_id, role);
        names.push((format!("nic-{vm}"), NIC));
        names.push((vm, VM_RESOURCE));
        names.push((identity::computer_name(lab_id, role), WINDOWS_COMPUTER));
    }
    for label in identity::domain_name(lab_id).split('.') {
        names.push((label.to_owned(), DNS_LABEL));
    }
    // New random ones each build: try a few.
    for _ in 0..10 {
        let (storage, vault) = scenarios::new_names(lab_id);
        names.push((storage, STORAGE));
        names.push((vault, KEY_VAULT));
    }
    names
}

/// The names the ARM templates build from `labId` (and from `vmName`).
const TEMPLATE_NAMES: &[(&str, Rule)] = &[
    ("hp-me7lab-{0}", AVD),
    ("dag-me7lab-{0}", AVD),
    ("ws-me7lab-{0}", AVD),
    ("vnet-me7lab-{0}", VNET),
    ("nsg-me7lab-{0}", NSG),
    ("ME7 lab {0}", DISPLAY_TEXT),
    ("vnet-me7lab-{0}-identity", VNET),
    ("nsg-me7lab-{0}-identity", NSG),
    ("nic-me7lab-{0}-web", NIC),
    ("nsg-me7lab-{0}-web", NSG),
    ("pip-me7lab-{0}-web", PUBLIC_IP),
    ("vnet-me7lab-{0}-scenario", VNET),
    ("pe-me7lab-{0}-blob", PRIVATE_ENDPOINT),
    ("pe-me7lab-{0}-vault", PRIVATE_ENDPOINT),
    ("web-{0}", LINUX_COMPUTER),
    ("ME7 lab {0} Perception scenario: over-privileged on purpose", DISPLAY_TEXT),
    ("ME7 lab {0} Perception scenario: the web server writes the made-up customer export", DISPLAY_TEXT),
];

/// `format('…{0}…', parameters('labId'))` and `concat('…', parameters('labId'))`
/// in a template, as format strings with `{0}` for the lab id.
fn template_patterns(template: &str) -> Vec<String> {
    let mut found = vec![];
    for (open, close) in [("format('", "', parameters('labId'))"), ("concat('", "', parameters('labId'))")] {
        let mut rest = template;
        while let Some(start) = rest.find(open) {
            let after = &rest[start + open.len()..];
            let Some(end) = after.find('\'') else { break };
            let text = &after[..end];
            if after[end..].starts_with(close) {
                found.push(if open.starts_with("concat") { format!("{text}{{0}}") } else { text.to_owned() });
            }
            rest = &after[end..];
        }
    }
    found
}

#[test]
fn every_name_made_from_the_lab_id_fits_the_rule_of_the_service_that_gets_it() {
    let mut failures = vec![];
    for lab_id in IDS {
        for tenant_id in TENANTS {
            for (name, rule) in names(lab_id, tenant_id) {
                check(&name, rule, &mut failures);
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The accounts the identity scripts make, for a lab of today and an earlier one.
#[test]
fn every_active_directory_account_fits_its_rule() {
    let scripts = [include_str!("../../../templates/identity/weaknesses.ps1"), include_str!("../../../templates/identity/directory.ps1")];
    let mut accounts: Vec<&str> = scripts
        .iter()
        .flat_map(|script| script.split('\''))
        .filter(|word| word.starts_with("me7lab-") && !word.contains([' ', '$', '.', '*', '{']))
        .collect();
    accounts.sort_unstable();
    accounts.dedup();
    assert!(accounts.len() >= 4 && accounts.contains(&"me7lab-adm-noexpire"), "{accounts:?}");
    let mut failures = vec![];
    for lab_id in IDS {
        accounts.iter().for_each(|account| check(&naming::named(lab_id, *account), AD_ACCOUNT, &mut failures));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// "ME7" is in every name a lab of today makes, and "E7" on its own in none
/// (the official name is ME7 or Microsoft E7); a lab made before 1.0.62 keeps
/// the names it was built with.
#[test]
fn a_lab_of_today_is_named_me7_throughout() {
    // The random end of a storage account or key vault may hold any digits.
    let bare = |name: &str| !name.starts_with("stme7") && !name.starts_with("kv-me7") && name.to_ascii_lowercase().replace("me7", "").contains("e7");
    for lab_id in IDS {
        let today = crate::engine::is_me7(lab_id);
        for (name, _) in names(lab_id, TENANTS[0]).into_iter().filter(|(name, _)| name.to_ascii_lowercase().contains("e7")) {
            assert_eq!(name.to_ascii_lowercase().contains("me7"), today, "{name} of lab {lab_id}");
            assert!(!today || !bare(&name), "{name} of lab {lab_id}");
        }
        for (pattern, _) in TEMPLATE_NAMES {
            assert!(!bare(pattern), "{pattern}");
        }
    }
}

#[test]
fn every_name_the_templates_make_from_the_lab_id_has_a_rule_and_fits_it() {
    let mut failures = vec![];
    for template in [identity::TEMPLATE, scenarios::TEMPLATE, session_host::AVD_TEMPLATE] {
        let patterns = template_patterns(template);
        assert!(!patterns.is_empty(), "the templates name things after the lab id");
        for pattern in patterns {
            let Some((_, rule)) = TEMPLATE_NAMES.iter().find(|(p, _)| *p == pattern) else {
                failures.push(format!("{pattern:?} in a template has no naming rule: add it to TEMPLATE_NAMES"));
                continue;
            };
            for lab_id in IDS {
                check(&naming::named(lab_id, pattern.replace("{0}", lab_id)), *rule, &mut failures);
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The names unique in all of Azure differ between two tenants that start a
/// lab in the same minute.
#[test]
fn global_names_of_labs_made_in_the_same_minute_differ_between_tenants() {
    let lab_id = IDS[0];
    assert_ne!(foundry::account_name(lab_id, TENANTS[0]), foundry::account_name(lab_id, TENANTS[1]));
    assert_ne!(mcp::gateway_name(lab_id, TENANTS[0]), mcp::gateway_name(lab_id, TENANTS[1]));
    assert_ne!(scenarios::new_names(lab_id), scenarios::new_names(lab_id), "storage and vault names are random each build");
}

/// The rules themselves catch what Azure refused: the 1.0.40 gateway name.
#[test]
fn the_rules_catch_names_azure_refused() {
    let mut failures = vec![];
    check("aigw-e7lab-20261221-2100-ff8b", AI_GATEWAY, &mut failures);
    check("e7lab-20261221-", WINDOWS_COMPUTER, &mut failures);
    check("kv-e7--x", KEY_VAULT, &mut failures);
    check("ste7Lab", STORAGE, &mut failures);
    assert_eq!(failures.len(), 4, "{failures:#?}");
}
