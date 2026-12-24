//! What Claude was asked and what it wrote, kept from the histories on this
//! computer. Tens of gigabytes are read once; after that only what was added.
use rusqlite::{Connection, params};
use serde::Deserialize;
use std::{
    io::{BufRead, BufReader, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant, UNIX_EPOCH},
};

const DAYS: i64 = 31;
/// Bytes read and to read in the pass under way.
static READ: AtomicU64 = AtomicU64::new(0);
static TOTAL: AtomicU64 = AtomicU64::new(0);
static LAST: Mutex<Option<Instant>> = Mutex::new(None);

#[derive(Deserialize)]
struct Line {
    #[serde(rename = "type")]
    kind: String,
    timestamp: Option<String>,
    uuid: Option<String>,
    #[serde(rename = "isApiErrorMessage", default)]
    failed: bool,
    message: Option<Reply>,
}
#[derive(Deserialize)]
struct Reply {
    id: Option<String>,
    model: Option<String>,
    usage: Option<Usage>,
}
#[derive(Deserialize)]
struct Usage {
    output_tokens: Option<i64>,
}

fn open(path: &Path) -> rusqlite::Result<Connection> {
    let db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.execute_batch(
        "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;
         CREATE TABLE IF NOT EXISTS files(path TEXT PRIMARY KEY,read INTEGER NOT NULL,model TEXT NOT NULL) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS calls(id TEXT PRIMARY KEY,at INTEGER NOT NULL,model TEXT NOT NULL,failed INTEGER NOT NULL,tokens INTEGER NOT NULL) WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS calls_at ON calls(at);",
    )?;
    Ok(db)
}

fn histories(
    dir: &Path,
    since: std::time::SystemTime,
    out: &mut Vec<(std::time::SystemTime, u64, PathBuf)>,
) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        // Agents of a session keep theirs in folders below it.
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            histories(&path, since, out);
        } else if path.extension().is_some_and(|e| e == "jsonl")
            && let Ok(at) = meta.modified()
            && at >= since
        {
            out.push((at, meta.len(), path));
        }
    }
}

