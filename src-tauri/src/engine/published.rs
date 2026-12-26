//! The lab's sample agent in Teams, Microsoft 365 Copilot and Entra, and
//! what Microsoft keeps of it once the agent is made again or deleted.
//!
//! Naming rule: everything the lab makes for its agent carries the lab id.
//! - Foundry agent: `me7lab-<lab>-helpdesk` (with a time added when Foundry
//!   keeps an old one, see foundry.rs).
//! - Teams and Microsoft 365 Copilot app: `ME7 Lab helpdesk <lab>`.
//! - Entra agent blueprint: Foundry names it, and the name cannot be changed:
//!   `<resource>-<project>-<agent>-<first 5 characters of the agent's id>-AgentIdentityBlueprint`,
//!   such as `aif-me7lab-<lab>-lab-<lab>-me7lab-<lab>-helpdesk-f6f74-AgentIdentityBlueprint`.
//!   The agent's Entra agent identity sits under it. The project has one of
//!   its own: `<resource>-<project>-AgentIdentityBlueprint`.
//!
//! A lab keeps one agent: one blueprint (besides the project's) and one
//! Teams app. Each new agent gets a new blueprint and a new Teams app with
//! the same name, whose external id starts with the same 5 characters, and
//! the earlier ones stay: a Teams chat with one never answers. So after a
//! publish, Hydrate deletes the lab's older ones, and once the agent is
//! deleted, Dehydrate deletes them all. Deleting a blueprint also deletes
//! its agent identities (a soft delete Entra can undo for 30 days).

use super::OrNoted;
use super::answers::field;
use super::foundry::{account_name, agent_name, project_name, published_name};
use super::StepCtx;
use crate::api::{Api, ApiError, GRAPH};
use serde_json::Value;

/// Teams admin center > Teams apps > Manage apps.
pub const TEAMS_APPS_URL: &str = "https://admin.teams.microsoft.com/policies/manage-apps";
/// Entra admin center > Entra ID > Agents > Agent blueprints.
pub const BLUEPRINTS_URL: &str = "https://entra.microsoft.com/#view/Microsoft_AAD_RegisteredApps/AllAgents.MenuView/~/allAgentBlueprints";
/// Entra admin center > Entra ID > Agents > Agent identities.
pub const IDENTITIES_URL: &str = "https://entra.microsoft.com/#view/Microsoft_AAD_RegisteredApps/AllAgents.MenuView/~/allAgentIds";
/// The permission that deletes the Teams copies. A blueprint needs no
/// permission of its own: the app deletes it as the signed-in admin, whose
/// role decides (Global Administrator, Agent ID Administrator or Cloud
/// Application Administrator).
pub const TEAMS_DELETE_SCOPE: &str = "AppCatalog.ReadWrite.All";
/// What Hydrate last tried to delete, so it does not try again on every run:
/// "<how>|<what>|<day>", where <what> is the whole set it tried (see
/// [`Leftovers::signature`]), <day> the UTC date of the try, and <how>
/// "deleted"; "refused" (a Teams copy, while the lab app's token lacked
/// [`TEAMS_DELETE_SCOPE`]: tried again once it has it); "denied" (refused for
/// your account's role); "orphaned" (see [`orphaned`]); or "failed". Only a
/// "failed" set is tried once more, on a later day, and <how> then ends in
/// "-again" (see [`tried`]): a refusal or a copy Teams cannot delete stays
/// as it is, said in the step's note and not listed as a change again.
pub const TIDY_KEY: &str = "agentLeftoversTried";
const BLUEPRINT_SUFFIX: &str = "-agentidentityblueprint";

/// One version of the lab's agent in the organization's Teams app list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamsCopy {
    /// The Teams app it belongs to: one per agent.
    pub app: String,
    /// The app's id in its manifest: for a Foundry agent, the agent's id.
    pub external: String,
    /// This version's id in the app.
    pub definition: String,
    pub version: String,
    /// The agent that answers in it; none while it waits for approval.
    pub bot: Option<String>,
    /// Sent for approval and not approved.
    pub submitted: bool,
}

/// An Entra agent blueprint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Blueprint {
    pub id: String,
    pub app_id: String,
    pub name: String,
}

