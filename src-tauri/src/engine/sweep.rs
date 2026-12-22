//! Leftover sweep: finds what carries this lab's name or tag but is not in
//! the lab's record (left by a crashed or interrupted run, or from before a
//! journal was kept), so nothing keeps costing money or blocks a name.
//!
//! It only reads unless asked to remove, and it only ever deletes objects
//! named for this lab (rg-e7lab-<id> that also carries the tag e7lab=<id>,
//! LAB-E7-<id>, "E7 Lab <id> …", e7lab-<id>) or users the lab marked as its
//! own. A source it could not read is named, never taken as clean.

use super::journal::{Change, Journal};
use super::LabContext;
use crate::api::{Api, ApiError, Method, ARM, GRAPH};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashSet;

/// A lab user whose licenses all come from a group of the tenant.
pub const LICENSED_BY_GROUP: &str = "Entra user (license from a group)";
/// The lab's Front Door in a billing check. Save cost and Dehydrate remove it
/// (it is on the lab's record); the leftover search does not list it, so
/// Remove leftovers cannot.
pub const FRONT_DOOR: &str = "Azure Front Door";

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Leftover {
    /// What it is, in words ("Azure resource group", "Intune script").
    pub kind: String,
    pub name: String,
    /// Where the app deletes it; None when only the portal can (or when it
    /// is already being deleted).
    pub delete_url: Option<String>,
    /// Removes it from a recycle bin afterwards (Entra, Foundry).
    pub purge_url: Option<String>,
    /// Whether it can cost money while it exists.
    pub billable: bool,
    /// Part of the live lab made on another computer: kept, not a leftover
    /// to remove by hand (Hydrate takes it over, Dehydrate removes it).
    pub held: bool,
}

impl Leftover {
    /// Azure is deleting it already: nothing to remove, and nothing to do
    /// in the portal.
    pub fn being_deleted(&self) -> bool {
        self.delete_url.is_none() && self.kind.contains("being deleted")
    }

    /// Kind and name as one label. A name that already opens with its kind
    /// (Front Door's own label does) is not given it twice.
    pub fn label(&self) -> String {
        if self.name.starts_with(&self.kind) {
            self.name.clone()
        } else {
            format!("{} {}", self.kind, self.name)
        }
    }
}

/// What a search found, and the places it could not look.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Findings {
    pub leftovers: Vec<Leftover>,
    /// "Source: why" for every source that could not be read. Not empty
    /// means the answer is incomplete: never report it as clean.
    pub unchecked: Vec<String>,
    /// Found but not counted as the lab's: (label, "Left as is: …").
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<(String, String)>,
}

/// The users the lab creates carry this, so a sweep can tell them from
/// anyone else's accounts with the same name.
/// The lab group's description, set when the app creates it: a group with
/// the lab's name but not this description is someone else's.
pub fn group_marker(lab_id: &str) -> String {
    format!("E7 lab {lab_id} personas and devices. Managed by E7 Lab Hydrator.")
}

pub fn user_marker(lab_id: &str) -> String {
    format!("E7 Lab {lab_id}")
}

/// Journal output set while the undo of an entry has failed: that object is
/// still there and must be searched for, not trusted to the record.
pub fn undo_failed_key(entry_id: i64) -> String {
    format!("undoFailed:{entry_id}")
}

/// Compares URLs by path: no query, no trailing slash, any case, and the
/// same object whether Graph is addressed as v1.0 or beta.
pub fn key(url: &str) -> String {
    url.split('?')
        .next()
        .unwrap_or(url)
        .trim_end_matches('/')
        .to_ascii_lowercase()
        .replacen("graph.microsoft.com/beta/", "graph.microsoft.com/v/", 1)
        .replacen("graph.microsoft.com/v1.0/", "graph.microsoft.com/v/", 1)
}

/// What the lab's record still holds and is not known to have failed to
/// delete: those are Dehydrate's to remove, not leftovers.
struct Known {
    urls: HashSet<String>,
    /// Names covered by an open portal entry (the EDR policy made by hand).
    names: HashSet<String>,
    /// The lab is live: its group or VM is recorded and not failed. Device
    /// records then belong to the running lab.
    live_device: bool,
}

