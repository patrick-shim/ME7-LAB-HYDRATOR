//! Before Hydrate changes anything: is your account an active Global
//! Administrator, is the lab's Azure subscription switched on, and may you
//! give roles on it. A clear "no" stops the run before the first change,
//! with what to do; a read that fails is a note, never a stop. Conditional
//! Access policies that would keep the lab users from signing in on this
//! computer are a note too: the app does not change your policies.
//!
//! A tenant that looks like one people work in is not a stop but a question:
//! the lab changes tenant-wide settings, so the run says what it saw and goes
//! on once you chose to. The answer is kept with the lab's options.

use super::answers::field;
use super::{Inspection, Reversibility, Step, StepCtx, StepInfo, StepMode};
use crate::api::{ApiError, ARM, GRAPH};
use async_trait::async_trait;
use serde_json::Value;

pub const STEP_ID: &str = "preflight";

/// How a stop begins: the command line does not try such a run again, since
/// only you can fix it.
pub const STOP: &str = "Hydrate does not go on until this is fixed; this check changed nothing.";

/// How the question about the tenant begins. Only you can answer it, so the
/// command line does not try such a run again either.
pub const ASK: &str = "Hydrate asks you before it goes on in this tenant; this check changed nothing.";

/// Whether a run ended because the pre-flight waits for you.
pub fn waits_for_you(error: &str) -> bool {
    error.starts_with(STOP) || error.starts_with(ASK)
}

/// Global Administrator's role template (the same in every tenant).
pub const GLOBAL_ADMIN: &str = "62e90394-69f5-4237-9190-012177145e10";
use super::steps::azure_role::{OWNER, USER_ACCESS_ADMIN};

/// A full Hydrate takes about an hour: an activation ending sooner is worth a note.
const ROLE_MINUTES_NEEDED: i64 = 120;

/// More people with a license, or more devices in Intune, than this are not a
/// lab: Microsoft's demo tenants come with a few dozen of each at most.
const LAB_PEOPLE: i64 = 300;
const LAB_DEVICES: i64 = 50;

/// `*` in an Azure action matches any run of characters, case ignored.
pub fn action_matches(pattern: &str, action: &str) -> bool {
    fn go(p: &[u8], a: &[u8]) -> bool {
        match p.split_first() {
            None => a.is_empty(),
            Some((b'*', rest)) => (0..=a.len()).any(|i| go(rest, &a[i..])),
            Some((c, rest)) => a.split_first().is_some_and(|(d, tail)| c.eq_ignore_ascii_case(d) && go(rest, tail)),
        }
    }
    go(pattern.as_bytes(), action.as_bytes())
}

/// Whether Azure's list of your permissions on a scope lets you give roles.
pub fn can_assign_roles(permissions: &[Value]) -> bool {
    let wanted = "Microsoft.Authorization/roleAssignments/write";
    let list = |p: &Value, key: &str| -> Vec<String> { p.get(key).and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect()).unwrap_or_default() };
    permissions.iter().any(|p| list(p, "actions").iter().any(|a| action_matches(a, wanted)) && !list(p, "notActions").iter().any(|a| action_matches(a, wanted)))
}

/// What the check found: what stops Hydrate, what it asks first, and notes
/// that do neither.
#[derive(Debug, Default, PartialEq)]
pub struct Findings {
    pub stops: Vec<String>,
    /// The question about the tenant, sentence by sentence (empty: none).
    pub asks: Vec<String>,
    pub notes: Vec<String>,
    pub ready: Vec<String>,
}

