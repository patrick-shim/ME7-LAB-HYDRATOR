//! The grants this lab made that carry no mark Microsoft can search for:
//! your directory roles (PIM) and the Microsoft Graph permissions and Entra
//! roles of Perception's agents. The lab keeps a short list of them in the
//! tenant, on its group. Another computer reads that list before Dehydrate
//! and records the ones that still exist and are of a kind the lab gives, so
//! it can offer to undo them too. The list is a pointer, never proof: each
//! grant is checked before it is recorded.

use super::errors::{closed, readable_message};
use super::journal::{Change, Entry, Journal, GRANTS_TO_CHECK};
use super::licenses::{self, Lender};
use super::perception::{self, Grant, Holder};
use super::{scenarios, steps, LabContext, StepCtx};
use crate::api::{Api, ApiError, GRAPH, Method};
use serde_json::{json, Value};
use std::collections::HashMap;

/// A second extension on the lab group, apart from the run mark, so the run
/// mark's refreshes never overwrite it.
pub const EXTENSION: &str = "com.e7labhydrator.grants";

/// Microsoft keeps at most 2 KB in one extension; the list stays below it.
const MAX_LEN: usize = 1800;

/// Kept with the grants to check when the list itself could not be read.
const LIST_UNREAD: &str = "list-unread";

fn s(value: &Value, key: &str) -> String {
    value.get(key).and_then(Value::as_str).unwrap_or_default().to_owned()
}

/// The list entry for a recorded change, if it is a grant without a mark:
/// `o:<role>:<principal>` for your directory role, `a:<id>` for an agent's
/// Graph permission, `d:<id>` for an agent's Entra role, `l:<user>:<sku>`
/// for a license borrowed from a sample user, `p:<plan>:<tier>:<subscription>`
/// for a Defender plan the lab turned on (with the tier it had before).
pub fn key_of(entry: &Entry) -> Option<String> {
    match (&entry.change, entry.step_id.as_str()) {
        (Change::Patched { .. }, "licenses") => licenses::borrowed(entry).map(|(user, sku)| format!("l:{user}:{sku}")),
        (Change::Patched { url, prior, .. }, scenarios::PLANS_STEP) => {
            let (subscription, plan) = scenarios::plan_of(url)?;
            let tier = prior.pointer("/properties/pricingTier").and_then(Value::as_str)?;
            (is_id(&subscription) && is_id(tier)).then(|| format!("p:{plan}:{tier}:{subscription}"))
        }
        (Change::RoleAssigned { principal_id, role_definition_id, .. }, "operator-roles") => Some(format!("o:{role_definition_id}:{principal_id}")),
        (Change::Created { delete_url, .. }, "perception-agents") => {
            let path = delete_url.strip_prefix(&format!("{GRAPH}/v1.0/"))?;
            if let Some(rest) = path.strip_prefix("servicePrincipals/") {
                let (principal, id) = rest.split_once("/appRoleAssignments/")?;
                (!principal.is_empty() && !id.is_empty() && !id.contains('/')).then(|| format!("a:{id}"))
            } else {
                let id = path.strip_prefix("roleManagement/directory/roleAssignments/")?;
                (!id.is_empty() && !id.contains('/')).then(|| format!("d:{id}"))
            }
        }
        _ => None,
    }
}

fn extension_url(group: &str) -> String {
    format!("{GRAPH}/v1.0/groups/{group}/extensions/{EXTENSION}")
}

/// The lab group's id: recorded here, else found by its name and this lab's marker.
async fn group(lab_id: &str, api: &dyn Api, journal: &Journal) -> Result<Option<String>, String> {
    match crate::tenantlab::group_of(api, lab_id, journal.output(lab_id, "groupId")?).await {
        Ok(group) => Ok(group),
        Err(ApiError::NotFound(_)) => Ok(None),
        Err(e) => Err(format!("Could not find the lab group: {e}")),
    }
}

async fn read(api: &dyn Api, group: &str) -> Result<Vec<String>, String> {
    Ok(read_list(api, group).await?.unwrap_or_default())
}

