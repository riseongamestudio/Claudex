//! Last visible names for the first desktop frame. Never an authority for
//! deliveries, presence, permissions, unread state, notifications or chat heads.
use crate::Session;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};
const MAX: usize = 384;
const BYTES: u64 = 512 * 1024;

pub fn path(root: &Path) -> PathBuf {
    let mut scope = Sha256::new();
    for var in [
        "CODEX_HOME",
        "CLAUDE_CONFIG_DIR",
        "HOME",
        "USERPROFILE",
        "APPDATA",
    ] {
        if let Some(value) = std::env::var_os(var) {
            scope.update(value.as_encoded_bytes());
        }
        scope.update([0]);
    }
    let tag = u128::from_be_bytes(scope.finalize()[..16].try_into().unwrap());
    root.join(format!("session-preview-{tag:032x}.json"))
}
fn encode(rows: &[Session]) -> Option<Vec<u8>> {
    let items: Vec<_> = rows
        .iter()
        .take(MAX)
        .map(|r| {
            json!([
                r.id.as_str(),
                r.title.chars().take(180).collect::<String>(),
                r.kind.as_str(),
                r.updated_epoch
            ])
        })
        .collect();
    serde_json::to_vec(&items)
        .ok()
        .filter(|v| v.len() as u64 <= BYTES)
}
pub fn save(path: &Path, rows: &[Session], last: &mut Vec<u8>) {
    let Some(bytes) = encode(rows) else { return };
    if *last == bytes {
        return;
    }
    let temp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let mut opts = std::fs::OpenOptions::new();
    opts.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let Ok(mut f) = opts.open(&temp) else { return };
    let result = f.write_all(&bytes);
    drop(f);
    if result.is_ok() {
        // A scanner can briefly hold a newly closed file on Windows. This
        // writer runs off the UI thread. Keep the previous good file intact.
        for attempt in 0..4 {
            match std::fs::rename(&temp, path) {
                Ok(()) => {
                    *last = bytes;
                    return;
                }
                Err(e)
                    if cfg!(windows)
                        && attempt < 3
                        && matches!(e.raw_os_error(), Some(5 | 32 | 33)) =>
                {
                    std::thread::sleep(Duration::from_millis(12 << attempt));
                }
                Err(_) => break,
            }
        }
    }
    let _ = std::fs::remove_file(temp);
}
fn read(path: &Path) -> Option<Vec<Session>> {
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file()
        || meta.len() > BYTES
        || meta.modified().ok()?.elapsed().unwrap_or_default() > Duration::from_secs(86400 * 7)
    {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    let data: Value = serde_json::from_slice(&bytes).ok()?;
    let rows = data.as_array()?;
    if rows.len() > MAX {
        return None;
    }
    rows.iter()
        .map(|r| {
            let id = r[0].as_str()?;
            let kind = r[2].as_str()?;
            if uuid::Uuid::parse_str(id).ok()?.to_string() != id
                || !matches!(
                    kind,
                    "Desktop" | "CLI" | "Agent" | "Claude" | "Claude CLI" | "Claude Agent"
                )
            {
                return None;
            }
            Some(Session {
                id: id.into(),
                title: r[1].as_str()?.into(),
                kind: kind.into(),
                updated_epoch: r[3].as_i64()?.try_into().ok()?,
                ..Default::default()
            })
        })
        .collect()
}
pub fn load(path: &Path) -> Vec<Session> {
    read(path).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_is_bounded_and_has_no_session_authority() {
        let dir = std::env::temp_dir().join(format!("claudex-preview-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let path = path(&dir);
        let mut previous = Vec::new();
        let rows: Vec<_> = (0..MAX + 10)
            .map(|_| Session {
                id: uuid::Uuid::new_v4().to_string().into(),
                title: "Thử".into(),
                kind: "Claude".into(),
                updated_epoch: 42,
                control: true,
                active: true,
                pending: true,
                unread: true,
                failure: "private".into(),
                ..Default::default()
            })
            .collect();
        save(&path, &rows, &mut previous);
        assert!(!previous.is_empty(), "preview was not committed");
        let loaded = load(&path);
        assert_eq!(loaded.len(), MAX);
        assert_eq!(rows[0].id, loaded[0].id);
        assert!(loaded.iter().all(|r| !r.active
            && !r.control
            && !r.pending
            && !r.unread
            && r.failure.is_empty()));
        assert!(!std::str::from_utf8(&previous).unwrap().contains("private"));
        save(&path, &[], &mut previous);
        assert!(load(&path).is_empty());
        std::fs::write(&path, b"[[").unwrap();
        assert!(load(&path).is_empty());
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}
