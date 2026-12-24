//! Numeric view choices only. Never persist queries, secrets or transient popovers.
use std::{
    collections::BTreeMap,
    sync::{Mutex, OnceLock},
};
type Choices = BTreeMap<String, usize>;

/// Replace in the same directory. Never unlink the last good file on failure.
fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = path.parent().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "missing preference parent",
        )
    })?;
    std::fs::create_dir_all(parent)?;
    let tmp = parent.join(format!(".view-options-{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| -> std::io::Result<()> {
        use std::io::Write;
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

fn file() -> Option<std::path::PathBuf> {
    if crate::preferences::sandbox() && !std::env::args().any(|a| a == "--smoke") {
        return None;
    }
    Some(
        crate::relay::base()
            .ok()?
            .join("rust-preview/view-options.json"),
    )
}
fn store() -> &'static Mutex<Choices> {
    static DATA: OnceLock<Mutex<Choices>> = OnceLock::new();
    DATA.get_or_init(|| {
        Mutex::new(
            file()
                .and_then(|p| std::fs::read(p).ok())
                .and_then(|s| serde_json::from_slice(&s).ok())
                .unwrap_or_default(),
        )
    })
}
pub fn get(key: &str, default: usize) -> usize {
    store()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(key)
        .copied()
        .unwrap_or(default)
}
pub fn set(key: &str, value: usize) {
    let Some(path) = file() else { return };
    let mut data = store().lock().unwrap_or_else(|e| e.into_inner());
    if data.get(key) == Some(&value) {
        return;
    }
    let mut next = data.clone();
    next.insert(key.into(), value);
    let bytes = match serde_json::to_vec(&next) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("View preferences: {error}");
            return;
        }
    };
    match write_atomic(&path, &bytes) {
        Ok(()) => *data = next,
        Err(error) => eprintln!("View preferences: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::write_atomic;
    #[test]
    fn replacing_existing_preferences_keeps_latest_value() {
        let root = std::env::temp_dir().join(format!("cockdex-viewprefs-{}", uuid::Uuid::new_v4()));
        let path = root.join("view-options.json");
        write_atomic(&path, b"{\"theme\":1}").unwrap();
        write_atomic(&path, b"{\"theme\":2}").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{\"theme\":2}");
        let _ = std::fs::remove_dir_all(root);
    }
}

pub fn extras(kind: usize) -> Vec<(usize, crate::history::Chat, bool)> {
    use rusqlite::{Connection, OpenFlags};
    let home = crate::history::home();
    let Ok(root) = home.join("sessions").canonicalize() else {
        return vec![];
    };
    let Ok(db) = Connection::open_with_flags(
        home.join("state_5.sqlite"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    ) else {
        return vec![];
    };
    let Ok(mut q)=db.prepare("SELECT id,rollout_path,updated_at,CASE WHEN thread_source='subagent' THEN 3 ELSE 2 END,coalesce(nullif(agent_nickname,''),nullif(name,''),substr(title,1,90),'') FROM threads WHERE archived=0 AND (thread_source='subagent' OR source IN ('cli','exec')) ORDER BY updated_at DESC LIMIT 1000") else{return vec![]};
    let Ok(rows) = q.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, usize>(3)?,
            r.get::<_, String>(4)?,
        ))
    }) else {
        return vec![];
    };
    let rows = rows.flatten().collect::<Vec<_>>();
    drop(q);
    drop(db);
    rows.into_iter()
        .filter_map(|(id, file, updated, k, mut name)| {
            if kind != 0 && k != kind || uuid::Uuid::parse_str(&id).is_err() {
                return None;
            }
            let path = std::path::PathBuf::from(file).canonicalize().ok()?;
            if !path.starts_with(&root)
                || !path
                    .file_name()?
                    .to_str()?
                    .ends_with(&format!("-{id}.jsonl"))
            {
                return None;
            }
            if name.trim().is_empty() || name.starts_with("/root") {
                name = format!("{} {}", if k == 3 { "Agent" } else { "CLI" }, &id[..8]);
            }
            let running =
                crate::monitor::running(&path, chrono::Utc::now().timestamp()).unwrap_or(false);
            Some((
                k,
                crate::history::Chat {
                    id,
                    name,
                    path,
                    updated,
                },
                running,
            ))
        })
        .collect()
}