/// The list, or nothing when the group has no list yet (a new or rebuilt group).
async fn read_list(api: &dyn Api, group: &str) -> Result<Option<Vec<String>>, String> {
    let found = api.get_opt(&extension_url(group)).await.map_err(|e| format!("Could not read the lab's list of grants: {e}"))?;
    Ok(found.map(|e| s(&e, "made").split_whitespace().map(str::to_owned).collect()))
}

/// The keys that fit in one extension, in order, and how many did not.
fn fit(keys: &[String]) -> (String, usize) {
    let mut made = String::new();
    let mut dropped = 0;
    for key in keys {
        let extra = if made.is_empty() { key.len() } else { key.len() + 1 };
        if made.len() + extra > MAX_LEN {
            dropped += 1;
            continue;
        }
        if !made.is_empty() {
            made.push(' ');
        }
        made.push_str(key);
    }
    (made, dropped)
}

/// Puts the grants on this computer's record on the list in the tenant: at
/// the start of every run and at the end of every Hydrate. This computer's
/// grants come first; the others stay after them, also those this computer
/// undid: an entry may name the same role for the same holder given again
/// on another computer since, and Dehydrate checks each one anyway. Returns
/// a note when some did not fit.
pub async fn remember(lab_id: &str, api: &dyn Api, journal: &Journal) -> Result<Option<String>, String> {
    let mine: Vec<String> = journal.open_entries(lab_id)?.iter().filter_map(key_of).collect();
    if mine.is_empty() {
        return Ok(None);
    }
    let Some(group) = group(lab_id, api, journal).await? else { return Ok(None) };
    let existing = read_list(api, &group).await?;
    let exists = existing.is_some();
    let listed = existing.unwrap_or_default();
    let mut list: Vec<String> = Vec::new();
    for key in mine.iter().chain(listed.iter()) {
        if !list.contains(key) {
            list.push(key.clone());
        }
    }
    if list == listed {
        return Ok(None);
    }
    let (made, dropped) = fit(&list);
    let body = json!({ "@odata.type": "microsoft.graph.openTypeExtension", "extensionName": EXTENSION, "made": made });
    let create = format!("{GRAPH}/v1.0/groups/{group}/extensions");
    // A rebuilt group has no list yet: make it, rather than change one that is not there.
    let result = if exists { api.call(Method::Patch, &extension_url(&group), Some(body.clone())).await } else { api.call(Method::Post, &create, Some(body.clone())).await };
    match result {
        Ok(_) => Ok(()),
        Err(ApiError::NotFound(_)) if exists => api.call(Method::Post, &create, Some(body)).await.map(|_| ()).map_err(|e| e.to_string()),
        Err(e) => Err(e.to_string()),
    }
    .map_err(|e| format!("Could not keep the lab's list of grants in the tenant: {e}"))?;
    Ok((dropped > 0).then(|| format!("{dropped} grant(s) did not fit on the lab's list in the tenant: only Dehydrate on the computer that gave them offers to undo them.")))
}

/// Takes `keys` off the lab's list in the tenant: Save cost put them back,
/// and the group (with the list) stays for the next Hydrate, so a later run
/// on another computer must not undo a setting someone made since.
pub async fn forget(lab_id: &str, api: &dyn Api, journal: &Journal, keys: &[String]) -> Result<(), String> {
    if keys.is_empty() {
        return Ok(());
    }
    let Some(group) = group(lab_id, api, journal).await? else { return Ok(()) };
    let Some(listed) = read_list(api, &group).await? else { return Ok(()) };
    let kept: Vec<String> = listed.iter().filter(|k| !keys.contains(k)).cloned().collect();
    if kept.len() == listed.len() {
        return Ok(());
    }
    let body = json!({ "@odata.type": "microsoft.graph.openTypeExtension", "extensionName": EXTENSION, "made": kept.join(" ") });
    api.call(Method::Patch, &extension_url(&group), Some(body)).await.map(|_| ()).map_err(|e| format!("Could not update the lab's list of grants in the tenant: {e}"))
}

/// One thing that could not be checked, as sentences of their own: what it
/// is (`what`, a whole sentence), then Microsoft's answer as the user should
/// read it, without the request's path. The window has a text for each.
pub(super) fn unread(what: &str, error: &impl std::fmt::Display) -> String {
    format!("{what} {}", closed(&readable_message(&error.to_string())))
}