/// Whether you are an active Global Administrator (true when it could not be read).
async fn global_admin(ctx: &StepCtx<'_>, found: &mut Findings) -> bool {
    let api = ctx.api;
    let who = &ctx.lab.operator_upn;
    let roles = match api.list(&format!("{GRAPH}/v1.0/me/transitiveMemberOf/microsoft.graph.directoryRole?$select=id,displayName,roleTemplateId")).await {
        Ok(roles) => roles,
        Err(e) => {
            found.notes.push(format!("Could not check that {who} is an active Global Administrator ({e}); Hydrate goes on and says if a step is refused."));
            return true;
        }
    };
    if roles.iter().any(|r| field(r, "roleTemplateId").eq_ignore_ascii_case(GLOBAL_ADMIN)) {
        found.ready.push(format!("{who} is an active Global Administrator"));
        // An activation through PIM ends: say so when it ends before a full run would.
        let me = &ctx.lab.operator_id;
        if me.is_empty() {
            return true;
        }
        if let Ok(active) = api.list(&format!("{GRAPH}/v1.0/roleManagement/directory/roleAssignmentScheduleInstances?$filter=principalId%20eq%20'{me}'")).await {
            let ends = active
                .iter()
                .filter(|a| field(a, "roleDefinitionId").eq_ignore_ascii_case(GLOBAL_ADMIN))
                .map(|a| field(a, "endDateTime"))
                .collect::<Vec<_>>();
            // A permanent assignment (no end) among them: nothing ends.
            if !ends.is_empty() && ends.iter().all(|e| !e.is_empty()) {
                let latest = ends.iter().filter_map(|e| chrono::DateTime::parse_from_rfc3339(e).ok()).max();
                if let Some(end) = latest {
                    let minutes = (end.with_timezone(&chrono::Utc) - chrono::Utc::now()).num_minutes();
                    if (0..ROLE_MINUTES_NEEDED).contains(&minutes) {
                        found.notes.push(format!("Your Global Administrator activation ends in {minutes} minutes, and a full Hydrate can take longer. Extend it in Privileged Identity Management (Entra admin center > Identity governance > Privileged Identity Management > My roles > Active assignments > Extend), then sign in again on Connect."));
                    }
                }
            }
        }
        return true;
    }
    let me = &ctx.lab.operator_id;
    let eligible = !me.is_empty()
        && api
            .list(&format!("{GRAPH}/v1.0/roleManagement/directory/roleEligibilityScheduleInstances?$filter=principalId%20eq%20'{me}'"))
            .await
            .is_ok_and(|list| list.iter().any(|r| field(r, "roleDefinitionId").eq_ignore_ascii_case(GLOBAL_ADMIN)));
    found.stops.push(if eligible {
        format!("{who} is not an active Global Administrator right now. Privileged Identity Management lists the role for you: activate it (Entra admin center > Identity governance > Privileged Identity Management > My roles > Global Administrator > Activate, for at least 4 hours), then choose Sign in again on Connect and Re-check here.")
    } else {
        format!("{who} is not a Global Administrator of this tenant. Hydrate changes tenant-wide settings and needs that role: on Connect, choose Sign in again and use the lab tenant's Global Administrator account.")
    });
    false
}

