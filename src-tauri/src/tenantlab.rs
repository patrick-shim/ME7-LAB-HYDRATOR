//! One tenant, one lab, any computer.
//!
//! A tenant holds one lab, and any computer of its owner can carry it on.
//! A computer that signs in with nothing recorded for its lab looks for the
//! lab another computer made (the lab group `LAB-ME7-<id>` with the app's
//! marker for that id) and continues it under the same id.
//!
//! While one computer hydrates, dehydrates or saves cost, it keeps a run
//! mark on the lab group (an open extension), refreshed every few minutes,
//! so a second computer waits instead of working on the same lab at the same
//! time. The same extension carries the lab options of the last run, so a
//! computer that continues the lab starts from the same choices.

use crate::api::{Api, ApiError, Method, ARM, GRAPH};
use crate::engine::{naming, steps::PERSONAS, sweep, LabOptions};
use crate::profiles::LabProfile;
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::sync::Mutex;

/// The open extension on the lab group.
pub const EXTENSION: &str = "com.e7labhydrator.lab";
/// A run mark not refreshed for this long is from a computer that stopped
/// without clearing it (closed, crashed, lost its network): it no longer
/// holds the lab.
pub const STALE_MINUTES: i64 = 15;
/// How often a running computer refreshes its mark.
pub const BEAT: std::time::Duration = std::time::Duration::from_secs(5 * 60);
/// How often it looks at the clock: after a sleep, the refresh (and the
/// check whether another computer took the lab) comes within this long.
const TICK: std::time::Duration = std::time::Duration::from_secs(30);

fn s(value: &Value, key: &str) -> String {
    value.get(key).and_then(Value::as_str).unwrap_or_default().to_owned()
}

/// A lab the app made in this tenant, as the tenant shows it.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TenantLab {
    pub lab_id: String,
    pub group_id: String,
    pub created: String,
    /// The options of the last run, when that computer saved them in the tenant.
    pub options: Option<LabOptions>,
    /// The computer that ran the lab last, when known.
    pub last_machine: String,
    /// The Azure subscription the lab's resources are in, when known.
    pub subscription_id: String,
    pub subscription_name: String,
    /// Why the lab's record in the tenant (its options and subscription)
    /// could not be read.
    pub record_unread: Option<String>,
}

/// The labs in the tenant, newest first: groups named `LAB-ME7-<id>`
/// (`LAB-E7-<id>` for a lab made before 1.0.62) whose description is the
/// app's marker for that very id. A group that only has the name is not a lab.
pub async fn find(api: &dyn Api) -> Result<Vec<TenantLab>, ApiError> {
    let groups = api
        .list(&format!("{GRAPH}/v1.0/groups?$filter=startswith(displayName,'LAB-ME7-')%20or%20startswith(displayName,'LAB-E7-')&$select=id,displayName,description,createdDateTime"))
        .await?;
    let mut labs = Vec::new();
    for group in groups {
        let name = s(&group, "displayName");
        let Some(id) = naming::id_after(&name, "LAB-ME7-") else { continue };
        if s(&group, "description") != sweep::group_marker(id) {
            continue;
        }
        let group_id = s(&group, "id");
        // A lab is found without its record, but nothing is decided on one
        // that could not be read.
        let (extension, record_unread) = match read(api, &group_id).await {
            Ok(extension) => (extension, None),
            Err(e) => (None, Some(e.to_string())),
        };
        labs.push(TenantLab {
            lab_id: id.to_owned(),
            group_id,
            created: s(&group, "createdDateTime"),
            options: extension.as_ref().and_then(options_of),
            last_machine: extension.as_ref().map(|e| s(e, "lastMachine")).unwrap_or_default(),
            subscription_id: extension.as_ref().map(|e| s(e, "subscriptionId")).unwrap_or_default(),
            subscription_name: extension.as_ref().map(|e| s(e, "subscriptionName")).unwrap_or_default(),
            record_unread,
        });
    }
    labs.sort_by(|a, b| b.created.cmp(&a.created));
    Ok(labs)
}

/// The tenant's lab: the one whose marker the lab personas carry (the
/// persona names are the same for every lab, so only one lab can hold them),
/// else the oldest lab group. None when the tenant has no lab.
pub async fn owner(api: &dyn Api, default_domain: &str) -> Result<Option<TenantLab>, ApiError> {
    let labs = find(api).await?;
    let mut persona_lab = None;
    if !default_domain.is_empty() {
        for persona in PERSONAS {
            let url = format!("{GRAPH}/v1.0/users/{}@{default_domain}?$select=id,employeeType", persona.alias);
            if let Some(user) = api.get_opt(&url).await? {
                if let Some(id) = lab_of_marker(&s(&user, "employeeType")) {
                    persona_lab = Some(id);
                    break;
                }
            }
        }
    }
    Ok(match persona_lab {
        Some(id) => Some(labs.iter().find(|l| l.lab_id == id).cloned().unwrap_or(TenantLab {
            // The group is gone, the personas are not: the lab still holds the tenant.
            lab_id: id,
            group_id: String::new(),
            created: String::new(),
            options: None,
            last_machine: String::new(),
            subscription_id: String::new(),
            subscription_name: String::new(),
            record_unread: None,
        })),
        None => labs.last().cloned(),
    })
}

/// The subscription holding the lab's resource group (tagged me7lab=<id>),
/// looked up in every subscription the signed-in account can read. For a
/// lab whose extension did not record it. None when no subscription has it.
async fn subscription_of(api: &dyn Api, lab_id: &str) -> Result<Option<(String, String)>, String> {
    let id = lab_id.replace('\'', "''");
    let query = json!({ "query": format!(
        "resourcecontainers | where type =~ 'microsoft.resources/subscriptions/resourcegroups' and tags['{tag}'] =~ '{id}' | project subscriptionId \
         | join kind=leftouter (resourcecontainers | where type =~ 'microsoft.resources/subscriptions' | project subscriptionId, subscriptionName = name) on subscriptionId \
         | project subscriptionId, subscriptionName | limit 1",
        tag = naming::tag(lab_id)
    ) });
    let result = api.call(Method::Post, &format!("{ARM}/providers/Microsoft.ResourceGraph/resources?api-version=2022-10-01"), Some(query)).await?;
    let row = result.get("data").and_then(Value::as_array).ok_or("Azure Resource Graph's answer held no list.")?.first();
    Ok(row.map(|row| (s(row, "subscriptionId"), s(row, "subscriptionName"))).filter(|(id, _)| !id.is_empty()))
}

