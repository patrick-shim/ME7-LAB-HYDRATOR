//! What the readiness check reads about Perception's agents beyond the
//! grants the app makes: the Defender role Perception's setup gives an agent
//! user, and what the agents' accounts did, from the Entra sign-in logs the
//! lab streams to its Log Analytics workspace.
//!
//! Everything here takes what Microsoft answered and gives findings and
//! their lines; `perception_ready::readiness` makes the requests. Read only: the
//! app grants nothing on these findings.
//!
//! Which account an agent works with, as the sign-in logs show it: an agent
//! identity signs in to Perception's own service, and the agent user signs
//! in to the data APIs (Azure Resource Manager, Microsoft Graph, Defender,
//! Sentinel). The Recon Agent is the exception: it reads Azure and Entra with
//! its identity.
//!
//! What fails the check and what is a note. A finding fails the check only
//! when it shows a fault the person can end: an agent user with no Defender
//! role, a sign-in that failed within the last day with no success since,
//! and an account that signs in to Azure and either holds no Azure role in
//! the lab subscription at all, or holds none on the whole subscription
//! while the grant table gives the agent's Azure role to its other account.
//! What the records cannot settle is a note: an older failed sign-in (the
//! cause may be gone and the agent has not run since), and an account that
//! signs in to Azure with roles on single resources only (Defender and the
//! grant table give an agent user its Azure role on a Sentinel workspace,
//! not on the subscription).

use super::perception::{extra_grants, Agent, Grant, Holder, DEFENDER_ROLE_AGENTS};
use chrono::{DateTime, Duration, NaiveDateTime, Utc};
use serde_json::Value;

/// Azure built-in role Defender Unified RBAC Reader: Defender gives it to an
/// agent user on a Sentinel workspace that is active in unified RBAC.
pub const DEFENDER_URBAC_READER: &str = "78b7345a-1e1b-483a-ac62-62228c6ea89d";
/// Azure Resource Manager's application id, as a sign-in names its resource.
pub const AZURE_RESOURCE_MANAGER: &str = "797f4846-ba00-4fd7-ba43-dac1f8f63013";
/// How far back the sign-in records are read, in days. The lines that say
/// "the last 7 days" name the same number.
const DAYS: u32 = 7;
/// The most failing sign-ins named one by one; the rest are counted.
const MAX_NAMED: usize = 8;
/// How long a failed sign-in that no success followed holds the check back,
/// in hours. An agent signs in only when Perception runs it, so the person
/// who removed the cause cannot make a success appear: after this time the
/// failure is a note. The lines that say "a day" name the same time.
const FAILING_HOURS: i64 = 24;

/// One of an agent's two accounts: its agent identity or its agent user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub agent: &'static str,
    pub holder: Holder,
    pub id: String,
}

/// The accounts of the agents, each identity before its agent user. An
/// agent whose name more than one identity carries is left out: the app
/// finds Perception's agents by name, and the other identity may be a
/// colleague's, whose sign-ins say nothing about Perception's own agent.
pub fn accounts(agents: &[Agent]) -> Vec<Account> {
    agents
        .iter()
        .filter(|a| agents.iter().filter(|other| other.agent == a.agent).count() == 1)
        .flat_map(|a| {
            let identity = Account { agent: a.agent, holder: Holder::Identity, id: a.identity.id.clone() };
            let user = a.user.as_ref().map(|u| Account { agent: a.agent, holder: Holder::User, id: u.id.clone() });
            std::iter::once(identity).chain(user)
        })
        .filter(|account| !account.id.is_empty())
        .collect()
}

// ------------------------------------------------------- Defender roles

/// The agent users Perception's setup gives a Defender role, with their agent.
pub fn defender_role_users(agents: &[Agent]) -> Vec<(&'static str, String)> {
    agents
        .iter()
        .filter(|a| DEFENDER_ROLE_AGENTS.contains(&a.agent))
        .filter_map(|a| a.user.as_ref().map(|u| (a.agent, u.id.clone())))
        .filter(|(_, id)| !id.is_empty())
        .collect()
}

/// What Defender's role assignments say about the agent users.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DefenderRoles {
    /// The agents whose agent user is in no role assignment.
    pub missing: Vec<&'static str>,
    /// The agent users that are in one.
    pub holders: Vec<String>,
}

