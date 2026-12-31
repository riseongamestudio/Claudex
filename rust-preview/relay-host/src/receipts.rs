//! Durable positive evidence for human messages. A reservation is never a
//! receipt, and neither a missing receipt nor a read failure authorizes replay.
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde_json::{Value, json};
use std::path::Path;
use uuid::Uuid;

fn identity(value: &Value) -> Result<String, String> {
    Uuid::parse_str(value.as_str().ok_or("invalid_receipt_id")?)
        .map(|id| id.to_string())
        .map_err(|_| "invalid_receipt_id".into())
}

fn epoch(value: &Value) -> Result<&str, String> {
    value
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 256 && !s.contains('\0'))
        .ok_or_else(|| "invalid_receipt_epoch".into())
}

fn accepted(body: &Value, reply: &Value) -> bool {
    reply["state"] == "accepted"
        && reply["accepted"] == true
        && reply["transport"] == "desktop-native"
        && reply["thread_id"] == body["thread_id"]
        && reply["operation_id"] == body["operation_id"]
        && matches!(
            reply["native_method"].as_str(),
            Some("turn/start" | "turn/steer")
        )
        && reply["turn_id"]
            .as_str()
            .is_some_and(|s| !s.is_empty() && s.len() <= 256 && !s.contains('\0'))
}

pub(super) fn record(path: &Path, body: &Value, reply: &Value) -> Result<(), String> {
    if !accepted(body, reply) {
        return Ok(());
    }
    let db = Connection::open(path).map_err(|_| "receipt_ledger")?;
    db.busy_timeout(std::time::Duration::from_secs(2))
        .map_err(|_| "receipt_ledger")?;
    record_in(&db, body, reply)
}

fn record_in(db: &Connection, body: &Value, reply: &Value) -> Result<(), String> {
    if !accepted(body, reply) {
        return Ok(());
    }
    let id = identity(&body["operation_id"])?;
    let thread = identity(&body["thread_id"])?;
    let original_epoch = epoch(&body["epoch"])?;
    // FULL applies before the accepted result can be returned to HTTP. Only
    // native result metadata is retained; no text, files or credentials.
    db.execute_batch("PRAGMA synchronous=FULL; CREATE TABLE IF NOT EXISTS confirmed_messages(operation_id TEXT PRIMARY KEY,thread_id TEXT NOT NULL,operation_epoch TEXT NOT NULL,native_method TEXT NOT NULL,turn_id TEXT NOT NULL);")
        .map_err(|_| "receipt_ledger")?;
    let reserved: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM submitted WHERE id=?)",
            [&id],
            |r| r.get(0),
        )
        .map_err(|_| "receipt_ledger")?;
    if !reserved {
        return Err("receipt_without_reservation".into());
    }
    db.execute(
        "INSERT INTO confirmed_messages(operation_id,thread_id,operation_epoch,native_method,turn_id) VALUES(?,?,?,?,?) ON CONFLICT(operation_id) DO NOTHING",
        params![id,thread,original_epoch,reply["native_method"].as_str(),reply["turn_id"].as_str()],
    ).map_err(|_| "receipt_ledger")?;
    let matches: bool = db.query_row(
        "SELECT thread_id=? AND operation_epoch=? AND native_method=? AND turn_id=? FROM confirmed_messages WHERE operation_id=?",
        params![thread,original_epoch,reply["native_method"].as_str(),reply["turn_id"].as_str(),id],
        |row| row.get(0),
    ).map_err(|_| "receipt_ledger")?;
    if !matches {
        return Err("receipt_identity_conflict".into());
    }
    Ok(())
}

pub(super) fn read(path: &Path, request: &Value) -> Result<Value, String> {
    // A receipt probe never creates, upgrades or reserves anything, even when
    // the native child is unavailable after a relay restart.
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|_| "receipt_unavailable")?;
    db.busy_timeout(std::time::Duration::from_millis(300))
        .map_err(|_| "receipt_unavailable")?;
    read_in(&db, request)
}

