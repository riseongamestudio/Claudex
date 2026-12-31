//! The one reader of the session table. Every list, metric and notice poll needs
//! all visible sessions, but between two polls only a few rows change, so read
//! those alone and keep the rest.
use rusqlite::{Connection, OpenFlags};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Debug, PartialEq)]
pub struct Row {
    pub id: String,
    pub name: String,
    pub path: String,
    pub updated: i64,
    pub origin: String,
    pub source: String,
    pub parent: String,
}
struct Index {
    home: PathBuf,
    /// Last read of the whole table, which costs a lot: a title can hold the
    /// whole first message, tens of megabytes in all.
    full: Instant,
    /// Rows not archived; archiving, deleting or restoring changes it.
    count: i64,
    rows: Vec<Arc<Row>>,
}
const FULL: Duration = Duration::from_secs(300);
/// The most recent sessions are read every time, so a rename that leaves
/// `updated_at` alone shows at once where it is seen.
const RECENT: usize = 40;

/// Visible sessions, most recent first.
pub fn rows(home: &Path) -> rusqlite::Result<Vec<Arc<Row>>> {
    static INDEX: Mutex<Option<Index>> = Mutex::new(None);
    let mut index = INDEX.lock().unwrap_or_else(|e| e.into_inner());
    refresh(&mut index, home, FULL)
}