/// Where the lab's Azure resources are: recorded with the lab, else found by
/// their tag; empty when it has none. An error when that could not be read.
pub async fn place_of(api: &dyn Api, lab: &TenantLab) -> Result<(String, String), String> {
    if let Some(why) = &lab.record_unread {
        return Err(why.clone());
    }
    if !lab.subscription_id.is_empty() {
        return Ok((lab.subscription_id.clone(), lab.subscription_name.clone()));
    }
    Ok(subscription_of(api, &lab.lab_id).await?.unwrap_or_default())
}

fn extension_url(group_id: &str) -> String {
    format!("{GRAPH}/v1.0/groups/{group_id}/extensions/{EXTENSION}")
}

/// The lab group's extension, or None when it has none.
pub async fn read(api: &dyn Api, group_id: &str) -> Result<Option<Value>, ApiError> {
    api.get_opt(&extension_url(group_id)).await
}

fn options_of(extension: &Value) -> Option<LabOptions> {
    let text = s(extension, "options");
    if text.is_empty() {
        return None;
    }
    serde_json::from_str(&text).ok()
}

/// When another computer is running this lab right now: what it runs, where
/// and since when, in words. None when the lab is free, the mark is this
/// computer's own, or the mark is stale.
pub fn busy_elsewhere(extension: &Value, me: &str, now: DateTime<Utc>) -> Option<String> {
    let machine_id = s(extension, "runMachineId");
    if machine_id.is_empty() || machine_id == me {
        return None;
    }
    let beat = DateTime::parse_from_rfc3339(&s(extension, "runBeat")).ok()?.with_timezone(&Utc);
    if now - beat > Duration::minutes(STALE_MINUTES) {
        return None;
    }
    let since = DateTime::parse_from_rfc3339(&s(extension, "runSince"))
        .map(|t| t.with_timezone(&chrono::Local).format("%H:%M").to_string())
        .unwrap_or_else(|_| "a while".into());
    let machine = match s(extension, "runMachine") {
        name if name.is_empty() => "another computer".to_owned(),
        name => format!("the computer {name}"),
    };
    Some(format!(
        "{} is running on {machine} since {since}. Wait for it to finish there; this computer can continue the lab afterwards. A computer that stopped without finishing frees the lab after {STALE_MINUTES} minutes.",
        match s(extension, "runOp").as_str() {
            "" => "A lab run".to_owned(),
            op => op.to_owned(),
        }
    ))
}

/// Another computer ran this lab since this run began (it found this
/// computer's mark stale while it slept, or ran and finished meanwhile).
fn taken_over(extension: &Value, mark: &Mark, now: DateTime<Utc>) -> Option<String> {
    let other_running = busy_elsewhere(extension, &mark.machine_id, now).is_some();
    let since = DateTime::parse_from_rfc3339(&mark.since).ok()?.with_timezone(&Utc);
    let last_run = DateTime::parse_from_rfc3339(&s(extension, "lastRun")).ok().map(|t| t.with_timezone(&Utc));
    // Machine ids, not names: two computers can share a name. Marks
    // written before 1.0.22 carry only the name.
    let last_other = match s(extension, "lastMachineId") {
        id if id.is_empty() => s(extension, "lastMachine") != mark.machine_name,
        id => id != mark.machine_id,
    };
    let other_ran = s(extension, "runMachineId").is_empty() && last_other && last_run.is_some_and(|t| t > since);
    (other_running || other_ran).then(|| {
        let who = match s(extension, if other_running { "runMachine" } else { "lastMachine" }) {
            name if name.is_empty() => "another computer".to_owned(),
            name => format!("the computer {name}"),
        };
        let next = if mark.op == "Hydrate" {
            format!("Choose Continue hydrating here once {who} is done, to check what is there.")
        } else {
            format!("Run {} here again once {who} is done; what was not removed yet stays on this computer's record.", mark.op)
        };
        format!("Lab {} was run on {who} while this computer was asleep or offline, so this run stopped after the change under way: two computers must not work on the lab at once. {next}", mark.lab_id)
    })
}

/// This computer: a random id kept in the app's data folder, and its name.
pub fn machine() -> (String, String) {
    let dir = crate::profiles::data_dir();
    let path = dir.join("machine-id");
    // Read once: a file that cannot be read later (a virus scan holds it)
    // must not make this computer another one, whose own run it would refuse.
    static ID: std::sync::Mutex<Option<(std::path::PathBuf, String)>> = std::sync::Mutex::new(None);
    let mut known = ID.lock().unwrap_or_else(|broken| broken.into_inner());
    if let Some((_, id)) = known.as_ref().filter(|(of, _)| *of == path) {
        return (id.clone(), machine_name());
    }
    let id = match read_with_patience(&path) {
        Ok(text) if !text.trim().is_empty() => text.trim().to_owned(),
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            crate::activitylog::note("app", "", &format!("Could not read this computer's id ({e}). It uses another one until the app starts again."));
            uuid::Uuid::new_v4().to_string()
        }
        _ => {
            let id = uuid::Uuid::new_v4().to_string();
            let _ = crate::profiles::replace(&path, &id);
            id
        }
    };
    *known = Some((path, id.clone()));
    (id, machine_name())
}

/// A file another program holds for a moment is read again, a few times.
fn read_with_patience(path: &std::path::Path) -> std::io::Result<String> {
    let mut tries = 0;
    loop {
        match std::fs::read_to_string(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound && tries < 5 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            read => return read,
        }
    }
}

fn machine_name() -> String {
    if let Ok(name) = std::env::var("COMPUTERNAME") {
        if !name.trim().is_empty() {
            return name.trim().to_owned();
        }
    }
    #[cfg(target_os = "macos")]
    if let Ok(out) = std::process::Command::new("scutil").args(["--get", "ComputerName"]).output() {
        let name = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if !name.is_empty() {
            return name;
        }
    }
    let mut hostname = std::process::Command::new("hostname");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        hostname.creation_flags(crate::bootstrap::CREATE_NO_WINDOW);
    }
    hostname
        .output()
        .ok()
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "this computer".into())
}

