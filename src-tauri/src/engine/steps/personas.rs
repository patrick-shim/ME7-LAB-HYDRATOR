//! Identity: the lab group, the personas and their licenses, and the
//! Temporary Access Pass policy they sign in with.

use super::roles::azure_role;
use super::{enc, field};
use crate::api::{ApiError, Method, GRAPH};
use crate::engine::journal::Change;
use crate::engine::{find_one, Inspection, Reversibility, Step, StepCtx, StepInfo, StepMode};
use async_trait::async_trait;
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
            if let Some((_, domain)) = field(&user, "userPrincipalName").split_once('@') {
                return ctx.set_output(PERSONA_DOMAIN, domain);
            }
        }
    }
    match ctx.lab.default_domain.as_str() {
        "" => Ok(()),
        domain => ctx.set_output(PERSONA_DOMAIN, domain),
    }
}

/// Strong random password for accounts nobody signs in to with a password
/// (persona first sign-in uses a Temporary Access Pass; VM uses Entra ID).
pub fn random_password() -> String {
    let a = uuid::Uuid::new_v4().simple().to_string();
    let b = uuid::Uuid::new_v4().simple().to_string().to_uppercase();
    format!("E7!{}{}#", &a[..16], &b[..16])
}

pub struct LabGroup;

impl LabGroup {
    async fn find(ctx: &StepCtx<'_>) -> Result<Option<Value>, String> {
        let url = format!("{GRAPH}/v1.0/groups?$filter=displayName%20eq%20'{}'&$select=id,displayName,description", enc(&ctx.lab.group_name()));
        find_one(ctx.api, &url).await
    }

    /// Made by this app for this very lab (on this computer or another).
    fn marked(ctx: &StepCtx<'_>, group: &Value) -> bool {
        field(group, "description") == crate::engine::sweep::group_marker(&ctx.lab.lab_id)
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
                if ctx.output("groupId")?.as_deref() == Some(&field(&group, "id")) {
                    Inspection::Done { evidence: format!("Group {name} exists ({}).", field(&group, "id")) }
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
            let id = field(&group, "id");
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
                "description": crate::engine::sweep::group_marker(&ctx.lab.lab_id)
            })))
            .await;
        let group = match group {
            Ok(group) => group,
            Err(e) => {
                ctx.abandon(entry, &e)?;
                return Err(e.to_string());
            }
        };
        let id = field(&group, "id");
        ctx.created(entry, &label, &id, &format!("{GRAPH}/v1.0/groups/{{id}}"), Some(&format!("{GRAPH}/v1.0/directory/deletedItems/{{id}}")))?;
        ctx.set_output("groupId", &id)?;
        Ok(format!("Created group {name}."))
    }
}

pub struct Personas;

/// How the block for a persona another lab made reads after the persona's
/// name. Raw: words to find in the reason, not a text to show.
pub const OTHER_LABS_PERSONA: &str = r"belongs to lab";

#[derive(Debug, PartialEq)]
enum PersonaOwner {
    ThisLab,
    OtherLab(String),
    Unmarked,
}

