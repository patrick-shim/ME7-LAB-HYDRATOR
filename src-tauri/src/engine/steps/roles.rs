//! Roles: the personas' Entra roles, your own admin roles and subscription
//! Owner, and the Azure roles on the lab.

use super::personas::{selected_personas, upn};
use super::{enc, field};
use crate::api::{Api, ApiError, Method, ARM, GRAPH};
use crate::engine::journal::Change;
use crate::engine::{find_one, pim, Inspection, Reversibility, Step, StepCtx, StepInfo, StepMode, NEEDS_PORTAL};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::time::Duration;

pub mod azure_role {
    pub const CONTRIBUTOR: &str = "b24988ac-6180-42a0-ab88-20f7382dd24c";
    pub const VM_USER_LOGIN: &str = "fb879df8-f326-4884-b1cf-06f3ad86be52";
    pub const VM_ADMIN_LOGIN: &str = "1c0163c0-47e6-4577-8991-ea5c82e286e4";
    pub const DESKTOP_VIRTUALIZATION_USER: &str = "1d18fff3-a72a-46b5-b4a9-0b38a3cd7e63";
    pub const SENTINEL_CONTRIBUTOR: &str = "ab8e14d6-4a74-4a29-9ba8-549422addade";
    pub const SENTINEL_RESPONDER: &str = "3e150937-b8fe-4cfb-8069-0eaf05ecd056";
    pub const OWNER: &str = "8e3af657-a8ff-443c-a75c-2fe8c4bcb635";
    pub const USER_ACCESS_ADMIN: &str = "18d7d88d-d35e-4fb5-a5c3-7773c20a72d9";
    /// Role Based Access Control Administrator: gives roles, like User Access Administrator.
    pub const RBAC_ADMIN: &str = "f58310d9-a9f6-439a-9e8d-f62e7b41a168";
}

pub struct DirectoryRoles;

async fn role_definition_id(api: &dyn Api, display_name: &str) -> Result<Option<String>, String> {
    let url = format!(
        "{GRAPH}/v1.0/roleManagement/directory/roleDefinitions?$filter=displayName%20eq%20'{}'&$select=id,displayName",
        enc(display_name)
    );
    Ok(find_one(api, &url).await?.map(|d| field(&d, "id")))
}

/// A role the principal holds now.
struct Held {
    /// Set when it was only activated from an eligible assignment, which
    /// lasts hours: when it ends (RFC 3339).
    until: Option<String>,
}

impl Held {
    /// When an activation ends, such as "2026-12-26 18:00 UTC".
    fn ends(&self) -> Option<String> {
        let until = self.until.as_deref()?;
        let at = chrono::DateTime::parse_from_rfc3339(until).map(|t| t.with_timezone(&chrono::Utc).format("%Y-%m-%d %H:%M UTC").to_string());
        Some(at.unwrap_or_else(|_| until.to_owned()))
    }
}

fn ends_at(roles: &[String]) -> String {
    format!("Only activated for a while, each ends at the time shown: {}.", roles.join("; "))
}

/// Whether the principal holds the role in the whole tenant: a role held
/// for one administrative unit only does not let the lab's steps through.
async fn active_role(api: &dyn Api, principal: &str, role: &str) -> Result<Option<Held>, String> {
    let url = format!(
        "{GRAPH}/v1.0/roleManagement/directory/roleAssignmentSchedules?$filter=principalId%20eq%20'{principal}'%20and%20roleDefinitionId%20eq%20'{role}'"
    );
    let ends = |held: &Value| held.pointer("/scheduleInfo/expiration/endDateTime").and_then(Value::as_str).map(str::to_owned);
    let now = chrono::Utc::now();
    let held: Vec<Held> = api
        .list(&url)
        .await?
        .iter()
        .filter(|held| matches!(field(held, "directoryScopeId").as_str(), "/" | ""))
        // One that ended but is listed still is not held.
        .filter(|held| ends(held).and_then(|e| chrono::DateTime::parse_from_rfc3339(&e).ok()).is_none_or(|e| e > now))
        .map(|held| Held { until: field(held, "assignmentType").eq_ignore_ascii_case("Activated").then(|| ends(held).unwrap_or_default()).filter(|e| !e.is_empty()) })
        .collect();
    // An assignment next to an activation is the one that lasts.
    let lasting = held.iter().position(|h| h.until.is_none()).unwrap_or(0);
    Ok(held.into_iter().nth(lasting))
}