/// The lab group's lookup, or the read of its list, that failed, said like
/// every other thing a cleanup could not check: what it is as a sentence of
/// its own, then Microsoft's answer. `group` and `read_list` put their own
/// words and a colon before that answer, as a step's message has it; those
/// words are only searched for here. Any other failure stays as it is.
fn list_unread(error: String) -> String {
    for (said, what) in [(r"Could not find the lab group: ", "Could not check the lab group."), (r"Could not read the lab's list of grants: ", "Could not check the lab's list of grants.")] {
        if let Some(why) = error.strip_prefix(said) {
            return unread(what, &why);
        }
    }
    error
}

/// What reading the list found: how many grants were recorded here, and
/// those that could not be checked (and why), a sentence or more each.
#[derive(Debug, Default)]
pub struct Adopted {
    pub count: usize,
    pub unchecked: Vec<String>,
}

/// An id as Microsoft writes them: safe to put in an address or a filter.
fn is_id(value: &str) -> bool {
    !value.is_empty() && value.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Records the grants on the tenant's list that still exist, are of a kind
/// this lab gives, and are not yet recorded here. A key that cannot be
/// checked is reported and the rest go on. Keys whose check failed (a
/// refused or failed read) are kept on this computer and checked again by
/// the next Dehydrate, also once the lab group, and its list, are gone. So
/// is the fact that the list itself could not be read.
pub async fn adopt(lab: &LabContext, api: &dyn Api, journal: &Journal) -> Result<Adopted, String> {
    let saved: Vec<String> = journal.output(&lab.lab_id, GRANTS_TO_CHECK)?.map(|v| v.split_whitespace().map(str::to_owned).collect()).unwrap_or_default();
    let unread = saved.iter().any(|k| k == LIST_UNREAD);
    let (group_found, listed) = match group(&lab.lab_id, api, journal).await {
        Ok(Some(group)) => (true, read(api, &group).await),
        Ok(None) => (false, Ok(vec![])),
        Err(e) => (false, Err(e)),
    };
    let listed = match listed {
        Ok(listed) => listed,
        // Dehydrate goes on and removes the lab group, and the list with it:
        // this computer remembers that the list was never read.
        Err(e) => {
            let mut keep = saved.clone();
            if !unread {
                keep.push(LIST_UNREAD.into());
            }
            journal.set_output(&lab.lab_id, GRANTS_TO_CHECK, &keep.join(" "))?;
            return Err(list_unread(e));
        }
    };
    let mut adopting = Adopting { lab, api, journal, found: Adopted::default(), retry: vec![] };
    // The list was not read before the lab group went, and with the group gone
    // it never can be: say so each time, until a new build of the lab makes
    // the group again and its list is read.
    if unread && !group_found {
        adopting.found.unchecked.push(format!("{} {}", "Could not check the lab's list of grants: it could not be read before Dehydrate removed the lab group.", "Every Dehydrate on this computer says so until you build this lab again."));
        adopting.retry.push(LIST_UNREAD.into());
    }
    let known: Vec<String> = journal.open_entries(&lab.lab_id)?.iter().filter_map(key_of).collect();
    let mut list: Vec<String> = Vec::new();
    for key in listed.into_iter().chain(saved.iter().cloned()) {
        if !known.contains(&key) && !list.contains(&key) {
            list.push(key);
        }
    }
    let list: Vec<String> = list.into_iter().filter(|k| k != LIST_UNREAD).collect();
    adopting.check(&list).await?;
    let Adopting { found, retry, .. } = adopting;
    if retry.is_empty() {
        if !saved.is_empty() {
            journal.delete_output(&lab.lab_id, GRANTS_TO_CHECK)?;
        }
    } else {
        journal.set_output(&lab.lab_id, GRANTS_TO_CHECK, &retry.join(" "))?;
    }
    Ok(found)
}

/// Checks grants on the lab's list that this computer has no record of.
struct Adopting<'a> {
    lab: &'a LabContext,
    api: &'a dyn Api,
    journal: &'a Journal,
    found: Adopted,
    /// The keys to check again on the next run.
    retry: Vec<String>,
}

