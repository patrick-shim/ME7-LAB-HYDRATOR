//! What Microsoft keeps of the lab's sample agent once the agent is made
//! again or deleted. Each new agent is published as a new Teams app with the
//! same name, and the copies of the agents before it stay in the
//! organization's Teams app list, where a chat with one never answers. Foundry
//! also makes an Entra agent blueprint for each agent, and one can outlive
//! its agent. The lab's permissions can list both but not delete them, so the
//! app names them and where to delete them.

use super::foundry::{account_name, agent_name, project_name, published_name};
use crate::api::{Api, GRAPH};
use serde_json::Value;

/// Teams admin center > Teams apps > Manage apps.
pub const TEAMS_APPS_URL: &str = "https://admin.teams.microsoft.com/policies/manage-apps";
/// Entra admin center > Entra ID > Agents > Agent blueprints.
pub const BLUEPRINTS_URL: &str = "https://entra.microsoft.com/#view/Microsoft_AAD_RegisteredApps/AllAgents.MenuView/~/allAgentBlueprints";
/// Entra admin center > Entra ID > Agents > Agent identities.
pub const IDENTITIES_URL: &str = "https://entra.microsoft.com/#view/Microsoft_AAD_RegisteredApps/AllAgents.MenuView/~/allAgentIds";

/// One version of the lab's agent in the organization's Teams app list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamsCopy {
    /// The Teams app it belongs to: one per agent.
    pub app: String,
    pub version: String,
    /// The agent that answers in it; none while it waits for approval.
    pub bot: Option<String>,
    /// Sent for approval and not approved.
    pub submitted: bool,
}

fn s(value: &Value, key: &str) -> String {
    value.get(key).and_then(Value::as_str).unwrap_or_default().to_owned()
}

/// Every version of the lab's agent in the organization's Teams app list.
/// Directory.Read.All, which the lab app has, is enough to list them.
pub async fn teams_copies(api: &dyn Api, lab_id: &str) -> Result<Vec<TeamsCopy>, String> {
    let name = published_name(lab_id);
    let apps = api
        .list(&format!("{GRAPH}/v1.0/appCatalogs/teamsApps?$filter=distributionMethod eq 'organization'&$expand=appDefinitions($expand=bot)"))
        .await
        .map_err(|e| e.to_string())?;
    Ok(apps
        .iter()
        .filter(|app| s(app, "displayName") == name)
        .flat_map(|app| {
            let id = s(app, "id");
            app.get("appDefinitions").and_then(Value::as_array).cloned().unwrap_or_default().into_iter().map(move |definition| TeamsCopy {
                app: id.clone(),
                version: s(&definition, "version"),
                bot: definition.pointer("/bot/id").and_then(Value::as_str).filter(|b| !b.is_empty()).map(str::to_owned),
                submitted: s(&definition, "publishingState").eq_ignore_ascii_case("submitted"),
            })
        })
        .collect())
}

/// The copies that belong to an agent other than the published one: a Teams
/// app none of whose versions is the published version or answers as the
/// published agent.
pub fn older_copies(copies: &[TeamsCopy], identity: &str, version: &str) -> Vec<TeamsCopy> {
    let current = |app: &str| copies.iter().any(|c| c.app == app && (c.version == version || (!identity.is_empty() && c.bot.as_deref() == Some(identity))));
    copies.iter().filter(|c| !current(&c.app)).cloned().collect()
}

fn versions(copies: &[TeamsCopy]) -> String {
    copies.iter().map(|c| c.version.as_str()).collect::<Vec<_>>().join(", ")
}

/// The Entra agent blueprints whose name starts with `prefix`:
/// (object id, app id, name).
async fn blueprints(api: &dyn Api, prefix: &str) -> Result<Vec<(String, String, String)>, String> {
    let all = api
        .list(&format!("{GRAPH}/beta/applications/microsoft.graph.agentIdentityBlueprint?$select=id,appId,displayName"))
        .await
        .map_err(|e| e.to_string())?;
    let prefix = prefix.to_ascii_lowercase();
    Ok(all.iter().map(|b| (s(b, "id"), s(b, "appId"), s(b, "displayName"))).filter(|(_, _, name)| name.to_ascii_lowercase().starts_with(&prefix)).collect())
}

/// Foundry names an agent's blueprint "<resource>-<project>-<agent>-<id>-AgentIdentityBlueprint"
/// and the project's own "<resource>-<project>-AgentIdentityBlueprint".
fn lab_prefix(lab_id: &str) -> String {
    format!("{}-{}-", account_name(lab_id), project_name(lab_id))
}

/// Blueprints of the lab's agents other than the published one (whose
/// identity is `identity`). None when the published agent's own blueprint
/// cannot be read: then the app cannot tell which one is current.
async fn older_blueprints(api: &dyn Api, lab_id: &str, identity: &str) -> Option<Vec<String>> {
    let agent = api.get_opt(&format!("{GRAPH}/beta/servicePrincipals/{identity}?$select=id,agentIdentityBlueprintId")).await.ok().flatten()?;
    let current = s(&agent, "agentIdentityBlueprintId");
    if current.is_empty() {
        return None;
    }
    // The usual agent name starts every name the lab's agent can move to.
    let found = blueprints(api, &format!("{}{}-", lab_prefix(lab_id), agent_name(lab_id))).await.ok()?;
    Some(found.into_iter().filter(|(id, app_id, _)| *id != current && *app_id != current).map(|(_, _, name)| name).collect())
}

