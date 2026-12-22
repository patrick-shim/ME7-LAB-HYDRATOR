//! The sign-in kept on this computer: the refresh token in the system
//! credential store (the window's, and `cli sign-in --remember`), and a
//! session resumed from it.

use crate::{readiness, AppState, ConnectedSession};
use crate::auth::{AuthConfig, AuthSession, Resource};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

const KEYRING_SERVICE: &str = "E7LabHydrator";

/// Credential Manager holds at most 2560 bytes per entry, and Entra refresh
/// tokens are often longer, so the token is split over numbered entries.
const CHUNK: usize = 2000;

const MAX_CHUNKS: usize = 16;

fn keyring_entry(lab_id: &str, part: usize) -> Result<keyring::Entry, String> {
    keyring::Entry::new(KEYRING_SERVICE, &format!("refresh:{lab_id}:{part}")).map_err(|e| format!("System credential store: {e}"))
}

/// Two sets of chunks ("generations") and a manifest naming the complete
/// one: an interrupted save leaves the previous token whole.
fn generation_entry(lab_id: &str, generation: u8, part: usize) -> Result<keyring::Entry, String> {
    keyring::Entry::new(KEYRING_SERVICE, &format!("refresh:{lab_id}:g{generation}:{part}")).map_err(|e| format!("System credential store: {e}"))
}

fn manifest_entry(lab_id: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(KEYRING_SERVICE, &format!("refresh:{lab_id}:manifest")).map_err(|e| format!("System credential store: {e}"))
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
        if let Err(error) = WRITES.store(&lab_id, ticket, || write_refresh_token(&lab_id, &token)) {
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
    /// there; Ok(false) when it was dropped.
    pub(crate) fn store(&self, lab_id: &str, ticket: u64, write: impl FnOnce() -> Result<(), String>) -> Result<bool, String> {
        let mut written = self.written.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if written.get(lab_id).is_some_and(|&last| last > ticket) {
            return Ok(false);
        }
        write()?;
        written.insert(lab_id.to_owned(), ticket);
        Ok(true)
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
fn mac_entry(lab_id: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(KEYRING_SERVICE, &format!("refresh:{lab_id}:mac")).map_err(|e| format!("System credential store: {e}"))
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
    WRITES.store(lab_id, ticket, || write_refresh_token(lab_id, token)).map(|_| ())
}

fn write_refresh_token(lab_id: &str, token: &str) -> Result<(), String> {
    if cfg!(target_os = "macos") {
        mac_entry(lab_id)?.set_password(token).map_err(|e| format!("System credential store: {e}"))?;
        // The split form of an earlier version, if any, goes.
        if manifest_entry(lab_id)?.get_password().is_ok() || keyring_entry(lab_id, 0)?.get_secret().is_ok() {
            forget_chunks(lab_id)?;
        }
        return Ok(());
    }
    let parts = split_secret(token);
    if parts.len() >= MAX_CHUNKS {
        return Err("The sign-in token is too large to store.".into());
    }
    let current = manifest_entry(lab_id)?.get_password().ok().as_deref().and_then(parse_manifest).map(|(g, _, _)| g);
    let next = match current { Some(0) => 1, _ => 0 };
    for (i, part) in parts.iter().enumerate() {
        generation_entry(lab_id, next, i)?.set_secret(part).map_err(|e| format!("System credential store: {e}"))?;
    }
    // The switch: only now does the new token count.
    manifest_entry(lab_id)?
        .set_password(&format!("{next}:{}:{}", parts.len(), checksum(token.as_bytes())))
        .map_err(|e| format!("System credential store: {e}"))?;
    for i in 0..MAX_CHUNKS {
        let _ = generation_entry(lab_id, 1 - next, i)?.delete_credential();
        let _ = keyring_entry(lab_id, i)?.delete_credential();
    }
    for i in parts.len()..MAX_CHUNKS {
        let _ = generation_entry(lab_id, next, i)?.delete_credential();
    }
    Ok(())
}

/// The remembered sign-in: None when there is none, an error when the
/// credential store has one but refused it.
pub(crate) fn load_refresh(lab_id: &str) -> Result<Option<String>, String> {
    if cfg!(target_os = "macos") {
        match mac_entry(lab_id)?.get_password() {
            Ok(token) if !token.is_empty() => return Ok(Some(token)),
            Ok(_) | Err(keyring::Error::NoEntry) => {}
            Err(_) => return Err(KEYCHAIN_REFUSED.into()),
        }
    }
    Ok(load_chunks(lab_id))
}

fn load_chunks(lab_id: &str) -> Option<String> {
    if let Some((generation, count, sum)) = manifest_entry(lab_id).ok()?.get_password().ok().as_deref().and_then(parse_manifest) {
        let mut bytes = Vec::new();
        for i in 0..count {
            bytes.extend(generation_entry(lab_id, generation, i).ok()?.get_secret().ok()?);
        }
        return (checksum(&bytes) == sum).then(|| String::from_utf8(bytes).ok()).flatten().filter(|t| !t.is_empty());
    }
    // Stored before 0.3.18: one set of chunks.
    let mut bytes = Vec::new();
    for i in 0..MAX_CHUNKS {
        match keyring_entry(lab_id, i).ok()?.get_secret() {
            Ok(part) => bytes.extend(part),
            Err(_) => break,
        }
    }
    String::from_utf8(bytes).ok().filter(|t| !t.is_empty())
}

pub(crate) fn forget_refresh(lab_id: &str) -> Result<(), String> {
    WRITES
        .store(lab_id, WRITES.ticket(), || {
            if cfg!(target_os = "macos") {
                let _ = mac_entry(lab_id)?.delete_credential();
            }
            forget_chunks(lab_id)
        })
        .map(|_| ())
}

fn forget_chunks(lab_id: &str) -> Result<(), String> {
    let _ = manifest_entry(lab_id)?.delete_credential();
    for i in 0..MAX_CHUNKS {
        let _ = keyring_entry(lab_id, i)?.delete_credential();
        let _ = generation_entry(lab_id, 0, i)?.delete_credential();
        let _ = generation_entry(lab_id, 1, i)?.delete_credential();
    }
    Ok(())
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
    *state.session.lock().await = Some(ConnectedSession { lab_id: lab_id.into(), auth, info, remember });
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

/// Store the rotated refresh token after work that may have refreshed it.
/// A credential store that refuses (a keychain that locked during a long
/// run) is said in a line and never ends the command: its result, and the
/// check of what still bills, come after this.
pub(super) async fn save_rotated(state: &AppState, lab_id: &str) -> Result<(), String> {
    if let Some(session) = state.session.lock().await.as_ref() {
        if let Err(e) = store_refresh(lab_id, &session.auth) {
            println!("NOTE The renewed sign-in could not be kept on this computer ({e}). This command's result stands. If the next command asks you to sign in, run: cli sign-in --lab {lab_id} --remember");
        }
    }
    Ok(())
}
