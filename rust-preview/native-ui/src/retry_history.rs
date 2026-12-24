//! Read-only Desktop-root inventory, identical filtering to src/history.rs.
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::{
    fs::File,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
};
pub type Res<T> = Result<T, String>;
#[derive(Clone, Debug)]
pub struct Chat {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub updated: i64,
}
pub fn home() -> PathBuf {
    std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::home_dir().unwrap_or_default()).join(".codex"))
}
pub fn list(home: &Path) -> Res<Vec<Chat>> {
    let root = home
        .join("sessions")
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let db = Connection::open_with_flags(
        home.join("state_5.sqlite"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .map_err(|e| e.to_string())?;
    db.busy_timeout(std::time::Duration::from_millis(350))
        .map_err(|e| e.to_string())?;
    // Thousands of agents are unarchived and few chats are, so go by source: the plus
    // keeps SQLite from walking every agent's row through the archived index.
    let mut stmt=db.prepare("SELECT id,coalesce(nullif(name,''),nullif(substr(title,1,90),''),'Phiên'),rollout_path,updated_at,coalesce(originator,'') FROM threads WHERE +archived=0 AND source='vscode' AND (originator LIKE 'Codex Desktop%' OR coalesce(originator,'')='') AND coalesce(attached_thread_parent_id,'')='' AND coalesce(thread_source,'') IN ('','user','agent_created_thread','agent_forked_thread') ORDER BY is_pinned DESC,updated_at DESC").map_err(|e|e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(4)?.is_empty(),
                Chat {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    path: PathBuf::from(r.get::<_, String>(2)?),
                    updated: r.get(3)?,
                },
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        let (missing_origin, mut c) = r.map_err(|e| e.to_string())?;
        let Ok(path) = c.path.canonicalize() else {
            continue;
        };
        if c.id.len() == 36
            && path.starts_with(&root)
            && path
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.ends_with(&format!("-{}.jsonl", c.id)))
        {
            if missing_origin {
                let Ok(file) = File::open(&path) else {
                    continue;
                };
                let mut line = String::new();
                if BufReader::new(std::io::Read::take(file, 262144))
                    .read_line(&mut line)
                    .is_err()
                {
                    continue;
                }
                let Ok(v) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if v["type"] != "session_meta"
                    || v["payload"]["id"] != c.id
                    || !v["payload"]["originator"]
                        .as_str()
                        .is_some_and(|x| x.starts_with("Codex Desktop"))
                {
                    continue;
                }
            }
            c.path = path;
            out.push(c)
        }
    }
    Ok(out)
}
