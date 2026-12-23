//! Microsoft Perception's agents after setup: the access Microsoft's setup
//! wizard does not give them, and the final check that Perception is ready.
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
//!
//! The readiness check (`readiness`) only reads and reports. Beyond billing,
//! the playbooks, the agents and the grants above it reads two things the
//! grant table cannot show: whether Perception's setup gave each agent user
//! its Defender role (and, as a note, whether the lab's Sentinel workspace is
//! active in Defender's unified RBAC), and what the agents' accounts did, from
//! the Entra sign-in logs in the lab's workspace: a sign-in that failed in
//! the last day with no success since, and an account that signs in to Azure
//! with no role on the lab subscription. Such an account fails the check
//! only where the grant table gives the agent's Azure role to its other
//! account; any other is a note, as is an older failed sign-in. What
//! Microsoft answered is read and worded in `perception_evidence`; the
//! requests are made here.

use super::errors::{closed, readable_message};
use super::journal::Change;
use super::ledger::unread;
use super::perception_evidence as evidence;
use super::{Inspection, Reversibility, Step, StepCtx, StepInfo, StepMode, NEEDS_PORTAL};
use crate::api::{Api, ApiError, Method, ARM, GRAPH};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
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
fn clear(agents: &[Agent]) -> Vec<Agent> {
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

const NEEDS_CONSENT: &str = "On Connect, choose Set up this tenant again and sign in as a Global Administrator, then choose Continue hydrating.";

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

fn subscription_scope(ctx: &StepCtx<'_>) -> String {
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
fn workspace_scope(ctx: &StepCtx<'_>) -> Result<Option<String>, String> {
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
fn not_set_up(agents: &[Agent]) -> Vec<&'static str> {
    ["Recon Agent", "Attack Investigation Agent"]
        .into_iter()
        .filter(|name| !agents.iter().any(|a| a.agent == *name))
        .collect()
}

/// Agents in preview, which the app grants nothing: a tenant may not be
/// offered them yet, so one that is missing never fails the readiness check.
pub const PREVIEW_AGENTS: &[&str] = &["Incident Remediation Agent", "Threat Hunting Agent"];

/// The preview agents that are not set up, for the readiness check to name.
fn preview_not_set_up(agents: &[Agent]) -> Vec<&'static str> {
    PREVIEW_AGENTS.iter().copied().filter(|name| !agents.iter().any(|a| a.agent == *name)).collect()
}

/// The readiness check's line for a preview agent that is not set up.
fn preview_line(name: &str) -> String {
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

// --------------------------------------------------------------- ready

/// A Conditional Access policy that blocks agents: Perception's agents stop working.
pub fn blocks_agents(policy: &Value, agent_ids: &[String]) -> bool {
    if policy.get("state").and_then(Value::as_str) != Some("enabled") {
        return false;
    }
    let block = policy
        .pointer("/grantControls/builtInControls")
        .and_then(Value::as_array)
        .is_some_and(|c| c.iter().any(|x| x.as_str() == Some("block")));
    if !block {
        return false;
    }
    // Agent targeting lives under keys that name agents (for example
    // includeAgentIdServicePrincipals); "All" or one of Perception's ids hits.
    fn hit(value: &Value, under_agent_key: bool, ids: &[String]) -> bool {
        match value {
            Value::Object(map) => map.iter().any(|(k, v)| {
                let k = k.to_ascii_lowercase();
                !k.starts_with("exclude") && hit(v, under_agent_key || k.contains("agent"), ids)
            }),
            Value::Array(items) => items.iter().any(|v| hit(v, under_agent_key, ids)),
            Value::String(s) => under_agent_key && (s.eq_ignore_ascii_case("All") || ids.iter().any(|id| id.eq_ignore_ascii_case(s))),
            _ => false,
        }
    }
    policy.get("conditions").is_some_and(|c| hit(c, false, agent_ids))
}

/// One line of the readiness check.
#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    pub ok: bool,
    pub line: String,
}

pub async fn readiness(ctx: &StepCtx<'_>) -> Result<Vec<Check>, String> {
    let mut checks = Vec::new();

    let billing = super::secops::perception_billing(ctx.api).await;
    let playbooks = ctx.api.get(&format!("{GRAPH}/beta/security/agenticSecurity/playbookDefinitions")).await;
    let answers = matches!(&playbooks, Ok(v) if super::secops::playbooks_listed(v));
    // Resource Graph lists only subscriptions you can read, so billing set up
    // in another team's subscription looks like no billing at all.
    checks.push(match billing {
        Ok(Some(where_)) => Check { ok: true, line: format!("Pay-as-you-go is on ({where_}).") },
        Ok(None) if answers => Check {
            ok: true,
            line: "Pay-as-you-go is not in a subscription you can read (it may bill to another team's subscription); Perception answers with its playbooks, so it is on.".into(),
        },
        Ok(None) => Check { ok: false, line: "Pay-as-you-go is off, or bills to a subscription you cannot read: Perception is blocked everywhere until it is on (Perception > Set up Perception, step 1).".into() },
        Err(e) if answers => Check { ok: true, line: format!("Could not check pay-as-you-go ({e}); Perception answers with its playbooks, so it is on.") },
        Err(e) => Check { ok: false, line: format!("Could not check pay-as-you-go: {e}") },
    });

    checks.push(match playbooks {
        Ok(v) => {
            let n = v.get("value").and_then(Value::as_array).map_or(0, Vec::len);
            if n > 0 {
                Check { ok: true, line: format!("Perception answers: {n} playbook(s) available.") }
            } else {
                Check { ok: false, line: "Perception answers but offers no playbooks yet: set up its agents (Perception > Agents).".into() }
            }
        }
        Err(ApiError::Permission(_)) => Check { ok: false, line: format!("The app may not read Perception yet (Perception.Read.All). {NEEDS_CONSENT}") },
        Err(e) => Check { ok: false, line: format!("Perception did not answer: {e}") },
    });

    let agents = agents(ctx.api).await?;
    if agents.is_empty() {
        checks.push(Check { ok: false, line: "No Perception agents yet: finish Set up Perception (Set up agents > Start Perception).".into() });
    } else {
        // An agent with two identities is the duplicates line's: one of them
        // may be a switched-off leftover, which is not to be turned back on.
        let unclear = ambiguous(&agents);
        let disabled: Vec<&str> = agents
            .iter()
            .filter(|a| !unclear.contains(&a.agent) && (!a.identity.enabled || a.user.as_ref().is_some_and(|u| !u.enabled)))
            .map(|a| a.agent)
            .collect();
        checks.push(if disabled.is_empty() {
            // The line opens with a word: the window cuts a result into its
            // sentences at a full stop before a capital, not before a number.
            Check { ok: true, line: format!("Agents set up and enabled ({}): {}.", agents.len(), agents.iter().map(|a| a.agent).collect::<Vec<_>>().join(", ")) }
        } else {
            Check { ok: false, line: format!("Disabled in Entra, so they cannot work: {}. Turn them back on in Entra ID > Agent identities.", disabled.join(", ")) }
        });
        // Each agent bills per outcome, so a lab may run only a few.
        for name in not_set_up(&agents) {
            checks.push(Check { ok: true, line: format!("Not set up (optional): {name}. To use it, set it up in Perception > Agents > {name}, then choose Continue hydrating and the app gives it its access.") });
        }
        // In preview: a tenant that is not offered them is still ready.
        for name in preview_not_set_up(&agents) {
            checks.push(Check { ok: true, line: preview_line(name) });
        }
        if let Some(reason) = duplicates(&agents) {
            checks.push(Check { ok: false, line: reason });
        }
        let missing = missing_grants(ctx, &clear(&agents), &mut None).await?;
        checks.push(if missing.is_empty() {
            Check { ok: true, line: "Every agent with a clear identity has the access setup leaves out.".into() }
        } else {
            Check { ok: false, line: format!("Still missing (the step 'Give Perception's agents the access setup leaves out' grants it): {}.", missing.iter().map(Missing::line).collect::<Vec<_>>().join("; ")) }
        });
        // What the grant table cannot show: the Defender role Perception's
        // own setup gives each agent user.
        checks.extend(defender_role_checks(ctx, &clear(&agents)).await?);
        let ids: Vec<String> = agents.iter().flat_map(|a| std::iter::once(a.identity.id.clone()).chain(a.user.as_ref().map(|u| u.id.clone()))).collect();
        checks.push(match ctx.api.list(&format!("{GRAPH}/beta/identity/conditionalAccess/policies")).await {
            Ok(policies) => {
                let blocking: Vec<String> = policies
                    .iter()
                    .filter(|p| blocks_agents(p, &ids))
                    .map(|p| p.get("displayName").and_then(Value::as_str).unwrap_or("unnamed").to_owned())
                    .collect();
                if blocking.is_empty() {
                    Check { ok: true, line: "No Conditional Access policy blocks the agents.".into() }
                } else {
                    Check { ok: false, line: format!("Conditional Access blocks the agents: {}. Exclude Perception's agents from it (Entra admin center > Conditional Access).", blocking.join(", ")) }
                }
            }
            // Microsoft's answer as a sentence, without the request's path:
            // with the path in it, the window would take the lines after
            // this one for part of the answer and leave them out.
            Err(e) => Check { ok: false, line: format!("Could not read Conditional Access policies: {}", closed(&readable_message(&e.to_string()))) },
        });
        // Last, what the agents' accounts did: the sign-in records show an
        // account that cannot sign in, or reads Azure with no role there.
        checks.extend(sign_in_checks(ctx, &agents, Utc::now()).await?);
    }
    Ok(checks)
}

/// The readiness check's lines on the Defender role of each agent user,
/// which Perception's setup gives and the app cannot: one line that says
/// whether every agent user in `DEFENDER_ROLE_AGENTS` is in a Defender role
/// assignment, and a note when none of them has Defender's role on the lab's
/// Sentinel workspace. No line when no such agent has an agent user.
async fn defender_role_checks(ctx: &StepCtx<'_>, agents: &[Agent]) -> Result<Vec<Check>, String> {
    let users = evidence::defender_role_users(agents);
    if users.is_empty() {
        return Ok(Vec::new());
    }
    let assignments = match ctx.api.list(&format!("{GRAPH}/beta/roleManagement/defender/roleAssignments")).await {
        Ok(assignments) => assignments,
        Err(ApiError::Permission(_)) => return Ok(vec![Check { ok: false, line: ["The app may not read the agents' Defender roles yet (RoleManagement.Read.Defender).", NEEDS_CONSENT].join(" ") }]),
        Err(e) => return Ok(vec![Check { ok: false, line: unread("Could not check the agents' Defender roles.", &e) }]),
    };
    let roles = evidence::defender_roles(&users, &assignments);
    let mut checks = vec![if roles.missing.is_empty() {
        Check { ok: true, line: evidence::DEFENDER_ROLES_HELD.into() }
    } else {
        Check { ok: false, line: evidence::defender_roles_missing_line(&roles.missing) }
    }];
    // A Sentinel workspace that is active in Defender's unified RBAC carries
    // an Azure role assignment of Defender's for each agent user. Without
    // one the agents still work, so this is a note and never fails the check.
    if !roles.holders.is_empty() {
        if let Some(workspace) = workspace_scope(ctx)? {
            let url = format!("{ARM}{workspace}/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01&$filter=atScope()");
            let all: Vec<String> = users.iter().map(|(_, id)| id.clone()).collect();
            match ctx.api.list(&url).await {
                Ok(held) if !evidence::holds_on_workspace(&held, &workspace, &all) => checks.push(Check { ok: true, line: evidence::workspace_note(&workspace) }),
                Ok(_) => {}
                Err(e) => ctx.note(unread("Could not check the Defender roles on the lab's Sentinel workspace.", &e)),
            }
        }
    }
    Ok(checks)
}

/// The readiness check's lines on what the agents' accounts did, from the
/// Entra sign-in logs in the lab's workspace (the step entra-diagnostics
/// streams them there, a few minutes behind), as of `now`. No line before
/// the workspace exists. Records that cannot be read never fail the check.
/// An agent whose name two identities carry is left out: which of them is
/// Perception's own is not known.
///
/// Two findings fail the check: a sign-in that failed within the last day
/// with no success since, and an account that signs in to Azure with no role
/// on the whole lab subscription while the grant table gives the agent's
/// Azure role to its other account. An older failure, and any other account
/// that signs in to Azure without such a role, are notes.
async fn sign_in_checks(ctx: &StepCtx<'_>, agents: &[Agent], now: DateTime<Utc>) -> Result<Vec<Check>, String> {
    let Some(workspace) = workspace_scope(ctx)? else { return Ok(Vec::new()) };
    let accounts = evidence::accounts(agents);
    if accounts.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<String> = accounts.iter().map(|account| account.id.clone()).collect();
    let url = format!("{ARM}{workspace}/api/query?api-version=2020-08-01");
    let not_read = "Could not read the agents' sign-in records in the lab's workspace.";
    let rows = match ctx.api.call(Method::Post, &url, Some(json!({ "query": evidence::sign_in_query(&ids) }))).await {
        Ok(answer) => evidence::parse_sign_ins(&answer).ok_or_else(|| [not_read, "The workspace's answer was not in the form the app reads."].join(" ")),
        Err(e) => Err(unread(not_read, &e)),
    };
    let rows = match rows {
        Ok(rows) => rows,
        Err(why) => {
            ctx.note(why);
            return Ok(vec![Check { ok: true, line: evidence::SIGN_INS_NOT_READ_YET.into() }]);
        }
    };
    let mut checks = Vec::new();
    let failing = evidence::failing_sign_ins(&accounts, &rows, now);
    if !failing.is_empty() {
        checks.push(Check { ok: false, line: evidence::failing_line(&failing) });
    }
    // An account that signs in to Azure finds only what its Azure roles let
    // it read. Its roles are read the way `missing_grants` reads them.
    let (mut without_role, mut noted): (Vec<&evidence::Account>, Vec<&evidence::Account>) = (Vec::new(), Vec::new());
    for account in evidence::azure_sign_ins(&accounts, &rows) {
        let url = format!("{ARM}{}/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01&$filter=principalId%20eq%20'{}'", subscription_scope(ctx), account.id);
        match ctx.api.list(&url).await {
            Ok(held) if evidence::subscription_wide(&held, &subscription_scope(ctx)) => {}
            // No Azure role in the lab subscription at all: the account that
            // signs in to Azure reads nothing of the lab there.
            Ok(held) if held.is_empty() => without_role.push(account),
            // The agent's Azure role is with its other account: this one finds nothing.
            Ok(_) if evidence::role_is_with_the_other_account(account) => without_role.push(account),
            // Roles on single resources only (Defender's role on the lab's
            // workspace, say), and the grant table asks no more for it.
            Ok(_) => noted.push(account),
            Err(e) => ctx.note(unread(&format!("Could not check the Azure roles of {}.", account.agent), &e)),
        }
    }
    if !without_role.is_empty() {
        checks.push(Check { ok: false, line: evidence::no_azure_role_line(&without_role) });
    }
    // Nothing fails: either a note on what failed a day ago or longer, or
    // the count of the accounts that signed in.
    let earlier = evidence::earlier_failures(&accounts, &rows, now);
    if !earlier.is_empty() {
        checks.push(Check { ok: true, line: evidence::earlier_failures_note(&earlier) });
    } else if checks.is_empty() {
        checks.push(Check { ok: true, line: evidence::quiet_line(&rows) });
    }
    if !noted.is_empty() {
        checks.push(Check { ok: true, line: evidence::azure_note(&noted) });
    }
    Ok(checks)
}

pub struct PerceptionReady;

#[async_trait]
impl Step for PerceptionReady {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "perception-ready", stage: "Security operations", title: "Check that Perception is ready to use",
            why: "The last Perception step reads everything Perception needs to run: pay-as-you-go on, Perception answering with its playbooks, at least one agent set up, every agent that is set up enabled and given its access, and no Conditional Access policy blocking the agents. It also checks that Perception gave each agent user its Defender role, and reads the agents' sign-in records in the lab's workspace for a sign-in that fails or an agent that signs in to Azure without a role on the lab subscription. Anything missing is listed with where to fix it.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/security/agentic-security/agentic-security-get-started",
            portal_url: Some("https://security.microsoft.com/"),
            depends_on: &["perception-agents"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        let checks = readiness(ctx).await?;
        Ok(if checks.iter().all(|c| c.ok) {
            Inspection::Done { evidence: format!("Perception is ready. {}", checks.iter().map(|c| c.line.as_str()).collect::<Vec<_>>().join(" ")) }
        } else {
            Inspection::Needed { changes: checks.iter().filter(|c| !c.ok).map(|c| c.line.clone()).collect() }
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        // Nothing to change here: what is missing is listed for you.
        let missing: Vec<String> = readiness(ctx).await?.into_iter().filter(|c| !c.ok).map(|c| c.line).collect();
        if missing.is_empty() {
            return Ok("Perception is ready.".into());
        }
        Err(format!("{NEEDS_PORTAL} Perception is not ready yet. {} Then choose Continue hydrating.", missing.join(" ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_names_match_with_or_without_spaces_but_not_the_security_copilot_agents() {
        assert_eq!(perception_agent("TriageAgent"), Some("Triage Agent"));
        assert_eq!(perception_agent("Triage Agent"), Some("Triage Agent"));
        assert_eq!(perception_agent("Recon Agent"), Some("Recon Agent"));
        assert_eq!(perception_agent("Identity Risk Reduction Agent"), Some("Identity Risk Reduction Agent"));
        assert_eq!(perception_agent("Risk Reduction Agent"), Some("Risk Reduction Agent"));
        assert_eq!(perception_agent("Triage Agent (Security Copilot)"), None);
        assert_eq!(perception_agent("helpdesk-agent"), None);
        // The two preview agents, as Entra names their identity and their agent user.
        assert_eq!(perception_agent("Incident Remediation Agent"), Some("Incident Remediation Agent"));
        assert_eq!(perception_agent("Threat Hunting Agent"), Some("Threat Hunting Agent"));
        assert_eq!(perception_agent("ThreatHuntingAgent"), Some("Threat Hunting Agent"));
        assert_eq!(perception_agent("Incident Remediation"), None);
        assert_eq!(PERCEPTION_AGENTS.len(), 12);
    }

    /// Every agent on the list has an access decision of its own in `access`,
    /// also when the decision is to grant nothing: a name added to the list
    /// without one fails here.
    #[test]
    fn every_agent_on_the_list_has_an_access_decision_of_its_own() {
        for name in PERCEPTION_AGENTS {
            assert!(access(name).is_some(), "{name} is in PERCEPTION_AGENTS but has no arm in access(): decide what it is granted (or that it is granted nothing), with the evidence");
            assert_eq!(extra_grants(name), access(name).unwrap(), "{name}");
        }
        // A name that is not one of Perception's agents has no decision, and is granted nothing.
        assert_eq!(access("helpdesk-agent"), None);
        assert_eq!(access("Triage Agent (Security Copilot)"), None);
        assert!(extra_grants("helpdesk-agent").is_empty());
        // The four agents the app grants to, and nothing for the other eight.
        let granted: Vec<&str> = PERCEPTION_AGENTS.iter().copied().filter(|name| !extra_grants(name).is_empty()).collect();
        assert_eq!(granted, ["Attack Investigation Agent", "Recon Agent", "Risk Reduction Agent", "Web App Risk Reduction Agent"]);
        // The agents whose agent user Perception's setup gives a Defender role are on the list too.
        assert_eq!(DEFENDER_ROLE_AGENTS.len(), 9);
        for name in DEFENDER_ROLE_AGENTS {
            assert!(PERCEPTION_AGENTS.contains(name), "{name}");
        }
        for name in ["Recon Agent", "Web App Pen Test Agent", "Identity Risk Reduction Agent"] {
            assert!(!DEFENDER_ROLE_AGENTS.contains(&name), "{name}");
        }
    }

    #[test]
    fn the_preview_agents_need_no_grant_and_are_optional_until_set_up() {
        for name in PREVIEW_AGENTS {
            assert!(PERCEPTION_AGENTS.contains(name), "{name}");
            assert!(extra_grants(name).is_empty(), "the app grants {name} nothing");
        }
        assert_eq!(agent_team("Incident Remediation Agent"), Some("green"));
        assert_eq!(agent_team("Threat Hunting Agent"), Some("blue"));
        // Set up: paired with their agent users, in the list's order, and no longer named as missing.
        let identities = vec![
            json!({"id": "sp-remediate", "displayName": "Incident Remediation Agent", "accountEnabled": true}),
            json!({"id": "sp-hunt", "displayName": "Threat Hunting Agent", "accountEnabled": true}),
            json!({"id": "sp-triage", "displayName": "Triage Agent", "accountEnabled": true}),
        ];
        let users = vec![
            json!({"id": "u-hunt", "displayName": "Threat Hunting Agent", "accountEnabled": true, "identityParentId": "sp-hunt"}),
            json!({"id": "u-remediate", "displayName": "Incident Remediation Agent", "accountEnabled": true, "identityParentId": "sp-remediate"}),
        ];
        let found = match_agents(&identities, &users);
        assert_eq!(found.iter().map(|a| a.agent).collect::<Vec<_>>(), ["Triage Agent", "Threat Hunting Agent", "Incident Remediation Agent"]);
        assert_eq!(found[1].user.as_ref().map(|u| u.id.as_str()), Some("u-hunt"));
        assert_eq!(found[2].user.as_ref().map(|u| u.id.as_str()), Some("u-remediate"));
        assert!(preview_not_set_up(&found).is_empty());
        // Not set up: named, with where to set them up; the grant step has nothing waiting for them.
        let found = match_agents(&identities[2..], &[]);
        assert_eq!(preview_not_set_up(&found), ["Incident Remediation Agent", "Threat Hunting Agent"]);
        assert!(!not_set_up(&found).iter().any(|name| PREVIEW_AGENTS.contains(name)));
        assert_eq!(
            preview_line("Threat Hunting Agent"),
            "Not set up (optional, in preview): Threat Hunting Agent. When your tenant offers it, set it up in Perception > Agents > Threat Hunting Agent; the app has nothing to grant it."
        );
    }

    #[test]
    fn agent_users_are_paired_with_their_identity() {
        let identities = vec![
            json!({"id": "sp-recon", "displayName": "Recon Agent", "accountEnabled": true}),
            json!({"id": "sp-ai", "displayName": "Attack Investigation Agent", "accountEnabled": true}),
            json!({"id": "sp-old", "displayName": "Triage Agent (Security Copilot)", "accountEnabled": true}),
            json!({"id": "sp-triage", "displayName": "TriageAgent", "accountEnabled": false}),
        ];
        let users = vec![json!({"id": "u-ai", "displayName": "Attack Investigation Agent", "accountEnabled": true, "identityParentId": "sp-ai"})];
        let found = match_agents(&identities, &users);
        let names: Vec<&str> = found.iter().map(|a| a.agent).collect();
        assert_eq!(names, ["Triage Agent", "Attack Investigation Agent", "Recon Agent"]);
        assert!(!found[0].identity.enabled);
        assert_eq!(found[1].user.as_ref().map(|u| u.id.as_str()), Some("u-ai"));
        assert!(found[2].user.is_none());
        assert_eq!(duplicates(&found), None);
    }

    #[test]
    fn two_identities_with_one_agent_name_hold_back_only_that_agents_grants() {
        // An agent the app grants nothing to: a switched-off leftover beside
        // the live one is set aside, and nothing is held back.
        let identities = vec![
            json!({"id": "sp-triage", "displayName": "Triage Agent", "accountEnabled": true}),
            json!({"id": "sp-triage-old", "displayName": "Triage Agent", "accountEnabled": false}),
        ];
        let found = match_agents(&identities, &[]);
        assert_eq!(found.len(), 1);
        assert_eq!(duplicates(&found), None);
        // Two enabled ones of an agent with no grants: nothing to hold back either.
        let identities = vec![
            json!({"id": "sp-triage", "displayName": "Triage Agent", "accountEnabled": true}),
            json!({"id": "sp-team", "displayName": "triage-agent", "accountEnabled": true}),
        ];
        assert_eq!(duplicates(&match_agents(&identities, &[])), None);
        // Recon gets grants: a disabled identity may be Perception's own, so
        // it is never dropped in favour of an enabled look-alike.
        let identities = vec![
            json!({"id": "sp-recon", "displayName": "Recon Agent", "accountEnabled": false}),
            json!({"id": "sp-team", "displayName": "recon-agent", "accountEnabled": true}),
            json!({"id": "sp-risk", "displayName": "Risk Reduction Agent", "accountEnabled": true}),
        ];
        let found = match_agents(&identities, &[]);
        assert_eq!(ambiguous(&found), vec!["Recon Agent"]);
        let reason = duplicates(&found).expect("duplicates named");
        assert!(reason.contains("Recon Agent (sp-recon (disabled), sp-team)"), "{reason}");
        assert!(reason.contains("The other agents get their access as usual"));
        assert!(!reason.contains("delete"));
        assert_eq!(clear(&found).iter().map(|a| a.agent).collect::<Vec<_>>(), vec!["Risk Reduction Agent"]);
    }

    #[test]
    fn recon_needs_eight_graph_permissions_and_four_azure_roles() {
        let grants = extra_grants("Recon Agent");
        assert_eq!(grants.iter().filter(|(_, g)| matches!(g, Grant::GraphPermission(_))).count(), 8);
        assert_eq!(grants.iter().filter(|(_, g)| matches!(g, Grant::Azure { .. })).count(), 4);
        assert!(grants.iter().all(|(h, _)| *h == Holder::Identity));
        assert_eq!(
            extra_grants("Attack Investigation Agent"),
            vec![
                (Holder::User, Grant::Directory { role: ENTRA_SECURITY_READER, name: "Security Reader" }),
                (Holder::User, Grant::Workspace { role: AZ_SENTINEL_READER, name: "Microsoft Sentinel Reader" }),
            ],
            "Microsoft Learn: Security Reader for app governance alerts, Sentinel Reader on workspaces outside unified RBAC"
        );
        // Perception signs in to Azure as the agent user; Microsoft Learn names the identity.
        assert_eq!(
            extra_grants("Web App Risk Reduction Agent"),
            vec![(Holder::Identity, Grant::Azure { role: AZ_READER, name: "Reader" }), (Holder::User, Grant::Azure { role: AZ_READER, name: "Reader" })],
            "Reader on the subscription with the web app, for the identity and the agent user"
        );
        assert_eq!(azure_role_name(AZ_SENTINEL_READER), Some("Microsoft Sentinel Reader"));
        assert_eq!(
            extra_grants("Risk Reduction Agent"),
            vec![
                (Holder::Identity, Grant::Directory { role: ENTRA_SECURITY_READER, name: "Security Reader" }),
                (Holder::User, Grant::Directory { role: ENTRA_SECURITY_READER, name: "Security Reader" }),
            ],
            "Security Reader for the identity and the agent user"
        );
        assert!(extra_grants("Triage Agent").is_empty());
        // Only read permissions, never a write.
        assert!(RECON_GRAPH_PERMISSIONS.iter().all(|p| p.contains(".Read.")));
    }

    /// Each grant has a name of its own on the lab's record: where the
    /// identity and the agent user of one agent get the same role, the agent
    /// user's says so. The names labs' records already hold stay as they are.
    #[test]
    fn the_identitys_grant_and_the_agent_users_grant_have_names_of_their_own() {
        let reader = Grant::Azure { role: AZ_READER, name: "Reader" };
        let identity = grant_label("Web App Risk Reduction Agent", Holder::Identity, &reader);
        let user = grant_label("Web App Risk Reduction Agent", Holder::User, &reader);
        assert_eq!(identity, "Azure Reader on the lab subscription for Perception's Web App Risk Reduction Agent");
        assert_eq!(user, "Azure Reader on the lab subscription for the agent user of Perception's Web App Risk Reduction Agent");
        // An agent whose agent user alone gets a grant keeps the name its records hold.
        let security = Grant::Directory { role: ENTRA_SECURITY_READER, name: "Security Reader" };
        assert_eq!(grant_label("Attack Investigation Agent", Holder::User, &security), "Entra Security Reader for Perception's Attack Investigation Agent");
        // The Risk Reduction Agent's identity keeps the name its records hold; its agent user's grant has its own.
        assert_eq!(grant_label("Risk Reduction Agent", Holder::Identity, &security), "Entra Security Reader for Perception's Risk Reduction Agent");
        assert_eq!(grant_label("Risk Reduction Agent", Holder::User, &security), "Entra Security Reader for the agent user of Perception's Risk Reduction Agent");
        assert_eq!(grant_label("Recon Agent", Holder::Identity, &reader), "Azure Reader on the lab subscription for Perception's Recon Agent");
        // No two grants of one agent share a name.
        for agent in PERCEPTION_AGENTS {
            let mut labels: Vec<String> = extra_grants(agent).iter().map(|(holder, grant)| grant_label(agent, *holder, grant)).collect();
            let all = labels.len();
            labels.sort();
            labels.dedup();
            assert_eq!(labels.len(), all, "{agent}: {labels:?}");
        }
        // The lines of the plan and of the readiness check tell them apart too.
        let line = |holder| Missing { agent: "Web App Risk Reduction Agent", holder_id: "x".into(), holder, grant: reader.clone() }.line();
        assert_eq!(line(Holder::Identity), "Azure Reader on the lab subscription → Web App Risk Reduction Agent");
        assert_eq!(line(Holder::User), "Azure Reader on the lab subscription → Web App Risk Reduction Agent's agent user");
    }

    #[test]
    fn an_azure_role_counts_at_its_scope_or_a_parent() {
        let at = |scope: &str| json!({"properties": {"roleDefinitionId": format!("/subscriptions/s1/providers/Microsoft.Authorization/roleDefinitions/{AZ_READER}"), "scope": scope}});
        assert!(covers(&at("/subscriptions/s1"), AZ_READER, "/subscriptions/s1"));
        assert!(covers(&at("/"), AZ_READER, "/subscriptions/s1"));
        assert!(!covers(&at("/providers/Microsoft.Management/managementGroups/mg"), AZ_READER, "/subscriptions/s1"));
        assert!(!covers(&at("/subscriptions/s1/resourceGroups/rg"), AZ_READER, "/subscriptions/s1"));
        assert!(!covers(&at("/subscriptions/s2"), AZ_READER, "/subscriptions/s1"));
        assert!(!covers(&at("/subscriptions/s1"), AZ_SECURITY_READER, "/subscriptions/s1"));
    }

    #[test]
    fn only_enabled_block_policies_aimed_at_agents_count() {
        let ids = vec!["sp-recon".to_owned()];
        let policy = |state: &str, control: &str, conditions: Value| json!({"state": state, "grantControls": {"builtInControls": [control]}, "conditions": conditions});
        let all_agents = json!({"clientApplications": {"includeAgentIdServicePrincipals": ["All"]}});
        assert!(blocks_agents(&policy("enabled", "block", all_agents.clone()), &ids));
        assert!(!blocks_agents(&policy("enabledForReportingButNotEnforced", "block", all_agents.clone()), &ids));
        assert!(!blocks_agents(&policy("enabled", "mfa", all_agents), &ids));
        assert!(blocks_agents(&policy("enabled", "block", json!({"clientApplications": {"includeAgentIdServicePrincipals": ["sp-recon"]}})), &ids));
        assert!(!blocks_agents(&policy("enabled", "block", json!({"clientApplications": {"excludeAgentIdServicePrincipals": ["All"]}})), &ids));
        // A policy for every user is not a policy for agents.
        assert!(!blocks_agents(&policy("enabled", "block", json!({"users": {"includeUsers": ["All"]}})), &ids));
    }
}
