//! Licenses for the lab's users when the tenant has too few free ones. A
//! demo tenant (CDX or Diamond) hands most of its E5 or E7 licenses to its
//! sample users, so a lab often finds none free. The app then borrows them
//! from those sample users, only from the ones you confirmed, and gives them
//! back when you dehydrate. It never borrows from you, an admin, a guest, an
//! agent or any lab's own user, nor a license a group gives (removing it
//! from the user would free nothing).

use super::journal::{Change, Entry, Journal};
use super::steps::{self, Persona, PERSONAS};
use super::{StepCtx, UndoOutcome};
use crate::api::{Api, ApiError, Method, GRAPH};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::time::Duration;

/// Personas that need no license: the Billing Administrator role works
/// without one, and seats are often short.
pub const NO_LICENSE: &[&str] = &["lab-billing"];

/// Who gets a license first: the users who sign in to the VM and run the
/// agents, then the admins in the order the lab's exercises use them.
pub const NEED_ORDER: &[&str] = &["lab-user1", "lab-user2", "lab-secadmin", "lab-endpoint", "lab-compliance", "lab-aiadmin", "lab-analyst"];

pub const ADMIN_CENTER: &str = "https://admin.microsoft.com/#/licenses";

/// What happens to a sample user's mail while the lab has their license.
pub const MAILBOX_NOTE: &str = "While the lab has their license, their mailbox and OneDrive stop working; Microsoft deletes a mailbox about 30 days after its license is removed. Dehydrate gives the licenses back, so dehydrate within 30 days if their mail matters to you.";

/// Waits for a seat freed moments ago (the lab users deleted, or a license
/// just borrowed) to count as free.
#[cfg(not(test))]
pub(super) const SEAT_WAITS: [u64; 3] = [10, 20, 30];
#[cfg(test)]
pub(super) const SEAT_WAITS: [u64; 3] = [0; 3];

fn s(value: &Value, key: &str) -> String {
    value.get(key).and_then(Value::as_str).unwrap_or_default().to_owned()
}

/// A readable name for a license's part number.
pub fn license_name(part: &str) -> String {
    let name = match part {
        "SPE_E7" | "Microsoft_365_E7" => "Microsoft 365 E7",
        "SPE_E5" => "Microsoft 365 E5",
        "SPE_E3" => "Microsoft 365 E3",
        "ENTERPRISEPREMIUM" => "Office 365 E5",
        "DEVELOPERPACK_E5" => "Microsoft 365 E5 Developer",
        "" => return "the chosen license".into(),
        _ => return part.to_owned(),
    };
    format!("{name} ({part})")
}

/// The readable name of a license of this tenant, by its id.
pub async fn name_of(api: &dyn Api, sku: &str) -> String {
    let part = match api.list(&format!("{GRAPH}/v1.0/subscribedSkus?$select=skuId,skuPartNumber")).await {
        Ok(skus) => skus.iter().find(|x| s(x, "skuId").eq_ignore_ascii_case(sku)).map(|x| s(x, "skuPartNumber")).unwrap_or_default(),
        Err(_) => String::new(),
    };
    license_name(&part)
}

/// Microsoft's answer when no seat of the license is free.
pub fn no_free_seat(error: &str) -> bool {
    error.contains("available licenses") || error.contains("CountViolation")
}

/// A user of the tenant who could lend the license to the lab.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Lender {
    pub id: String,
    pub display_name: String,
    pub upn: String,
    /// Sign-in allowed. Blocked accounts are offered first: nobody uses them.
    pub enabled: bool,
    /// The plans turned off in their assignment, given back the same way.
    #[serde(skip)]
    pub disabled_plans: Vec<String>,
}