impl Adopting<'_> {
    async fn check(&mut self, list: &[String]) -> Result<(), String> {
        self.operator_roles(list).await?;
        self.borrowed_licenses(list).await?;
        self.defender_plans(list).await?;
        self.agent_grants(list).await
    }

    /// Admin roles the lab gave the admin who ran it.
    async fn operator_roles(&mut self, list: &[String]) -> Result<(), String> {
        let mut me: Option<String> = None;
        for key in list.iter().filter(|k| k.starts_with("o:")) {
            // Both parts go into Graph addresses: anything but two ids is not the lab's.
            let Some((role, principal)) = key[2..].split_once(':').filter(|(r, p)| is_id(r) && is_id(p)) else { continue };
            match operator_role(self.lab, self.api, role, principal).await {
                Ok(Check::Lab(name)) => {
                    let ctx = StepCtx { lab: self.lab, api: self.api, journal: self.journal, step_id: "operator-roles" };
                    if me.is_none() {
                        me = steps::operator_id(&ctx).await.ok();
                    }
                    let label = if me.as_deref() == Some(principal) { format!("{name} for you (operator)") } else { format!("{name} for {} (the admin who ran the lab)", display_name(self.api, principal).await) };
                    ctx.note(format!("{label} was given by this lab on another computer: recorded here too."));
                    self.journal.record(&self.lab.lab_id, "operator-roles", &Change::RoleAssigned { label, principal_id: principal.to_owned(), role_definition_id: role.to_owned() })?;
                    self.found.count += 1;
                }
                Ok(Check::NotLab) => {}
                Ok(Check::CannotTell(why)) => self.found.unchecked.push(why),
                Err(e) => {
                    self.found.unchecked.push(unread("Could not check a directory role of the admin who ran the lab.", &e));
                    self.retry.push(key.clone());
                }
            }
        }
        Ok(())
    }

    /// A license borrowed on another computer, not given back yet: the user
    /// still lacks it. Recorded here so this Dehydrate gives it back.
    async fn borrowed_licenses(&mut self, list: &[String]) -> Result<(), String> {
        let mut name: Option<String> = None;
        for key in list.iter().filter(|k| k.starts_with("l:")) {
            let Some((user, sku)) = key[2..].split_once(':').filter(|(u, k)| is_id(u) && is_id(k)) else { continue };
            match self.api.get_opt(&format!("{GRAPH}/v1.0/users/{user}?$select=id,displayName,userPrincipalName,assignedLicenses")).await {
                Ok(Some(found_user)) if !licenses::holds(&found_user, sku) => {
                    if name.is_none() {
                        name = Some(licenses::name_of(self.api, sku).await);
                    }
                    let lender = Lender { id: user.to_owned(), display_name: s(&found_user, "displayName"), upn: s(&found_user, "userPrincipalName"), enabled: true, disabled_plans: vec![] };
                    let change = licenses::borrow_change(&lender, sku, name.as_deref().unwrap_or_default());
                    crate::engine::activity::note(&self.lab.lab_id, "licenses", &format!("{} was borrowed by this lab on another computer: recorded here too, so Dehydrate gives it back.", change.label()));
                    self.journal.record(&self.lab.lab_id, "licenses", &change)?;
                    self.found.count += 1;
                }
                // Given back already, or the user is gone.
                Ok(_) => {}
                Err(e) => {
                    self.found.unchecked.push(unread("Could not check a license this lab borrowed from a sample user.", &e));
                    self.retry.push(key.clone());
                }
            }
        }
        Ok(())
    }

    /// A Defender plan turned on for a subscription on another computer and
    /// still on: recorded here so Save cost and Dehydrate put its tier back.
    async fn defender_plans(&mut self, list: &[String]) -> Result<(), String> {
        for key in list.iter().filter(|k| k.starts_with("p:")) {
            let mut parts = key[2..].splitn(3, ':');
            let (Some(plan), Some(prior), Some(subscription)) = (parts.next(), parts.next(), parts.next()) else { continue };
            if !is_id(plan) || !is_id(prior) || !is_id(subscription) || prior == "Standard" {
                continue;
            }
            let Some(change) = scenarios::plan_change(subscription, plan, prior) else { continue };
            let url = scenarios::plan_url(subscription, plan);
            if self.journal.open_entries(&self.lab.lab_id)?.iter().any(|e| matches!(&e.change, Change::Patched { url: recorded, .. } if *recorded == url)) {
                continue;
            }
            match self.api.get_opt(&url).await {
                Ok(current) if scenarios::tier(&current) == "Standard" => {
                    crate::engine::activity::note(&self.lab.lab_id, scenarios::PLANS_STEP, &format!("{} was turned on by this lab on another computer: recorded here too, so Save cost and Dehydrate turn it off again.", change.label()));
                    self.journal.record(&self.lab.lab_id, scenarios::PLANS_STEP, &change)?;
                    self.found.count += 1;
                }
                // Back to its tier already.
                Ok(_) => {}
                Err(e) => {
                    self.found.unchecked.push(unread(&format!("Could not check {}.", change.label()), &e));
                    self.retry.push(key.clone());
                }
            }
        }
        Ok(())
    }

    /// Permissions and roles of Perception's agents.
    async fn agent_grants(&mut self, list: &[String]) -> Result<(), String> {
        let agent_keys: Vec<&String> = list.iter().filter(|k| k.starts_with("a:") || k.starts_with("d:")).collect();
        if agent_keys.is_empty() {
            return Ok(());
        }
        // Only grants held by Perception's agents, of the kinds the lab gives them.
        let agents = match perception::agents(self.api).await {
            Ok(agents) => agents,
            Err(e) => {
                self.found.unchecked.push(unread(&format!("Could not check {} grant(s) of Perception's agents.", agent_keys.len()), &e));
                self.retry.extend(agent_keys.into_iter().cloned());
                return Ok(());
            }
        };
        let mut failed_kinds: Vec<&str> = Vec::new();
        let graph = if agent_keys.iter().any(|k| k.starts_with("a:")) {
            match perception::graph_app(self.api).await {
                Ok(graph) => Some(graph),
                Err(e) => {
                    self.found.unchecked.push(unread("Could not check the Microsoft Graph permissions of Perception's agents.", &e));
                    failed_kinds.push("a:");
                    None
                }
            }
        } else {
            None
        };
        let ctx = StepCtx { lab: self.lab, api: self.api, journal: self.journal, step_id: "perception-agents" };
        // Each holder's grants are read once, whatever the number of grants checked.
        let mut app_roles: HashMap<String, Option<Vec<Value>>> = HashMap::new();
        let mut directory: HashMap<String, Option<Vec<Value>>> = HashMap::new();
        let mut matched: Vec<String> = Vec::new();
        for agent in &agents {
            for (holder, grant) in perception::extra_grants(agent.agent) {
                let holder_id = match holder {
                    Holder::Identity => agent.identity.id.clone(),
                    Holder::User => match &agent.user {
                        Some(user) => user.id.clone(),
                        None => continue,
                    },
                };
                let (kind, url, held) = match grant {
                    Grant::GraphPermission(_) => ("a:", format!("{GRAPH}/v1.0/servicePrincipals/{holder_id}/appRoleAssignments"), &mut app_roles),
                    Grant::Directory { .. } => ("d:", format!("{GRAPH}/v1.0/roleManagement/directory/roleAssignments?$filter=principalId%20eq%20'{holder_id}'"), &mut directory),
                    Grant::Azure { .. } | Grant::Workspace { .. } => continue,
                };
                if !agent_keys.iter().any(|k| k.starts_with(kind)) {
                    continue;
                }
                if !held.contains_key(&holder_id) {
                    let read = match self.api.list(&url).await {
                        Ok(list) => Some(list),
                        Err(ApiError::NotFound(_)) => Some(vec![]),
                        Err(e) => {
                            // Each kind as a whole text: the window has one for each.
                            let what = if kind == "a:" { format!("Could not check the permissions of Perception's {}.", agent.agent) } else { format!("Could not check the Entra roles of Perception's {}.", agent.agent) };
                            self.found.unchecked.push(unread(&what, &e));
                            failed_kinds.push(kind);
                            None
                        }
                    };
                    held.insert(holder_id.clone(), read);
                }
                let Some(Some(assignments)) = held.get(&holder_id) else { continue };
                let (wanted, prefix) = match grant {
                    Grant::GraphPermission(permission) => {
                        let Some((graph_id, roles)) = &graph else { continue };
                        let Some(app_role) = roles.iter().find(|(name, _)| name == permission).map(|(_, id)| id.clone()) else { continue };
                        (assignments.iter().filter(|a| s(a, "appRoleId") == app_role && s(a, "resourceId") == *graph_id).collect::<Vec<_>>(), format!("{GRAPH}/v1.0/servicePrincipals/{holder_id}/appRoleAssignments/"))
                    }
                    Grant::Directory { role, .. } => (assignments.iter().filter(|a| s(a, "roleDefinitionId") == role).collect(), format!("{GRAPH}/v1.0/roleManagement/directory/roleAssignments/")),
                    Grant::Azure { .. } | Grant::Workspace { .. } => continue,
                };
                for a in wanted {
                    let id = s(a, "id");
                    let key = format!("{kind}{id}");
                    if !agent_keys.iter().any(|k| **k == key) {
                        continue;
                    }
                    matched.push(key);
                    let url = format!("{prefix}{id}");
                    if !ctx.recorded(&url)? {
                        ctx.adopt(&perception::grant_label(agent.agent, holder, &grant), &url, None)?;
                        self.found.count += 1;
                    }
                }
            }
        }
        // A key of a kind whose read failed may be one of those not read: check it again later.
        self.retry.extend(agent_keys.into_iter().filter(|k| failed_kinds.iter().any(|kind| k.starts_with(kind)) && !matched.contains(k)).cloned());
        Ok(())
    }
}

