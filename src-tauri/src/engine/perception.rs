//! Microsoft Perception's agents after setup: the access Microsoft's setup
//! wizard does not give them. `perception_ready` then checks the whole of it.
//!
//! The wizard creates one Entra agent identity (and for most agents an agent
//! user) per agent with its Defender permissions. Four agents need more,
//! granted by an administrator afterwards (Learn, agentic security agents):
//! the Recon Agent reads the directory and the subscription with its own
//! identity; the Risk Reduction Agent and the Attack Investigation Agent need
//! the Entra Security Reader role; the Attack Investigation Agent also reads
//! the lab's Sentinel workspace; the Web App Risk Reduction Agent reads the
//! subscription with the web app, with its agent identity and with its agent
//! user (Perception signs in to Azure Resource Manager as the agent user).
//! This module grants exactly those, records each one so Dehydrate can take
//! it back, and never touches a grant that was already there. The module
//! grants the other agents nothing, the two newest included (Incident
//! Remediation and Threat Hunting, both in preview): it only recognises them
//! and reports on them. `access` holds that decision for every agent by name.

use super::journal::Change;
use super::{Inspection, Reversibility, Step, StepCtx, StepInfo, StepMode, NEEDS_PORTAL};
use crate::api::{Api, ApiError, Method, ARM, GRAPH};
use async_trait::async_trait;
use serde_json::{json, Value};

/// Microsoft Graph's own application, whose app roles the Recon Agent gets.
const GRAPH_APP_ID: &str = "00000003-0000-0000-c000-000000000000";
/// Entra built-in role Security Reader.
pub const ENTRA_SECURITY_READER: &str = "5d6b6bb7-de71-4623-b4af-96380a352509";
/// Azure built-in roles the Recon Agent needs on each subscription it scouts.
pub const AZ_READER: &str = "acdd72a7-3385-48ef-bd42-f606fba81ae7";
pub const AZ_KEY_VAULT_READER: &str = "21090545-7ca7-4776-b22c-e363652d74d2";
pub const AZ_LOG_ANALYTICS_READER: &str = "73c42c96-874c-492b-b04d-ab87d138a893";
pub const AZ_SECURITY_READER: &str = "39bc4728-0917-49c7-9d2c-d95423bc2eb4";
/// Azure built-in role Microsoft Sentinel Reader: the Attack Investigation
/// Agent reads Sentinel data with it on workspaces that unified RBAC does not
/// cover (the lab's workspace).
pub const AZ_SENTINEL_READER: &str = "8d289c81-5878-46d4-8554-54e1e3d8b5cb";

/// The name of an Azure role the app grants Perception's agents.
pub fn azure_role_name(role: &str) -> Option<&'static str> {
    match role {
        AZ_READER => Some("Reader"),
        AZ_KEY_VAULT_READER => Some("Key Vault Reader"),
        AZ_LOG_ANALYTICS_READER => Some("Log Analytics Reader"),
        AZ_SECURITY_READER => Some("Security Reader"),
        AZ_SENTINEL_READER => Some("Microsoft Sentinel Reader"),
        _ => None,
    }
}

/// Microsoft Graph application permissions the Recon Agent reads with.
pub const RECON_GRAPH_PERMISSIONS: &[&str] = &[
    "User.Read.All",
    "Organization.Read.All",
    "GroupMember.Read.All",
    "Application.Read.All",
    "DelegatedPermissionGrant.Read.All",
    "Policy.Read.All",
    "RoleManagement.Read.Directory",
    "AuditLog.Read.All",
];

/// Perception's agents, as their Entra agent identities are named: the
/// twelve the Defender portal's Perception > Agents page lists (December
/// 2026). Microsoft Learn names nine of them; Microsoft's Ignite announcement
/// adds the Risk Reduction Agent (green team, Reduce exposures risk
/// playbook); the page itself adds the Incident Remediation Agent and the
/// Threat Hunting Agent, both in preview, whose identities and agent users
/// carry exactly these names once set up.
pub const PERCEPTION_AGENTS: &[&str] = &[
    "Triage Agent",
    "Attack Investigation Agent",
    "Threat Intelligence Agent",
    "Detection Authoring Agent",
    "Threat Hunting Agent",
    "Recon Agent",
    "Posture Prioritization Agent",
    "Identity Risk Reduction Agent",
    "Risk Reduction Agent",
    "Incident Remediation Agent",
    "Web App Pen Test Agent",
    "Web App Risk Reduction Agent",
];