fn known(journal: &Journal, lab_id: &str) -> Result<Known, String> {
    let mut known = Known { urls: HashSet::new(), names: HashSet::new(), live_device: false };
    for entry in journal.open_entries(lab_id)? {
        if journal.output(lab_id, &undo_failed_key(entry.id))?.is_some() {
            continue;
        }
        match &entry.change {
            Change::Created { delete_url, .. } => {
                known.urls.insert(key(delete_url));
                if matches!(entry.step_id.as_str(), "lab-group" | "session-host" | "intune-enrollment") {
                    known.live_device = true;
                }
            }
            Change::Manual { .. } if entry.step_id == "mde-onboarding" => {
                known.names.insert(format!("E7 Lab {lab_id} EDR onboarding"));
            }
            _ => {}
        }
    }
    Ok(known)
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or_default().to_owned()
}

fn quote(value: &str) -> String {
    value.replace('\'', "''")
}

/// A listing that failed: nothing there (404), or a provider the
/// subscription never registered (409 MissingSubscriptionRegistration: it
/// can hold nothing), is an empty answer; anything else is a source that
/// could not be checked.
fn read<T: Default>(result: Result<T, ApiError>, source: &str, unchecked: &mut Vec<String>) -> T {
    match result {
        Ok(value) => value,
        Err(ApiError::NotFound(_)) => T::default(),
        Err(e) if e.to_string().contains("MissingSubscriptionRegistration") => T::default(),
        Err(e) => {
            unchecked.push(format!("{source}: {e}"));
            T::default()
        }
    }
}

/// Reads; never changes anything. Lists what the record does not cover.
pub async fn find(lab: &LabContext, api: &dyn Api, journal: &Journal) -> Result<Findings, String> {
    search(lab, api, journal, true).await
}

/// A managed certificate of the Juice Shop home (see `juice::certificate_body`).
fn home_certificate(row: &Value) -> bool {
    s(row, "type").eq_ignore_ascii_case("microsoft.app/managedenvironments/managedcertificates")
        && s(row, "resourceGroup").eq_ignore_ascii_case(super::juice::HOME_RG)
        && s(row, "id").to_ascii_lowercase().contains(&format!("/managedenvironments/{}/", super::juice::HOME_ENV.to_ascii_lowercase()))
}