/// What a published lab agent leaves behind from the agents before it, in
/// sentences for the publish step: the older Teams copies to delete, and
/// the older blueprints. Empty when there are none or they cannot be read;
/// the step's own result never depends on it.
pub async fn older_copies_note(api: &dyn Api, lab_id: &str, identity: &str, version: &str) -> String {
    let name = published_name(lab_id);
    let mut note = vec![];
    if let Ok(copies) = teams_copies(api, lab_id).await {
        let older = older_copies(&copies, identity, version);
        if let [one] = older.as_slice() {
            note.push(format!("Teams also lists an older copy of '{name}' (app version {}), made for an agent this lab had before. It never answers, so delete it: Teams admin center > Teams apps > Manage apps > '{name}' > Actions > Delete.", one.version));
        } else if !older.is_empty() {
            note.push(format!(
                "Teams also lists {} older copies of '{name}' (app versions {}), made for agents this lab had before. They never answer, so delete them: Teams admin center > Teams apps > Manage apps > '{name}' > each of those versions > Actions > Delete.",
                older.len(),
                versions(&older)
            ));
        }
        if !older.is_empty() {
            note.push(format!("In Teams, use version {version}: Teams can list it hours after Microsoft 365 Copilot does. A Teams chat with an older copy never answers: remove that copy under Apps > Manage your apps."));
        }
        for waiting in older.iter().filter(|c| c.submitted) {
            note.push(format!("Do not approve version {} in the Teams admin center: it is one of the older copies.", waiting.version));
        }
    }
    if let Some(older) = older_blueprints(api, lab_id, identity).await {
        if let [one] = older.as_slice() {
            note.push(format!("Entra also keeps the agent blueprint {one} of an agent this lab had before. It costs nothing; to remove it, delete it in the Entra admin center under Entra ID > Agents > Agent blueprints."));
        } else if !older.is_empty() {
            note.push(format!(
                "Entra also keeps {} agent blueprints of agents this lab had before ({}). They cost nothing; to remove them, delete them in the Entra admin center under Entra ID > Agents > Agent blueprints.",
                older.len(),
                older.join(", ")
            ));
        }
    }
    note.join(" ")
}

/// After Dehydrate deleted the lab's agent: its Teams copies and the lab's
/// blueprints still listed, each as (label, what to do, where). Nothing
/// when they cannot be read.
pub async fn left_after_delete(api: &dyn Api, lab_id: &str, published: bool, had_agent: bool) -> Vec<(String, String, &'static str)> {
    let name = published_name(lab_id);
    let mut left = vec![];
    if published {
        if let Ok(copies) = teams_copies(api, lab_id).await {
            let reason = if let [one] = copies.as_slice() {
                Some(format!("Its agent is deleted, so it never answers, but Teams still lists it for your organization (app version {}). Delete it in the Teams admin center: Teams apps > Manage apps > '{name}' > Actions > Delete.", one.version))
            } else if !copies.is_empty() {
                Some(format!(
                    "Its agent is deleted, so it never answers, but Teams still lists {} copies of it for your organization (app versions {}). Delete each in the Teams admin center: Teams apps > Manage apps > '{name}' > Actions > Delete.",
                    copies.len(),
                    versions(&copies)
                ))
            } else {
                None
            };
            if let Some(reason) = reason {
                left.push((format!("Teams app '{name}'"), reason, TEAMS_APPS_URL));
            }
        }
    }
    if had_agent {
        for (_, _, blueprint) in blueprints(api, &lab_prefix(lab_id)).await.unwrap_or_default() {
            left.push((
                format!("Entra agent blueprint {blueprint}"),
                "The lab's Foundry agents are deleted, but this blueprint of theirs is still listed. It costs nothing. Delete it in Entra ID > Agents > Agent blueprints if it does not go within an hour.".into(),
                BLUEPRINTS_URL,
            ));
        }
    }
    left
}

#[cfg(test)]
mod tests {
    use super::*;

    fn copy(app: &str, version: &str, bot: Option<&str>) -> TeamsCopy {
        TeamsCopy { app: app.into(), version: version.into(), bot: bot.map(str::to_owned), submitted: bot.is_none() }
    }

    #[test]
    fn a_copy_is_current_by_its_version_or_its_agent_and_the_rest_of_its_app_with_it() {
        let copies = [
            copy("old", "1.20261218.83337", Some("bot-old")),
            copy("old", "1.20261218.234755", None),
            copy("now", "1.20261219.60803", None),
            copy("same-agent", "1.20261219.1", Some("agent-now")),
        ];
        let older = older_copies(&copies, "agent-now", "1.20261219.60803");
        assert_eq!(older.iter().map(|c| c.version.as_str()).collect::<Vec<_>>(), ["1.20261218.83337", "1.20261218.234755"]);
        // No identity known: the version alone tells the current one.
        assert_eq!(older_copies(&copies, "", "1.20261219.60803").len(), 3);
    }
}