fn read_in(db: &Connection, request: &Value) -> Result<Value, String> {
    if request.as_object().is_none_or(|object| {
        object.keys().any(|key| {
            !matches!(
                key.as_str(),
                "epoch" | "thread_id" | "operation_id" | "operation_epoch"
            )
        })
    }) {
        return Err("invalid_receipt_request".into());
    }
    let thread = identity(&request["thread_id"])?;
    let id = identity(&request["operation_id"])?;
    let original_epoch = epoch(&request["operation_epoch"])?;
    let mut reply = json!({"receipt_schema":1,"thread_id":request["thread_id"],
        "operation_id":request["operation_id"],"operation_epoch":original_epoch,"receipt":null});
    let exists: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='confirmed_messages')", [], |row| row.get(0),
    ).map_err(|_| "receipt_unavailable")?;
    if !exists {
        return Ok(reply);
    }
    let found: Option<(String, String)> = db.query_row(
        "SELECT native_method,turn_id FROM confirmed_messages WHERE operation_id=? AND thread_id=? AND operation_epoch=?",
        params![id,thread,original_epoch],
        |row| Ok((row.get(0)?,row.get(1)?)),
    ).optional().map_err(|_| "receipt_unavailable")?;
    if let Some((method, turn)) = found {
        reply["receipt"] = json!("accepted");
        reply["native_method"] = json!(method);
        reply["turn_id"] = json!(turn);
    }
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (Connection, Value, Value) {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE submitted(id TEXT PRIMARY KEY);")
            .unwrap();
        let body = json!({"epoch":"original-epoch","thread_id":Uuid::new_v4().to_string(),"operation_id":Uuid::new_v4().to_string()});
        db.execute(
            "INSERT INTO submitted VALUES(?)",
            [body["operation_id"].as_str().unwrap()],
        )
        .unwrap();
        let reply = json!({"state":"accepted","accepted":true,"transport":"desktop-native",
            "thread_id":body["thread_id"],"operation_id":body["operation_id"],"native_method":"turn/start","turn_id":"native-turn"});
        (db, body, reply)
    }

    fn probe(body: &Value) -> Value {
        json!({"epoch":"new-epoch","thread_id":body["thread_id"],"operation_id":body["operation_id"],"operation_epoch":body["epoch"]})
    }

    #[test]
    fn reservation_and_absence_never_claim_acceptance_or_permission_to_retry() {
        let (db, body, _) = fixture();
        let before = db.total_changes();
        let reply = read_in(&db, &probe(&body)).unwrap();
        assert!(reply["receipt"].is_null());
        assert!(reply.get("retryable").is_none());
        assert!(reply.get("may_have_sent").is_none());
        assert_eq!(db.total_changes(), before);
        let tables: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tables, 1);
    }

    #[test]
    fn accepted_result_is_bound_to_thread_operation_and_original_epoch() {
        let (db, body, reply) = fixture();
        record_in(&db, &body, &reply).unwrap();
        record_in(&db, &body, &reply).unwrap();
        let request = probe(&body);
        assert_eq!(read_in(&db, &request).unwrap()["receipt"], "accepted");
        for key in ["thread_id", "operation_id", "operation_epoch"] {
            let mut wrong = request.clone();
            wrong[key] = json!(Uuid::new_v4().to_string());
            assert!(read_in(&db, &wrong).unwrap()["receipt"].is_null());
        }
        let mut duplicate = body.clone();
        duplicate["thread_id"] = json!(Uuid::new_v4().to_string());
        let mut other = reply.clone();
        other["thread_id"] = duplicate["thread_id"].clone();
        assert!(record_in(&db, &duplicate, &other).is_err());
        assert!(read_in(&db, &probe(&duplicate)).unwrap()["receipt"].is_null());
    }

    #[test]
    fn uncertain_rejected_wrong_identity_and_non_message_results_are_not_recorded() {
        for (key, value) in [
            ("state", json!("uncertain")),
            ("accepted", json!(false)),
            ("thread_id", json!(Uuid::new_v4().to_string())),
            ("operation_id", json!(Uuid::new_v4().to_string())),
            ("native_method", json!("thread/goal/set")),
            ("turn_id", Value::Null),
            ("transport", json!("other")),
        ] {
            let (db, body, mut reply) = fixture();
            reply[key] = value;
            record_in(&db, &body, &reply).unwrap();
            assert!(read_in(&db, &probe(&body)).unwrap()["receipt"].is_null());
        }
    }

    #[test]
    fn durable_receipt_survives_reopen_and_readonly_probe_cannot_submit() {
        let path = std::env::temp_dir().join(format!("relay-receipt-{}.sqlite", Uuid::new_v4()));
        let (_, body, reply) = fixture();
        {
            let db = Connection::open(&path).unwrap();
            db.execute_batch("CREATE TABLE submitted(id TEXT PRIMARY KEY);")
                .unwrap();
            db.execute(
                "INSERT INTO submitted VALUES(?)",
                [body["operation_id"].as_str().unwrap()],
            )
            .unwrap();
        }
        record(&path, &body, &reply).unwrap();
        assert_eq!(read(&path, &probe(&body)).unwrap()["receipt"], "accepted");
        let mut invalid = probe(&body);
        invalid["text"] = json!("must never submit");
        assert!(read(&path, &invalid).is_err());
        std::fs::remove_file(path).unwrap();
    }
}
