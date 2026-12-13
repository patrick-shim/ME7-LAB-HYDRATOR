//! Leftover sweep: finds what carries this lab's name or tag but is not in
//! the lab's record (left by a crashed or interrupted run, or from before a
//! journal was kept), so nothing keeps costing money or blocks a name.
//!
//! It only reads unless asked to remove, and it only ever touches objects
//! named for this lab (rg-e7lab-<id>, LAB-E7-<id>, "E7 Lab <id> …",
//! e7lab-<id>), tagged e7lab=<id>, or users the lab marked as its own.

use super::journal::{Change, Journal};
use super::LabContext;
use crate::api::{Api, ApiError, Method, ARM, GRAPH};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashSet;

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Leftover {
    /// What it is, in words ("Azure resource group", "Intune script").
    pub kind: String,
    pub name: String,
    /// Where the app deletes it; None when only the portal can.
    pub delete_url: Option<String>,
    /// Removes it from a recycle bin afterwards (Entra, Foundry).
    pub purge_url: Option<String>,
    /// Whether it can cost money while it exists.
    pub billable: bool,
}

/// The users the lab creates carry this, so a sweep can tell them from
/// anyone else's accounts with the same name.
pub fn user_marker(lab_id: &str) -> String {
    format!("E7 Lab {lab_id}")
}

fn key(url: &str) -> String {
    url.split('?').next().unwrap_or(url).trim_end_matches('/').to_ascii_lowercase()
}

/// Every object the lab's record still knows (open entries).
fn known(journal: &Journal, lab_id: &str) -> Result<HashSet<String>, String> {
    Ok(journal
        .open_entries(lab_id)?
        .into_iter()
        .filter_map(|e| match e.change {
            Change::Created { delete_url, .. } => Some(key(&delete_url)),
            _ => None,
        })
        .collect())
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or_default().to_owned()
}

fn quote(value: &str) -> String {
    value.replace('\'', "''")
}

