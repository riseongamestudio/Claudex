//! Preserve the full shared JSON preference record, editing only retry fields.
use super::{Result, relay};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde_json::{Value, json};
use std::path::Path;
#[derive(Clone, Copy, Default)]
pub struct Prefs {
    pub retry: bool,
    pub retry_since_ms: i64,
}
pub fn sandbox() -> bool {
    std::env::args().any(|a| {
        matches!(
            a.as_str(),
            "--demo" | "--smoke" | "--demo-html" | "--sync-fixture"
        )
    })
}
pub fn load() -> Result<Prefs> {
    if sandbox() {
        return Ok(Prefs::default());
    }
    let path = relay::base()?.join("rust-preview/preferences.sqlite");
    if !path.try_exists().map_err(|_| "preferences_unavailable")? {
        return Ok(Prefs::default());
    }
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|_| "preferences_unavailable")?;
    db.busy_timeout(std::time::Duration::from_millis(250))
        .map_err(|_| "preferences_unavailable")?;
    let raw: Option<String> = db
        .query_row("SELECT value FROM settings WHERE id=1", [], |r| r.get(0))
        .optional()
        .map_err(|_| "preferences_unavailable")?;
    let Some(raw) = raw else {
        return Ok(Prefs::default());
    };
    let value: Value = serde_json::from_str(&raw).map_err(|_| "preferences_invalid")?;
    if !value.is_object() {
        return Err("preferences_invalid".into());
    }
    Ok(Prefs {
        retry: match value.get("retry") {
            None => false,
            Some(v) => v.as_bool().ok_or("preferences_invalid")?,
        },
        retry_since_ms: match value.get("retry_since_ms") {
            None => 0,
            Some(v) => v.as_i64().ok_or("preferences_invalid")?,
        },
    })
}
pub fn write_at(root: &Path, prefs: Prefs) -> Result<()> {
    std::fs::create_dir_all(root).map_err(|_| "preferences_unavailable")?;
    let mut db =
        Connection::open(root.join("preferences.sqlite")).map_err(|_| "preferences_unavailable")?;
    db.busy_timeout(std::time::Duration::from_millis(500))
        .map_err(|_| "preferences_unavailable")?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS settings(id INTEGER PRIMARY KEY CHECK(id=1),value TEXT NOT NULL)").map_err(|_|"preferences_unavailable")?;
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|_| "preferences_unavailable")?;
    let raw: Option<String> = tx
        .query_row("SELECT value FROM settings WHERE id=1", [], |r| r.get(0))
        .optional()
        .map_err(|_| "preferences_unavailable")?;
    let mut value: Value = raw
        .map(|s| serde_json::from_str(&s))
        .transpose()
        .map_err(|_| "preferences_invalid")?
        .unwrap_or_else(|| json!({}));
    if !value.is_object() {
        return Err("preferences_invalid".into());
    }
    value["retry"] = json!(prefs.retry);
    value["retry_since_ms"] = json!(prefs.retry_since_ms);
    tx.execute(
        "INSERT OR REPLACE INTO settings(id,value) VALUES(1,?)",
        [value.to_string()],
    )
    .map_err(|_| "preferences_unavailable")?;
    tx.commit().map_err(|_| "preferences_unavailable".into())
}