/// Letters and digits only, lower case: "TriageAgent" and "Triage Agent" match.
fn squash(name: &str) -> String {
    name.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_lowercase()
}

/// The Perception agent a display name belongs to, if any. The name must be
/// the agent's own name: "Triage Agent (Security Copilot)" is the older
/// Security Copilot agent, not Perception's.
pub fn perception_agent(display_name: &str) -> Option<&'static str> {
    let name = squash(display_name);
    PERCEPTION_AGENTS.iter().copied().find(|agent| squash(agent) == name)
}

/// The Perception team an agent belongs to: "red" attacks the way an
/// attacker would, "blue" detects, triages and investigates, "green" fixes.
/// Microsoft Learn (Key concepts) and the Ignite 2026 Security blog give the
/// teams; Web App Risk Reduction is named in neither and fixes WAF policies,
/// so it is green like the other risk reduction agents. Threat Hunting (blue)
/// and Incident Remediation (green) are as the portal's Agents page colours
/// their tiles.
pub fn agent_team(agent: &str) -> Option<&'static str> {
    match perception_agent(agent)? {
        "Recon Agent" | "Web App Pen Test Agent" => Some("red"),
        "Triage Agent" | "Attack Investigation Agent" | "Threat Intelligence Agent" | "Detection Authoring Agent" | "Threat Hunting Agent" => Some("blue"),
        "Posture Prioritization Agent" | "Identity Risk Reduction Agent" | "Risk Reduction Agent" | "Web App Risk Reduction Agent" | "Incident Remediation Agent" => Some("green"),
        _ => None,
    }
}