/// Whether a directory role on the list is the lab's.
enum Check {
    Lab(String),
    NotLab,
    /// It may be the lab's, but Microsoft no longer says who gave it.
    CannotTell(String),
}

/// One of the operator roles the lab gives, still active for `principal`
/// and given by this lab (its PIM request carries the lab's note).
async fn operator_role(lab: &LabContext, api: &dyn Api, role: &str, principal: &str) -> Result<Check, String> {
    let Some(definition) = api.get_opt(&format!("{GRAPH}/v1.0/roleManagement/directory/roleDefinitions/{role}?$select=displayName")).await.map_err(|e| e.to_string())? else {
        return Ok(Check::NotLab);
    };
    let name = s(&definition, "displayName");
    if !steps::OPERATOR_ROLES.contains(&name.as_str()) {
        return Ok(Check::NotLab);
    }
    let note = steps::operator_justification(&lab.lab_id);
    let mut unknown = false;
    for request in given_by(api, principal, role).await? {
        match request {
            Some(justification) if justification == note => return Ok(Check::Lab(name)),
            Some(_) => {}
            None => unknown = true,
        }
    }
    Ok(if unknown {
        Check::CannotTell(format!(
            "{} {}",
            format_args!("Could not check {name} for {}: Microsoft no longer keeps the request that gave it, so it cannot be told apart from one someone else gave.", display_name(api, principal).await),
            "Remove it in Entra if you do not need it."
        ))
    } else {
        Check::NotLab
    })
}