fn refresh(
    index: &mut Option<Index>,
    home: &Path,
    full: Duration,
) -> rusqlite::Result<Vec<Arc<Row>>> {
    let db = Connection::open_with_flags(
        home.join("state_5.sqlite"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    db.busy_timeout(Duration::from_millis(350))?;
    // One snapshot, so the count always belongs to the rows.
    let db = db.unchecked_transaction()?;
    let count = db.query_row("SELECT count(*) FROM threads WHERE archived=0", [], |row| {
        row.get(0)
    })?;
    if let Some(old) = index
        .as_mut()
        .filter(|i| i.home == home && i.count == count && i.full.elapsed() < full)
    {
        let since = old
            .rows
            .get(RECENT)
            .or(old.rows.last())
            .map_or(i64::MIN, |row| row.updated);
        let fresh = select(&db, since)?;
        let known = old.rows.partition_point(|row| row.updated >= since);
        if fresh[..] != old.rows[..known] {
            let ids: HashSet<&str> = fresh.iter().map(|row| row.id.as_str()).collect();
            let mut rows = fresh.clone();
            rows.extend(
                old.rows[known..]
                    .iter()
                    .filter(|row| !ids.contains(row.id.as_str()))
                    .cloned(),
            );
            old.rows = rows;
        }
        return Ok(old.rows.clone());
    }
    let rows = select(&db, i64::MIN)?;
    *index = Some(Index {
        home: home.to_owned(),
        full: Instant::now(),
        count,
        rows: rows.clone(),
    });
    Ok(rows)
}

/// A subagent's random nickname is a fallback, never a second task name.
/// Only a public /root path leaf is a label. Never expose raw source JSON,
/// the workspace, or an unchecked filesystem path.
pub(crate) fn agent_label(name: &str, path: &str, fallback: &str) -> String {
    if !name.trim().is_empty() {
        return name.trim().to_owned();
    }
    let Some(leaf) = path.strip_prefix("/root/").and_then(|rest| {
        rest.split('/')
            .all(|part| {
                !part.is_empty()
                    && part.chars().any(char::is_alphanumeric)
                    && part
                        .chars()
                        .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
            })
            .then(|| rest.rsplit('/').next())
            .flatten()
    }) else {
        return fallback.trim().to_owned();
    };
    let words = leaf.chars().take(64).collect::<String>().replace('_', " ");
    let title = words.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = title.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => fallback.trim().to_owned(),
    }
}

pub(crate) fn agent_from_source(name: &str, source: &str, fallback: &str) -> String {
    let source = serde_json::from_str::<serde_json::Value>(source).ok();
    let path = source
        .as_ref()
        .and_then(|s| s.pointer("/subagent/thread_spawn/agent_path"))
        .and_then(|s| s.as_str())
        .unwrap_or_default();
    agent_label(name, path, fallback)
}

fn select(db: &Connection, since: i64) -> rusqlite::Result<Vec<Arc<Row>>> {
    // Older databases have no source or parent column.
    let known = |name: &str| {
        db.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('threads') WHERE name=?)",
            [name],
            |row| row.get::<_, bool>(0),
        )
        .unwrap_or(false)
    };
    let column = |name: &str| {
        if known(name) {
            format!("coalesce({name},'')")
        } else {
            "''".to_owned()
        }
    };
    // Every client of an app server counts as "vscode", also a script that runs
    // a server of its own. Codex's apps and editors sign as Codex.
    let source = if known("source") && known("originator") {
        "CASE WHEN source='vscode' AND coalesce(originator,'')<>'' AND originator NOT LIKE 'codex%' THEN 'cli' ELSE coalesce(source,'') END".to_owned()
    } else {
        column("source")
    };
    // Left alone, SQLite picks the archived index and walks the whole table to
    // find a handful of new rows. The plus sign rules that index out.
    let recent = if since == i64::MIN { "" } else { "+" };
    let sql = format!(
        "SELECT id,coalesce(CASE WHEN thread_source='subagent' THEN nullif(agent_nickname,'') END,nullif(name,''),nullif(substr(title,1,90),''),'Phiên'),rollout_path,updated_at,coalesce(thread_source,''),{},{},coalesce(name,''),{} FROM threads WHERE {recent}archived=0 AND updated_at>=?1 AND coalesce(thread_source,'') NOT IN ('guardian_review','realtime_voice','voice_chat') ORDER BY updated_at DESC,id",
        source,
        column("attached_thread_parent_id"),
        column("agent_path")
    );
    let mut query = db.prepare(&sql)?;
    let rows = query.query_map([since], |row| {
        let origin: String = row.get(4)?;
        let source: String = row.get(5)?;
        let parent: String = row.get(6)?;
        let mut name: String = row.get(1)?;
        if origin == "subagent" || !parent.is_empty() {
            let own: String = row.get(7)?;
            let path: String = row.get(8)?;
            name = if path.is_empty() {
                agent_from_source(&own, &source, &name)
            } else {
                agent_label(&own, &path, &name)
            };
        }
        Ok(Arc::new(Row {
            id: row.get(0)?,
            name,
            path: row.get(2)?,
            updated: row.get(3)?,
            origin,
            source,
            parent,
        }))
    })?;
    // One malformed row must not hide every other session.
    Ok(rows.flatten().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_agent_title_prefers_a_rename_then_task_then_nickname() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE threads(id TEXT,thread_source TEXT,agent_nickname TEXT,name TEXT,title TEXT,rollout_path TEXT,updated_at INTEGER,archived INTEGER,source TEXT,agent_path TEXT);
            INSERT INTO threads VALUES('a','subagent','Zeno the 2nd',NULL,'','a',4,0,'{}','/root/doi_chieu_chuyen_giao'),
                ('b','subagent','Zeno','Tên đã đổi','','b',3,0,'{}','/root/sub/x'),
                ('c','subagent','Orchid',NULL,'','c',2,0,'{}','/root/../secret'),
                ('d','subagent','Euler',NULL,'','d',1,0,'{\"subagent\":{\"thread_spawn\":{\"agent_path\":\"/root/work/Kiểm_tra_UI\"}}}',NULL);").unwrap();
        let names: Vec<_> = select(&db, i64::MIN)
            .unwrap()
            .iter()
            .map(|row| row.name.clone())
            .collect();
        assert_eq!(
            names,
            [
                "Doi chieu chuyen giao",
                "Tên đã đổi",
                "Orchid",
                "Kiểm tra UI"
            ]
        );
        for path in [
            "/root/",
            "/tmp/private",
            "/root/foo bar",
            "/root/a/../b",
            "/root/_",
        ] {
            assert_eq!(agent_label("", path, "Zeno"), "Zeno");
        }
    }

    #[test]
    fn a_script_with_a_server_of_its_own_is_no_desktop_chat() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE threads(id TEXT,thread_source TEXT,agent_nickname TEXT,name TEXT,title TEXT,rollout_path TEXT,updated_at INTEGER,archived INTEGER,source TEXT,originator TEXT);
            INSERT INTO threads VALUES('a','','','A','','a',5,0,'vscode','Codex Desktop'),('b','','','B','','b',4,0,'vscode','codex_vscode'),('c','','','C','','c',3,0,'vscode','my-lead'),('d','','','D','','d',2,0,'vscode',NULL),('e','','','E','','e',1,0,'exec','codex_exec');").unwrap();
        let sources: Vec<_> = select(&db, i64::MIN)
            .unwrap()
            .iter()
            .map(|row| row.source.clone())
            .collect();
        assert_eq!(sources, ["vscode", "vscode", "cli", "vscode", "exec"]);
    }

    #[test]
    fn partial_reads_always_equal_a_full_read() {
        let home = std::env::temp_dir().join(format!("claudex-index-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&home).unwrap();
        let db = Connection::open(home.join("state_5.sqlite")).unwrap();
        db.execute_batch("CREATE TABLE threads(id TEXT PRIMARY KEY,thread_source TEXT,agent_nickname TEXT,name TEXT,title TEXT,rollout_path TEXT,updated_at INTEGER,archived INTEGER)").unwrap();
        let mut index = None;
        let hour = Duration::from_secs(3600);
        let mut check = |step: &str| {
            let partial = refresh(&mut index, &home, hour).unwrap();
            assert_eq!(partial, refresh(&mut None, &home, hour).unwrap(), "{step}");
            partial.iter().map(|r| r.id.clone()).collect::<String>()
        };
        for (sql, order) in [
            (
                "INSERT INTO threads VALUES('a','','','A','','a',10,0),('b','','','B','','b',20,0),('c','','','C','','c',30,0)",
                "cba",
            ),
            ("SELECT 1", "cba"),
            (
                "UPDATE threads SET updated_at=40,name='A2' WHERE id='a'",
                "acb",
            ),
            ("UPDATE threads SET updated_at=40 WHERE id='b'", "abc"),
            ("UPDATE threads SET name='B2' WHERE id='b'", "abc"),
            (
                "INSERT INTO threads VALUES('d','','','D','','d',50,0)",
                "dabc",
            ),
            ("UPDATE threads SET archived=1 WHERE id='d'", "abc"),
            (
                "INSERT INTO threads VALUES('e','voice_chat','','E','','e',60,0)",
                "abc",
            ),
        ] {
            db.execute_batch(sql).unwrap();
            assert_eq!(check(sql), order, "{sql}");
        }
        // A silent rename shows at once among the recent sessions, and with
        // the next full read further down.
        db.execute("UPDATE threads SET name='C2' WHERE id='c'", [])
            .unwrap();
        let rows = refresh(&mut index, &home, hour).unwrap();
        assert_eq!(rows.last().unwrap().name, "C2");
        db.execute_batch("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<60) INSERT INTO threads SELECT 'n'||i,'','','N','','n',100+i,0 FROM n").unwrap();
        refresh(&mut index, &home, hour).unwrap();
        db.execute("UPDATE threads SET name='C3' WHERE id='c'", [])
            .unwrap();
        let rows = refresh(&mut index, &home, hour).unwrap();
        assert_eq!((rows.len(), rows.last().unwrap().name.as_str()), (63, "C2"));
        let rows = refresh(&mut index, &home, Duration::ZERO).unwrap();
        assert_eq!(rows.last().unwrap().name, "C3");
        drop(db);
        std::fs::remove_dir_all(home).unwrap();
    }
}
