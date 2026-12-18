//! The foundation recipe (milestone M2): identities, roles, Azure landing zone,
//! and an Entra-joined, Intune-enrolled Windows 11 session host.
//!
//! Names and IDs are never hardcoded to a tenant: everything comes from the
//! [`LabContext`] or is looked up at run time (role definitions by display name,
//! SKUs from the tenant's own subscriptions).

use super::journal::Change;
use super::{find_one, Inspection, Reversibility, Step, StepCtx, StepInfo, StepMode, NEEDS_PORTAL};
use crate::api::{Api, ApiError, Method, ARM, GRAPH};
use async_trait::async_trait;
use base64::Engine as _;
use serde_json::{json, Value};
use std::time::Duration;

pub struct Persona {
    pub alias: &'static str,
    pub display_name: &'static str,
    pub purpose: &'static str,
    /// Entra built-in role display names, resolved per tenant at run time.
    pub directory_roles: &'static [&'static str],
    /// Azure built-in role definition GUIDs (identical in every tenant).
    pub azure_roles: &'static [&'static str],
}

pub mod azure_role {
    pub const CONTRIBUTOR: &str = "b24988ac-6180-42a0-ab88-20f7382dd24c";
    pub const VM_USER_LOGIN: &str = "fb879df8-f326-4884-b1cf-06f3ad86be52";
    pub const VM_ADMIN_LOGIN: &str = "1c0163c0-47e6-4577-8991-ea5c82e286e4";
    pub const DESKTOP_VIRTUALIZATION_USER: &str = "1d18fff3-a72a-46b5-b4a9-0b38a3cd7e63";
    pub const SENTINEL_CONTRIBUTOR: &str = "ab8e14d6-4a74-4a29-9ba8-549422addade";
    pub const SENTINEL_RESPONDER: &str = "3e150937-b8fe-4cfb-8069-0eaf05ecd056";
    pub const OWNER: &str = "8e3af657-a8ff-443c-a75c-2fe8c4bcb635";
}

pub const PERSONAS: &[Persona] = &[
    Persona { alias: "lab-secadmin", display_name: "Lab Security Admin", purpose: "Perception setup, Defender, iSOC", directory_roles: &["Security Administrator"], azure_roles: &[azure_role::SENTINEL_CONTRIBUTOR] },
    Persona { alias: "lab-analyst", display_name: "Lab SOC Analyst", purpose: "Investigations, Perception run/view", directory_roles: &["Security Reader"], azure_roles: &[azure_role::SENTINEL_RESPONDER] },
    Persona { alias: "lab-aiadmin", display_name: "Lab AI Admin", purpose: "Agent 365, agent identities, Foundry", directory_roles: &["AI Administrator", "Agent ID Administrator"], azure_roles: &[] },
    Persona { alias: "lab-compliance", display_name: "Lab Compliance Admin", purpose: "Purview, DSPM for AI, DLP", directory_roles: &["Compliance Administrator"], azure_roles: &[] },
    Persona { alias: "lab-endpoint", display_name: "Lab Endpoint Admin", purpose: "Intune, Global Secure Access, VM admin", directory_roles: &["Intune Administrator", "Global Secure Access Administrator"], azure_roles: &[azure_role::VM_ADMIN_LOGIN, azure_role::DESKTOP_VIRTUALIZATION_USER] },
    Persona { alias: "lab-billing", display_name: "Lab Billing Admin", purpose: "Purview and Perception pay-as-you-go", directory_roles: &["Billing Administrator"], azure_roles: &[azure_role::CONTRIBUTOR] },
    Persona { alias: "lab-user1", display_name: "Lab User 1", purpose: "Signs in to the VM, runs local agents", directory_roles: &[], azure_roles: &[azure_role::VM_USER_LOGIN, azure_role::DESKTOP_VIRTUALIZATION_USER] },
    Persona { alias: "lab-user2", display_name: "Lab User 2", purpose: "Second end user for sharing and DLP tests", directory_roles: &[], azure_roles: &[azure_role::VM_USER_LOGIN, azure_role::DESKTOP_VIRTUALIZATION_USER] },
];

/// The well-known Intune MDM application ID used for automatic enrollment.
pub const INTUNE_MDM_APP_ID: &str = "0000000a-0000-0000-c000-000000000000";

pub fn catalog() -> Vec<Box<dyn Step>> {
    vec![
        Box::new(super::preflight::Preflight),
        Box::new(OperatorRoles),
        Box::new(LabGroup),
        Box::new(Personas),
        Box::new(Licenses),
        Box::new(TapPolicy),
        Box::new(DirectoryRoles),
        Box::new(MdmScope),
        Box::new(ResourceGroup),
        Box::new(LogAnalytics),
        Box::new(EntraDiagnostics),
        Box::new(Budget),
        Box::new(AzureRoles),
        Box::new(SessionHost),
        Box::new(IntuneEnrollment),
        Box::new(DefenderIntuneConnection),
        Box::new(MdeOnboardingPolicy),
        Box::new(super::secops::SentinelOnboard),
        Box::new(super::secops::DefenderPortalConnect),
        Box::new(super::secops::DefenderUrbac),
        Box::new(super::secops::PerceptionReadiness),
        Box::new(super::secops::Perception),
        Box::new(super::perception::PerceptionAgents),
        Box::new(super::perception::PerceptionReady),
        Box::new(super::juice::JuiceShop),
        Box::new(super::juice::JuiceDns),
        Box::new(super::juice::JuiceDomain),
        Box::new(super::scenarios::ScenarioCloud),
        Box::new(super::scenarios::ScenarioDefender),
        Box::new(super::scenarios::ScenarioSignals),
        Box::new(super::gsa::GsaTenant),
        Box::new(super::gsa::GsaProfiles),
        Box::new(super::gsa::GsaClient),
        Box::new(super::ai_agents::DefenderAiProtection),
        Box::new(super::foundry::FoundryAccount),
        Box::new(super::foundry::FoundryProject),
        Box::new(super::foundry::FoundryModel),
        Box::new(super::foundry::FoundryAccess),
        Box::new(super::foundry::FoundryAgent),
        Box::new(super::mcp::McpServer),
        Box::new(super::mcp::McpGateway),
        Box::new(super::mcp::McpAgentTool),
        Box::new(super::foundry::AgentPublish),
        Box::new(super::foundry::AgentApproval),
        Box::new(super::governance::Agent365),
        Box::new(super::mcp::McpAgent365),
        Box::new(super::governance::PurviewDspm),
        // Last: it waits for you to run an agent on the VM.
        Box::new(super::vm_agents::VmAgents),
        Box::new(super::ai_agents::LocalAgents),
    ]
}

pub fn selected_personas<'a>(ctx: &StepCtx<'a>) -> Vec<&'static Persona> {
    PERSONAS
        .iter()
        .filter(|p| ctx.lab.options.personas.iter().any(|a| a == p.alias))
        .collect()
}

/// Output: the domain the lab's personas were made in. The tenant's default
/// domain can change later (a custom domain made the default): the personas
/// keep their names, so the lab keeps finding them under the old one.
pub const PERSONA_DOMAIN: &str = "personaDomain";

/// The domain of the lab's personas: the one they were made in, else the
/// tenant's default domain.
pub fn persona_domain(outputs_domain: Option<String>, default_domain: &str) -> String {
    outputs_domain.filter(|d| !d.is_empty()).unwrap_or_else(|| default_domain.to_owned())
}

pub fn upn(ctx: &StepCtx<'_>, persona: &Persona) -> String {
    format!("{}@{}", persona.alias, persona_domain(ctx.output(PERSONA_DOMAIN).ok().flatten(), &ctx.lab.default_domain))
}

/// Keeps the domain of the personas the lab has. A lab from before the
/// domain was kept reads it from its first persona. With no persona left,
/// new ones are made in today's default domain.
async fn keep_persona_domain(ctx: &StepCtx<'_>) -> Result<(), String> {
    let mut ids = Vec::new();
    for persona in PERSONAS {
        if let Some(id) = ctx.output(&format!("user:{}", persona.alias))? {
            ids.push(id);
        }
    }
    if !ids.is_empty() && ctx.output(PERSONA_DOMAIN)?.is_some() {
        return Ok(());
    }
    for id in ids {
        if let Some(user) = ctx.api.get_opt(&format!("{GRAPH}/v1.0/users/{id}?$select=userPrincipalName")).await? {
            if let Some((_, domain)) = s(&user, "userPrincipalName").split_once('@') {
                return ctx.set_output(PERSONA_DOMAIN, domain);
            }
        }
    }
    match ctx.lab.default_domain.as_str() {
        "" => Ok(()),
        domain => ctx.set_output(PERSONA_DOMAIN, domain),
    }
}

