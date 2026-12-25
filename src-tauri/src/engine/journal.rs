//! Durable local record of everything a lab created or changed. Dehydration
//! replays it backwards; a second hydration reads it to avoid duplicates.
//! Only identifiers and prior settings are stored here, never tokens or passwords.

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;
use std::sync::Mutex;

/// How to reverse one recorded change.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Change {
    /// An object the lab created. `purge_url`, when set, removes it from the
    /// Entra recycle bin after deletion so a later lab can reuse the name.
    Created { label: String, delete_url: String, purge_url: Option<String> },
    /// A setting the lab changed. Restored with `restore_method` only if the
    /// current value at `url` still matches `applied` (drift protection).
    Patched { label: String, url: String, restore_method: String, prior: Value, applied: Value, compare_keys: Vec<String> },
    /// A directory role granted through PIM; undone with an adminRemove request.
    RoleAssigned { label: String, principal_id: String, role_definition_id: String },
    /// Something the user did in a portal; the app can only remind them.
    Manual { label: String, undo_hint: String, portal_url: String },
    /// An object about to be created whose id Microsoft has not given yet.
    /// Recorded before the request, so a crash or a lost answer cannot leave
    /// an object nobody removes: undo finds it again by its name. `find_url`
    /// returns the object or a list; `name_field`/`name` pick the lab's item
    /// from a list; `{id}` in the urls is replaced by each match's id.
    Pending { label: String, find_url: String, name_field: Option<String>, name: Option<String>, delete_url: String, purge_url: Option<String> },
}

impl Change {
    pub fn label(&self) -> &str {
        match self {
            Change::Created { label, .. }
            | Change::Patched { label, .. }
            | Change::RoleAssigned { label, .. }
            | Change::Manual { label, .. }
            | Change::Pending { label, .. } => label,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: i64,
    pub step_id: String,
    pub change: Change,
    pub created_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    Pending,
    Running,
    Done,
    WaitingForUser,
    Failed,
    Skipped,
}

impl StepState {
    fn as_str(&self) -> &'static str {
        match self {
            StepState::Pending => "pending",
            StepState::Running => "running",
            StepState::Done => "done",
            StepState::WaitingForUser => "waiting_for_user",
            StepState::Failed => "failed",
            StepState::Skipped => "skipped",
        }
    }

    fn parse(value: &str) -> Self {
        match value {
            "running" => StepState::Running,
            "done" => StepState::Done,
            "waiting_for_user" => StepState::WaitingForUser,
            "failed" => StepState::Failed,
            "skipped" => StepState::Skipped,
            _ => StepState::Pending,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepRecord {
    pub step_id: String,
    pub state: StepState,
    pub message: String,
    pub updated_at: String,
}

pub struct Journal {
    conn: Mutex<Connection>,
}

/// Grants another computer gave that Dehydrate could not check: kept after
/// a full dehydration (unlike the other outputs), so the next Dehydrate
/// checks them again once the lab group and its list are gone.
pub const GRANTS_TO_CHECK: &str = "grantsToCheck";

fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

fn db<E: std::fmt::Display>(e: E) -> String {
    format!("Local lab journal error: {e}")
}

impl Journal {
    /// The database, also after a panic elsewhere held it: SQLite keeps its
    /// own state whole, so the record stays usable.
    fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(db)?;
        }
        Self::init(Connection::open(path).map_err(db)?)
    }

    pub fn in_memory() -> Result<Self, String> {
        Self::init(Connection::open_in_memory().map_err(db)?)
    }

    fn init(conn: Connection) -> Result<Self, String> {
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             CREATE TABLE IF NOT EXISTS entries (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                lab_id TEXT NOT NULL, step_id TEXT NOT NULL,
                change TEXT NOT NULL, created_at TEXT NOT NULL,
                undone INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE IF NOT EXISTS steps (
                lab_id TEXT NOT NULL, step_id TEXT NOT NULL,
                state TEXT NOT NULL, message TEXT NOT NULL, updated_at TEXT NOT NULL,
                PRIMARY KEY (lab_id, step_id));
             CREATE TABLE IF NOT EXISTS outputs (
                lab_id TEXT NOT NULL, key TEXT NOT NULL, value TEXT NOT NULL,
                PRIMARY KEY (lab_id, key));",
        )
        .map_err(db)?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    pub fn record(&self, lab_id: &str, step_id: &str, change: &Change) -> Result<i64, String> {
        let conn = self.conn();
        conn.execute(
            "INSERT INTO entries (lab_id, step_id, change, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![lab_id, step_id, serde_json::to_string(change).map_err(db)?, now()],
        )
        .map_err(db)?;
        Ok(conn.last_insert_rowid())
    }

    /// Entries not yet undone, oldest first.
    pub fn open_entries(&self, lab_id: &str) -> Result<Vec<Entry>, String> {
        let conn = self.conn();
        let mut stmt = conn
            .prepare("SELECT id, step_id, change, created_at FROM entries WHERE lab_id = ?1 AND undone = 0 ORDER BY id")
            .map_err(db)?;
        let rows = stmt
            .query_map(params![lab_id], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?, row.get::<_, String>(3)?))
            })
            .map_err(db)?;
        let mut entries = Vec::new();
        for row in rows {
            let (id, step_id, change, created_at) = row.map_err(db)?;
            entries.push(Entry { id, step_id, change: serde_json::from_str(&change).map_err(db)?, created_at });
        }
        Ok(entries)
    }