/// The extension's whole body: an update replaces every property, so each
/// write carries the options too.
fn body(mark: &Mark, running: bool, now: DateTime<Utc>) -> Value {
    let stamp = now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    json!({
        "@odata.type": "microsoft.graph.openTypeExtension",
        "extensionName": EXTENSION,
        "runMachineId": if running { mark.machine_id.as_str() } else { "" },
        "runMachine": if running { mark.machine_name.as_str() } else { "" },
        "runOp": if running { mark.op.as_str() } else { "" },
        "runSince": if running { mark.since.as_str() } else { "" },
        "runBeat": if running { stamp.as_str() } else { "" },
        "options": mark.options.as_ref().and_then(|o| serde_json::to_string(o).ok()).unwrap_or_default(),
        "subscriptionId": mark.subscription_id,
        "subscriptionName": mark.subscription_name,
        "lastMachine": mark.machine_name,
        "lastMachineId": mark.machine_id,
        "lastRun": stamp,
    })
}

/// Writes the lab's record on its group: a change when the last read found
/// it, else a new one (a new group has none). Each falls back to the other
/// when the record went or appeared since that read.
async fn write(api: &dyn Api, group_id: &str, body: Value, exists: bool) -> Result<(), ApiError> {
    let (record, records) = (extension_url(group_id), format!("{GRAPH}/v1.0/groups/{group_id}/extensions"));
    let change = || api.call(Method::Patch, &record, Some(body.clone()));
    let create = || api.call(Method::Post, &records, Some(body.clone()));
    if exists {
        match change().await {
            Err(ApiError::NotFound(_)) => create().await.map(|_| ()),
            other => other.map(|_| ()),
        }
    } else {
        match create().await {
            Err(e) if e.status() == Some(409) => change().await.map(|_| ()),
            other => other.map(|_| ()),
        }
    }
}

/// What a run does when the tenant did not say whether another computer runs
/// the lab, or whether it holds another lab. An account or app that may not
/// read it goes on, with the reason in the log: waiting changes nothing, and
/// Dehydrate must stay possible. Any other failure passes, so the run is
/// refused for now: two runs at once can undo each other's work, and two labs
/// bill at once.
pub fn unread(lab_id: &str, error: &ApiError) -> Result<(), String> {
    // A sign-in that Microsoft no longer accepts (401) is not that: signing in again helps.
    if error.status() == Some(403) {
        crate::activitylog::note(lab_id, "", &format!("Could not read whether another computer runs this lab ({error}); going on without it."));
        return Ok(());
    }
    Err(format!("Nothing was started, because the app could not read whether another computer works on this tenant's lab just now. Try again in a few minutes. The reason: {error}"))
}

/// The lab group's id: from this computer's record, else found in the
/// tenant by its name and this lab's marker. None: the lab has no group.
pub(crate) async fn group_of(api: &dyn Api, lab_id: &str, recorded: Option<String>) -> Result<Option<String>, ApiError> {
    if let Some(id) = recorded {
        // A lab rebuilt from another computer has a new group: an id this
        // computer recorded earlier may be gone, and "gone" is not "free".
        match api.get_opt(&format!("{GRAPH}/v1.0/groups/{id}?$select=id")).await {
            Ok(None) => {}
            Ok(Some(_)) | Err(_) => return Ok(Some(id)),
        }
    }
    let name = naming::named(lab_id, format!("LAB-ME7-{lab_id}"));
    let groups = api.list(&format!("{GRAPH}/v1.0/groups?$filter=displayName%20eq%20'{name}'&$select=id,description")).await?;
    Ok(groups.into_iter().find(|g| s(g, "description") == sweep::group_marker(lab_id)).map(|g| s(&g, "id")))
}

struct Mark {
    lab_id: String,
    machine_id: String,
    machine_name: String,
    op: String,
    since: String,
    options: Option<LabOptions>,
    subscription_id: String,
    subscription_name: String,
    group: Mutex<Option<String>>,
    /// Another computer took the lab over: the mark in the tenant is its own now.
    taken: std::sync::atomic::AtomicBool,
}

impl Mark {
    /// Stops this run with its reason: the mark is no longer this computer's.
    fn give_up(&self, why: &str) {
        self.taken.store(true, std::sync::atomic::Ordering::SeqCst);
        crate::activitylog::note(&self.lab_id, "", why);
        let _ = crate::engine::stop::request_because(&self.lab_id, why);
    }
}

/// This computer's run mark on a lab. `end` clears it; until then it is
/// refreshed in the background.
pub struct RunMark {
    mark: Arc<Mark>,
    api: Arc<dyn Api>,
    beat: Option<tokio::task::JoinHandle<()>>,
}

/// Before Hydrate, Dehydrate or Save cost: refuses while another computer
/// runs this lab, or when that could not be read (see [`unread`]), then marks
/// the lab as running here. A mark that cannot be written does not stop the
/// run: the reason is logged.
pub async fn begin(api: Arc<dyn Api>, lab: &LabProfile, recorded_group: Option<String>, op: &str) -> Result<RunMark, String> {
    let lab_id = lab.lab_id.as_str();
    let (machine_id, machine_name) = machine();
    let now = Utc::now();
    let group = match group_of(api.as_ref(), lab_id, recorded_group).await {
        Ok(group) => group,
        Err(e) => {
            unread(lab_id, &e)?;
            None
        }
    };
    let mark = Arc::new(Mark {
        lab_id: lab_id.to_owned(),
        machine_id,
        machine_name,
        op: op.to_owned(),
        since: now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        options: lab.options.clone(),
        subscription_id: lab.subscription_id.clone(),
        subscription_name: lab.subscription_name.clone(),
        group: Mutex::new(group.clone()),
        taken: Default::default(),
    });
    if let Some(group) = &group {
        let exists = match read(api.as_ref(), group).await {
            Ok(Some(extension)) => {
                if let Some(busy) = busy_elsewhere(&extension, &mark.machine_id, now) {
                    return Err(busy);
                }
                true
            }
            Ok(None) => false,
            Err(e) => {
                unread(lab_id, &e)?;
                true
            }
        };
        if let Err(e) = write(api.as_ref(), group, body(&mark, true, now), exists).await {
            crate::activitylog::note(lab_id, "", &format!("Could not mark the lab as running in the tenant ({e}); going on without it."));
        }
    }
    // No other computer holds the lab now: a stop left by an earlier
    // takeover (or a deleted group) must not stop this run.
    if crate::engine::stop::taken(lab_id).is_some() {
        crate::engine::stop::clear(lab_id);
    }
    let beat = {
        let (mark, api) = (mark.clone(), api.clone());
        tokio::spawn(async move {
            // Wall-clock time: a monotonic clock stands still while a Mac
            // sleeps, so after waking the refresh is due within one tick.
            // Due at the first tick: a new lab has no group to mark before its
            // run makes one, and two computers that found the lab free in the
            // same moment then see each other.
            let mut refreshed = std::time::SystemTime::UNIX_EPOCH;
            loop {
                tokio::time::sleep(TICK).await;
                if refreshed.elapsed().unwrap_or_default() < BEAT {
                    continue;
                }
                match beat_once(api.as_ref(), &mark).await {
                    Beat::Again => {}
                    Beat::Done => refreshed = std::time::SystemTime::now(),
                    Beat::Stop => return,
                }
            }
        })
    };
    Ok(RunMark { mark, api, beat: Some(beat) })
}