impl Blueprint {
    /// The first characters of its agent's id, which Foundry puts last in
    /// the name: "...-helpdesk-f6f74-AgentIdentityBlueprint" gives "f6f74".
    fn agent_key(&self) -> Option<String> {
        let name = self.name.to_ascii_lowercase();
        let (_, key) = name.strip_suffix(BLUEPRINT_SUFFIX)?.rsplit_once('-')?;
        (key.len() >= 4 && key.chars().all(|c| c.is_ascii_hexdigit())).then(|| key.to_owned())
    }

    fn is(&self, id: &str) -> bool {
        self.id == id || self.app_id == id
    }
}

/// Every version of the lab's agent in the organization's Teams app list.
/// Directory.Read.All, which the lab app has, is enough to list them.
pub async fn teams_copies(api: &dyn Api, lab_id: &str) -> Result<Vec<TeamsCopy>, ApiError> {
    let name = published_name(lab_id);
    let apps = api
        .list(&format!("{GRAPH}/v1.0/appCatalogs/teamsApps?$filter=distributionMethod eq 'organization'&$expand=appDefinitions($expand=bot)"))
        .await?;
    Ok(apps
        .iter()
        .filter(|app| field(app, "displayName") == name)
        .flat_map(|app| {
            let (id, external) = (field(app, "id"), field(app, "externalId"));
            app.get("appDefinitions").and_then(Value::as_array).cloned().unwrap_or_default().into_iter().map(move |definition| TeamsCopy {
                app: id.clone(),
                external: external.clone(),
                definition: field(&definition, "id"),
                version: field(&definition, "version"),
                bot: definition.pointer("/bot/id").and_then(Value::as_str).filter(|b| !b.is_empty()).map(str::to_owned),
                submitted: field(&definition, "publishingState").eq_ignore_ascii_case("submitted"),
            })
        })
        .collect())
}

/// The copies that belong to an agent other than the published one: a Teams
/// app none of whose versions is the published version, answers as the
/// published agent (`identity`) or carries its id (`key`, see
/// [`Blueprint::agent_key`]).
pub fn older_copies(copies: &[TeamsCopy], identity: &str, version: &str, key: Option<&str>) -> Vec<TeamsCopy> {
    let current = |c: &TeamsCopy| {
        c.version == version
            || (!identity.is_empty() && c.bot.as_deref() == Some(identity))
            || key.is_some_and(|k| c.external.to_ascii_lowercase().starts_with(k))
    };
    copies.iter().filter(|c| !copies.iter().any(|other| other.app == c.app && current(other))).cloned().collect()
}

fn versions(copies: &[&TeamsCopy]) -> String {
    copies.iter().map(|c| c.version.as_str()).collect::<Vec<_>>().join(", ")
}

/// The Teams apps among `copies`, each with its versions, in the order listed.
fn apps(copies: &[TeamsCopy]) -> Vec<(String, Vec<&TeamsCopy>)> {
    let mut apps: Vec<(String, Vec<&TeamsCopy>)> = vec![];
    for copy in copies {
        match apps.iter_mut().find(|(app, _)| *app == copy.app) {
            Some((_, versions)) => versions.push(copy),
            None => apps.push((copy.app.clone(), vec![copy])),
        }
    }
    apps
}

/// How a Teams app of the lab is named in results.
pub fn teams_label(lab_id: &str, copies: &[&TeamsCopy]) -> String {
    let name = published_name(lab_id);
    if copies.len() == 1 {
        format!("Teams app '{name}' (app version {})", copies[0].version)
    } else {
        format!("Teams app '{name}' (app versions {})", versions(copies))
    }
}

pub fn blueprint_label(blueprint: &Blueprint) -> String {
    format!("Entra agent blueprint {}", blueprint.name)
}

/// The Entra agent blueprints whose name starts with `prefix`.
async fn blueprints(api: &dyn Api, prefix: &str) -> Result<Vec<Blueprint>, ApiError> {
    let all = api.list(&format!("{GRAPH}/v1.0/applications/microsoft.graph.agentIdentityBlueprint?$select=id,appId,displayName")).await?;
    let prefix = prefix.to_ascii_lowercase();
    Ok(all
        .iter()
        .map(|b| Blueprint { id: field(b, "id"), app_id: field(b, "appId"), name: field(b, "displayName") })
        .filter(|b| b.name.to_ascii_lowercase().starts_with(&prefix))
        .collect())
}

/// Every blueprint Foundry makes for the lab starts with this.
fn lab_prefix(lab_id: &str, tenant_id: &str) -> String {
    format!("{}-{}-", account_name(lab_id, tenant_id), project_name(lab_id))
}