/// Who in an agent holds a grant: its agent identity (a service principal)
/// or its agent user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Holder {
    Identity,
    User,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Grant {
    /// A Microsoft Graph application permission.
    GraphPermission(&'static str),
    /// An Entra directory role, tenant-wide.
    Directory { role: &'static str, name: &'static str },
    /// An Azure role on the lab subscription.
    Azure { role: &'static str, name: &'static str },
    /// An Azure role on the lab's Log Analytics (Sentinel) workspace.
    Workspace { role: &'static str, name: &'static str },
}

impl Grant {
    pub fn name(&self) -> String {
        match self {
            Grant::GraphPermission(p) => format!("Microsoft Graph {p}"),
            Grant::Directory { name, .. } => format!("Entra {name}"),
            Grant::Azure { name, .. } => format!("Azure {name} on the lab subscription"),
            Grant::Workspace { name, .. } => format!("Azure {name} on the lab's Sentinel workspace"),
        }
    }
}

/// The name of a grant on the lab's record, in the log and in Dehydrate's
/// list. Where an agent's identity and its agent user get the same grant,
/// each is a grant and a record of its own, and the agent user's says whose
/// it is, in a text of its own for that kind of grant (today the Azure role
/// on the lab subscription and the Entra directory role). Every other name
/// stays as labs' records hold it.
pub fn grant_label(agent: &str, holder: Holder, grant: &Grant) -> String {
    let also_the_identitys = holder == Holder::User && extra_grants(agent).iter().any(|(h, g)| *h == Holder::Identity && g == grant);
    match grant {
        Grant::Azure { name, .. } if also_the_identitys => format!("Azure {name} on the lab subscription for the agent user of Perception's {agent}"),
        Grant::Directory { name, .. } if also_the_identitys => format!("Entra {name} for the agent user of Perception's {agent}"),
        _ => format!("{} for Perception's {}", grant.name(), agent),
    }
}

/// The agents whose agent user Perception's setup puts in a Defender unified
/// RBAC role of its own (a role assignment named "Agent" in Defender's
/// roles): read in a tenant after setup. Setup makes none for the Recon
/// Agent, the Web App Pen Test Agent and the Identity Risk Reduction Agent,
/// and none for any agent identity. The readiness check reads these
/// assignments, since an agent user without one reads no Defender data.
pub const DEFENDER_ROLE_AGENTS: &[&str] = &[
    "Triage Agent",
    "Attack Investigation Agent",
    "Threat Intelligence Agent",
    "Detection Authoring Agent",
    "Threat Hunting Agent",
    "Posture Prioritization Agent",
    "Risk Reduction Agent",
    "Incident Remediation Agent",
    "Web App Risk Reduction Agent",
];

/// The app's decision for each of Perception's agents: what it grants the
/// agent beyond what setup gives it (for most, nothing), or None for a name
/// that is not one of Perception's agents. Perception states no permission
/// requirements of its own (its playbook list holds none for any agent), so
/// each decision is written here by hand, with its evidence. Every name in
/// `PERCEPTION_AGENTS` has an arm of its own: a new agent cannot join that
/// list without a decision here (a test checks it).
pub fn access(agent: &str) -> Option<Vec<(Holder, Grant)>> {
    Some(match agent {
        // Microsoft Learn: eight Microsoft Graph read permissions and four
        // Azure reader roles, on the agent identity (Microsoft's own script
        // grants them there). The Recon Agent reads Azure and Entra with its
        // identity: its runs succeed while its agent user holds nothing.
        "Recon Agent" => RECON_GRAPH_PERMISSIONS
            .iter()
            .map(|p| (Holder::Identity, Grant::GraphPermission(p)))
            .chain([
                (Holder::Identity, Grant::Azure { role: AZ_READER, name: "Reader" }),
                (Holder::Identity, Grant::Azure { role: AZ_KEY_VAULT_READER, name: "Key Vault Reader" }),
                (Holder::Identity, Grant::Azure { role: AZ_LOG_ANALYTICS_READER, name: "Log Analytics Reader" }),
                (Holder::Identity, Grant::Azure { role: AZ_SECURITY_READER, name: "Security Reader" }),
            ])
            .collect(),
        // Microsoft Learn lists Security Reader under "Agentic user roles
        // required" and then says it "must be granted to the agent identity
        // itself". Perception's agents read Microsoft Graph and Defender as
        // their agent user, so both holders get the role.
        "Risk Reduction Agent" => vec![
            (Holder::Identity, Grant::Directory { role: ENTRA_SECURITY_READER, name: "Security Reader" }),
            (Holder::User, Grant::Directory { role: ENTRA_SECURITY_READER, name: "Security Reader" }),
        ],
        // On its agentic user: Security Reader for app governance alerts, and
        // Microsoft Sentinel Reader on workspaces that unified RBAC does not
        // cover, such as the lab's (Microsoft Learn, Attack Investigation Agent).
        "Attack Investigation Agent" => vec![
            (Holder::User, Grant::Directory { role: ENTRA_SECURITY_READER, name: "Security Reader" }),
            (Holder::User, Grant::Workspace { role: AZ_SENTINEL_READER, name: "Microsoft Sentinel Reader" }),
        ],
        // "Protect web app": Reader on each subscription with web apps to
        // inspect (the lab's Juice Shop). Microsoft Learn asks for it on the
        // agent's "runtime identity". Perception signs in to Azure Resource
        // Manager as the agent's agent user when it looks for the Front Door
        // that serves a host, and finds none in a subscription that user
        // cannot read: both holders get the role.
        "Web App Risk Reduction Agent" => vec![
            (Holder::Identity, Grant::Azure { role: AZ_READER, name: "Reader" }),
            (Holder::User, Grant::Azure { role: AZ_READER, name: "Reader" }),
        ],
        // The app grants the rest nothing.
        //
        // Perception's setup gives its agent user its Defender role (read in
        // a tenant after setup), and Microsoft Learn asks an administrator
        // for nothing more.
        "Triage Agent" => Vec::new(),
        // Its agent user gets its Defender role at setup; Microsoft Learn
        // asks an administrator for nothing more.
        "Threat Intelligence Agent" => Vec::new(),
        // Its agent user gets its Defender role at setup; Microsoft Learn
        // asks an administrator for nothing more.
        "Detection Authoring Agent" => Vec::new(),
        // In preview. Its agent user gets its Defender role at setup; setup
        // gives it no Microsoft Graph permission, directory role or Azure
        // role (read in a tenant after setup), so there is none to copy.
        "Threat Hunting Agent" => Vec::new(),
        // Its agent user gets its Defender role at setup; Microsoft Learn
        // asks an administrator for nothing more.
        "Posture Prioritization Agent" => Vec::new(),
        // Setup gives it no Defender role (read in a tenant after setup), and
        // Microsoft Learn asks an administrator for nothing more.
        "Identity Risk Reduction Agent" => Vec::new(),
        // In preview. Its agent user gets its Defender role at setup; setup
        // gives it no Microsoft Graph permission, directory role or Azure
        // role (read in a tenant after setup), so there is none to copy.
        "Incident Remediation Agent" => Vec::new(),
        // It tests an internet-reachable web app whose host is approved in
        // Perception. Setup gives it no Defender role and no Microsoft Graph
        // permission, directory role or Azure role (read in a tenant after
        // setup), so there is none to copy.
        "Web App Pen Test Agent" => Vec::new(),
        _ => return None,
    })
}

/// What each agent needs beyond what setup gives it: `access`, with nothing
/// for a name that is not one of Perception's agents.
pub fn extra_grants(agent: &str) -> Vec<(Holder, Grant)> {
    access(agent).unwrap_or_default()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Principal {
    pub id: String,
    pub name: String,
    pub enabled: bool,
}

/// One of Perception's agents as Entra knows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Agent {
    pub agent: &'static str,
    pub identity: Principal,
    pub user: Option<Principal>,
}

fn principal(v: &Value) -> Principal {
    Principal {
        id: v.get("id").and_then(Value::as_str).unwrap_or_default().to_owned(),
        name: v.get("displayName").and_then(Value::as_str).unwrap_or_default().to_owned(),
        enabled: v.get("accountEnabled").and_then(Value::as_bool).unwrap_or(true),
    }
}

/// Pairs Perception's agent identities with their agent users (an agent
/// user names its identity in `identityParentId`).
pub fn match_agents(identities: &[Value], users: &[Value]) -> Vec<Agent> {
    let mut found: Vec<Agent> = identities
        .iter()
        .filter_map(|v| {
            let identity = principal(v);
            let agent = perception_agent(&identity.name)?;
            if identity.id.is_empty() {
                return None;
            }
            let user = users
                .iter()
                .find(|u| u.get("identityParentId").and_then(Value::as_str) == Some(identity.id.as_str()))
                .map(principal);
            Some(Agent { agent, identity, user })
        })
        .collect();
    // A switched-off leftover next to an enabled identity of the same name
    // is set aside, but only for agents the app grants nothing to: for the
    // others, either one may be Perception's own (a lifecycle or Conditional
    // Access policy can disable it), so both stay and `duplicates` names them.
    let enabled: Vec<&'static str> = found.iter().filter(|a| a.identity.enabled).map(|a| a.agent).collect();
    found.retain(|a| a.identity.enabled || !enabled.contains(&a.agent) || !extra_grants(a.agent).is_empty());
    found.sort_by_key(|a| PERCEPTION_AGENTS.iter().position(|n| *n == a.agent));
    found
}

/// Agents the app grants to whose name more than one identity carries: it
/// finds Perception's agents by name, so it grants them nothing until it is
/// clear which identity is Perception's.
pub fn ambiguous(agents: &[Agent]) -> Vec<&'static str> {
    PERCEPTION_AGENTS
        .iter()
        .copied()
        .filter(|name| !extra_grants(name).is_empty() && agents.iter().filter(|a| a.agent == *name).count() > 1)
        .collect()
}