/// The license the lab assigns, how many seats are free, who still needs
/// one, and who could lend one when they are short.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LicensePlan {
    pub sku_id: String,
    pub sku_part_number: String,
    /// The license's readable name.
    pub name: String,
    /// Why the license cannot be assigned at all; empty when it can.
    pub problem: String,
    /// Free seats; None when the tenant's licenses could not be read.
    pub free: Option<i64>,
    /// Lab users that still need it, in the order they get one.
    pub need: Vec<String>,
    /// Seats missing: need minus free.
    pub short: usize,
    /// Users who could lend theirs, blocked accounts first.
    pub lenders: Vec<Lender>,
    /// The lenders the lab would borrow from: the ones you confirmed first.
    pub chosen: Vec<String>,
    /// Every chosen lender is one you confirmed, and they cover the shortage.
    pub confirmed: bool,
    /// Why the lenders could not be listed; empty when they could.
    pub lenders_error: String,
    /// What stops the lab while seats are short and no lender is confirmed.
    pub message: String,
    /// What lending means for the sample users, shown before they are confirmed.
    pub note: String,
}

/// The selected personas that need a license, in the order they get one.
pub fn personas_needing(options: &super::LabOptions) -> Vec<&'static Persona> {
    let mut list: Vec<&'static Persona> = PERSONAS.iter().filter(|p| options.personas.iter().any(|a| a == p.alias) && !NO_LICENSE.contains(&p.alias)).collect();
    list.sort_by_key(|p| NEED_ORDER.iter().position(|a| *a == p.alias).unwrap_or(NEED_ORDER.len()));
    list
}

/// The licenses the lab gave a persona user, kept so Save cost returns them
/// and a change of the license option takes the earlier one back.
pub fn assigned_key(user_id: &str) -> String {
    format!("license:{user_id}")
}

pub fn assigned(journal: &Journal, lab_id: &str, user_id: &str) -> Result<Vec<String>, String> {
    Ok(journal.output(lab_id, &assigned_key(user_id))?.map(|v| v.split_whitespace().map(str::to_owned).collect()).unwrap_or_default())
}

/// The licenses to take back from a persona: those the lab gave it, and the
/// one the lab's options name (`current`, empty for none).
pub fn to_take_back(journal: &Journal, lab_id: &str, user_id: &str, current: &str) -> Result<Vec<String>, String> {
    let mut skus = assigned(journal, lab_id, user_id)?;
    if !current.is_empty() && !skus.iter().any(|s| s.eq_ignore_ascii_case(current)) {
        skus.push(current.to_owned());
    }
    Ok(skus)
}

/// What Save cost and the billing check say of a license a group gives a
/// persona: nothing failed, and it is not the lab's to take back.
pub const FROM_GROUP: &str = "Left as is: a group in the tenant gives this user the license. The lab did not assign it and Microsoft does not let it be taken from the user alone. It stays until the user leaves the group, or until Dehydrate deletes the user.";

/// Whether the user holds the license only because a group gives it:
/// Microsoft refuses to remove such a license from the user. Without
/// `licenseAssignmentStates` (not asked for, or not readable) nothing is
/// known, and the license counts as assigned to the user.
pub fn only_from_group(user: &Value, sku: &str) -> bool {
    let Some(states) = user.get("licenseAssignmentStates").and_then(Value::as_array) else { return false };
    let mut of_sku = states.iter().filter(|state| s(state, "skuId").eq_ignore_ascii_case(sku)).peekable();
    of_sku.peek().is_some() && of_sku.all(|state| state.get("assignedByGroup").is_some_and(|group| !group.is_null()))
}

pub fn holds(user: &Value, sku: &str) -> bool {
    user.get("assignedLicenses").and_then(Value::as_array).is_some_and(|l| l.iter().any(|x| s(x, "skuId").eq_ignore_ascii_case(sku)))
}

/// Whether the persona already holds the license. A persona not made yet
/// (or not readable yet) holds nothing.
async fn persona_holds(ctx: &StepCtx<'_>, persona: &Persona, sku: &str) -> Result<bool, String> {
    let url = match ctx.output(&format!("user:{}", persona.alias))? {
        Some(id) => format!("{GRAPH}/v1.0/users/{id}?$select=assignedLicenses"),
        None => format!("{GRAPH}/v1.0/users/{}?$select=assignedLicenses", steps::upn(ctx, persona)),
    };
    Ok(ctx.api.get_opt(&url).await?.is_some_and(|u| holds(&u, sku)))
}