    /// Whether anything was ever recorded for the lab: a change, undone or
    /// not, or a step.
    pub fn knows(&self, lab_id: &str) -> Result<bool, String> {
        self.conn()
            .query_row("SELECT EXISTS(SELECT 1 FROM entries WHERE lab_id = ?1) OR EXISTS(SELECT 1 FROM steps WHERE lab_id = ?1)", params![lab_id], |row| row.get(0))
            .map_err(db)
    }

    /// Whether the lab has undone a change of its own (not a tenant-wide
    /// one): it was built and then removed, at least in part.
    pub fn undid_own(&self, lab_id: &str) -> Result<bool, String> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT id, step_id, change, created_at FROM entries WHERE lab_id = ?1 AND undone = 1").map_err(db)?;
        let rows = stmt
            .query_map(params![lab_id], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?, row.get::<_, String>(3)?)))
            .map_err(db)?;
        for row in rows {
            let (id, step_id, change, created_at) = row.map_err(db)?;
            let Ok(change) = serde_json::from_str(&change) else { continue };
            if !super::is_tenant_wide(&Entry { id, step_id, change, created_at }) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Replaces a recorded change, for example a pending create once
    /// Microsoft has answered with the new object's id.
    pub fn replace(&self, entry_id: i64, change: &Change) -> Result<(), String> {
        self.conn()
            .execute("UPDATE entries SET change = ?2 WHERE id = ?1", params![entry_id, serde_json::to_string(change).map_err(db)?])
            .map_err(db)?;
        Ok(())
    }

    /// Closes an entry whose change Microsoft refused, so it was never made.
    /// Kept apart from undone entries (state 2) so the record stays truthful.
    pub fn discard(&self, entry_id: i64) -> Result<(), String> {
        self.conn()
            .execute("UPDATE entries SET undone = 2 WHERE id = ?1", params![entry_id])
            .map_err(db)?;
        Ok(())
    }

    pub fn mark_undone(&self, entry_id: i64) -> Result<(), String> {
        self.conn()
            .execute("UPDATE entries SET undone = 1 WHERE id = ?1", params![entry_id])
            .map_err(db)?;
        Ok(())
    }

    pub fn set_step(&self, lab_id: &str, step_id: &str, state: StepState, message: &str) -> Result<(), String> {
        self.conn()
            .execute(
                "INSERT INTO steps (lab_id, step_id, state, message, updated_at) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(lab_id, step_id) DO UPDATE SET state = ?3, message = ?4, updated_at = ?5",
                params![lab_id, step_id, state.as_str(), message, now()],
            )
            .map_err(db)?;
        Ok(())
    }

    pub fn steps(&self, lab_id: &str) -> Result<Vec<StepRecord>, String> {
        let conn = self.conn();
        let mut stmt = conn
            .prepare("SELECT step_id, state, message, updated_at FROM steps WHERE lab_id = ?1")
            .map_err(db)?;
        let rows = stmt
            .query_map(params![lab_id], |row| {
                Ok(StepRecord {
                    step_id: row.get(0)?,
                    state: StepState::parse(&row.get::<_, String>(1)?),
                    message: row.get(2)?,
                    updated_at: row.get(3)?,
                })
            })
            .map_err(db)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(db)
    }

    pub fn step_state(&self, lab_id: &str, step_id: &str) -> Result<StepState, String> {
        let conn = self.conn();
        let state: Option<String> = conn
            .query_row("SELECT state FROM steps WHERE lab_id = ?1 AND step_id = ?2", params![lab_id, step_id], |r| r.get(0))
            .optional()
            .map_err(db)?;
        Ok(state.map(|s| StepState::parse(&s)).unwrap_or(StepState::Pending))
    }

    pub fn set_output(&self, lab_id: &str, key: &str, value: &str) -> Result<(), String> {
        self.conn()
            .execute(
                "INSERT INTO outputs (lab_id, key, value) VALUES (?1, ?2, ?3)
                 ON CONFLICT(lab_id, key) DO UPDATE SET value = ?3",
                params![lab_id, key, value],
            )
            .map_err(db)?;
        Ok(())
    }

    pub fn delete_output(&self, lab_id: &str, key: &str) -> Result<(), String> {
        self.conn().execute("DELETE FROM outputs WHERE lab_id = ?1 AND key = ?2", params![lab_id, key]).map_err(db)?;
        Ok(())
    }

    /// Moves the grants a Dehydrate could not check from one lab id to
    /// another (a lab continued or built again under another id), next to
    /// what that lab already lists, so its next Dehydrate checks them.
    pub fn move_grants_to_check(&self, from: &str, to: &str) -> Result<(), String> {
        let Some(mine) = self.output(from, GRANTS_TO_CHECK)? else { return Ok(()) };
        let mut all: Vec<String> = self.output(to, GRANTS_TO_CHECK)?.map(|v| v.split_whitespace().map(str::to_owned).collect()).unwrap_or_default();
        for key in mine.split_whitespace() {
            if !all.iter().any(|k| k == key) {
                all.push(key.to_owned());
            }
        }
        self.set_output(to, GRANTS_TO_CHECK, &all.join(" "))?;
        self.delete_output(from, GRANTS_TO_CHECK)
    }

    pub fn output(&self, lab_id: &str, key: &str) -> Result<Option<String>, String> {
        self.conn()
            .query_row("SELECT value FROM outputs WHERE lab_id = ?1 AND key = ?2", params![lab_id, key], |r| r.get(0))
            .optional()
            .map_err(db)
    }

    pub fn outputs(&self, lab_id: &str) -> Result<Vec<(String, String)>, String> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT key, value FROM outputs WHERE lab_id = ?1 ORDER BY key").map_err(db)?;
        let rows = stmt.query_map(params![lab_id], |r| Ok((r.get(0)?, r.get(1)?))).map_err(db)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(db)
    }

    /// The labs that have output `key`, with its value.
    pub fn labs_with_output(&self, key: &str) -> Result<Vec<(String, String)>, String> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT lab_id, value FROM outputs WHERE key = ?1 ORDER BY lab_id").map_err(db)?;
        let rows = stmt.query_map(params![key], |r| Ok((r.get(0)?, r.get(1)?))).map_err(db)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(db)
    }

    /// Hand a recorded change over to another lab, so that lab's dehydrate
    /// removes it later instead of this one removing it now.
    pub fn transfer(&self, entry_id: i64, to_lab: &str) -> Result<(), String> {
        self.conn().execute("UPDATE entries SET lab_id = ?1 WHERE id = ?2", params![to_lab, entry_id]).map_err(db)?;
        Ok(())
    }

    /// Removes step and output state after a full dehydration, except the
    /// grants still to check. Entries stay as history.
    pub fn reset_lab(&self, lab_id: &str) -> Result<(), String> {
        // Both or neither: outputs without their steps would mislead the next run.
        let mut conn = self.conn();
        let all = conn.transaction().map_err(db)?;
        all.execute("DELETE FROM steps WHERE lab_id = ?1", params![lab_id]).map_err(db)?;
        all.execute("DELETE FROM outputs WHERE lab_id = ?1 AND key <> ?2", params![lab_id, GRANTS_TO_CHECK]).map_err(db)?;
        all.commit().map_err(db)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn entries_round_trip_and_undo_hides_them() {
        let journal = Journal::in_memory().unwrap();
        let change = Change::Created { label: "Group".into(), delete_url: "https://graph.microsoft.com/v1.0/groups/1".into(), purge_url: None };
        let id = journal.record("lab", "lab-group", &change).unwrap();
        journal.record("other", "x", &Change::Manual { label: "m".into(), undo_hint: "h".into(), portal_url: "p".into() }).unwrap();
        let open = journal.open_entries("lab").unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].change, change);
        journal.mark_undone(id).unwrap();
        assert!(journal.open_entries("lab").unwrap().is_empty());
    }

    #[test]
    fn step_state_and_outputs_upsert() {
        let journal = Journal::in_memory().unwrap();
        assert_eq!(journal.step_state("lab", "s").unwrap(), StepState::Pending);
        journal.set_step("lab", "s", StepState::Running, "").unwrap();
        journal.set_step("lab", "s", StepState::Done, "ok").unwrap();
        assert_eq!(journal.step_state("lab", "s").unwrap(), StepState::Done);
        journal.set_output("lab", "groupId", "a").unwrap();
        journal.set_output("lab", "groupId", "b").unwrap();
        assert_eq!(journal.output("lab", "groupId").unwrap().as_deref(), Some("b"));
        let patched = Change::Patched { label: "p".into(), url: "u".into(), restore_method: "PATCH".into(), prior: json!({"a": 1}), applied: json!({"a": 2}), compare_keys: vec!["a".into()] };
        journal.record("lab", "s", &patched).unwrap();
        journal.reset_lab("lab").unwrap();
        assert!(journal.steps("lab").unwrap().is_empty());
        assert_eq!(journal.open_entries("lab").unwrap().len(), 1);
    }
}