/// What to do about `ambiguous` agents, or None when there are none.
pub fn duplicates(agents: &[Agent]) -> Option<String> {
    let lines: Vec<String> = ambiguous(agents)
        .into_iter()
        .map(|name| {
            let ids: Vec<String> = agents
                .iter()
                .filter(|a| a.agent == name)
                .map(|a| if a.identity.enabled { a.identity.id.clone() } else { format!("{} (disabled)", a.identity.id) })
                .collect();
            format!("{name} ({})", ids.join(", "))
        })
        .collect();
    (!lines.is_empty()).then(|| {
        format!(
            "More than one agent identity carries the name of a Perception agent the app grants access to: {}. The app finds Perception's agents by name, so it grants these nothing until it is clear which one is Perception's (the other may belong to a colleague). In the Defender portal, Perception > Agents shows Perception's own; in Entra ID > Agent identities, rename the other one or ask its owner to (a disabled one is often left from an earlier Perception setup), then choose Continue hydrating. The other agents get their access as usual.",
            lines.join("; ")
        )
    })
}

/// The agents whose identity is clear, the ones the app grants to.
pub(super) fn clear(agents: &[Agent]) -> Vec<Agent> {
    let unclear = ambiguous(agents);
    agents.iter().filter(|a| !unclear.contains(&a.agent)).cloned().collect()
}

