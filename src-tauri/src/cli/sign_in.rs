//! The sign-in kept on this computer: the refresh token in the system
//! credential store (the window's, and `cli sign-in --remember`), and a
//! session resumed from it.

use crate::{readiness, AppState, ConnectedSession};
use crate::auth::{AuthConfig, AuthSession, Resource};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

/// The name the entries are kept under in the credential store.
const KEYRING_SERVICE: &str = "ME7LabHydrator";
/// The name up to 1.0.61. A sign-in kept under it is still read, and moves to
/// today's name with the first save (each renewed token is one).
const EARLIER_SERVICE: &str = "E7LabHydrator";

/// Credential Manager holds at most 2560 bytes per entry, and Entra refresh
/// tokens are often longer, so the token is split over numbered entries.
const CHUNK: usize = 2000;

const MAX_CHUNKS: usize = 16;

fn keyring_entry(service: &str, lab_id: &str, part: usize) -> Result<keyring::Entry, String> {
    keyring::Entry::new(service, &format!("refresh:{lab_id}:{part}")).map_err(store_error)
}

/// What the credential store said, as a sentence of the app's.
fn store_error(error: keyring::Error) -> String {
    format!("System credential store: {error}")
}

/// Removes one entry. One that is not there is as good as removed; one the
/// store would not remove is an error, so nothing is called forgotten that
/// is still kept.
fn delete(entry: &keyring::Entry) -> Result<(), String> {
    match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(error) => Err(store_error(error)),
    }
}

/// What an entry holds, None when there is none.
fn found<T>(read: keyring::Result<T>) -> Result<Option<T>, String> {
    match read {
        Ok(value) => Ok(Some(value)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(error) => Err(store_error(error)),
    }
}

/// Two sets of chunks ("generations") and a manifest naming the complete
/// one: an interrupted save leaves the previous token whole.
fn generation_entry(service: &str, lab_id: &str, generation: u8, part: usize) -> Result<keyring::Entry, String> {
    keyring::Entry::new(service, &format!("refresh:{lab_id}:g{generation}:{part}")).map_err(store_error)
}

fn manifest_entry(service: &str, lab_id: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(service, &format!("refresh:{lab_id}:manifest")).map_err(store_error)
}

/// FNV-1a: detects a token assembled from mixed or missing chunks.
pub(crate) fn checksum(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x100000001b3))
}

/// "generation:count:checksum"
pub(crate) fn parse_manifest(text: &str) -> Option<(u8, usize, u64)> {
    let mut parts = text.split(':');
    let generation = parts.next()?.parse().ok()?;
    let count = parts.next()?.parse().ok()?;
    let sum = parts.next()?.parse().ok()?;
    (generation <= 1 && count > 0 && count < MAX_CHUNKS).then_some((generation, count, sum))
}

pub(crate) fn split_secret(secret: &str) -> Vec<&[u8]> {
    secret.as_bytes().chunks(CHUNK).collect()
}

fn store_refresh(lab_id: &str, session: &AuthSession) -> Result<(), String> {
    let Some(token) = session.export_refresh_token() else { return Ok(()) };
    store_refresh_token(lab_id, &token)
}

/// Writes a renewed token, but only over a sign-in that is still kept: the
/// window, or `cli forget-sign-ins` (the uninstaller's), may have forgotten it
/// from outside the process that renews it. Ok(false) when none was kept.
fn renew_kept(lab_id: &str, token: &str) -> Result<bool, String> {
    let kept = load_refresh(lab_id)?.is_some();
    if kept {
        write_refresh_token(lab_id, token)?;
    }
    Ok(kept)
}

