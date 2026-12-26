//! Tenant setup in the app itself: the Microsoft Graph calls that
//! templates/bootstrap.ps1 makes, sent with the admin's own sign-in. No
//! PowerShell is needed on any computer, so a PowerShell policy, a missing
//! PowerShell 7 or a standard Mac account cannot stop it. The script stays for
//! people who set a tenant up by hand; both follow the same rules, and a test
//! keeps their wording in step.

use crate::api::{Api, ApiError, Audience, HttpApi, TokenSource, GRAPH};
use crate::bootstrap::BootstrapResult;
use async_trait::async_trait;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

/// Marks the registration tenant setup made.
pub const TAG: &str = "me7-lab-hydrator";
/// The mark before 1.0.62. Setup reuses such a registration and gives it
/// today's name and mark.
const EARLIER_TAG: &str = "e7-lab-hydrator";
const GRAPH_APP: &str = "00000003-0000-0000-c000-000000000000";
const ARM_APP: &str = "797f4846-ba00-4fd7-ba43-dac1f8f63013";
const FOUNDRY_APP: &str = "18a66f5f-dbdf-4c17-9dd7-1634712a9cbe";
const EXCHANGE_APP: &str = "00000002-0000-0ff1-ce00-000000000000";
/// "EASM API", the Microsoft Defender EASM data plane (https://easm.defender.microsoft.com).
const EASM_APP: &str = "b7faa489-a4c8-4b39-bb0c-842c3de2de6a";
/// What the lab's EASM steps do on the data plane: read the workspace, set
/// up and run the discovery group, read and dismiss assets, read the tasks
/// a dismissal makes. bootstrap.ps1 keeps the same list.
pub(crate) const EASM_SCOPES: [&str; 5] = ["Workspace.Read.All", "DiscoveryGroup.ReadWrite.All", "DiscoveryRun.ReadWrite.All", "AssetResource.ReadWrite.All", "Task.Read.All"];
/// "Security Copilot API", which Perception's MCP server takes tokens for.
const PERCEPTION_APP: &str = "bb3d68c2-d09e-4455-94a0-e323996dbaa3";
/// Starts Perception's pen tests, as you.
const PERCEPTION_OPERATE: &str = "Perception.Operate.All";
const APP_SELECT: &str = "id,appId,displayName,createdDateTime,tags,passwordCredentials,keyCredentials,publicClient,web,spa";

/// The admin's setup token, for Microsoft Graph only.
struct SetupToken(String);

#[async_trait]
impl TokenSource for SetupToken {
    async fn token(&self, audience: Audience) -> Result<String, ApiError> {
        match audience {
            Audience::Graph => Ok(self.0.clone()),
            _ => Err(ApiError::Failed("Tenant setup only calls Microsoft Graph.".into())),
        }
    }
}

/// Who signed in, from the token's own claims (no Graph call needed).
#[derive(Clone, Debug, Default)]
pub struct Admin {
    pub id: String,
    pub upn: String,
    pub tenant_id: String,
}

impl Admin {
    pub fn from_token(token: &str) -> Self {
        let claim = |c: &str| crate::auth::token_claim(token, c).unwrap_or_default();
        let upn = crate::auth::token_claim(token, "upn").or_else(|| crate::auth::token_claim(token, "preferred_username")).unwrap_or_default();
        Self { id: claim("oid"), upn, tenant_id: claim("tid") }
    }
}

/// Sets the tenant up (or, with `remove_app_id`, removes the lab's app
/// registration) with the admin's Graph token. `keep`: the client IDs other
/// labs saved on this computer use; removal leaves those registrations in
/// place. `progress` gets the same step lines the script writes.
pub async fn run<F>(token: String, graph_scopes: &[&str], remove_app_id: Option<&str>, known_app_id: Option<&str>, keep: &[String], progress: &mut F) -> Result<BootstrapResult, String>
where
    F: FnMut(String) + Send,
{
    let admin = Admin::from_token(&token);
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(120))
        .user_agent(concat!("ME7LabHydrator/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|_| "Could not start a secure connection for tenant setup.".to_string())?;
    let api = HttpApi::new(client, Arc::new(SetupToken(token)), "");
    let pause = Duration::from_secs(3);
    match remove_app_id {
        Some(app_id) => remove(&api, &admin, app_id, keep, pause, progress).await,
        None => set_up(&api, &admin, graph_scopes, known_app_id.filter(|id| !id.is_empty()), pause, progress).await,
    }
    .map_err(|e| format!("Tenant setup failed: {e}"))
}

fn url(path: &str) -> String {
    format!("{GRAPH}/v1.0/{path}")
}

fn text(value: &Value, key: &str) -> String {
    value.get(key).and_then(Value::as_str).unwrap_or_default().to_owned()
}

fn array<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value.get(key).and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[])
}

/// The first of a list. An answer without its list is an error: taken for an
/// empty one, setup would make a second object.
fn first(page: Value) -> Result<Option<Value>, ApiError> {
    let list = page.get("value").and_then(Value::as_array).ok_or_else(|| ApiError::failed(crate::api::UNREADABLE_LIST))?;
    Ok(list.first().cloned())
}

async fn get_sp(api: &dyn Api, app_id: &str) -> Result<Option<Value>, ApiError> {
    first(api.get(&url(&format!("servicePrincipals?$filter=appId eq '{app_id}'&$select=id,appId,oauth2PermissionScopes"))).await?)
}

/// Adds a Microsoft service principal to the tenant. A new one may not be
/// readable at once, so the answer to the add is kept, and read again for up
/// to 30 seconds only if it lacks its permissions.
async fn add_sp(api: &dyn Api, app_id: &str, pause: Duration) -> Result<Value, ApiError> {
    let mut sp = api.call(crate::api::Method::Post, &url("servicePrincipals"), Some(json!({ "appId": app_id }))).await?;
    for _ in 0..10 {
        if !array(&sp, "oauth2PermissionScopes").is_empty() {
            break;
        }
        tokio::time::sleep(pause).await;
        if let Some(read) = get_sp(api, app_id).await? {
            sp = read;
        }
    }
    Ok(sp)
}

fn scope<'a>(sp: Option<&'a Value>, name: &str) -> Option<&'a Value> {
    sp.and_then(|sp| array(sp, "oauth2PermissionScopes").iter().find(|s| text(s, "value") == name))
}

async fn owner_ids(api: &dyn Api, object_id: &str) -> Result<Vec<String>, ApiError> {
    Ok(api.list(&url(&format!("applications/{object_id}/owners?$select=id"))).await?.iter().map(|o| text(o, "id")).collect())
}

/// Whether tenant setup made this app registration, by its mark.
fn is_ours(app: &Value) -> bool {
    array(app, "tags").iter().any(|t| matches!(t.as_str(), Some(TAG | EARLIER_TAG)))
}

/// Every app registration in the tenant with setup's mark.
async fn ours(api: &dyn Api) -> Result<Vec<Value>, ApiError> {
    api.list(&url(&format!("applications?$filter=tags/any(t:t eq '{TAG}') or tags/any(t:t eq '{EARLIER_TAG}')&$select={APP_SELECT}"))).await
}

/// Why an existing app registration may not be reused (empty: it may). The
/// tag is public: anyone who can register apps can carry it. So an app is
/// reused only when nobody but the signed-in admin owns it, it has no
/// secrets, certificates or federated credentials, and its only redirect is
/// the public-client http://localhost. One nobody owns can be changed only
/// by an administrator: tenant setup before 1.0.30 made them so (seen
/// 2026-12-18: eight such registrations in one tenant, one per setup).
/// Same rules as Select-LabApp in the script.
pub fn reuse_refusal(app: &Value, owners: &[String], federated: usize, me: &str) -> &'static str {
    if !is_ours(app) {
        return "tenant setup did not create it (it has no me7-lab-hydrator tag)";
    }
    if !owners.is_empty() && !owners.iter().any(|o| o == me) {
        return "you are not an owner";
    }
    if owners.iter().any(|o| o != me) {
        return "other accounts also own it";
    }
    if !array(app, "passwordCredentials").is_empty() || !array(app, "keyCredentials").is_empty() {
        return "it has secrets or certificates";
    }
    if federated > 0 {
        return "it has federated credentials";
    }
    let redirects = ["publicClient", "web", "spa"]
        .iter()
        .flat_map(|k| app.get(*k).map(|v| array(v, "redirectUris")).unwrap_or(&[]))
        .filter_map(Value::as_str)
        .filter(|r| !r.is_empty());
    if redirects.into_iter().any(|r| r != "http://localhost") {
        return "it has other redirect addresses";
    }
    ""
}