async fn search(lab: &LabContext, api: &dyn Api, journal: &Journal, skip_known: bool) -> Result<Findings, String> {
    let known = if skip_known { known(journal, &lab.lab_id)? } else { Known { urls: HashSet::new(), names: HashSet::new(), live_device: false } };
    let mut found: Vec<Leftover> = Vec::new();
    let mut unchecked: Vec<String> = Vec::new();
    let id = &lab.lab_id;
    let rg = lab.resource_group();
    // The lab's own groups: the lab's, the Perception scenario's and the
    // Active Directory's.
    let scenario_rg = super::scenarios::rg_name(id);
    let identity_rg = super::identity::rg_name(id);
    let mut add = |item: Leftover| {
        let is_known = item.delete_url.as_deref().is_some_and(|u| known.urls.contains(&key(u))) || known.names.contains(&item.name);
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
                "resourcecontainers | where type =~ 'microsoft.resources/subscriptions/resourcegroups' and (name =~ '{rg}' or tags['e7lab'] =~ '{id}') | project id, name, type, resourceGroup = name, state = tostring(properties.provisioningState), lab = tostring(tags['e7lab']) \
                 | union (resources | where tags['e7lab'] =~ '{id}' or resourceGroup =~ '{rg}' | project id, name, type, resourceGroup, state = tostring(properties.provisioningState), lab = tostring(tags['e7lab'])) | limit 500",
                rg = quote(&rg),
                id = quote(id)
            )
        });
        match api.call(Method::Post, &format!("{ARM}/providers/Microsoft.ResourceGraph/resources?api-version=2022-10-01"), Some(query)).await {
            Ok(result) => {
                let rows = result.get("data").and_then(Value::as_array).cloned().unwrap_or_default();
                let is_group = |r: &Value| s(r, "type").eq_ignore_ascii_case("microsoft.resources/subscriptions/resourcegroups");
                let groups: Vec<String> = rows.iter().filter(|r| is_group(r)).map(|r| s(r, "name").to_ascii_lowercase()).collect();
                for row in &rows {
                    let kind = s(row, "type");
                    let deleting = s(row, "state").eq_ignore_ascii_case("deleting");
                    if is_group(row) {
                        // Deleted only when both the name and the tag say it is this lab's.
                        let name = s(row, "name");
                        let ours = [&rg, &scenario_rg, &identity_rg].iter().any(|g| name.eq_ignore_ascii_case(g)) && s(row, "lab").eq_ignore_ascii_case(id);
                        add(Leftover {
                            kind: if deleting {
                                "Azure resource group (being deleted)".into()
                            } else if ours {
                                "Azure resource group (and everything in it)".into()
                            } else {
                                "Azure resource group (named or tagged for the lab, not both: check it and delete it in the portal)".into()
                            },
                            name: s(row, "name"),
                            delete_url: (ours && !deleting).then(|| format!("{ARM}{}?api-version=2021-04-01", s(row, "id"))),
                            purge_url: None,
                            billable: !deleting,
                            held: false,
                        });
                    } else if home_certificate(row) {
                        // The Juice Shop home's certificate (tagged for the lab before
                        // 1.0.30): free, kept with the home so the custom domain keeps
                        // working, and removed with it. Not a lab's leftover.
                    } else if !groups.contains(&s(row, "resourceGroup").to_ascii_lowercase()) {
                        // Outside a lab group: listed, removed in the portal (each type has its own API version),
                        // except this lab's Juice Shop in the Juice Shop home, which the app removes.
                        let juice = kind.eq_ignore_ascii_case("microsoft.app/containerapps")
                            && (s(row, "name").eq_ignore_ascii_case(super::juice::APP_NAME) || s(row, "name").eq_ignore_ascii_case(super::juice_waf::APP_NAME))
                            && s(row, "resourceGroup").eq_ignore_ascii_case(super::juice::HOME_RG)
                            && s(row, "lab").eq_ignore_ascii_case(id);
                        add(Leftover {
                            kind: if deleting { format!("Azure resource ({kind}, being deleted)") } else { format!("Azure resource ({kind})") },
                            name: s(row, "name"),
                            delete_url: (juice && !deleting).then(|| format!("{ARM}{}?api-version=2024-03-01", s(row, "id"))),
                            purge_url: None,
                            billable: !deleting,
                            held: false,
                        });
                    }
                }
            }
            Err(e) => unchecked.push(format!("Azure resources: {e}")),
        }
        // A deleted Foundry account stays in the recycle bin and keeps its name.
        let deleted = read(
            api.list(&format!("{ARM}/subscriptions/{}/providers/Microsoft.CognitiveServices/deletedAccounts?api-version=2024-10-01", lab.subscription_id)).await,
            "Deleted Foundry accounts",
            &mut unchecked,
        );
        for account in deleted.iter().filter(|a| s(a, "name").to_ascii_lowercase().contains(&format!("e7lab-{}", id.to_ascii_lowercase()))) {
            // A purge cannot be undone, so only the lab's own account is
            // purged: its exact name, in the lab's resource group, and not
            // tagged for anything else. A look-alike is listed for the portal.
            let path = s(account, "id");
            let own = s(account, "name") == super::foundry::account_name(id, &lab.tenant_id)
                && path.to_ascii_lowercase().contains(&format!("/resourcegroups/rg-e7lab-{}/deletedaccounts/", id.to_ascii_lowercase()))
                && path.starts_with(&format!("/subscriptions/{}/", lab.subscription_id))
                && account.pointer("/tags/e7lab").and_then(Value::as_str).is_none_or(|tag| tag == id);
            add(Leftover {
                kind: if own { "Deleted Foundry account (recycle bin; purged so the name is free)".into() } else { "Deleted Foundry account (recycle bin; purge it in the portal if it is the lab's)".into() },
                name: s(account, "name"),
                delete_url: own.then(|| format!("{ARM}{path}?api-version=2024-10-01")),
                purge_url: None,
                billable: false,
                held: false,
            });
        }
    }

    // The tenant's diagnostic setting that streams Entra logs to the lab
    // workspace: named for the lab, outside any resource group.
    let diagnostics = format!("{ARM}/providers/microsoft.aadiam/diagnosticSettings/e7lab-{id}?api-version=2017-04-01");
    if read(api.get_opt(&diagnostics).await, "Entra diagnostic settings", &mut unchecked).is_some() {
        add(Leftover { kind: "Entra ID diagnostic setting".into(), name: format!("e7lab-{id}"), delete_url: Some(diagnostics), purge_url: None, billable: false, held: false });
    }

    // Entra: the lab group, the lab's users (and deleted ones still holding
    // their names), the VM's device.
    let groups = read(api.list(&format!("{GRAPH}/v1.0/groups?$filter=displayName eq '{}'&$select=id,displayName,description", quote(&lab.group_name()))).await, "Entra groups", &mut unchecked);
    for g in groups {
        let gid = s(&g, "id");
        if known.urls.contains(&key(&format!("{GRAPH}/v1.0/groups/{gid}"))) {
            continue; // On the record: Dehydrate removes it.
        }
        // Only a group the app marked when it made it is removed (and purged).
        let ours = s(&g, "description") == group_marker(id);
        add(Leftover {
            kind: if ours { "Entra group".into() } else { "Entra group (has the lab's name but not its marker: check it and delete it yourself)".into() },
            name: s(&g, "displayName"),
            delete_url: ours.then(|| format!("{GRAPH}/v1.0/groups/{gid}")),
            purge_url: ours.then(|| format!("{GRAPH}/v1.0/directory/deletedItems/{gid}")),
            billable: false,
            held: false,
        });
    }
    // The lab's personas keep the domain they were made in, which may no
    // longer be the tenant's default.
    let kept = journal.output(id, super::steps::PERSONA_DOMAIN)?;
    let mut domains = vec![lab.default_domain.clone()];
    domains.extend(kept.filter(|d| !d.is_empty() && !d.eq_ignore_ascii_case(&lab.default_domain)));
    let upns: Vec<String> = super::steps::PERSONAS.iter().flat_map(|p| domains.iter().map(|d| format!("{}@{d}", p.alias)).collect::<Vec<_>>()).collect();
    for upn in upns {
        let user = read(api.get_opt(&format!("{GRAPH}/v1.0/users/{upn}?$select=id,userPrincipalName,employeeType,assignedLicenses,licenseAssignmentStates")).await, &format!("Entra user {upn}"), &mut unchecked);
        if let Some(user) = user {
            // Only users this lab marked as its own: never anyone else's account with the same name.
            if s(&user, "employeeType") == user_marker(id) {
                let uid = s(&user, "id");
                let skus: Vec<String> = user.get("assignedLicenses").and_then(Value::as_array).into_iter().flatten().map(|l| s(l, "skuId")).collect();
                let licensed = !skus.is_empty();
                // Every license comes from a group: the seat is taken while the
                // user exists, but no license here is one to take back.
                let from_group = licensed && skus.iter().all(|sku| super::licenses::only_from_group(&user, sku));
                add(Leftover {
                    kind: if from_group { LICENSED_BY_GROUP.into() } else if licensed { "Entra user (holds a license)".into() } else { "Entra user".into() },
                    name: upn,
                    delete_url: Some(format!("{GRAPH}/v1.0/users/{uid}")),
                    purge_url: Some(format!("{GRAPH}/v1.0/directory/deletedItems/{uid}")),
                    billable: licensed,
                    held: false,
                });
            }
        }
    }
    // A soft-deleted user keeps its name for 30 days, so the next lab's
    // personas cannot be created: purge the ones this lab marked.
    let deleted_users = read(
        api.list(&format!("{GRAPH}/v1.0/directory/deletedItems/microsoft.graph.user?$select=id,userPrincipalName,employeeType")).await,
        "Deleted Entra users",
        &mut unchecked,
    );
    for user in deleted_users.iter().filter(|u| s(u, "employeeType") == user_marker(id)) {
        add(Leftover {
            kind: "Deleted Entra user (recycle bin; keeps the persona name taken)".into(),
            name: s(user, "userPrincipalName"),
            delete_url: Some(format!("{GRAPH}/v1.0/directory/deletedItems/{}", s(user, "id"))),
            purge_url: None,
            billable: false,
            held: false,
        });
    }

    // Intune: the lab's scripts and policies, and the VM's device record.
    let prefix = format!("E7 Lab {id} ");
    let scripts = read(api.list(&format!("{GRAPH}/beta/deviceManagement/deviceManagementScripts?$select=id,displayName")).await, "Intune scripts", &mut unchecked);
    for x in scripts.iter().filter(|x| s(x, "displayName").starts_with(&prefix)) {
        add(Leftover {
            kind: "Intune platform script".into(),
            name: s(x, "displayName"),
            delete_url: Some(format!("{GRAPH}/beta/deviceManagement/deviceManagementScripts/{}", s(x, "id"))),
            purge_url: None,
            billable: false,
            held: false,
        });
    }
    let policies = read(api.list(&format!("{GRAPH}/beta/deviceManagement/configurationPolicies?$select=id,name")).await, "Intune policies", &mut unchecked);
    for p in policies.iter().filter(|p| s(p, "name").starts_with(&prefix)) {
        add(Leftover {
            kind: "Intune policy".into(),
            name: s(p, "name"),
            delete_url: Some(format!("{GRAPH}/beta/deviceManagement/configurationPolicies/{}", s(p, "id"))),
            purge_url: None,
            billable: false,
            held: false,
        });
    }
    // While the lab's group or VM is recorded, the device records are the
    // running lab's, whatever URL they were recorded under.
    if !known.live_device {
        // A rebuilt VM may carry another name (base-2 to base-9, see
        // SessionHost::choose_vm_name): Entra is searched by the name's
        // start, and only those names count.
        let vm = lab.vm_name();
        let base: String = vm.chars().take(12).collect();
        let mut candidates = vec![vm.clone(), base.clone()];
        candidates.extend((2..=9).map(|n| format!("{base}-{n}")));
        let entra = read(api.list(&format!("{GRAPH}/v1.0/devices?$filter=startswith(displayName,'{}')&$select=id,displayName", quote(&base))).await, "Entra devices", &mut unchecked);
        let entra: Vec<Value> = entra.into_iter().filter(|d| candidates.contains(&s(d, "displayName"))).collect();
        let mut names = vec![vm.clone()];
        for d in &entra {
            let name = s(d, "displayName");
            if !names.contains(&name) {
                names.push(name);
            }
        }
        for name in &names {
            let devices = read(
                api.list(&format!("{GRAPH}/beta/deviceManagement/managedDevices?$filter=deviceName eq '{}'&$select=id,deviceName", quote(name))).await,
                "Intune devices",
                &mut unchecked,
            );
            for d in devices {
                add(Leftover {
                    kind: "Intune device record".into(),
                    name: s(&d, "deviceName"),
                    delete_url: Some(format!("{GRAPH}/beta/deviceManagement/managedDevices/{}", s(&d, "id"))),
                    purge_url: None,
                    billable: false,
                    held: false,
                });
            }
        }
        for d in entra {
            add(Leftover {
                kind: "Entra device".into(),
                name: s(&d, "displayName"),
                delete_url: Some(format!("{GRAPH}/v1.0/devices/{}", s(&d, "id"))),
                purge_url: None,
                billable: false,
                held: false,
            });
        }
    }
    Ok(Findings { leftovers: found, unchecked, notes: vec![] })
}