/// A refresh token Microsoft rotated, saved again so the kept sign-in stays
/// the newest. Off the async thread: the macOS Keychain can stop to ask.
pub(crate) fn keep_rotated(lab_id: &str, token: Option<String>) {
    let Some(token) = token else { return };
    let lab_id = lab_id.to_owned();
    if tokio::runtime::Handle::try_current().is_err() {
        return;
    }
    // Numbered now, written later: a save that waited behind a newer one, or
    // behind Sign out, is dropped instead of bringing an old sign-in back.
    let ticket = WRITES.ticket();
    tokio::task::spawn_blocking(move || {
        if let Err(error) = WRITES.store(&lab_id, ticket, || renew_kept(&lab_id, &token)) {
            crate::activitylog::note(&lab_id, "", &format!("Could not save the renewed sign-in on this computer: {error}"));
        }
    });
}

/// Saves and forgets of the kept sign-in, one at a time and in the order
/// they were asked for. Several token renewals can finish at once, and two
/// saves running together would mix their chunks; a save that runs after a
/// newer save or a Sign out of the same lab is dropped.
pub(crate) struct WriteOrder {
    next: AtomicU64,
    written: Mutex<BTreeMap<String, u64>>,
}

pub(crate) static WRITES: WriteOrder = WriteOrder::new();

impl WriteOrder {
    pub(crate) const fn new() -> Self {
        Self { next: AtomicU64::new(1), written: Mutex::new(BTreeMap::new()) }
    }

    /// The place of a save or forget asked for now.
    pub(crate) fn ticket(&self) -> u64 {
        self.next.fetch_add(1, Ordering::SeqCst)
    }

    /// Runs `write` for the lab unless something newer was already written
    /// there. `write` says whether it wrote; Ok(false) when nothing was written.
    pub(crate) fn store(&self, lab_id: &str, ticket: u64, write: impl FnOnce() -> Result<bool, String>) -> Result<bool, String> {
        let mut written = self.written.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if written.get(lab_id).is_some_and(|&last| last > ticket) {
            return Ok(false);
        }
        let wrote = write()?;
        if wrote {
            written.insert(lab_id.to_owned(), ticket);
        }
        Ok(wrote)
    }
}

/// A sign-in remembered for one lab id now serves another: this computer
/// continues the tenant's lab under that lab's id.
pub(crate) fn move_refresh(from: &str, to: &str) {
    if let Ok(Some(token)) = load_refresh(from) {
        if store_refresh_token(to, &token).is_ok() {
            let _ = forget_refresh(from);
        }
    }
}

/// macOS: one Keychain item, which has no size limit. The app is not signed
/// with an Apple Developer ID, so after each update macOS asks once per item
/// before the new version may read it: one item means one question.
fn mac_entry(service: &str, lab_id: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(service, &format!("refresh:{lab_id}:mac")).map_err(store_error)
}

/// Said when the Keychain holds the sign-in but would not hand it over.
pub(crate) const KEYCHAIN_REFUSED: &str = "macOS did not let the command line read its saved sign-in from your Keychain. After each app update macOS asks again, because the app is not signed with an Apple Developer ID. Run the command in Terminal on the Mac itself and choose Always Allow, or run cli sign-in --lab <id> --remember again.";

fn store_refresh_token(lab_id: &str, token: &str) -> Result<(), String> {
    store_refresh_token_at(lab_id, token, WRITES.ticket())
}

/// The place of a save asked for now and written later: taken when the
/// window's sign-in is published, so a Sign out after it wins.
pub(crate) fn save_ticket() -> u64 {
    WRITES.ticket()
}

/// Saves the kept sign-in in the place `ticket` gave it: dropped if a newer
/// save or a forget was written meanwhile.
pub(crate) fn store_refresh_token_at(lab_id: &str, token: &str, ticket: u64) -> Result<(), String> {
    WRITES.store(lab_id, ticket, || write_refresh_token(lab_id, token).map(|()| true)).map(|_| ())
}

fn write_refresh_token(lab_id: &str, token: &str) -> Result<(), String> {
    write_today(lab_id, token)?;
    // The new one counts from here on, so one that will not go does no harm.
    let _ = forget_in(EARLIER_SERVICE, lab_id);
    Ok(())
}