/// Which of `users` (from `defender_role_users`) Defender's unified RBAC
/// role assignments name in `principalIds`. An agent user may be in several
/// assignments: one is enough. Where two identities carry one agent's name
/// (a colleague's look-alike beside Perception's own), the agent has its
/// role when the agent user of either has it.
pub fn defender_roles(users: &[(&'static str, String)], assignments: &[Value]) -> DefenderRoles {
    let assigned = |id: &str| {
        assignments
            .iter()
            .filter_map(|a| a.get("principalIds").and_then(Value::as_array))
            .any(|ids| ids.iter().any(|p| p.as_str().is_some_and(|p| p.eq_ignore_ascii_case(id))))
    };
    let holders: Vec<String> = users.iter().filter(|(_, id)| assigned(id)).map(|(_, id)| id.clone()).collect();
    let mut missing: Vec<&'static str> = Vec::new();
    for (agent, _) in users {
        if !missing.contains(agent) && !users.iter().any(|(a, id)| a == agent && holders.contains(id)) {
            missing.push(*agent);
        }
    }
    DefenderRoles { missing, holders }
}

/// The readiness line for agent users in no Defender role. The app cannot
/// give this role: the line says where to look.
pub fn defender_roles_missing_line(missing: &[&str]) -> String {
    [
        format!("No Defender role for the agent user of {}.", missing.join(", ")).as_str(),
        "Perception gives each agent its Defender role when the agent is set up, and without it the agent cannot read Defender's alerts and data.",
        "In the Defender portal, a role named Agent under System > Permissions > Microsoft Defender XDR > Roles should hold the agent's user, and Perception > Agents shows the agent's setup.",
    ]
    .join(" ")
}

/// The readiness line when every agent user that needs a Defender role has one.
pub const DEFENDER_ROLES_HELD: &str = "Every agent user that needs a Defender role has one.";

/// Whether one of `users` holds Defender Unified RBAC Reader at the
/// workspace itself, in the workspace's Azure role assignments (the list
/// also holds what the workspace inherits, which does not count: Defender
/// writes these on the workspace).
pub fn holds_on_workspace(assignments: &[Value], workspace: &str, users: &[String]) -> bool {
    let workspace = workspace.trim_end_matches('/');
    assignments.iter().any(|assignment| {
        let props = assignment.get("properties").unwrap_or(assignment);
        let text = |key: &str| props.get(key).and_then(Value::as_str).unwrap_or_default();
        text("roleDefinitionId").to_ascii_lowercase().ends_with(DEFENDER_URBAC_READER)
            && text("scope").trim_end_matches('/').eq_ignore_ascii_case(workspace)
            && users.iter().any(|user| user.eq_ignore_ascii_case(text("principalId")))
    })
}

/// The readiness note when no agent user has its Defender role on the lab's
/// Sentinel workspace. A note, never a failure: the agents work without it,
/// on what Microsoft Sentinel Reader and Defender itself let them read.
pub fn workspace_note(workspace: &str) -> String {
    let name = workspace.trim_end_matches('/').rsplit('/').next().unwrap_or_default();
    [
        format!("Note that no agent has its Defender role on the lab's Sentinel workspace {name}, so the workspace is not active in Defender's unified RBAC.").as_str(),
        "If Perception > Set up Perception shows Microsoft Sentinel as not active, activate unified RBAC for the workspace in the Defender portal (System > Permissions > Microsoft Defender XDR > Roles > Workload settings).",
    ]
    .join(" ")
}

// ------------------------------------------------------- sign-in records

/// The query that sums up the sign-ins of `ids` (the object ids of the
/// agents' identities and agent users) by account and resource. Its text
/// lives here and nowhere else. Agent users sign in without a person
/// (AADNonInteractiveUserSignInLogs, with SigninLogs for completeness) and
/// agent identities as service principals; `isfuzzy` lets the query run
/// while a table does not exist yet, and the empty first leg keeps it valid
/// while none of them does (a new workspace: Azure Resource Manager answers
/// a query whose every table is missing like a broken one). An id is put in
/// the query as its hex digits and dashes only.
pub fn sign_in_query(ids: &[String]) -> String {
    let ids: Vec<String> = ids
        .iter()
        .map(|id| id.chars().filter(|c| c.is_ascii_hexdigit() || *c == '-').collect::<String>())
        .filter(|id| !id.is_empty())
        .map(|id| format!("\"{id}\""))
        .collect();
    format!(
        r#"let ids = dynamic([{ids}]);
union isfuzzy=true
  (datatable(TimeGenerated:datetime, PrincipalId:string, Result:string, Resource:string, ResourceAppId:string)[]),
  (AADNonInteractiveUserSignInLogs | where TimeGenerated > ago({DAYS}d) | project TimeGenerated, PrincipalId = tostring(UserId), Result = tostring(ResultType), Resource = tostring(ResourceDisplayName), ResourceAppId = tostring(ResourceIdentity)),
  (SigninLogs | where TimeGenerated > ago({DAYS}d) | project TimeGenerated, PrincipalId = tostring(UserId), Result = tostring(ResultType), Resource = tostring(ResourceDisplayName), ResourceAppId = tostring(ResourceIdentity)),
  (AADServicePrincipalSignInLogs | where TimeGenerated > ago({DAYS}d) | project TimeGenerated, PrincipalId = tostring(ServicePrincipalId), Result = tostring(ResultType), Resource = tostring(ResourceDisplayName), ResourceAppId = tostring(ResourceIdentity))
| where PrincipalId in~ (ids)
| extend Failed = Result != "0"
| extend FailTime = iff(Failed, TimeGenerated, datetime(null)), OkTime = iff(Failed, datetime(null), TimeGenerated), FailCode = iff(Failed, Result, "")
| summarize Success = countif(not(Failed)), Failure = countif(Failed), LastSuccess = max(OkTime), arg_max(FailTime, FailCode) by PrincipalId, Resource, ResourceAppId
| project PrincipalId, Resource, ResourceAppId, Success, Failure, LastSuccess, LastFailure = FailTime, LastFailureCode = FailCode"#,
        ids = ids.join(",")
    )
}

/// The sign-ins of one account to one resource, as the query sums them up.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SignIns {
    pub principal: String,
    pub resource: String,
    pub resource_app: String,
    pub success: u64,
    pub failure: u64,
    pub last_success: Option<DateTime<Utc>>,
    pub last_failure: Option<DateTime<Utc>>,
    pub last_failure_code: String,
}

/// A key Azure Resource Manager's query endpoint spells in PascalCase
/// ("Tables") and the Log Analytics endpoint in lower case ("tables").
fn either<'a>(value: &'a Value, names: [&str; 2]) -> Option<&'a Value> {
    names.iter().find_map(|name| value.get(name))
}