/// What one refresh of the run mark came to.
#[derive(Debug, PartialEq)]
enum Beat {
    /// Nothing to mark yet, or the tenant could not be read: try at the next tick.
    Again,
    Done,
    /// Another computer took the lab, or the group went under a Hydrate: the run stops.
    Stop,
}

/// Refreshes this run's mark on the lab group, after reading it: after a
/// sleep or a lost network, another computer may have taken the lab over.
async fn beat_once(api: &dyn Api, mark: &Mark) -> Beat {
    let mut group = mark.group.lock().await;
    if group.is_none() {
        // A first run creates the group on the way: mark it once it exists.
        *group = group_of(api, &mark.lab_id, None).await.ok().flatten();
    }
    let Some(id) = group.clone() else { return Beat::Again };
    // A failed read writes nothing (the mark may be another computer's by
    // now) and is tried again at the next tick.
    let Ok(extension) = read(api, &id).await else { return Beat::Again };
    if let Some(taken) = extension.as_ref().and_then(|e| taken_over(e, mark, Utc::now())) {
        mark.give_up(&taken);
        return Beat::Stop;
    }
    let gone = || async { matches!(api.get_opt(&format!("{GRAPH}/v1.0/groups/{id}?$select=id")).await, Ok(None)) };
    // No mark where this run wrote one: the group may be gone. Look before
    // writing, so nothing is written to a group Dehydrate removed.
    let missing = extension.is_none() && gone().await;
    if !missing {
        match write(api, &id, body(mark, true, Utc::now()), extension.is_some()).await {
            Err(ApiError::NotFound(_)) => {}
            Err(ApiError::Failed(_) | ApiError::SignedOut(_)) => return Beat::Again,
            Ok(()) | Err(ApiError::Permission(_)) => return Beat::Done,
        }
    }
    // The group was deleted: by this run's own Dehydrate, by a rebuild on
    // another computer (look it up again), or by a Dehydrate on another
    // computer while this Hydrate slept.
    let gone = missing || gone().await;
    // Not looked up: keep the old id, and find out at the next tick.
    let Ok(now) = group_of(api, &mark.lab_id, None).await else { return Beat::Again };
    *group = now;
    if gone && group.is_none() && mark.op == "Hydrate" {
        mark.give_up(&format!(
            "The lab group {} was deleted while this run went on, probably by Dehydrate on another computer, so this run stopped. Choose Continue hydrating to build the lab again, or Find leftovers on the Dehydrate page to see what is left.",
            naming::named(&mark.lab_id, format!("LAB-ME7-{}", mark.lab_id))
        ));
        return Beat::Stop;
    }
    Beat::Done
}

/// Marks another lab as running while its objects are removed. What its
/// record in the tenant says about its options and subscription is kept, so
/// a computer that continues it later (if a delete is refused) still has them.
pub async fn begin_removal(api: Arc<dyn Api>, lab_id: &str) -> Result<RunMark, String> {
    // An unread record is not an empty one: the mark written here would
    // replace what it says.
    let refused = |e: ApiError| format!("Its record in the tenant could not be read: {e}");
    let group = match group_of(api.as_ref(), lab_id, None).await {
        // An account that may not read groups writes no mark either, and must
        // still be able to remove what it can.
        Err(e) if e.status() == Some(403) => None,
        found => found.map_err(refused)?,
    };
    let existing = match &group {
        Some(id) => read(api.as_ref(), id).await.map_err(refused)?,
        None => None,
    };
    let profile = LabProfile {
        lab_id: lab_id.to_owned(),
        options: existing.as_ref().and_then(options_of),
        subscription_id: existing.as_ref().map(|e| s(e, "subscriptionId")).unwrap_or_default(),
        subscription_name: existing.as_ref().map(|e| s(e, "subscriptionName")).unwrap_or_default(),
        ..LabProfile::default()
    };
    begin(api, &profile, group, "Remove lab objects").await
}

impl RunMark {
    /// After the run, however it ended: clears the mark and leaves the
    /// options of this run in the tenant for the next computer.
    pub async fn end(mut self) {
        if let Some(beat) = self.beat.take() {
            beat.abort();
        }
        // Another computer holds the lab now: its mark stays as it is.
        if self.mark.taken.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let mut group = self.mark.group.lock().await;
        if group.is_none() {
            *group = group_of(self.api.as_ref(), &self.mark.lab_id, None).await.ok().flatten();
        }
        if let Some(id) = group.as_ref() {
            // Clear only this computer's own mark (or none): never one that
            // another computer wrote meanwhile.
            let exists = match read(self.api.as_ref(), id).await {
                Ok(Some(extension)) => {
                    let holder = s(&extension, "runMachineId");
                    if !holder.is_empty() && holder != self.mark.machine_id {
                        return;
                    }
                    true
                }
                Err(e) => {
                    crate::activitylog::note(&self.mark.lab_id, "", &format!("Could not read the lab's run mark in the tenant ({e}); it lapses after {STALE_MINUTES} minutes."));
                    return;
                }
                Ok(None) => false,
            };
            match write(self.api.as_ref(), id, body(&self.mark, false, Utc::now()), exists).await {
                // The lab group is gone (Dehydrate deleted it): nothing is left to clear.
                Ok(()) | Err(ApiError::NotFound(_)) => {}
                Err(e) => crate::activitylog::note(&self.mark.lab_id, "", &format!("Could not clear the lab's run mark in the tenant ({e}); it lapses after {STALE_MINUTES} minutes.")),
            }
        }
    }
}