fn write_today(lab_id: &str, token: &str) -> Result<(), String> {
    if cfg!(target_os = "macos") {
        mac_entry(KEYRING_SERVICE, lab_id)?.set_password(token).map_err(store_error)?;
        // The split form of an earlier version, if any, goes.
        if manifest_entry(KEYRING_SERVICE, lab_id)?.get_password().is_ok() || keyring_entry(KEYRING_SERVICE, lab_id, 0)?.get_secret().is_ok() {
            forget_chunks(KEYRING_SERVICE, lab_id)?;
        }
        return Ok(());
    }
    let parts = split_secret(token);
    if parts.len() >= MAX_CHUNKS {
        return Err("The sign-in token is too large to store.".into());
    }
    let current = found(manifest_entry(KEYRING_SERVICE, lab_id)?.get_password())?.as_deref().and_then(parse_manifest).map(|(g, _, _)| g);
    let next = match current { Some(0) => 1, _ => 0 };
    for (i, part) in parts.iter().enumerate() {
        generation_entry(KEYRING_SERVICE, lab_id, next, i)?.set_secret(part).map_err(store_error)?;
    }
    // The switch: only now does the new token count.
    manifest_entry(KEYRING_SERVICE, lab_id)?
        .set_password(&format!("{next}:{}:{}", parts.len(), checksum(token.as_bytes())))
        .map_err(store_error)?;
    for i in 0..MAX_CHUNKS {
        let _ = generation_entry(KEYRING_SERVICE, lab_id, 1 - next, i)?.delete_credential();
        let _ = keyring_entry(KEYRING_SERVICE, lab_id, i)?.delete_credential();
    }
    for i in parts.len()..MAX_CHUNKS {
        let _ = generation_entry(KEYRING_SERVICE, lab_id, next, i)?.delete_credential();
    }
    Ok(())
}

/// The remembered sign-in: None when there is none, an error when the
/// credential store has one but refused it.
pub(crate) fn load_refresh(lab_id: &str) -> Result<Option<String>, String> {
    match load_from(KEYRING_SERVICE, lab_id)? {
        Some(token) => Ok(Some(token)),
        None => load_from(EARLIER_SERVICE, lab_id),
    }
}

fn load_from(service: &str, lab_id: &str) -> Result<Option<String>, String> {
    if cfg!(target_os = "macos") {
        match mac_entry(service, lab_id)?.get_password() {
            Ok(token) if !token.is_empty() => return Ok(Some(token)),
            Ok(_) | Err(keyring::Error::NoEntry) => {}
            Err(_) => return Err(KEYCHAIN_REFUSED.into()),
        }
    }
    load_chunks(service, lab_id)
}

fn load_chunks(service: &str, lab_id: &str) -> Result<Option<String>, String> {
    let mut bytes = Vec::new();
    if let Some((generation, count, sum)) = found(manifest_entry(service, lab_id)?.get_password())?.as_deref().and_then(parse_manifest) {
        for i in 0..count {
            bytes.extend(found(generation_entry(service, lab_id, generation, i)?.get_secret())?.unwrap_or_default());
        }
        // A chunk that is missing or of another save: as if none were kept.
        if checksum(&bytes) != sum {
            return Ok(None);
        }
    } else {
        // Stored before 0.3.18: one set of chunks.
        for i in 0..MAX_CHUNKS {
            let Some(part) = found(keyring_entry(service, lab_id, i)?.get_secret())? else { break };
            bytes.extend(part);
        }
    }
    Ok(String::from_utf8(bytes).ok().filter(|token| !token.is_empty()))
}