/// Perception's agents in the tenant.
pub async fn agents(api: &dyn Api) -> Result<Vec<Agent>, String> {
    let identities = api
        .list(&format!("{GRAPH}/v1.0/servicePrincipals/microsoft.graph.agentIdentity?$select=id,displayName,accountEnabled"))
        .await
        .map_err(|e| read_error("agent identities", e))?;
    let users = api
        .list(&format!("{GRAPH}/v1.0/users/microsoft.graph.agentUser?$select=id,displayName,accountEnabled,identityParentId"))
        .await
        .map_err(|e| read_error("agent users", e))?;
    Ok(match_agents(&identities, &users))
}

pub(super) const NEEDS_CONSENT: &str = "On Connect, choose Set up this tenant again and sign in as a Global Administrator, then choose Continue hydrating.";

fn read_error(what: &str, e: ApiError) -> String {
    match e {
        ApiError::Permission(m) => format!("The app may not read Perception's {what} yet ({m}). {NEEDS_CONSENT}"),
        other => format!("Could not read Perception's {what}: {other}"),
    }
}

/// One grant an agent still lacks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Missing {
    pub agent: &'static str,
    pub holder_id: String,
    pub holder: Holder,
    pub grant: Grant,
}

impl Missing {
    pub fn line(&self) -> String {
        let who = match self.holder {
            Holder::Identity => self.agent.to_owned(),
            Holder::User => format!("{}'s agent user", self.agent),
        };
        format!("{} → {who}", self.grant.name())
    }
}

/// Microsoft Graph's service principal in this tenant: its id and app role ids by name.
pub(super) async fn graph_app(api: &dyn Api) -> Result<(String, Vec<(String, String)>), String> {
    let sp = api
        .get(&format!("{GRAPH}/v1.0/servicePrincipals(appId='{GRAPH_APP_ID}')?$select=id,appRoles"))
        .await
        .map_err(|e| format!("Could not read Microsoft Graph's permissions: {e}"))?;
    let id = sp.get("id").and_then(Value::as_str).unwrap_or_default().to_owned();
    let roles = sp
        .get("appRoles")
        .and_then(Value::as_array)
        .map(|roles| {
            roles
                .iter()
                .filter_map(|r| Some((r.get("value")?.as_str()?.to_owned(), r.get("id")?.as_str()?.to_owned())))
                .collect()
        })
        .unwrap_or_default();
    Ok((id, roles))
}

fn role_id<'a>(roles: &'a [(String, String)], permission: &str) -> Option<&'a str> {
    roles.iter().find(|(name, _)| name == permission).map(|(_, id)| id.as_str())
}

/// Whether an Azure role assignment covers `role` at `scope` (or a parent scope).
pub fn covers(assignment: &Value, role: &str, scope: &str) -> bool {
    let props = assignment.get("properties").unwrap_or(assignment);
    let definition = props.get("roleDefinitionId").and_then(Value::as_str).unwrap_or_default();
    let at = props.get("scope").and_then(Value::as_str).unwrap_or_default().trim_end_matches('/').to_ascii_lowercase();
    let scope = scope.trim_end_matches('/').to_ascii_lowercase();
    definition.to_ascii_lowercase().ends_with(&role.to_ascii_lowercase())
        && (at == scope || at.is_empty() || at == "/" || scope.starts_with(&format!("{at}/")))
}

pub(super) fn subscription_scope(ctx: &StepCtx<'_>) -> String {
    format!("/subscriptions/{}", ctx.lab.subscription_id)
}

/// Where the lab's Azure grant to an agent lives (its name is the lab's).
fn azure_grant_url(ctx: &StepCtx<'_>, id: &str, role: &str) -> String {
    format!(
        "{ARM}{}/providers/Microsoft.Authorization/roleAssignments/{}?api-version=2022-04-01",
        subscription_scope(ctx),
        super::steps::role_assignment_name(&ctx.lab.lab_id, id, role)
    )
}

/// The lab's Log Analytics workspace, where the Sentinel grant goes; None
/// before the workspace step has run.
pub(super) fn workspace_scope(ctx: &StepCtx<'_>) -> Result<Option<String>, String> {
    Ok(ctx.output("workspaceId")?.filter(|id| id.starts_with("/subscriptions/")))
}

fn workspace_grant_url(scope: &str, ctx: &StepCtx<'_>, id: &str, role: &str) -> String {
    format!("{ARM}{scope}/providers/Microsoft.Authorization/roleAssignments/{}?api-version=2022-04-01", super::steps::role_assignment_name(&ctx.lab.lab_id, id, role))
}

/// Microsoft Graph's service principal id and its app role ids by name, read once.
type GraphApp = Option<(String, Vec<(String, String)>)>;