impl Drop for RunMark {
    fn drop(&mut self) {
        if let Some(beat) = self.beat.take() {
            beat.abort();
        }
    }
}

/// Another lab of this app in the tenant: what was seen of it, where its
/// Azure resources are, and whether a computer runs it now.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OtherLab {
    pub lab_id: String,
    /// What carries its marker, in words ("lab group LAB-ME7-x", "persona ...").
    pub seen: Vec<String>,
    /// The subscription of its resource group, when one was found.
    pub subscription_id: String,
    /// Set while another computer runs it: it is then never removed.
    pub running: Option<String>,
}

#[derive(Clone, Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct OtherLabs {
    pub labs: Vec<OtherLab>,
    /// Sources that could not be read: the list may be incomplete.
    pub unchecked: Vec<String>,
}

impl OtherLabs {
    /// Adds what was seen of lab `id`: once per lab, and each thing once.
    pub fn add(&mut self, id: &str, seen: String, subscription: &str) {
        let known = self.labs.iter().position(|l| l.lab_id.eq_ignore_ascii_case(id));
        let lab = match known {
            Some(i) => &mut self.labs[i],
            None => {
                self.labs.push(OtherLab { lab_id: id.to_owned(), seen: vec![], subscription_id: String::new(), running: None });
                self.labs.last_mut().expect("just pushed")
            }
        };
        if !lab.seen.contains(&seen) {
            lab.seen.push(seen);
        }
        if lab.subscription_id.is_empty() {
            lab.subscription_id = subscription.to_owned();
        }
    }
}

fn lab_of_marker(marker: &str) -> Option<String> {
    naming::id_after(marker, "ME7 Lab ").map(str::to_owned)
}

