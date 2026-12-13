//! The grants this lab made that carry no mark of their own: your directory
//! roles (PIM) and the Microsoft Graph permissions and Entra roles of
//! Perception's agents. Entra keeps no name or note on them that says they
//! are the lab's, so the lab keeps a short list of them in the tenant, on its
//! group. Another computer reads that list before Dehydrate and records the
//! ones that still exist, so it can offer to undo them too.

use super::journal::{Change, Entry, Journal};
use super::{perception, steps, sweep, LabContext, StepCtx};
use crate::api::{Api, ApiError, Method, GRAPH};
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
/// `o:<role>:<principal>` for your directory role, `a:<service principal>/<id>`
/// for an agent's Graph permission, `d:<id>` for an agent's Entra role.
pub fn key_of(entry: &Entry) -> Option<String> {
    match (&entry.change, entry.step_id.as_str()) {
        (Change::RoleAssigned { principal_id, role_definition_id, .. }, "operator-roles") => Some(format!("o:{role_definition_id}:{principal_id}")),
        (Change::Created { delete_url, .. }, "perception-agents") => {
            let path = delete_url.strip_prefix(&format!("{GRAPH}/v1.0/"))?;
            if let Some(rest) = path.strip_prefix("servicePrincipals/") {
                let (principal, id) = rest.split_once("/appRoleAssignments/")?;
                (!principal.is_empty() && !id.is_empty() && !id.contains('/')).then(|| format!("a:{principal}/{id}"))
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

/// Adds the grants recorded on this computer to the list in the tenant: at
/// the start of every run and at the end of every Hydrate. The list only
/// grows: a grant that no longer exists is skipped when it is read.
pub async fn remember(lab_id: &str, api: &dyn Api, journal: &Journal) -> Result<(), String> {
    let mine: Vec<String> = journal.open_entries(lab_id)?.iter().filter_map(key_of).collect();
    if mine.is_empty() {
        return Ok(());
    }
    let Some(group) = group(lab_id, api, journal).await? else { return Ok(()) };
    let mut list = read(api, &group).await?;
    let before = list.len();
    for key in mine {
        if !list.contains(&key) {
            list.push(key);
        }
    }
    if list.len() == before {
        return Ok(());
    }
    let mut made = list.join(" ");
    if made.len() > MAX_LEN {
        // Keep the oldest whole entries; the rest stay recorded on this computer only.
        made.truncate(made[..MAX_LEN].rfind(' ').unwrap_or(0));
    }
    let body = json!({ "@odata.type": "microsoft.graph.openTypeExtension", "extensionName": EXTENSION, "made": made });
    match api.call(Method::Patch, &extension_url(&group), Some(body.clone())).await {
        Ok(_) => Ok(()),
        Err(ApiError::NotFound(_)) => api.call(Method::Post, &format!("{GRAPH}/v1.0/groups/{group}/extensions"), Some(body)).await.map(|_| ()).map_err(|e| e.to_string()),
        Err(e) => Err(e.to_string()),
    }
    .map_err(|e| format!("Could not keep the lab's list of grants in the tenant: {e}"))
}

/// Records the grants on the tenant's list that still exist and are not yet
/// recorded here. Returns how many it recorded.
pub async fn adopt(lab: &LabContext, api: &dyn Api, journal: &Journal) -> Result<usize, String> {
    let Some(group) = group(&lab.lab_id, api, journal).await? else { return Ok(0) };
    let list = read(api, &group).await?;
    if list.is_empty() {
        return Ok(0);
    }
    let known: Vec<String> = journal.open_entries(&lab.lab_id)?.iter().filter_map(key_of).collect();
    let mut adopted = 0;
    let mut me: Option<String> = None;
    let mut graph_roles: Option<Vec<(String, String)>> = None;
    for key in list.iter().filter(|k| !known.contains(k)) {
        if let Some(rest) = key.strip_prefix("o:") {
            let Some((role, principal)) = rest.split_once(':') else { continue };
            let ctx = StepCtx { lab, api, journal, step_id: "operator-roles" };
            if !steps::has_active_role(api, principal, role).await? {
                continue;
            }
            if me.is_none() {
                me = Some(steps::operator_id(&ctx).await?);
            }
            let name = role_name(api, role).await;
            let label = if me.as_deref() == Some(principal) { format!("{name} for you (operator)") } else { format!("{name} for {} (the admin who ran the lab)", display_name(api, principal).await) };
            ctx.note(format!("{label} was given by this lab on another computer: recorded here too."));
            journal.record(&lab.lab_id, "operator-roles", &Change::RoleAssigned { label, principal_id: principal.to_owned(), role_definition_id: role.to_owned() })?;
            adopted += 1;
        } else if let Some(rest) = key.strip_prefix("a:") {
            let Some((principal, id)) = rest.split_once('/') else { continue };
            let assignments = match api.list(&format!("{GRAPH}/v1.0/servicePrincipals/{principal}/appRoleAssignments")).await {
                Ok(list) => list,
                Err(ApiError::NotFound(_)) => continue,
                Err(e) => return Err(format!("Could not read the permissions of a Perception agent: {e}")),
            };
            let Some(found) = assignments.iter().find(|a| s(a, "id") == id) else { continue };
            if graph_roles.is_none() {
                graph_roles = Some(perception::graph_app(api).await.map(|(_, roles)| roles).unwrap_or_default());
            }
            let app_role = s(found, "appRoleId");
            let permission = graph_roles.as_ref().and_then(|roles| roles.iter().find(|(_, r)| *r == app_role)).map(|(name, _)| name.clone()).unwrap_or_else(|| "permission".into());
            let label = format!("Microsoft Graph {permission} for Perception's {}", agent_name(found));
            let ctx = StepCtx { lab, api, journal, step_id: "perception-agents" };
            let url = format!("{GRAPH}/v1.0/servicePrincipals/{principal}/appRoleAssignments/{id}");
            if !ctx.recorded(&url)? {
                ctx.adopt(&label, &url, None)?;
                adopted += 1;
            }
        } else if let Some(id) = key.strip_prefix("d:") {
            let url = format!("{GRAPH}/v1.0/roleManagement/directory/roleAssignments/{id}");
            let found = match api.get_opt(&url).await {
                Ok(Some(found)) => found,
                Ok(None) => continue,
                Err(e) => return Err(format!("Could not read the Entra role of a Perception agent: {e}")),
            };
            let role = s(&found, "roleDefinitionId");
            let name = if role == perception::ENTRA_SECURITY_READER { "Security Reader".to_owned() } else { role_name(api, &role).await };
            let label = format!("Entra {name} for Perception's {}", display_name(api, &s(&found, "principalId")).await);
            let ctx = StepCtx { lab, api, journal, step_id: "perception-agents" };
            if !ctx.recorded(&url)? {
                ctx.adopt(&label, &url, None)?;
                adopted += 1;
            }
        }
    }
    Ok(adopted)
}

fn agent_name(assignment: &Value) -> String {
    match s(assignment, "principalDisplayName") {
        name if name.is_empty() => "agent".into(),
        name => name,
    }
}

async fn role_name(api: &dyn Api, role: &str) -> String {
    api.get_opt(&format!("{GRAPH}/v1.0/roleManagement/directory/roleDefinitions/{role}?$select=displayName"))
        .await
        .ok()
        .flatten()
        .map(|d| s(&d, "displayName"))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| format!("Directory role {role}"))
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
