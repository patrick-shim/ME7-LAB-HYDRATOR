//! The grants this lab made that carry no mark Microsoft can search for:
//! your directory roles (PIM) and the Microsoft Graph permissions and Entra
//! roles of Perception's agents. The lab keeps a short list of them in the
//! tenant, on its group. Another computer reads that list before Dehydrate
//! and records the ones that still exist and are of a kind the lab gives, so
//! it can offer to undo them too. The list is a pointer, never proof: each
//! grant is checked before it is recorded.

use super::journal::{Change, Entry, Journal};
use super::perception::{self, Grant, Holder};
use super::{steps, sweep, LabContext, StepCtx};
use crate::api::{Api, ApiError, GRAPH, Method};
use serde_json::{json, Value};

/// A second extension on the lab group, apart from the run mark, so the run
/// mark's refreshes never overwrite it.
pub const EXTENSION: &str = "com.e7labhydrator.grants";

/// Microsoft keeps at most 2 KB in one extension; the list stays below it.
const MAX_LEN: usize = 1800;

fn s(value: &Value, key: &str) -> String {
    value.get(key).and_then(Value::as_str).unwrap_or_default().to_owned()
}

/// The list entry for a recorded change, if it is a grant without a mark:
/// `o:<role>:<principal>` for your directory role, `a:<id>` for an agent's
/// Graph permission, `d:<id>` for an agent's Entra role.
pub fn key_of(entry: &Entry) -> Option<String> {
    match (&entry.change, entry.step_id.as_str()) {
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
    if let Some(id) = journal.output(lab_id, "groupId")? {
        return Ok(Some(id));
    }
    let url = format!("{GRAPH}/v1.0/groups?$filter=displayName%20eq%20'LAB-E7-{lab_id}'&$select=id,description");
    match api.list(&url).await {
        Ok(groups) => Ok(groups.iter().find(|g| s(g, "description") == sweep::group_marker(lab_id)).map(|g| s(g, "id"))),
        Err(ApiError::NotFound(_)) => Ok(None),
        Err(e) => Err(format!("Could not find the lab group: {e}")),
    }
}

async fn read(api: &dyn Api, group: &str) -> Result<Vec<String>, String> {
    let found = api.get_opt(&extension_url(group)).await.map_err(|e| format!("Could not read the lab's list of grants: {e}"))?;
    Ok(found.map(|e| s(&e, "made").split_whitespace().map(str::to_owned).collect()).unwrap_or_default())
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
/// grants come first; the others stay after them, except those this
/// computer has undone. Returns a note when some did not fit.
pub async fn remember(lab_id: &str, api: &dyn Api, journal: &Journal) -> Result<Option<String>, String> {
    let mine: Vec<String> = journal.open_entries(lab_id)?.iter().filter_map(key_of).collect();
    let undone: Vec<String> = journal.undone_entries(lab_id)?.iter().filter_map(key_of).collect();
    if mine.is_empty() && undone.is_empty() {
        return Ok(None);
    }
    let Some(group) = group(lab_id, api, journal).await? else { return Ok(None) };
    let listed = read(api, &group).await?;
    let mut list: Vec<String> = Vec::new();
    for key in mine.iter().chain(listed.iter().filter(|k| !undone.contains(k))) {
        if !list.contains(key) {
            list.push(key.clone());
        }
    }
    if list == listed {
        return Ok(None);
    }
    let (made, dropped) = fit(&list);
    let body = json!({ "@odata.type": "microsoft.graph.openTypeExtension", "extensionName": EXTENSION, "made": made });
    match api.call(Method::Patch, &extension_url(&group), Some(body.clone())).await {
        Ok(_) => Ok(()),
        Err(ApiError::NotFound(_)) => api.call(Method::Post, &format!("{GRAPH}/v1.0/groups/{group}/extensions"), Some(body)).await.map(|_| ()).map_err(|e| e.to_string()),
        Err(e) => Err(e.to_string()),
    }
    .map_err(|e| format!("Could not keep the lab's list of grants in the tenant: {e}"))?;
    Ok((dropped > 0).then(|| format!("{dropped} grant(s) did not fit on the lab's list in the tenant: Dehydrate on another computer will not offer them. Dehydrate on this computer removes them.")))
}

/// What reading the list found: how many grants were recorded here, and
/// those that could not be checked (and why).
#[derive(Debug, Default)]
pub struct Adopted {
    pub count: usize,
    pub unchecked: Vec<String>,
}

/// Records the grants on the tenant's list that still exist, are of a kind
/// this lab gives, and are not yet recorded here. A key that cannot be
/// checked is reported and the rest go on.
pub async fn adopt(lab: &LabContext, api: &dyn Api, journal: &Journal) -> Result<Adopted, String> {
    let Some(group) = group(&lab.lab_id, api, journal).await? else { return Ok(Adopted::default()) };
    let known: Vec<String> = journal.open_entries(&lab.lab_id)?.iter().filter_map(key_of).collect();
    let list: Vec<String> = read(api, &group).await?.into_iter().filter(|k| !known.contains(k)).collect();
    let mut found = Adopted::default();
    if list.is_empty() {
        return Ok(found);
    }
    let mut me: Option<String> = None;
    for key in list.iter().filter_map(|k| k.strip_prefix("o:")) {
        let Some((role, principal)) = key.split_once(':') else { continue };
        match operator_role(lab, api, role, principal).await {
            Ok(Some(name)) => {
                let ctx = StepCtx { lab, api, journal, step_id: "operator-roles" };
                if me.is_none() {
                    me = steps::operator_id(&ctx).await.ok();
                }
                let label = if me.as_deref() == Some(principal) { format!("{name} for you (operator)") } else { format!("{name} for {} (the admin who ran the lab)", display_name(api, principal).await) };
                ctx.note(format!("{label} was given by this lab on another computer: recorded here too."));
                journal.record(&lab.lab_id, "operator-roles", &Change::RoleAssigned { label, principal_id: principal.to_owned(), role_definition_id: role.to_owned() })?;
                found.count += 1;
            }
            Ok(None) => {}
            Err(e) => found.unchecked.push(format!("a directory role of the admin who ran the lab: {e}")),
        }
    }
    let agent_keys: Vec<&String> = list.iter().filter(|k| k.starts_with("a:") || k.starts_with("d:")).collect();
    if agent_keys.is_empty() {
        return Ok(found);
    }
    // Only grants held by Perception's agents, of the kinds the lab gives them.
    let agents = match perception::agents(api).await {
        Ok(agents) => agents,
        Err(e) => {
            found.unchecked.push(format!("{} grant(s) of Perception's agents: {e}", agent_keys.len()));
            return Ok(found);
        }
    };
    let graph = if agent_keys.iter().any(|k| k.starts_with("a:")) {
        match perception::graph_app(api).await {
            Ok(graph) => Some(graph),
            Err(e) => {
                found.unchecked.push(format!("the Microsoft Graph permissions of Perception's agents: {e}"));
                None
            }
        }
    } else {
        None
    };
    let ctx = StepCtx { lab, api, journal, step_id: "perception-agents" };
    for agent in &agents {
        for (holder, grant) in perception::extra_grants(agent.agent) {
            let holder_id = match holder {
                Holder::Identity => agent.identity.id.clone(),
                Holder::User => match &agent.user {
                    Some(user) => user.id.clone(),
                    None => continue,
                },
            };
            match grant {
                Grant::GraphPermission(permission) => {
                    let Some((graph_id, roles)) = &graph else { continue };
                    let Some(app_role) = roles.iter().find(|(name, _)| name == permission).map(|(_, id)| id.clone()) else { continue };
                    let assignments = match api.list(&format!("{GRAPH}/v1.0/servicePrincipals/{holder_id}/appRoleAssignments")).await {
                        Ok(list) => list,
                        Err(ApiError::NotFound(_)) => continue,
                        Err(e) => {
                            found.unchecked.push(format!("the permissions of Perception's {}: {e}", agent.agent));
                            continue;
                        }
                    };
                    for a in assignments.iter().filter(|a| s(a, "appRoleId") == app_role && s(a, "resourceId") == *graph_id) {
                        let id = s(a, "id");
                        if !agent_keys.iter().any(|k| **k == format!("a:{id}")) {
                            continue;
                        }
                        let url = format!("{GRAPH}/v1.0/servicePrincipals/{holder_id}/appRoleAssignments/{id}");
                        if !ctx.recorded(&url)? {
                            ctx.adopt(&format!("{} for Perception's {}", grant.name(), agent.agent), &url, None)?;
                            found.count += 1;
                        }
                    }
                }
                Grant::Directory { role, .. } => {
                    let assignments = match api.list(&format!("{GRAPH}/v1.0/roleManagement/directory/roleAssignments?$filter=principalId%20eq%20'{holder_id}'")).await {
                        Ok(list) => list,
                        Err(ApiError::NotFound(_)) => continue,
                        Err(e) => {
                            found.unchecked.push(format!("the Entra roles of Perception's {}: {e}", agent.agent));
                            continue;
                        }
                    };
                    for a in assignments.iter().filter(|a| s(a, "roleDefinitionId") == role) {
                        let id = s(a, "id");
                        if !agent_keys.iter().any(|k| **k == format!("d:{id}")) {
                            continue;
                        }
                        let url = format!("{GRAPH}/v1.0/roleManagement/directory/roleAssignments/{id}");
                        if !ctx.recorded(&url)? {
                            ctx.adopt(&format!("{} for Perception's {}", grant.name(), agent.agent), &url, None)?;
                            found.count += 1;
                        }
                    }
                }
                Grant::Azure { .. } => {}
            }
        }
    }
    Ok(found)
}

/// One of the operator roles the lab gives, still active for `principal`
/// and given by this lab (its PIM request carries the lab's note). Returns
/// the role's name, or None when it is not the lab's.
async fn operator_role(lab: &LabContext, api: &dyn Api, role: &str, principal: &str) -> Result<Option<String>, String> {
    let Some(definition) = api.get_opt(&format!("{GRAPH}/v1.0/roleManagement/directory/roleDefinitions/{role}?$select=displayName")).await.map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    let name = s(&definition, "displayName");
    if !steps::OPERATOR_ROLES.contains(&name.as_str()) {
        return Ok(None);
    }
    let schedules = api
        .list(&format!("{GRAPH}/v1.0/roleManagement/directory/roleAssignmentSchedules?$filter=principalId%20eq%20'{principal}'%20and%20roleDefinitionId%20eq%20'{role}'"))
        .await
        .map_err(|e| e.to_string())?;
    let note = steps::operator_justification(&lab.lab_id);
    for schedule in &schedules {
        let request = s(schedule, "createdUsing");
        if request.is_empty() {
            continue;
        }
        let made = api.get_opt(&format!("{GRAPH}/v1.0/roleManagement/directory/roleAssignmentScheduleRequests/{request}")).await.map_err(|e| e.to_string())?;
        if made.is_some_and(|r| s(&r, "justification") == note) {
            return Ok(Some(name));
        }
    }
    Ok(None)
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