/// The grants Perception's agents still lack. Agents that are not set up have none.
pub async fn missing_grants(ctx: &StepCtx<'_>, agents: &[Agent], graph: &mut GraphApp) -> Result<Vec<Missing>, String> {
    let mut missing = Vec::new();
    for agent in agents {
        let grants = extra_grants(agent.agent);
        if grants.is_empty() {
            continue;
        }
        for holder in [Holder::Identity, Holder::User] {
            let wanted: Vec<&Grant> = grants.iter().filter(|(h, _)| *h == holder).map(|(_, g)| g).collect();
            if wanted.is_empty() {
                continue;
            }
            let Some(id) = (match holder {
                Holder::Identity => Some(agent.identity.id.clone()),
                Holder::User => agent.user.as_ref().map(|u| u.id.clone()),
            }) else {
                ctx.note(format!("{} has no agent user yet, so the access for its agent user waits until it has one.", agent.agent));
                continue;
            };
            let mut app_roles: Option<Vec<Value>> = None;
            let mut directory: Option<Vec<Value>> = None;
            let mut azure: Option<Vec<Value>> = None;
            for grant in wanted {
                let has = match grant {
                    Grant::GraphPermission(permission) => {
                        if graph.is_none() {
                            *graph = Some(graph_app(ctx.api).await?);
                        }
                        let (_, roles) = graph.as_ref().expect("read above");
                        let Some(app_role) = role_id(roles, permission) else {
                            return Err(format!("Microsoft Graph in this tenant has no permission named {permission}."));
                        };
                        if app_roles.is_none() {
                            app_roles = Some(ctx.api.list(&format!("{GRAPH}/v1.0/servicePrincipals/{id}/appRoleAssignments")).await.map_err(|e| read_error("permissions", e))?);
                        }
                        app_roles.as_ref().expect("read above").iter().any(|a| a.get("appRoleId").and_then(Value::as_str) == Some(app_role))
                    }
                    Grant::Directory { role, .. } => {
                        if directory.is_none() {
                            directory = Some(
                                ctx.api
                                    .list(&format!("{GRAPH}/v1.0/roleManagement/directory/roleAssignments?$filter=principalId%20eq%20'{id}'"))
                                    .await
                                    .map_err(|e| read_error("directory roles", e))?,
                            );
                        }
                        directory.as_ref().expect("read above").iter().any(|a| a.get("roleDefinitionId").and_then(Value::as_str) == Some(role))
                    }
                    Grant::Azure { role, .. } => {
                        if azure.is_none() {
                            azure = Some(
                                ctx.api
                                    .list(&format!(
                                        "{ARM}{}/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01&$filter=principalId%20eq%20'{id}'",
                                        subscription_scope(ctx)
                                    ))
                                    .await
                                    .map_err(|e| format!("Could not read the Azure roles of {}: {e}", agent.agent))?,
                            );
                        }
                        let listed = azure.as_ref().expect("read above");
                        // A grant this lab made while another computer ran it
                        // (its name is the lab's): recorded here too, so
                        // Dehydrate here can offer to undo it.
                        let name = super::steps::role_assignment_name(&ctx.lab.lab_id, &id, role);
                        if ctx.step_id == "perception-agents" && listed.iter().any(|a| a.get("name").and_then(Value::as_str).is_some_and(|n| n.eq_ignore_ascii_case(&name))) {
                            let label = grant_label(agent.agent, holder, grant);
                            ctx.adopt(&label, &azure_grant_url(ctx, &id, role), None)?;
                        }
                        listed.iter().any(|a| covers(a, role, &subscription_scope(ctx)))
                    }
                    Grant::Workspace { role, .. } => {
                        // Waits for the lab's workspace.
                        let Some(scope) = workspace_scope(ctx)? else { continue };
                        if azure.is_none() {
                            azure = Some(
                                ctx.api
                                    .list(&format!(
                                        "{ARM}{}/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01&$filter=principalId%20eq%20'{id}'",
                                        subscription_scope(ctx)
                                    ))
                                    .await
                                    .map_err(|e| format!("Could not read the Azure roles of {}: {e}", agent.agent))?,
                            );
                        }
                        azure.as_ref().expect("read above").iter().any(|a| covers(a, role, &scope))
                    }
                };
                if !has {
                    missing.push(Missing { agent: agent.agent, holder_id: id.clone(), holder, grant: grant.clone() });
                }
            }
        }
    }
    Ok(missing)
}