/// Forgets the kept sign-in. An error when the credential store kept any of
/// it: nothing may then say that it is forgotten.
pub(crate) fn forget_refresh(lab_id: &str) -> Result<(), String> {
    // The Defender window's own sign-in goes with it.
    let defender = crate::portal_sign_in::forget(lab_id);
    WRITES
        .store(lab_id, WRITES.ticket(), || first_error([KEYRING_SERVICE, EARLIER_SERVICE].into_iter().map(|service| forget_in(service, lab_id))).map(|()| true))
        .and(defender)
}

fn forget_in(service: &str, lab_id: &str) -> Result<(), String> {
    if cfg!(target_os = "macos") {
        delete(&mac_entry(service, lab_id)?)?;
    }
    forget_chunks(service, lab_id)
}

/// Every entry is tried, also after one the store would not remove.
fn forget_chunks(service: &str, lab_id: &str) -> Result<(), String> {
    let mut entries = vec![manifest_entry(service, lab_id)?];
    for i in 0..MAX_CHUNKS {
        entries.extend([keyring_entry(service, lab_id, i)?, generation_entry(service, lab_id, 0, i)?, generation_entry(service, lab_id, 1, i)?]);
    }
    first_error(entries.iter().map(delete))
}

/// Goes through all of them, then says the first that failed.
pub(super) fn first_error(results: impl Iterator<Item = Result<(), String>>) -> Result<(), String> {
    let mut first = Ok(());
    for result in results {
        first = first.and(result);
    }
    first
}

pub(super) async fn connect(state: &AppState, lab_id: &str, mut auth: AuthSession, remember: bool) -> Result<Value, String> {
    let graph = auth.access_token(Resource::Graph).await?;
    let info = readiness::get_profile(&state.client, &graph, auth.requested_tenant()).await?;
    if remember {
        store_refresh(lab_id, &auth)?;
    }
    let mut profile = state.profiles.get(lab_id)?;
    profile.tenant_id = info.tenant_id.clone();
    profile.tenant_name = info.tenant_name.clone();
    profile.default_domain = info.default_domain.clone();
    state.profiles.upsert(profile)?;
    let summary = json!({ "user": info.user_principal_name, "tenantId": info.tenant_id, "defaultDomain": info.default_domain });
    *state.session.lock().await = Some(ConnectedSession::new(lab_id, auth, info, remember));
    Ok(summary)
}

pub(super) fn auth_config(state: &AppState, lab_id: &str) -> Result<AuthConfig, String> {
    let profile = state.profiles.get(lab_id)?;
    if profile.client_id.is_empty() {
        return Err("Run setup first.".into());
    }
    Ok(AuthConfig { tenant: profile.tenant, client_id: profile.client_id })
}

pub(super) async fn resume(state: &AppState, lab_id: &str) -> Result<(), String> {
    let token = load_refresh(lab_id)?.ok_or("No stored sign-in for this lab. Sign in once in the app window (it keeps the sign-in), or run: cli sign-in --lab <id> --remember")?;
    // A registration that is gone: the way on is two commands, not a button.
    let auth = AuthSession::resume(auth_config(state, lab_id)?, token).await.map_err(|e| super::output::for_command_line(&e, Some(lab_id)))?;
    connect(state, lab_id, auth, true).await.map(|_| ())
}

/// Store the rotated refresh token after work that may have refreshed it,
/// unless the sign-in was forgotten while the command ran.
/// A credential store that refuses (a keychain that locked during a long
/// run) is said in a line and never ends the command: its result, and the
/// check of what still bills, come after this.
pub(super) async fn save_rotated(state: &AppState, lab_id: &str) -> Result<(), String> {
    if let Some(session) = state.session.lock().await.as_ref() {
        let token = session.auth.export_refresh_token();
        if let Some(Err(e)) = token.map(|token| WRITES.store(lab_id, WRITES.ticket(), || renew_kept(lab_id, &token))) {
            println!("NOTE The renewed sign-in could not be kept on this computer ({e}). This command's result stands. If the next command asks you to sign in, run: cli sign-in --lab {lab_id} --remember");
        }
    }
    Ok(())
}