async fn subscription(ctx: &StepCtx<'_>, found: &mut Findings, global_admin: bool) {
    let api = ctx.api;
    let id = &ctx.lab.subscription_id;
    if id.is_empty() {
        return;
    }
    let base = format!("{ARM}/subscriptions/{id}");
    let sub = match api.get_opt(&format!("{base}?api-version=2022-12-01")).await {
        Ok(Some(sub)) => sub,
        Ok(None) => {
            found.stops.push("The lab's Azure subscription is not one your account can use any more (it was cancelled or moved to another directory, or your access to it was removed). Choose another subscription on Connect, then choose Re-check.".into());
            return;
        }
        Err(ApiError::Permission(_)) => {
            found.stops.push(format!("Your account has no access to the lab's Azure subscription ({id}), and the lab needs Owner there. {}", owner_help(ctx, global_admin, "the lab subscription")));
            return;
        }
        Err(e) => {
            found.notes.push(format!("Could not read the lab's Azure subscription ({e}); Hydrate goes on and says if Azure refuses."));
            return;
        }
    };
    let name = match field(&sub, "displayName") {
        n if n.is_empty() => id.clone(),
        n => n,
    };
    match field(&sub, "state").as_str() {
        "Enabled" => found.ready.push(format!("subscription \"{name}\" is switched on")),
        "PastDue" => found.notes.push(format!("Payment for the Azure subscription \"{name}\" is overdue. It works for now, but Azure may switch it off: Azure portal > Subscriptions > {name} says why.")),
        "Warned" => found.notes.push(format!("Azure is about to switch off the subscription \"{name}\" (its credit or payment ran out). Azure portal > Subscriptions > {name} says why; fix it there before the lab grows.")),
        "Disabled" => {
            found.stops.push(format!("Your Azure subscription \"{name}\" is switched off (Disabled), so Azure refuses new resources. Usually its monthly credit is used up (a Visual Studio subscription comes back on its next billing date) or a payment failed. Azure portal > Subscriptions > {name} says why. Fix it there, or choose another subscription on Connect, then choose Re-check."));
            return;
        }
        state => {
            found.stops.push(format!("Your Azure subscription \"{name}\" is {} and cannot hold the lab. Reactivate it in Azure portal > Subscriptions, or choose another subscription on Connect, then choose Re-check.", if state.is_empty() { "not usable".to_owned() } else { state.to_ascii_lowercase() }));
            return;
        }
    }
    let permissions = match api.list(&format!("{base}/providers/Microsoft.Authorization/permissions?api-version=2022-04-01")).await {
        Ok(p) => p,
        Err(e) => {
            found.notes.push(format!("Could not read your rights on \"{name}\" ({e}); Hydrate goes on and says if Azure refuses."));
            return;
        }
    };
    if can_assign_roles(&permissions) {
        found.ready.push(format!("you can give roles on \"{name}\""));
        return;
    }
    let eligible = match api.list(&format!("{base}/providers/Microsoft.Authorization/roleEligibilityScheduleInstances?api-version=2020-10-01&$filter=asTarget()")).await {
        Ok(list) => list.iter().any(|r| {
            let role = r.pointer("/properties/roleDefinitionId").and_then(Value::as_str).unwrap_or_default().to_ascii_lowercase();
            role.ends_with(OWNER) || role.ends_with(USER_ACCESS_ADMIN)
        }),
        Err(_) => false,
    };
    found.stops.push(if eligible {
        format!("You can be Owner of \"{name}\", but the role is not switched on. Azure portal > Privileged Identity Management > My roles > Azure resources > Owner > Activate (at least 4 hours), then choose Re-check.")
    } else {
        format!("You may not give roles on \"{name}\", and the lab needs Owner there (for Perception and the lab's own roles). {}", owner_help(ctx, global_admin, &format!("\"{name}\"")))
    });
}

/// How to become Owner of the subscription: a Global Administrator may let
/// themselves manage every subscription (User Access Administrator at the
/// root, which Microsoft logs), and Hydrate then makes them Owner.
fn owner_help(ctx: &StepCtx<'_>, global_admin: bool, name: &str) -> String {
    let who = &ctx.lab.operator_upn;
    if global_admin {
        let ask = format!("ask a subscription Owner to add {who} as Owner (Azure portal > Subscriptions > {name} > Access control (IAM) > Add role assignment > Owner)");
        format!("As a Global Administrator you can allow it yourself: Azure portal > Microsoft Entra ID > Manage > Properties > Access management for Azure resources > Yes > Save. Then choose Sign in again on Connect and Re-check here; Hydrate makes you Owner of {name}, and you can set that switch back to No afterwards. Or {ask}.")
    } else {
        // Written out as the sentence it is, capital and all: the window has
        // a text for it only as it stands here, not for one changed afterwards.
        format!("Ask a subscription Owner to add {who} as Owner (Azure portal > Subscriptions > {name} > Access control (IAM) > Add role assignment > Owner), or choose another subscription on Connect, then choose Re-check.")
    }
}