/// Reads the plan for the lab's options. Lenders are listed only when seats
/// are short.
pub async fn plan(ctx: &StepCtx<'_>) -> Result<LicensePlan, String> {
    let sku = ctx.lab.options.license_sku_id.clone();
    let mut plan = LicensePlan { sku_id: sku.clone(), sku_part_number: String::new(), name: license_name(""), problem: String::new(), free: None, need: vec![], short: 0, lenders: vec![], chosen: vec![], confirmed: true, lenders_error: String::new(), message: String::new(), note: String::new() };
    if sku.is_empty() {
        return Ok(plan);
    }
    // Without the tenant's licenses the count is unknown: Hydrate tries, and
    // Microsoft's answer says whether a seat was free.
    match ctx.api.list(&format!("{GRAPH}/v1.0/subscribedSkus?$select=skuId,skuPartNumber,prepaidUnits,consumedUnits,capabilityStatus")).await {
        Ok(skus) => match skus.iter().find(|s| s.get("skuId").and_then(Value::as_str).is_some_and(|id| id.eq_ignore_ascii_case(&sku))) {
            Some(found) => {
                plan.sku_part_number = s(found, "skuPartNumber");
                plan.name = license_name(&plan.sku_part_number);
                let enabled = found.pointer("/prepaidUnits/enabled").and_then(Value::as_i64).unwrap_or(0);
                let consumed = found.get("consumedUnits").and_then(Value::as_i64).unwrap_or(0);
                plan.free = Some((enabled - consumed).max(0));
                let status = s(found, "capabilityStatus");
                if ["Suspended", "Deleted", "LockedOut"].contains(&status.as_str()) {
                    plan.problem = format!("The {} licenses in this tenant are {} (their subscription ended or was not paid), so they cannot be given to lab users. Renew them in the Microsoft 365 admin center (Billing > Your products), or choose another license in Lab options, then choose Re-check.", plan.name, status.to_ascii_lowercase());
                }
            }
            None => plan.problem = "The license chosen in Lab options is no longer in this tenant (its subscription ended or was removed). Choose another license in Lab options, then choose Re-check.".into(),
        },
        Err(e) => crate::activitylog::note(&ctx.lab.lab_id, "licenses", &format!("Could not count the free licenses ({e}); Hydrate tries to assign them anyway.")),
    }
    for persona in personas_needing(&ctx.lab.options) {
        if !persona_holds(ctx, persona, &sku).await? {
            plan.need.push(steps::upn(ctx, persona));
        }
    }
    let Some(free) = plan.free else { return Ok(plan) };
    plan.short = plan.need.len().saturating_sub(usize::try_from(free).unwrap_or(0));
    if plan.short == 0 || !plan.problem.is_empty() {
        return Ok(plan);
    }
    match lenders(ctx, &sku).await {
        Ok(found) => plan.lenders = found,
        Err(e) => plan.lenders_error = e,
    }
    let confirmed = &ctx.lab.options.license_lenders;
    let mut chosen: Vec<&Lender> = plan.lenders.iter().filter(|l| confirmed.contains(&l.id)).collect();
    chosen.extend(plan.lenders.iter().filter(|l| !confirmed.contains(&l.id)));
    plan.chosen = chosen.into_iter().take(plan.short).map(|l| l.id.clone()).collect();
    plan.confirmed = plan.chosen.len() >= plan.short && plan.chosen.iter().all(|id| confirmed.contains(id));
    plan.note = MAILBOX_NOTE.into();
    if !plan.confirmed {
        plan.message = shortage(&plan);
    }
    Ok(plan)
}

