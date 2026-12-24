//! Read-only latest-turn failure metadata. Never inspect chat/tool text or
//! replay retry operations. A ledger error describes a retry, not the session.
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde_json::Value;
use std::{collections::HashSet, path::Path};

pub struct Snapshot {
    db: Option<Connection>,
    settled: HashSet<String>,
}
impl Snapshot {
    pub fn open(home: &Path) -> Self {
        let db = Connection::open_with_flags(
            home.join("thread_history_1.sqlite"),
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .ok();
        if let Some(db) = &db {
            let _ = db.busy_timeout(std::time::Duration::from_millis(50));
        }
        Self {
            db,
            settled: HashSet::new(),
        }
    }

    /// One indexed lookup per catalog id in a single read statement. These
    /// terminal statuses have neither a failure label nor active compaction.
    /// Never infer "inactive" here: the rollout may already have a newer start.
    /// Keep the byte-offset check and every nonterminal/error lookup live.
    pub fn prefetch_settled<'a>(&mut self, ids: impl Iterator<Item = &'a str>) {
        self.settled.clear();
        let Some(db) = self.db.as_ref() else { return };
        let Ok(mut query) = db.prepare(
            "SELECT i.value FROM json_each(?1) AS i WHERE
            (SELECT t.status FROM thread_turns AS t WHERE t.thread_id=i.value
             ORDER BY t.rollout_ordinal DESC LIMIT 1)
              IN ('completed','interrupted','aborted','cancelled','canceled')",
        ) else {
            return;
        };
        let Ok(keys) = serde_json::to_string(&ids.collect::<Vec<_>>()) else {
            return;
        };
        let Ok(rows) = query.query_map([keys], |r| r.get::<_, String>(0)) else {
            return;
        };
        // On schema differences, contention or a partial query, use the
        // ordinary per-session path for this scan. Never retain a prior batch.
        self.settled = rows.collect::<rusqlite::Result<_>>().unwrap_or_default();
    }
    pub fn failure(&self, id: &str, active: Option<bool>, since: Option<i64>) -> String {
        if self.settled.contains(id) {
            return String::new();
        }
        self.read(id, active, since).unwrap_or_default()
    }
    /// Match the latest task_started to an authoritative terminal rollout span.
    /// Missing metadata is inconclusive; no process guesses or age limits.
    pub fn terminal_at(&self, id: &str, boundary_offset: Option<u64>) -> bool {
        let Some(offset) = boundary_offset.and_then(|n| i64::try_from(n).ok()) else {
            return false;
        };
        let Some(db) = &self.db else {
            return false;
        };
        db.query_row(
            "SELECT status IN ('completed','failed','error','systemError','interrupted','aborted','cancelled','canceled') AND rollout_byte_offset>=0 AND rollout_byte_offset<=?2 AND rollout_end_byte_offset>?2 FROM thread_turns WHERE thread_id=?1 ORDER BY rollout_ordinal DESC LIMIT 1",
            rusqlite::params![id, offset],
            |r| r.get::<_, Option<bool>>(0),
        ).ok().flatten().unwrap_or(false)
    }
    /// Actual projected ContextCompaction lifecycle, never summary/user text.
    /// A newer turn, terminal turn, completed item or engine restart clears it.
    pub fn compacting(&self, id: &str, engine_started: Option<i64>) -> bool {
        if self.settled.contains(id) {
            return false;
        }
        self.read_compacting(id, engine_started).unwrap_or(false)
    }
    fn read_compacting(&self, id: &str, engine_started: Option<i64>) -> Option<bool> {
        if engine_started == Some(i64::MAX) {
            return Some(false);
        }
        let db = self.db.as_ref()?;
        let (turn,status):(String,String) = db.query_row(
            "SELECT turn_id,status FROM thread_turns WHERE thread_id=?1 ORDER BY rollout_ordinal DESC LIMIT 1",
            [id],|r|Ok((r.get(0)?,r.get(1)?))
        ).optional().ok()??;
        if !matches!(status.as_str(), "inProgress" | "running" | "active") {
            return Some(false);
        }
        // Use the actual turn index; bound inspection to the newest metadata.
        // No item_json (possibly message contents) is loaded or parsed.
        let mut query=db.prepare_cached("SELECT started_at_ms,completed_at_ms FROM (SELECT item_type,started_at_ms,completed_at_ms,updated_at_ordinal FROM thread_items WHERE thread_id=?1 AND turn_id=?2 ORDER BY updated_at_ordinal DESC LIMIT 256) WHERE item_type='contextCompaction' ORDER BY updated_at_ordinal DESC LIMIT 1").ok()?;
        let item: Option<(Option<i64>, Option<i64>)> = query
            .query_row(rusqlite::params![id, turn], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()
            .ok()?;
        let Some((Some(started), completed)) = item else {
            return Some(false);
        };
        if started <= 0 || completed.is_some_and(|at| at > 0) {
            return Some(false);
        }
        if engine_started.is_some_and(|at| millis(started) < millis(at)) {
            return Some(false);
        }
        // A lost engine/terminal event cannot leave a permanent spinner. This
        // is only a display freshness bound; expiry never asserts completion.
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_millis() as i64;
        Some((0..=30 * 60 * 1000).contains(&now.saturating_sub(millis(started))))
    }
    fn read(&self, id: &str, active: Option<bool>, since: Option<i64>) -> Option<String> {
        let db = self.db.as_ref()?;
        // The actual projection has an index on (thread_id, rollout_ordinal).
        // Extract ONLY structured enum metadata inside SQLite: error.message,
        // additionalDetails and thread_items.item_json never leave the DB.
        let mut query = db
            .prepare_cached(
                "SELECT status,started_at,completed_at,
             CASE WHEN length(error_json)<=65536 AND json_valid(error_json) THEN
               coalesce(json_extract(error_json,'$.codexErrorInfo'),
                        json_extract(error_json,'$.codex_error_info'),
                        json_extract(error_json,'$.code')) END
             FROM thread_turns WHERE thread_id=?1 ORDER BY rollout_ordinal DESC LIMIT 1",
            )
            .ok()?;
        let row = query
            .query_row([id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<i64>>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            })
            .optional()
            .ok()??;
        if !matches!(row.0.as_str(), "failed" | "error" | "systemError") {
            return Some(String::new());
        }
        let ended = row.2.or(row.1).map(millis);
        // A restarted/recovered turn can reach the rollout before the DB
        // projection catches up. Existing lifecycle metadata, not tool error
        // output or retry attempts, establishes newer live progress.
        if active == Some(true) && since.is_none_or(|at| ended.is_none_or(|end| millis(at) > end)) {
            return Some(String::new());
        }
        let code = row
            .3
            .map(|raw| serde_json::from_str(&raw).unwrap_or(Value::String(raw)))
            .unwrap_or(Value::Null);
        Some(code_label(&code).into())
    }
}
fn millis(at: i64) -> i64 {
    if at > 100_000_000_000 {
        at
    } else {
        at.saturating_mul(1000)
    }
}
/// Fixed display labels only. Unknown/native messages are never echoed.
pub fn code_label(code: &Value) -> &'static str {
    let code = match code {
        Value::String(code) => code.as_str(),
        Value::Object(code) if code.len() == 1 => {
            code.keys().next().map(String::as_str).unwrap_or("")
        }
        _ => "",
    };
    // Codex writes the same code as usageLimitExceeded in its history and as
    // usage_limit_exceeded in the rollout: compare without case or separators.
    let code: String = code
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    match code.as_str() {
        "usagelimit" | "usagelimitreached" | "usagelimitexceeded" => "Hết hạn mức sử dụng",
        "ratelimit" | "ratelimitexceeded" => "Giới hạn tần suất yêu cầu",
        "contextwindowexceeded" => "Vượt giới hạn ngữ cảnh",
        "serveroverloaded" => "Máy chủ quá tải",
        "internalservererror" => "Lỗi máy chủ",
        "httpconnectionfailed" | "connectionfailed" | "networkerror" => "Lỗi kết nối",
        "responsetoomanyfailedattempts" => "Thử lại nhiều lần không được",
        "streamdisconnected"
        | "streamdisconnection"
        | "responsestreamdisconnected"
        | "streamerror" => "Luồng phản hồi bị gián đoạn",
        "unauthorized" | "authenticationerror" => "Lỗi xác thực",
        "badrequest" | "invalidrequest" => "Yêu cầu không hợp lệ",
        "responsetoolong" => "Phản hồi vượt giới hạn",
        "cyberpolicy" => "Bị chặn theo chính sách",
        _ => "Phiên dừng do lỗi",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Snapshot {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE thread_turns(thread_id TEXT,rollout_ordinal INTEGER,status TEXT,error_json TEXT,started_at INTEGER,completed_at INTEGER,turn_id TEXT DEFAULT 'turn',rollout_byte_offset INTEGER,rollout_end_byte_offset INTEGER); CREATE INDEX latest ON thread_turns(thread_id,rollout_ordinal);").unwrap();
        Snapshot {
            db: Some(db),
            settled: HashSet::new(),
        }
    }
    fn add(s: &Snapshot, ordinal: i64, status: &str, code: &str) {
        s.db.as_ref()
            .unwrap()
            .execute(
                "INSERT INTO thread_turns(thread_id,rollout_ordinal,status,error_json,started_at,completed_at) VALUES('thread',?1,?2,?3,1700000000000,1700000005000)",
                rusqlite::params![ordinal, status, code],
            )
            .unwrap();
    }
    #[test]
    fn terminal_lifecycle_matches_exact_rollout_not_unrelated_engine() {
        let s = fixture();
        add(&s, 1, "completed", "null");
        s.db.as_ref()
            .unwrap()
            .execute(
                "UPDATE thread_turns SET rollout_byte_offset=100,rollout_end_byte_offset=300",
                [],
            )
            .unwrap();
        assert!(s.terminal_at("thread", Some(100)));
        assert!(s.terminal_at("thread", Some(299)));
        assert!(!s.terminal_at("thread", Some(99)));
        assert!(!s.terminal_at("thread", Some(300)));
        assert!(!s.terminal_at("thread", None));
        assert!(!s.terminal_at("absent", Some(100)));
        add(&s, 2, "inProgress", "null");
        assert!(!s.terminal_at("thread", Some(100)));
        add(&s, 3, "interrupted", "null");
        assert!(!s.terminal_at("thread", Some(100)));
        assert!(
            !Snapshot {
                db: None,
                settled: HashSet::new()
            }
            .terminal_at("thread", Some(100))
        );
    }
    #[test]
    fn latest_turn_and_recovery_clear_terminal_failure() {
        let s = fixture();
        add(
            &s,
            1,
            "failed",
            r#"{"codexErrorInfo":{"httpConnectionFailed":{"httpStatusCode":503}},"message":"private content"}"#,
        );
        assert_eq!(
            s.failure("thread", Some(false), Some(1700000000)),
            "Lỗi kết nối"
        );
        assert_eq!(s.failure("thread", Some(true), Some(1700000006)), "");
        assert_eq!(s.failure("thread", Some(true), Some(1700000006000)), "");
        assert_eq!(
            s.failure("thread", Some(true), Some(1700000000)),
            "Lỗi kết nối"
        );
        assert_eq!(
            code_label(&Value::String("streamDisconnection".into())),
            "Luồng phản hồi bị gián đoạn"
        );
        add(&s, 2, "inProgress", r#"{"codexErrorInfo":"usageLimit"}"#);
        assert_eq!(s.failure("thread", Some(true), Some(1700000000)), "");
        add(&s, 3, "completed", r#"{"codexErrorInfo":"usageLimit"}"#);
        assert_eq!(s.failure("thread", Some(false), None), "");
    }
    #[test]
    fn codes_codex_really_writes_have_a_reason() {
        for (code, label) in [
            (
                serde_json::json!("usageLimitExceeded"),
                "Hết hạn mức sử dụng",
            ),
            (
                serde_json::json!("usage_limit_exceeded"),
                "Hết hạn mức sử dụng",
            ),
            (
                serde_json::json!({"responseTooManyFailedAttempts":{"httpStatusCode":429}}),
                "Thử lại nhiều lần không được",
            ),
            (
                serde_json::json!({"httpConnectionFailed":{"httpStatusCode":504}}),
                "Lỗi kết nối",
            ),
        ] {
            assert_eq!(code_label(&code), label);
        }
    }
    #[test]
    fn interruption_unknown_code_and_missing_database_are_safe() {
        let s = fixture();
        add(&s, 1, "interrupted", r#"{"code":"usageLimit"}"#);
        assert_eq!(s.failure("thread", Some(false), None), "");
        add(
            &s,
            2,
            "failed",
            r#"{"code":"private code","message":"do not display"}"#,
        );
        assert_eq!(s.failure("thread", Some(false), None), "Phiên dừng do lỗi");
        assert_eq!(
            Snapshot {
                db: None,
                settled: HashSet::new()
            }
            .failure("thread", Some(false), None),
            ""
        );
        assert_eq!(s.failure("absent", Some(false), None), "");
    }
    #[test]
    fn batch_only_skips_settled_turns_and_refreshes_every_scan() {
        let mut s = fixture();
        add(&s, 1, "completed", "null");
        s.prefetch_settled(["thread", "missing"].into_iter());
        assert_eq!(s.settled, HashSet::from(["thread".to_owned()]));
        assert!(!s.compacting("thread", None));
        assert_eq!(s.failure("thread", Some(false), None), "");
        s.db.as_ref()
            .unwrap()
            .execute(
                "UPDATE thread_turns SET rollout_byte_offset=5,rollout_end_byte_offset=9",
                [],
            )
            .unwrap();
        assert!(s.terminal_at("thread", Some(6)));
        assert!(!s.terminal_at("thread", Some(10)));
        add(&s, 2, "systemError", r#"{"code":"networkError"}"#);
        s.prefetch_settled(["thread"].into_iter());
        assert!(s.settled.is_empty());
        assert_eq!(s.failure("thread", Some(false), None), "Lỗi kết nối");
        add(&s, 3, "inProgress", "null");
        s.prefetch_settled(["thread"].into_iter());
        assert!(s.settled.is_empty());
        add(&s, 4, "cancelled", "null");
        s.prefetch_settled(["thread"].into_iter());
        assert!(s.settled.contains("thread"));
        s.db.as_ref()
            .unwrap()
            .execute("DROP TABLE thread_turns", [])
            .unwrap();
        s.prefetch_settled(["thread"].into_iter());
        assert!(s.settled.is_empty());
    }
    #[test]
    fn tool_error_table_does_not_become_a_turn_failure() {
        let s = fixture();
        add(&s, 1, "completed", "null");
        s.db.as_ref().unwrap().execute_batch("CREATE TABLE thread_items(item_json TEXT); INSERT INTO thread_items VALUES('{\"error\":\"tool failed\"}');").unwrap();
        assert_eq!(s.failure("thread", Some(false), None), "");
    }
    #[test]
    fn compaction_lifecycle_is_structured_fresh_and_terminal_safe() {
        let s = fixture();
        let db = s.db.as_ref().unwrap();
        db.execute_batch("CREATE TABLE thread_items(thread_id TEXT,turn_id TEXT,item_type TEXT,started_at_ms INTEGER,completed_at_ms INTEGER,updated_at_ordinal INTEGER);").unwrap();
        add(&s, 1, "inProgress", "null");
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        db.execute(
            "INSERT INTO thread_items VALUES('thread','turn','contextCompaction',?1,NULL,2)",
            [now - 1000],
        )
        .unwrap();
        assert!(s.compacting("thread", Some((now - 2000) / 1000)));
        assert!(!s.compacting("thread", Some(i64::MAX)));
        assert!(!s.compacting("thread", Some(now + 1000)));
        db.execute("UPDATE thread_items SET completed_at_ms=?1", [now])
            .unwrap();
        assert!(!s.compacting("thread", None));
        db.execute("UPDATE thread_items SET completed_at_ms=NULL", [])
            .unwrap();
        add(&s, 3, "completed", "null");
        assert!(!s.compacting("thread", None));
        add(&s, 4, "inProgress", "null");
        db.execute(
            "UPDATE thread_turns SET turn_id='new-turn' WHERE rollout_ordinal=4",
            [],
        )
        .unwrap();
        assert!(!s.compacting("thread", None));
        db.execute(
            "UPDATE thread_items SET turn_id='new-turn',item_type='userMessage'",
            [],
        )
        .unwrap();
        assert!(!s.compacting("thread", None));
        db.execute(
            "UPDATE thread_items SET item_type='contextCompaction',started_at_ms=?1",
            [now - 31 * 60 * 1000],
        )
        .unwrap();
        assert!(!s.compacting("thread", None));
    }
}