/// Makes you the owner of the lab's registration, so the next setup reuses
/// it and Remove the tenant setup may delete it. Microsoft does not do it for
/// an app made through Graph. Best effort: setup goes on without it.
async fn claim<F>(api: &dyn Api, id: &str, me: &str, progress: &mut F)
where
    F: FnMut(String) + Send,
{
    let owned = async {
        if owner_ids(api, id).await?.iter().any(|o| o == me) {
            return Ok(());
        }
        api.call(crate::api::Method::Post, &url(&format!("applications/{id}/owners/$ref")), Some(json!({ "@odata.id": format!("https://graph.microsoft.com/v1.0/directoryObjects/{me}") }))).await.map(|_| ())
    }
    .await;
    if let Err(e) = owned {
        progress(format!("Could not make you the owner of the lab app registration ({e}). The next setup may make another one; Remove the tenant setup still removes this one."));
    }
}

async fn refusal_for(api: &dyn Api, app: &Value, me: &str) -> Result<&'static str, ApiError> {
    let id = text(app, "id");
    let owners = owner_ids(api, &id).await?;
    let federated = api.list(&url(&format!("applications/{id}/federatedIdentityCredentials"))).await?.len();
    Ok(reuse_refusal(app, &owners, federated, me))
}

/// Why a registration made by tenant setup belongs to someone else.
pub const OTHERS_SIGNED_IN: &str = "other accounts signed in with it";

/// Whether anyone but you consented to the registration: another admin's lab
/// signs in with it. Setup gives consent to the signed-in admin only, so a
/// grant for anyone else (or for the whole tenant) means it is in use.
async fn others_signed_in(api: &dyn Api, app: &Value, me: &str) -> Result<bool, ApiError> {
    Ok(consenters(api, app).await?.iter().any(|principal| principal != me))
}

/// Who consented to the registration: the principal of each of its grants
/// (empty for a grant made for the whole tenant). Nobody when it has no
/// service principal: nobody can have signed in with it.
async fn consenters(api: &dyn Api, app: &Value) -> Result<Vec<String>, ApiError> {
    let Some(sp) = get_sp(api, &text(app, "appId")).await? else {
        return Ok(vec![]);
    };
    let grants = api.list(&url(&format!("oauth2PermissionGrants?$filter=clientId eq '{}'&$select=principalId", text(&sp, "id")))).await?;
    Ok(grants.iter().map(|g| text(g, "principalId")).collect())
}

/// A tagged registration setup may reuse, with what decides between several.
struct Candidate {
    app: Value,
    /// You already consented to it: a computer of yours signs in with it.
    mine: bool,
}

/// The one to reuse among the registrations that passed the checks: one
/// you already consented to (another of your computers signs in with it)
/// before one you did not, then the newest, then the lowest client ID, so
/// every computer picks the same one whatever order Graph lists them in.
fn preferred(mut candidates: Vec<Candidate>) -> Option<Value> {
    candidates.sort_by(|a, b| {
        b.mine
            .cmp(&a.mine)
            .then_with(|| text(&b.app, "createdDateTime").cmp(&text(&a.app, "createdDateTime")))
            .then_with(|| text(&a.app, "appId").to_ascii_lowercase().cmp(&text(&b.app, "appId").to_ascii_lowercase()))
    });
    candidates.into_iter().next().map(|c| c.app)
}

/// How old a registration may be and still count as just made.
const JUST_MADE_SECS: i64 = 180;

/// Whether `created` (a registration's createdDateTime) is within a few
/// minutes of `now`, either way: this computer's clock may run behind
/// Microsoft's. A date that cannot be read says nothing.
fn made_just_now(created: &str, now: chrono::DateTime<chrono::Utc>) -> bool {
    chrono::DateTime::parse_from_rfc3339(created).is_ok_and(|made| (now - made.with_timezone(&chrono::Utc)).num_seconds().abs() <= JUST_MADE_SECS)
}

/// Why an earlier registration that tenant setup made may not be reused or
/// deleted (empty: it may): the reuse checks, then nobody else signs in with it.
async fn earlier_refusal(api: &dyn Api, app: &Value, me: &str) -> Result<&'static str, ApiError> {
    let why = refusal_for(api, app, me).await?;
    if !why.is_empty() {
        return Ok(why);
    }
    Ok(if others_signed_in(api, app, me).await? { OTHERS_SIGNED_IN } else { "" })
}

async fn remove<F>(api: &dyn Api, admin: &Admin, app_id: &str, keep: &[String], pause: Duration, progress: &mut F) -> Result<BootstrapResult, ApiError>
where
    F: FnMut(String) + Send,
{
    let app = first(api.get(&url(&format!("applications?$filter=appId eq '{app_id}'&$select=id,appId,displayName,tags"))).await?)?;
    let mut kept = String::new();
    let app = app.filter(is_ours);
    if let Some(app) = app.as_ref().filter(|_| keep.iter().any(|k| k.eq_ignore_ascii_case(app_id))) {
        // Setup reuses the tenant's registration, so another lab saved here
        // may sign in with it, with your consent: both stay.
        kept = format!("The app registration {} ({}) was left in place: another lab on this computer uses it.", text(app, "appId"), text(app, "displayName"));
        progress(kept.clone());
    } else if let Some(app) = app {
        let me = admin.id.as_str();
        let owners = owner_ids(api, &text(&app, "id")).await?;
        // Nobody owns one made by tenant setup before 1.0.30: it is this lab's.
        let why = if !owners.is_empty() && !owners.iter().any(|o| o == me) {
            "you are not an owner, so another admin set it up and may still use it"
        } else if owners.iter().any(|o| o != me) {
            "other accounts also own it"
        } else {
            ""
        };
        if !why.is_empty() {
            // Left for its other owners, but nothing of yours stays granted on it.
            let revoked = async {
                if let Some(sp) = get_sp(api, &text(&app, "appId")).await? {
                    let filter = format!("oauth2PermissionGrants?$filter=clientId eq '{}' and principalId eq '{me}'", text(&sp, "id"));
                    for grant in api.list(&url(&filter)).await? {
                        api.delete(&url(&format!("oauth2PermissionGrants/{}", text(&grant, "id")))).await?;
                    }
                }
                Ok::<_, ApiError>(())
            }
            .await;
            let revoked = match revoked {
                Ok(()) => "Your own consent to it was removed.".to_owned(),
                Err(e) => format!("Your own consent to it could not be removed ({e}): remove it under Enterprise applications > Permissions."),
            };
            kept = format!(
                "The app registration {} ({}) was left in place: {why}. {revoked} Delete it under App registrations in the Entra admin center once nobody uses it.",
                text(&app, "appId"),
                text(&app, "displayName")
            );
            progress(kept.clone());
        } else {
            progress("Deleting the lab app registration...".into());
            let id = text(&app, "id");
            api.delete(&url(&format!("applications/{id}"))).await?;
            tokio::time::sleep(pause + pause).await;
            // Also from the recycle bin, so the name is free again. Optional.
            let _ = api.delete(&url(&format!("directory/deletedItems/{id}"))).await;
        }
    }
    remove_earlier(api, &admin.id, app_id, keep, pause, progress).await;
    Ok(BootstrapResult { removed: true, tenant_id: admin.tenant_id.clone(), kept, ..Default::default() })
}

/// Setup before 1.0.30 made a new registration on every run, owned by
/// nobody. With the tenant setup going away, each other tagged registration
/// that setup could have reused, and that nobody else signs in with, goes
/// too; one another lab saved here uses, and any other, is left alone. Best
/// effort: what fails is said, and the removal goes on.
async fn remove_earlier<F>(api: &dyn Api, me: &str, app_id: &str, keep: &[String], pause: Duration, progress: &mut F)
where
    F: FnMut(String) + Send,
{
    if me.is_empty() {
        return;
    }
    let tagged = match ours(api).await {
        Ok(apps) => apps,
        Err(e) => return progress(format!("Could not look for earlier lab app registrations ({e}). Delete any named Microsoft ME7 Lab Hydrator or E7 Lab Hydrator under App registrations in the Entra admin center.")),
    };
    let mut deleted = Vec::new();
    let kept_here = |a: &Value| keep.iter().any(|k| k.eq_ignore_ascii_case(&text(a, "appId")));
    for app in tagged.iter().filter(|a| text(a, "appId") != app_id && !kept_here(a)) {
        match earlier_refusal(api, app, me).await {
            Ok("") => {}
            Ok(_) => continue,
            Err(e) => {
                progress(format!("Could not check whether the earlier lab app registration {} is still used ({e}), so it was left in place. If nobody uses it, delete it under App registrations in the Entra admin center.", text(app, "appId")));
                continue;
            }
        }
        let id = text(app, "id");
        match api.delete(&url(&format!("applications/{id}"))).await {
            Ok(_) => deleted.push(id),
            Err(e) => progress(format!("Could not delete the earlier lab app registration {} ({e}). Delete it under App registrations in the Entra admin center.", text(app, "appId"))),
        }
    }
    if deleted.is_empty() {
        return;
    }
    progress(format!("Deleted {} earlier lab app registration(s) that tenant setup made before.", deleted.len()));
    tokio::time::sleep(pause + pause).await;
    for id in deleted {
        let _ = api.delete(&url(&format!("directory/deletedItems/{id}"))).await;
    }
}