/// Labs of this app in the tenant other than `current`, found by their lab
/// group, their personas (also those in the recycle bin) and their tagged
/// resource groups in every subscription the account can read. Read only.
pub async fn others(api: &dyn Api, current: &str, default_domain: &str) -> OtherLabs {
    let mut found = OtherLabs::default();
    let (me, _) = machine();
    match find(api).await {
        Ok(groups) => {
            for lab in groups {
                let group = naming::named(&lab.lab_id, format!("LAB-ME7-{}", lab.lab_id));
                let seen = if lab.last_machine.is_empty() {
                    format!("lab group {group}")
                } else {
                    format!("lab group {group}, last run on {}", lab.last_machine)
                };
                found.add(&lab.lab_id, seen, &lab.subscription_id);
                match read(api, &lab.group_id).await {
                    Ok(extension) => {
                        let busy = extension.and_then(|e| busy_elsewhere(&e, &me, Utc::now()));
                        if let Some(other) = found.labs.iter_mut().find(|l| l.lab_id == lab.lab_id) {
                            other.running = busy;
                        }
                    }
                    Err(e) => found.unchecked.push(format!("Whether a computer runs lab {}: {e}", lab.lab_id)),
                }
            }
        }
        Err(e) => found.unchecked.push(format!("Entra groups: {e}")),
    }
    if !default_domain.is_empty() {
        for persona in PERSONAS {
            let upn = format!("{}@{default_domain}", persona.alias);
            match api.get_opt(&format!("{GRAPH}/v1.0/users/{upn}?$select=id,employeeType")).await {
                Ok(Some(user)) => {
                    if let Some(id) = lab_of_marker(&s(&user, "employeeType")) {
                        found.add(&id, format!("persona {upn}"), "");
                    }
                }
                Ok(None) => {}
                Err(e) => {
                    found.unchecked.push(format!("Entra user {upn}: {e}"));
                    break;
                }
            }
        }
    }
    match api.list(&format!("{GRAPH}/v1.0/directory/deletedItems/microsoft.graph.user?$select=id,userPrincipalName,employeeType")).await {
        Ok(users) => {
            for user in users {
                if let Some(id) = lab_of_marker(&s(&user, "employeeType")) {
                    found.add(&id, format!("deleted persona {} (recycle bin)", s(&user, "userPrincipalName")), "");
                }
            }
        }
        Err(e) => found.unchecked.push(format!("Deleted Entra users: {e}")),
    }
    let query = json!({ "query": "resourcecontainers | where type =~ 'microsoft.resources/subscriptions/resourcegroups' and (isnotempty(tags['me7lab']) or isnotempty(tags['e7lab'])) | project name, subscriptionId, lab = iff(isnotempty(tags['me7lab']), tostring(tags['me7lab']), tostring(tags['e7lab'])) | limit 500" });
    match api.call(Method::Post, &format!("{ARM}/providers/Microsoft.ResourceGraph/resources?api-version=2022-10-01"), Some(query)).await {
        Ok(result) => {
            let rows = result.get("data").and_then(Value::as_array);
            if rows.is_none() {
                found.unchecked.push("Azure resource groups: Azure Resource Graph's answer held no list.".into());
            }
            for row in rows.into_iter().flatten() {
                let id = s(row, "lab");
                if crate::engine::is_lab_id(&id) {
                    found.add(&id, format!("Azure resource group {}", s(row, "name")), &s(row, "subscriptionId"));
                }
            }
        }
        Err(e) => found.unchecked.push(format!("Azure resource groups: {e}")),
    }
    found.labs.retain(|l| !l.lab_id.eq_ignore_ascii_case(current));
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::ApiResponse;
    use async_trait::async_trait;

    struct Tenant {
        groups: Value,
        extension: Option<Value>,
        /// A persona that exists: its alias and the marker it carries.
        persona: Option<(&'static str, &'static str)>,
    }

    #[async_trait]
    impl Api for Tenant {
        async fn send(&self, _method: Method, url: &str, _body: Option<Value>) -> Result<ApiResponse, ApiError> {
            let not_found = json!({"error": {"code": "Request_ResourceNotFound", "message": "not found"}});
            let (status, body) = if url.contains("/users/") {
                match self.persona {
                    Some((alias, marker)) if url.contains(&format!("/users/{alias}@")) => (200, json!({"id": "u1", "employeeType": marker})),
                    _ => (404, not_found),
                }
            } else if url.contains("/extensions/") {
                match &self.extension {
                    Some(e) if url.contains("/groups/g-new/") => (200, e.clone()),
                    _ => (404, not_found),
                }
            } else {
                (200, self.groups.clone())
            };
            Ok(ApiResponse { status, body, ..Default::default() })
        }
    }

    fn options() -> LabOptions {
        crate::initial_options()
    }

    #[tokio::test]
    async fn finds_only_groups_marked_for_their_own_id_newest_first() {
        let mut saved = options();
        saved.region = "japaneast".into();
        let tenant = Tenant {
            groups: json!({"value": [
                {"id": "g-old", "displayName": "LAB-E7-aaa111", "description": sweep::group_marker("aaa111"), "createdDateTime": "2026-12-01T00:00:00Z"},
                {"id": "g-new", "displayName": "LAB-E7-bbb222", "description": sweep::group_marker("bbb222"), "createdDateTime": "2026-12-10T00:00:00Z"},
                {"id": "g-other", "displayName": "LAB-E7-ccc333", "description": sweep::group_marker("aaa111"), "createdDateTime": "2026-12-12T00:00:00Z"},
                {"id": "g-plain", "displayName": "LAB-E7-ddd444", "description": "Someone else's group", "createdDateTime": "2026-12-12T00:00:00Z"}
            ]}),
            extension: Some(json!({"extensionName": EXTENSION, "options": serde_json::to_string(&saved).unwrap(), "lastMachine": "MAC-1", "subscriptionId": "sub-1"})),
            persona: None,
        };
        let labs = find(&tenant).await.unwrap();
        assert_eq!(labs.iter().map(|l| l.lab_id.as_str()).collect::<Vec<_>>(), vec!["bbb222", "aaa111"]);
        assert_eq!(labs[0].options.as_ref().map(|o| o.region.as_str()), Some("japaneast"));
        assert_eq!(labs[0].last_machine, "MAC-1");
        assert_eq!(labs[0].subscription_id, "sub-1");
        assert_eq!(labs[1].options, None);
    }

    #[tokio::test]
    async fn the_tenant_lab_is_the_one_holding_the_personas_else_the_oldest() {
        let groups = json!({"value": [
            {"id": "g-old", "displayName": "LAB-E7-aaa111", "description": sweep::group_marker("aaa111"), "createdDateTime": "2026-12-01T00:00:00Z"},
            {"id": "g-new", "displayName": "LAB-E7-bbb222", "description": sweep::group_marker("bbb222"), "createdDateTime": "2026-12-10T00:00:00Z"}
        ]});
        let none = Tenant { groups: groups.clone(), extension: None, persona: None };
        assert_eq!(owner(&none, "contoso.com").await.unwrap().map(|l| l.lab_id), Some("aaa111".into()), "no personas: the oldest lab");
        let held = Tenant { groups: groups.clone(), extension: None, persona: Some(("lab-analyst", "E7 Lab bbb222")) };
        assert_eq!(owner(&held, "contoso.com").await.unwrap().map(|l| l.group_id), Some("g-new".into()), "the personas' lab wins");
        let orphan = Tenant { groups: json!({"value": []}), extension: None, persona: Some(("lab-secadmin", "E7 Lab ccc333")) };
        let lab = owner(&orphan, "contoso.com").await.unwrap().expect("personas hold the tenant");
        assert_eq!((lab.lab_id.as_str(), lab.group_id.as_str()), ("ccc333", ""));
        let someone = Tenant { groups: json!({"value": []}), extension: None, persona: Some(("lab-analyst", "Contractor")) };
        assert_eq!(owner(&someone, "contoso.com").await.unwrap(), None, "a user without the app's marker is not a lab");
    }

    /// Continuing a lab decides where Hydrate builds and Dehydrate looks: a
    /// record or a search that failed is never read as "nothing recorded".
    #[tokio::test]
    async fn where_the_lab_is_comes_from_its_record_or_a_search_that_answered() {
        use crate::api::FakeApi;
        let group = json!({"value": [{"id": "g1", "displayName": "LAB-E7-aaa111", "description": sweep::group_marker("aaa111"), "createdDateTime": "2026-12-01T00:00:00Z"}]});
        let busy = json!({"error": {"code": "ServiceUnavailable", "message": "busy"}});
        let read = |record: (u16, Value), search: Option<(u16, Value)>| {
            let api = FakeApi::new();
            api.expect(Method::Get, "startswith(displayName", 200, group.clone());
            api.expect(Method::Get, "/groups/g1/extensions/", record.0, record.1);
            if let Some((status, body)) = search {
                api.expect(Method::Post, "Microsoft.ResourceGraph/resources", status, body);
            }
            api
        };
        let place = |api: FakeApi| async move { place_of(&api, &find(&api).await.unwrap()[0]).await };
        let missing = (404, json!({"error": {"code": "ResourceNotFound", "message": "none"}}));
        assert!(place(read((503, busy.clone()), None)).await.unwrap_err().contains("busy"));
        assert!(place(read(missing.clone(), Some((503, busy)))).await.unwrap_err().contains("busy"));
        assert_eq!(place(read(missing.clone(), Some((200, json!({"data": [{"subscriptionId": "sub-1", "subscriptionName": "Lab"}]}))))).await, Ok(("sub-1".into(), "Lab".into())));
        assert_eq!(place(read(missing, Some((200, json!({"data": []}))))).await, Ok(Default::default()), "it has no Azure resources");
    }

    #[test]
    fn a_fresh_mark_of_another_computer_holds_the_lab() {
        let now = Utc::now();
        let mark = |machine: &str, minutes_ago: i64| {
            json!({
                "runMachineId": machine, "runMachine": "PC-2", "runOp": "Hydrate",
                "runSince": (now - Duration::minutes(40)).to_rfc3339(),
                "runBeat": (now - Duration::minutes(minutes_ago)).to_rfc3339()
            })
        };
        let busy = busy_elsewhere(&mark("other", 3), "me", now).expect("busy");
        assert!(busy.starts_with("Hydrate is running on the computer PC-2"), "{busy}");
        assert_eq!(busy_elsewhere(&mark("me", 3), "me", now), None, "its own mark never holds a computer");
        assert_eq!(busy_elsewhere(&mark("other", STALE_MINUTES + 1), "me", now), None, "a stale mark lapses");
        assert_eq!(busy_elsewhere(&json!({"runMachineId": "", "options": "{}"}), "me", now), None, "a cleared mark");
    }

    #[test]
    fn every_write_carries_the_options_and_a_cleared_mark_keeps_them() {
        let mark = Mark {
            lab_id: "abc123".into(),
            machine_id: "id-1".into(),
            machine_name: "PC-1".into(),
            op: "Dehydrate".into(),
            since: "2026-12-13T10:00:00Z".into(),
            options: Some(options()),
            subscription_id: "sub-1".into(),
            subscription_name: "Lab subscription".into(),
            group: Mutex::new(None),
            taken: Default::default(),
        };
        let now = Utc::now();
        let running = body(&mark, true, now);
        assert_eq!(running["runMachineId"], "id-1");
        assert_eq!(running["runOp"], "Dehydrate");
        let cleared = body(&mark, false, now);
        assert_eq!(cleared["runMachineId"], "");
        assert_eq!(cleared["lastMachine"], "PC-1");
        assert_eq!(options_of(&cleared), Some(options()));
        assert_eq!(cleared["subscriptionId"], "sub-1");
        assert_eq!(busy_elsewhere(&cleared, "someone", now), None);
    }
}