/// Every blueprint of the lab's agents (not its project's) starts with this:
/// the usual agent name starts every name the lab's agent can move to.
fn agent_prefix(lab_id: &str, tenant_id: &str) -> String {
    format!("{}{}-", lab_prefix(lab_id, tenant_id), agent_name(lab_id))
}

/// The blueprint an agent identity belongs to.
async fn blueprint_of(api: &dyn Api, identity: &str) -> Option<String> {
    let agent = api.get_opt(&format!("{GRAPH}/v1.0/servicePrincipals/{identity}/microsoft.graph.agentIdentity?$select=id,agentIdentityBlueprintId")).await.or_noted("", "", r"which blueprint an agent identity belongs to; it is looked for by name").flatten()?;
    Some(field(&agent, "agentIdentityBlueprintId")).filter(|b| !b.is_empty())
}

/// What the agents a lab had before its published one left behind.
#[derive(Clone, Debug, Default)]
pub struct Leftovers {
    /// Their Teams copies.
    pub copies: Vec<TeamsCopy>,
    /// Their blueprints.
    pub blueprints: Vec<Blueprint>,
    /// The published agent's own blueprint, when Entra lists it.
    pub current: Option<Blueprint>,
}

impl Leftovers {
    pub fn is_empty(&self) -> bool {
        self.copies.is_empty() && self.blueprints.is_empty()
    }

    /// The app deletes them only once it knows the published agent's own
    /// blueprint, so its Teams app is told apart by its id as well.
    pub fn deletable(&self) -> bool {
        !self.is_empty() && self.current.as_ref().and_then(Blueprint::agent_key).is_some()
    }

    /// Stands for this set, to tell whether Hydrate already tried it.
    pub fn signature(&self) -> String {
        self.ids().join(",")
    }

    /// Its Teams apps, then its blueprints, each sorted.
    fn ids(&self) -> Vec<&str> {
        let mut ids: Vec<&str> = self.copies.iter().map(|c| c.app.as_str()).collect();
        ids.sort_unstable();
        ids.dedup();
        let mut blueprints: Vec<&str> = self.blueprints.iter().map(|b| b.id.as_str()).collect();
        blueprints.sort_unstable();
        ids.extend(blueprints);
        ids
    }

    /// What deleting them changes, for the plan.
    pub fn changes(&self, lab_id: &str) -> Vec<String> {
        let mut changes: Vec<String> = apps(&self.copies)
            .iter()
            .map(|(_, copies)| format!("Delete {}: a copy for an agent this lab had before, which never answers", teams_label(lab_id, copies)))
            .collect();
        changes.extend(self.blueprints.iter().map(|b| format!("Delete {} of an agent this lab had before, with its agent identity", blueprint_label(b))));
        changes
    }
}

/// What the agents before the published one (whose identity is `identity`
/// and app version `version`) left behind. Empty when it cannot be read.
pub async fn leftovers(api: &dyn Api, lab_id: &str, tenant_id: &str, identity: &str, version: &str) -> Leftovers {
    let copies = teams_copies(api, lab_id).await.unwrap_or_default();
    let mut left = Leftovers::default();
    if !identity.is_empty() {
        if let Some(current) = blueprint_of(api, identity).await {
            let mine = blueprints(api, &agent_prefix(lab_id, tenant_id)).await.unwrap_or_default();
            // Entra not listing the agent's own one yet: none is told apart.
            if let Some(own) = mine.iter().find(|b| b.is(&current)).cloned() {
                left.blueprints = mine.into_iter().filter(|b| !b.is(&current)).collect();
                left.current = Some(own);
            }
        }
    }
    let key = left.current.as_ref().and_then(Blueprint::agent_key);
    left.copies = older_copies(&copies, identity, version, key.as_deref());
    left
}

/// Microsoft's Teams service can list an app it cannot delete: it finds no
/// tenant on the app's entry and refuses the delete (403) with this text.
/// Not a missing permission or role, so the app says so.
fn orphaned(error: &ApiError) -> bool {
    matches!(error, ApiError::Permission(m) if m.contains("tenant id does not match"))
}