async fn has_active_role(api: &dyn Api, principal: &str, role: &str) -> Result<bool, String> {
    Ok(active_role(api, principal, role).await?.is_some())
}

#[async_trait]
impl Step for DirectoryRoles {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "directory-roles", stage: "Identity", title: "Grant time-bound admin roles (PIM)",
            why: "Each persona gets only the Entra roles its job needs, as 30-day assignments in Privileged Identity Management (PIM), or shorter where the tenant's PIM policy caps them, so the roles switch off by themselves and a forgotten lab loses its privileges.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/entra/id-governance/privileged-identity-management/pim-configure",
            portal_url: Some("https://entra.microsoft.com/#view/Microsoft_Azure_PIMCommon/CommonMenuBlade/~/quickStart"),
            depends_on: &["personas"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        let mut needed = Vec::new();
        let mut short = Vec::new();
        for persona in selected_personas(ctx) {
            let principal = ctx.output(&format!("user:{}", persona.alias))?;
            for role in persona.directory_roles {
                let Some(role_id) = role_definition_id(ctx.api, role).await? else { continue };
                let held = match &principal {
                    Some(p) => active_role(ctx.api, p, &role_id).await?,
                    None => None,
                };
                match held {
                    None => needed.push(format!("{role} → {}", upn(ctx, persona))),
                    Some(held) => short.extend(held.ends().map(|at| format!("{role} → {} ({at})", upn(ctx, persona)))),
                }
            }
        }
        Ok(if needed.is_empty() {
            Inspection::Done {
                evidence: if short.is_empty() { "All persona roles are active.".into() } else { format!("All persona roles are active. {} Continue hydrating assigns them again after that.", ends_at(&short)) },
            }
        } else {
            Inspection::Needed { changes: needed }
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let mut granted = 0;
        let mut skipped = Vec::new();
        let mut waiting = Vec::new();
        // The shortest assignment the tenant's PIM policy allowed.
        let mut shortest = 0;
        for persona in selected_personas(ctx) {
            let principal = ctx.require_output(&format!("user:{}", persona.alias))?;
            for role in persona.directory_roles {
                let Some(role_id) = role_definition_id(ctx.api, role).await? else {
                    skipped.push(role.to_string());
                    continue;
                };
                if has_active_role(ctx.api, &principal, &role_id).await? {
                    continue;
                }
                let body = |duration: &str| json!({
                    "action": "adminAssign",
                    "principalId": principal,
                    "roleDefinitionId": role_id,
                    "directoryScopeId": "/",
                    "justification": crate::engine::naming::named(&ctx.lab.lab_id, format!("ME7 lab {} persona", ctx.lab.lab_id)),
                    "scheduleInfo": {
                        "startDateTime": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                        "expiration": { "type": "afterDuration", "duration": duration }
                    }
                });
                // New users can take a moment to replicate to PIM; a PIM
                // policy may cap active assignments below 30 days.
                let url = format!("{GRAPH}/v1.0/roleManagement/directory/roleAssignmentScheduleRequests");
                let durations = ["P30D", "P15D", "P7D", "P1D"];
                let mut duration = 0;
                let mut attempt = 0;
                let entry = ctx.record_first(&Change::RoleAssigned {
                    label: format!("{role} for {}", upn(ctx, persona)),
                    principal_id: principal.clone(),
                    role_definition_id: role_id.clone(),
                })?;
                let who = format!("{role} for {}", upn(ctx, persona));
                let answer = loop {
                    attempt += 1;
                    match ctx.api.call(Method::Post, &url, Some(body(durations[duration]))).await {
                        Ok(answer) => break Some(answer),
                        // PIM answers 404 RoleAssignmentDoesNotExist until a new
                        // user reaches it, which can take a few minutes.
                        Err(e) if attempt <= PIM_REPLICATION_WAITS.len() && not_in_pim_yet(&e) => {
                            ctx.note(format!("Waiting for {} to reach Entra PIM (attempt {attempt} of {})…", upn(ctx, persona), PIM_REPLICATION_WAITS.len()));
                            crate::engine::stop::pause(&ctx.lab.lab_id, Duration::from_secs(PIM_REPLICATION_WAITS[attempt - 1])).await?;
                        }
                        Err(ApiError::Failed(m)) if duration + 1 < durations.len() && pim_duration_refused(&m) => {
                            duration += 1;
                        }
                        Err(e) => {
                            ctx.abandon(entry, &e)?;
                            if pim::already_asked(&e) {
                                break None;
                            }
                            return Err(pim_rule_refusal(&e.to_string(), role, &who).unwrap_or_else(|| format!("{who}: {e}")));
                        }
                    }
                };
                match answer.map(|a| pim::check(&a, pim::Asked::Assign)).transpose() {
                    Ok(None | Some(pim::State::Waiting)) => {
                        waiting.push(who);
                        continue;
                    }
                    Ok(Some(_)) => {}
                    Err(why) => {
                        ctx.journal.discard(entry)?;
                        return Err(format!("{who}: {why}"));
                    }
                }
                granted += 1;
                shortest = shortest.max(duration);
            }
        }
        if !waiting.is_empty() {
            return Err(pim::approve(&waiting));
        }
        let mut message = match ["30 days", "15 days", "7 days", "1 day"][shortest] {
            _ if granted == 0 => "Every persona role was already active.".to_owned(),
            "30 days" => format!("Granted {granted} role assignment(s) for 30 days."),
            days => format!(
                "Granted {granted} role assignment(s). This tenant's PIM policy allows active assignments of at most {days}, so some roles end after {days}: choose Continue hydrating then to renew them."
            ),
        };
        if !skipped.is_empty() {
            message.push_str(&format!(" Not available in this tenant: {}.", skipped.join(", ")));
        }
        Ok(message)
    }
}

/// Seconds to wait between PIM tries while a new user replicates: about four
/// minutes in all.
#[cfg(not(test))]
const PIM_REPLICATION_WAITS: [u64; 6] = [10, 20, 30, 40, 60, 60];

#[cfg(test)]
const PIM_REPLICATION_WAITS: [u64; 6] = [0; 6];

/// The Entra PIM role settings, besides the longest duration, that can
/// refuse an active assignment, and what each asks for.
const PIM_RULES: &[(&str, &str)] = &[
    ("TicketingRule", "a ticket number"),
    ("MfaRule", "multifactor authentication"),
    ("AuthenticationContextRule", "a Conditional Access authentication context"),
    ("ApprovalRule", "an approval"),
    ("JustificationRule", "a justification"),
];

/// A refusal that names one of those settings: a shorter duration cannot
/// help, and Microsoft's own text does not say where to change it. `who` is
/// the role and whom it is for.
fn pim_rule_refusal(error: &str, role: &str, who: &str) -> Option<String> {
    let (_, asks) = PIM_RULES.iter().find(|(rule, _)| error.contains(rule))?;
    Some(format!(
        "{who}: this tenant's Entra PIM settings for {role} ask for {asks} on an active assignment, which the app cannot give. In the Entra admin center, open Privileged Identity Management > Microsoft Entra roles > Settings > {role} and turn that off under Assignment (or assign the role there yourself), then choose Continue hydrating. Microsoft said: {}",
        crate::engine::readable_message(error)
    ))
}

/// A refusal a shorter duration can answer: PIM names its expiration rule, or
/// refuses the policy without naming any rule.
fn pim_duration_refused(error: &str) -> bool {
    error.contains("ExpirationRule") || (error.contains("PolicyValidationFailed") && !PIM_RULES.iter().any(|(rule, _)| error.contains(rule)))
}

/// True when PIM does not know the principal yet. Every HTTP 404 is
/// [ApiError::NotFound]; older paths carried it in a failure message.
fn not_in_pim_yet(e: &ApiError) -> bool {
    match e {
        ApiError::NotFound(_) => true,
        ApiError::Failed(m) => m.contains("does not exist") || m.contains("DoesNotExist") || m.contains("NotFound"),
        _ => false,
    }
}

/// Roles the operator (the signed-in admin) needs explicitly, even as Global
/// Administrator: Perception, Purview pay-as-you-go and agent identities
/// check for these by name.
pub const OPERATOR_ROLES: &[&str] = &["Billing Administrator", "Security Administrator", "AI Administrator", "Agent ID Administrator"];

pub struct OperatorRoles;

pub(crate) const OWNER_LABEL: &str = "Owner on the lab subscription for you (operator)";

/// The operator signs in to the lab VM as an admin and works in Sentinel,
/// like the security admin persona.
pub const OPERATOR_AZURE_ROLES: &[&str] = &[azure_role::VM_ADMIN_LOGIN, azure_role::DESKTOP_VIRTUALIZATION_USER, azure_role::SENTINEL_CONTRIBUTOR];

/// The note on the PIM request for each operator role this lab gives: how
/// any computer tells the lab's grant from one you held before.
pub(crate) fn operator_justification(lab_id: &str) -> String {
    crate::engine::naming::named(lab_id, format!("ME7 lab {lab_id} operator"))
}

pub(crate) async fn operator_id(ctx: &StepCtx<'_>) -> Result<String, String> {
    let me = ctx.api.call(Method::Get, &format!("{GRAPH}/v1.0/me?$select=id"), None).await?;
    me.get("id").and_then(Value::as_str).map(str::to_owned).ok_or_else(|| "Microsoft Graph did not return your account id.".into())
}

impl OperatorRoles {
    async fn me(ctx: &StepCtx<'_>) -> Result<String, String> {
        let me = ctx.api.call(Method::Get, &format!("{GRAPH}/v1.0/me?$select=id"), None).await?;
        Ok(field(&me, "id"))
    }

    pub(crate) async fn owns_subscription(ctx: &StepCtx<'_>, me: &str) -> Result<bool, String> {
        let url = format!(
            "{ARM}/subscriptions/{}/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01&$filter=assignedTo('{me}')",
            ctx.lab.subscription_id
        );
        let assignments = ctx.api.list(&url).await?;
        // Owner on the subscription itself or above it; Owner on one
        // resource group does not count.
        let subscription = format!("/subscriptions/{}", ctx.lab.subscription_id).to_ascii_lowercase();
        let owns = assignments.iter().any(|a| {
            let scope = a.pointer("/properties/scope").and_then(Value::as_str).unwrap_or_default().to_ascii_lowercase();
            let covers = scope == subscription || scope == "/" || scope.starts_with("/providers/microsoft.management/managementgroups/");
            covers && a.pointer("/properties/roleDefinitionId").and_then(Value::as_str).is_some_and(|d| d.to_ascii_lowercase().ends_with(azure_role::OWNER))
        });
        // The Owner this lab gave you, made while another computer ran the
        // lab: recorded here too, so Dehydrate here can offer to undo it.
        let name = role_assignment_name(&ctx.lab.lab_id, me, azure_role::OWNER);
        if ctx.step_id == "operator-roles" && assignments.iter().any(|a| a.get("name").and_then(Value::as_str).is_some_and(|n| n.eq_ignore_ascii_case(&name))) {
            ctx.adopt(OWNER_LABEL, &Self::owner_url(ctx, me), None)?;
        }
        Ok(owns)
    }

    fn owner_url(ctx: &StepCtx<'_>, me: &str) -> String {
        format!(
            "{ARM}/subscriptions/{}/providers/Microsoft.Authorization/roleAssignments/{}?api-version=2022-04-01",
            ctx.lab.subscription_id,
            role_assignment_name(&ctx.lab.lab_id, me, azure_role::OWNER)
        )
    }
}

#[async_trait]
impl Step for OperatorRoles {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "operator-roles", stage: "Preflight", title: "Give your admin account the roles the lab needs",
            why: "Your admin account is a lab identity, the one colleagues usually work in. Perception, Purview and agent identity setup check for these roles by name (Security, Billing, AI and Agent ID Administrator), even for a Global Administrator, and Perception needs Owner on the subscription. Roles you already hold are left alone; roles the app adds are removed when you dehydrate.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/entra/identity/role-based-access-control/permissions-reference",
            portal_url: Some("https://entra.microsoft.com/#view/Microsoft_AAD_IAM/AllRolesBlade"),
            depends_on: &[], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        let me = Self::me(ctx).await?;
        let mut needed = vec![];
        let mut held = vec![];
        let mut short = vec![];
        for role in OPERATOR_ROLES {
            let Some(id) = role_definition_id(ctx.api, role).await? else {
                held.push(format!("{role} (not offered in this tenant, skipped)"));
                continue;
            };
            match active_role(ctx.api, &me, &id).await? {
                Some(has) => {
                    held.push(format!("{role} (already held)"));
                    short.extend(has.ends().map(|at| format!("{role} ({at})")));
                }
                None => needed.push(format!("Assign {role} to you")),
            }
        }
        if !Self::owns_subscription(ctx, &me).await? {
            needed.push("Owner on the lab subscription (the lab's Azure resources, their role assignments and Perception need it; Global Administrator does not include Azure access)".into());
        }
        Ok(if needed.is_empty() {
            let all = format!("You hold every role the lab needs: {}; Owner on the subscription.", held.join(", "));
            Inspection::Done { evidence: if short.is_empty() { all } else { format!("{all} {}", ends_at(&short)) } }
        } else {
            Inspection::Needed { changes: needed }
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let me = Self::me(ctx).await?;
        let mut report = vec![];
        let mut waiting = vec![];
        for role in OPERATOR_ROLES {
            let Some(role_id) = role_definition_id(ctx.api, role).await? else {
                report.push(format!("{role}: not offered in this tenant"));
                continue;
            };
            if has_active_role(ctx.api, &me, &role_id).await? {
                report.push(format!("{role}: already held"));
                continue;
            }
            // PIM policies cap active assignments per role; use the longest one allowed.
            let entry = ctx.record_first(&Change::RoleAssigned { label: format!("{role} for you (operator)"), principal_id: me.clone(), role_definition_id: role_id.clone() })?;
            let mut assigned = None;
            for duration in ["P365D", "P180D", "P90D", "P30D", "P15D"] {
                let body = json!({
                    "action": "adminAssign",
                    "principalId": me,
                    "roleDefinitionId": role_id,
                    "directoryScopeId": "/",
                    "justification": operator_justification(&ctx.lab.lab_id),
                    "scheduleInfo": {
                        "startDateTime": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                        "expiration": { "type": "afterDuration", "duration": duration }
                    }
                });
                match ctx.api.call(Method::Post, &format!("{GRAPH}/v1.0/roleManagement/directory/roleAssignmentScheduleRequests"), Some(body)).await {
                    Ok(answer) => {
                        match pim::check(&answer, pim::Asked::Assign) {
                            Ok(pim::State::Waiting) => waiting.push(role.to_string()),
                            Ok(_) => {}
                            Err(why) => {
                                ctx.journal.discard(entry)?;
                                return Err(format!("{role}: {why}"));
                            }
                        }
                        assigned = Some(duration);
                        break;
                    }
                    Err(ApiError::Failed(m)) if pim_duration_refused(&m) => continue,
                    Err(e) => {
                        ctx.abandon(entry, &e)?;
                        if pim::already_asked(&e) {
                            waiting.push(role.to_string());
                            break;
                        }
                        return Err(pim_rule_refusal(&e.to_string(), role, role).unwrap_or_else(|| format!("{role}: {e}")));
                    }
                }
            }
            if waiting.last().is_some_and(|w| w == role) {
                continue;
            }
            let Some(duration) = assigned else {
                // Every duration was refused by the PIM policy: nothing was assigned.
                ctx.journal.discard(entry)?;
                return Err(format!("{role}: this tenant's PIM policy allows no active assignment of 15 days or more. Activate the role in Entra PIM yourself, then choose Continue hydrating."));
            };
            let days = duration.trim_start_matches('P').trim_end_matches('D');
            report.push(format!("{role}: assigned for {days} days"));
        }
        if Self::owns_subscription(ctx, &me).await? {
            report.push("Owner on the subscription: already held".into());
        } else {
            let url = Self::owner_url(ctx, &me);
            let body = json!({ "properties": {
                "roleDefinitionId": format!("/subscriptions/{}/providers/Microsoft.Authorization/roleDefinitions/{}", ctx.lab.subscription_id, azure_role::OWNER),
                "principalId": me, "principalType": "User"
            }});
            let entry = ctx.record_first(&Change::Created { label: OWNER_LABEL.into(), delete_url: url.clone(), purge_url: None })?;
            let result = ctx.api.call(Method::Put, &url, Some(body)).await;
            if let Err(e) = &result {
                ctx.abandon(entry, e)?;
            }
            match result {
                Ok(_) => {
                    report.push("Owner on the subscription: assigned".into());
                }
                Err(ApiError::Permission(_)) => {
                    return Err(format!(
                        "{NEEDS_PORTAL} {}. You are not allowed to grant yourself Owner on this subscription. Ask a subscription Owner to add you as Owner (Azure portal > Subscriptions > the lab subscription > Access control (IAM) > Add role assignment > Owner), then choose Continue hydrating.",
                        report.join("; ")
                    ));
                }
                Err(e) => return Err(e.to_string()),
            }
        }
        if !waiting.is_empty() {
            return Err(pim::approve(&waiting));
        }
        Ok(report.join("; "))
    }
}

pub struct AzureRoles;

pub(crate) fn role_assignment_name(lab_id: &str, principal: &str, role: &str) -> String {
    // Deterministic GUID per (lab, principal, role) so re-runs are idempotent.
    uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, crate::engine::naming::named(lab_id, format!("me7lab|{lab_id}|{principal}|{role}")).as_bytes()).to_string()
}

#[async_trait]
impl Step for AzureRoles {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "azure-roles", stage: "Azure", title: "Grant Azure roles on the lab resource group",
            why: "Global Admin is not an Azure role. Personas get only the Azure access their job needs, scoped to the lab resource group: VM sign-in for users, Sentinel roles for the SOC personas. Your admin account gets VM administrator sign-in, desktop access and Sentinel Contributor, so you can use the lab VM and Sentinel yourself.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/azure/role-based-access-control/rbac-and-directory-admin-roles",
            portal_url: None,
            depends_on: &["resource-group", "personas"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        let mut needed = Vec::new();
        for persona in selected_personas(ctx) {
            let principal = ctx.output(&format!("user:{}", persona.alias))?;
            for role in persona.azure_roles {
                let exists = match &principal {
                    Some(p) => ctx.api.get_opt(&self.url(ctx, p, role)).await?.is_some(),
                    None => false,
                };
                if !exists {
                    needed.push(format!("{} → {}", role_label(role), upn(ctx, persona)));
                }
            }
        }
        let me = operator_id(ctx).await?;
        for role in OPERATOR_AZURE_ROLES {
            if ctx.api.get_opt(&self.url(ctx, &me, role)).await?.is_none() {
                needed.push(format!("{} → you (operator)", role_label(role)));
            }
        }
        Ok(if needed.is_empty() {
            Inspection::Done { evidence: "All persona and operator Azure roles exist.".into() }
        } else {
            Inspection::Needed { changes: needed }
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let mut count = 0;
        for persona in selected_personas(ctx) {
            let principal = ctx.require_output(&format!("user:{}", persona.alias))?;
            for role in persona.azure_roles {
                let url = self.url(ctx, &principal, role);
                if ctx.api.get_opt(&url).await?.is_some() {
                    continue;
                }
                let body = json!({ "properties": {
                    "roleDefinitionId": format!("/subscriptions/{}/providers/Microsoft.Authorization/roleDefinitions/{role}", ctx.lab.subscription_id),
                    "principalId": principal,
                    "principalType": "User"
                }});
                let mut attempt = 0;
                loop {
                    attempt += 1;
                    match ctx.api.call(Method::Put, &url, Some(body.clone())).await {
                        Ok(_) => break,
                        // New Entra users take a minute or two to reach Azure RBAC.
                        Err(ApiError::Failed(m)) if attempt < 8 && m.contains("PrincipalNotFound") => {
                            crate::engine::stop::pause(&ctx.lab.lab_id, Duration::from_secs(15)).await?;
                        }
                        Err(e) => return Err(e.to_string()),
                    }
                }
                ctx.record(Change::Created {
                    label: format!("{} for {}", role_label(role), upn(ctx, persona)),
                    delete_url: url,
                    purge_url: None,
                })?;
                count += 1;
            }
        }
        let me = operator_id(ctx).await?;
        for role in OPERATOR_AZURE_ROLES {
            let url = self.url(ctx, &me, role);
            if ctx.api.get_opt(&url).await?.is_some() {
                continue;
            }
            let body = json!({ "properties": {
                "roleDefinitionId": format!("/subscriptions/{}/providers/Microsoft.Authorization/roleDefinitions/{role}", ctx.lab.subscription_id),
                "principalId": me, "principalType": "User"
            }});
            ctx.api.call(Method::Put, &url, Some(body)).await?;
            ctx.record(Change::Created { label: format!("{} for you (operator)", role_label(role)), delete_url: url, purge_url: None })?;
            count += 1;
        }
        Ok(format!("Created {count} Azure role assignment(s)."))
    }
}

impl AzureRoles {
    fn url(&self, ctx: &StepCtx<'_>, principal: &str, role: &str) -> String {
        format!(
            "{}/providers/Microsoft.Authorization/roleAssignments/{}?api-version=2022-04-01",
            ctx.lab.rg_url(),
            role_assignment_name(&ctx.lab.lab_id, principal, role)
        )
    }
}

fn role_label(role: &str) -> &'static str {
    match role {
        azure_role::CONTRIBUTOR => "Contributor",
        azure_role::VM_USER_LOGIN => "Virtual Machine User Login",
        azure_role::VM_ADMIN_LOGIN => "Virtual Machine Administrator Login",
        azure_role::DESKTOP_VIRTUALIZATION_USER => "Desktop Virtualization User",
        azure_role::SENTINEL_CONTRIBUTOR => "Microsoft Sentinel Contributor",
        azure_role::SENTINEL_RESPONDER => "Microsoft Sentinel Responder",
        _ => "Azure role",
    }
}