/// Read one history on from where the last pass stopped.
fn follow(db: &mut Connection, path: &Path, len: u64, oldest: i64) -> Option<()> {
    let key = path.to_str()?;
    let (mut at, mut model) = db
        .query_row("SELECT read,model FROM files WHERE path=?", [key], |r| {
            Ok((r.get::<_, i64>(0)? as u64, r.get::<_, String>(1)?))
        })
        .unwrap_or((0, "Claude".into()));
    if at > len {
        at = 0;
    }
    let mut file = std::fs::File::open(path).ok()?;
    file.seek(SeekFrom::Start(at)).ok()?;
    let mut input = BufReader::with_capacity(1 << 20, file);
    let wanted = memchr::memmem::Finder::new(br#""type":"assistant""#);
    let mut line = Vec::new();
    loop {
        let tx = db.transaction().ok()?;
        let mut taken = 0u64;
        let mut ended = false;
        {
            let mut put = tx
                .prepare("INSERT INTO calls VALUES(?,?,?,?,?) ON CONFLICT(id) DO UPDATE SET tokens=max(tokens,excluded.tokens)")
                .ok()?;
            while taken < 64 << 20 {
                line.clear();
                let count = input.read_until(b'\n', &mut line).ok()?;
                // A line still being written is left for the next pass.
                if count == 0 || line.last() != Some(&b'\n') {
                    ended = true;
                    break;
                }
                taken += count as u64;
                if wanted.find(&line).is_none() {
                    continue;
                }
                let Ok(row) = serde_json::from_slice::<Line>(&line) else {
                    continue;
                };
                let (Some(reply), "assistant") = (row.message, row.kind.as_str()) else {
                    continue;
                };
                let named = reply.model.filter(|m| !m.starts_with('<'));
                if let Some(named) = &named {
                    model.clone_from(named);
                } else if !row.failed {
                    continue; // Words of the app itself.
                }
                let Some(stamp) = row
                    .timestamp
                    .and_then(|t| chrono::DateTime::parse_from_rfc3339(&t).ok())
                    .map(|t| t.timestamp_millis())
                    .filter(|t| *t >= oldest)
                else {
                    continue;
                };
                // One reply is written in parts, and copied when a session is
                // resumed; its id stays the same.
                let Some(id) = (if row.failed { row.uuid } else { reply.id }) else {
                    continue;
                };
                let tokens = reply.usage.and_then(|u| u.output_tokens).unwrap_or(0);
                put.execute(params![id, stamp, model, row.failed, tokens])
                    .ok()?;
            }
        }
        at += taken;
        tx.execute(
            "INSERT OR REPLACE INTO files VALUES(?,?,?)",
            params![key, at as i64, model],
        )
        .ok()?;
        tx.commit().ok()?;
        READ.fetch_add(taken, Ordering::Relaxed);
        if ended {
            return Some(());
        }
    }
}

fn pass(store: &Path, root: &Path) -> Option<()> {
    let mut db = open(store).ok()?;
    let now = std::time::SystemTime::now();
    let since = now - Duration::from_secs(DAYS as u64 * 86400);
    let oldest = since.duration_since(UNIX_EPOCH).ok()?.as_millis() as i64;
    let mut files = Vec::new();
    histories(root, since, &mut files);
    files.sort_by(|a, b| b.0.cmp(&a.0));
    files.retain(|(_, len, path)| {
        let read = db.query_row(
            "SELECT read FROM files WHERE path=?",
            [path.to_str().unwrap_or_default()],
            |r| r.get::<_, i64>(0),
        );
        read.map_or(true, |read| read as u64 != *len)
    });
    let left = |(_, len, path): &(_, u64, PathBuf)| {
        let read = db.query_row(
            "SELECT read FROM files WHERE path=?",
            [path.to_str().unwrap_or_default()],
            |r| r.get::<_, i64>(0),
        );
        len.saturating_sub(read.unwrap_or(0) as u64)
    };
    let total = files.iter().map(left).sum();
    READ.store(0, Ordering::Relaxed);
    TOTAL.store(total, Ordering::Relaxed);
    for (_, len, path) in &files {
        let _ = follow(&mut db, path, *len, oldest);
    }
    let _ = db.execute("DELETE FROM calls WHERE at<?", [oldest]);
    Some(())
}

/// The kept numbers, read on in the background, and how much of the first
/// reading is done, in percent, while it lasts.
pub fn store() -> (Option<PathBuf>, Option<u64>) {
    let path = crate::settings_root().join("claude_usage.sqlite");
    let Some(root) = std::env::home_dir().map(|h| h.join(".claude/projects")) else {
        return (None, None);
    };
    if !root.is_dir() {
        return (None, None);
    }
    static BUSY: Mutex<()> = Mutex::new(());
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.is_none_or(|at| at.elapsed() > Duration::from_secs(45)) && BUSY.try_lock().is_ok() {
        *last = Some(Instant::now());
        // Until the pass has looked, it is not known whether much is left.
        TOTAL.store(0, Ordering::Relaxed);
        let store = path.clone();
        std::thread::spawn(move || {
            let _one = BUSY.lock().unwrap_or_else(|e| e.into_inner());
            let _ = pass(&store, &root);
            TOTAL.store(0, Ordering::Relaxed);
        });
    }
    let (read, total) = (READ.load(Ordering::Relaxed), TOTAL.load(Ordering::Relaxed));
    let reading = (total > 512 << 20).then(|| (read * 100 / total).min(99));
    (path.is_file().then_some(path), reading)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn a_reply_in_parts_counts_once_and_only_new_lines_are_read() {
        let dir = std::env::temp_dir().join(format!("claudex-usage-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("p/s/subagents")).unwrap();
        let now = chrono::Utc::now().to_rfc3339();
        let say = |id: &str, tokens: i64| {
            format!(
                r#"{{"type":"assistant","timestamp":"{now}","uuid":"u{id}{tokens}","message":{{"id":"{id}","model":"claude-opus-5-6","usage":{{"output_tokens":{tokens}}}}}}}"#
            )
        };
        let fail = format!(
            r#"{{"type":"assistant","timestamp":"{now}","uuid":"f","isApiErrorMessage":true,"message":{{"id":"x","model":"<synthetic>"}}}}"#
        );
        let main = dir.join("p/a.jsonl");
        std::fs::write(
            &main,
            format!(
                "{}\n{}\n{fail}\n{}",
                say("m", 3),
                say("m", 9),
                say("late", 5)
            ),
        )
        .unwrap();
        std::fs::write(
            dir.join("p/s/subagents/b.jsonl"),
            format!("{}\n", say("m", 9)),
        )
        .unwrap();
        let store = dir.join("s.sqlite");
        let sum = || {
            open(&store)
                .unwrap()
                .query_row(
                    "SELECT count(*),sum(tokens),sum(failed),count(DISTINCT model) FROM calls",
                    [],
                    |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, i64>(1)?,
                            r.get::<_, i64>(2)?,
                            r.get::<_, i64>(3)?,
                        ))
                    },
                )
                .unwrap()
        };
        pass(&store, &dir.join("p")).unwrap();
        assert_eq!(sum(), (2, 9, 1, 1)); // The failure is of the model asked.
        std::fs::File::options()
            .append(true)
            .open(&main)
            .unwrap()
            .write_all(b"\n")
            .unwrap();
        pass(&store, &dir.join("p")).unwrap();
        assert_eq!(sum(), (3, 14, 1, 1));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Reads this computer's histories into a file of its own, then removes it.
    #[test]
    #[ignore]
    fn this_pc() {
        let store =
            std::env::temp_dir().join(format!("claudex-usage-{}.sqlite", uuid::Uuid::new_v4()));
        let root = std::env::home_dir().unwrap().join(".claude/projects");
        for _ in 0..2 {
            let at = Instant::now();
            pass(&store, &root).unwrap();
            println!(
                "{} MB, {:?}",
                TOTAL.load(Ordering::Relaxed) >> 20,
                at.elapsed()
            );
        }
        let db = open(&store).unwrap();
        let mut q = db.prepare("SELECT model,count(*),sum(failed),sum(tokens) FROM calls GROUP BY 1 ORDER BY 2 DESC").unwrap();
        for row in q
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            })
            .unwrap()
        {
            println!("{:?}", row.unwrap());
        }
        drop(q);
        drop(db);
        for end in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{end}", store.display()));
        }
    }
}