#[cfg(test)]
mod takeover_tests {
    use super::*;
    use crate::api::FakeApi;

    fn mark() -> Mark {
        Mark {
            lab_id: "abc123".into(),
            machine_id: "me".into(),
            machine_name: "LAPTOP".into(),
            op: "Hydrate".into(),
            since: "2026-12-17T09:00:00Z".into(),
            options: None,
            subscription_id: String::new(),
            subscription_name: String::new(),
            group: Mutex::new(None),
            taken: Default::default(),
        }
    }

    #[test]
    fn a_run_notices_another_computer_took_the_lab_while_it_slept() {
        let now = DateTime::parse_from_rfc3339("2026-12-17T09:40:00Z").unwrap().with_timezone(&Utc);
        // Running elsewhere now.
        let busy = json!({"runMachineId": "other", "runMachine": "DESKTOP", "runBeat": "2026-12-17T09:38:00Z", "runSince": "2026-12-17T09:30:00Z", "lastMachine": "DESKTOP", "lastRun": "2026-12-17T09:38:00Z"});
        assert!(taken_over(&busy, &mark(), now).is_some_and(|m| m.contains("DESKTOP")));
        // Ran and finished elsewhere after this run began (a Dehydrate, say).
        let ran = json!({"runMachineId": "", "lastMachine": "DESKTOP", "lastRun": "2026-12-17T09:35:00Z"});
        assert!(taken_over(&ran, &mark(), now).is_some());
        // This computer's own mark, or another computer's run from before this one began.
        let own = json!({"runMachineId": "me", "runMachine": "LAPTOP", "runBeat": "2026-12-17T09:35:00Z", "lastMachine": "LAPTOP", "lastRun": "2026-12-17T09:35:00Z"});
        assert!(taken_over(&own, &mark(), now).is_none());
        let earlier = json!({"runMachineId": "", "lastMachine": "DESKTOP", "lastRun": "2026-12-17T08:00:00Z"});
        assert!(taken_over(&earlier, &mark(), now).is_none());
        // Another computer with the same name is told apart by its id.
        let twin = json!({"runMachineId": "", "lastMachine": "LAPTOP", "lastMachineId": "other", "lastRun": "2026-12-17T09:35:00Z"});
        assert!(taken_over(&twin, &mark(), now).is_some());
        let mine = json!({"runMachineId": "", "lastMachine": "LAPTOP", "lastMachineId": "me", "lastRun": "2026-12-17T09:35:00Z"});
        assert!(taken_over(&mine, &mark(), now).is_none());
        // A Dehydrate is told to run again, not to continue hydrating.
        let dehydrate = Mark { op: "Dehydrate".into(), ..mark() };
        assert!(taken_over(&busy, &dehydrate, now).is_some_and(|m| m.contains("Run Dehydrate here again") && !m.contains("Continue hydrating")));
    }

    /// A tenant whose lab extension another computer holds.
    struct Held {
        writes: std::sync::Mutex<usize>,
    }

    #[async_trait::async_trait]
    impl Api for Held {
        async fn send(&self, method: Method, _url: &str, _body: Option<Value>) -> Result<crate::api::ApiResponse, ApiError> {
            if method != Method::Get {
                *self.writes.lock().unwrap() += 1;
            }
            Ok(crate::api::ApiResponse { status: 200, body: json!({"runMachineId": "other", "runMachine": "DESKTOP", "runBeat": Utc::now().to_rfc3339(), "lastMachineId": "other"}), ..Default::default() })
        }
    }

    /// A tenant whose lab group Dehydrate removed: every read is 404.
    struct Removed {
        calls: std::sync::Mutex<Vec<(Method, String)>>,
    }

    #[async_trait::async_trait]
    impl Api for Removed {
        async fn send(&self, method: Method, url: &str, _body: Option<Value>) -> Result<crate::api::ApiResponse, ApiError> {
            self.calls.lock().unwrap().push((method, url.to_owned()));
            if url.contains("groups?$filter") {
                return Ok(crate::api::ApiResponse { status: 200, body: json!({"value": []}), ..Default::default() });
            }
            Ok(crate::api::ApiResponse { status: 404, body: json!({"error": {"code": "Request_ResourceNotFound", "message": "not found"}}), ..Default::default() })
        }
    }