fn text(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.trim().to_owned(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// A count, which comes as a number or as a string.
fn count(value: Option<&Value>) -> u64 {
    match value {
        Some(Value::Number(n)) => n.as_u64().or_else(|| n.as_f64().map(|f| f.max(0.0) as u64)).unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse().unwrap_or(0),
        _ => 0,
    }
}

/// A time, read as a time and compared as one: an ISO 8601 string, with or
/// without its "Z". No time comes as null or as an empty string.
fn time(value: Option<&Value>) -> Option<DateTime<Utc>> {
    let written = value?.as_str()?.trim();
    DateTime::parse_from_rfc3339(written)
        .map(|at| at.with_timezone(&Utc))
        .ok()
        .or_else(|| NaiveDateTime::parse_from_str(written, "%Y-%m-%dT%H:%M:%S%.f").ok().map(|at| at.and_utc()))
}

/// The rows of the query's answer, each column found by its name. None when
/// the answer is not this query's: no table, or a column missing.
pub fn parse_sign_ins(answer: &Value) -> Option<Vec<SignIns>> {
    let tables = either(answer, ["Tables", "tables"])?.as_array()?;
    let named = |table: &&Value| either(table, ["TableName", "name"]).and_then(Value::as_str) == Some("PrimaryResult");
    let table = tables.iter().find(named).or_else(|| tables.first())?;
    let columns: Vec<String> = either(table, ["Columns", "columns"])?
        .as_array()?
        .iter()
        .map(|column| either(column, ["ColumnName", "name"]).and_then(Value::as_str).unwrap_or_default().to_owned())
        .collect();
    let at = |name: &str| columns.iter().position(|column| column.eq_ignore_ascii_case(name));
    let (principal, resource, resource_app) = (at("PrincipalId")?, at("Resource")?, at("ResourceAppId")?);
    let (success, failure) = (at("Success")?, at("Failure")?);
    let (last_success, last_failure, code) = (at("LastSuccess")?, at("LastFailure")?, at("LastFailureCode")?);
    let rows = either(table, ["Rows", "rows"])?.as_array()?;
    Some(
        rows.iter()
            .filter_map(Value::as_array)
            .map(|row| SignIns {
                principal: text(row.get(principal)),
                resource: text(row.get(resource)),
                resource_app: text(row.get(resource_app)),
                success: count(row.get(success)),
                failure: count(row.get(failure)),
                last_success: time(row.get(last_success)),
                last_failure: time(row.get(last_failure)),
                last_failure_code: text(row.get(code)),
            })
            .filter(|row| !row.principal.is_empty())
            .collect(),
    )
}

/// The names an answer holds, two levels deep and without any value.
pub fn outline(answer: &Value) -> String {
    let keys = |value: &Value| value.as_object().map(|o| o.keys().take(20).cloned().collect::<Vec<_>>().join(", ")).unwrap_or_default();
    let Some(top) = answer.as_object() else { return "no object".into() };
    top.iter()
        .take(20)
        .map(|(name, value)| match value {
            Value::Array(items) => format!("{name} ({} items: {})", items.len(), items.first().map(keys).unwrap_or_default()),
            Value::Object(_) => format!("{name} ({})", keys(value)),
            Value::Null => format!("{name} (null)"),
            _ => name.clone(),
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// Whether an account's last sign-in to a resource failed: it has a failure
/// and no success, or its last failure is later than its last success. A
/// failure that a later success followed is over.
pub fn unanswered(row: &SignIns) -> bool {
    row.failure > 0 && (row.success == 0 || matches!((row.last_failure, row.last_success), (Some(failed), Some(worked)) if failed > worked))
}

/// Entra's codes for a sign-in that had only run out (a refresh token past
/// its lifetime or unused for too long, or one a new sign-in replaced), or
/// that Entra itself could not serve then. Nothing in the tenant is wrong,
/// and nobody has to change anything: the agent signs in anew on its next run.
fn passing(code: &str) -> bool {
    const RAN_OUT: &[&str] = &["70008", "50173", "700081", "700082", "700084"];
    const BUSY: &[&str] = &["50033", "90006", "90012", "90024", "90033", "90090"];
    RAN_OUT.contains(&code) || BUSY.contains(&code)
}

/// Entra's codes for a sign-in that a Conditional Access policy refused.
const POLICY_BLOCKS: &[&str] = &["53000", "53001", "53002", "53003"];

/// Whether an account's sign-ins to a resource fail now: its last sign-in
/// there failed, less than a day before `now`. An older failure is not
/// known to stand (the cause may be gone and the agent has not run since):
/// `earlier_failures` names it in a note. A `passing` one is over by itself.
pub fn still_failing(row: &SignIns, now: DateTime<Utc>) -> bool {
    unanswered(row) && !passing(&row.last_failure_code) && row.last_failure.is_some_and(|failed| failed > now - Duration::hours(FAILING_HOURS))
}

/// A name or a code from Microsoft's records as a value in one of the app's
/// sentences: its words without the marks at which the window cuts a text
/// into sentences (a colon, a bracket, a quote, a full stop at a word's
/// end), so the sentence around it is still read as one. "AAD Token
/// Exchange Endpoint: Public" reads "AAD Token Exchange Endpoint Public".
fn plain(name: &str) -> String {
    let kept: String = name.chars().map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_' | '/' | '&' | '+' | '.' | '\'') { c } else { ' ' }).collect();
    let words: Vec<&str> = kept.split_whitespace().map(|word| word.trim_end_matches('.')).filter(|word| !word.is_empty()).collect();
    let name: String = words.join(" ").chars().take(80).collect();
    if name.is_empty() {
        "-".to_owned()
    } else {
        name.trim_end().to_owned()
    }
}

/// One account's failing sign-in to one resource.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FailingSignIn {
    pub agent: &'static str,
    pub holder: Holder,
    /// The resource's name, or its application id when the record has no name.
    pub resource: String,
    /// Entra's error code of the last failure.
    pub code: String,
}

/// The sign-ins that fail now, in the order of the accounts, then by resource.
pub fn failing_sign_ins(accounts: &[Account], rows: &[SignIns], now: DateTime<Utc>) -> Vec<FailingSignIn> {
    let mut found: Vec<FailingSignIn> = Vec::new();
    for account in accounts {
        let mut of_account: Vec<FailingSignIn> = rows
            .iter()
            .filter(|row| row.principal.eq_ignore_ascii_case(&account.id) && still_failing(row, now))
            .map(|row| FailingSignIn {
                agent: account.agent,
                holder: account.holder,
                resource: plain(if row.resource.is_empty() { &row.resource_app } else { &row.resource }),
                code: plain(&row.last_failure_code),
            })
            .collect();
        of_account.sort_by(|a, b| a.resource.cmp(&b.resource));
        for failing in of_account {
            if !found.contains(&failing) {
                found.push(failing);
            }
        }
    }
    found
}

/// The readiness line for sign-ins that fail: a sentence for each, the agent
/// user's and the identity's each in a text of their own (each opens with
/// its own words, so no text before it is taken for the agent's name), then
/// the cause when the code itself names it, where Entra shows the reason, and what makes the
/// line go away: the person cannot make an agent sign in.
pub fn failing_line(failing: &[FailingSignIn]) -> String {
    let mut sentences: Vec<String> = failing
        .iter()
        .take(MAX_NAMED)
        .map(|f| match f.holder {
            Holder::User => format!("The agent user of {} could not sign in to {} (error {}).", f.agent, f.resource, f.code),
            Holder::Identity => format!("The agent identity of {} could not sign in to {} (error {}).", f.agent, f.resource, f.code),
        })
        .collect();
    if failing.len() > MAX_NAMED {
        sentences.push(format!("Other sign-ins of the agents fail too ({} more).", failing.len() - MAX_NAMED));
    }
    // A cause is named only where the code itself names it.
    let mut codes: Vec<&str> = failing.iter().map(|f| f.code.as_str()).filter(|code| POLICY_BLOCKS.contains(code)).collect();
    codes.sort_unstable();
    codes.dedup();
    for code in codes {
        sentences.push(format!("Error {code} means that a Conditional Access policy blocked the sign-in."));
    }
    sentences.push("Entra ID > Sign-in logs shows each of these sign-ins with its reason.".into());
    sentences.push("The line goes away once such an account signs in to that resource again, or a day after its last failed sign-in.".into());
    sentences.join(" ")
}

/// The agents with a sign-in that `which` picks.
fn agents_with(accounts: &[Account], rows: &[SignIns], which: impl Fn(&SignIns) -> bool) -> Vec<&'static str> {
    let mut agents: Vec<&'static str> = Vec::new();
    for account in accounts {
        if !agents.contains(&account.agent) && rows.iter().any(|row| row.principal.eq_ignore_ascii_case(&account.id) && which(row)) {
            agents.push(account.agent);
        }
    }
    agents
}

/// The agents with a sign-in whose last try failed a day ago or longer, with
/// no success since: no longer held against readiness, and named in a note.
pub fn earlier_failures(accounts: &[Account], rows: &[SignIns], now: DateTime<Utc>) -> Vec<&'static str> {
    agents_with(accounts, rows, |row| unanswered(row) && !passing(&row.last_failure_code) && !still_failing(row, now))
}

/// The agents with a sign-in that ran out, or that Entra could not serve then.
pub fn ran_out(accounts: &[Account], rows: &[SignIns]) -> Vec<&'static str> {
    agents_with(accounts, rows, |row| unanswered(row) && passing(&row.last_failure_code))
}

/// The readiness note for `ran_out`. It never fails the check.
pub fn ran_out_note(agents: &[&str]) -> String {
    format!("Note that an earlier sign-in of {} ran out. That is normal, and there is nothing to do: Perception signs the agent in again on its next run.", agents.join(", "))
}

/// The readiness note for `earlier_failures`. It never fails the check.
pub fn earlier_failures_note(agents: &[&str]) -> String {
    format!("Note that a sign-in of {} failed more than a day ago and none to the same resource has succeeded since; Entra ID > Sign-in logs shows it with its reason.", agents.join(", "))
}

/// Whether the grant table gives `holder` of `agent` an Azure role that
/// matches `wanted`.
fn table_gives(agent: &str, holder: Holder, wanted: impl Fn(&Grant) -> bool) -> bool {
    extra_grants(agent).iter().any(|(h, grant)| *h == holder && wanted(grant))
}