/// Whose a persona account with the lab's name is, by the marker the app
/// sets on the users it creates.
fn persona_owner(ctx: &StepCtx<'_>, user: &Value) -> PersonaOwner {
    let marker = field(user, "employeeType");
    if marker == crate::engine::sweep::user_marker(&ctx.lab.lab_id) {
        return PersonaOwner::ThisLab;
    }
    match crate::engine::naming::id_after(&marker, "ME7 Lab ") {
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

    fn block_ends_run(&self, reason: &str) -> bool {
        reason.contains(OTHER_LABS_PERSONA)
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        let mut missing = Vec::new();
        let members: Option<Vec<String>> = match ctx.output("groupId")? {
            Some(group) => Some(ctx.api.list(&format!("{GRAPH}/v1.0/groups/{group}/members?$select=id")).await?.iter().map(|m| field(m, "id")).collect()),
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
                    if ctx.output(&format!("user:{}", persona.alias))?.as_deref() != Some(&field(&user, "id")) {
                        match persona_owner(ctx, &user) {
                            PersonaOwner::ThisLab => {
                                missing.push(format!("Continue with {upn}, already made for this lab (by an earlier run that was cut off, or on another computer)"));
                                continue;
                            }
                            PersonaOwner::OtherLab(other) => {
                                // Signing in again continues the other lab only while this one has nothing that bills.
                                let id = &ctx.lab.lab_id;
                                let billing = ctx.journal.open_entries(id)?.iter().any(|e| crate::engine::BILLABLE_STEPS.contains(&e.step_id.as_str()));
                                let way_on = if billing {
                                    format!("Lab {id} on this computer already has Azure resources that cost money, so choose Dehydrate lab for it first; then choose Sign in again on Connect (command line: sign-in), and this computer continues lab {other}.")
                                } else {
                                    format!("Choose Sign in again on Connect (command line: sign-in): this computer then continues lab {other}.")
                                };
                                return Ok(Inspection::Blocked {
                                    // Worded with OTHER_LABS_PERSONA, which block_ends_run looks for.
                                    reason: format!("{upn} belongs to lab {other}, which another computer made in this tenant. Two labs cannot share the personas, so this run built nothing more. {way_on}"),
                                });
                            }
                            PersonaOwner::Unmarked => {
                                return Ok(Inspection::Blocked { reason: format!("{upn} already exists but was not created by this lab. Remove it or deselect that persona.") });
                            }
                        }
                    }
                    if members.as_ref().is_some_and(|m| !m.contains(&field(&user, "id"))) {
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
        let usage_location = org.map(|o| field(&o, "countryLetterCode")).filter(|c| c.len() == 2).unwrap_or_else(|| "US".into());
        let mut created = 0;
        for persona in selected_personas(ctx) {
            let upn = upn(ctx, persona);
            if let Some(user) = ctx.api.get_opt(&format!("{GRAPH}/v1.0/users/{}?$select=id,employeeType", enc(&upn))).await? {
                let id = field(&user, "id");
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
                    "employeeType": crate::engine::sweep::user_marker(&ctx.lab.lab_id),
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
            let id = field(&user, "id");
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
            *known = Some(crate::engine::licenses::name_of(ctx.api, sku).await);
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
            learn_url: "https://learn.microsoft.com/en-us/microsoft-365/admin/manage/manage-group-licenses",
            portal_url: Some("https://admin.microsoft.com/#/licenses"),
            depends_on: &["personas"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if ctx.lab.options.license_sku_id.is_empty() {
            return Ok(Inspection::Done { evidence: "Licensing skipped by choice.".into() });
        }
        let plan = crate::engine::licenses::plan(ctx).await?;
        if !plan.problem.is_empty() {
            return Ok(Inspection::Blocked { reason: plan.problem });
        }
        // The lab's license option changed since a persona got its license.
        let sku = &ctx.lab.options.license_sku_id;
        let mut earlier = vec![];
        for persona in crate::engine::licenses::personas_needing(&ctx.lab.options) {
            if let Some(id) = ctx.output(&format!("user:{}", persona.alias))? {
                if crate::engine::licenses::assigned(ctx.journal, &ctx.lab.lab_id, &id)?.iter().any(|s| !s.eq_ignore_ascii_case(sku)) {
                    earlier.push(format!("Take the license the lab gave {} earlier back: the lab's license option changed", upn(ctx, persona)));
                }
            }
        }
        if plan.need.is_empty() && !earlier.is_empty() {
            return Ok(Inspection::Needed { changes: earlier });
        }
        if plan.need.is_empty() {
            let billing = if ctx.lab.options.personas.iter().any(|a| crate::engine::licenses::NO_LICENSE.contains(&a.as_str())) { " Lab Billing Admin needs none." } else { "" };
            return Ok(Inspection::Done { evidence: format!("All personas hold the selected license.{billing}") });
        }
        let mut changes = vec![];
        if plan.short > 0 {
            if !plan.confirmed {
                return Ok(Inspection::Blocked { reason: crate::engine::licenses::shortage(&plan) });
            }
            changes.extend(crate::engine::licenses::borrow_lines(&plan));
        }
        changes.extend(plan.need.iter().map(|upn| format!("License {upn}")));
        changes.extend(earlier);
        Ok(Inspection::Needed { changes })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        use crate::engine::licenses::{self, Lender};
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
                    crate::engine::stop::pause(&ctx.lab.lab_id, Duration::from_secs(licenses::SEAT_WAITS[waited])).await?;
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
                        "No free {license} license for {upn} ({count} persona(s) licensed so far), and no sample user you confirmed is left to borrow one from. On Hydrate, choose Re-check: a box names who could lend one, and its Borrow button confirms them. Or untick personas in Lab options, or free licenses in the Microsoft 365 admin center. Then choose Continue hydrating."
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

pub(super) const TAP_URL: &str = "/v1.0/policies/authenticationMethodsPolicy/authenticationMethodConfigurations/TemporaryAccessPass";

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
        let enabled = field(&policy, "state") == "enabled";
        let targeted = policy
            .get("includeTargets")
            .and_then(Value::as_array)
            .is_some_and(|t| t.iter().any(|x| field(x, "id") == "all_users" || field(x, "id") == group_id));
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
        let disabled = field(&policy, "state") != "enabled";
        if disabled {
            targets.retain(|t| field(t, "id") != "all_users");
        }
        if !targets.iter().any(|t| field(t, "id") == group_id) {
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
                crate::engine::stop::pause(&ctx.lab.lab_id, Duration::from_secs(NEW_OBJECT_WAITS[attempt - 1]))
                    .await
                    .map_err(ApiError::failed)?;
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