/// The agents whose extra access is only granted once they are set up.
pub(super) fn not_set_up(agents: &[Agent]) -> Vec<&'static str> {
    ["Recon Agent", "Attack Investigation Agent"]
        .into_iter()
        .filter(|name| !agents.iter().any(|a| a.agent == *name))
        .collect()
}

/// Agents in preview, which the app grants nothing: a tenant may not be
/// offered them yet, so one that is missing never fails the readiness check.
pub const PREVIEW_AGENTS: &[&str] = &["Incident Remediation Agent", "Threat Hunting Agent"];

/// The preview agents that are not set up, for the readiness check to name.
pub(super) fn preview_not_set_up(agents: &[Agent]) -> Vec<&'static str> {
    PREVIEW_AGENTS.iter().copied().filter(|name| !agents.iter().any(|a| a.agent == *name)).collect()
}

/// The readiness check's line for a preview agent that is not set up.
pub(super) fn preview_line(name: &str) -> String {
    [
        format!("Not set up (optional, in preview): {name}."),
        format!("When your tenant offers it, set it up in Perception > Agents > {name}; the app has nothing to grant it."),
    ]
    .join(" ")
}

async fn grant(ctx: &StepCtx<'_>, missing: &Missing, graph: &mut GraphApp) -> Result<(), String> {
    let label = grant_label(missing.agent, missing.holder, &missing.grant);
    let id = &missing.holder_id;
    match &missing.grant {
        Grant::GraphPermission(permission) => {
            if graph.is_none() {
                *graph = Some(graph_app(ctx.api).await?);
            }
            let (graph_id, roles) = graph.as_ref().expect("read above");
            let app_role = role_id(roles, permission).ok_or_else(|| format!("Microsoft Graph in this tenant has no permission named {permission}."))?;
            let list = format!("{GRAPH}/v1.0/servicePrincipals/{id}/appRoleAssignments");
            let delete_tpl = format!("{list}/{{id}}");
            let entry = ctx.pending(&label, &list, Some(("appRoleId", app_role)), &delete_tpl, None)?;
            match ctx.api.call(Method::Post, &list, Some(json!({ "principalId": id, "resourceId": graph_id, "appRoleId": app_role }))).await {
                Ok(made) => ctx.created(entry, &label, made.get("id").and_then(Value::as_str).unwrap_or_default(), &delete_tpl, None),
                Err(e) => {
                    ctx.abandon(entry, &e)?;
                    Err(grant_error(&label, false, e))
                }
            }
        }
        Grant::Directory { role, .. } => {
            let find = format!("{GRAPH}/v1.0/roleManagement/directory/roleAssignments?$filter=principalId%20eq%20'{id}'%20and%20roleDefinitionId%20eq%20'{role}'");
            let delete_tpl = format!("{GRAPH}/v1.0/roleManagement/directory/roleAssignments/{{id}}");
            let entry = ctx.pending(&label, &find, None, &delete_tpl, None)?;
            let body = json!({ "roleDefinitionId": role, "principalId": id, "directoryScopeId": "/" });
            match ctx.api.call(Method::Post, &format!("{GRAPH}/v1.0/roleManagement/directory/roleAssignments"), Some(body)).await {
                Ok(made) => ctx.created(entry, &label, made.get("id").and_then(Value::as_str).unwrap_or_default(), &delete_tpl, None),
                Err(e) => {
                    ctx.abandon(entry, &e)?;
                    Err(grant_error(&label, false, e))
                }
            }
        }
        Grant::Azure { role, .. } | Grant::Workspace { role, .. } => {
            let (scope, url) = match &missing.grant {
                Grant::Workspace { .. } => {
                    let scope = workspace_scope(ctx)?.ok_or("The lab's Log Analytics workspace is not made yet. Choose Continue hydrating.")?;
                    let url = workspace_grant_url(&scope, ctx, id, role);
                    (scope, url)
                }
                _ => (subscription_scope(ctx), azure_grant_url(ctx, id, role)),
            };
            let entry = ctx.record_first(&Change::Created { label: label.clone(), delete_url: url.clone(), purge_url: None })?;
            // Microsoft's own script grants these as a service principal;
            // newer API versions also know the agent's own principal type.
            // An agent user is a user; without a type Azure works it out.
            let kinds: &[&str] = match missing.holder {
                Holder::Identity => &["ServicePrincipal", "AgentServicePrincipal"],
                Holder::User => &["User", ""],
            };
            let mut last = None;
            for kind in kinds {
                let mut body = json!({ "properties": {
                    "roleDefinitionId": format!("{scope}/providers/Microsoft.Authorization/roleDefinitions/{role}"),
                    "principalId": id
                }});
                if !kind.is_empty() {
                    body["properties"]["principalType"] = json!(kind);
                }
                match ctx.api.call(Method::Put, &url, Some(body)).await {
                    Ok(_) => return Ok(()),
                    Err(e) if e.to_string().to_ascii_lowercase().contains("principaltype") => last = Some(e),
                    Err(e) => {
                        ctx.abandon(entry, &e)?;
                        return Err(grant_error(&label, true, e));
                    }
                }
            }
            let e = last.expect("every principal type tried");
            ctx.abandon(entry, &e)?;
            Err(grant_error(&label, true, e))
        }
    }
}