/// The accounts that signed in to Azure Resource Manager, leaving out those
/// to which the grant table itself gives an Azure role, on the lab
/// subscription or on the lab's workspace: the table decided what such an
/// account reads in Azure, `perception::missing_grants` judges it, and its
/// line names what is missing.
pub fn azure_sign_ins<'a>(accounts: &'a [Account], rows: &[SignIns]) -> Vec<&'a Account> {
    accounts
        .iter()
        .filter(|account| rows.iter().any(|row| row.principal.eq_ignore_ascii_case(&account.id) && row.success > 0 && row.resource_app.eq_ignore_ascii_case(AZURE_RESOURCE_MANAGER)))
        .filter(|account| !table_gives(account.agent, account.holder, |grant| matches!(grant, Grant::Azure { .. } | Grant::Workspace { .. })))
        .collect()
}

/// Whether the grant table gives an Azure role on the lab subscription to
/// the agent's other account and not to this one. Such an account that
/// signs in to Azure with no role on the subscription is the fault this
/// check is for: the agent needs the role, and the account that uses it
/// does not hold it. For every other account the table asks no Azure role
/// on the subscription (Perception's setup and Defender give an agent user
/// what it reads, such as Defender's role on a Sentinel workspace), so a
/// sign-in to Azure without one is noted and holds nothing back.
pub fn role_is_with_the_other_account(account: &Account) -> bool {
    let other = match account.holder {
        Holder::Identity => Holder::User,
        Holder::User => Holder::Identity,
    };
    table_gives(account.agent, other, |grant| matches!(grant, Grant::Azure { .. })) && !table_gives(account.agent, account.holder, |grant| matches!(grant, Grant::Azure { .. }))
}

/// Whether one of an account's Azure role assignments, as listed for the
/// subscription, reaches the whole subscription: its scope is the
/// subscription itself or lies above it (the root, a management group). A
/// scope inside the subscription is a role on one resource group or one
/// resource: the account finds nothing else there.
pub fn subscription_wide(assignments: &[Value], subscription: &str) -> bool {
    let subscription = subscription.trim_end_matches('/').to_ascii_lowercase();
    let inside = format!("{subscription}/");
    assignments.iter().any(|assignment| {
        let props = assignment.get("properties").unwrap_or(assignment);
        let scope = props.get("scope").and_then(Value::as_str).unwrap_or_default().trim_end_matches('/').to_ascii_lowercase();
        scope == subscription || !scope.starts_with(&inside)
    })
}

/// The readiness line for accounts that sign in to Azure and read nothing
/// of the lab there: an account with no Azure role in the lab subscription
/// at all, and one with no role on the whole subscription while the agent's
/// other account holds the Azure role the grant table asks
/// (`role_is_with_the_other_account`). A sentence for each, then what to
/// do. The app grants nothing here.
pub fn no_azure_role_line(accounts: &[&Account]) -> String {
    let mut sentences: Vec<String> = Vec::new();
    for account in accounts {
        let sentence = match account.holder {
            Holder::User => format!("The agent user of {} signs in to Azure but has no Azure role on the lab subscription, so it finds none of the lab's resources there, or only single ones.", account.agent),
            Holder::Identity => format!("The agent identity of {} signs in to Azure but has no Azure role on the lab subscription, so it finds none of the lab's resources there, or only single ones.", account.agent),
        };
        if !sentences.contains(&sentence) {
            sentences.push(sentence);
        }
    }
    sentences.push("Give each account named here Reader on the lab subscription (Azure portal > Subscriptions > the lab subscription > Access control (IAM) > Add role assignment).".into());
    sentences.join(" ")
}

/// The readiness note for the other accounts that sign in to Azure with
/// roles on single resources of the lab subscription only: the agents by
/// name, the agent users
/// and the identities each in a sentence of their own, then what to do if
/// an agent finds nothing. It never fails the check: the grant table asks
/// no Azure role on the subscription for these accounts, and one that reads
/// a single resource (the lab's Sentinel workspace) needs none.
pub fn azure_note(accounts: &[&Account]) -> String {
    let named = |holder: Holder| {
        let mut agents: Vec<&str> = Vec::new();
        for account in accounts.iter().filter(|account| account.holder == holder) {
            if !agents.contains(&account.agent) {
                agents.push(account.agent);
            }
        }
        agents.join(", ")
    };
    let (users, identities) = (named(Holder::User), named(Holder::Identity));
    let mut sentences: Vec<String> = Vec::new();
    if !users.is_empty() {
        sentences.push(format!("Note that the agent user of {users} signs in to Azure without an Azure role on the whole lab subscription."));
    }
    if !identities.is_empty() {
        sentences.push(format!("Note that the agent identity of {identities} signs in to Azure without an Azure role on the whole lab subscription."));
    }
    sentences.push("If such an agent does not find the lab's resources in Azure, give that account Reader on the lab subscription (Azure portal > Subscriptions > the lab subscription > Access control (IAM) > Add role assignment).".into());
    sentences.join(" ")
}

/// The readiness line when the records show nothing to fix: how many of the
/// agents' accounts signed in, or that there are no records to judge by.
pub fn quiet_line(rows: &[SignIns]) -> String {
    let mut seen: Vec<String> = rows.iter().map(|row| row.principal.to_ascii_lowercase()).collect();
    seen.sort();
    seen.dedup();
    if seen.is_empty() {
        "The lab's workspace has no sign-in records of the agents from the last 7 days, so there was nothing to check.".into()
    } else {
        format!("The agents' sign-in records of the last 7 days show {} account(s) signing in and none that still fails.", seen.len())
    }
}