fn enc(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

fn s(value: &Value, key: &str) -> String {
    value.get(key).and_then(Value::as_str).unwrap_or_default().to_owned()
}

/// Strong random password for accounts nobody signs in to with a password
/// (persona first sign-in uses a Temporary Access Pass; VM uses Entra ID).
pub fn random_password() -> String {
    let a = uuid::Uuid::new_v4().simple().to_string();
    let b = uuid::Uuid::new_v4().simple().to_string().to_uppercase();
    format!("E7!{}{}#", &a[..16], &b[..16])
}

// ---------------------------------------------------------------- identity

pub struct LabGroup;

impl LabGroup {
    async fn find(ctx: &StepCtx<'_>) -> Result<Option<Value>, String> {
        let url = format!("{GRAPH}/v1.0/groups?$filter=displayName%20eq%20'{}'&$select=id,displayName,description", enc(&ctx.lab.group_name()));
        find_one(ctx.api, &url).await
    }

    /// Made by this app for this very lab (on this computer or another).
    fn marked(ctx: &StepCtx<'_>, group: &Value) -> bool {
        s(group, "description") == super::sweep::group_marker(&ctx.lab.lab_id)
    }
}

#[async_trait]
impl Step for LabGroup {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "lab-group", stage: "Identity", title: "Create the lab security group",
            why: "Every persona and device the lab owns goes in one group, so policies can target the lab without touching anyone else in the tenant.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/entra/fundamentals/concept-learn-about-groups",
            portal_url: Some("https://entra.microsoft.com/#view/Microsoft_AAD_IAM/GroupsManagementMenuBlade/~/AllGroups"),
            depends_on: &[], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        let name = ctx.lab.group_name();
        Ok(match LabGroup::find(ctx).await? {
            Some(group) => {
                if ctx.output("groupId")?.as_deref() == Some(&s(&group, "id")) {
                    Inspection::Done { evidence: format!("Group {name} exists ({}).", s(&group, "id")) }
                } else if LabGroup::marked(ctx, &group) {
                    Inspection::Needed { changes: vec![format!("Continue with group {name}, already made for this lab (by an earlier run that was cut off, or on another computer)")] }
                } else {
                    Inspection::Blocked { reason: format!("A group named {name} exists but was not created by this lab.") }
                }
            }
            None => Inspection::Needed { changes: vec![format!("Create security group {name}")] },
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let name = ctx.lab.group_name();
        let label = format!("Group {name}");
        if let Some(group) = LabGroup::find(ctx).await? {
            if !LabGroup::marked(ctx, &group) {
                return Err(format!("A group named {name} exists but was not created by this lab."));
            }
            let id = s(&group, "id");
            ctx.adopt(&label, &format!("{GRAPH}/v1.0/groups/{id}"), Some(&format!("{GRAPH}/v1.0/directory/deletedItems/{id}")))?;
            ctx.set_output("groupId", &id)?;
            return Ok(format!("Continuing with group {name}, already made for this lab."));
        }
        let entry = ctx.pending(
            &label,
            &format!("{GRAPH}/v1.0/groups?$filter=displayName%20eq%20'{}'&$select=id,displayName", enc(&name)),
            Some(("displayName", &name)),
            &format!("{GRAPH}/v1.0/groups/{{id}}"),
            Some(&format!("{GRAPH}/v1.0/directory/deletedItems/{{id}}")),
        )?;
        let group = ctx
            .api
            .call(Method::Post, &format!("{GRAPH}/v1.0/groups"), Some(json!({
                "displayName": name,
                "mailEnabled": false,
                "mailNickname": name.to_lowercase(),
                "securityEnabled": true,
                "description": super::sweep::group_marker(&ctx.lab.lab_id)
            })))
            .await;
        let group = match group {
            Ok(group) => group,
            Err(e) => {
                ctx.abandon(entry, &e)?;
                return Err(e.to_string());
            }
        };
        let id = s(&group, "id");
        ctx.created(entry, &label, &id, &format!("{GRAPH}/v1.0/groups/{{id}}"), Some(&format!("{GRAPH}/v1.0/directory/deletedItems/{{id}}")))?;
        ctx.set_output("groupId", &id)?;
        Ok(format!("Created group {name}."))
    }
}

pub struct Personas;

#[derive(Debug, PartialEq)]
enum PersonaOwner {
    ThisLab,
    OtherLab(String),
    Unmarked,
}

/// Whose a persona account with the lab's name is, by the marker the app
/// sets on the users it creates.
fn persona_owner(ctx: &StepCtx<'_>, user: &Value) -> PersonaOwner {
    let marker = s(user, "employeeType");
    if marker == super::sweep::user_marker(&ctx.lab.lab_id) {
        return PersonaOwner::ThisLab;
    }
    match marker.strip_prefix("E7 Lab ").map(str::trim).filter(|id| !id.is_empty() && !id.contains(' ')) {
        Some(other) => PersonaOwner::OtherLab(other.to_owned()),
        None => PersonaOwner::Unmarked,
    }
}

#[async_trait]
impl Step for Personas {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "personas", stage: "Identity", title: "Create lab personas",
            why: "You exercise the lab as role-scoped admins instead of Global Admin, so you see exactly what each E7 role can do. First sign-in uses a Temporary Access Pass, never a shared password.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/entra/fundamentals/how-to-create-delete-users",
            portal_url: Some("https://entra.microsoft.com/#view/Microsoft_AAD_UsersAndTenants/UserManagementMenuBlade/~/AllUsers"),
            depends_on: &["lab-group"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        let mut missing = Vec::new();
        let members: Option<Vec<String>> = match ctx.output("groupId")? {
            Some(group) => Some(ctx.api.list(&format!("{GRAPH}/v1.0/groups/{group}/members?$select=id")).await?.iter().map(|m| s(m, "id")).collect()),
            None => None,
        };
        // Lab users whose sign-in is turned off: said, never changed (an admin
        // or a security response may have done it on purpose).
        let mut blocked = Vec::new();
        for persona in selected_personas(ctx) {
            let upn = upn(ctx, persona);
            match ctx.api.get_opt(&format!("{GRAPH}/v1.0/users/{}?$select=id,employeeType,accountEnabled", enc(&upn))).await? {
                Some(user) => {
                    if user.get("accountEnabled").and_then(Value::as_bool) == Some(false) {
                        blocked.push(upn.clone());
                    }
                    if ctx.output(&format!("user:{}", persona.alias))?.as_deref() != Some(&s(&user, "id")) {
                        match persona_owner(ctx, &user) {
                            PersonaOwner::ThisLab => {
                                missing.push(format!("Continue with {upn}, already made for this lab (by an earlier run that was cut off, or on another computer)"));
                                continue;
                            }
                            PersonaOwner::OtherLab(other) => {
                                return Ok(Inspection::Blocked {
                                    reason: format!("{upn} belongs to lab {other}, which another computer made in this tenant. Choose Sign in again on Connect: this computer then continues lab {other}."),
                                });
                            }
                            PersonaOwner::Unmarked => {
                                return Ok(Inspection::Blocked { reason: format!("{upn} already exists but was not created by this lab. Remove it or deselect that persona.") });
                            }
                        }
                    }
                    if members.as_ref().is_some_and(|m| !m.contains(&s(&user, "id"))) {
                        missing.push(format!("Add {upn} to {}", ctx.lab.group_name()));
                    }
                }
                None => missing.push(format!("Create {upn} ({})", persona.purpose)),
            }
        }
        Ok(if missing.is_empty() {
            let note = match blocked.len() {
                0 => String::new(),
                _ => format!(
                    " Sign-in is turned off for {} (by you, another admin, or an automatic security response). To use them again: Entra admin center > Users > the user > Edit properties > Settings > Account enabled.",
                    blocked.join(", ")
                ),
            };
            Inspection::Done { evidence: format!("All selected personas exist.{note}") }
        } else {
            Inspection::Needed { changes: missing }
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let group_id = ctx.require_output("groupId")?;
        keep_persona_domain(ctx).await?;
        let org = find_one(ctx.api, &format!("{GRAPH}/v1.0/organization?$select=countryLetterCode")).await?;
        let usage_location = org.map(|o| s(&o, "countryLetterCode")).filter(|c| c.len() == 2).unwrap_or_else(|| "US".into());
        let mut created = 0;
        for persona in selected_personas(ctx) {
            let upn = upn(ctx, persona);
            if let Some(user) = ctx.api.get_opt(&format!("{GRAPH}/v1.0/users/{}?$select=id,employeeType", enc(&upn))).await? {
                let id = s(&user, "id");
                let key = format!("user:{}", persona.alias);
                if ctx.output(&key)?.as_deref() != Some(id.as_str()) {
                    // Never take over anyone else's account with the same name.
                    if persona_owner(ctx, &user) != PersonaOwner::ThisLab {
                        return Err(format!("{upn} already exists but was not created by this lab."));
                    }
                    ctx.adopt(&format!("User {upn}"), &format!("{GRAPH}/v1.0/users/{id}"), Some(&format!("{GRAPH}/v1.0/directory/deletedItems/{id}")))?;
                    ctx.set_output(&key, &id)?;
                }
                // Created by an earlier run (or computer) whose group add failed: add it now.
                add_member(ctx, &group_id, &id).await?;
                continue;
            }
            let label = format!("User {upn}");
            let delete_tpl = format!("{GRAPH}/v1.0/users/{{id}}");
            let purge_tpl = format!("{GRAPH}/v1.0/directory/deletedItems/{{id}}");
            let entry = ctx.pending(&label, &format!("{GRAPH}/v1.0/users/{}?$select=id", enc(&upn)), None, &delete_tpl, Some(&purge_tpl))?;
            let user = ctx
                .api
                .call(Method::Post, &format!("{GRAPH}/v1.0/users"), Some(json!({
                    "accountEnabled": true,
                    "displayName": persona.display_name,
                    "mailNickname": persona.alias,
                    "userPrincipalName": upn,
                    // Lets a leftover sweep tell the lab's users from anyone else's.
                    "employeeType": super::sweep::user_marker(&ctx.lab.lab_id),
                    "usageLocation": usage_location,
                    "passwordProfile": { "forceChangePasswordNextSignIn": true, "password": random_password() }
                })))
                .await;
            let user = match user {
                Ok(user) => user,
                Err(e) => {
                    ctx.abandon(entry, &e)?;
                    return Err(e.to_string());
                }
            };
            let id = s(&user, "id");
            ctx.created(entry, &label, &id, &delete_tpl, Some(&purge_tpl))?;
            ctx.set_output(&format!("user:{}", persona.alias), &id)?;
            add_member(ctx, &group_id, &id).await?;
            created += 1;
        }
        Ok(format!("Created {created} persona(s) in {}.", ctx.lab.group_name()))
    }

    async fn found_done(&self, ctx: &StepCtx<'_>, _evidence: &str) -> Result<(), String> {
        keep_persona_domain(ctx).await
    }
}

pub struct Licenses;

impl Licenses {
    /// The license's readable name, read once and only when a message needs it.
    async fn name(ctx: &StepCtx<'_>, sku: &str, known: &mut Option<String>) -> String {
        if known.is_none() {
            *known = Some(super::licenses::name_of(ctx.api, sku).await);
        }
        known.clone().unwrap_or_default()
    }
}

#[async_trait]
impl Step for Licenses {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "licenses", stage: "Identity", title: "Assign E7 licenses to personas",
            why: "Most E7 features only light up for licensed users: Defender, Purview, Agent 365 and Copilot all check the signed-in user's license. When too few are free, the app can borrow them from the demo tenant's sample users you confirm, and Dehydrate gives them back.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/entra/identity/users/licensing-groups-assign",
            portal_url: Some("https://admin.microsoft.com/#/licenses"),
            depends_on: &["personas"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if ctx.lab.options.license_sku_id.is_empty() {
            return Ok(Inspection::Done { evidence: "Licensing skipped by choice.".into() });
        }
        let plan = super::licenses::plan(ctx).await?;
        if !plan.problem.is_empty() {
            return Ok(Inspection::Blocked { reason: plan.problem });
        }
        // The lab's license option changed since a persona got its license.
        let sku = &ctx.lab.options.license_sku_id;
        let mut earlier = vec![];
        for persona in super::licenses::personas_needing(&ctx.lab.options) {
            if let Some(id) = ctx.output(&format!("user:{}", persona.alias))? {
                if super::licenses::assigned(ctx.journal, &ctx.lab.lab_id, &id)?.iter().any(|s| !s.eq_ignore_ascii_case(sku)) {
                    earlier.push(format!("Take the license the lab gave {} earlier back: the lab's license option changed", upn(ctx, persona)));
                }
            }
        }
        if plan.need.is_empty() && !earlier.is_empty() {
            return Ok(Inspection::Needed { changes: earlier });
        }
        if plan.need.is_empty() {
            let billing = if ctx.lab.options.personas.iter().any(|a| super::licenses::NO_LICENSE.contains(&a.as_str())) { " Lab Billing Admin needs none." } else { "" };
            return Ok(Inspection::Done { evidence: format!("All personas hold the selected license.{billing}") });
        }
        let mut changes = vec![];
        if plan.short > 0 {
            if !plan.confirmed {
                return Ok(Inspection::Blocked { reason: super::licenses::shortage(&plan) });
            }
            changes.extend(super::licenses::borrow_lines(&plan));
        }
        changes.extend(plan.need.iter().map(|upn| format!("License {upn}")));
        changes.extend(earlier);
        Ok(Inspection::Needed { changes })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        use super::licenses::{self, Lender};
        let sku = ctx.lab.options.license_sku_id.clone();
        let mut name: Option<String> = None;
        let (mut count, mut held, mut borrowed) = (0, 0, 0);
        // The sample users you confirmed, read on the first shortage only.
        let mut lenders: Option<std::collections::VecDeque<Lender>> = None;
        // One persona at a time, in the order they need it, and only those
        // still without the license: a run that stopped part-way picks up
        // where it was.
        for persona in licenses::personas_needing(&ctx.lab.options) {
            let upn = upn(ctx, persona);
            let id = ctx.require_output(&format!("user:{}", persona.alias))?;
            // A license the lab gave under an earlier option goes back now.
            let user = ctx.api.get_opt(&format!("{GRAPH}/v1.0/users/{id}?$select=assignedLicenses")).await?.unwrap_or(Value::Null);
            let earlier: Vec<String> = licenses::assigned(ctx.journal, &ctx.lab.lab_id, &id)?.into_iter().filter(|s| !s.eq_ignore_ascii_case(&sku) && licenses::holds(&user, s)).collect();
            if licenses::holds(&user, &sku) {
                if !earlier.is_empty() {
                    call_new(ctx, Method::Post, &format!("{GRAPH}/v1.0/users/{id}/assignLicense"), Some(json!({ "addLicenses": [], "removeLicenses": earlier })), &upn).await.map_err(|e| e.to_string())?;
                }
                ctx.set_output(&licenses::assigned_key(&id), &sku)?;
                held += 1;
                continue;
            }
            let body = json!({ "addLicenses": [{ "skuId": sku, "disabledPlans": [] }], "removeLicenses": earlier });
            // After a borrow, the freed seat can take a moment to count.
            let mut waited = licenses::SEAT_WAITS.len();
            loop {
                let e = match call_new(ctx, Method::Post, &format!("{GRAPH}/v1.0/users/{id}/assignLicense"), Some(body.clone()), &upn).await {
                    Ok(_) => break,
                    Err(e) => e.to_string(),
                };
                let license = Self::name(ctx, &sku, &mut name).await;
                if !licenses::no_free_seat(&e) {
                    return Err(licenses::assign_error(&upn, &license, &e));
                }
                if waited < licenses::SEAT_WAITS.len() {
                    super::stop::pause(&ctx.lab.lab_id, Duration::from_secs(licenses::SEAT_WAITS[waited])).await?;
                    waited += 1;
                    continue;
                }
                if lenders.is_none() {
                    let confirmed = &ctx.lab.options.license_lenders;
                    let found = if confirmed.is_empty() { vec![] } else { licenses::lenders(ctx, &sku).await? };
                    lenders = Some(found.into_iter().filter(|l| confirmed.contains(&l.id)).collect());
                }
                let Some(lender) = lenders.as_mut().and_then(|l| l.pop_front()) else {
                    return Err(format!(
                        "No free {license} license for {upn} ({count} persona(s) licensed so far), and no sample user you confirmed is left to borrow one from. On Hydrate, choose Re-check, then Borrow licenses to see who could lend one; or untick personas in Lab options; or free licenses in the Microsoft 365 admin center. Then choose Continue hydrating."
                    ));
                };
                licenses::borrow(ctx, &lender, &sku, &license).await?;
                borrowed += 1;
                waited = 0;
            }
            ctx.set_output(&licenses::assigned_key(&id), &sku)?;
            count += 1;
        }
        // Personas' licenses return to the pool when the users are deleted;
        // borrowed ones are on the record, and Dehydrate gives them back.
        // Whole sentences, so the window can translate them.
        Ok(match (borrowed > 0, held > 0) {
            (false, false) => format!("Assigned licenses to {count} persona(s)."),
            (true, false) => format!("Assigned licenses to {count} persona(s), borrowing {borrowed} from sample users (Dehydrate gives them back)."),
            (false, true) => format!("Assigned licenses to {count} persona(s); {held} already held it."),
            (true, true) => format!("Assigned licenses to {count} persona(s), borrowing {borrowed} from sample users (Dehydrate gives them back); {held} already held it."),
        })
    }
}

pub struct TapPolicy;

const TAP_URL: &str = "/v1.0/policies/authenticationMethodsPolicy/authenticationMethodConfigurations/TemporaryAccessPass";

#[async_trait]
impl Step for TapPolicy {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "tap-policy", stage: "Identity", title: "Allow Temporary Access Pass for the lab group",
            why: "A Temporary Access Pass lets each persona sign in for the first time and register passwordless methods, so no password is ever shown or shared.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/entra/identity/authentication/howto-authentication-temporary-access-pass",
            portal_url: Some("https://entra.microsoft.com/#view/Microsoft_AAD_IAM/AuthenticationMethodsMenuBlade/~/AdminAuthMethods"),
            depends_on: &["lab-group"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        let group_id = ctx.require_output("groupId")?;
        let policy = ctx.api.get(&format!("{GRAPH}{TAP_URL}")).await?;
        let enabled = s(&policy, "state") == "enabled";
        let targeted = policy
            .get("includeTargets")
            .and_then(Value::as_array)
            .is_some_and(|t| t.iter().any(|x| s(x, "id") == "all_users" || s(x, "id") == group_id));
        Ok(if enabled && targeted {
            Inspection::Done { evidence: "Temporary Access Pass is enabled for the lab group.".into() }
        } else {
            Inspection::Needed { changes: vec!["Enable Temporary Access Pass for the lab group (other targets kept)".into()] }
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let group_id = ctx.require_output("groupId")?;
        let url = format!("{GRAPH}{TAP_URL}");
        let policy = ctx.api.get(&url).await?;
        let prior_targets = policy.get("includeTargets").cloned().unwrap_or_else(|| json!([]));
        let mut targets: Vec<Value> = prior_targets
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .map(|t| json!({
                "targetType": t.get("targetType").cloned().unwrap_or(json!("group")),
                "id": t.get("id").cloned().unwrap_or(Value::Null),
                "isRegistrationRequired": t.get("isRegistrationRequired").cloned().unwrap_or(json!(false))
            }))
            .collect();
        // A disabled policy carries Microsoft's default all_users target. Turning
        // it on as is would allow passes for everyone: target the lab group only.
        let disabled = s(&policy, "state") != "enabled";
        if disabled {
            targets.retain(|t| s(t, "id") != "all_users");
        }
        if !targets.iter().any(|t| s(t, "id") == group_id) {
            targets.push(json!({ "targetType": "group", "id": group_id, "isRegistrationRequired": false }));
        }
        let prior = json!({
            "@odata.type": "#microsoft.graph.temporaryAccessPassAuthenticationMethodConfiguration",
            "state": policy.get("state").cloned().unwrap_or(json!("disabled")),
            "includeTargets": prior_targets
        });
        let applied = json!({
            "@odata.type": "#microsoft.graph.temporaryAccessPassAuthenticationMethodConfiguration",
            "state": "enabled",
            "includeTargets": targets
        });
        let entry = ctx.record_first(&Change::Patched {
            label: "Temporary Access Pass policy".into(),
            url: url.clone(),
            restore_method: "PATCH".into(),
            prior,
            applied: applied.clone(),
            compare_keys: vec!["state".into()],
        })?;
        if let Err(e) = ctx.api.call(Method::Patch, &url, Some(applied)).await {
            ctx.abandon(entry, &e)?;
            return Err(e.to_string());
        }
        Ok("Temporary Access Pass enabled for the lab group.".into())
    }
}

/// Seconds to wait while an object made moments ago reaches the rest of
/// Microsoft Graph: about a minute in all.
#[cfg(not(test))]
const NEW_OBJECT_WAITS: [u64; 4] = [5, 10, 15, 30];
#[cfg(test)]
const NEW_OBJECT_WAITS: [u64; 4] = [0; 4];

/// Sends a call that names an object made moments ago. Graph can answer 404
/// for it for a short while after it was made, so a 404 is waited out
/// before it counts.
async fn call_new(ctx: &StepCtx<'_>, method: Method, url: &str, body: Option<Value>, what: &str) -> Result<Value, ApiError> {
    let mut attempt = 0;
    loop {
        attempt += 1;
        match ctx.api.call(method, url, body.clone()).await {
            Err(ApiError::NotFound(_)) if attempt <= NEW_OBJECT_WAITS.len() => {
                ctx.note(format!("Waiting for {what} to reach Microsoft Graph (attempt {attempt} of {})…", NEW_OBJECT_WAITS.len()));
                super::stop::pause(&ctx.lab.lab_id, Duration::from_secs(NEW_OBJECT_WAITS[attempt - 1]))
                    .await
                    .map_err(ApiError::Failed)?;
            }
            other => return other,
        }
    }
}

/// Adds a user to the lab group; already a member is fine.
async fn add_member(ctx: &StepCtx<'_>, group_id: &str, user_id: &str) -> Result<(), String> {
    let body = json!({ "@odata.id": format!("{GRAPH}/v1.0/directoryObjects/{user_id}") });
    match call_new(ctx, Method::Post, &format!("{GRAPH}/v1.0/groups/{group_id}/members/$ref"), Some(body), "the new user").await {
        Ok(_) => Ok(()),
        Err(ApiError::Failed(m)) if m.contains("already exist") => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

pub struct DirectoryRoles;

async fn role_definition_id(api: &dyn Api, display_name: &str) -> Result<Option<String>, String> {
    let url = format!(
        "{GRAPH}/v1.0/roleManagement/directory/roleDefinitions?$filter=displayName%20eq%20'{}'&$select=id,displayName",
        enc(display_name)
    );
    Ok(find_one(api, &url).await?.map(|d| s(&d, "id")))
}

async fn has_active_role(api: &dyn Api, principal: &str, role: &str) -> Result<bool, String> {
    let url = format!(
        "{GRAPH}/v1.0/roleManagement/directory/roleAssignmentSchedules?$filter=principalId%20eq%20'{principal}'%20and%20roleDefinitionId%20eq%20'{role}'"
    );
    Ok(!api.list(&url).await?.is_empty())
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
        for persona in selected_personas(ctx) {
            let principal = ctx.output(&format!("user:{}", persona.alias))?;
            for role in persona.directory_roles {
                let Some(role_id) = role_definition_id(ctx.api, role).await? else { continue };
                let ok = match &principal {
                    Some(p) => has_active_role(ctx.api, p, &role_id).await?,
                    None => false,
                };
                if !ok {
                    needed.push(format!("{role} → {}", upn(ctx, persona)));
                }
            }
        }
        Ok(if needed.is_empty() {
            Inspection::Done { evidence: "All persona roles are active.".into() }
        } else {
            Inspection::Needed { changes: needed }
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let mut granted = 0;
        let mut skipped = Vec::new();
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
                    "justification": format!("E7 lab {} persona", ctx.lab.lab_id),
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
                loop {
                    attempt += 1;
                    match ctx.api.call(Method::Post, &url, Some(body(durations[duration]))).await {
                        Ok(_) => break,
                        // PIM answers 404 RoleAssignmentDoesNotExist until a new
                        // user reaches it, which can take a few minutes.
                        Err(e) if attempt <= PIM_REPLICATION_WAITS.len() && not_in_pim_yet(&e) => {
                            ctx.note(format!("Waiting for {} to reach Entra PIM (attempt {attempt} of {})…", upn(ctx, persona), PIM_REPLICATION_WAITS.len()));
                            super::stop::pause(&ctx.lab.lab_id, Duration::from_secs(PIM_REPLICATION_WAITS[attempt - 1])).await?;
                        }
                        Err(ApiError::Failed(m)) if duration + 1 < durations.len() && (m.contains("PolicyValidationFailed") || m.contains("ExpirationRule")) => {
                            duration += 1;
                        }
                        Err(e) => {
                            ctx.abandon(entry, &e)?;
                            return Err(format!("{role} for {}: {e}", upn(ctx, persona)));
                        }
                    }
                }
                granted += 1;
                shortest = shortest.max(duration);
            }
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

pub(super) const OWNER_LABEL: &str = "Owner on the lab subscription for you (operator)";

/// The operator signs in to the lab VM as an admin and works in Sentinel,
/// like the security admin persona.
pub const OPERATOR_AZURE_ROLES: &[&str] = &[azure_role::VM_ADMIN_LOGIN, azure_role::DESKTOP_VIRTUALIZATION_USER, azure_role::SENTINEL_CONTRIBUTOR];

/// The note on the PIM request for each operator role this lab gives: how
/// any computer tells the lab's grant from one you held before.
pub(super) fn operator_justification(lab_id: &str) -> String {
    format!("E7 lab {lab_id} operator")
}

pub(super) async fn operator_id(ctx: &StepCtx<'_>) -> Result<String, String> {
    let me = ctx.api.call(Method::Get, &format!("{GRAPH}/v1.0/me?$select=id"), None).await?;
    me.get("id").and_then(Value::as_str).map(str::to_owned).ok_or_else(|| "Microsoft Graph did not return your account id.".into())
}

impl OperatorRoles {
    async fn me(ctx: &StepCtx<'_>) -> Result<String, String> {
        let me = ctx.api.call(Method::Get, &format!("{GRAPH}/v1.0/me?$select=id"), None).await?;
        Ok(s(&me, "id"))
    }

    pub(super) async fn owns_subscription(ctx: &StepCtx<'_>, me: &str) -> Result<bool, String> {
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
        for role in OPERATOR_ROLES {
            match role_definition_id(ctx.api, role).await? {
                None => held.push(format!("{role} (not offered in this tenant, skipped)")),
                Some(id) if has_active_role(ctx.api, &me, &id).await? => held.push(format!("{role} (already held)")),
                Some(_) => needed.push(format!("Assign {role} to you")),
            }
        }
        if !Self::owns_subscription(ctx, &me).await? {
            needed.push("Owner on the lab subscription (the lab's Azure resources, their role assignments and Perception need it; Global Administrator does not include Azure access)".into());
        }
        Ok(if needed.is_empty() {
            Inspection::Done { evidence: format!("You hold every role the lab needs: {}; Owner on the subscription.", held.join(", ")) }
        } else {
            Inspection::Needed { changes: needed }
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let me = Self::me(ctx).await?;
        let mut report = vec![];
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
                    Ok(_) => {
                        assigned = Some(duration);
                        break;
                    }
                    Err(ApiError::Failed(m)) if m.contains("ExpirationRule") => continue,
                    Err(e) => {
                        ctx.abandon(entry, &e)?;
                        return Err(format!("{role}: {e}"));
                    }
                }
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
        Ok(report.join("; "))
    }
}

pub struct MdmScope;

#[async_trait]
impl Step for MdmScope {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "mdm-scope", stage: "Identity", title: "Let lab devices enroll in Intune automatically",
            why: "When the lab VM joins Entra ID, automatic enrollment hands it to Intune so policies, Defender onboarding and app installs follow without touching the machine.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/intune/intune-service/enrollment/windows-enroll",
            portal_url: Some("https://intune.microsoft.com/#view/Microsoft_Intune_DeviceSettings/DevicesEnrollmentMenu/~/windowsEnrollment"),
            depends_on: &["lab-group"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        let group_id = ctx.require_output("groupId")?;
        let base = format!("{GRAPH}/beta/policies/mobileDeviceManagementPolicies/{INTUNE_MDM_APP_ID}");
        // GET .../includedGroups answers 404; $expand is the readable form.
        let Some(policy) = ctx.api.get_opt(&format!("{base}?$expand=includedGroups($select=id)")).await? else {
            return Ok(Inspection::Blocked { reason: "Intune MDM is not available in this tenant. Check the Intune license.".into() });
        };
        match s(&policy, "appliesTo").as_str() {
            "all" => Ok(Inspection::Done { evidence: "Intune automatic enrollment already applies to all users.".into() }),
            "selected" => {
                let groups = policy.get("includedGroups").and_then(Value::as_array).cloned().unwrap_or_default();
                Ok(if groups.iter().any(|g| s(g, "id") == group_id) {
                    Inspection::Done { evidence: "Lab group is in the Intune enrollment scope.".into() }
                } else {
                    Inspection::Needed { changes: vec!["Add the lab group to Intune automatic enrollment (existing groups kept)".into()] }
                })
            }
            _ => Ok(Inspection::Needed { changes: vec!["Set Intune automatic enrollment scope to Some, containing only the lab group".into()] }),
        }
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let group_id = ctx.require_output("groupId")?;
        let base = format!("{GRAPH}/beta/policies/mobileDeviceManagementPolicies/{INTUNE_MDM_APP_ID}");
        let policy = ctx.api.get(&base).await?;
        let applies_to = s(&policy, "appliesTo");
        if applies_to == "all" {
            return Ok("Already enrolling all users.".into());
        }
        // Graph refuses PATCH appliesTo=selected ("Possible values are 'all'
        // or 'none'"): the scope becomes "selected" when a group is included.
        // The scope turns "selected" as a side effect of the group add: record
        // both before the call. Undo treats "still at the old value" as done.
        let scope = if applies_to != "selected" {
            Some(ctx.record_first(&Change::Patched {
                label: "Intune automatic enrollment scope".into(),
                url: base.clone(),
                restore_method: "PATCH".into(),
                prior: json!({ "appliesTo": applies_to }),
                // labGroupId tells dehydrate which included group is the lab's.
                applied: json!({ "appliesTo": "selected", "labGroupId": group_id }),
                compare_keys: vec!["appliesTo".into()],
            })?)
        } else {
            None
        };
        let member = ctx.record_first(&Change::Created {
            label: "Lab group in Intune enrollment scope".into(),
            delete_url: format!("{base}/includedGroups/{group_id}/$ref"),
            purge_url: None,
        })?;
        if let Err(e) = ctx
            .api
            .call(Method::Post, &format!("{base}/includedGroups/$ref"), Some(json!({
                "@odata.id": format!("{GRAPH}/beta/groups/{group_id}")
            })))
            .await
        {
            ctx.abandon(member, &e)?;
            if let Some(scope) = scope {
                ctx.abandon(scope, &e)?;
            }
            return Err(e.to_string());
        }
        if scope.is_some() {
            let after = s(&ctx.api.get(&base).await?, "appliesTo");
            if after != "selected" {
                return Err(format!(
                    "The lab group was added, but Intune automatic enrollment is still '{after}'. In Intune > Devices > Enrollment > Windows > Automatic Enrollment, set MDM user scope to Some (the lab group is already listed), then choose Continue hydrating."
                ));
            }
        }
        Ok("Lab group added to Intune automatic enrollment.".into())
    }
}

// ---------------------------------------------------------------- Azure

/// Plain words for a resource in the VM deployment.
fn describe_resource(name: &str) -> String {
    let leaf = name.rsplit('/').next().unwrap_or(name);
    match leaf {
        "AADLoginForWindows" => "joining the VM to Entra".into(),
        "InstallAvdAgent" => "installing the Azure Virtual Desktop agent".into(),
        n if n.ends_with("-nic") => "creating the network card".into(),
        n if n.starts_with("vnet") => "creating the virtual network".into(),
        n if n.starts_with("hp-") => "creating the host pool".into(),
        n if n.starts_with("ws-") => "creating the AVD workspace".into(),
        n if n.starts_with("shutdown-") => "setting the daily shutdown".into(),
        n if n.starts_with("e7lab-") => format!("creating the VM {n}"),
        n => format!("creating {n}"),
    }
}

pub struct ResourceGroup;

#[async_trait]
impl Step for ResourceGroup {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "resource-group", stage: "Azure", title: "Create the lab resource group",
            why: "All Azure resources for this lab live in one resource group, so pausing, costing and deleting the lab is one boundary.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/azure/azure-resource-manager/management/manage-resource-groups-portal",
            portal_url: Some("https://portal.azure.com/#browse/resourcegroups"),
            depends_on: &[], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        let url = format!("{}?api-version=2021-04-01", ctx.lab.rg_url());
        Ok(match ctx.api.get_opt(&url).await? {
            Some(rg) if rg.pointer("/properties/provisioningState").and_then(Value::as_str) == Some("Deleting") => Inspection::Needed {
                changes: vec![format!("Wait for the earlier {} to finish deleting, then create it again", ctx.lab.resource_group())],
            },
            Some(rg) => {
                let owned = rg.pointer("/tags/e7lab").and_then(Value::as_str) == Some(&ctx.lab.lab_id);
                if owned && !ctx.recorded(&url)? {
                    Inspection::Needed { changes: vec![format!("Continue with {}, already made for this lab (by an earlier run that was cut off, or on another computer)", ctx.lab.resource_group())] }
                } else if owned {
                    Inspection::Done { evidence: format!("{} exists in {}.", ctx.lab.resource_group(), s(&rg, "location")) }
                } else {
                    Inspection::Blocked { reason: format!("{} exists but is not tagged for this lab.", ctx.lab.resource_group()) }
                }
            }
            None => Inspection::Needed { changes: vec![format!("Create {} in {}", ctx.lab.resource_group(), ctx.lab.options.region)] },
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let url = format!("{}?api-version=2021-04-01", ctx.lab.rg_url());
        // A cost cleanup or dehydrate may still be deleting the old group.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30 * 60);
        while let Some(rg) = ctx.api.get_opt(&url).await? {
            if rg.pointer("/properties/provisioningState").and_then(Value::as_str) != Some("Deleting") {
                if rg.pointer("/tags/e7lab").and_then(Value::as_str) != Some(&ctx.lab.lab_id) {
                    return Err(format!("{} exists but is not tagged for this lab.", ctx.lab.resource_group()));
                }
                // Made for this lab on another computer: everything in it is the lab's.
                ctx.adopt(&format!("Resource group {}", ctx.lab.resource_group()), &url, None)?;
                return Ok(format!("Continuing with {}, already made for this lab.", ctx.lab.resource_group()));
            }
            if tokio::time::Instant::now() > deadline {
                return Err(format!("{} is still being deleted after 30 minutes. Choose Continue hydrating later.", ctx.lab.resource_group()));
            }
            ctx.note(format!("Azure is still deleting the old {}. Next check in 20 s.", ctx.lab.resource_group()));
            super::stop::pause(&ctx.lab.lab_id, Duration::from_secs(20)).await?;
        }
        let entry = ctx.record_first(&Change::Created { label: format!("Resource group {}", ctx.lab.resource_group()), delete_url: url.clone(), purge_url: None })?;
        if let Err(e) = ctx
            .api
            .call(Method::Put, &url, Some(json!({
                "location": ctx.lab.options.region,
                "tags": { "e7lab": ctx.lab.lab_id, "e7lab-owner": ctx.lab.operator_upn, "managed-by": "E7 Lab Hydrator" }
            })))
            .await
        {
            ctx.abandon(entry, &e)?;
            return Err(e.to_string());
        }
        Ok(format!("Created {}.", ctx.lab.resource_group()))
    }
}

pub struct LogAnalytics;

impl LogAnalytics {
    fn url(ctx: &StepCtx<'_>) -> String {
        format!(
            "{}/providers/Microsoft.OperationalInsights/workspaces/law-e7lab-{}?api-version=2023-09-01",
            ctx.lab.rg_url(),
            ctx.lab.lab_id
        )
    }
}

#[async_trait]
impl Step for LogAnalytics {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "log-analytics", stage: "Azure", title: "Create the Log Analytics workspace",
            why: "Entra sign-in and audit logs land here, and it is the workspace Sentinel or iSOC attaches to for hunting across identity and endpoint signals.",
            mode: StepMode::Auto, reversibility: Reversibility::Partial,
            learn_url: "https://learn.microsoft.com/en-us/azure/azure-monitor/logs/log-analytics-workspace-overview",
            portal_url: Some("https://portal.azure.com/#browse/Microsoft.OperationalInsights%2Fworkspaces"),
            depends_on: &["resource-group"], est_monthly_usd: 10,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        Ok(match ctx.get_opt_registered(&Self::url(ctx)).await? {
            Some(ws) if s(ws.get("properties").unwrap_or(&Value::Null), "provisioningState") == "Succeeded" => {
                ctx.set_output("workspaceId", &s(&ws, "id"))?;
                Inspection::Done { evidence: "Workspace is provisioned.".into() }
            }
            Some(_) => Inspection::Needed { changes: vec!["Wait for the workspace to finish provisioning".into()] },
            None => Inspection::Needed { changes: vec![format!("Create workspace law-e7lab-{} (30-day retention)", ctx.lab.lab_id)] },
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let body = json!({
            "location": ctx.lab.options.region,
            "tags": { "e7lab": ctx.lab.lab_id },
            "properties": { "sku": { "name": "PerGB2018" }, "retentionInDays": 30 }
        });
        let ws = match ctx.api.call(Method::Put, &Self::url(ctx), Some(body.clone())).await {
            // A subscription that never had a workspace: register, then again.
            Err(e) if e.to_string().contains("MissingSubscriptionRegistration") => {
                super::secops::register_provider(ctx, "Microsoft.OperationalInsights").await?;
                ctx.api.call(Method::Put, &Self::url(ctx), Some(body)).await?
            }
            other => other?,
        };
        ctx.set_output("workspaceId", &s(&ws, "id"))?;
        ctx.record(Change::Created {
            label: format!("Log Analytics workspace law-e7lab-{}", ctx.lab.lab_id),
            // force=true skips the 14-day soft-delete so the name is reusable.
            delete_url: Self::url(ctx).replace("?api-version", "?force=true&api-version"),
            purge_url: None,
        })?;
        Ok("Workspace created with 30-day retention.".into())
    }
}

pub struct EntraDiagnostics;

impl EntraDiagnostics {
    fn url(ctx: &StepCtx<'_>) -> String {
        format!("{ARM}/providers/microsoft.aadiam/diagnosticSettings/e7lab-{}?api-version=2017-04-01", ctx.lab.lab_id)
    }
}

const ENTRA_LOG_CATEGORIES: &[&str] = &["AuditLogs", "SignInLogs", "NonInteractiveUserSignInLogs", "ServicePrincipalSignInLogs"];

#[async_trait]
impl Step for EntraDiagnostics {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "entra-diagnostics", stage: "Azure", title: "Send Entra ID logs to the workspace",
            why: "Sign-in and audit logs are the identity half of every investigation; streaming them into the workspace lets Sentinel, iSOC and Perception correlate them with endpoint alerts.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/entra/identity/monitoring-health/howto-configure-diagnostic-settings",
            portal_url: Some("https://entra.microsoft.com/#view/Microsoft_AAD_IAM/DiagnosticSettingsMenuBlade/~/General"),
            depends_on: &["log-analytics"], est_monthly_usd: 2,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        Ok(match ctx.api.get_opt(&Self::url(ctx)).await? {
            Some(_) if !ctx.recorded(&Self::url(ctx))? => Inspection::Needed { changes: vec!["Continue with the Entra diagnostic setting, already made for this lab (by an earlier run that was cut off, or on another computer)".into()] },
            Some(_) => Inspection::Done { evidence: "Entra diagnostic setting exists.".into() },
            None => Inspection::Needed { changes: vec![format!("Stream {} to the lab workspace", ENTRA_LOG_CATEGORIES.join(", "))] },
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let workspace = ctx.require_output("workspaceId")?;
        let logs: Vec<Value> = ENTRA_LOG_CATEGORIES.iter().map(|c| json!({ "category": c, "enabled": true })).collect();
        ctx.api
            .call(Method::Put, &Self::url(ctx), Some(json!({ "properties": { "workspaceId": workspace, "logs": logs } })))
            .await?;
        if !ctx.recorded(&Self::url(ctx))? {
            ctx.record(Change::Created { label: "Entra ID diagnostic setting".into(), delete_url: Self::url(ctx), purge_url: None })?;
        }
        Ok("Entra ID logs now stream to the lab workspace.".into())
    }
}

pub struct Budget;

impl Budget {
    fn url(ctx: &StepCtx<'_>) -> String {
        format!("{}/providers/Microsoft.Consumption/budgets/e7lab-{}?api-version=2023-05-01", ctx.lab.rg_url(), ctx.lab.lab_id)
    }
}

#[async_trait]
impl Step for Budget {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "budget", stage: "Azure", title: "Set a monthly budget alert",
            why: "Azure emails you at 50, 80 and 100 percent of the lab budget. It is an alert, not a hard cap, so the VM shutdown schedule does the actual saving.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/azure/cost-management-billing/costs/tutorial-acm-create-budgets",
            portal_url: Some("https://portal.azure.com/#view/Microsoft_Azure_CostManagement/Menu/~/budgets"),
            depends_on: &["resource-group"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        Ok(match ctx.api.get_opt(&Self::url(ctx)).await? {
            // Lab options changed after the build: the alert follows them.
            Some(budget) => match budget.pointer("/properties/amount").and_then(Value::as_f64) {
                Some(amount) if (amount - f64::from(ctx.lab.options.budget_usd)).abs() >= 0.5 => Inspection::Needed {
                    changes: vec![format!("Change the budget alert from US${amount:.0} to US${} a month", ctx.lab.options.budget_usd)],
                },
                _ => Inspection::Done { evidence: format!("Budget alert of US${} a month exists.", ctx.lab.options.budget_usd) },
            },
            None => Inspection::Needed { changes: vec![format!("Budget of US${} per month, alerts to {}", ctx.lab.options.budget_usd, ctx.lab.operator_upn)] },
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        // An existing budget keeps its period: Azure does not let it move.
        let existing = ctx.api.get_opt(&Self::url(ctx)).await?;
        let period = existing
            .as_ref()
            .and_then(|b| b.pointer("/properties/timePeriod").cloned())
            .unwrap_or_else(|| json!({ "startDate": chrono::Utc::now().format("%Y-%m-01T00:00:00Z").to_string() }));
        let notification = |threshold: u32| json!({
            "enabled": true, "operator": "GreaterThan", "threshold": threshold,
            "contactEmails": [ctx.lab.operator_upn], "thresholdType": "Actual"
        });
        ctx.api
            .call(Method::Put, &Self::url(ctx), Some(json!({
                "properties": {
                    "category": "Cost",
                    "amount": ctx.lab.options.budget_usd,
                    "timeGrain": "Monthly",
                    "timePeriod": period,
                    "notifications": { "actual50": notification(50), "actual80": notification(80), "actual100": notification(100) }
                }
            })))
            .await?;
        if !ctx.recorded(&Self::url(ctx))? {
            ctx.record(Change::Created { label: "Budget alert".into(), delete_url: Self::url(ctx), purge_url: None })?;
        }
        Ok(format!("Budget alert set at US${} a month.", ctx.lab.options.budget_usd))
    }
}

pub struct AzureRoles;

pub(super) fn role_assignment_name(lab_id: &str, principal: &str, role: &str) -> String {
    // Deterministic GUID per (lab, principal, role) so re-runs are idempotent.
    uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, format!("e7lab|{lab_id}|{principal}|{role}").as_bytes()).to_string()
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
                            super::stop::pause(&ctx.lab.lab_id, Duration::from_secs(15)).await?;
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

// ---------------------------------------------------------------- endpoint

pub const AVD_TEMPLATE: &str = include_str!("../../templates/avd-session-host.json");
const AVD_AGENT_SCRIPT: &str = include_str!("../../templates/install-avd-agent.ps1");

pub struct SessionHost;

/// How far the lab VM is built (see SessionHost::built).
enum Built {
    /// Never deployed: the size and the free cores are checked before a build.
    Absent,
    No,
    /// Built as a personal desktop while Lab options ask for a shared one, or the reverse.
    WrongKind,
    Ready(String),
}

/// "1900" as "19:00".
fn clock(time: &str) -> String {
    if time.len() == 4 && time.chars().all(|c| c.is_ascii_digit()) { format!("{}:{}", &time[..2], &time[2..]) } else { time.to_owned() }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VmSize {
    pub name: String,
    pub disk_controller: &'static str,
}

/// 4 vCPU / 16 GiB sizes, SCSI-capable first, then NVMe-only generations.
const VM_SIZE_FALLBACKS: &[&str] = &[
    "Standard_D4s_v5", "Standard_D4ds_v5", "Standard_D4as_v5", "Standard_D4s_v4", "Standard_D4ds_v4", "Standard_D4s_v3",
    "Standard_D4as_v6", "Standard_D4ads_v6", "Standard_D4s_v6", "Standard_D4ds_v6", "Standard_D4as_v7", "Standard_D4s_v7",
];

pub fn pick_vm_size(preferred: &str, skus: &[Value]) -> Option<VmSize> {
    pick_vm_size_within(preferred, skus, &[])
}

/// The first size open to the subscription whose cores also fit the free
/// quota, for the region and for the size's family. Empty usages: quota unknown.
pub fn pick_vm_size_within(preferred: &str, skus: &[Value], usages: &[Value]) -> Option<VmSize> {
    std::iter::once(preferred).chain(VM_SIZE_FALLBACKS.iter().copied()).find_map(|name| usable_size(name, skus, usages))
}

/// The size, when the region offers it, it is open to the subscription and
/// its cores fit the free quota (empty usages: quota unknown).
pub fn usable_size(name: &str, skus: &[Value], usages: &[Value]) -> Option<VmSize> {
    let free = |name: &str| {
        usages.iter().find(|u| u.pointer("/name/value").and_then(Value::as_str).is_some_and(|n| n.eq_ignore_ascii_case(name))).map(|u| {
            let number = |k: &str| u.get(k).and_then(Value::as_f64).unwrap_or(0.0);
            number("limit") - number("currentValue")
        })
    };
    let sku = skus.iter().find(|k| s(k, "resourceType") == "virtualMachines" && s(k, "name").eq_ignore_ascii_case(name))?;
    let blocked = sku.get("restrictions").and_then(Value::as_array).is_some_and(|r| r.iter().any(|x| s(x, "type") == "Location"));
    if blocked {
        return None;
    }
    let capability = |key: &str| {
        sku.get("capabilities")
            .and_then(Value::as_array)
            .and_then(|caps| caps.iter().find(|c| s(c, "name") == key))
            .map(|c| s(c, "value"))
            .unwrap_or_default()
    };
    let cores = capability("vCPUs").parse::<f64>().unwrap_or(4.0);
    let family = s(sku, "family");
    if ["cores", family.as_str()].into_iter().filter(|n| !n.is_empty()).any(|n| free(n).is_some_and(|left| left < cores)) {
        return None;
    }
    let controllers = capability("DiskControllerTypes");
    let nvme_only = controllers.contains("NVMe") && !controllers.contains("SCSI");
    Some(VmSize { name: s(sku, "name"), disk_controller: if nvme_only { "NVMe" } else { "SCSI" } })
}

impl SessionHost {
    fn deployment_url(ctx: &StepCtx<'_>) -> String {
        format!("{}/providers/Microsoft.Resources/deployments/e7lab-session-host?api-version=2021-04-01", ctx.lab.rg_url())
    }

    fn host_pool_url(ctx: &StepCtx<'_>) -> String {
        format!("{}/providers/Microsoft.DesktopVirtualization/hostPools/hp-e7lab-{}", ctx.lab.rg_url(), ctx.lab.lab_id)
    }

    /// What Azure is working on in the deployment right now, in plain words.
    async fn deployment_activity(ctx: &StepCtx<'_>) -> String {
        let url = Self::deployment_url(ctx).replace("?api-version", "/operations?api-version");
        let Ok(ops) = ctx.api.list(&url).await else { return "Azure is deploying the VM".into() };
        let running: Vec<String> = ops
            .iter()
            .filter(|op| matches!(op.pointer("/properties/provisioningState").and_then(Value::as_str), Some("Running") | Some("Accepted") | Some("Creating")))
            .filter_map(|op| op.pointer("/properties/targetResource/resourceName").and_then(Value::as_str))
            .map(describe_resource)
            .collect();
        if running.is_empty() { "Azure is deploying the VM".into() } else { format!("Azure is {}", running.join(", ")) }
    }

    fn vm_url(ctx: &StepCtx<'_>, name: &str) -> String {
        format!("{}/providers/Microsoft.Compute/virtualMachines/{name}?api-version=2024-03-01", ctx.lab.rg_url())
    }

    /// Entra keeps a device record after its VM is deleted, and a new VM with
    /// the same host name then cannot join. Picks a name Entra does not hold,
    /// removing a VM whose join failed for that reason.
    pub async fn choose_vm_name(ctx: &StepCtx<'_>) -> Result<String, String> {
        let current = ctx.vm_name()?;
        let vm_exists = ctx.api.get_opt(&Self::vm_url(ctx, &current)).await?.is_some();
        if vm_exists {
            let last_error = ctx
                .api
                .get_opt(&Self::deployment_url(ctx))
                .await?
                .map(|d| d.pointer("/properties/error").map(Value::to_string).unwrap_or_default())
                .unwrap_or_default();
            if !last_error.contains("hostname is already used") {
                return Ok(current);
            }
            Self::delete_vm(ctx, &current).await?;
        }
        let base: String = ctx.lab.vm_name().chars().take(12).collect();
        let mut candidates = vec![current.clone(), base.clone()];
        candidates.extend((2..=9).map(|n| format!("{base}-{n}")));
        candidates.dedup();
        for name in candidates {
            let url = format!("{GRAPH}/v1.0/devices?$filter=displayName%20eq%20'{}'&$select=id", enc(&name));
            if !ctx.api.list(&url).await?.is_empty() {
                ctx.note(format!("Entra still holds a device named {name} from an earlier build; trying another name."));
                continue;
            }
            if name != current || ctx.output("vmName")?.is_none() {
                ctx.set_output("vmName", &name)?;
            }
            // A new VM: Defender records from before now belong to a VM it
            // replaces, and the lab's hunting queries leave them out.
            ctx.set_output(super::hunting::VM_BUILT_AT, &chrono::Utc::now().to_rfc3339())?;
            if name != ctx.lab.vm_name() {
                ctx.note(format!("The new VM will be named {name}."));
            }
            return Ok(name);
        }
        Err(format!("Entra already holds devices named {base} to {base}-9 from earlier builds. Delete the old ones in Entra > Devices, then choose Continue hydrating."))
    }

    async fn delete_vm(ctx: &StepCtx<'_>, name: &str) -> Result<(), String> {
        ctx.note(format!("Removing {name} before building a new VM."));
        ctx.api.delete(&Self::vm_url(ctx, name).replace("?api-version", "?forceDeletion=true&api-version")).await?;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15 * 60);
        while ctx.api.get_opt(&Self::vm_url(ctx, name)).await?.is_some() {
            if tokio::time::Instant::now() > deadline {
                return Err(format!("{name} is still being deleted after 15 minutes. Choose Continue hydrating later."));
            }
            ctx.note(format!("Azure is still deleting {name}. Next check in 15 s."));
            super::stop::pause(&ctx.lab.lab_id, Duration::from_secs(15)).await?;
        }
        let rg = ctx.lab.rg_url();
        for url in [
            format!("{rg}/providers/Microsoft.Network/networkInterfaces/{name}-nic?api-version=2023-09-01"),
            format!("{rg}/providers/Microsoft.Compute/disks/{name}-osdisk?api-version=2023-04-02"),
            format!("{rg}/providers/Microsoft.DevTestLab/schedules/shutdown-computevm-{name}?api-version=2018-09-15"),
        ] {
            ctx.api.delete(&url).await?;
        }
        Ok(())
    }

    /// Labs built before 0.3.9 have a personal pool: one owner per VM, so
    /// the operator could not sign in next to the lab users.
    /// True when the existing desktop is not the kind Lab options ask for: a
    /// personal pool from before 0.3.9, or the other session type.
    async fn is_personal_pool(ctx: &StepCtx<'_>) -> Result<bool, String> {
        let url = format!("{}?api-version=2024-04-03", Self::host_pool_url(ctx));
        let Some(pool) = ctx.api.get_opt(&url).await? else { return Ok(false) };
        let personal = pool.pointer("/properties/hostPoolType").and_then(Value::as_str) == Some("Personal");
        let sessions = pool.pointer("/properties/maxSessionLimit").and_then(Value::as_u64);
        let other_kind = sessions.is_some_and(|n| (n == 1) != ctx.lab.options.single_session);
        Ok(personal || other_kind)
    }

    /// Remove the personal desktop (VM, its registration, app group,
    /// workspace and pool) so the shared one can be deployed in its place.
    async fn remove_personal_desktop(ctx: &StepCtx<'_>) -> Result<(), String> {
        ctx.note("Replacing the personal desktop with a shared one, so your admin account and the lab users can all sign in.");
        let vm = ctx.vm_name()?;
        if ctx.api.get_opt(&Self::vm_url(ctx, &vm)).await?.is_some() {
            Self::delete_vm(ctx, &vm).await?;
        }
        let pool = Self::host_pool_url(ctx);
        let avd = format!("{}/providers/Microsoft.DesktopVirtualization", ctx.lab.rg_url());
        for host in ctx.api.list(&format!("{pool}/sessionHosts?api-version=2024-04-03")).await.unwrap_or_default() {
            if let Some(id) = host.get("id").and_then(Value::as_str) {
                ctx.api.delete(&format!("https://management.azure.com{id}?force=true&api-version=2024-04-03")).await?;
            }
        }
        for url in [
            format!("{avd}/workspaces/ws-e7lab-{}?api-version=2024-04-03", ctx.lab.lab_id),
            format!("{avd}/applicationGroups/dag-e7lab-{}?api-version=2024-04-03", ctx.lab.lab_id),
            format!("{pool}?force=true&api-version=2024-04-03"),
        ] {
            ctx.api.delete(&url).await?;
        }
        ctx.note("The personal desktop is removed.");
        Ok(())
    }

    /// Whether the lab VM is built: deployed, of the desktop kind Lab options
    /// ask for, and either available in the host pool or switched off by its
    /// daily shutdown (a VM that is off is built, not broken). Also records the
    /// VM's real name from the deployment: a rebuild may have picked another
    /// one, and a lab continued on another computer has no record of it.
    async fn built(ctx: &StepCtx<'_>) -> Result<Built, String> {
        let deployment = ctx.api.get_opt(&Self::deployment_url(ctx)).await?;
        if deployment.is_none() {
            return Ok(Built::Absent);
        }
        let state = deployment.as_ref().and_then(|d| d.pointer("/properties/provisioningState")).and_then(Value::as_str).unwrap_or("").to_owned();
        if state != "Succeeded" {
            return Ok(Built::No);
        }
        if Self::is_personal_pool(ctx).await? {
            return Ok(Built::WrongKind);
        }
        if let Some(name) = deployment.as_ref().and_then(|d| d.pointer("/properties/parameters/vmName/value")).and_then(Value::as_str) {
            if !name.is_empty() && ctx.output("vmName")?.as_deref() != Some(name) {
                ctx.set_output("vmName", name)?;
            }
        }
        let vm = ctx.vm_name()?;
        let (available, registered) = Self::session_hosts(ctx, &vm).await?;
        if available {
            return Ok(Built::Ready(format!("{vm} is available in the host pool.")));
        }
        Ok(match Self::power_state(ctx, &vm).await?.as_deref() {
            Some("deallocated" | "deallocating" | "stopped" | "stopping") => Built::Ready(format!(
                "{vm} is built and switched off (it switches off every day at {} {}). Start it from Lab overview > Start the VM when you want to use it.",
                clock(&ctx.lab.options.shutdown_time),
                ctx.lab.options.time_zone
            )),
            Some("starting") => Built::Ready(format!("{vm} is built and starting.")),
            // Running and registered, but not "Available" yet: the minutes after a
            // start, an agent update or a pending restart. Built, never deployed again.
            Some(_) if registered.is_some() => Built::Ready(format!(
                "{vm} is built; Azure Virtual Desktop reports it as {} for now. This clears by itself a few minutes after a start or an update; if it stays, stop and start the VM from Lab overview.",
                registered.unwrap_or_default()
            )),
            _ => Built::No,
        })
    }

    fn schedule_url(ctx: &StepCtx<'_>, vm: &str) -> String {
        format!("{}/providers/Microsoft.DevTestLab/schedules/shutdown-computevm-{vm}?api-version=2018-09-15", ctx.lab.rg_url())
    }

    /// The change to the daily shutdown when Lab options now ask for another
    /// time or time zone than the VM has.
    async fn schedule_change(ctx: &StepCtx<'_>) -> Result<Option<String>, String> {
        let Some(schedule) = ctx.api.get_opt(&Self::schedule_url(ctx, &ctx.vm_name()?)).await? else { return Ok(None) };
        let time = schedule.pointer("/properties/dailyRecurrence/time").and_then(Value::as_str).unwrap_or_default();
        let zone = schedule.pointer("/properties/timeZoneId").and_then(Value::as_str).unwrap_or_default();
        let (want_time, want_zone) = (&ctx.lab.options.shutdown_time, &ctx.lab.options.time_zone);
        Ok((time != want_time || !zone.eq_ignore_ascii_case(want_zone)).then(|| {
            format!("Change the daily shutdown from {} ({zone}) to {} ({want_zone})", clock(time), clock(want_time))
        }))
    }

    /// The VM's power state ("running", "deallocated", "stopped", "starting"…),
    /// or None when there is no such VM.
    pub(super) async fn power_state(ctx: &StepCtx<'_>, vm: &str) -> Result<Option<String>, String> {
        let view = Self::vm_url(ctx, vm).replace("?api-version", "/instanceView?api-version");
        let Some(iv) = ctx.api.get_opt(&view).await? else { return Ok(None) };
        Ok(Some(
            iv.get("statuses")
                .and_then(Value::as_array)
                .and_then(|a| a.iter().find_map(|x| x.get("code").and_then(Value::as_str).and_then(|c| c.strip_prefix("PowerState/")).map(str::to_owned)))
                .unwrap_or_default(),
        ))
    }

    /// Starts the lab VM when it is switched off (by its daily shutdown or by
    /// hand), so a step that needs it running can go on. True if it was off.
    pub(super) async fn start_if_off(ctx: &StepCtx<'_>, vm: &str, why: &str) -> Result<bool, String> {
        let off = Self::power_state(ctx, vm).await?.is_some_and(|p| matches!(p.as_str(), "deallocated" | "deallocating" | "stopped" | "stopping"));
        if off {
            ctx.note(format!("{vm} is switched off. Starting it {why}; it switches off again at the lab's daily shutdown time ({} {}).", ctx.lab.options.shutdown_time, ctx.lab.options.time_zone));
            ctx.api.call(Method::Post, &Self::vm_url(ctx, vm).replace("?api-version", "/start?api-version"), None).await?;
        }
        Ok(off)
    }

    /// From one read of the host pool: whether any session host is available,
    /// and the status of the lab VM's own host if it is registered.
    async fn session_hosts(ctx: &StepCtx<'_>, vm: &str) -> Result<(bool, Option<String>), String> {
        let url = format!("{}/sessionHosts?api-version=2024-04-03", Self::host_pool_url(ctx));
        let hosts = match ctx.api.list(&url).await {
            Ok(h) => h,
            Err(ApiError::NotFound(_)) => return Ok((false, None)),
            Err(e) => return Err(e.to_string()),
        };
        let status = |h: &Value| h.pointer("/properties/status").and_then(Value::as_str).unwrap_or("Unknown").to_owned();
        let available = hosts.iter().any(|h| status(h) == "Available");
        // Host names read "<pool>/<computer name>[.<domain>]".
        let own = hosts.iter().find(|h| {
            h.get("name").and_then(Value::as_str).and_then(|n| n.rsplit('/').next()).and_then(|n| n.split('.').next()).is_some_and(|n| n.eq_ignore_ascii_case(vm))
        });
        Ok((available, own.map(status)))
    }

    /// The chosen size if this subscription may use it in the region, else the
    /// first 4 vCPU / 16 GiB equivalent it may (SCSI sizes first). Lab
    /// subscriptions often have older sizes blocked with SkuNotAvailable.
    fn to_build(ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        Ok(Inspection::Needed {
            changes: vec![
                format!("Deploy an AVD desktop (host pool, workspace) and a {} VM {} ({})", ctx.lab.options.desktop_kind(), ctx.vm_name()?, ctx.lab.options.vm_size),
                "Entra join with Intune auto-enrollment, no public IP".into(),
                format!("Auto-shutdown at {} ({})", clock(&ctx.lab.options.shutdown_time), ctx.lab.options.time_zone),
            ],
        })
    }

    /// Before the first build: why Azure would refuse the VM (no 4-core size
    /// open in the region, or too few free cores), or None. A read that fails
    /// says nothing: the build itself then tells.
    async fn capacity_problem(ctx: &StepCtx<'_>) -> Option<String> {
        let region = &ctx.lab.options.region;
        let skus = ctx.api.list(&format!("{ARM}/subscriptions/{}/providers/Microsoft.Compute/skus?api-version=2021-07-01&$filter=location%20eq%20'{region}'", ctx.lab.subscription_id)).await.ok()?;
        if pick_vm_size(&ctx.lab.options.vm_size, &skus).is_none() {
            return Some(Self::no_size(ctx));
        }
        let usages = Self::usages(ctx).await?;
        pick_vm_size_within(&ctx.lab.options.vm_size, &skus, &usages).is_none().then(|| format!(
            "The subscription has too few free cores in {region} for {} or any similar 4-core size the app tries, so Azure would refuse the VM. Choose a smaller size in Lab options > VM size (on the command line: options --vm-size Standard_D2s_v5), another region in Lab options, or ask Azure for more cores: Azure portal > Quotas > Compute.",
            ctx.lab.options.vm_size
        ))
    }

    /// The subscription's core quota in the lab region; None when it cannot be read.
    async fn usages(ctx: &StepCtx<'_>) -> Option<Vec<Value>> {
        let region = &ctx.lab.options.region;
        ctx.api.list(&format!("{ARM}/subscriptions/{}/providers/Microsoft.Compute/locations/{region}/usages?api-version=2023-07-01", ctx.lab.subscription_id)).await.ok()
    }

    fn no_size(ctx: &StepCtx<'_>) -> String {
        format!(
            "The VM size {} (or a similar 4-core size) is not open to this subscription in {}. Choose another region in Lab options (eastus2 or westeurope often work), or ask Azure to open it: https://aka.ms/azureskunotavailable",
            ctx.lab.options.vm_size, ctx.lab.options.region
        )
    }

    /// The size of the lab VM that is already there (a build that failed
    /// part-way, or a VM not registered yet). A new deployment keeps it:
    /// Azure refuses to change a VM's size or disk controller in place, and
    /// its cores already count against the quota a new pick would read.
    pub(crate) async fn existing_size(ctx: &StepCtx<'_>) -> Result<Option<VmSize>, String> {
        let Some(vm) = ctx.api.get_opt(&Self::vm_url(ctx, &ctx.vm_name()?)).await? else {
            return Ok(None);
        };
        let Some(name) = vm.pointer("/properties/hardwareProfile/vmSize").and_then(Value::as_str) else {
            return Ok(None);
        };
        let nvme = vm.pointer("/properties/storageProfile/diskControllerType").and_then(Value::as_str).is_some_and(|c| c.eq_ignore_ascii_case("NVMe"));
        Ok(Some(VmSize { name: name.to_owned(), disk_controller: if nvme { "NVMe" } else { "SCSI" } }))
    }

    pub async fn resolve_size(ctx: &StepCtx<'_>) -> Result<VmSize, String> {
        let url = format!(
            "{ARM}/subscriptions/{}/providers/Microsoft.Compute/skus?api-version=2021-07-01&$filter=location%20eq%20'{}'",
            ctx.lab.subscription_id, ctx.lab.options.region
        );
        let skus = ctx.api.list(&url).await?;
        let usages = Self::usages(ctx).await.unwrap_or_default();
        // A size that fits the free cores first; else the open one, and Azure says why.
        pick_vm_size_within(&ctx.lab.options.vm_size, &skus, &usages)
            .or_else(|| pick_vm_size(&ctx.lab.options.vm_size, &skus))
            .ok_or_else(|| Self::no_size(ctx))
    }

    pub fn parameters(ctx: &StepCtx<'_>, vm_name: &str, size: &VmSize) -> Value {
        let expiry = (chrono::Utc::now() + chrono::Duration::hours(24)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        json!({
            "location": { "value": ctx.lab.options.region },
            "labId": { "value": ctx.lab.lab_id },
            "vmName": { "value": vm_name },
            "vmSize": { "value": size.name },
            "diskControllerType": { "value": size.disk_controller },
            "adminPassword": { "value": random_password() },
            "registrationExpiry": { "value": expiry },
            "shutdownTime": { "value": ctx.lab.options.shutdown_time },
            "timeZone": { "value": ctx.lab.options.time_zone },
            "agentScript": { "value": base64::engine::general_purpose::STANDARD.encode(AVD_AGENT_SCRIPT) },
            "imageSku": { "value": ctx.lab.options.image_sku() },
            "maxSessionLimit": { "value": ctx.lab.options.max_sessions() }
        })
    }
}

#[async_trait]
impl Step for SessionHost {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "session-host", stage: "Endpoint", title: "Build the Entra-joined Windows 11 VM",
            why: "A shared Azure Virtual Desktop host gives you and the lab users a Windows 11 machine that is Entra joined and Intune enrolled from first boot, reachable with your lab user's Entra account and no public IP.",
            mode: StepMode::Wait, reversibility: Reversibility::Partial,
            learn_url: "https://learn.microsoft.com/en-us/azure/virtual-desktop/azure-ad-joined-session-hosts",
            portal_url: Some("https://portal.azure.com/#view/Microsoft_Azure_WVD/WvdManagerMenuBlade/~/hostpools"),
            depends_on: &["resource-group", "mdm-scope", "azure-roles"], est_monthly_usd: 60,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if !ctx.lab.options.include_vm {
            // Turned off after a build: the VM is still there and still bills.
            let vm = ctx.vm_name()?;
            let left = ctx.api.get_opt(&Self::vm_url(ctx, &vm)).await.ok().flatten().is_some();
            return Ok(Inspection::Done {
                evidence: if left {
                    format!("Not chosen in Lab options. VM {vm} from an earlier run is still in the lab and costs money for its disk, and for compute while it runs: Save cost or Dehydrate removes it, or turn the option on again to use it.")
                } else {
                    "VM skipped by choice.".into()
                },
            });
        }
        Ok(match Self::built(ctx).await? {
            Built::WrongKind => Inspection::Needed {
                changes: vec![
                    format!("Rebuild the VM as the desktop Lab options ask for (replaces {}, about 15 min)", ctx.vm_name()?),
                    format!("{}, Entra join with Intune auto-enrollment, no public IP", ctx.lab.options.desktop_kind()),
                ],
            },
            Built::Ready(evidence) => match Self::schedule_change(ctx).await? {
                // Lab options changed after the build: only the schedule is updated.
                Some(change) => Inspection::Needed { changes: vec![change] },
                None => Inspection::Done { evidence },
            },
            Built::Absent => match Self::capacity_problem(ctx).await {
                Some(reason) => Inspection::Blocked { reason },
                None => Self::to_build(ctx)?,
            },
            Built::No => Self::to_build(ctx)?,
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        // Built already: only the daily shutdown changed in Lab options.
        if let Built::Ready(_) = Self::built(ctx).await? {
            let vm = ctx.vm_name()?;
            let url = Self::schedule_url(ctx, &vm);
            let mut schedule = ctx.api.get(&url).await?;
            schedule["properties"]["dailyRecurrence"]["time"] = json!(ctx.lab.options.shutdown_time);
            schedule["properties"]["timeZoneId"] = json!(ctx.lab.options.time_zone);
            ctx.api.call(Method::Put, &url, Some(json!({ "location": schedule["location"], "tags": schedule["tags"], "properties": schedule["properties"] }))).await?;
            return Ok(format!("{vm} now switches off every day at {} ({}).", clock(&ctx.lab.options.shutdown_time), ctx.lab.options.time_zone));
        }
        let url = Self::deployment_url(ctx);
        let running = ctx
            .api
            .get_opt(&url)
            .await?
            .and_then(|d| d.pointer("/properties/provisioningState").and_then(Value::as_str).map(str::to_owned))
            .is_some_and(|s| matches!(s.as_str(), "Running" | "Accepted" | "Creating"));
        if !running && Self::is_personal_pool(ctx).await? {
            Self::remove_personal_desktop(ctx).await?;
        }
        if !running {
            let template: Value = serde_json::from_str(AVD_TEMPLATE).map_err(|e| format!("Bad embedded template: {e}"))?;
            // A VM Azure never got running (no room for its size) is rebuilt
            // at the size Lab options asks for now, as the advice said.
            let vm_name = ctx.vm_name()?;
            let failed = ctx.api.get_opt(&Self::vm_url(ctx, &vm_name)).await?.is_some_and(|vm| {
                vm.pointer("/properties/provisioningState").and_then(Value::as_str) == Some("Failed")
                    && !vm.pointer("/properties/hardwareProfile/vmSize").and_then(Value::as_str).unwrap_or_default().eq_ignore_ascii_case(&ctx.lab.options.vm_size)
            });
            if failed {
                Self::delete_vm(ctx, &vm_name).await?;
            }
            let size = match Self::existing_size(ctx).await? {
                Some(size) => {
                    if !size.name.eq_ignore_ascii_case(&ctx.lab.options.vm_size) {
                        ctx.note(format!("The lab VM already exists as {}, so the build keeps that size (Lab options says {}). To change it, choose Save cost (it removes the VM), then Continue hydrating.", size.name, ctx.lab.options.vm_size));
                    }
                    size
                }
                None => Self::resolve_size(ctx).await?,
            };
            ctx.set_output("vmSize", &size.name)?;
            let vm_name = Self::choose_vm_name(ctx).await?;
            ctx.note(format!("Starting the Azure deployment for {vm_name} ({}).", size.name));
            ctx.api
                .call(Method::Put, &url, Some(json!({
                    "properties": { "mode": "Incremental", "template": template, "parameters": Self::parameters(ctx, &vm_name, &size) }
                })))
                .await?;
        }
        // Deployments take 15–30 minutes; poll without holding a token-bearing request open.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(50 * 60);
        let started = tokio::time::Instant::now();
        loop {
            super::stop::pause(&ctx.lab.lab_id, Duration::from_secs(30)).await?;
            let doing = Self::deployment_activity(ctx).await;
            ctx.note(format!("{doing} ({} min so far). Next check in 30 s.", started.elapsed().as_secs() / 60));
            let deployment = ctx.api.get(&url).await?;
            match deployment.pointer("/properties/provisioningState").and_then(Value::as_str) {
                Some("Succeeded") => break,
                Some("Failed") | Some("Canceled") => {
                    let all = deployment.pointer("/properties/error").map(Value::to_string).unwrap_or_default();
                    if all.contains("hostname is already used") {
                        return Err("The VM could not join Entra: Entra still holds a device with its name from an earlier build. Choose Continue hydrating: the app replaces the VM under a new name.".into());
                    }
                    return Err(match deployment.pointer("/properties/error").and_then(deployment_error) {
                        Some((code, message)) => format!("VM deployment failed ({code}): {message} {}", deployment_next_step(&code, &message, ctx)),
                        None => "VM deployment failed and Azure gave no reason. Open the lab resource group > Deployments > e7lab-session-host in the Azure portal to read it, then choose Continue hydrating.".into(),
                    }.trim_end().to_owned());
                }
                _ if tokio::time::Instant::now() > deadline => {
                    return Err("VM deployment is still running after 50 minutes. Choose Continue hydrating later to check again.".into())
                }
                _ => {}
            }
        }
        // Everything is inside the resource group, which dehydration deletes.
        // The Entra and Intune device records are recorded by the enrollment step.
        Ok(format!("{} deployed.", ctx.vm_name()?))
    }

    async fn verify(&self, ctx: &StepCtx<'_>) -> Result<bool, String> {
        Ok(matches!(Self::built(ctx).await?, Built::Ready(_)) && Self::schedule_change(ctx).await?.is_none())
    }

    fn verify_timeout(&self) -> Duration {
        Duration::from_secs(20 * 60)
    }
}

pub struct IntuneEnrollment;

impl IntuneEnrollment {
    async fn entra_object_id(ctx: &StepCtx<'_>, device: &Value) -> Result<Option<String>, String> {
        let device_id = s(device, "azureADDeviceId");
        if device_id.is_empty() {
            return Ok(None);
        }
        Ok(find_one(ctx.api, &format!("{GRAPH}/v1.0/devices?$filter=deviceId%20eq%20'{device_id}'&$select=id")).await?.map(|d| s(&d, "id")))
    }

    async fn in_lab_group(ctx: &StepCtx<'_>, device: &Value) -> Result<bool, String> {
        let Some(object_id) = Self::entra_object_id(ctx, device).await? else { return Ok(false) };
        let group_id = ctx.require_output("groupId")?;
        let members = ctx.api.list(&format!("{GRAPH}/v1.0/groups/{group_id}/members/microsoft.graph.device?$select=id")).await?;
        Ok(members.iter().any(|m| s(m, "id") == object_id))
    }

    /// The Intune record of the VM. A rebuilt VM can leave a stale record
    /// with the same name: prefer one whose Entra device still exists, then
    /// the most recent check-in.
    async fn find_device(ctx: &StepCtx<'_>) -> Result<Option<Value>, String> {
        let url = format!(
            "{GRAPH}/v1.0/deviceManagement/managedDevices?$filter=deviceName%20eq%20'{}'&$select=id,deviceName,azureADDeviceId,complianceState,lastSyncDateTime",
            enc(&ctx.vm_name()?)
        );
        let mut devices = ctx.api.list(&url).await?;
        if devices.len() <= 1 {
            return Ok(devices.pop());
        }
        devices.sort_by_key(|d| std::cmp::Reverse(s(d, "lastSyncDateTime")));
        for device in &devices {
            if Self::entra_object_id(ctx, device).await?.is_some() {
                return Ok(Some(device.clone()));
            }
        }
        Ok(devices.into_iter().next())
    }

    /// Journal the VM's Entra device as soon as Entra lists it, so a teardown
    /// before Intune enrollment still removes it.
    async fn journal_entra_device(ctx: &StepCtx<'_>, object_id: &str) -> Result<(), String> {
        let delete_url = format!("{GRAPH}/v1.0/devices/{object_id}");
        let journaled = ctx.journal.open_entries(&ctx.lab.lab_id)?.iter().any(|e| matches!(&e.change, Change::Created { delete_url: u, .. } if *u == delete_url));
        if !journaled {
            ctx.record(Change::Created { label: format!("Entra device {}", ctx.vm_name()?), delete_url, purge_url: None })?;
        }
        Ok(())
    }

    async fn entra_device_by_name(ctx: &StepCtx<'_>) -> Result<Option<String>, String> {
        let url = format!("{GRAPH}/v1.0/devices?$filter=displayName%20eq%20'{}'&$select=id,displayName", enc(&ctx.vm_name()?));
        Ok(find_one(ctx.api, &url).await?.map(|d| s(&d, "id")))
    }
}

#[async_trait]
impl Step for IntuneEnrollment {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "intune-enrollment", stage: "Endpoint", title: "Wait for the VM to appear in Intune",
            why: "Entra join and Intune enrollment are separate gates. The VM must check in with Intune before Defender onboarding and app installs can reach it.",
            mode: StepMode::Wait, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/intune/intune-service/fundamentals/azure-virtual-desktop",
            portal_url: Some("https://intune.microsoft.com/#view/Microsoft_Intune_DeviceSettings/DevicesWindowsMenu/~/windowsDevices"),
            depends_on: &["session-host"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if !ctx.lab.options.include_vm {
            return Ok(Inspection::Done { evidence: "VM skipped by choice.".into() });
        }
        Ok(match (Self::find_device(ctx).await?, ctx.output("managedDeviceId")?) {
            (Some(device), Some(recorded)) if s(&device, "id") == recorded => {
                if !Self::in_lab_group(ctx, &device).await? {
                    return Ok(Inspection::Needed { changes: vec![format!("Add {} to {}", ctx.vm_name()?, ctx.lab.group_name())] });
                }
                Inspection::Done { evidence: format!("{} is managed by Intune (last sync {}) and in {}.", s(&device, "deviceName"), s(&device, "lastSyncDateTime"), ctx.lab.group_name()) }
            }
            _ => Inspection::Needed { changes: vec![format!("Wait until {} checks in with Intune (up to 30 minutes)", ctx.vm_name()?)] },
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        // A VM that is switched off never checks in: start it first.
        SessionHost::start_if_off(ctx, &ctx.vm_name()?, "so it can check in with Intune").await?;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30 * 60);
        let device = loop {
            if let Some(device) = Self::find_device(ctx).await? {
                break device;
            }
            if let Some(object_id) = Self::entra_device_by_name(ctx).await? {
                Self::journal_entra_device(ctx, &object_id).await?;
            }
            if tokio::time::Instant::now() > deadline {
                return Err(format!("{} has not checked in with Intune after 30 minutes. Connect to it once (Lab overview > Open Windows App), then choose Continue hydrating.", ctx.vm_name()?));
            }
            ctx.note(format!("Checked Intune: {} has not checked in yet. Next check in 60 s.", ctx.vm_name()?));
            super::stop::pause(&ctx.lab.lab_id, Duration::from_secs(60)).await?;
        };
        let managed_id = s(&device, "id");
        let entra_object_id = Self::entra_object_id(ctx, &device).await?;
        let already_recorded = ctx.output("managedDeviceId")?.as_deref() == Some(managed_id.as_str());
        // Entra device first in the journal so it is removed after the Intune record.
        // Tracked on its own: on a first pass it may not be visible yet.
        match entra_object_id.as_ref() {
            Some(id) => Self::journal_entra_device(ctx, id).await?,
            // Not linked yet: the device may still be listed by name.
            None => {
                if let Some(id) = Self::entra_device_by_name(ctx).await? {
                    Self::journal_entra_device(ctx, &id).await?;
                }
            }
        }
        if !already_recorded {
            ctx.record(Change::Created {
                label: format!("Intune device record {}", ctx.vm_name()?),
                delete_url: format!("{GRAPH}/v1.0/deviceManagement/managedDevices/{managed_id}"),
                purge_url: None,
            })?;
            ctx.set_output("managedDeviceId", &managed_id)?;
        }
        // Device-targeted policies (EDR onboarding, compliance) reach the VM through the lab group.
        let Some(object_id) = entra_object_id else {
            return Err("The VM is in Intune but its Entra device is not visible yet. Choose Continue hydrating in a few minutes.".into());
        };
        if !Self::in_lab_group(ctx, &device).await? {
            let group_id = ctx.require_output("groupId")?;
            ctx.api
                .call(Method::Post, &format!("{GRAPH}/v1.0/groups/{group_id}/members/$ref"), Some(json!({
                    "@odata.id": format!("{GRAPH}/v1.0/directoryObjects/{object_id}")
                })))
                .await?;
            ctx.record(Change::Created {
                label: format!("{} in {}", ctx.vm_name()?, ctx.lab.group_name()),
                delete_url: format!("{GRAPH}/v1.0/groups/{group_id}/members/{object_id}/$ref"),
                purge_url: None,
            })?;
        }
        Ok(format!("{} is enrolled in Intune and in {}.", ctx.vm_name()?, ctx.lab.group_name()))
    }

    fn verify_timeout(&self) -> Duration {
        Duration::from_secs(60)
    }
}

/// Defender for Endpoint's Mobile Threat Defense connector ID in Intune.
const MDE_CONNECTOR_ID: &str = "fc780465-2017-40d4-a0c5-307022471b92";

pub struct DefenderIntuneConnection;

#[async_trait]
impl Step for DefenderIntuneConnection {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "defender-intune", stage: "Endpoint", title: "Connect Defender for Endpoint to Intune",
            why: "This connection lets Intune push Defender onboarding and lets Defender risk feed Intune compliance. The app turns on the Intune side; the Defender side is a portal switch if it is not already on.",
            mode: StepMode::Auto, reversibility: Reversibility::Partial,
            learn_url: "https://learn.microsoft.com/en-us/intune/intune-service/protect/advanced-threat-protection-configure",
            portal_url: Some("https://security.microsoft.com/securitysettings/endpoints/integration"),
            depends_on: &[], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        let connector = Self::connector(ctx).await?;
        let partner_on = connector.as_ref().is_some_and(|c| matches!(s(c, "partnerState").as_str(), "available" | "enabled"));
        let windows_on = connector.as_ref().and_then(|c| c.get("windowsEnabled")).and_then(Value::as_bool).unwrap_or(false);
        Ok(match (partner_on, windows_on) {
            (true, true) => Inspection::Done { evidence: "Defender for Endpoint connector is active in Intune for Windows.".into() },
            (true, false) => Inspection::Needed { changes: vec!["Intune: connect Windows devices to Defender for Endpoint".into()] },
            (false, _) => Inspection::Needed {
                changes: vec![
                    "In the Defender portal: System > Settings > Endpoints > General > Advanced features > Intune connection: On, then Save preferences (portal only)".into(),
                    "Intune: connect Windows devices to Defender for Endpoint".into(),
                ],
            },
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let connector = Self::connector(ctx).await?;
        let partner_on = connector.as_ref().is_some_and(|c| matches!(s(c, "partnerState").as_str(), "available" | "enabled"));
        if !partner_on {
            ctx.record(Change::Manual {
                label: "Defender for Endpoint ↔ Intune connection".into(),
                undo_hint: "Tenant-wide setting turned on in the portal. Leave it on, or turn off Intune connection in Defender > System > Settings > Endpoints > Advanced features.".into(),
                portal_url: "https://security.microsoft.com/securitysettings/endpoints/integration".into(),
            })?;
            return Err(format!("{NEEDS_PORTAL} In the Defender portal, go to System > Settings > Endpoints > General > Advanced features, turn on Intune connection and choose Save preferences; Microsoft offers no API for it. Then choose Continue hydrating: the app finishes the Intune side."));
        }
        let url = format!("{GRAPH}/beta/deviceManagement/mobileThreatDefenseConnectors/{MDE_CONNECTOR_ID}");
        let applied = json!({ "windowsEnabled": true });
        let entry = ctx.record_first(&Change::Patched {
            label: "Intune: Windows devices connected to Defender for Endpoint".into(),
            url: url.clone(),
            restore_method: "PATCH".into(),
            prior: json!({ "windowsEnabled": false }),
            applied: applied.clone(),
            compare_keys: vec!["windowsEnabled".into()],
        })?;
        let result = ctx.api.call(Method::Patch, &url, Some(applied)).await;
        if let Err(e) = &result {
            ctx.abandon(entry, e)?;
        }
        match result {
            Ok(_) => {}
            Err(ApiError::Permission(_)) => {
                return Err(format!("{NEEDS_PORTAL} The lab app lacks DeviceManagementServiceConfig.ReadWrite.All (run Set up this tenant again to add it). Or turn on Intune > Endpoint security > Microsoft Defender for Endpoint > Connect Windows devices, then choose Continue hydrating."));
            }
            Err(e) => return Err(e.to_string()),
        }
        Ok("Windows devices are connected to Defender for Endpoint in Intune.".into())
    }
}

impl DefenderIntuneConnection {
    async fn connector(ctx: &StepCtx<'_>) -> Result<Option<Value>, String> {
        ctx.api
            .get_opt(&format!("{GRAPH}/beta/deviceManagement/mobileThreatDefenseConnectors/{MDE_CONNECTOR_ID}"))
            .await
            .map_err(|e| e.to_string())
    }
}

pub struct MdeOnboardingPolicy;

#[async_trait]
impl Step for MdeOnboardingPolicy {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "mde-onboarding", stage: "Endpoint", title: "Onboard the VM to Defender with an Intune EDR policy",
            why: "An Endpoint detection and response policy assigned to the lab group onboards the VM's Defender sensor. Local AI agent discovery needs this sensor running.",
            mode: StepMode::Auto, reversibility: Reversibility::Partial,
            learn_url: "https://learn.microsoft.com/en-us/intune/intune-service/protect/endpoint-security-edr-policy",
            portal_url: Some("https://intune.microsoft.com/#view/Microsoft_Intune_Workflows/SecurityManagementMenu/~/edr"),
            depends_on: &["defender-intune", "lab-group"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        let policies = ctx
            .api
            .list(&format!("{GRAPH}/beta/deviceManagement/configurationPolicies?$select=id,name,platforms,templateReference&$expand=assignments"))
            .await?;
        // A policy only onboards the lab VM if it targets the lab group or all
        // devices; an EDR policy left from another lab does not count, nor
        // one that offboards devices.
        let group_id = ctx.output("groupId")?.unwrap_or_default();
        let ours = format!("E7 Lab {} EDR onboarding", ctx.lab.lab_id);
        let mut edr = None;
        for p in policies.iter().filter(|p| windows_edr(p) && edr_targets_lab(p, &group_id)) {
            if s(p, "name") == ours || matches!(edr_package(ctx.api, &s(p, "id")).await.as_deref(), Some("autofromconnector" | "onboard")) {
                edr = Some(p);
                break;
            }
        }
        Ok(match edr {
            Some(policy) => Inspection::Done { evidence: format!("EDR policy '{}' is assigned to the lab VM.", s(policy, "name")) },
            None => Inspection::Needed {
                changes: vec![format!(
                    "Create an Endpoint detection and response policy (Windows), onboarding from connector, assigned to {}",
                    ctx.lab.group_name()
                )],
            },
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let group_id = ctx.require_output("groupId")?;
        let name = format!("E7 Lab {} EDR onboarding", ctx.lab.lab_id);
        let assign = |id: String| async move {
            ctx.api
                .call(Method::Post, &format!("{GRAPH}/beta/deviceManagement/configurationPolicies/{id}/assign"), Some(json!({
                    "assignments": [{ "target": { "@odata.type": "#microsoft.graph.groupAssignmentTarget", "groupId": group_id } }]
                })))
                .await
        };
        // 0. A retry after a failed assignment: the lab's policy already exists.
        let existing = ctx.api.list(&format!("{GRAPH}/beta/deviceManagement/configurationPolicies?$select=id,name")).await?;
        if let Some(p) = existing.iter().find(|p| s(p, "name") == name) {
            // Made for this lab (on another computer, or before a failed
            // assignment): on this computer's record from now on.
            ctx.adopt("Intune EDR onboarding policy", &format!("{GRAPH}/beta/deviceManagement/configurationPolicies/{}", s(p, "id")), None)?;
            // Made in the portal after an earlier run asked for it: Dehydrate
            // now deletes it through this record, so the portal reminder goes.
            for entry in ctx.journal.open_entries(&ctx.lab.lab_id)? {
                if entry.step_id == ctx.step_id && matches!(entry.change, Change::Manual { .. }) {
                    ctx.journal.mark_undone(entry.id)?;
                }
            }
            assign(s(p, "id")).await?;
            return Ok(format!("Assigned the existing EDR policy '{name}' to {}.", ctx.lab.group_name()));
        }
        // 1. Create it. Intune swaps the placeholder secret for the connector's
        //    onboarding package once the Defender connector is connected.
        let label = "Intune EDR onboarding policy";
        let find = format!("{GRAPH}/beta/deviceManagement/configurationPolicies?$select=id,name");
        let delete_tpl = format!("{GRAPH}/beta/deviceManagement/configurationPolicies/{{id}}");
        let entry = ctx.pending(label, &find, Some(("name", &name)), &delete_tpl, None)?;
        let first_error = match ctx.api.call(Method::Post, &format!("{GRAPH}/beta/deviceManagement/configurationPolicies"), Some(edr_policy_body(&name))).await {
            Ok(created) => {
                let id = s(&created, "id");
                ctx.created(entry, label, &id, &delete_tpl, None)?;
                assign(id).await?;
                return Ok(format!("Created EDR policy '{name}' (onboarding from the Defender connector) for {}.", ctx.lab.group_name()));
            }
            Err(e) => {
                ctx.abandon(entry, &e)?;
                e.to_string()
            }
        };
        // 2. Duplicate an existing connector-based EDR policy, which carries the package over.
        //    Only a Windows policy that onboards from the connector: never
        //    an offboarding policy or one with a hand-made package.
        let policies = ctx
            .api
            .list(&format!("{GRAPH}/beta/deviceManagement/configurationPolicies?$select=id,name,platforms,templateReference"))
            .await?;
        let mut source = None;
        for p in policies.iter().filter(|p| windows_edr(p)) {
            if edr_package(ctx.api, &s(p, "id")).await.as_deref() == Some("autofromconnector") {
                source = Some(p);
                break;
            }
        }
        if let Some(source) = source {
            let entry = ctx.pending(label, &find, Some(("name", &name)), &delete_tpl, None)?;
            let copy = ctx
                .api
                .call(Method::Post, &format!("{GRAPH}/beta/deviceManagement/configurationPolicies/{}/createCopy", s(source, "id")), Some(json!({
                    "displayName": name,
                    "description": format!("Onboards {} devices to Defender for Endpoint. Managed by E7 Lab Hydrator.", ctx.lab.group_name())
                })))
                .await;
            let copy = match copy {
                Ok(copy) => copy,
                Err(e) => {
                    ctx.abandon(entry, &e)?;
                    return Err(e.to_string());
                }
            };
            let id = s(&copy, "id");
            ctx.created(entry, label, &id, &delete_tpl, None)?;
            assign(id).await?;
            return Ok(format!("Created EDR policy '{name}' (copied from '{}', onboarding from the Defender connector) for {}.", s(source, "name"), ctx.lab.group_name()));
        }
        // 3. Guide the portal step, with the reason the API refused.
        ctx.record(Change::Manual {
            label: "Intune EDR onboarding policy".into(),
            undo_hint: format!("Delete '{name}' in Intune > Endpoint security > Endpoint detection and response."),
            portal_url: "https://intune.microsoft.com/#view/Microsoft_Intune_Workflows/SecurityManagementMenu/~/edr".into(),
        })?;
        Err(format!(
            "{NEEDS_PORTAL} Intune > Endpoint security > Endpoint detection and response > Create policy: Windows, Endpoint detection and response. Name it '{name}', set Microsoft Defender for Endpoint client configuration package type to Auto from connector, assign it to {}, then choose Check now. (The API refused: {})",
            ctx.lab.group_name(),
            super::summarize_error(&first_error)
        ))
    }
}

/// An Intune Endpoint detection and response policy for Windows.
fn windows_edr(policy: &Value) -> bool {
    policy
        .pointer("/templateReference/templateFamily")
        .and_then(Value::as_str)
        .is_some_and(|f| f.eq_ignore_ascii_case("endpointSecurityEndpointDetectionAndResponse"))
        && policy.get("platforms").and_then(Value::as_str).is_none_or(|p| p.eq_ignore_ascii_case("windows10"))
}

/// How an EDR policy sets up the Defender sensor (its client configuration
/// package type): autofromconnector, onboard or offboard. None when the
/// policy cannot be read.
async fn edr_package(api: &dyn Api, id: &str) -> Option<String> {
    let settings = api.list(&format!("{GRAPH}/beta/deviceManagement/configurationPolicies/{id}/settings")).await.ok()?;
    edr_package_of(&settings)
}

pub fn edr_package_of(settings: &[Value]) -> Option<String> {
    const SETTING: &str = "device_vendor_msft_windowsadvancedthreatprotection_configurationtype";
    settings.iter().find_map(|setting| {
        let instance = setting.get("settingInstance")?;
        if instance.get("settingDefinitionId").and_then(Value::as_str) != Some(SETTING) {
            return None;
        }
        let value = instance.pointer("/choiceSettingValue/value").and_then(Value::as_str)?;
        Some(value.strip_prefix(SETTING).unwrap_or(value).trim_start_matches('_').to_ascii_lowercase())
    })
}

/// The innermost code and message of an ARM deployment error: Azure wraps
/// the cause in layers of details, sometimes as JSON inside a message.
/// Every failure a deployment's error holds, deepest first: a deployment
/// that failed for two resources names both.
pub fn deployment_errors(error: &Value) -> Vec<(String, String)> {
    let details = error.get("details").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut found: Vec<(String, String)> = details.iter().filter_map(deployment_error).collect();
    found.dedup();
    if found.is_empty() {
        found.extend(deployment_error(error));
    }
    found
}

pub fn deployment_error(error: &Value) -> Option<(String, String)> {
    let parsed;
    let error = match error.get("message").and_then(Value::as_str).map(str::trim) {
        Some(m) if m.starts_with('{') && error.get("details").is_none() => match serde_json::from_str::<Value>(m) {
            Ok(inner) => {
                parsed = inner;
                parsed.get("error").unwrap_or(&parsed)
            }
            Err(_) => error,
        },
        _ => error,
    };
    let details = error.get("details").and_then(Value::as_array).cloned().unwrap_or_default();
    // A detail that explains more beats this layer's summary.
    for detail in &details {
        if let Some(found) = deployment_error(detail) {
            return Some(found);
        }
    }
    let message = error.get("message").and_then(Value::as_str).unwrap_or_default().trim();
    if message.is_empty() {
        return None;
    }
    let code = error.get("code").and_then(Value::as_str).unwrap_or("Failed");
    Some((code.to_owned(), message.to_owned()))
}

/// What to do about a failed VM deployment, by Azure's error code.
pub(crate) fn deployment_next_step(code: &str, message: &str, ctx: &StepCtx<'_>) -> String {
    // The size the deployment used: Lab options' size, or the one the app
    // picked because that one had no free cores.
    let preferred = &ctx.lab.options.vm_size;
    let deployed = ctx.output("vmSize").ok().flatten().unwrap_or_else(|| preferred.clone());
    let size = if deployed.eq_ignore_ascii_case(preferred) { deployed } else { format!("{deployed} (the app chose it because {preferred} had no free cores)") };
    let region = &ctx.lab.options.region;
    match code {
        "AllocationFailed" | "ZonalAllocationFailed" | "OverconstrainedAllocationRequest" | "SkuNotAvailable" => format!(
            "Azure has no capacity for {size} in {region} right now. Choose another size in Lab options > VM size (on the command line: options --vm-size <size>), or try again later with Continue hydrating."
        ),
        "QuotaExceeded" | "OperationNotAllowed" if message.to_ascii_lowercase().contains("quota") => format!(
            "The subscription's core quota in {region} is used up for {size}. Choose a smaller size in Lab options > VM size (on the command line: options --vm-size Standard_D2s_v5), free cores, or request more in the Azure portal (Quotas), then choose Continue hydrating."
        ),
        "RequestDisallowedByPolicy" => "An Azure Policy on the subscription refuses it: ask the subscription owner for an exemption for the lab resource group, then choose Continue hydrating.".into(),
        "VMExtensionProvisioningError" | "VMAgentStatusCommunicationError" => {
            "A setup extension inside the VM failed (desktop agent or Entra sign-in). Choose Continue hydrating to try again; if it fails twice, choose Save cost (it removes the VM) and then Continue hydrating to build it again.".into()
        }
        _ => "Choose Continue hydrating to try again; if the same error comes back, it will not clear by itself.".into(),
    }
}

/// Intune EDR policy (Windows) with the onboarding package "Auto from connector".
/// The connector secret is sent as a placeholder; Intune replaces it.
pub fn edr_policy_body(name: &str) -> Value {
    json!({
        "name": name,
        "description": "Onboards lab devices to Microsoft Defender for Endpoint through the Intune connector. Managed by E7 Lab Hydrator.",
        "platforms": "windows10",
        "technologies": "mdm,microsoftSense",
        "roleScopeTagIds": ["0"],
        "templateReference": { "templateId": "0385b795-0f2f-44ac-8602-9f65bf6adede_1" },
        "settings": [
            {
                "@odata.type": "#microsoft.graph.deviceManagementConfigurationSetting",
                "settingInstance": {
                    "@odata.type": "#microsoft.graph.deviceManagementConfigurationChoiceSettingInstance",
                    "settingDefinitionId": "device_vendor_msft_windowsadvancedthreatprotection_configurationtype",
                    "settingInstanceTemplateReference": { "settingInstanceTemplateId": "23ab0ea3-1b12-429a-8ed0-7390cf699160" },
                    "choiceSettingValue": {
                        "@odata.type": "#microsoft.graph.deviceManagementConfigurationChoiceSettingValue",
                        "value": "device_vendor_msft_windowsadvancedthreatprotection_configurationtype_autofromconnector",
                        "settingValueTemplateReference": { "settingValueTemplateId": "e5c7c98c-c854-4140-836e-bd22db59d651" },
                        "children": [{
                            "@odata.type": "#microsoft.graph.deviceManagementConfigurationSimpleSettingInstance",
                            "settingDefinitionId": "device_vendor_msft_windowsadvancedthreatprotection_onboarding_fromconnector",
                            "simpleSettingValue": {
                                "@odata.type": "#microsoft.graph.deviceManagementConfigurationSecretSettingValue",
                                "value": "Microsoft ATP connector enabled",
                                "valueState": "notEncrypted"
                            }
                        }]
                    }
                }
            },
            {
                "@odata.type": "#microsoft.graph.deviceManagementConfigurationSetting",
                "settingInstance": {
                    "@odata.type": "#microsoft.graph.deviceManagementConfigurationChoiceSettingInstance",
                    "settingDefinitionId": "device_vendor_msft_windowsadvancedthreatprotection_configuration_samplesharing",
                    "settingInstanceTemplateReference": { "settingInstanceTemplateId": "6998c81e-2814-4f5e-b492-a6159128a97b" },
                    "choiceSettingValue": {
                        "@odata.type": "#microsoft.graph.deviceManagementConfigurationChoiceSettingValue",
                        "value": "device_vendor_msft_windowsadvancedthreatprotection_configuration_samplesharing_1",
                        "settingValueTemplateReference": { "settingValueTemplateId": "f72c326c-7c5b-4224-b890-0b9b54522bd9" },
                        "children": []
                    }
                }
            }
        ]
    })
}

/// True when an EDR policy's assignments reach the lab group's devices.
pub fn edr_targets_lab(policy: &Value, group_id: &str) -> bool {
    policy.get("assignments").and_then(Value::as_array).is_some_and(|list| {
        list.iter().any(|a| {
            let kind = a.pointer("/target/@odata.type").and_then(Value::as_str).unwrap_or_default();
            kind.ends_with("allDevicesAssignmentTarget")
                || (kind.ends_with("groupAssignmentTarget") && !group_id.is_empty() && a.pointer("/target/groupId").and_then(Value::as_str) == Some(group_id))
        })
    })
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_assignment_names_are_stable_guids() {
        let a = role_assignment_name("abc123", "p1", azure_role::CONTRIBUTOR);
        assert_eq!(a, role_assignment_name("abc123", "p1", azure_role::CONTRIBUTOR));
        assert_ne!(a, role_assignment_name("abc123", "p2", azure_role::CONTRIBUTOR));
        assert!(uuid::Uuid::parse_str(&a).is_ok());
    }

    #[test]
    fn random_passwords_meet_entra_complexity() {
        let p = random_password();
        assert!(p.len() >= 16);
        assert!(p.chars().any(|c| c.is_ascii_lowercase()) || p.chars().any(|c| c.is_ascii_digit()));
        assert!(p.chars().any(|c| c.is_ascii_uppercase()));
        assert!(p.contains('!'));
        assert_ne!(p, random_password());
    }

    #[test]
    fn catalog_dependencies_point_backwards() {
        let catalog = catalog();
        let ids: Vec<_> = catalog.iter().map(|s| s.info().id).collect();
        for (i, step) in catalog.iter().enumerate() {
            for dep in step.info().depends_on {
                let at = ids.iter().position(|id| id == dep).unwrap_or_else(|| panic!("{dep} missing"));
                assert!(at < i, "{} depends on later step {dep}", ids[i]);
            }
        }
    }

    #[test]
    fn a_failed_deployment_names_azures_innermost_cause() {
        let wrapped = json!({"code": "DeploymentFailed", "message": "At least one resource deployment operation failed.", "details": [
            {"code": "ResourceDeploymentFailure", "message": "The resource write operation failed to complete successfully, because it reached terminal provisioning state 'Failed'.", "details": [
                {"code": "AllocationFailed", "message": "Allocation failed. We do not have sufficient capacity for the requested VM size in this region."}
            ]}
        ]});
        let (code, message) = deployment_error(&wrapped).unwrap();
        assert_eq!(code, "AllocationFailed");
        assert!(message.starts_with("Allocation failed."));
        let json_inside = json!({"code": "DeploymentFailed", "message": "failed", "details": [
            {"code": "Conflict", "message": "{\"status\":\"Failed\",\"error\":{\"code\":\"VMExtensionProvisioningError\",\"message\":\"VM has reported a failure when processing extension 'AADLoginForWindows'.\"}}"}
        ]});
        assert_eq!(deployment_error(&json_inside).unwrap().0, "VMExtensionProvisioningError");
        assert_eq!(deployment_error(&json!({"code": "X", "message": ""})), None);
    }

    #[test]
    fn a_vm_size_whose_family_has_no_free_cores_falls_back_to_one_that_fits() {
        let sku = |name: &str, family: &str, cores: &str| json!({"resourceType": "virtualMachines", "name": name, "family": family,
            "capabilities": [{"name": "vCPUs", "value": cores}, {"name": "DiskControllerTypes", "value": "SCSI"}]});
        let skus = [sku("Standard_D4s_v5", "standardDSv5Family", "4"), sku("Standard_D4as_v5", "standardDASv5Family", "4"), sku("Standard_D8s_v5", "standardDSv5Family", "8")];
        let usage = |name: &str, used: f64, limit: f64| json!({"name": {"value": name}, "currentValue": used, "limit": limit});
        let usages = [usage("cores", 0.0, 20.0), usage("standardDSv5Family", 0.0, 0.0), usage("standardDASv5Family", 0.0, 10.0)];
        assert_eq!(pick_vm_size_within("Standard_D4s_v5", &skus, &usages).unwrap().name, "Standard_D4as_v5");
        // A size typed with 8 cores is measured against 8, not 4.
        let usages = [usage("cores", 0.0, 6.0), usage("standardDSv5Family", 0.0, 100.0), usage("standardDASv5Family", 0.0, 100.0)];
        assert_eq!(pick_vm_size_within("Standard_D8s_v5", &skus, &usages).unwrap().name, "Standard_D4s_v5");
        // Nothing fits the region's cores: none.
        assert!(pick_vm_size_within("Standard_D4s_v5", &skus, &[usage("cores", 18.0, 20.0)]).is_none());
        // Quota unknown: the first open size.
        assert_eq!(pick_vm_size_within("Standard_D4s_v5", &skus, &[]).unwrap().name, "Standard_D4s_v5");
    }

    #[test]
    fn blocked_vm_size_falls_back_to_an_open_equivalent() {
        let skus = vec![
            json!({"resourceType": "virtualMachines", "name": "Standard_D4s_v5", "restrictions": [{"type": "Location", "reasonCode": "NotAvailableForSubscription"}]}),
            json!({"resourceType": "virtualMachines", "name": "Standard_D4s_v3", "restrictions": [{"type": "Zone"}], "capabilities": []}),
            json!({"resourceType": "virtualMachines", "name": "Standard_D4as_v6", "restrictions": [], "capabilities": [{"name": "DiskControllerTypes", "value": "NVMe"}]}),
        ];
        assert_eq!(pick_vm_size("Standard_D4s_v5", &skus).unwrap(), VmSize { name: "Standard_D4s_v3".into(), disk_controller: "SCSI" });
        assert_eq!(pick_vm_size("Standard_D4as_v6", &skus).unwrap(), VmSize { name: "Standard_D4as_v6".into(), disk_controller: "NVMe" });
        assert!(pick_vm_size("Standard_D4s_v5", &skus[..1]).is_none());
    }

    #[test]
    fn avd_template_is_valid_json_with_required_parameters() {
        let template: Value = serde_json::from_str(AVD_TEMPLATE).unwrap();
        for p in ["location", "labId", "vmName", "vmSize", "diskControllerType", "adminPassword", "registrationExpiry", "shutdownTime", "timeZone", "agentScript"] {
            assert!(template.pointer(&format!("/parameters/{p}")).is_some(), "missing parameter {p}");
        }
    }
}


/// The session host of the lab's host pool, as the Windows App sees it.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopAccess {
    pub host: String,
    /// Azure Virtual Desktop's status of the host, or "NotRegistered".
    pub status: String,
    pub assigned_user: Option<String>,
    /// The VM's power state ("running", "deallocated", ...), or "missing" when
    /// the VM is not built (Save cost or Dehydrate removed it, or not built yet).
    pub power: String,
}

fn session_host_url(lab: &crate::engine::LabContext, vm_name: &str) -> String {
    format!("{}/providers/Microsoft.DesktopVirtualization/hostPools/hp-e7lab-{}/sessionHosts/{vm_name}?api-version=2024-04-03", lab.rg_url(), lab.lab_id)
}

/// The VM's instance view says Azure is deleting it.
fn vm_deleting(instance_view: &Value) -> bool {
    instance_view
        .get("statuses")
        .and_then(Value::as_array)
        .is_some_and(|a| a.iter().any(|x| x.get("code").and_then(Value::as_str).is_some_and(|c| c.eq_ignore_ascii_case("ProvisioningState/deleting"))))
}

pub async fn desktop_access(api: &dyn Api, lab: &crate::engine::LabContext, vm_name: &str) -> Result<DesktopAccess, String> {
    let view = format!("{}/providers/Microsoft.Compute/virtualMachines/{vm_name}/instanceView?api-version=2024-03-01", lab.rg_url());
    let power = match api.get_opt(&view).await? {
        None => "missing".to_owned(),
        // Save cost or Dehydrate is deleting it: neither Start nor Stop applies.
        Some(iv) if vm_deleting(&iv) => "deleting".to_owned(),
        Some(iv) => iv
            .get("statuses")
            .and_then(Value::as_array)
            .and_then(|a| a.iter().find_map(|x| x.get("code").and_then(Value::as_str).and_then(|c| c.strip_prefix("PowerState/")).map(str::to_owned)))
            .unwrap_or_else(|| "unknown".to_owned()),
    };
    let host = if matches!(power.as_str(), "missing" | "deleting") { None } else { api.get_opt(&session_host_url(lab, vm_name)).await? };
    Ok(DesktopAccess {
        host: vm_name.to_owned(),
        status: host.as_ref().and_then(|h| h.pointer("/properties/status")).and_then(Value::as_str).unwrap_or("NotRegistered").to_owned(),
        assigned_user: host.as_ref().and_then(|h| h.pointer("/properties/assignedUser")).and_then(Value::as_str).filter(|u| !u.is_empty()).map(str::to_owned),
        power,
    })
}

/// Issues a Temporary Access Pass for a lab user, within the tenant's own
/// pass policy (a policy set by hand may allow only one-time or shorter
/// passes). The pass is returned once and never stored or logged.
pub async fn issue_access_pass(api: &dyn Api, user_id: &str) -> Result<String, String> {
    let policy = api.get_opt(&format!("{GRAPH}{TAP_URL}")).await.ok().flatten().unwrap_or_default();
    let number = |key: &str, default: i64| policy.get(key).and_then(Value::as_i64).unwrap_or(default);
    let (min, max) = (number("minimumLifetimeInMinutes", 60), number("maximumLifetimeInMinutes", 480));
    let lifetime = 480.clamp(min.min(max), max.max(min));
    let once = policy.get("isUsableOnce").and_then(Value::as_bool).unwrap_or(false);
    let tap = api
        .call(Method::Post, &format!("{GRAPH}/v1.0/users/{user_id}/authentication/temporaryAccessPassMethods"), Some(json!({ "lifetimeInMinutes": lifetime, "isUsableOnce": once })))
        .await
        .map_err(|e| match e {
            ApiError::Failed(m) if m.contains(" returned 400") => format!(
                "The tenant's Temporary Access Pass policy refused this pass. Check Entra > Protection > Authentication methods > Temporary Access Pass (enabled for the lab group, lifetime, one-time use). Microsoft said: {}",
                crate::engine::readable_message(&m)
            ),
            other => crate::engine::readable_message(&other.to_string()),
        })?;
    tap.get("temporaryAccessPass")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| "Microsoft did not return an access pass. Check the Temporary Access Pass policy step.".into())
}

/// The lab VM's real name: this computer's record, else the name the VM
/// deployment was given (a rebuild may pick "-2", and a lab continued on
/// another computer has no record yet), else the default.
pub async fn lab_vm_name(api: &dyn Api, lab: &crate::engine::LabContext, journal: &crate::engine::journal::Journal) -> Result<String, String> {
    if let Some(name) = journal.output(&lab.lab_id, "vmName")? {
        return Ok(name);
    }
    let url = format!("{}/providers/Microsoft.Resources/deployments/e7lab-session-host?api-version=2021-04-01", lab.rg_url());
    if let Ok(Some(deployment)) = api.get_opt(&url).await {
        if let Some(name) = deployment.pointer("/properties/parameters/vmName/value").and_then(Value::as_str).filter(|n| !n.is_empty()) {
            return Ok(name.to_owned());
        }
    }
    Ok(lab.vm_name())
}

