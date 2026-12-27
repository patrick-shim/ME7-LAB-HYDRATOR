//! Leftover sweep: finds what carries this lab's name or tag but is not in
//! the lab's record (left by a crashed or interrupted run, or from before a
//! journal was kept), so nothing keeps costing money or blocks a name.
//!
//! It only reads unless asked to remove, and it only ever deletes objects
//! named for this lab (rg-me7lab-<id> that also carries the tag me7lab=<id>,
//! LAB-ME7-<id>, "ME7 Lab <id> …", me7lab-<id>) or users the lab marked as its
//! own. A source it could not read is named, never taken as clean.

use super::answers::field;
use super::journal::{Change, Journal};
use super::juice::Home;
use super::juice_waf::FrontDoor;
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

/// The lab group's description, set when the app creates it: a group with
/// the lab's name but not this description is someone else's.
pub fn group_marker(lab_id: &str) -> String {
    super::naming::named(lab_id, format!("ME7 lab {lab_id} personas and devices. Managed by Microsoft ME7 Lab Hydrator."))
}

/// The users the lab creates carry this, so a sweep can tell them from
/// anyone else's accounts with the same name.
pub fn user_marker(lab_id: &str) -> String {
    super::naming::named(lab_id, format!("ME7 Lab {lab_id}"))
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
#[derive(Default)]
struct Known {
    urls: HashSet<String>,
    /// Names covered by an open portal entry (the EDR policy made by hand).
    names: HashSet<String>,
    /// The lab is live: its group or VM is recorded and not failed. Device
    /// records then belong to the running lab.
    live_device: bool,
}

fn known(journal: &Journal, lab_id: &str) -> Result<Known, String> {
    let mut known = Known::default();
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
                known.names.insert(super::steps::edr_policy_name(lab_id));
            }
            _ => {}
        }
    }
    Ok(known)
}

fn quote(value: &str) -> String {
    value.replace('\'', "''")
}

/// Reads; never changes anything. Lists what the record does not cover.
pub async fn find(lab: &LabContext, api: &dyn Api, journal: &Journal) -> Result<Findings, String> {
    search(lab, api, journal, true).await
}

/// A managed certificate of a Juice Shop home (see `Home::certificate_body`).
fn home_certificate(homes: &[Home], row: &Value) -> bool {
    field(row, "type").eq_ignore_ascii_case("microsoft.app/managedenvironments/managedcertificates")
        && homes.iter().any(|home| {
            field(row, "resourceGroup").eq_ignore_ascii_case(&home.group()) && field(row, "id").to_ascii_lowercase().contains(&format!("/managedenvironments/{}/", home.environment()))
        })
}

/// A search for what the lab left: a place that could not be read is named
/// in `unchecked`, never taken as empty.
struct Search<'a> {
    lab: &'a LabContext,
    api: &'a dyn Api,
    known: Known,
    found: Vec<Leftover>,
    unchecked: Vec<String>,
}

async fn search(lab: &LabContext, api: &dyn Api, journal: &Journal, skip_known: bool) -> Result<Findings, String> {
    let known = if skip_known { known(journal, &lab.lab_id)? } else { Known::default() };
    let mut search = Search { lab, api, known, found: vec![], unchecked: vec![] };
    if !lab.subscription_id.is_empty() {
        search.azure().await;
        search.deleted_foundry_accounts().await;
    }
    search.entra_diagnostics().await;
    search.entra_groups().await;
    // The lab's personas keep the domain they were made in, which may no
    // longer be the tenant's default.
    let kept = journal.output(&lab.lab_id, super::steps::PERSONA_DOMAIN)?;
    let mut domains = vec![lab.default_domain.clone()];
    domains.extend(kept.filter(|d| !d.is_empty() && !d.eq_ignore_ascii_case(&lab.default_domain)));
    search.personas(&domains).await;
    search.deleted_personas().await;
    search.intune().await;
    // While the lab's group or VM is recorded, the device records are the
    // running lab's, whatever URL they were recorded under.
    if !search.known.live_device {
        search.devices().await;
        // The servers' too, each once its resource group is off the record.
        // One Dehydrate could not delete stays on it: they may run.
        let entries = journal.open_entries(&lab.lab_id)?;
        let gone = |group: String| {
            let group = key(&group);
            !entries.iter().any(|entry| matches!(&entry.change, Change::Created { delete_url, .. } | Change::Pending { delete_url, .. } if key(delete_url) == group))
        };
        let mut servers = vec![];
        if gone(super::identity::group_url(&lab.subscription_id, &lab.lab_id)) {
            servers.extend([super::identity::Role::Dc, super::identity::Role::Ws].map(|role| super::identity::computer_name(&lab.lab_id, role)));
        }
        if gone(super::scenarios::group_url(&lab.subscription_id, &lab.lab_id)) {
            servers.push(super::scenarios::computer_name(&lab.lab_id));
        }
        if !servers.is_empty() {
            search.server_devices(&servers).await;
        }
    }
    Ok(Findings { leftovers: search.found, unchecked: search.unchecked, notes: vec![] })
}