/// Who holds an admin role, active or eligible, directly or through a
/// role-assignable group. When one of these lists cannot be read nobody is
/// offered: an admin must never lose a license to the lab.
async fn admins(api: &dyn Api) -> Result<HashSet<String>, String> {
    let mut ids: HashSet<String> = api
        .list(&format!("{GRAPH}/v1.0/roleManagement/directory/roleAssignments"))
        .await
        .map_err(|e| format!("could not read who holds admin roles ({e})"))?
        .iter()
        .map(|a| s(a, "principalId").to_ascii_lowercase())
        .collect();
    match api.list(&format!("{GRAPH}/v1.0/roleManagement/directory/roleEligibilitySchedules")).await {
        Ok(eligible) => ids.extend(eligible.iter().map(|a| s(a, "principalId").to_ascii_lowercase())),
        // Eligible roles need Entra ID P2 to be read at all: a tenant without it has none.
        Err(e) if e.to_string().contains("AadPremiumLicenseRequired") => {}
        Err(e) => return Err(format!("could not read who can turn on an admin role ({e})")),
    }
    let groups = match api.list(&format!("{GRAPH}/v1.0/groups?$filter=isAssignableToRole%20eq%20true&$select=id")).await {
        Ok(groups) => groups,
        Err(ApiError::NotFound(_)) => vec![],
        Err(e) => return Err(format!("could not read the groups that hold admin roles ({e})")),
    };
    let admin_groups: Vec<String> = groups.iter().map(|g| s(g, "id").to_ascii_lowercase()).filter(|g| ids.contains(g)).collect();
    for group in admin_groups {
        let members = api
            .list(&format!("{GRAPH}/v1.0/groups/{group}/transitiveMembers/microsoft.graph.user?$select=id"))
            .await
            .map_err(|e| format!("could not read the members of a group that holds an admin role ({e})"))?;
        ids.extend(members.iter().map(|m| s(m, "id").to_ascii_lowercase()));
    }
    Ok(ids)
}

/// The users who could lend the license: they hold it directly (not from a
/// group), and are not you, an admin, a guest, an agent or a lab's user.
/// Blocked accounts first, then by name.
pub async fn lenders(ctx: &StepCtx<'_>, sku: &str) -> Result<Vec<Lender>, String> {
    let api = ctx.api;
    let users = api
        .list(&format!("{GRAPH}/v1.0/users?$select=id,displayName,userPrincipalName,accountEnabled,userType,employeeType,assignedLicenses,licenseAssignmentStates&$top=999"))
        .await
        .map_err(|e| format!("could not list the tenant's users ({e})"))?;
    let admins = admins(api).await?;
    // An agent's user is listed with the people; its own list names them all.
    let agents: HashSet<String> = match api.list(&format!("{GRAPH}/v1.0/users/microsoft.graph.agentUser?$select=id")).await {
        Ok(list) => list.iter().map(|u| s(u, "id").to_ascii_lowercase()).collect(),
        // A tenant that does not know agent users yet has none.
        Err(e) if matches!(e.status(), Some(400 | 404)) => HashSet::new(),
        Err(e) => return Err(format!("could not list the tenant's agents ({e})")),
    };
    let me = ctx.lab.operator_id.to_ascii_lowercase();
    let my_upn = ctx.lab.operator_upn.to_ascii_lowercase();
    let mut found = vec![];
    for user in &users {
        let id = s(user, "id");
        let upn = s(user, "userPrincipalName");
        let key = id.to_ascii_lowercase();
        if id.is_empty()
            || key == me
            || upn.to_ascii_lowercase() == my_upn
            || admins.contains(&key)
            || agents.contains(&key)
            || s(user, "@odata.type").contains("agentUser")
            || s(user, "userType").eq_ignore_ascii_case("Guest")
            || super::naming::id_after(&s(user, "employeeType"), "ME7 Lab ").is_some()
            || upn.to_ascii_lowercase().starts_with("lab-")
        {
            continue;
        }
        let disabled_plans = |value: &Value| -> Vec<String> { value.get("disabledPlans").and_then(Value::as_array).map(|p| p.iter().filter_map(Value::as_str).map(str::to_owned).collect()).unwrap_or_default() };
        let disabled = match user.get("licenseAssignmentStates").and_then(Value::as_array) {
            Some(states) => {
                let states: Vec<&Value> = states.iter().filter(|st| s(st, "skuId").eq_ignore_ascii_case(sku)).collect();
                // Only a license given to the user alone frees a seat when removed.
                if states.is_empty() || states.iter().any(|st| st.get("assignedByGroup").is_some_and(|g| !g.is_null())) {
                    continue;
                }
                disabled_plans(states[0])
            }
            None => match user.get("assignedLicenses").and_then(Value::as_array).and_then(|l| l.iter().find(|x| s(x, "skuId").eq_ignore_ascii_case(sku))) {
                Some(assigned) => disabled_plans(assigned),
                None => continue,
            },
        };
        found.push(Lender { id, display_name: s(user, "displayName"), upn, enabled: user.get("accountEnabled").and_then(Value::as_bool).unwrap_or(true), disabled_plans: disabled });
    }
    found.sort_by(|a, b| a.enabled.cmp(&b.enabled).then_with(|| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase())));
    Ok(found)
}