/// Reads; never changes anything.
pub async fn find(lab: &LabContext, api: &dyn Api, journal: &Journal) -> Result<Vec<Leftover>, String> {
    let known = known(journal, &lab.lab_id)?;
    let mut found = Vec::new();
    let id = &lab.lab_id;
    let rg = lab.resource_group();
    let mut add = |item: Leftover| {
        let is_known = item.delete_url.as_deref().is_some_and(|u| known.contains(&key(u)));
        if !is_known && !found.contains(&item) {
            found.push(item);
        }
    };

    // Azure: the lab's resource group (deleting it removes everything in it),
    // and anything tagged for the lab elsewhere.
    if !lab.subscription_id.is_empty() {
        let query = json!({
            "subscriptions": [lab.subscription_id],
            "query": format!(
                "resourcecontainers | where type =~ 'microsoft.resources/subscriptions/resourcegroups' and (name =~ '{rg}' or tags['e7lab'] =~ '{id}') | project id, name, type, resourceGroup = name, state = tostring(properties.provisioningState) \
                 | union (resources | where tags['e7lab'] =~ '{id}' or resourceGroup =~ '{rg}' | project id, name, type, resourceGroup, state = tostring(properties.provisioningState)) | limit 500",
                rg = quote(&rg),
                id = quote(id)
            )
        });
        match api.call(Method::Post, &format!("{ARM}/providers/Microsoft.ResourceGraph/resources?api-version=2022-10-01"), Some(query)).await {
            Ok(result) => {
                let rows = result.get("data").and_then(Value::as_array).cloned().unwrap_or_default();
                let groups: Vec<String> = rows
                    .iter()
                    .filter(|r| s(r, "type").eq_ignore_ascii_case("microsoft.resources/subscriptions/resourcegroups"))
                    .map(|r| s(r, "name").to_ascii_lowercase())
                    .collect();
                for row in rows.iter().filter(|r| !s(r, "state").eq_ignore_ascii_case("deleting")) {
                    let kind = s(row, "type");
                    if kind.eq_ignore_ascii_case("microsoft.resources/subscriptions/resourcegroups") {
                        add(Leftover {
                            kind: "Azure resource group (and everything in it)".into(),
                            name: s(row, "name"),
                            delete_url: Some(format!("{ARM}{}?api-version=2021-04-01", s(row, "id"))),
                            purge_url: None,
                            billable: true,
                        });
                    } else if !groups.contains(&s(row, "resourceGroup").to_ascii_lowercase()) {
                        // Outside a lab group: listed, removed in the portal (each type has its own API version).
                        add(Leftover { kind: format!("Azure resource ({kind})"), name: s(row, "name"), delete_url: None, purge_url: None, billable: true });
                    }
                }
            }
            Err(ApiError::Permission(_)) => {}
            Err(e) => return Err(format!("Could not search Azure for leftovers: {e}")),
        }
        // A deleted Foundry account stays in the recycle bin and keeps its name.
        if let Ok(list) = api.list(&format!("{ARM}/subscriptions/{}/providers/Microsoft.CognitiveServices/deletedAccounts?api-version=2024-10-01", lab.subscription_id)).await {
            for account in list.iter().filter(|a| s(a, "name").to_ascii_lowercase().contains(&format!("e7lab-{}", id.to_ascii_lowercase()))) {
                add(Leftover {
                    kind: "Deleted Foundry account (recycle bin)".into(),
                    name: s(account, "name"),
                    delete_url: Some(format!("{ARM}{}?api-version=2024-10-01", s(account, "id"))),
                    purge_url: None,
                    billable: false,
                });
            }
        }
    }

    // Entra: the lab group, the lab's users, the VM's device.
    if let Ok(groups) = api.list(&format!("{GRAPH}/v1.0/groups?$filter=displayName eq '{}'&$select=id,displayName", quote(&lab.group_name()))).await {
        for g in groups {
            let gid = s(&g, "id");
            add(Leftover {
                kind: "Entra group".into(),
                name: s(&g, "displayName"),
                delete_url: Some(format!("{GRAPH}/v1.0/groups/{gid}")),
                purge_url: Some(format!("{GRAPH}/v1.0/directory/deletedItems/{gid}")),
                billable: false,
            });
        }
    }
    for persona in super::steps::PERSONAS {
        let upn = format!("{}@{}", persona.alias, lab.default_domain);
        if let Ok(Some(user)) = api.get_opt(&format!("{GRAPH}/v1.0/users/{upn}?$select=id,userPrincipalName,employeeType,assignedLicenses")).await {
            // Only users this lab marked as its own: never anyone else's account with the same name.
            if s(&user, "employeeType") == user_marker(id) {
                let uid = s(&user, "id");
                let licensed = user.get("assignedLicenses").and_then(Value::as_array).is_some_and(|l| !l.is_empty());
                add(Leftover {
                    kind: if licensed { "Entra user (holds a license)".into() } else { "Entra user".into() },
                    name: upn,
                    delete_url: Some(format!("{GRAPH}/v1.0/users/{uid}")),
                    purge_url: Some(format!("{GRAPH}/v1.0/directory/deletedItems/{uid}")),
                    billable: licensed,
                });
            }
        }
    }

    // Intune: the lab's scripts and policies, and the VM's device record.
    let prefix = format!("E7 Lab {id} ");
    if let Ok(scripts) = api.list(&format!("{GRAPH}/beta/deviceManagement/deviceManagementScripts?$select=id,displayName")).await {
        for x in scripts.iter().filter(|x| s(x, "displayName").starts_with(&prefix)) {
            add(Leftover {
                kind: "Intune platform script".into(),
                name: s(x, "displayName"),
                delete_url: Some(format!("{GRAPH}/beta/deviceManagement/deviceManagementScripts/{}", s(x, "id"))),
                purge_url: None,
                billable: false,
            });
        }
    }
    if let Ok(policies) = api.list(&format!("{GRAPH}/beta/deviceManagement/configurationPolicies?$select=id,name")).await {
        for p in policies.iter().filter(|p| s(p, "name").starts_with(&prefix)) {
            add(Leftover {
                kind: "Intune policy".into(),
                name: s(p, "name"),
                delete_url: Some(format!("{GRAPH}/beta/deviceManagement/configurationPolicies/{}", s(p, "id"))),
                purge_url: None,
                billable: false,
            });
        }
    }
    let vm = lab.vm_name();
    if let Ok(devices) = api.list(&format!("{GRAPH}/beta/deviceManagement/managedDevices?$filter=deviceName eq '{}'&$select=id,deviceName", quote(&vm))).await {
        for d in devices {
            add(Leftover {
                kind: "Intune device record".into(),
                name: s(&d, "deviceName"),
                delete_url: Some(format!("{GRAPH}/beta/deviceManagement/managedDevices/{}", s(&d, "id"))),
                purge_url: None,
                billable: false,
            });
        }
    }
    if let Ok(devices) = api.list(&format!("{GRAPH}/v1.0/devices?$filter=displayName eq '{}'&$select=id,displayName", quote(&vm))).await {
        for d in devices {
            add(Leftover {
                kind: "Entra device".into(),
                name: s(&d, "displayName"),
                delete_url: Some(format!("{GRAPH}/v1.0/devices/{}", s(&d, "id"))),
                purge_url: None,
                billable: false,
            });
        }
    }
    Ok(found)
}

/// After Dehydrate: what of the lab still costs money (Resource Graph,
/// licensed lab users, the deleted Foundry account aside). Being deleted does
/// not count. One line per item, or an empty list when nothing is left.
pub async fn still_billing(lab: &LabContext, api: &dyn Api, journal: &Journal) -> Result<Vec<String>, String> {
    Ok(find(lab, api, journal).await?.into_iter().filter(|l| l.billable).map(|l| format!("{} {}", l.kind, l.name)).collect())
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SweepReport {
    pub removed: Vec<String>,
    /// Name and why it stays (no permission, only the portal can, an error).
    pub left: Vec<(String, String)>,
}

/// Removes the leftovers it can; the rest is listed with why.
pub async fn remove<F: FnMut(String) + Send>(api: &dyn Api, leftovers: &[Leftover], mut notify: F) -> SweepReport {
    let mut report = SweepReport::default();
    for item in leftovers {
        let label = format!("{} {}", item.kind, item.name);
        let Some(url) = &item.delete_url else {
            report.left.push((label, "Only the portal can remove it: delete it there.".into()));
            continue;
        };
        notify(format!("Removing leftover {label}…"));
        match api.delete(url).await {
            Ok(()) => {
                if let Some(purge) = &item.purge_url {
                    // Best effort: the recycle bin empties itself after 30 days.
                    let _ = api.delete(purge).await;
                }
                report.removed.push(label);
            }
            Err(e) => report.left.push((label, e.to_string())),
        }
    }
    report
}