impl Search<'_> {
    /// Adds what was found, unless the lab's record covers it.
    fn add(&mut self, item: Leftover) {
        let is_known = item.delete_url.as_deref().is_some_and(|u| self.known.urls.contains(&key(u))) || self.known.names.contains(&item.name);
        if !is_known && !self.found.contains(&item) {
            self.found.push(item);
        }
    }

    /// A listing that failed: nothing there (404), or a provider the
    /// subscription never registered (409 MissingSubscriptionRegistration: it
    /// can hold nothing), is an empty answer; anything else is a source that
    /// could not be checked.
    fn read<T: Default>(&mut self, result: Result<T, ApiError>, source: &str) -> T {
        match result {
            Ok(value) => value,
            Err(ApiError::NotFound(_)) => T::default(),
            Err(e) if e.to_string().contains("MissingSubscriptionRegistration") => T::default(),
            Err(e) => {
                self.unchecked.push(format!("{source}: {e}"));
                T::default()
            }
        }
    }

    /// The lab's resource groups (deleting one removes everything in it), and
    /// anything tagged for the lab elsewhere.
    async fn azure(&mut self) {
        let id = self.lab.lab_id.as_str();
        let rg = self.lab.resource_group();
        let query = json!({
            "subscriptions": [self.lab.subscription_id],
            "query": format!(
                "resourcecontainers | where type =~ 'microsoft.resources/subscriptions/resourcegroups' and (name =~ '{rg}' or tags['{tag}'] =~ '{id}') | project id, name, type, resourceGroup = name, state = tostring(properties.provisioningState), lab = tostring(tags['{tag}']) \
                 | union (resources | where tags['{tag}'] =~ '{id}' or resourceGroup =~ '{rg}' | project id, name, type, resourceGroup, state = tostring(properties.provisioningState), lab = tostring(tags['{tag}'])) | limit 500",
                rg = quote(&rg),
                id = quote(id),
                tag = super::naming::tag(id)
            )
        });
        let answer = match self.api.call(Method::Post, &format!("{ARM}/providers/Microsoft.ResourceGraph/resources?api-version=2022-10-01"), Some(query)).await {
            Ok(answer) => answer,
            Err(e) => return self.unchecked.push(format!("Azure resources: {e}")),
        };
        let Some(rows) = answer.get("data").and_then(Value::as_array) else {
            return self.unchecked.push("Azure resources: Azure Resource Graph's answer held no list.".into());
        };
        let (groups, resources): (Vec<&Value>, Vec<&Value>) = rows.iter().partition(|r| field(r, "type").eq_ignore_ascii_case("microsoft.resources/subscriptions/resourcegroups"));
        // Azure's own group for the network of DVWA and WebGoat belongs to
        // their environment: it is no leftover while their group is on record.
        let apps_on_record = self.known.urls.contains(&key(&super::targets::group_url(&self.lab.subscription_id, id)));
        for group in &groups {
            if !(apps_on_record && field(group, "name").eq_ignore_ascii_case(&super::targets::infrastructure_group(id))) {
                self.azure_group(group);
            }
        }
        let homes = Home::open_to(&self.lab.lab_id, &self.lab.subscription_id);
        for resource in resources {
            // What is in a listed group goes with it. The Juice Shop home's
            // certificate (tagged for the lab before 1.0.30) is free and stays
            // with the home, so the custom domain keeps working.
            let in_group = groups.iter().any(|g| field(g, "name").eq_ignore_ascii_case(&field(resource, "resourceGroup")));
            if !in_group && !home_certificate(&homes, resource) {
                self.azure_resource(resource);
            }
        }
    }

    fn azure_group(&mut self, row: &Value) {
        let id = self.lab.lab_id.as_str();
        // The lab's own groups: the lab's, the Perception scenario's, the
        // Active Directory's, and the one of DVWA and WebGoat with the one
        // Azure makes for its network. Deleted only when both the name and
        // the tag say it is this lab's.
        let own = [self.lab.resource_group(), super::scenarios::rg_name(id), super::identity::rg_name(id), super::targets::rg_name(id), super::targets::infrastructure_group(id)];
        let name = field(row, "name");
        let ours = own.iter().any(|g| name.eq_ignore_ascii_case(g)) && field(row, "lab").eq_ignore_ascii_case(id);
        let deleting = field(row, "state").eq_ignore_ascii_case("deleting");
        self.add(Leftover {
            kind: if deleting {
                "Azure resource group (being deleted)".into()
            } else if ours {
                "Azure resource group (and everything in it)".into()
            } else {
                "Azure resource group (named or tagged for the lab, not both: check it and delete it in the portal)".into()
            },
            name,
            delete_url: (ours && !deleting).then(|| format!("{ARM}{}?api-version=2021-04-01", field(row, "id"))),
            purge_url: None,
            billable: !deleting,
            held: false,
        });
    }

    /// A resource outside a lab group: listed, removed in the portal (each
    /// type has its own API version), except this lab's Juice Shop in the
    /// Juice Shop home, which the app removes.
    fn azure_resource(&mut self, row: &Value) {
        let (kind, name) = (field(row, "type"), field(row, "name"));
        let deleting = field(row, "state").eq_ignore_ascii_case("deleting");
        let juice = kind.eq_ignore_ascii_case("microsoft.app/containerapps")
            && Home::open_to(&self.lab.lab_id, &self.lab.subscription_id).iter().any(|home| {
                field(row, "resourceGroup").eq_ignore_ascii_case(&home.group()) && [home.app(), home.waf_app()].iter().any(|app| name.eq_ignore_ascii_case(app))
            })
            && field(row, "lab").eq_ignore_ascii_case(&self.lab.lab_id);
        self.add(Leftover {
            kind: if deleting { format!("Azure resource ({kind}, being deleted)") } else { format!("Azure resource ({kind})") },
            name,
            delete_url: (juice && !deleting).then(|| format!("{ARM}{}?api-version=2024-03-01", field(row, "id"))),
            purge_url: None,
            billable: !deleting,
            held: false,
        });
    }

    /// A deleted Foundry account stays in the recycle bin and keeps its name.
    async fn deleted_foundry_accounts(&mut self) {
        let id = self.lab.lab_id.as_str();
        let deleted = self.read(
            self.api.list(&format!("{ARM}/subscriptions/{}/providers/Microsoft.CognitiveServices/deletedAccounts?api-version=2024-10-01", self.lab.subscription_id)).await,
            "Deleted Foundry accounts",
        );
        for account in deleted.iter().filter(|a| field(a, "name").to_ascii_lowercase().contains(&super::naming::named(id, format!("me7lab-{}", id.to_ascii_lowercase())))) {
            // A purge cannot be undone, so only the lab's own account is
            // purged: its exact name, in the lab's resource group, and not
            // tagged for anything else. A look-alike is listed for the portal.
            let path = field(account, "id");
            let own = field(account, "name") == super::foundry::account_name(id, &self.lab.tenant_id)
                && path.to_ascii_lowercase().contains(&format!("/resourcegroups/{}/deletedaccounts/", self.lab.resource_group().to_ascii_lowercase()))
                && path.starts_with(&format!("/subscriptions/{}/", self.lab.subscription_id))
                && ["", id].contains(&super::naming::lab_of(account));
            self.add(Leftover {
                kind: if own { "Deleted Foundry account (recycle bin; purged so the name is free)".into() } else { "Deleted Foundry account (recycle bin; purge it in the portal if it is the lab's)".into() },
                name: field(account, "name"),
                delete_url: own.then(|| format!("{ARM}{path}?api-version=2024-10-01")),
                purge_url: None,
                billable: false,
                held: false,
            });
        }
    }

    /// The tenant's diagnostic setting that streams Entra logs to the lab
    /// workspace: named for the lab, outside any resource group.
    async fn entra_diagnostics(&mut self) {
        let id = self.lab.lab_id.as_str();
        let name = super::naming::named(id, format!("me7lab-{id}"));
        let diagnostics = format!("{ARM}/providers/microsoft.aadiam/diagnosticSettings/{name}?api-version=2017-04-01");
        if self.read(self.api.get_opt(&diagnostics).await, "Entra diagnostic settings").is_some() {
            self.add(Leftover { kind: "Entra ID diagnostic setting".into(), name, delete_url: Some(diagnostics), purge_url: None, billable: false, held: false });
        }
    }

    /// Groups with the lab's name.
    async fn entra_groups(&mut self) {
        let id = self.lab.lab_id.as_str();
        let groups = self.read(self.api.list(&format!("{GRAPH}/v1.0/groups?$filter=displayName eq '{}'&$select=id,displayName,description", quote(&self.lab.group_name()))).await, "Entra groups");
        for g in groups {
            let gid = field(&g, "id");
            if self.known.urls.contains(&key(&format!("{GRAPH}/v1.0/groups/{gid}"))) {
                continue; // On the record: Dehydrate removes it.
            }
            // Only a group the app marked when it made it is removed (and purged).
            let ours = field(&g, "description") == group_marker(id);
            self.add(Leftover {
                kind: if ours { "Entra group".into() } else { "Entra group (has the lab's name but not its marker: check it and delete it yourself)".into() },
                name: field(&g, "displayName"),
                delete_url: ours.then(|| format!("{GRAPH}/v1.0/groups/{gid}")),
                purge_url: ours.then(|| format!("{GRAPH}/v1.0/directory/deletedItems/{gid}")),
                billable: false,
                held: false,
            });
        }
    }

    /// The lab's users, in the domains they may have been made in.
    async fn personas(&mut self, domains: &[String]) {
        let id = self.lab.lab_id.as_str();
        let upns: Vec<String> = super::steps::PERSONAS.iter().flat_map(|p| domains.iter().map(|d| format!("{}@{d}", p.alias)).collect::<Vec<_>>()).collect();
        for upn in upns {
            let user = self.read(self.api.get_opt(&format!("{GRAPH}/v1.0/users/{upn}?$select=id,userPrincipalName,employeeType,assignedLicenses,licenseAssignmentStates")).await, &format!("Entra user {upn}"));
            if let Some(user) = user {
                // Only users this lab marked as its own: never anyone else's account with the same name.
                if field(&user, "employeeType") == user_marker(id) {
                    let uid = field(&user, "id");
                    let skus: Vec<String> = user.get("assignedLicenses").and_then(Value::as_array).into_iter().flatten().map(|l| field(l, "skuId")).collect();
                    let licensed = !skus.is_empty();
                    // Every license comes from a group: the seat is taken while the
                    // user exists, but no license here is one to take back.
                    let from_group = licensed && skus.iter().all(|sku| super::licenses::only_from_group(&user, sku));
                    self.add(Leftover {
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
    }

    /// A soft-deleted user keeps its name for 30 days, so the next lab's
    /// personas cannot be created: the ones this lab marked are purged.
    async fn deleted_personas(&mut self) {
        let id = self.lab.lab_id.as_str();
        let deleted_users = self.read(
            self.api.list(&format!("{GRAPH}/v1.0/directory/deletedItems/microsoft.graph.user?$select=id,userPrincipalName,employeeType")).await,
            "Deleted Entra users",
        );
        for user in deleted_users.iter().filter(|u| field(u, "employeeType") == user_marker(id)) {
            self.add(Leftover {
                kind: "Deleted Entra user (recycle bin; keeps the persona name taken)".into(),
                name: field(user, "userPrincipalName"),
                delete_url: Some(format!("{GRAPH}/v1.0/directory/deletedItems/{}", field(user, "id"))),
                purge_url: None,
                billable: false,
                held: false,
            });
        }
    }

    /// The lab's scripts and policies.
    async fn intune(&mut self) {
        let id = self.lab.lab_id.as_str();
        let prefix = super::naming::named(id, format!("ME7 Lab {id} "));
        let scripts = self.read(self.api.list(&format!("{GRAPH}/beta/deviceManagement/deviceManagementScripts?$select=id,displayName")).await, "Intune scripts");
        for x in scripts.iter().filter(|x| field(x, "displayName").starts_with(&prefix)) {
            self.add(Leftover {
                kind: "Intune platform script".into(),
                name: field(x, "displayName"),
                delete_url: Some(format!("{GRAPH}/beta/deviceManagement/deviceManagementScripts/{}", field(x, "id"))),
                purge_url: None,
                billable: false,
                held: false,
            });
        }
        let policies = self.read(self.api.list(&format!("{GRAPH}/beta/deviceManagement/configurationPolicies?$select=id,name")).await, "Intune policies");
        for p in policies.iter().filter(|p| field(p, "name").starts_with(&prefix)) {
            self.add(Leftover {
                kind: "Intune policy".into(),
                name: field(p, "name"),
                delete_url: Some(format!("{GRAPH}/beta/deviceManagement/configurationPolicies/{}", field(p, "id"))),
                purge_url: None,
                billable: false,
                held: false,
            });
        }
    }

    /// The device records of the lab's VM.
    async fn devices(&mut self) {
        // A rebuilt VM may carry another name (base-2 to base-9, see
        // SessionHost::choose_vm_name): Entra is searched by the name's
        // start, and only those names count.
        let vm = self.lab.vm_name();
        let base = super::vm_name_base(&self.lab.lab_id);
        let mut candidates = vec![vm.clone(), base.clone()];
        candidates.extend((2..=9).map(|n| format!("{base}-{n}")));
        let entra = self.read(self.api.list(&format!("{GRAPH}/v1.0/devices?$filter=startswith(displayName,'{}')&$select=id,displayName", quote(&base))).await, "Entra devices");
        let entra: Vec<Value> = entra.into_iter().filter(|d| candidates.contains(&field(d, "displayName"))).collect();
        let mut names = vec![vm.clone()];
        for d in &entra {
            let name = field(d, "displayName");
            if !names.contains(&name) {
                names.push(name);
            }
        }
        for name in &names {
            let devices = self.read(
                self.api.list(&format!("{GRAPH}/v1.0/deviceManagement/managedDevices?$filter=deviceName eq '{}'&$select=id,deviceName", quote(name))).await,
                "Intune devices",
            );
            for d in devices {
                self.add(Leftover {
                    kind: "Intune device record".into(),
                    name: field(&d, "deviceName"),
                    delete_url: Some(format!("{GRAPH}/v1.0/deviceManagement/managedDevices/{}", field(&d, "id"))),
                    purge_url: None,
                    billable: false,
                    held: false,
                });
            }
        }
        for d in &entra {
            self.entra_device(d);
        }
    }

    /// The Entra records Defender for Endpoint gives the lab's servers: the
    /// Active Directory servers and the scenario's web server.
    async fn server_devices(&mut self, names: &[String]) {
        let filter = names.iter().map(|name| format!("displayName eq '{}'", quote(name))).collect::<Vec<_>>().join(" or ");
        let found = self.read(self.api.list(&format!("{GRAPH}/v1.0/devices?$filter={filter}&$select=id,displayName")).await, "Entra devices");
        for d in found.iter().filter(|d| names.iter().any(|name| name.eq_ignore_ascii_case(&field(d, "displayName")))) {
            self.entra_device(d);
        }
    }

    fn entra_device(&mut self, device: &Value) {
        self.add(Leftover {
            kind: "Entra device".into(),
            name: field(device, "displayName"),
            delete_url: Some(format!("{GRAPH}/v1.0/devices/{}", field(device, "id"))),
            purge_url: None,
            billable: false,
            held: false,
        });
    }
}

/// After Dehydrate or Save cost: what of the lab still costs money, read
/// from Azure and Entra (recorded or not; being deleted does not count),
/// plus Perception pay-as-you-go while it is enabled. `unchecked` names
/// what could not be read: then the answer is "could not check", not clean.
pub async fn still_billing(lab: &LabContext, api: &dyn Api, journal: &Journal) -> Result<Findings, String> {
    let all = search(lab, api, journal, false).await?;
    let mut leftovers = vec![];
    for item in all.leftovers.into_iter().filter(|l| l.billable) {
        // Azure Resource Graph lags behind Azure: what was deleted a moment
        // ago can still be listed. Azure itself says whether it is there.
        let gone = match item.delete_url.as_deref().filter(|url| url.starts_with(ARM)) {
            Some(url) => api.get_opt(url).await.is_ok_and(|found| found.is_none_or(|f| super::undo::is_deleting(&f))),
            None => false,
        };
        if !gone {
            leftovers.push(item);
        }
    }
    // Only a place that can hold something billable leaves the bill
    // unanswered: Azure resources and licensed persona users (Perception
    // below). Groups, policies, devices and the recycle bin cost nothing;
    // Dehydrate names those it could not search separately.
    let unchecked: Vec<String> = all.unchecked.into_iter().filter(|u| u.starts_with("Azure resources") || u.starts_with("Entra user ")).collect();
    let mut bill = Findings { leftovers, unchecked, notes: vec![] };
    perception_bill(lab, api, journal, &mut bill).await?;
    defender_plans_bill(api, journal, &lab.lab_id, &mut bill).await?;
    front_door_bill(lab, api, journal, &mut bill).await?;
    // A zone that could not be read is no reason to doubt the rest: it
    // costs cents, and the next check names it.
    for zone in super::targets::zones_there(api, lab).await.unwrap_or_default() {
        bill.notes.push((zone, super::targets::ZONE_STAYS.into()));
    }
    Ok(bill)
}

/// Perception is tenant-wide and may have been on before the lab: it is the
/// lab's only when billed to the lab's resource group or the lab recorded
/// turning it on.
async fn perception_bill(lab: &LabContext, api: &dyn Api, journal: &Journal, bill: &mut Findings) -> Result<(), String> {
    match super::secops::perception_billing_at(api).await {
        Ok(Some((subscription, group))) => {
            let place = format!("subscription {subscription}, resource group {group}");
            let ours = group.eq_ignore_ascii_case(&lab.resource_group())
                || journal.open_entries(&lab.lab_id)?.iter().any(|e| e.step_id == "perception");
            if ours {
                bill.leftovers.push(Leftover {
                    kind: "Microsoft Perception pay-as-you-go (enabled; charges while agents run)".into(),
                    name: place,
                    delete_url: None,
                    purge_url: None,
                    billable: true,
                    held: false,
                });
            } else {
                bill.notes.push((
                    "Microsoft Perception pay-as-you-go".into(),
                    format!("Left as is: it is turned on and billed to {place}, which is not this lab's, so it may serve more than the lab. If you turned it on for this lab, turn it off in the Defender portal (Perception > Settings); otherwise leave it."),
                ));
            }
        }
        Ok(None) => {}
        Err(e) => bill.unchecked.push(format!("Perception billing: {e}")),
    }
    Ok(())
}

/// A Defender plan the lab turned on for the whole subscription carries no
/// mark Azure can search for: the lab's record names it (also when made on
/// another computer: Save cost and Dehydrate read the lab's list first).
async fn defender_plans_bill(api: &dyn Api, journal: &Journal, lab_id: &str, bill: &mut Findings) -> Result<(), String> {
    for entry in journal.open_entries(lab_id)?.iter().filter(|e| e.step_id == super::scenarios::PLANS_STEP) {
        let Change::Patched { url, prior, label, .. } = &entry.change else { continue };
        let before = prior.pointer("/properties/pricingTier").and_then(Value::as_str).unwrap_or("Free");
        match api.get_opt(url).await {
            Ok(current) if super::scenarios::tier(&current) == "Standard" && before != "Standard" => bill.leftovers.push(Leftover {
                kind: "Defender for Cloud plan".into(),
                name: label.clone(),
                delete_url: None,
                purge_url: None,
                billable: true,
                held: false,
            }),
            Ok(_) => {}
            Err(e) => bill.unchecked.push(format!("{label}: {e}")),
        }
    }
    Ok(())
}

/// Front Door lives in a resource group of its own, marked as the app's but
/// not as one lab's, so the search does not see it. It bills its base fee
/// while it stays: the lab's while the lab's record holds it (kept by your
/// choice, or a delete that did not finish).
async fn front_door_bill(lab: &LabContext, api: &dyn Api, journal: &Journal, bill: &mut Findings) -> Result<(), String> {
    // Where the record has it: a kept one stays behind when the lab moves
    // to another subscription, which may then have one of its own.
    let mut recorded: Vec<String> = vec![];
    for entry in journal.open_entries(&lab.lab_id)?.iter().filter(|e| e.step_id == super::juice_waf::HOME_STEP) {
        let subscription = super::tenant_wide::subscription_of(entry).unwrap_or_else(|| lab.subscription_id.clone());
        if !recorded.iter().any(|s| s.eq_ignore_ascii_case(&subscription)) {
            recorded.push(subscription);
        }
    }
    let on_record = !recorded.is_empty();
    let subscriptions = if on_record { recorded } else { vec![lab.subscription_id.clone()] };
    for door in subscriptions.iter().filter(|s| !s.is_empty()).flat_map(|subscription| FrontDoor::open_to(&lab.lab_id, subscription)) {
        let label = door.label();
        match front_door_in(api, &door).await {
            Ok(true) if on_record => bill.leftovers.push(Leftover {
                kind: FRONT_DOOR.into(),
                name: label,
                delete_url: None,
                purge_url: None,
                billable: true,
                held: false,
            }),
            Ok(true) => bill.notes.push((
                label,
                format!(
                    "Left as is: it is not on this lab's record (another lab's Juice Shop is behind it, or this lab's options leave Juice Shop behind Azure WAF out). Front Door bills its base fee while it stays; if no lab uses it, delete resource group {} in the Azure portal.",
                    door.group()
                ),
            )),
            Ok(false) => {}
            // Only a lab that has Front Door on record leaves the bill unanswered.
            Err(e) if on_record => bill.unchecked.push(format!("Azure resources ({label}): {e}")),
            Err(_) => {}
        }
    }
    Ok(())
}

/// Whether one of the app's Front Doors is there, and not being deleted.
async fn front_door_in(api: &dyn Api, door: &FrontDoor) -> Result<bool, ApiError> {
    match api.get_opt(&door.group_url()).await? {
        Some(group) if super::juice_waf::is_home_group(&group) && !super::undo::is_deleting(&group) => Ok(api.get_opt(&door.profile_url()).await?.is_some()),
        _ => Ok(false),
    }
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
    // With access lost, what Azure took is said as not read, not as still
    // being deleted.
    let settled = super::wait_for_leftovers(api, lab_id, deleting, again, lost, &mut notify).await;
    report.removed.extend(settled.gone);
    report.left.extend(settled.stopped);
    report.left.extend(settled.unread);
    report.deleting.extend(settled.deleting);
    report
}