/// Why the step cannot go on, for a plan whose seats are short and not
/// covered by lenders you confirmed.
pub fn shortage(plan: &LicensePlan) -> String {
    let free = plan.free.unwrap_or(0);
    let start = format!("Only {free} {} license(s) are free and {} lab user(s) need one.", plan.name, plan.need.len());
    // Whole sentences after the first, so the window translates each one.
    let rest = if !plan.lenders_error.is_empty() {
        format!("The app could not check who could lend one: {}. Free {} in the Microsoft 365 admin center (Billing > Licenses), or untick personas in Lab options, then choose Re-check.", plan.lenders_error, plan.short)
    } else if plan.lenders.len() >= plan.short {
        format!("The app can borrow {} from sample users of this tenant and give them back when you dehydrate. The box below names them: confirm with its Borrow button, or untick personas in Lab options.", plan.short)
    } else {
        let missing = plan.short - plan.lenders.len();
        match plan.lenders.len() {
            0 => format!("No other user holds one the app may borrow (it never borrows yours, an admin's, a guest's or one a group gives). Free {missing} more in the Microsoft 365 admin center (Billing > Licenses), or untick personas in Lab options, then choose Re-check."),
            n => format!("Only {n} other user(s) hold one the app may borrow (it never borrows yours, an admin's, a guest's or one a group gives). Free {missing} more in the Microsoft 365 admin center (Billing > Licenses), or untick personas in Lab options, then choose Re-check."),
        }
    };
    [start, rest].join(" ")
}

/// The plan lines for the licenses the lab borrows.
pub fn borrow_lines(plan: &LicensePlan) -> Vec<String> {
    plan.chosen
        .iter()
        .filter_map(|id| plan.lenders.iter().find(|l| &l.id == id))
        .map(|l| format!("Borrow the {} license of {} ({}); Dehydrate gives it back", plan.name, l.display_name, l.upn))
        .collect()
}

/// The record of a borrowed license: undone by giving it back.
pub fn borrow_change(lender: &Lender, sku: &str, name: &str) -> Change {
    Change::Patched {
        label: format!("{name} license borrowed from {} ({})", lender.display_name, lender.upn),
        url: format!("{GRAPH}/v1.0/users/{}/assignLicense", lender.id),
        restore_method: "POST".into(),
        prior: json!({ "addLicenses": [{ "skuId": sku, "disabledPlans": lender.disabled_plans }], "removeLicenses": [] }),
        applied: json!({ "addLicenses": [], "removeLicenses": [sku] }),
        compare_keys: vec![],
    }
}

/// Whether a recorded change is a license the lab borrowed.
pub fn is_borrow(change: &Change) -> bool {
    matches!(change, Change::Patched { url, restore_method, .. } if restore_method == "POST" && url.starts_with(&format!("{GRAPH}/v1.0/users/")) && url.ends_with("/assignLicense"))
}

/// The lender's id and the license of a borrow record.
pub fn borrowed(entry: &Entry) -> Option<(String, String)> {
    let Change::Patched { url, prior, .. } = &entry.change else { return None };
    if !is_borrow(&entry.change) {
        return None;
    }
    let user = url.strip_prefix(&format!("{GRAPH}/v1.0/users/"))?.strip_suffix("/assignLicense")?;
    let sku = prior.pointer("/addLicenses/0/skuId").and_then(Value::as_str)?;
    Some((user.to_owned(), sku.to_owned()))
}