/// Deletes one Teams app of the lab. Microsoft takes back an app only sent
/// for approval by its version, and a published app as a whole.
async fn delete_teams_app(api: &dyn Api, app: &str, copies: &[&TeamsCopy]) -> Result<(), ApiError> {
    let url = format!("{GRAPH}/v1.0/appCatalogs/teamsApps/{app}");
    let by_version = || async {
        let ids: Vec<&str> = copies.iter().map(|c| c.definition.as_str()).filter(|d| !d.is_empty()).collect();
        if ids.is_empty() {
            return Err(ApiError::Failed("Microsoft listed no version id for it".into()));
        }
        for id in ids {
            api.delete(&format!("{url}/appDefinitions/{id}")).await?;
        }
        Ok::<(), ApiError>(())
    };
    let first = if copies.iter().all(|c| c.submitted) { by_version().await } else { api.delete(&url).await };
    match first {
        Err(e) if !matches!(e, ApiError::Permission(_)) || orphaned(&e) => {
            let second = if copies.iter().all(|c| c.submitted) { api.delete(&url).await } else { by_version().await };
            second.map_err(|_| e)
        }
        other => other,
    }
}

async fn delete_blueprint(api: &dyn Api, blueprint: &Blueprint) -> Result<(), ApiError> {
    api.delete(&format!("{GRAPH}/v1.0/applications/{}/microsoft.graph.agentIdentityBlueprint", blueprint.id)).await
}