/// A Microsoft service whose permissions the lab app asks for.
struct Service {
    app: &'static str,
    /// Its service principal in the tenant.
    sp_id: String,
    /// The permissions the tenant offers (name and id).
    permissions: Vec<(String, String)>,
}

impl Service {
    /// The permissions of `sp` named in `names`; those the tenant does not offer are left out.
    fn of(app: &'static str, sp: &Value, names: &[&str]) -> Self {
        let permissions = names.iter().filter_map(|name| scope(Some(sp), name).map(|s| ((*name).to_owned(), text(s, "id")))).collect();
        Self { app, sp_id: text(sp, "id"), permissions }
    }

    /// What the app registration says it asks for.
    fn required_access(&self) -> Value {
        let access: Vec<Value> = self.permissions.iter().map(|(_, id)| json!({ "id": id, "type": "Scope" })).collect();
        json!({ "resourceAppId": self.app, "resourceAccess": access })
    }

    fn names(&self) -> Vec<&str> {
        self.permissions.iter().map(|(name, _)| name.as_str()).collect()
    }
}

/// Microsoft Graph with the permissions the lab needs, without those this
/// tenant does not offer yet.
fn graph_service<F: FnMut(String)>(sp: &Value, graph_scopes: &[&str], progress: &mut F) -> Result<Service, ApiError> {
    let mut wanted: Vec<&str> = Vec::new();
    for name in graph_scopes.iter().flat_map(|s| s.split_whitespace()) {
        if !wanted.contains(&name) {
            wanted.push(name);
        }
    }
    let service = Service::of(GRAPH_APP, sp, &wanted);
    let skipped: Vec<&str> = wanted.into_iter().filter(|name| !service.names().contains(name)).collect();
    if !skipped.is_empty() {
        progress(format!(
            "Skipped permissions this tenant does not offer yet: {}. The features that need them ask you to confirm by hand; choose Set up this tenant again once Microsoft offers them.",
            skipped.join(", ")
        ));
    }
    if service.permissions.is_empty() {
        let known = array(sp, "oauth2PermissionScopes").iter().filter(|s| !text(s, "value").is_empty()).count();
        return Err(ApiError::failed(format!("None of the requested Microsoft Graph permissions were found ({known} known in this tenant).")));
    }
    Ok(service)
}