/// Takes the license from one confirmed lender, recorded first so Dehydrate
/// gives it back even if the answer is lost.
pub async fn borrow(ctx: &StepCtx<'_>, lender: &Lender, sku: &str, name: &str) -> Result<(), String> {
    let change = borrow_change(lender, sku, name);
    let entry = ctx.record_first(&change)?;
    ctx.note(format!("Borrowing the {name} license of {} ({}) for the lab…", lender.display_name, lender.upn));
    let body = json!({ "addLicenses": [], "removeLicenses": [sku] });
    if let Err(e) = ctx.api.call(Method::Post, &format!("{GRAPH}/v1.0/users/{}/assignLicense", lender.id), Some(body)).await {
        ctx.abandon(entry, &e)?;
        return Err(format!("Could not borrow the license of {} ({}): {}", lender.display_name, lender.upn, super::summarize_error(&e.to_string())));
    }
    Ok(())
}

/// Gives a borrowed license back. A seat freed moments ago (the lab users
/// were just deleted) may take a little while to count as free. When none
/// is free on the last try, it is left as it is with what to do; before
/// that (other items still to remove) the record stays open for the next
/// Dehydrate.
pub(super) async fn give_back(api: &dyn Api, url: &str, prior: &Value, last_try: bool) -> Result<UndoOutcome, String> {
    let sku = prior.pointer("/addLicenses/0/skuId").and_then(Value::as_str).unwrap_or_default().to_owned();
    let user_url = format!("{}?$select=id,assignedLicenses", url.trim_end_matches("/assignLicense"));
    let gone = || Ok(UndoOutcome::Drifted("Left as is: this user no longer exists, so there is no one to give the license back to.".into()));
    let Some(user) = api.get_opt(&user_url).await? else { return gone() };
    if holds(&user, &sku) {
        return Ok(UndoOutcome::Removed);
    }
    let body = json!({ "addLicenses": prior.get("addLicenses").cloned().unwrap_or_default(), "removeLicenses": [] });
    let mut waits = SEAT_WAITS.iter();
    loop {
        match api.call(Method::Post, url, Some(body.clone())).await {
            Ok(_) => return Ok(UndoOutcome::Removed),
            Err(ApiError::NotFound(_)) => return gone(),
            Err(e) if no_free_seat(&e.to_string()) => match waits.next() {
                Some(wait) => tokio::time::sleep(Duration::from_secs(*wait)).await,
                None if last_try => return Ok(UndoOutcome::Drifted(format!("Left as is: no seat of this license was free to give back (someone may have taken it since). If this user needs it, assign it in the Microsoft 365 admin center (Billing > Licenses, {ADMIN_CENTER})."))),
                None => return Err(format!("{} {}", "No seat is free to give this license back yet: the lab's users still hold them.", "Choose Dehydrate lab again once the items above are removed.")),
            },
            Err(e) => return Err(e.to_string()),
        }
    }
}

/// The persona's name and license for a message about an assignment that failed.
pub fn assign_error(upn: &str, name: &str, error: &str) -> String {
    let short = super::summarize_error(error);
    if error.contains("MutuallyExclusiveViolation") || error.contains("mutually exclusive") {
        return format!("{upn} already gets another license (often from a group that licenses every user) that cannot be combined with {name}. In the Microsoft 365 admin center, remove it from {upn} or leave the lab group out of that licensing group, then choose Continue hydrating. {short}");
    }
    if error.contains("ProhibitedInUsageLocationViolation") {
        return format!("{name} cannot be used in the country set on {upn} (the tenant's country). Choose another license in Lab options, then choose Continue hydrating. {short}");
    }
    if error.contains("usage location") || error.contains("UsageLocation") {
        return format!("{upn} has no usage location, which a license needs. Set it in the Microsoft 365 admin center (Users > {upn} > Account > Usage location), then choose Continue hydrating. {short}");
    }
    if error.contains("DependencyViolation") {
        return format!("{name} needs another license that {upn} does not have. Choose a full suite (Microsoft 365 E7 or E5) in Lab options, then choose Continue hydrating. {short}");
    }
    format!("Could not give {name} to {upn}: {short}")
}