/// Enabled Conditional Access policies for every user that would keep the
/// lab users from signing in outside the lab desktop.
async fn conditional_access(ctx: &StepCtx<'_>, found: &mut Findings) {
    let Ok(policies) = ctx.api.list(&format!("{GRAPH}/v1.0/identity/conditionalAccess/policies")).await else { return };
    let group = ctx.output("groupId").ok().flatten().unwrap_or_default();
    for policy in policies.iter().filter(|p| field(p, "state") == "enabled") {
        let users = policy.pointer("/conditions/users").cloned().unwrap_or_default();
        let list = |key: &str| -> Vec<String> { users.get(key).and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect()).unwrap_or_default() };
        if !list("includeUsers").iter().any(|u| u.eq_ignore_ascii_case("All")) {
            continue;
        }
        if !group.is_empty() && list("excludeGroups").iter().any(|g| g.eq_ignore_ascii_case(&group)) {
            continue;
        }
        let controls: Vec<String> = policy.pointer("/grantControls/builtInControls").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect()).unwrap_or_default();
        let strength = policy.pointer("/grantControls/authenticationStrength").is_some_and(|v| !v.is_null());
        let what = if controls.iter().any(|c| c == "block") {
            "blocks sign-in"
        } else if controls.iter().any(|c| c == "compliantDevice" || c == "domainJoinedDevice") {
            "needs a managed device"
        } else if strength {
            "needs a particular sign-in method"
        } else {
            continue;
        };
        found.notes.push(format!(
            "Conditional Access policy \"{}\" applies to every user and {what}, so the lab users may sign in only on the lab desktop, not on this computer. To use them here, add the lab group {} to that policy's exclusions (Entra admin center > Protection > Conditional Access > {} > Users > Exclude). The app does not change your policies.",
            field(policy, "displayName"),
            ctx.lab.group_name(),
            field(policy, "displayName")
        ));
    }
}

/// Whether this lab has changed nothing here yet: there is nothing to go on
/// with, so whether the tenant is the right one still matters.
fn untouched(ctx: &StepCtx<'_>) -> Result<bool, String> {
    Ok(ctx.journal.open_entries(&ctx.lab.lab_id)?.is_empty())
}

/// Before a lab's first change: does the tenant look like one people work in?
/// Then Hydrate asks, with what it saw, until you choose to go on here
/// (`LabOptions::lab_tenant`). A lab that is already built is not asked about.
async fn production(ctx: &StepCtx<'_>, found: &mut Findings) -> Result<(), String> {
    if !untouched(ctx)? {
        return Ok(());
    }
    let api = ctx.api;
    // Each sign is a sentence of its own that opens with "It": the window
    // lists them that way (lab-view.ts, tenantQuestion).
    let mut signs: Vec<String> = Vec::new();
    let org = match api.list(&format!("{GRAPH}/v1.0/organization?$select=id,verifiedDomains,onPremisesSyncEnabled")).await {
        Ok(orgs) => orgs.into_iter().next().unwrap_or_default(),
        Err(e) => {
            found.notes.push(format!("Could not read the tenant's own record ({e})."));
            Value::Null
        }
    };
    let named = org.get("verifiedDomains").and_then(Value::as_array).and_then(|d| d.iter().find(|d| d.get("isDefault").and_then(Value::as_bool) == Some(true))).map(|d| field(d, "name").to_ascii_lowercase()).filter(|d| !d.is_empty());
    let domain = match named {
        Some(domain) => {
            if !domain.ends_with(".onmicrosoft.com") {
                signs.push(format!("Its default domain is an organization's own ({domain})."));
            }
            domain
        }
        // The app cannot tell, so it asks, by the domain you signed in with.
        None => {
            signs.push("Its domains could not be read just now, so the app cannot tell.".into());
            ctx.lab.operator_upn.rsplit('@').next().unwrap_or_default().to_ascii_lowercase()
        }
    };
    if org.get("onPremisesSyncEnabled").and_then(Value::as_bool) == Some(true) {
        signs.push("Its users are synced from an on-premises directory.".into());
    }
    // The license most people have says how many people there are, in one read.
    match api.list(&format!("{GRAPH}/v1.0/subscribedSkus?$select=skuId,consumedUnits")).await {
        Ok(skus) => {
            let people = skus.iter().filter_map(|k| k.get("consumedUnits").and_then(Value::as_i64)).max().unwrap_or(0);
            if people > LAB_PEOPLE {
                signs.push(format!("It has {people} people with a license."));
            }
        }
        Err(e) => found.notes.push(format!("Could not count the tenant's licenses ({e}), one of the signs of a production tenant.")),
    }
    // Refused or missing in a tenant without Intune: then there are no devices to count.
    if let Ok(Some(overview)) = api.get_opt(&format!("{GRAPH}/v1.0/deviceManagement/managedDeviceOverview?$select=enrolledDeviceCount")).await {
        let devices = overview.get("enrolledDeviceCount").and_then(Value::as_i64).unwrap_or(0);
        if devices > LAB_DEVICES {
            signs.push(format!("It has {devices} devices in Intune."));
        }
    }
    if signs.is_empty() {
        found.ready.push("nothing says that this is a production tenant".into());
    } else if ctx.lab.options.lab_tenant.trim().eq_ignore_ascii_case(&domain) {
        found.ready.push(format!("you chose to go on in {domain}"));
    } else {
        // Each sentence is a text of its own, so the window shows it in its language.
        found.asks.push("This may be a production tenant.".into());
        found.asks.append(&mut signs);
        found.asks.push("Hydrate adds lab users, and it changes settings that reach everyone in the tenant.".into());
        found.asks.push(format!("To go on in {domain}, choose Hydrate lab and confirm (command line: options --lab-tenant {domain}, then hydrate again)."));
        found.asks.push("To use another tenant, choose Sign in again on Connect.".into());
    }
    Ok(())
}