/// The note of each active assignment of `role` to `principal`: None where
/// its request (PIM's record of who gave it, and why) is no longer kept.
pub(super) async fn given_by(api: &dyn Api, principal: &str, role: &str) -> Result<Vec<Option<String>>, String> {
    let schedules = api
        .list(&format!("{GRAPH}/v1.0/roleManagement/directory/roleAssignmentSchedules?$filter=principalId%20eq%20'{principal}'%20and%20roleDefinitionId%20eq%20'{role}'"))
        .await
        .map_err(|e| e.to_string())?;
    let mut notes = Vec::new();
    for schedule in &schedules {
        let request = s(schedule, "createdUsing");
        if request.is_empty() || !is_id(&request) {
            notes.push(None);
            continue;
        }
        let made = api.get_opt(&format!("{GRAPH}/v1.0/roleManagement/directory/roleAssignmentScheduleRequests/{request}")).await.map_err(|e| e.to_string())?;
        notes.push(made.map(|r| s(&r, "justification")));
    }
    Ok(notes)
}

async fn display_name(api: &dyn Api, principal: &str) -> String {
    api.get_opt(&format!("{GRAPH}/v1.0/directoryObjects/{principal}"))
        .await
        .ok()
        .flatten()
        .map(|d| match s(&d, "userPrincipalName") {
            upn if upn.is_empty() => s(&d, "displayName"),
            upn => upn,
        })
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| principal.to_owned())
}
