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
        "SELECT id,coalesce(CASE WHEN thread_source='subagent' THEN nullif(agent_nickname,'') END,nullif(name,''),nullif(substr(title,1,90),''),'Phiên'),rollout_path,updated_at,coalesce(thread_source,''),{},{} FROM threads WHERE {recent}archived=0 AND updated_at>=?1 AND coalesce(thread_source,'') NOT IN ('guardian_review','realtime_voice','voice_chat') ORDER BY updated_at DESC,id",
        source,
        column("attached_thread_parent_id")
    );
    let mut query = db.prepare(&sql)?;
    let rows = query.query_map([since], |row| {
        Ok(Arc::new(Row {
            id: row.get(0)?,
            name: row.get(1)?,
            path: row.get(2)?,
            updated: row.get(3)?,
            origin: row.get(4)?,
            source: row.get(5)?,
            parent: row.get(6)?,
        }))
    })?;
    // One malformed row must not hide every other session.
    Ok(rows.flatten().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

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