/// The services some features need. The lab works without them, so one the
/// tenant does not have is said and left out.
async fn optional_services<F>(api: &dyn Api, pause: Duration, progress: &mut F) -> Result<Vec<Service>, ApiError>
where
    F: FnMut(String) + Send,
{
    let mut services = Vec::new();
    // Microsoft Foundry agents (data plane https://ai.azure.com), and
    // Microsoft Defender EASM's data plane, for the lab's EASM option: added
    // to the tenant when they are not there.
    let addable: [(&'static str, &str, &[&str], &str, &str); 2] = [
        (
            FOUNDRY_APP,
            "Microsoft Foundry",
            &["user_impersonation"],
            "Microsoft Foundry is not available in this tenant; skipping its permission.",
            "Microsoft Foundry was just added to this tenant and its permission cannot be read yet. Choose Set up this tenant again in a minute, so the lab can create its Foundry agent.",
        ),
        (
            EASM_APP,
            "Microsoft Defender EASM",
            &EASM_SCOPES,
            "Microsoft Defender EASM is not available in this tenant; skipping its permission.",
            "Microsoft Defender EASM was just added to this tenant and its permissions cannot be read yet. Choose Set up this tenant again in a minute, so the lab can run EASM discovery.",
        ),
    ];
    for (app, name, names, not_available, not_readable_yet) in addable {
        let sp = match get_sp(api, app).await? {
            Some(sp) => Ok(sp),
            None => add_sp(api, app, pause).await,
        };
        match sp.map(|sp| Service::of(app, &sp, names)) {
            Ok(service) if service.permissions.is_empty() => progress(not_readable_yet.into()),
            Ok(service) => services.push(service),
            // Microsoft knows no such application: its service is not offered here.
            Err(e) if matches!(e.status(), Some(400 | 404)) => progress(not_available.into()),
            Err(e) => progress(format!("Could not add the permissions for {name}: {} Choose Set up this tenant again to try once more.", crate::engine::closed(&e.to_string()))),
        }
    }
    // Perception's MCP server, to start pen tests from the app: the tenant
    // has its service principal once Perception was set up. Office 365
    // Exchange Online: read-only checks of the audit log and the Purview
    // DSPM policies. Neither can be added from here.
    let present: [(&'static str, &str, &str); 2] = [
        (PERCEPTION_APP, PERCEPTION_OPERATE, "Perception is not set up in this tenant yet; the app cannot start its pen tests. Choose Set up this tenant again after you set up Perception."),
        (EXCHANGE_APP, "Exchange.Manage", "Exchange Online is not available in this tenant; the app will ask you to confirm the Purview step instead."),
    ];
    for (app, name, not_available) in present {
        match get_sp(api, app).await?.map(|sp| Service::of(app, &sp, &[name])).filter(|s| !s.permissions.is_empty()) {
            Some(service) => services.push(service),
            None => progress(not_available.into()),
        }
    }
    Ok(services)
}

/// The registration this computer saved, when it may be reused: it may be
/// one the user entered by hand, which is never renamed, re-tagged or given
/// consent. Second: the registration itself, whether reused or not.
async fn saved_registration<F>(api: &dyn Api, me: &str, app_id: &str, progress: &mut F) -> Result<(Option<Value>, Option<Value>), ApiError>
where
    F: FnMut(String) + Send,
{
    let Some(app) = first(api.get(&url(&format!("applications?$filter=appId eq '{app_id}'&$select={APP_SELECT}"))).await?)? else {
        // Removed since, by Remove tenant setup on another computer or by hand.
        progress(format!("The app registration this computer had saved ({app_id}) is no longer in the tenant."));
        return Ok((None, None));
    };
    let why = refusal_for(api, &app, me).await?;
    if why.is_empty() {
        return Ok((Some(app.clone()), Some(app)));
    }
    let tagged = is_ours(&app);
    if tagged && why != "you are not an owner" {
        // The lab's own registration, changed since: a second one would
        // leave this one (and your consent to it) behind.
        return Err(ApiError::failed(format!(
            "The lab's app registration {} ({}) was changed after tenant setup made it: {why}. Undo that change under App registrations in the Entra admin center, or delete the registration there, then choose Set up this tenant again.",
            text(&app, "appId"),
            text(&app, "displayName")
        )));
    }
    progress(format!("Leaving the app registration {} ({}) unchanged: {why}. The lab uses its own app registration instead.", text(&app, "appId"), text(&app, "displayName")));
    Ok((None, Some(app)))
}

/// A registration tenant setup made before, on this computer or another,
/// that this lab may reuse. `not`: the saved one, looked at already.
async fn earlier_registration<F>(api: &dyn Api, me: &str, not: Option<&Value>, progress: &mut F) -> Result<Option<Value>, ApiError>
where
    F: FnMut(String) + Send,
{
    let mut passed: Vec<Candidate> = Vec::new();
    let mut refused: Vec<(String, String, &'static str)> = Vec::new();
    for candidate in ours(api).await? {
        if not.is_some_and(|k| text(k, "id") == text(&candidate, "id")) {
            continue;
        }
        // Another admin's lab may sign in with one nobody owns: that stays theirs.
        let mut why = refusal_for(api, &candidate, me).await?;
        let mut mine = false;
        if why.is_empty() {
            let consented = consenters(api, &candidate).await?;
            if consented.iter().any(|principal| principal != me) {
                why = OTHERS_SIGNED_IN;
            }
            mine = !consented.is_empty();
        }
        if why.is_empty() {
            passed.push(Candidate { app: candidate, mine });
        } else {
            refused.push((text(&candidate, "appId"), text(&candidate, "displayName"), why));
        }
    }
    let found = preferred(passed);
    for (app_id, name, why) in refused {
        if found.is_some() {
            progress(format!("Not reusing the app registration {app_id} ({name}): {why}."));
        } else {
            progress(format!("Not reusing the app registration {app_id} ({name}): {why}. A new one is created."));
        }
    }
    Ok(found)
}

/// The lab app's service principal, made when it is not there.
async fn lab_service_principal(api: &dyn Api, app_id: &str, pause: Duration) -> Result<Value, ApiError> {
    let mut posted = false;
    for _ in 0..10 {
        if let Some(sp) = get_sp(api, app_id).await? {
            return Ok(sp);
        }
        if !posted {
            // Right after the app is created, the directory may not know it yet.
            match api.call(crate::api::Method::Post, &url("servicePrincipals"), Some(json!({ "appId": app_id, "tags": [TAG] }))).await {
                Ok(_) => posted = true,
                Err(e) if e.to_string().contains("valid application object") => {}
                Err(e) => return Err(e),
            }
        }
        tokio::time::sleep(pause).await;
    }
    get_sp(api, app_id).await?.ok_or_else(|| ApiError::Failed("The service principal for the lab app did not appear. Run setup again.".into()))
}

async fn set_up<F>(api: &dyn Api, admin: &Admin, graph_scopes: &[&str], known_app_id: Option<&str>, pause: Duration, progress: &mut F) -> Result<BootstrapResult, ApiError>
where
    F: FnMut(String) + Send,
{
    if admin.id.is_empty() {
        return Err(ApiError::Failed("The sign-in did not say who you are. Sign in again with a work account of the lab tenant.".into()));
    }
    let me = admin.id.as_str();
    let graph_sp = get_sp(api, GRAPH_APP).await?.ok_or_else(|| ApiError::Failed("Could not read the Microsoft Graph service principal in this tenant.".into()))?;
    let arm_sp = match get_sp(api, ARM_APP).await? {
        Some(sp) => sp,
        None => {
            progress("Adding the Azure Service Management service principal to the tenant...".into());
            add_sp(api, ARM_APP, pause).await?
        }
    };
    let arm = Service::of(ARM_APP, &arm_sp, &["user_impersonation"]);
    if arm.permissions.is_empty() {
        return Err(ApiError::Failed("Could not find the Azure Service Management user_impersonation permission in this tenant.".into()));
    }
    let mut services = vec![graph_service(&graph_sp, graph_scopes, progress)?, arm];
    services.extend(optional_services(api, pause, progress).await?);

    let body = json!({
        "displayName": "Microsoft ME7 Lab Hydrator",
        "signInAudience": "AzureADMyOrg",
        // Off: the browser sign-in below is all the app uses. On, anybody
        // could start a device code sign-in in the app's name and talk an
        // administrator into finishing it.
        "isFallbackPublicClient": false,
        "tags": [TAG],
        "publicClient": { "redirectUris": ["http://localhost"] },
        "requiredResourceAccess": services.iter().map(Service::required_access).collect::<Vec<_>>(),
    });
    let (reusable, saved) = match known_app_id {
        Some(app_id) => saved_registration(api, me, app_id, progress).await?,
        None => (None, None),
    };
    // Whether this computer ends with a registration other than the one it had.
    let mut found_other = false;
    let existing = match reusable {
        Some(app) => Some(app),
        None => {
            let earlier = earlier_registration(api, me, saved.as_ref(), progress).await?;
            found_other = earlier.is_some();
            earlier
        }
    };
    let created = existing.is_none();
    // By the registration's age, not by who made it: an earlier run that
    // failed after making it, or another computer, leaves one just as new.
    let fresh = existing.as_ref().is_none_or(|app| made_just_now(&text(app, "createdDateTime"), chrono::Utc::now()));
    let app = match existing {
        Some(app) => {
            progress("Updating the existing lab app registration...".into());
            api.call(crate::api::Method::Patch, &url(&format!("applications/{}", text(&app, "id"))), Some(body)).await?;
            app
        }
        None => {
            progress("Creating the lab app registration...".into());
            api.call(crate::api::Method::Post, &url("applications"), Some(body)).await?
        }
    };
    let app_id = text(&app, "appId");
    if uuid::Uuid::parse_str(&app_id).is_err() {
        return Err(ApiError::Failed("Microsoft Graph did not return the new app registration's ID.".into()));
    }
    claim(api, &text(&app, "id"), me, &mut *progress).await;
    let sp_id = text(&lab_service_principal(api, &app_id, pause).await?, "id");

    progress(format!("Granting permissions to {} only...", if admin.upn.is_empty() { "you" } else { admin.upn.as_str() }));
    for service in &services {
        let mut names = service.names();
        if service.app == GRAPH_APP {
            // What every sign-in asks for besides.
            for name in ["offline_access", "openid", "profile"] {
                if scope(Some(&graph_sp), name).is_some() && !names.contains(&name) {
                    names.push(name);
                }
            }
        }
        set_grant(api, &sp_id, &service.sp_id, me, &names.join(" ")).await?;
    }

    // The tenant's name is only shown; without it the tenant ID from the sign-in does.
    let org = match api.get(&url("organization?$select=id,displayName")).await {
        Ok(page) => first(page).or_else(|e| if admin.tenant_id.is_empty() { Err(e) } else { Ok(None) })?,
        Err(e) if admin.tenant_id.is_empty() => return Err(e),
        Err(_) => None,
    };
    let (tenant_id, tenant_name) = match org {
        Some(org) => (text(&org, "id"), text(&org, "displayName")),
        None => (admin.tenant_id.clone(), String::new()),
    };
    // The last line says which happened, so a second computer's log shows
    // whether it shares the first one's registration.
    if created {
        progress(["Made a new sign-in app for the lab.".to_owned(), format!("Its client ID is {app_id}."), "On your other computers, choose Set up this tenant again once.".to_owned()].join(" "));
    } else if found_other {
        progress(["Found the lab's sign-in app in the tenant.".to_owned(), format!("This computer now uses it, client ID {app_id}.")].join(" "));
    }
    Ok(BootstrapResult { app_id, tenant_id, tenant_name, created, fresh, ..Default::default() })
}

/// Consent for the admin only (consentType Principal), never for the whole tenant.
async fn set_grant(api: &dyn Api, client_id: &str, resource_id: &str, me: &str, scope: &str) -> Result<(), ApiError> {
    let filter = format!("oauth2PermissionGrants?$filter=clientId eq '{client_id}' and resourceId eq '{resource_id}' and principalId eq '{me}'");
    match first(api.get(&url(&filter)).await?)? {
        Some(grant) => {
            api.call(crate::api::Method::Patch, &url(&format!("oauth2PermissionGrants/{}", text(&grant, "id"))), Some(json!({ "scope": scope }))).await?;
        }
        None => {
            api.call(
                crate::api::Method::Post,
                &url("oauth2PermissionGrants"),
                Some(json!({ "clientId": client_id, "consentType": "Principal", "principalId": me, "resourceId": resource_id, "scope": scope })),
            )
            .await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{FakeApi, Method};

    const ME: &str = "me-1";
    const NEW_APP: &str = "11111111-2222-3333-4444-555555555555";

    fn admin() -> Admin {
        Admin { id: ME.into(), upn: "admin@contoso.onmicrosoft.com".into(), tenant_id: "tenant-1".into() }
    }

    fn sp(id: &str, scopes: &[(&str, &str)]) -> Value {
        json!({ "value": [{ "id": id, "oauth2PermissionScopes": scopes.iter().map(|(v, i)| json!({ "value": v, "id": i })).collect::<Vec<_>>() }] })
    }

    /// What an empty tenant answers, scripted after a test's own answers so
    /// those come first: no tagged apps, no federated credentials, no grants
    /// yet, and every grant made.
    fn defaults(api: &FakeApi) {
        api.expect(Method::Get, "tags/any", 200, json!({ "value": [] }));
        for _ in 0..6 {
            api.expect(Method::Get, "federatedIdentityCredentials", 200, json!({ "value": [] }))
                .expect(Method::Get, "oauth2PermissionGrants?$filter", 200, json!({ "value": [] }))
                .expect(Method::Post, "/v1.0/oauth2PermissionGrants", 201, json!({ "id": "new-grant" }));
        }
    }

    fn tenant(api: &FakeApi) {
        api.expect(Method::Get, &format!("appId eq '{GRAPH_APP}'"), 200, sp("graph-sp", &[("User.Read", "g1"), ("Group.ReadWrite.All", "g2"), ("offline_access", "g3")]))
            .expect(Method::Get, &format!("appId eq '{ARM_APP}'"), 200, sp("arm-sp", &[("user_impersonation", "a1")]))
            .expect(Method::Get, &format!("appId eq '{FOUNDRY_APP}'"), 200, sp("foundry-sp", &[("user_impersonation", "f1")]))
            .expect(Method::Get, &format!("appId eq '{EXCHANGE_APP}'"), 200, sp("exo-sp", &[("Exchange.Manage", "e1")]))
            .expect(Method::Get, &format!("appId eq '{EASM_APP}'"), 200, sp("easm-sp", &[("Workspace.Read.All", "w1"), ("DiscoveryGroup.ReadWrite.All", "d1"), ("Tag.ReadWrite.All", "t1")]))
            .expect(Method::Get, &format!("appId eq '{PERCEPTION_APP}'"), 200, sp("perception-sp", &[("Perception.Operate.All", "p1"), ("Perception.Manage.All", "p2")]))
            .expect(Method::Get, "organization", 200, json!({ "value": [{ "id": "tenant-1", "displayName": "Contoso" }] }));
    }

    #[tokio::test]
    async fn a_new_tenant_gets_one_tagged_app_and_consent_for_the_admin_only() {
        let api = FakeApi::lenient();
        tenant(&api);
        api.expect(Method::Post, "/v1.0/applications", 201, json!({ "id": "obj-1", "appId": NEW_APP }))
            .expect(Method::Get, "obj-1/owners", 200, json!({ "value": [] }))
            .expect(Method::Post, "obj-1/owners/$ref", 204, Value::Null)
            .expect(Method::Post, "/v1.0/servicePrincipals", 201, json!({ "id": "lab-sp" }))
            .expect(Method::Get, &format!("appId eq '{NEW_APP}'"), 200, json!({ "value": [{ "id": "lab-sp" }] }));
        defaults(&api);
        let mut steps = Vec::new();
        let result = set_up(&api, &admin(), &["User.Read Group.ReadWrite.All", "Unknown.Scope"], None, Duration::ZERO, &mut |s| steps.push(s)).await.unwrap();
        assert_eq!(result.app_id, NEW_APP);
        assert_eq!(result.tenant_name, "Contoso");
        let created = api.calls_matching(Method::Post, "/v1.0/applications")[0].clone().unwrap();
        assert_eq!(created["tags"], json!([TAG]));
        assert_eq!(created["publicClient"]["redirectUris"], json!(["http://localhost"]));
        assert_eq!(created["requiredResourceAccess"].as_array().unwrap().len(), 6, "Graph, Azure, Exchange, Foundry, EASM and Perception");
        let easm = created["requiredResourceAccess"].as_array().unwrap().iter().find(|r| r["resourceAppId"] == EASM_APP).unwrap();
        assert_eq!(easm["resourceAccess"], json!([{ "id": "w1", "type": "Scope" }, { "id": "d1", "type": "Scope" }]), "only the scopes the lab uses");
        let grants = api.calls_matching(Method::Post, "/v1.0/oauth2PermissionGrants");
        assert_eq!(grants.len(), 6);
        assert!(grants.iter().flatten().any(|g| g["scope"] == "Perception.Operate.All"), "{grants:?}");
        assert!(grants.iter().flatten().any(|g| g["scope"] == "Workspace.Read.All DiscoveryGroup.ReadWrite.All"), "{grants:?}");
        for grant in grants.iter().flatten() {
            assert_eq!(grant["consentType"], "Principal");
            assert_eq!(grant["principalId"], ME);
        }
        assert_eq!(grants[0].as_ref().unwrap()["scope"], "User.Read Group.ReadWrite.All offline_access");
        assert!(steps.iter().any(|s| s.contains("Skipped permissions this tenant does not offer yet: Unknown.Scope")), "{steps:?}");
        // You own it, so the next setup reuses it instead of making another.
        assert_eq!(api.calls_matching(Method::Post, "applications/obj-1/owners/$ref").len(), 1);
    }

    #[tokio::test]
    async fn an_existing_grant_is_updated_not_doubled() {
        let api = FakeApi::lenient();
        tenant(&api);
        api.expect(Method::Post, "/v1.0/applications", 201, json!({ "id": "obj-1", "appId": NEW_APP }))
            .expect(Method::Get, &format!("appId eq '{NEW_APP}'"), 200, json!({ "value": [{ "id": "lab-sp" }] }))
            .expect(Method::Get, "resourceId eq 'graph-sp'", 200, json!({ "value": [{ "id": "grant-1" }] }))
            .expect(Method::Patch, "oauth2PermissionGrants/grant-1", 204, Value::Null);
        defaults(&api);
        set_up(&api, &admin(), &["User.Read"], None, Duration::ZERO, &mut |_| {}).await.unwrap();
        assert_eq!(api.calls_matching(Method::Patch, "oauth2PermissionGrants/grant-1").len(), 1);
        assert_eq!(api.calls_matching(Method::Post, "/v1.0/oauth2PermissionGrants").len(), 5);
    }

    #[tokio::test]
    async fn the_labs_own_app_changed_by_someone_else_stops_setup_with_what_to_undo() {
        let api = FakeApi::lenient();
        tenant(&api);
        api.expect(Method::Get, "appId eq 'lab-app'", 200, json!({ "value": [{ "id": "obj-lab", "appId": "lab-app", "displayName": "Microsoft ME7 Lab Hydrator", "tags": [TAG] }] }))
            .expect(Method::Get, "obj-lab/owners", 200, json!({ "value": [{ "id": ME }, { "id": "other" }] }));
        defaults(&api);
        let error = set_up(&api, &admin(), &["User.Read"], Some("lab-app"), Duration::ZERO, &mut |_| {}).await.unwrap_err().to_string();
        assert!(error.contains("The lab's app registration lab-app") && error.contains("other accounts also own it"), "{error}");
        assert!(api.calls_matching(Method::Post, "/v1.0/applications").is_empty() && api.calls_matching(Method::Patch, "applications").is_empty());
    }

    #[tokio::test]
    async fn a_safe_tagged_app_is_reused_and_an_unsafe_one_left_alone() {
        let api = FakeApi::lenient();
        tenant(&api);
        api.expect(
            Method::Get,
            "tags/any",
            200,
            json!({ "value": [
                { "id": "obj-a", "appId": "app-a", "displayName": "Someone's", "tags": [TAG], "passwordCredentials": [{ "keyId": "k" }] },
                { "id": "obj-b", "appId": "22222222-2222-3333-4444-555555555555", "displayName": "Microsoft ME7 Lab Hydrator", "tags": [TAG], "publicClient": { "redirectUris": ["http://localhost"] } }
            ] }),
        )
        .expect(Method::Get, "obj-a/owners", 200, json!({ "value": [{ "id": ME }] }))
        .expect(Method::Get, "obj-b/owners", 200, json!({ "value": [{ "id": ME }] }))
        .expect(Method::Get, "appId eq '22222222-2222-3333-4444-555555555555'", 200, json!({ "value": [{ "id": "lab-sp" }] }))
        .expect(Method::Get, "clientId eq 'lab-sp'&$select=principalId", 200, json!({ "value": [{ "principalId": ME }] }))
        .expect(Method::Get, "appId eq '22222222-2222-3333-4444-555555555555'", 200, json!({ "value": [{ "id": "lab-sp" }] }))
        .expect(Method::Patch, "applications/obj-b", 204, Value::Null);
        defaults(&api);
        let mut steps = Vec::new();
        let result = set_up(&api, &admin(), &["User.Read"], None, Duration::ZERO, &mut |s| steps.push(s)).await.unwrap();
        assert_eq!(result.app_id, "22222222-2222-3333-4444-555555555555");
        assert_eq!(api.calls_matching(Method::Patch, "applications/obj-b").len(), 1);
        assert!(api.calls_matching(Method::Patch, "applications/obj-a").is_empty());
        assert!(steps.iter().any(|s| s.contains("Not reusing the app registration app-a") && s.contains("secrets or certificates")), "{steps:?}");
    }

    #[tokio::test]
    async fn one_nobody_owns_that_another_admin_signs_in_with_stays_theirs() {
        let api = FakeApi::lenient();
        tenant(&api);
        api.expect(Method::Get, "tags/any", 200, json!({ "value": [{ "id": "obj-c", "appId": "app-c", "displayName": "Microsoft ME7 Lab Hydrator", "tags": [TAG], "publicClient": { "redirectUris": ["http://localhost"] } }] }))
            .expect(Method::Get, "obj-c/owners", 200, json!({ "value": [] }))
            .expect(Method::Get, "obj-c/federatedIdentityCredentials", 200, json!({ "value": [] }))
            .expect(Method::Get, "appId eq 'app-c'", 200, json!({ "value": [{ "id": "sp-c" }] }))
            .expect(Method::Get, "clientId eq 'sp-c'", 200, json!({ "value": [{ "principalId": "another-admin" }] }))
            .expect(Method::Post, "/v1.0/applications", 201, json!({ "id": "obj-1", "appId": NEW_APP }))
            .expect(Method::Get, "obj-1/owners", 200, json!({ "value": [] }))
            .expect(Method::Post, "obj-1/owners/$ref", 204, Value::Null)
            .expect(Method::Get, &format!("appId eq '{NEW_APP}'"), 200, json!({ "value": [{ "id": "lab-sp" }] }));
        defaults(&api);
        let mut steps = Vec::new();
        let result = set_up(&api, &admin(), &["User.Read"], None, Duration::ZERO, &mut |s| steps.push(s)).await.unwrap();
        assert_eq!(result.app_id, NEW_APP);
        assert!(api.calls_matching(Method::Patch, "applications/obj-c").is_empty() && api.calls_matching(Method::Post, "obj-c/owners").is_empty());
        assert!(steps.iter().any(|s| s.contains("Not reusing the app registration app-c") && s.contains(OTHERS_SIGNED_IN)), "{steps:?}");
    }

    #[tokio::test]
    async fn the_labs_own_app_nobody_owns_is_reused_and_made_yours() {
        // Tenant setup before 1.0.30 left its registrations without an owner,
        // so every setup made another (eight in one tenant, seen 2026-12-18).
        let api = FakeApi::lenient();
        tenant(&api);
        let lab_app = "33333333-2222-3333-4444-555555555555";
        api.expect(Method::Get, &format!("applications?$filter=appId eq '{lab_app}'"), 200, json!({ "value": [{ "id": "obj-lab", "appId": lab_app, "displayName": "Microsoft ME7 Lab Hydrator", "tags": [TAG], "publicClient": { "redirectUris": ["http://localhost"] } }] }))
            .expect(Method::Get, "obj-lab/owners", 200, json!({ "value": [] }))
            .expect(Method::Patch, "applications/obj-lab", 204, Value::Null)
            .expect(Method::Get, "obj-lab/owners", 200, json!({ "value": [] }))
            .expect(Method::Post, "obj-lab/owners/$ref", 204, Value::Null)
            .expect(Method::Get, &format!("servicePrincipals?$filter=appId eq '{lab_app}'"), 200, json!({ "value": [{ "id": "lab-sp" }] }));
        defaults(&api);
        let result = set_up(&api, &admin(), &["User.Read"], Some(lab_app), Duration::ZERO, &mut |_| {}).await.unwrap();
        assert_eq!(result.app_id, lab_app);
        let posts = api.calls_matching(Method::Post, "/v1.0/applications");
        assert!(posts.len() == 1 && posts[0].as_ref().is_some_and(|b| b.get("@odata.id").is_some()), "no new registration, only the owner: {posts:?}");
        let owner = api.calls_matching(Method::Post, "obj-lab/owners/$ref")[0].clone().unwrap();
        assert_eq!(owner["@odata.id"], format!("https://graph.microsoft.com/v1.0/directoryObjects/{ME}"));
        assert_eq!(reuse_refusal(&json!({ "tags": [TAG] }), &[], 0, ME), "");
        assert_eq!(reuse_refusal(&json!({ "tags": [TAG] }), &["someone".into()], 0, ME), "you are not an owner");
    }

    const GONE: &str = "44444444-2222-3333-4444-555555555555";
    const FOUND: &str = "55555555-2222-3333-4444-555555555555";

    fn tagged(object: &str, app_id: &str, created: &str) -> Value {
        json!({ "id": object, "appId": app_id, "displayName": "Microsoft ME7 Lab Hydrator", "createdDateTime": created, "tags": [TAG], "publicClient": { "redirectUris": ["http://localhost"] } })
    }

    /// The registration this computer had saved was removed (Remove tenant
    /// setup on another computer, or by hand): setup says so, takes the one
    /// the tenant has now, and ends with which it was.
    #[tokio::test]
    async fn a_saved_registration_that_is_gone_is_said_and_the_tenants_current_one_found() {
        let api = FakeApi::lenient();
        tenant(&api);
        api.expect(Method::Get, &format!("applications?$filter=appId eq '{GONE}'"), 200, json!({ "value": [] }))
            .expect(Method::Get, "tags/any", 200, json!({ "value": [tagged("obj-found", FOUND, "2026-12-20T08:00:00Z")] }))
            .expect(Method::Get, "obj-found/owners", 200, json!({ "value": [{ "id": ME }] }))
            .expect(Method::Get, &format!("servicePrincipals?$filter=appId eq '{FOUND}'"), 200, json!({ "value": [{ "id": "sp-found" }] }))
            .expect(Method::Get, "clientId eq 'sp-found'&$select=principalId", 200, json!({ "value": [{ "principalId": ME }] }))
            .expect(Method::Patch, "applications/obj-found", 204, Value::Null)
            .expect(Method::Get, "obj-found/owners", 200, json!({ "value": [{ "id": ME }] }))
            .expect(Method::Get, &format!("servicePrincipals?$filter=appId eq '{FOUND}'"), 200, json!({ "value": [{ "id": "sp-found" }] }));
        defaults(&api);
        let mut steps = Vec::new();
        let result = set_up(&api, &admin(), &["User.Read"], Some(GONE), Duration::ZERO, &mut |s| steps.push(s)).await.unwrap();
        assert_eq!(result.app_id, FOUND);
        assert!(!result.created && !result.fresh, "nothing new was made, and what was found is weeks old");
        assert!(api.calls_matching(Method::Post, "/v1.0/applications").iter().flatten().all(|b| b.get("displayName").is_none()), "no second registration");
        let gone = steps.iter().position(|s| *s == format!("The app registration this computer had saved ({GONE}) is no longer in the tenant.")).unwrap_or_else(|| panic!("{steps:?}"));
        let found = format!("Found the lab's sign-in app in the tenant. This computer now uses it, client ID {FOUND}.");
        assert_eq!(steps.last(), Some(&found), "{steps:?}");
        assert!(gone < steps.len() - 1);
        assert!(!steps.iter().any(|s| s.contains("On your other computers")), "{steps:?}");
    }

    /// A registration that is found, not made, can be seconds old (an
    /// earlier run made it and then failed, or another computer just made
    /// it): the sign-in that follows must not call it missing either.
    #[tokio::test]
    async fn a_found_registration_made_a_moment_ago_counts_as_new_for_the_sign_in() {
        for (made, fresh) in [(chrono::Utc::now(), true), (chrono::Utc::now() - chrono::Duration::weeks(3), false)] {
            let api = FakeApi::lenient();
            tenant(&api);
            api.expect(Method::Get, &format!("applications?$filter=appId eq '{GONE}'"), 200, json!({ "value": [] }))
                .expect(Method::Get, "tags/any", 200, json!({ "value": [tagged("obj-found", FOUND, &made.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))] }))
                .expect(Method::Get, "obj-found/owners", 200, json!({ "value": [{ "id": ME }] }))
                .expect(Method::Get, &format!("servicePrincipals?$filter=appId eq '{FOUND}'"), 200, json!({ "value": [{ "id": "sp-found" }] }))
                .expect(Method::Get, "clientId eq 'sp-found'&$select=principalId", 200, json!({ "value": [] }))
                .expect(Method::Patch, "applications/obj-found", 204, Value::Null)
                .expect(Method::Get, "obj-found/owners", 200, json!({ "value": [{ "id": ME }] }))
                .expect(Method::Get, &format!("servicePrincipals?$filter=appId eq '{FOUND}'"), 200, json!({ "value": [{ "id": "sp-found" }] }));
            defaults(&api);
            let mut steps = Vec::new();
            let result = set_up(&api, &admin(), &["User.Read"], Some(GONE), Duration::ZERO, &mut |s| steps.push(s)).await.unwrap();
            assert_eq!(result.app_id, FOUND);
            assert!(!result.created, "it was found, and the log says so");
            assert_eq!(result.fresh, fresh, "made {made}");
            assert_eq!(steps.last(), Some(&format!("Found the lab's sign-in app in the tenant. This computer now uses it, client ID {FOUND}.")), "{steps:?}");
        }
    }

    #[test]
    fn a_registration_is_just_made_for_three_minutes_by_either_clock() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-21T08:10:00Z").unwrap().with_timezone(&chrono::Utc);
        for (created, fresh) in [
            ("2026-12-21T08:10:00Z", true),
            ("2026-12-21T08:07:00Z", true),
            ("2026-12-21T08:06:59Z", false),
            // This computer's clock is behind Microsoft's.
            ("2026-12-21T08:12:30Z", true),
            ("2026-12-21T08:13:01Z", false),
            ("2026-12-21T17:09:00+09:00", true),
            ("2026-12-01T08:10:00Z", false),
            ("", false),
            ("yesterday", false),
        ] {
            assert_eq!(made_just_now(created, now), fresh, "{created}");
        }
    }

    /// Nothing in the tenant to take: a new one is made, and the last line
    /// says so and what to do on the other computers.
    #[tokio::test]
    async fn a_saved_registration_that_is_gone_with_none_to_find_makes_a_new_one_and_says_so() {
        let api = FakeApi::lenient();
        tenant(&api);
        api.expect(Method::Get, &format!("applications?$filter=appId eq '{GONE}'"), 200, json!({ "value": [] }))
            .expect(Method::Post, "/v1.0/applications", 201, json!({ "id": "obj-1", "appId": NEW_APP }))
            .expect(Method::Get, "obj-1/owners", 200, json!({ "value": [] }))
            .expect(Method::Post, "obj-1/owners/$ref", 204, Value::Null)
            .expect(Method::Get, &format!("appId eq '{NEW_APP}'"), 200, json!({ "value": [{ "id": "lab-sp" }] }));
        defaults(&api);
        let mut steps = Vec::new();
        let result = set_up(&api, &admin(), &["User.Read"], Some(GONE), Duration::ZERO, &mut |s| steps.push(s)).await.unwrap();
        assert_eq!(result.app_id, NEW_APP);
        assert!(result.created && result.fresh);
        assert!(steps.contains(&format!("The app registration this computer had saved ({GONE}) is no longer in the tenant.")), "{steps:?}");
        assert_eq!(steps.last(), Some(&format!("Made a new sign-in app for the lab. Its client ID is {NEW_APP}. On your other computers, choose Set up this tenant again once.")), "{steps:?}");
        // A saved registration that is still there is said neither gone nor found.
        let same = FakeApi::lenient();
        tenant(&same);
        same.expect(Method::Get, &format!("applications?$filter=appId eq '{FOUND}'"), 200, json!({ "value": [tagged("obj-found", FOUND, "2026-12-20T08:00:00Z")] }))
            .expect(Method::Get, "obj-found/owners", 200, json!({ "value": [{ "id": ME }] }))
            .expect(Method::Patch, "applications/obj-found", 204, Value::Null)
            .expect(Method::Get, "obj-found/owners", 200, json!({ "value": [{ "id": ME }] }))
            .expect(Method::Get, &format!("servicePrincipals?$filter=appId eq '{FOUND}'"), 200, json!({ "value": [{ "id": "sp-found" }] }));
        defaults(&same);
        let mut steps = Vec::new();
        let result = set_up(&same, &admin(), &["User.Read"], Some(FOUND), Duration::ZERO, &mut |s| steps.push(s)).await.unwrap();
        assert!(result.app_id == FOUND && !result.created);
        assert!(!steps.iter().any(|s| s.contains("no longer in the tenant") || s.contains("Found the lab's sign-in app") || s.contains("Made a new sign-in app")), "{steps:?}");
    }

    /// Several registrations pass the checks: the one another of your
    /// computers signs in with (you consented to it) wins over a newer one
    /// you did not, and one that fails a check is never taken.
    #[tokio::test]
    async fn among_several_the_one_you_already_consented_to_is_taken_then_the_newest() {
        let api = FakeApi::lenient();
        tenant(&api);
        let newest = "66666666-2222-3333-4444-555555555555";
        let theirs = "77777777-2222-3333-4444-555555555555";
        api.expect(Method::Get, &format!("applications?$filter=appId eq '{GONE}'"), 200, json!({ "value": [] }))
            .expect(Method::Get, "tags/any", 200, json!({ "value": [
                tagged("obj-newest", newest, "2026-12-21T08:00:00Z"),
                tagged("obj-theirs", theirs, "2026-12-22T08:00:00Z"),
                tagged("obj-found", FOUND, "2026-12-01T08:00:00Z"),
            ] }))
            .expect(Method::Get, "obj-newest/owners", 200, json!({ "value": [{ "id": ME }] }))
            .expect(Method::Get, &format!("servicePrincipals?$filter=appId eq '{newest}'"), 200, json!({ "value": [{ "id": "sp-newest" }] }))
            .expect(Method::Get, "clientId eq 'sp-newest'&$select=principalId", 200, json!({ "value": [] }))
            // The newest of all, but another admin signs in with it: the checks refuse it.
            .expect(Method::Get, "obj-theirs/owners", 200, json!({ "value": [] }))
            .expect(Method::Get, &format!("servicePrincipals?$filter=appId eq '{theirs}'"), 200, json!({ "value": [{ "id": "sp-theirs" }] }))
            .expect(Method::Get, "clientId eq 'sp-theirs'&$select=principalId", 200, json!({ "value": [{ "principalId": "another-admin" }] }))
            .expect(Method::Get, "obj-found/owners", 200, json!({ "value": [{ "id": ME }] }))
            .expect(Method::Get, &format!("servicePrincipals?$filter=appId eq '{FOUND}'"), 200, json!({ "value": [{ "id": "sp-found" }] }))
            .expect(Method::Get, "clientId eq 'sp-found'&$select=principalId", 200, json!({ "value": [{ "principalId": ME }] }))
            .expect(Method::Patch, "applications/obj-found", 204, Value::Null)
            .expect(Method::Get, "obj-found/owners", 200, json!({ "value": [{ "id": ME }] }))
            .expect(Method::Get, &format!("servicePrincipals?$filter=appId eq '{FOUND}'"), 200, json!({ "value": [{ "id": "sp-found" }] }));
        defaults(&api);
        let mut steps = Vec::new();
        let result = set_up(&api, &admin(), &["User.Read"], Some(GONE), Duration::ZERO, &mut |s| steps.push(s)).await.unwrap();
        assert_eq!(result.app_id, FOUND, "{steps:?}");
        assert!(api.calls_matching(Method::Patch, "applications/obj-newest").is_empty() && api.calls_matching(Method::Patch, "applications/obj-theirs").is_empty());
        // One was found, so the refusal does not say a new one is created.
        assert!(steps.contains(&format!("Not reusing the app registration {theirs} (Microsoft ME7 Lab Hydrator): {OTHERS_SIGNED_IN}.")), "{steps:?}");
        assert!(!steps.iter().any(|s| s.contains("A new one is created")), "{steps:?}");
    }

    /// The order between registrations that passed, whatever order Graph
    /// lists them in: yours first, then the newest, then the lowest client ID.
    #[test]
    fn the_choice_between_passing_registrations_does_not_depend_on_their_order() {
        let candidate = |app_id: &str, created: &str, mine: bool| Candidate { app: tagged(&format!("obj-{app_id}"), app_id, created), mine };
        let pick = |list: Vec<Candidate>| text(&preferred(list).expect("one is taken"), "appId");
        let set = || vec![candidate("b", "2026-12-21T08:00:00Z", false), candidate("c", "2026-12-01T08:00:00Z", true), candidate("a", "2026-12-10T08:00:00Z", true)];
        assert_eq!(pick(set()), "a", "yours before a newer one that is not, then the newer of yours");
        let mut reversed = set();
        reversed.reverse();
        assert_eq!(pick(reversed), "a");
        // None is yours: the newest.
        assert_eq!(pick(vec![candidate("x", "2026-12-01T08:00:00Z", false), candidate("y", "2026-12-21T08:00:00Z", false)]), "y");
        // Made at the same moment, or with no date: the lowest client ID, either way round.
        assert_eq!(pick(vec![candidate("N", "2026-12-21T08:00:00Z", false), candidate("m", "2026-12-21T08:00:00Z", false)]), "m");
        assert_eq!(pick(vec![candidate("m", "", false), candidate("N", "", false)]), "m");
        // One with a date is newer than one without.
        assert_eq!(pick(vec![candidate("m", "", false), candidate("z", "2026-12-21T08:00:00Z", false)]), "z");
        assert!(preferred(vec![]).is_none());
        assert!(APP_SELECT.contains("createdDateTime"), "setup reads when each registration was made");
    }

    #[tokio::test]
    async fn a_refusal_names_graphs_reason() {
        let api = FakeApi::new();
        api.expect(Method::Get, "servicePrincipals", 403, json!({ "error": { "code": "Authorization_RequestDenied", "message": "Insufficient privileges to complete the operation." } }));
        let error = set_up(&api, &admin(), &["User.Read"], None, Duration::ZERO, &mut |_| {}).await.unwrap_err().to_string();
        assert!(error.contains("Insufficient privileges"), "{error}");
    }

    #[tokio::test]
    async fn remove_deletes_only_an_app_the_admin_alone_owns() {
        let api = FakeApi::lenient();
        api.expect(Method::Get, "appId eq 'lab-app'", 200, json!({ "value": [{ "id": "obj-lab", "appId": "lab-app", "displayName": "Microsoft ME7 Lab Hydrator", "tags": [TAG] }] }))
            .expect(Method::Get, "obj-lab/owners", 200, json!({ "value": [{ "id": ME }] }))
            .expect(Method::Delete, "applications/obj-lab", 204, Value::Null);
        let result = remove(&api, &admin(), "lab-app", &[], Duration::ZERO, &mut |_| {}).await.unwrap();
        assert!(result.removed && result.kept.is_empty());
        assert_eq!(api.calls_matching(Method::Delete, "applications/obj-lab").len(), 1);

        let shared = FakeApi::lenient();
        shared
            .expect(Method::Get, "appId eq 'lab-app'", 200, json!({ "value": [{ "id": "obj-lab", "appId": "lab-app", "displayName": "Microsoft ME7 Lab Hydrator", "tags": [TAG] }] }))
            .expect(Method::Get, "obj-lab/owners", 200, json!({ "value": [{ "id": ME }, { "id": "other" }] }))
            .expect(Method::Get, "servicePrincipals", 200, json!({ "value": [{ "id": "lab-sp" }] }))
            .expect(Method::Get, "oauth2PermissionGrants", 200, json!({ "value": [{ "id": "grant-1" }] }))
            .expect(Method::Delete, "oauth2PermissionGrants/grant-1", 204, Value::Null);
        let result = remove(&shared, &admin(), "lab-app", &[], Duration::ZERO, &mut |_| {}).await.unwrap();
        assert!(result.kept.contains("other accounts also own it") && result.kept.contains("Your own consent to it was removed."), "{}", result.kept);
        assert!(shared.calls_matching(Method::Delete, "applications/obj-lab").is_empty());

        // Another lab saved on this computer signs in with the same
        // registration (setup reuses it), with your consent: all of it stays.
        let here = FakeApi::lenient();
        here.expect(Method::Get, "appId eq 'lab-app'", 200, json!({ "value": [{ "id": "obj-lab", "appId": "lab-app", "displayName": "Microsoft ME7 Lab Hydrator", "tags": [TAG] }] }))
            .expect(Method::Get, "tags/any", 200, json!({ "value": [] }));
        let result = remove(&here, &admin(), "lab-app", &["LAB-APP".into()], Duration::ZERO, &mut |_| {}).await.unwrap();
        assert!(result.kept.contains("another lab on this computer uses it"), "{}", result.kept);
        assert!(here.calls.lock().unwrap().iter().all(|(m, _, _)| *m != Method::Delete), "nothing deleted, no consent revoked");
    }

    #[tokio::test]
    async fn remove_also_deletes_earlier_registrations_setup_could_have_reused() {
        let api = FakeApi::lenient();
        let app = |id: &str, extra: Value| {
            let mut app = json!({ "id": format!("obj-{id}"), "appId": id, "displayName": "Microsoft ME7 Lab Hydrator", "tags": [TAG], "publicClient": { "redirectUris": ["http://localhost"] } });
            app.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            app
        };
        api.expect(Method::Get, "appId eq 'lab-app'", 200, json!({ "value": [app("lab-app", json!({}))] }))
            .expect(Method::Get, "obj-lab-app/owners", 200, json!({ "value": [{ "id": ME }] }))
            .expect(Method::Delete, "applications/obj-lab-app", 204, Value::Null)
            .expect(Method::Get, "tags/any", 200, json!({ "value": [
                app("lab-app", json!({})),
                app("old-1", json!({})),
                app("theirs", json!({})),
                app("secret", json!({ "passwordCredentials": [{ "keyId": "k" }] })),
                app("in-use", json!({})),
                app("other-lab", json!({})),
            ] }))
            .expect(Method::Get, "obj-old-1/owners", 200, json!({ "value": [] }))
            .expect(Method::Get, "obj-old-1/federatedIdentityCredentials", 200, json!({ "value": [] }))
            .expect(Method::Get, "appId eq 'old-1'", 200, json!({ "value": [{ "id": "sp-old-1" }] }))
            .expect(Method::Get, "clientId eq 'sp-old-1'", 200, json!({ "value": [{ "principalId": ME }] }))
            .expect(Method::Get, "obj-theirs/owners", 200, json!({ "value": [{ "id": "someone-else" }] }))
            .expect(Method::Get, "obj-theirs/federatedIdentityCredentials", 200, json!({ "value": [] }))
            .expect(Method::Get, "obj-secret/owners", 200, json!({ "value": [] }))
            .expect(Method::Get, "obj-secret/federatedIdentityCredentials", 200, json!({ "value": [] }))
            // Nobody owns it, but another admin's lab signs in with it.
            .expect(Method::Get, "obj-in-use/owners", 200, json!({ "value": [] }))
            .expect(Method::Get, "obj-in-use/federatedIdentityCredentials", 200, json!({ "value": [] }))
            .expect(Method::Get, "appId eq 'in-use'", 200, json!({ "value": [{ "id": "sp-in-use" }] }))
            .expect(Method::Get, "clientId eq 'sp-in-use'", 200, json!({ "value": [{ "principalId": ME }, { "principalId": "another-admin" }] }))
            .expect(Method::Delete, "applications/obj-old-1", 204, Value::Null);
        let mut said = Vec::new();
        let result = remove(&api, &admin(), "lab-app", &["other-lab".into()], Duration::ZERO, &mut |line| said.push(line)).await.unwrap();
        assert!(result.removed && result.kept.is_empty());
        assert_eq!(api.calls_matching(Method::Delete, "applications/").len(), 2, "the lab's own and the one earlier setup left: {said:?}");
        assert!(api.calls.lock().unwrap().iter().all(|(m, u, _)| *m != Method::Delete || !["obj-theirs", "obj-secret", "obj-in-use", "obj-other-lab"].iter().any(|o| u.contains(o))));
        assert!(api.calls_matching(Method::Get, "obj-other-lab").is_empty(), "another lab saved here is not even looked at");
        assert!(said.iter().any(|l| l == "Deleted 1 earlier lab app registration(s) that tenant setup made before."), "{said:?}");
    }

    #[test]
    fn the_app_and_the_script_give_the_same_reasons() {
        let script = crate::bootstrap::SCRIPT;
        for reason in [
            "tenant setup did not create it (it has no me7-lab-hydrator tag)",
            "you are not an owner",
            "other accounts also own it",
            "it has secrets or certificates",
            "it has federated credentials",
            "it has other redirect addresses",
            "you are not an owner, so another admin set it up and may still use it",
            OTHERS_SIGNED_IN,
            "Skipped permissions this tenant does not offer yet: ",
            "was changed after tenant setup made it",
            "Microsoft Foundry was just added to this tenant",
            "Exchange Online is not available in this tenant",
            "Microsoft Defender EASM was just added to this tenant",
            "Microsoft Defender EASM is not available in this tenant",
            "Perception is not set up in this tenant yet",
        ] {
            assert!(script.contains(reason), "bootstrap.ps1 lost: {reason}");
        }
        for scope in ["Exchange.Manage", "user_impersonation", GRAPH_APP, ARM_APP, FOUNDRY_APP, EXCHANGE_APP, EASM_APP, PERCEPTION_APP, PERCEPTION_OPERATE].into_iter().chain(EASM_SCOPES) {
            assert!(script.contains(scope), "bootstrap.ps1 lost {scope}");
        }
        let app = json!({ "tags": [TAG], "publicClient": { "redirectUris": ["http://localhost"] }, "web": { "redirectUris": ["https://evil.test"] } });
        assert_eq!(reuse_refusal(&app, &[ME.into()], 0, ME), "it has other redirect addresses");
        assert_eq!(reuse_refusal(&json!({ "tags": [TAG] }), &[ME.into()], 1, ME), "it has federated credentials");
        assert_eq!(reuse_refusal(&json!({ "tags": [TAG] }), &[ME.into()], 0, ME), "");
        assert_eq!(reuse_refusal(&json!({ "tags": [EARLIER_TAG] }), &[ME.into()], 0, ME), "", "made before 1.0.62");
    }
}