/// After Dehydrate or Save cost: what of the lab still costs money, read
/// from Azure and Entra (recorded or not; being deleted does not count),
/// plus Perception pay-as-you-go while it is enabled. `unchecked` names
/// what could not be read: then the answer is "could not check", not clean.
pub async fn still_billing(lab: &LabContext, api: &dyn Api, journal: &Journal) -> Result<Findings, String> {
    let all = search(lab, api, journal, false).await?;
    let mut leftovers: Vec<Leftover> = all.leftovers.into_iter().filter(|l| l.billable).collect();
    // Only a place that can hold something billable leaves the bill
    // unanswered: Azure resources and licensed persona users (Perception
    // below). Groups, policies, devices and the recycle bin cost nothing;
    // Dehydrate names those it could not search separately.
    let mut unchecked: Vec<String> = all.unchecked.into_iter().filter(|u| u.starts_with("Azure resources") || u.starts_with("Entra user ")).collect();
    let mut notes = vec![];
    match super::secops::perception_billing_at(api).await {
        Ok(Some((subscription, group))) => {
            let place = format!("subscription {subscription}, resource group {group}");
            // Perception is tenant-wide and may have been on before the lab:
            // it is the lab's only when billed to the lab's resource group or
            // the lab recorded turning it on.
            let ours = group.eq_ignore_ascii_case(&lab.resource_group())
                || journal.open_entries(&lab.lab_id)?.iter().any(|e| e.step_id == "perception");
            if ours {
                leftovers.push(Leftover {
                    kind: "Microsoft Perception pay-as-you-go (enabled; charges while agents run)".into(),
                    name: place,
                    delete_url: None,
                    purge_url: None,
                    billable: true,
                    held: false,
                });
            } else {
                notes.push((
                    "Microsoft Perception pay-as-you-go".into(),
                    format!("Left as is: it is turned on and billed to {place}, which is not this lab's, so it may serve more than the lab. If you turned it on for this lab, turn it off in the Defender portal (Perception > Settings); otherwise leave it."),
                ));
            }
        }
        Ok(None) => {}
        Err(e) => unchecked.push(format!("Perception billing: {e}")),
    }
    // A Defender plan the lab turned on for the whole subscription carries no
    // mark Azure can search for: the lab's record names it (also when made on
    // another computer: Save cost and Dehydrate read the lab's list first).
    for entry in journal.open_entries(&lab.lab_id)?.iter().filter(|e| e.step_id == super::scenarios::PLANS_STEP) {
        let Change::Patched { url, prior, label, .. } = &entry.change else { continue };
        let before = prior.pointer("/properties/pricingTier").and_then(Value::as_str).unwrap_or("Free");
        match api.get_opt(url).await {
            Ok(current) if super::scenarios::tier(&current) == "Standard" && before != "Standard" => leftovers.push(Leftover {
                kind: "Defender for Cloud plan".into(),
                name: label.clone(),
                delete_url: None,
                purge_url: None,
                billable: true,
                held: false,
            }),
            Ok(_) => {}
            Err(e) => unchecked.push(format!("{label}: {e}")),
        }
    }
    // Front Door lives in a resource group of its own, marked as the app's
    // but not as one lab's, so the search above does not see it. It bills
    // its base fee while it stays: the lab's while the lab's record holds it
    // (kept by your choice, or a delete that did not finish).
    if !lab.subscription_id.is_empty() {
        let label = super::juice_waf::home_label();
        let on_record = journal.open_entries(&lab.lab_id)?.iter().any(|e| e.step_id == super::juice_waf::HOME_STEP);
        let group = api.get_opt(&super::juice_waf::home_group_url(&lab.subscription_id)).await;
        let front_door = match group {
            Ok(Some(group)) if super::juice_waf::is_home_group(&group) && group.pointer("/properties/provisioningState").and_then(Value::as_str) != Some("Deleting") => {
                api.get_opt(&super::juice_waf::home_profile_url(&lab.subscription_id)).await.map(|profile| profile.is_some())
            }
            Ok(_) => Ok(false),
            Err(e) => Err(e),
        };
        match front_door {
            Ok(true) if on_record => leftovers.push(Leftover {
                kind: FRONT_DOOR.into(),
                name: label,
                delete_url: None,
                purge_url: None,
                billable: true,
                held: false,
            }),
            Ok(true) => notes.push((
                label,
                format!(
                    "Left as is: it is not on this lab's record (another lab's Juice Shop is behind it, or this lab's options leave Juice Shop behind Azure WAF out). Front Door bills its base fee while it stays; if no lab uses it, delete resource group {} in the Azure portal.",
                    super::juice_waf::RG
                ),
            )),
            Ok(false) => {}
            // Only a lab that has Front Door on record leaves the bill unanswered.
            Err(e) if on_record => unchecked.push(format!("Azure resources ({label}): {e}")),
            Err(_) => {}
        }
    }
    Ok(Findings { leftovers, unchecked, notes })
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SweepReport {
    pub removed: Vec<String>,
    /// Name and why it stays (no permission, only the portal can, an error).
    pub left: Vec<(String, String)>,
    /// Name and what to do: Azure is deleting it already, or has not finished
    /// the delete this removal started. Nothing failed.
    pub deleting: Vec<(String, String)>,
}

/// Removes the leftovers it can, the way Dehydrate does: an Azure delete
/// counts only once Azure answers 404, and a recycle-bin purge is retried
/// until it takes. The rest is listed with why.
/// `again`: the button (or command) that runs this again, named in a failure.
/// `lab_id`: the lab whose objects these are; another computer taking it
/// over stops the removal, as it stops Dehydrate.
pub async fn remove<F: FnMut(String) + Send>(api: &dyn Api, lab_id: &str, leftovers: &[Leftover], again: &str, mut notify: F) -> SweepReport {
    let mut report = SweepReport::default();
    let mut halted: Option<String> = None;
    // The network or the sign-in was lost (not a stop the user asked for).
    let mut lost = false;
    // Long Azure deletes run on while the rest goes; all are waited for
    // together at the end, with a line each minute.
    let mut deleting: Vec<(String, String)> = vec![];
    for item in leftovers {
        let label = item.label();
        if halted.is_none() {
            halted = super::halt_reason(lab_id, None);
        }
        if let Some(why) = &halted {
            report.left.push((label, format!("Not tried: {why}. {again} once that is fixed.")));
            continue;
        }
        let Some(url) = &item.delete_url else {
            if item.being_deleted() {
                // Nothing to remove and nothing that failed: Azure is at it.
                report.deleting.push((label, super::leftover_still_deleting(again)));
                continue;
            }
            let why = if item.held {
                "Kept: part of the lab made on another computer. Hydrate here takes it over; Dehydrate removes the whole lab. Do not delete it in a portal."
            } else {
                "Not removed by the app: it is not marked as this lab's, or only the portal can remove it. Check it and delete it there if it is the lab's."
            };
            report.left.push((label, why.into()));
            continue;
        };
        // Azure Resource Graph lags behind Azure: what was deleted a moment
        // ago (by this Dehydrate) can still be listed. Gone already is not
        // removed again, nor counted as removed twice.
        if url.starts_with(ARM) && matches!(api.get_opt(url).await, Ok(None)) {
            continue;
        }
        notify(format!("Removing leftover {label}…"));
        match super::remove_object(api, url, item.purge_url.as_deref()).await {
            Ok(None) => report.removed.push(label),
            Ok(Some(address)) => deleting.push((label, address)),
            Err(e) => {
                // Each further delete would wait and fail the same way.
                if super::access_lost(&e) {
                    halted = Some(format!("the network or your sign-in was lost ({})", super::readable_message(&e).trim_end_matches('.')));
                    lost = true;
                }
                report.left.push((label, super::cleanup_reason(&e, again)));
            }
        }
    }
    // With access lost there is nothing to wait for: every read would fail
    // for 25 minutes. What Azure took is said as not read, not as still
    // being deleted.
    let settled = if lost {
        super::undo::Settled { unread: deleting.into_iter().map(|(label, _)| (label, super::undo::leftover_unread(None, again))).collect(), ..Default::default() }
    } else {
        super::wait_for_leftovers(api, lab_id, deleting, again, &mut notify).await
    };
    report.removed.extend(settled.gone);
    report.left.extend(settled.stopped);
    report.left.extend(settled.unread);
    report.deleting.extend(settled.deleting);
    report
}