    #[tokio::test]
    async fn the_run_mark_is_not_written_to_a_group_dehydrate_removed() {
        let api = Removed { calls: Default::default() };
        let dehydrate = Mark { op: "Dehydrate".into(), lab_id: "gone01".into(), group: Mutex::new(Some("g1".into())), ..mark() };
        assert_eq!(beat_once(&api, &dehydrate).await, Beat::Done);
        assert!(api.calls.lock().unwrap().iter().all(|(m, _)| *m == Method::Get), "{:?}", api.calls.lock().unwrap());
        assert!(dehydrate.group.lock().await.is_none(), "the gone group is forgotten");
        // Next time there is nothing to mark, and nothing is written.
        assert_eq!(beat_once(&api, &dehydrate).await, Beat::Again);
        assert!(api.calls.lock().unwrap().iter().all(|(m, _)| *m == Method::Get));
        // Under a Hydrate, the group going means another computer's Dehydrate: the run stops.
        let hydrate = Mark { lab_id: "gone02".into(), group: Mutex::new(Some("g1".into())), ..mark() };
        assert_eq!(beat_once(&api, &hydrate).await, Beat::Stop);
        assert!(hydrate.taken.load(std::sync::atomic::Ordering::SeqCst));
        crate::engine::stop::clear("gone02");
    }

    /// "Could not read it" is not "nobody runs it": the run waits, unless the
    /// account may not read it at all. Nothing is written either way before
    /// that is known.
    #[tokio::test]
    async fn an_unread_run_mark_refuses_the_run_and_a_forbidden_one_does_not() {
        let api = |status: u16| {
            let api = FakeApi::lenient();
            api.expect(Method::Get, "groups/g1?$select=id", 200, json!({"id": "g1"})).expect(Method::Get, "groups/g1/extensions/", status, json!({"error": {"message": "no"}}));
            Arc::new(api)
        };
        let lab = LabProfile { lab_id: "unread1".into(), ..LabProfile::default() };
        let busy = api(503);
        let refused = begin(busy.clone(), &lab, Some("g1".into()), "Dehydrate").await.err().expect("refused");
        assert!(refused.starts_with("Nothing was started"), "{refused}");
        assert!(busy.calls.lock().unwrap().iter().all(|(m, _, _)| *m == Method::Get));
        assert!(begin(api(403), &lab, Some("g1".into()), "Dehydrate").await.is_ok(), "Dehydrate stays possible");
        assert!(begin(api(401), &lab, Some("g1".into()), "Save cost").await.is_err(), "a sign-in no longer accepted can be renewed");
        // A group that could not be looked up is not a group that is not there.
        let lost = FakeApi::lenient();
        lost.expect(Method::Get, "groups?$filter", 503, json!({"error": {"message": "busy"}}));
        assert!(begin(Arc::new(lost), &lab, None, "Hydrate").await.is_err());
        // Removing another lab must not write over a record it could not read.
        let removal = api(503);
        removal.expect(Method::Get, "groups?$filter", 200, json!({"value": [{"id": "g1", "description": sweep::group_marker("unread1")}]}));
        assert!(begin_removal(removal.clone(), "unread1").await.is_err());
        assert!(removal.calls.lock().unwrap().iter().all(|(m, _, _)| *m == Method::Get));
        // An account that may not read groups can still remove what it can.
        let no_groups = FakeApi::lenient();
        for _ in 0..2 {
            no_groups.expect(Method::Get, "groups?$filter", 403, json!({"error": {"message": "no"}}));
        }
        assert!(begin_removal(Arc::new(no_groups), "unread1").await.is_ok());
    }

    /// A lookup that fails while the group seems gone stops nothing: the next
    /// refresh finds out.
    #[tokio::test]
    async fn a_failed_lookup_of_the_group_does_not_stop_a_hydrate() {
        let api = FakeApi::lenient();
        api.expect(Method::Get, "groups?$filter", 503, json!({"error": {"message": "busy"}}));
        let hydrate = Mark { lab_id: "lost01".into(), group: Mutex::new(Some("g1".into())), ..mark() };
        assert_eq!(beat_once(&api, &hydrate).await, Beat::Again);
        assert_eq!(hydrate.group.lock().await.as_deref(), Some("g1"));
        assert!(!hydrate.taken.load(std::sync::atomic::Ordering::SeqCst));
    }

    /// A new lab group, with no record on it yet.
    struct Fresh {
        calls: std::sync::Mutex<Vec<(Method, String)>>,
    }

    #[async_trait::async_trait]
    impl Api for Fresh {
        async fn send(&self, method: Method, url: &str, _body: Option<Value>) -> Result<crate::api::ApiResponse, ApiError> {
            self.calls.lock().unwrap().push((method, url.to_owned()));
            let (status, body) = match method {
                Method::Get if url.contains("/extensions/") => (404, json!({"error": {"code": "ResourceNotFound", "message": "Extension with given id not found."}})),
                Method::Post => (201, json!({})),
                _ => (200, json!({"id": "g1"})),
            };
            Ok(crate::api::ApiResponse { status, body, ..Default::default() })
        }
    }

    #[tokio::test]
    async fn the_run_mark_on_a_new_group_is_made_without_trying_a_change_first() {
        let api = Fresh { calls: Default::default() };
        let hydrate = Mark { lab_id: "fresh01".into(), group: Mutex::new(Some("g1".into())), ..mark() };
        assert_eq!(beat_once(&api, &hydrate).await, Beat::Done);
        let calls = api.calls.lock().unwrap();
        assert!(!calls.iter().any(|(m, _)| *m == Method::Patch), "{calls:?}");
        assert_eq!(calls.iter().filter(|(m, u)| *m == Method::Post && u.ends_with("/groups/g1/extensions")).count(), 1, "{calls:?}");
    }

    #[tokio::test]
    async fn ending_a_run_never_clears_another_computers_mark() {
        let api = Arc::new(Held { writes: Default::default() });
        let run = RunMark { mark: Arc::new(Mark { group: Mutex::new(Some("g1".into())), ..mark() }), api: api.clone(), beat: None };
        run.end().await;
        assert_eq!(*api.writes.lock().unwrap(), 0, "the other computer's live mark stays");
        let taken = RunMark { mark: Arc::new(Mark { group: Mutex::new(Some("g1".into())), ..mark() }), api: api.clone(), beat: None };
        taken.mark.taken.store(true, std::sync::atomic::Ordering::SeqCst);
        taken.end().await;
        assert_eq!(*api.writes.lock().unwrap(), 0);
    }
}