/// What a delete pass did: what it deleted, and what it could not with why.
#[derive(Debug, Default)]
pub struct Deleted {
    pub removed: Vec<String>,
    pub failed: Vec<(String, String, &'static str)>,
    /// Lists Microsoft did not give, and deletes it did not do, this time:
    /// what, and its answer.
    pub unread: Vec<(String, String)>,
    /// Microsoft refused one for lack of a permission or role.
    pub refused: bool,
    /// When Microsoft refused a Teams copy: whether the lab app's token had
    /// [`TEAMS_DELETE_SCOPE`] then (`None`: it could not be told), which says
    /// whose the refusal was, the lab app's or your account's.
    pub teams_scope: Option<bool>,
    /// Microsoft refused a Teams copy and the token may have lacked the permission.
    pub unscoped: bool,
    /// Microsoft's Teams service could not delete a copy it lists (see [`orphaned`]).
    pub orphaned: bool,
}

/// Why a delete did not happen, and where to do it by hand. `hydrate`: in
/// Hydrate, which tries again after Set up this tenant again (see
/// [`TIDY_KEY`]); Dehydrate does not come back to it.
/// `scoped`: whether the lab app's token had [`TEAMS_DELETE_SCOPE`] when
/// Microsoft refused a Teams copy.
/// `teams`: for a Teams copy, its app versions. The lab's apps share one
/// name, so the way by hand always names the version: a delete by name alone
/// could take the agent in use.
fn could_not(lab_id: &str, error: &ApiError, teams: Option<&str>, scoped: Option<bool>, hydrate: bool) -> String {
    let name = published_name(lab_id);
    let by_hand = match teams {
        Some(version) => format!("delete it in the Teams admin center: Teams apps > Manage apps > '{name}', the one whose app version is {version} (check it: the lab's apps share that name) > Actions > Delete"),
        None => "delete it in the Entra admin center: Entra ID > Agents > Agent blueprints".to_owned(),
    };
    let teams = teams.is_some();
    match error {
        _ if teams && orphaned(error) => "Microsoft's Teams service could not delete it: it reports that the app's tenant does not match yours, though Teams lists it in your organization. No permission or role changes that, and the Teams admin center does not open an app with this fault (the app it lists under the same name is the agent in use). Leave it: it never answers and costs nothing.".to_owned(),
        ApiError::Permission(_) if !teams => format!("Microsoft refused to delete it: that needs a Global Administrator, Agent ID Administrator or Cloud Application Administrator role on your account. So {by_hand}."),
        // The lab app has the permission: setting the tenant up again changes nothing.
        ApiError::Permission(_) if scoped == Some(true) => format!(
            "Microsoft refused to delete it, though the lab app has the {TEAMS_DELETE_SCOPE} permission: that needs a Global Administrator or Teams Administrator role on your account. So {by_hand}."
        ),
        ApiError::Permission(_) if hydrate => format!(
            "Microsoft refused to delete it: that needs the lab app's {TEAMS_DELETE_SCOPE} permission and a Global Administrator or Teams Administrator role. On Connect, choose Set up this tenant again as a Global Administrator, then Continue hydrating; or {by_hand}."
        ),
        ApiError::Permission(_) => format!(
            "Microsoft refused to delete it: that needs the lab app's {TEAMS_DELETE_SCOPE} permission and a Global Administrator or Teams Administrator role. So {by_hand}. With Set up this tenant again on Connect, the app deletes these itself from then on."
        ),
        other => format!("Microsoft did not delete it ({}); {by_hand}.", super::errors::readable_message(&other.to_string()).trim_end_matches('.')),
    }
}

/// Deletes these blueprints, then these Teams copies.
async fn delete(api: &dyn Api, lab_id: &str, blueprints: &[Blueprint], copies: &[TeamsCopy], hydrate: bool) -> Deleted {
    let mut done = Deleted::default();
    for blueprint in blueprints {
        match delete_blueprint(api, blueprint).await {
            Ok(()) => done.removed.push(blueprint_label(blueprint)),
            Err(e) if !hydrate && !e.definitely_refused() => done.unread.push((blueprint_label(blueprint), e.to_string())),
            Err(e) => {
                done.refused |= matches!(e, ApiError::Permission(_));
                done.failed.push((blueprint_label(blueprint), could_not(lab_id, &e, None, None, hydrate), BLUEPRINTS_URL));
            }
        }
    }
    let mut teams_failed = Vec::new();
    for (app, versions) in apps(copies) {
        match delete_teams_app(api, &app, &versions).await {
            Ok(()) => done.removed.push(teams_label(lab_id, &versions)),
            Err(e) => teams_failed.push((teams_label(lab_id, &versions), self::versions(&versions), e)),
        }
    }
    if teams_failed.iter().any(|(_, _, e)| matches!(e, ApiError::Permission(_)) && !orphaned(e)) {
        // Asked after the deletes: a refused call already tried a fresh token.
        done.teams_scope = api.has_scope(TEAMS_DELETE_SCOPE).await;
        done.refused = true;
        done.unscoped = done.teams_scope != Some(true);
    }
    done.orphaned = teams_failed.iter().any(|(_, _, e)| orphaned(e));
    for (label, version, e) in teams_failed {
        // A cleanup is run again for what may work the next time.
        if !hydrate && !e.definitely_refused() && !orphaned(&e) {
            done.unread.push((label, e.to_string()));
            continue;
        }
        let why = could_not(lab_id, &e, Some(&version), done.teams_scope, hydrate);
        done.failed.push((label, why, TEAMS_APPS_URL));
    }
    done
}

/// Hydrate, after a publish: deletes what the agents before the published
/// one left, and says so with the agent's blueprint; or, when the app cannot
/// tell them apart for sure, names them (see [`note`]). Never fails the
/// step: the published agent works either way.
pub async fn tidy(ctx: &StepCtx<'_>, left: &Leftovers, version: &str) -> Result<String, String> {
    let lab_id = &ctx.lab.lab_id;
    if !left.deletable() {
        return Ok(note(lab_id, left, version, None));
    }
    let last = ctx.output(TIDY_KEY)?.as_deref().and_then(Attempt::parse).filter(|a| a.covers(left));
    let done = delete(ctx.api, lab_id, &left.blueprints, &left.copies, true).await;
    let outcome = if done.failed.is_empty() {
        "deleted"
    } else if done.unscoped {
        "refused"
    } else if done.refused {
        "denied"
    } else if done.orphaned {
        "orphaned"
    } else {
        "failed"
    };
    // A set that did not go before: this was its try again.
    let again = outcome != "deleted" && last.is_some_and(|a| a.how != "deleted");
    ctx.set_output(TIDY_KEY, &format!("{outcome}{}|{}|{}", if again { "-again" } else { "" }, left.signature(), today()))?;
    let mut note: Vec<String> = own(left).into_iter().collect();
    if !done.removed.is_empty() {
        note.push(format!("Deleted what agents this lab had before left behind: {}.", done.removed.join("; ")));
    }
    for (label, why, _) in &done.failed {
        note.push(format!("Could not delete {label}: {why}"));
    }
    Ok(note.join(" "))
}

/// Which blueprint is the published agent's, so it is easy to find.
fn own(left: &Leftovers) -> Option<String> {
    left.current.as_ref().map(|own| format!("Its Entra agent blueprint is {}.", own.name))
}

/// Whether Hydrate already tried to delete everything in this set, and how
/// it went. What is left after a delete that went partly through, or what
/// Microsoft still lists for a while after a delete, is part of the set it
/// tried, so it counts as tried too. Teams copies refused while the lab app's
/// token lacked [`TEAMS_DELETE_SCOPE`] count as not tried once it has it.
pub async fn tried(ctx: &StepCtx<'_>, left: &Leftovers) -> Result<Option<String>, String> {
    let Some(last) = ctx.output(TIDY_KEY)?.as_deref().and_then(Attempt::parse).filter(|a| a.covers(left)) else {
        return Ok(None);
    };
    // Once only: a token that cannot be read the same way twice must not
    // keep the step listed.
    if last.how == "refused" && !last.again && !left.copies.is_empty() && ctx.api.has_scope(TEAMS_DELETE_SCOPE).await == Some(true) {
        return Ok(None);
    }
    // Once more on a later day after Microsoft's own trouble, which often
    // passes. Never more, and never for a refusal or a copy Teams cannot
    // delete: those stay as they are, so the plan does not list them again.
    if last.how == "failed" && !last.again && last.day.as_deref().is_none_or(|day| day < today().as_str()) {
        return Ok(None);
    }
    Ok(Some(last.how))
}

/// A saved try (see [`TIDY_KEY`]).
struct Attempt {
    how: String,
    /// It was the try again of a set that did not go.
    again: bool,
    ids: Vec<String>,
    /// None in a record from before the day was kept.
    day: Option<String>,
}

impl Attempt {
    fn parse(saved: &str) -> Option<Self> {
        let mut parts = saved.split('|');
        let how = parts.next()?;
        let ids = parts.next()?.split(',').map(str::to_owned).collect();
        let day = parts.next().map(str::to_owned);
        let (how, again) = match how.strip_suffix("-again") {
            Some(how) => (how, true),
            None => (how, false),
        };
        Some(Self { how: how.to_owned(), again, ids, day })
    }