/// A run of chosen steps only leaves the pre-flight out. In a tenant this lab
/// has not touched yet it asks about the tenant all the same.
pub async fn ask_about_tenant(ctx: &StepCtx<'_>) -> Result<(), String> {
    let mut found = Findings::default();
    production(ctx, &mut found).await?;
    if found.asks.is_empty() {
        return Ok(());
    }
    Err(format!("{ASK} {}", found.asks.join(" ")))
}

pub async fn check(ctx: &StepCtx<'_>) -> Result<Findings, String> {
    let mut found = Findings::default();
    let admin = global_admin(ctx, &mut found).await;
    production(ctx, &mut found).await?;
    subscription(ctx, &mut found, admin).await;
    conditional_access(ctx, &mut found).await;
    found.notes.extend(super::foundry::model_ends(chrono::Utc::now().date_naive()));
    // Preview versions Azure dropped: said before anything is built.
    if !ctx.lab.subscription_id.is_empty() && found.stops.is_empty() {
        found.notes.extend(super::previews::retired_in_azure(ctx.api, &ctx.lab.subscription_id).await);
    }
    Ok(found)
}

/// The first step: reads only. Hydrate stops here, before any change,
/// while it is blocked or asks.
pub struct Preflight;

#[async_trait]
impl Step for Preflight {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "preflight", stage: "Preflight", title: "Check the tenant, your admin role and Azure subscription",
            why: "Hydrate changes tenant-wide settings and creates Azure resources. This check reads, before anything changes, whether the tenant looks like a production one, that you are an active Global Administrator, that the lab's subscription is switched on and that you may give roles on it. It changes nothing.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/entra/id-governance/privileged-identity-management/pim-how-to-activate-role",
            portal_url: Some("https://entra.microsoft.com/#view/Microsoft_Azure_PIMCommon/ActivationMenuBlade/~/aadmigratedroles"),
            depends_on: &[], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        let found = check(ctx).await?;
        let notes = if found.notes.is_empty() { String::new() } else { format!(" Also: {}", found.notes.join(" ")) };
        if !found.stops.is_empty() {
            return Ok(Inspection::Blocked { reason: format!("{STOP} {}{notes}", found.stops.join(" ")) });
        }
        // Asked once nothing else is in the way.
        if !found.asks.is_empty() {
            return Ok(Inspection::Blocked { reason: format!("{ASK} {}{notes}", found.asks.join(" ")) });
        }
        let ready = if found.ready.is_empty() { "Nothing stops Hydrate.".to_owned() } else { format!("Ready: {}.", found.ready.join("; ")) };
        Ok(Inspection::Done { evidence: format!("{ready}{notes}") })
    }

    async fn apply(&self, _ctx: &StepCtx<'_>) -> Result<String, String> {
        Ok("Checked.".into())
    }
}