/// The readiness line while the records cannot be read: a new workspace has
/// no sign-in tables until the first records arrive.
pub const SIGN_INS_NOT_READ_YET: &str = "The agents' sign-in records could not be read yet; they reach the lab's workspace a few minutes after an agent first signs in.";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::perception::{match_agents, PERCEPTION_AGENTS};
    use serde_json::json;

    fn account(agent: &'static str, holder: Holder, id: &str) -> Account {
        Account { agent, holder, id: id.to_owned() }
    }

    #[test]
    fn an_answer_is_outlined_without_its_values() {
        let answer = json!({ "error": { "code": "secret-1", "message": "secret-2" }, "Tables": [{ "Rows": ["secret-3"] }], "next": null, "id": "secret-4" });
        let said = outline(&answer);
        assert_eq!(said, "Tables (1 items: Rows); error (code, message); id; next (null)");
        assert_eq!(outline(&json!("secret")), "no object");
    }

    /// The answer of Azure Resource Manager's query endpoint (PascalCase).
    fn arm_answer(rows: Value) -> Value {
        let column = |name: &str, kind: &str| json!({"ColumnName": name, "DataType": kind, "ColumnType": kind.to_ascii_lowercase()});
        json!({"Tables": [{"TableName": "PrimaryResult", "Columns": [
            column("PrincipalId", "String"), column("Resource", "String"), column("ResourceAppId", "String"), column("Success", "Int64"), column("Failure", "Int64"),
            column("LastSuccess", "DateTime"), column("LastFailure", "DateTime"), column("LastFailureCode", "String")], "Rows": rows}]})
    }

    #[test]
    fn the_accounts_are_each_identity_then_its_agent_user() {
        let agents = match_agents(
            &[json!({"id": "sp-triage", "displayName": "Triage Agent"}), json!({"id": "sp-recon", "displayName": "Recon Agent"})],
            &[json!({"id": "user-triage", "displayName": "Triage Agent", "identityParentId": "sp-triage"})],
        );
        assert_eq!(
            accounts(&agents),
            [account("Triage Agent", Holder::Identity, "sp-triage"), account("Triage Agent", Holder::User, "user-triage"), account("Recon Agent", Holder::Identity, "sp-recon")]
        );
    }

    /// A colleague's agent identity with the name of one of Perception's
    /// agents: which of the two is Perception's own is not known, so the
    /// sign-in records of neither are read or held against the agent.
    #[test]
    fn an_agent_whose_name_two_identities_carry_has_no_account_to_judge() {
        let agents = match_agents(
            &[
                json!({"id": "sp-triage", "displayName": "Triage Agent"}),
                json!({"id": "sp-team", "displayName": "Triage Agent"}),
                json!({"id": "sp-hunt", "displayName": "Threat Hunting Agent"}),
            ],
            &[
                json!({"id": "user-triage", "displayName": "Triage Agent", "identityParentId": "sp-triage"}),
                json!({"id": "user-team", "displayName": "Triage Agent", "identityParentId": "sp-team"}),
                json!({"id": "user-hunt", "displayName": "Threat Hunting Agent", "identityParentId": "sp-hunt"}),
            ],
        );
        assert_eq!(agents.len(), 3);
        let judged = accounts(&agents);
        assert_eq!(judged, [account("Threat Hunting Agent", Holder::Identity, "sp-hunt"), account("Threat Hunting Agent", Holder::User, "user-hunt")]);
        // The colleague's agent user signs in to Azure with no role and cannot sign in elsewhere: none of it is the Triage Agent's.
        let now = at("2026-12-21T12:00:00Z");
        let rows = [
            row("user-team", ("Azure Resource Manager", AZURE_RESOURCE_MANAGER), (4, 0), (Some("2026-12-21T08:00:00Z"), None), ""),
            row("user-team", ("Microsoft Graph", "app-graph"), (0, 2), (None, Some("2026-12-21T09:00:00Z")), "53003"),
        ];
        assert!(failing_sign_ins(&judged, &rows, now).is_empty() && earlier_failures(&judged, &rows, now).is_empty() && azure_sign_ins(&judged, &rows).is_empty());
    }

    #[test]
    fn an_agent_user_needs_one_defender_role_assignment_that_names_it() {
        let agents = match_agents(
            &[
                json!({"id": "sp-triage", "displayName": "Triage Agent"}),
                json!({"id": "sp-hunt", "displayName": "Threat Hunting Agent"}),
                json!({"id": "sp-detect", "displayName": "Detection Authoring Agent"}),
                json!({"id": "sp-recon", "displayName": "Recon Agent"}),
                json!({"id": "sp-identity", "displayName": "Identity Risk Reduction Agent"}),
            ],
            &[
                json!({"id": "user-triage", "displayName": "Triage Agent", "identityParentId": "sp-triage"}),
                json!({"id": "user-hunt", "displayName": "Threat Hunting Agent", "identityParentId": "sp-hunt"}),
                json!({"id": "user-recon", "displayName": "Recon Agent", "identityParentId": "sp-recon"}),
                json!({"id": "user-identity", "displayName": "Identity Risk Reduction Agent", "identityParentId": "sp-identity"}),
            ],
        );
        // Setup makes no Defender role for the Recon and Identity Risk Reduction agents, and an agent without an agent user has none to hold one.
        let users = defender_role_users(&agents);
        assert_eq!(users, [("Triage Agent", "user-triage".to_owned()), ("Threat Hunting Agent", "user-hunt".to_owned())]);
        let assignment = |ids: Value| json!({"id": "ra-1", "displayName": "Agent", "roleDefinitionId": "rd-1", "principalIds": ids, "appScopeIds": ["/"], "directoryScopeIds": ["/"]});
        // An agent user may be in several assignments; the id's case does not matter.
        let roles = defender_roles(&users, &[assignment(json!(["USER-TRIAGE"])), assignment(json!(["user-triage", "user-other"]))]);
        assert_eq!(roles, DefenderRoles { missing: vec!["Threat Hunting Agent"], holders: vec!["user-triage".to_owned()] });
        assert!(defender_roles(&users, &[assignment(json!(["user-hunt"])), assignment(json!(["user-triage"]))]).missing.is_empty());
        // The identity's id in an assignment is not the agent user's.
        assert_eq!(defender_roles(&users, &[assignment(json!(["sp-triage", "sp-hunt"]))]).missing, ["Triage Agent", "Threat Hunting Agent"]);
        assert_eq!(
            defender_roles_missing_line(&["Triage Agent", "Threat Hunting Agent"]),
            "No Defender role for the agent user of Triage Agent, Threat Hunting Agent. Perception gives each agent its Defender role when the agent is set up, and without it the agent cannot read Defender's alerts and data. In the Defender portal, a role named Agent under System > Permissions > Microsoft Defender XDR > Roles should hold the agent's user, and Perception > Agents shows the agent's setup."
        );
        for name in DEFENDER_ROLE_AGENTS {
            assert!(PERCEPTION_AGENTS.contains(name), "{name}");
        }
    }

    #[test]
    fn a_look_alike_identity_does_not_make_an_agent_lack_its_defender_role() {
        let users = [("Triage Agent", "user-triage".to_owned()), ("Triage Agent", "user-team".to_owned())];
        let roles = defender_roles(&users, &[json!({"principalIds": ["user-triage"]})]);
        assert!(roles.missing.is_empty(), "{roles:?}");
        assert_eq!(defender_roles(&users, &[]).missing, ["Triage Agent"]);
    }

    #[test]
    fn the_workspace_counts_as_active_when_an_agent_user_holds_defenders_role_on_it() {
        let workspace = "/subscriptions/sub-1/resourceGroups/rg-1/providers/Microsoft.OperationalInsights/workspaces/ws-1";
        let assignment = |principal: &str, role: &str, scope: &str| json!({"properties": {"principalId": principal, "roleDefinitionId": format!("/subscriptions/sub-1/providers/Microsoft.Authorization/roleDefinitions/{role}"), "scope": scope}});
        let users = vec!["user-triage".to_owned()];
        assert!(holds_on_workspace(&[assignment("USER-TRIAGE", DEFENDER_URBAC_READER, &workspace.to_ascii_uppercase())], workspace, &users));
        // Another role, another principal, or the role inherited from the subscription: not Defender's assignment on the workspace.
        let reader = "acdd72a7-3385-48ef-bd42-f606fba81ae7";
        assert!(!holds_on_workspace(&[assignment("user-triage", reader, workspace)], workspace, &users));
        assert!(!holds_on_workspace(&[assignment("user-other", DEFENDER_URBAC_READER, workspace)], workspace, &users));
        assert!(!holds_on_workspace(&[assignment("user-triage", DEFENDER_URBAC_READER, "/subscriptions/sub-1")], workspace, &users));
        assert!(!holds_on_workspace(&[], workspace, &users));
        assert_eq!(
            workspace_note(workspace),
            "Note that no agent has its Defender role on the lab's Sentinel workspace ws-1, so the workspace is not active in Defender's unified RBAC. If Perception > Set up Perception shows Microsoft Sentinel as not active, activate unified RBAC for the workspace in the Defender portal (System > Permissions > Microsoft Defender XDR > Roles > Workload settings)."
        );
    }

    #[test]
    fn the_query_names_only_ids_and_reads_seven_days_of_the_three_sign_in_tables() {
        let query = sign_in_query(&["aaaaaaaa-0000-0000-0000-000000000001".into(), "BBBBBBBB-0000-0000-0000-000000000002\"]); SigninLogs | take 1 //".into(), String::new()]);
        assert!(query.starts_with("let ids = dynamic([\"aaaaaaaa-0000-0000-0000-000000000001\",\"BBBBBBBB-0000-0000-0000-000000000002ae1\"]);\n"), "{query}");
        for table in ["AADNonInteractiveUserSignInLogs", "SigninLogs", "AADServicePrincipalSignInLogs"] {
            assert!(query.contains(&format!("({table} | where TimeGenerated > ago(7d) | project")), "{table}: {query}");
        }
        assert!(query.contains("union isfuzzy=true") && query.contains("| where PrincipalId in~ (ids)"));
        assert!(query.ends_with("| project PrincipalId, Resource, ResourceAppId, Success, Failure, LastSuccess, LastFailure = FailTime, LastFailureCode = FailCode"), "{query}");
    }

    #[test]
    fn both_spellings_of_the_answer_are_read_by_column_name() {
        // Azure Resource Manager's endpoint: PascalCase, counts as numbers, no time as null.
        let arm = arm_answer(json!([
            ["user-triage", "Azure Resource Manager", AZURE_RESOURCE_MANAGER, 4, 1, "2026-12-20T08:15:30.1234567Z", "2026-12-19T07:00:00Z", "50105"],
            ["sp-triage", "Security Copilot API", "app-copilot", 9, 0, "2026-12-21T09:00:00Z", null, ""],
        ]));
        let rows = parse_sign_ins(&arm).expect("read");
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].principal.as_str(), rows[0].resource.as_str(), rows[0].resource_app.as_str()), ("user-triage", "Azure Resource Manager", AZURE_RESOURCE_MANAGER));
        assert_eq!((rows[0].success, rows[0].failure, rows[0].last_failure_code.as_str()), (4, 1, "50105"));
        assert_eq!(rows[0].last_success.map(|t| t.to_rfc3339()), Some("2026-12-20T08:15:30.123456700+00:00".to_owned()));
        assert!(rows[0].last_failure < rows[0].last_success);
        assert_eq!((rows[1].failure, rows[1].last_failure, rows[1].last_failure_code.as_str()), (0, None, ""));
        // The Log Analytics endpoint: lower case, the columns in another order, counts as strings, no time as "".
        let direct = json!({"tables": [{"name": "PrimaryResult", "columns": [
            {"name": "LastFailureCode", "type": "string"}, {"name": "LastFailure", "type": "datetime"}, {"name": "LastSuccess", "type": "datetime"}, {"name": "Failure", "type": "long"},
            {"name": "Success", "type": "long"}, {"name": "ResourceAppId", "type": "string"}, {"name": "Resource", "type": "string"}, {"name": "PrincipalId", "type": "string"}],
            "rows": [[50105, "2026-12-19T07:00:00Z", "2026-12-20T08:15:30.1234567Z", "1", "4", AZURE_RESOURCE_MANAGER, "Azure Resource Manager", "user-triage"],
                     ["", "", "2026-12-21T09:00:00", "0", "9", "app-copilot", "Security Copilot API", "sp-triage"]]}]});
        let same = parse_sign_ins(&direct).expect("read");
        assert_eq!(same[0], rows[0]);
        assert_eq!(same[1], rows[1], "a time without its Z is UTC too");
        // No rows is an answer; no table, or another query's columns, is not.
        assert_eq!(parse_sign_ins(&arm_answer(json!([]))), Some(vec![]));
        assert_eq!(parse_sign_ins(&json!({"error": {"code": "BadArgumentError"}})), None);
        assert_eq!(parse_sign_ins(&json!({"Tables": [{"TableName": "PrimaryResult", "Columns": [{"ColumnName": "Count"}], "Rows": [[3]]}]})), None);
    }

    /// A time as the records write it.
    fn at(written: &str) -> DateTime<Utc> {
        time(Some(&json!(written))).expect("a time")
    }

    /// One row: the account, the resource (its name and application id), how
    /// often it got in and did not, when each last happened, and the last error.
    fn row(principal: &str, resource: (&str, &str), counts: (u64, u64), last: (Option<&str>, Option<&str>), code: &str) -> SignIns {
        let at = |written: Option<&str>| time(written.map(|w| json!(w)).as_ref());
        SignIns { principal: principal.into(), resource: resource.0.into(), resource_app: resource.1.into(), success: counts.0, failure: counts.1, last_success: at(last.0), last_failure: at(last.1), last_failure_code: code.into() }
    }

    #[test]
    fn a_sign_in_fails_when_its_last_failure_is_later_than_its_last_success() {
        let accounts = [account("Triage Agent", Holder::Identity, "sp-triage"), account("Triage Agent", Holder::User, "user-triage"), account("Recon Agent", Holder::Identity, "sp-recon")];
        let now = at("2026-12-20T20:00:00Z");
        let rows = [
            // Failed after it last worked: reported. The times are compared as times, not as text.
            row("USER-TRIAGE", ("Microsoft Graph", "app-graph"), (3, 2), (Some("2026-12-20T08:00:00Z"), Some("2026-12-20T08:00:00.5Z")), "53003"),
            // Failed, then worked again: over.
            row("user-triage", ("WindowsDefenderATP", "app-mde"), (3, 2), (Some("2026-12-21T08:00:00Z"), Some("2026-12-20T08:00:00Z")), "53003"),
            // Never worked: reported, also without a name for the resource.
            row("sp-recon", ("", "app-nameless"), (0, 5), (None, Some("2026-12-20T08:00:00Z")), "7000215"),
            // Works.
            row("sp-triage", ("Security Copilot API", "app-copilot"), (9, 0), (Some("2026-12-21T08:00:00Z"), None), ""),
            // An account that is not an agent's.
            row("user-other", ("Microsoft Graph", "app-graph"), (0, 1), (None, Some("2026-12-20T08:00:00Z")), "50126"),
        ];
        assert!(still_failing(&rows[0], now) && !still_failing(&rows[1], now) && still_failing(&rows[2], now) && !still_failing(&rows[3], now));
        let failing = failing_sign_ins(&accounts, &rows, now);
        assert_eq!(
            failing,
            [
                FailingSignIn { agent: "Triage Agent", holder: Holder::User, resource: "Microsoft Graph".into(), code: "53003".into() },
                FailingSignIn { agent: "Recon Agent", holder: Holder::Identity, resource: "app-nameless".into(), code: "7000215".into() },
            ]
        );
        assert_eq!(
            failing_line(&failing),
            "The agent user of Triage Agent could not sign in to Microsoft Graph (error 53003). The agent identity of Recon Agent could not sign in to app-nameless (error 7000215). Error 53003 means that a Conditional Access policy blocked the sign-in. Entra ID > Sign-in logs shows each of these sign-ins with its reason. The line goes away once such an account signs in to that resource again, or a day after its last failed sign-in."
        );
        assert!(earlier_failures(&accounts, &rows, now).is_empty());
        // A success whose time cannot be read: the app cannot tell which came last, and reports nothing.
        let unreadable = row("user-triage", ("Microsoft Graph", "app-graph"), (1, 1), (None, Some("2026-12-20T08:00:00Z")), "53003");
        assert!(!unanswered(&unreadable) && !still_failing(&unreadable, now));
    }

    /// Seen 2026-12-26: two agent users with error 700081 held the step back
    /// with advice about Conditional Access.
    #[test]
    fn a_sign_in_that_ran_out_is_a_note_and_not_a_failure() {
        let accounts = [account("Triage Agent", Holder::User, "user-triage"), account("Recon Agent", Holder::User, "user-recon")];
        let now = at("2026-12-20T09:00:00Z");
        let failed = |principal, code| row(principal, ("Security Copilot API", "app-copilot"), (4, 1), (Some("2026-12-20T07:00:00Z"), Some("2026-12-20T08:00:00Z")), code);
        let rows = [failed("user-triage", "700081"), failed("user-recon", "53003")];
        assert_eq!(failing_sign_ins(&accounts, &rows, now).iter().map(|f| f.agent).collect::<Vec<_>>(), ["Recon Agent"]);
        assert_eq!(ran_out(&accounts, &rows), ["Triage Agent"]);
        assert!(earlier_failures(&accounts, &rows[..1], at("2026-12-25T09:00:00Z")).is_empty());
    }

    /// An agent signs in only when Perception runs it. A failure nothing
    /// followed holds readiness back for a day; after that nobody knows
    /// whether it still stands, so it is a note and the check passes again.
    #[test]
    fn a_failure_nothing_followed_holds_readiness_back_for_a_day_and_is_a_note_after_it() {
        let accounts = [account("Triage Agent", Holder::Identity, "sp-triage"), account("Triage Agent", Holder::User, "user-triage"), account("Threat Hunting Agent", Holder::User, "user-hunt")];
        let rows = [
            row("user-triage", ("Microsoft Graph", "app-graph"), (3, 2), (Some("2026-12-20T07:00:00Z"), Some("2026-12-20T08:00:00Z")), "53003"),
            row("sp-triage", ("Security Copilot API", "app-copilot"), (0, 1), (None, Some("2026-12-20T08:00:00Z")), "7000215"),
            row("user-hunt", ("Microsoft Graph", "app-graph"), (5, 1), (Some("2026-12-20T09:00:00Z"), Some("2026-12-20T08:00:00Z")), "53003"),
        ];
        // Within the day: both of the Triage Agent's accounts fail, and nothing is only noted.
        let soon = at("2026-12-21T07:59:59Z");
        assert_eq!(failing_sign_ins(&accounts, &rows, soon).len(), 2);
        assert!(earlier_failures(&accounts, &rows, soon).is_empty());
        // A day after the failure: nothing fails any more, and the agent is named once in the note.
        let later = at("2026-12-21T08:00:00Z");
        assert!(failing_sign_ins(&accounts, &rows, later).is_empty());
        assert_eq!(earlier_failures(&accounts, &rows, later), ["Triage Agent"]);
        assert_eq!(
            earlier_failures_note(&["Triage Agent", "Recon Agent"]),
            "Note that a sign-in of Triage Agent, Recon Agent failed more than a day ago and none to the same resource has succeeded since; Entra ID > Sign-in logs shows it with its reason."
        );
        // A failure whose time cannot be read is not known to be new: a note.
        let undated = [row("user-triage", ("Microsoft Graph", "app-graph"), (0, 1), (None, None), "53003")];
        assert!(failing_sign_ins(&accounts, &undated, soon).is_empty());
        assert_eq!(earlier_failures(&accounts, &undated, soon), ["Triage Agent"]);
        // The lines say "a day": the time the rule uses.
        assert_eq!(FAILING_HOURS, 24);
        assert!(failing_line(&[]).contains("a day after its last failed sign-in") && earlier_failures_note(&[]).contains("more than a day ago"));
    }

    #[test]
    fn a_resource_name_is_a_value_that_never_ends_the_sentence_around_it() {
        let accounts = [account("Triage Agent", Holder::Identity, "sp-triage")];
        let rows = [row("sp-triage", ("AAD Token Exchange Endpoint: Public", "app-exchange"), (0, 1), (None, Some("2026-12-20T08:00:00Z")), "7000215")];
        assert_eq!(
            failing_line(&failing_sign_ins(&accounts, &rows, at("2026-12-20T09:00:00Z"))).split(". ").next(),
            Some("The agent identity of Triage Agent could not sign in to AAD Token Exchange Endpoint Public (error 7000215)")
        );
        assert_eq!(plain("Contoso Inc. (test) \"app\""), "Contoso Inc test app");
        assert_eq!(plain("graph.microsoft.com"), "graph.microsoft.com");
        assert_eq!(plain(" "), "-");
    }

    #[test]
    fn many_failing_sign_ins_are_named_up_to_eight_and_the_rest_counted() {
        let accounts = [account("Triage Agent", Holder::User, "user-triage")];
        let rows: Vec<SignIns> = (0..11).map(|n| row("user-triage", (&format!("Resource {n:02}"), "app"), (0, 1), (None, Some("2026-12-20T08:00:00Z")), "53003")).collect();
        let line = failing_line(&failing_sign_ins(&accounts, &rows, at("2026-12-20T09:00:00Z")));
        assert_eq!(line.matches("could not sign in to").count(), 8, "{line}");
        assert!(line.contains("(error 53003). Other sign-ins of the agents fail too (3 more). Error 53003 means that a Conditional Access policy"), "{line}");
    }

    /// No sentence of these lines opens with a value: a text that opens
    /// with one takes whatever stands before the agent's name for the name
    /// when the lines are shown in another language.
    #[test]
    fn every_sentence_about_an_account_opens_with_words_of_its_own() {
        let failing: Vec<FailingSignIn> = [Holder::Identity, Holder::User].into_iter().map(|holder| FailingSignIn { agent: "Triage Agent", holder, resource: "Microsoft Graph".into(), code: "53003".into() }).collect();
        let both = [account("Triage Agent", Holder::Identity, "sp-triage"), account("Triage Agent", Holder::User, "user-triage")];
        let both: Vec<&Account> = both.iter().collect();
        for line in [failing_line(&failing), no_azure_role_line(&both), azure_note(&both), earlier_failures_note(&["Triage Agent"])] {
            for sentence in line.split(". ") {
                assert!(!sentence.starts_with("Triage Agent"), "{sentence}");
                assert!(sentence.starts_with(|c: char| c.is_ascii_uppercase()), "{sentence}");
            }
        }
    }

    #[test]
    fn an_account_that_signs_in_to_azure_is_checked_unless_the_grant_table_gives_it_an_azure_role() {
        let accounts = [
            account("Triage Agent", Holder::Identity, "sp-triage"),
            account("Triage Agent", Holder::User, "user-triage"),
            account("Recon Agent", Holder::Identity, "sp-recon"),
            account("Recon Agent", Holder::User, "user-recon"),
            account("Web App Risk Reduction Agent", Holder::User, "user-risk-web"),
            account("Attack Investigation Agent", Holder::User, "user-investigate"),
        ];
        let azure = |principal: &str, success: u64| row(principal, ("Azure Resource Manager", &AZURE_RESOURCE_MANAGER.to_ascii_uppercase()), (success, 0), (Some("2026-12-21T08:00:00Z"), None), "");
        let rows = [
            azure("user-triage", 2),
            // The grant table gives Azure roles on the subscription to the Recon Agent's identity and the Web App Risk Reduction
            // Agent's user, and one on the lab's workspace to the Attack Investigation Agent's user: the grant check judges them.
            azure("sp-recon", 5),
            azure("user-risk-web", 1),
            azure("user-investigate", 3),
            // The Recon Agent's agent user is in no grant.
            azure("user-recon", 1),
            // Signed in to something else, or never got in.
            row("sp-triage", ("Security Copilot API", "app-copilot"), (9, 0), (Some("2026-12-21T08:00:00Z"), None), ""),
            azure("sp-triage", 0),
        ];
        let found = azure_sign_ins(&accounts, &rows);
        assert_eq!(found.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), ["user-triage", "user-recon"]);
        // The table gives the Recon Agent's Azure roles to its identity: its agent user signing in to Azure without one is the fault.
        // It asks no Azure role on the subscription for the Triage Agent: that is a note.
        assert_eq!(found.iter().map(|a| role_is_with_the_other_account(a)).collect::<Vec<_>>(), [false, true]);
    }

    /// The fault this check is for, and no other: the table gives an
    /// agent's Azure role on the subscription to one of its accounts, and
    /// the other is the one that signs in to Azure.
    #[test]
    fn only_an_agent_whose_other_account_holds_its_azure_role_is_at_fault() {
        let at_fault: Vec<(&str, Holder)> = PERCEPTION_AGENTS
            .iter()
            .flat_map(|agent| [Holder::Identity, Holder::User].map(|holder| (*agent, holder)))
            .filter(|(agent, holder)| role_is_with_the_other_account(&account(agent, *holder, "id")))
            .collect();
        assert_eq!(at_fault, [("Recon Agent", Holder::User)]);
        // Both accounts of the Web App Risk Reduction Agent are in the table: the grant check judges both.
        for holder in [Holder::Identity, Holder::User] {
            assert!(!role_is_with_the_other_account(&account("Web App Risk Reduction Agent", holder, "id")));
        }
        // A role on the lab's workspace is no role on the subscription: the Attack Investigation Agent's identity is noted, not at fault.
        assert!(!role_is_with_the_other_account(&account("Attack Investigation Agent", Holder::Identity, "id")));
    }

    #[test]
    fn only_a_role_at_the_subscription_or_above_it_reaches_the_whole_subscription() {
        let sub = "/subscriptions/sub-1";
        let at = |scope: &str| json!({"properties": {"roleDefinitionId": "/providers/Microsoft.Authorization/roleDefinitions/acdd72a7-3385-48ef-bd42-f606fba81ae7", "scope": scope}});
        assert!(subscription_wide(&[at("/subscriptions/sub-1")], sub));
        assert!(subscription_wide(&[at("/SUBSCRIPTIONS/SUB-1/")], sub));
        assert!(subscription_wide(&[at("/")], sub));
        assert!(subscription_wide(&[at("/providers/Microsoft.Management/managementGroups/mg-1")], sub));
        // A resource group or one resource inside the subscription: not the whole of it.
        assert!(!subscription_wide(&[at("/subscriptions/sub-1/resourceGroups/rg-1")], sub));
        assert!(!subscription_wide(&[at("/subscriptions/sub-1/resourceGroups/rg-1/providers/Microsoft.OperationalInsights/workspaces/ws-1")], sub));
        assert!(!subscription_wide(&[], sub));
        assert!(subscription_wide(&[at("/subscriptions/sub-1/resourceGroups/rg-1"), at("/subscriptions/sub-1")], sub));
        // A slash at the end of the subscription's own scope changes nothing.
        assert!(!subscription_wide(&[at("/subscriptions/sub-1/resourceGroups/rg-1")], "/subscriptions/sub-1/"));
        let accounts = [account("Recon Agent", Holder::User, "user-recon"), account("Triage Agent", Holder::Identity, "sp-triage")];
        assert_eq!(
            no_azure_role_line(&accounts.iter().collect::<Vec<_>>()),
            "The agent user of Recon Agent signs in to Azure but has no Azure role on the lab subscription, so it finds none of the lab's resources there, or only single ones. The agent identity of Triage Agent signs in to Azure but has no Azure role on the lab subscription, so it finds none of the lab's resources there, or only single ones. Give each account named here Reader on the lab subscription (Azure portal > Subscriptions > the lab subscription > Access control (IAM) > Add role assignment)."
        );
    }

    #[test]
    fn the_note_on_azure_names_the_agents_by_the_account_that_signs_in() {
        let accounts = [
            account("Triage Agent", Holder::User, "user-triage"),
            account("Threat Hunting Agent", Holder::User, "user-hunt"),
            account("Triage Agent", Holder::Identity, "sp-triage"),
        ];
        let advice = "If such an agent does not find the lab's resources in Azure, give that account Reader on the lab subscription (Azure portal > Subscriptions > the lab subscription > Access control (IAM) > Add role assignment).";
        assert_eq!(
            azure_note(&accounts.iter().collect::<Vec<_>>()),
            format!("Note that the agent user of Triage Agent, Threat Hunting Agent signs in to Azure without an Azure role on the whole lab subscription. Note that the agent identity of Triage Agent signs in to Azure without an Azure role on the whole lab subscription. {advice}")
        );
        assert_eq!(azure_note(&[&accounts[1]]), format!("Note that the agent user of Threat Hunting Agent signs in to Azure without an Azure role on the whole lab subscription. {advice}"));
    }

    #[test]
    fn with_nothing_to_fix_the_line_counts_the_accounts_that_signed_in() {
        let rows = [
            row("user-triage", ("Microsoft Graph", "app-graph"), (3, 0), (Some("2026-12-21T08:00:00Z"), None), ""),
            row("USER-TRIAGE", ("WindowsDefenderATP", "app-mde"), (3, 1), (Some("2026-12-21T08:00:00Z"), Some("2026-12-20T08:00:00Z")), "53003"),
            row("sp-triage", ("Security Copilot API", "app-copilot"), (9, 0), (Some("2026-12-21T08:00:00Z"), None), ""),
        ];
        assert_eq!(quiet_line(&rows), "The agents' sign-in records of the last 7 days show 2 account(s) signing in and none that still fails.");
        assert_eq!(quiet_line(&[]), "The lab's workspace has no sign-in records of the agents from the last 7 days, so there was nothing to check.");
        // The lines name the days the query reads.
        assert!(quiet_line(&[]).contains(&format!("the last {DAYS} days")) && sign_in_query(&[]).contains(&format!("ago({DAYS}d)")));
    }
}