    /// This try covered everything in the set.
    fn covers(&self, left: &Leftovers) -> bool {
        left.ids().iter().all(|id| self.ids.iter().any(|t| t == id))
    }
}

fn today() -> String {
    chrono::Utc::now().format("%Y-%m-%d").to_string()
}

/// What the publish step says about the lab's agent beyond its own result:
/// its blueprint, and what earlier agents left that is still listed
/// (`tried`: how Hydrate's delete of exactly these went). Empty when there
/// is nothing to say.
pub fn note(lab_id: &str, left: &Leftovers, version: &str, tried: Option<&str>) -> String {
    let name = published_name(lab_id);
    let mut note: Vec<String> = own(left).into_iter().collect();
    let older = apps(&left.copies);
    // Microsoft could not delete them and the admin center does not open
    // them: no way by hand to give (see the last part of the note).
    let orphans = tried == Some("orphaned");
    if let [(_, one)] = older.as_slice() {
        note.push(if orphans {
            format!("Teams also lists an older copy of '{name}' (app version {}), made for an agent this lab had before. It never answers.", versions(one))
        } else {
            format!("Teams also lists an older copy of '{name}' (app version {}), made for an agent this lab had before. It never answers: delete it in the Teams admin center, Teams apps > Manage apps > '{name}', the one whose app version is {} (not {version}: that is the agent in use, with the same name) > Actions > Delete.", versions(one), versions(one))
        });
    } else if !older.is_empty() {
        let all: Vec<&TeamsCopy> = older.iter().flat_map(|(_, v)| v.iter().copied()).collect();
        note.push(if orphans {
            format!("Teams also lists {} older copies of '{name}' (app versions {}), made for agents this lab had before. They never answer.", older.len(), versions(&all))
        } else {
            format!(
                "Teams also lists {} older copies of '{name}' (app versions {}), made for agents this lab had before. They never answer: delete them in the Teams admin center, Teams apps > Manage apps > '{name}', each one whose app version is one of those (not {version}: that is the agent in use, with the same name) > Actions > Delete.",
                older.len(),
                versions(&all)
            )
        });
    }
    if !older.is_empty() {
        note.push(format!("In Teams, use version {version}: Teams can list it hours after Microsoft 365 Copilot does. A Teams chat with an older copy never answers: remove that copy under Apps > Manage your apps."));
    }
    for waiting in left.copies.iter().filter(|c| c.submitted) {
        note.push(format!("Do not approve version {} in the Teams admin center: it is one of the older copies.", waiting.version));
    }
    if let [one] = left.blueprints.as_slice() {
        note.push(format!("Entra also keeps the agent blueprint {} of an agent this lab had before. It costs nothing; to remove it, delete it in the Entra admin center under Entra ID > Agents > Agent blueprints.", one.name));
    } else if !left.blueprints.is_empty() {
        note.push(format!(
            "Entra also keeps {} agent blueprints of agents this lab had before ({}). They cost nothing; to remove them, delete them in the Entra admin center under Entra ID > Agents > Agent blueprints.",
            left.blueprints.len(),
            left.blueprints.iter().map(|b| b.name.as_str()).collect::<Vec<_>>().join(", ")
        ));
    }
    if !left.is_empty() {
        match tried {
            Some("deleted") => note.push("Hydrate deleted these already; Microsoft can keep listing them for a while.".into()),
            Some("refused") => {
                if !left.copies.is_empty() {
                    note.push(format!(
                        "Hydrate could not delete the Teams copies: that needs the lab app's {TEAMS_DELETE_SCOPE} permission. On Connect, choose Set up this tenant again as a Global Administrator, then Continue hydrating, and the app deletes them."
                    ));
                }
                if !left.blueprints.is_empty() {
                    note.push("Hydrate could not delete the agent blueprints: that needs a Global Administrator, Agent ID Administrator or Cloud Application Administrator role on your account.".into());
                }
            }
            Some("orphaned") => note.push(
                "Microsoft's Teams service could not delete the older copies Hydrate tried last: it reports that their tenant does not match yours. No permission or role changes that, and the Teams admin center does not open an app with this fault (the app it lists under the same name is the agent in use). Leave them: they never answer and cost nothing.".into(),
            ),
            Some("denied") => {
                if !left.copies.is_empty() {
                    note.push(format!("Hydrate could not delete the Teams copies, though the lab app has the {TEAMS_DELETE_SCOPE} permission: that needs a Global Administrator or Teams Administrator role on your account."));
                }
                if !left.blueprints.is_empty() {
                    note.push("Hydrate could not delete the agent blueprints: that needs a Global Administrator, Agent ID Administrator or Cloud Application Administrator role on your account.".into());
                }
            }
            _ => {}
        }
    }
    note.join(" ")
}

/// Dehydrate, once the lab's agent is deleted (with its Foundry resource or
/// resource group): deletes every Teams copy and blueprint the lab's name
/// is on, then checks that the agent's identity went with its blueprint.
pub async fn delete_after_agent(api: &dyn Api, lab_id: &str, tenant_id: &str, identity: Option<&str>, agent: &str) -> Deleted {
    let mut done = Deleted::default();
    let blueprint = match identity {
        Some(id) => match api.get_opt(&format!("{GRAPH}/v1.0/servicePrincipals/{id}/microsoft.graph.agentIdentity?$select=id,agentIdentityBlueprintId")).await {
            Ok(found) => found.map(|a| field(&a, "agentIdentityBlueprintId")),
            // Whether the identity went with its blueprint cannot be said then.
            Err(e) => {
                done.unread.push((format!("Entra agent identity of {agent}"), e.to_string()));
                None
            }
        },
        None => None,
    };
    let copies = match teams_copies(api, lab_id).await {
        Ok(copies) => copies,
        // Refused, the next try is refused too: where to look yourself.
        // Anything else can be read later.
        Err(e) if !e.definitely_refused() => {
            done.unread.push((format!("Teams app '{}'", published_name(lab_id)), e.to_string()));
            vec![]
        }
        Err(e) => {
            done.failed.push((
                format!("Teams app '{}'", published_name(lab_id)),
                format!("Could not check whether Teams still lists the lab's agent ({}). Look in the Teams admin center: Teams apps > Manage apps > '{}'; delete any copy listed there.", super::errors::readable_message(&e.to_string()).trim_end_matches('.'), published_name(lab_id)),
                TEAMS_APPS_URL,
            ));
            vec![]
        }
    };
    let found = match blueprints(api, &lab_prefix(lab_id, tenant_id)).await {
        Ok(found) => found,
        Err(e) if !e.definitely_refused() => {
            done.unread.push((format!("Entra agent blueprints of lab {lab_id}"), e.to_string()));
            vec![]
        }
        Err(e) => {
            done.failed.push((
                format!("Entra agent blueprints of lab {lab_id}"),
                format!("Could not check whether Entra still lists the lab's agent blueprints ({}). Look in Entra ID > Agents > Agent blueprints; delete any whose name starts with {}.", super::errors::readable_message(&e.to_string()).trim_end_matches('.'), lab_prefix(lab_id, tenant_id)),
                BLUEPRINTS_URL,
            ));
            vec![]
        }
    };
    let deleted = delete(api, lab_id, &found, &copies, false).await;
    let blueprint_deleted = blueprint.as_deref().filter(|b| !b.is_empty()).is_some_and(|b| found.iter().any(|f| f.is(b) && deleted.removed.contains(&blueprint_label(f))));
    done.removed.extend(deleted.removed);
    done.failed.extend(deleted.failed);
    done.unread.extend(deleted.unread);
    done.refused |= deleted.refused;
    // The identity: deleted with its blueprint, or listed still.
    if let (Some(id), Some(_)) = (identity, &blueprint) {
        if let Ok(Some(_)) = api.get_opt(&format!("{GRAPH}/v1.0/servicePrincipals/{id}?$select=id")).await {
            let reason = if blueprint_deleted {
                "Entra deletes it with its agent blueprint, which Dehydrate deleted; that can take a few minutes. It costs nothing.".to_owned()
            } else {
                "The agent is deleted but its Entra agent identity is still listed. It costs nothing. Entra deletes it with its agent blueprint: delete that in Entra ID > Agents > Agent blueprints (the admin center cannot delete an agent identity itself).".to_owned()
            };
            done.failed.push((format!("Entra agent identity of {agent}"), reason, if blueprint_deleted { IDENTITIES_URL } else { BLUEPRINTS_URL }));
        }
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    fn copy(app: &str, external: &str, version: &str, bot: Option<&str>) -> TeamsCopy {
        TeamsCopy { app: app.into(), external: external.into(), definition: format!("d-{version}"), version: version.into(), bot: bot.map(str::to_owned), submitted: bot.is_none() }
    }

    #[test]
    fn a_copy_is_current_by_its_version_its_agent_or_its_id_and_the_rest_of_its_app_with_it() {
        let copies = [
            copy("old", "002ce765", "1.20261218.83337", Some("bot-old")),
            copy("old", "002ce765", "1.20261218.234755", None),
            copy("now", "f6f74c83", "1.20261219.60803", None),
            copy("same-agent", "aaaa1111", "1.20261219.1", Some("agent-now")),
            // The published agent's app, with only a version that waits for
            // approval listed yet: its id tells it apart.
            copy("listed-late", "F6F74C83", "1.20261219.2", None),
        ];
        let older = older_copies(&copies, "agent-now", "1.20261219.60803", Some("f6f74"));
        assert_eq!(older.iter().map(|c| c.version.as_str()).collect::<Vec<_>>(), ["1.20261218.83337", "1.20261218.234755"]);
        // Without the agent's id, an app with only a waiting version is not told apart.
        assert_eq!(older_copies(&copies, "agent-now", "1.20261219.60803", None).len(), 3);
        // No identity known: the version alone tells the current one.
        assert_eq!(older_copies(&copies, "", "1.20261219.60803", None).len(), 4);
    }

    #[test]
    fn the_agent_key_is_the_last_part_of_an_agent_blueprint_name() {
        let b = |name: &str| Blueprint { id: "x".into(), app_id: "x".into(), name: name.into() };
        assert_eq!(b("aif-e7lab-ccb502-lab-ccb502-e7lab-ccb502-helpdesk-f6f74-AgentIdentityBlueprint").agent_key().as_deref(), Some("f6f74"));
        assert_eq!(b("aif-e7lab-abc123-lab-abc123-e7lab-abc123-helpdesk-2612181857-002CE-AgentIdentityBlueprint").agent_key().as_deref(), Some("002ce"));
        assert_eq!(b("aif-e7lab-abc123-lab-abc123-e7lab-abc123-helpdesk-AgentIdentityBlueprint").agent_key(), None);
        assert_eq!(b("something else").agent_key(), None);
    }

    #[test]
    fn a_set_is_known_by_its_apps_and_blueprints_in_any_order() {
        let bp = |id: &str| Blueprint { id: id.into(), app_id: id.into(), name: id.into() };
        let one = Leftovers { copies: vec![copy("b", "", "1", None), copy("a", "", "2", None), copy("a", "", "3", None)], blueprints: vec![bp("y"), bp("x")], current: None };
        let two = Leftovers { copies: vec![copy("a", "", "3", None), copy("b", "", "1", None)], blueprints: vec![bp("x"), bp("y")], current: None };
        assert_eq!(one.signature(), "a,b,x,y");
        assert_eq!(one.signature(), two.signature());
        assert!(!one.deletable(), "not without the published agent's own blueprint");
    }
}