fn grant_error(label: &str, azure: bool, e: ApiError) -> String {
    match e {
        ApiError::Permission(m) if azure => format!(
            "Could not grant {label} ({m}). You need Owner or Role Based Access Control Administrator on the lab subscription: ask a subscription Owner for it, then choose Continue hydrating."
        ),
        ApiError::Permission(m) => format!(
            "Could not grant {label} ({m}). It needs Privileged Role Administrator or Global Administrator. {NEEDS_CONSENT}"
        ),
        other => format!("Could not grant {label}: {other}"),
    }
}

pub struct PerceptionAgents;

#[async_trait]
impl Step for PerceptionAgents {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "perception-agents", stage: "Security operations", title: "Give Perception's agents the access setup leaves out",
            why: "Perception's setup gives each agent its Defender permissions, but four agents need more from an administrator: the Recon Agent reads the directory and the subscription with eight Microsoft Graph read permissions and four Azure reader roles, the Risk Reduction and Attack Investigation agents need Entra Security Reader, the Attack Investigation Agent also needs Microsoft Sentinel Reader on the lab's Sentinel workspace, and the Web App Risk Reduction Agent needs Azure Reader on the lab subscription for its identity and its agent user (Perception signs in to Azure as the agent user). The app grants only what is missing and leaves existing grants alone.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/security/agentic-security/agentic-security-permissions",
            portal_url: Some("https://security.microsoft.com/"),
            depends_on: &["perception"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        let agents = agents(ctx.api).await?;
        if agents.is_empty() {
            return Ok(Inspection::Needed { changes: vec!["Perception has no agents yet: finish Set up Perception (step 3, Set up agents), then the app gives them their access.".into()] });
        }
        let missing = missing_grants(ctx, &clear(&agents), &mut None).await?;
        if let Some(reason) = duplicates(&agents) {
            // The rest are granted first; the unclear ones wait for you.
            return Ok(if missing.is_empty() { Inspection::Blocked { reason } } else { Inspection::Needed { changes: missing.iter().map(Missing::line).collect() } });
        }
        let waiting = not_set_up(&agents);
        let names: Vec<&str> = agents.iter().map(|a| a.agent).collect();
        Ok(if missing.is_empty() {
            let later = if waiting.is_empty() { String::new() } else { format!(" Not set up yet, so nothing to grant: {}.", waiting.join(", ")) };
            Inspection::Done { evidence: format!("Perception's agents have the access they need ({}).{later}", names.join(", ")) }
        } else {
            Inspection::Needed { changes: missing.iter().map(Missing::line).collect() }
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let agents = agents(ctx.api).await?;
        if agents.is_empty() {
            return Err(format!(
                "{NEEDS_PORTAL} Perception has no agents yet. In the Defender portal open Perception > Set up Perception and finish step 3 (Set up agents > Start Perception). Then choose Continue hydrating: the app gives the agents the access setup leaves out."
            ));
        }
        let mut graph = None;
        let missing = missing_grants(ctx, &clear(&agents), &mut graph).await?;
        for m in &missing {
            ctx.note(format!("Granting {}", m.line()));
            grant(ctx, m, &mut graph).await?;
        }
        if let Some(reason) = duplicates(&agents) {
            return Err(format!("{NEEDS_PORTAL} Granted {} permission(s) and role(s) to the other agents. {reason}", missing.len()));
        }
        Ok(format!("Granted {} permission(s) and role(s) to Perception's agents.", missing.len()))
    }

    fn verify_timeout(&self) -> std::time::Duration {
        // Role assignments take a moment to show in the lists.
        std::time::Duration::from_secs(120)
    }
}
