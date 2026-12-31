//! A small cache of Desktop card/CLI identity pairs which have polled our
//! authenticated relay. It contains no text or credentials. Both the native
//! sender and the bridge revalidate the current Desktop card before use.
use super::{claude, folder, write_private};
use serde_json::{Value, json};
use std::{path::Path, sync::Mutex};

fn read(path: &Path) -> Vec<Value> {
    let Ok(meta) = path.symlink_metadata() else {
        return vec![];
    };
    if !meta.is_file() || meta.len() > 8192 {
        return vec![];
    }
    let Some(v) = std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
    else {
        return vec![];
    };
    if v["schemaVersion"] != 1 {
        return vec![];
    }
    v["peers"].as_array().cloned().unwrap_or_default()
}

fn matches(row: &claude::Listed, local: &str, history: &str) -> bool {
    row.host == claude::Host::Desktop
        && !row.archived
        && row.desktop_id.as_deref() == Some(local)
        && local.strip_prefix("local_") == Some(row.id.as_str())
        && uuid::Uuid::parse_str(&row.id).is_ok()
        && uuid::Uuid::parse_str(history).is_ok()
        && row.path.file_stem().and_then(|s| s.to_str()) == Some(history)
}

fn pin(row: &claude::Listed) -> Option<Value> {
    let local = row.desktop_id.as_deref()?;
    let history = row.path.file_stem()?.to_str()?;
    matches(row, local, history).then(|| json!({"local":local,"id":history}))
}

fn store(path: &Path, new: Value) {
    static UPDATE: Mutex<()> = Mutex::new(());
    let _lock = UPDATE.lock().unwrap_or_else(|e| e.into_inner());
    let mut peers = read(path);
    if peers.first() == Some(&new) {
        return;
    }
    peers.retain(|p| p["local"] != new["local"] && p["id"] != new["id"]);
    peers.insert(0, new);
    peers.truncate(12);
    let _ = write_private(
        path,
        json!({"schemaVersion":1, "peers":peers})
            .to_string()
            .as_bytes(),
    );
}

pub(super) fn remember(id: &str) {
    if let Some(row) = claude::find(id)
        && let Some(new) = pin(&row)
        && claude::in_desktop(id)
        && let Some(folder) = folder()
    {
        store(&folder.join("wake-peers.json"), new);
    }
}

pub(super) fn is_target(id: &str, name: &str) -> bool {
    claude::find(id).is_some_and(|row| {
        row.host == claude::Host::Desktop
            && !row.archived
            && row.desktop_id.as_deref() == Some(name)
    })
}

fn select(peers: &[Value], rows: &[claude::Listed], target: &str) -> Option<String> {
    let own = rows.iter().find(|r| r.id == target)?;
    if own.archived || own.host != claude::Host::Desktop {
        return None;
    }
    peers.iter().find_map(|peer| {
        let local = peer["local"].as_str()?;
        let id = peer["id"].as_str()?;
        let mut found = rows
            .iter()
            .filter(|row| row.desktop_id.as_deref() == Some(local));
        let row = found.next()?;
        (found.next().is_none()
            && row.id != target
            && row.path != own.path
            && row.since.is_none()
            && !row.waiting
            && matches(row, local, id))
        .then(|| local.into())
    })
}

pub(super) fn alternate(id: &str) -> Option<String> {
    let peers = read(&folder()?.join("wake-peers.json"));
    if peers.is_empty() {
        return None;
    }
    let rows = claude::sessions();
    let own = pin(rows.iter().find(|row| row.id == id)?)?;
    if !claude::current_desktop_card(own["local"].as_str()?, own["id"].as_str()?) {
        return None;
    }
    let verified: Vec<_> = peers
        .into_iter()
        .filter(|p| {
            claude::current_desktop_card(
                p["local"].as_str().unwrap_or_default(),
                p["id"].as_str().unwrap_or_default(),
            )
        })
        .collect();
    let name = select(&verified, &rows, id)?;
    let alt = name.strip_prefix("local_")?;
    (claude::asleep(alt).as_deref() == Some(name.as_str())).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row() -> claude::Listed {
        let id = uuid::Uuid::new_v4().to_string();
        let mut r = claude::sample(&id, "scratch");
        r.path = format!("{}.jsonl", uuid::Uuid::new_v4()).into();
        r
    }
    #[test]
    fn standby_requires_exact_known_idle_desktop_card_and_history() {
        let a = row();
        let b = row();
        let pins = [pin(&a).unwrap(), pin(&b).unwrap()];
        let pick = |r| select(&pins, &[a.clone(), r], &a.id);
        assert_eq!(pick(b.clone()), b.desktop_id);
        for f in [0, 1, 2, 3, 4, 5] {
            let mut stale = b.clone();
            match f {
                0 => stale.archived = true,
                1 => stale.waiting = true,
                2 => stale.host = claude::Host::Cli,
                3 => stale.since = Some(5),
                4 => stale.path = row().path,
                _ => stale.desktop_id = a.desktop_id.clone(),
            }
            assert_eq!(pick(stale), None);
        }
        assert!(select(&pins, &[a.clone(), b.clone(), b], &a.id).is_none());
    }
    #[test]
    fn standby_pins_are_bounded_and_cannot_reuse_a_reassigned_card() {
        let path =
            std::env::temp_dir().join(format!("claudex-peers-{}.json", uuid::Uuid::new_v4()));
        let mut r = row();
        for _ in 0..15 {
            store(&path, pin(&row()).unwrap());
        }
        store(&path, pin(&r).unwrap());
        let old = pin(&r).unwrap();
        r.path = row().path;
        store(&path, pin(&r).unwrap());
        let list = read(&path);
        assert_eq!(list.len(), 12);
        assert_eq!(list[0], pin(&r).unwrap());
        assert!(!list.contains(&old));
        std::fs::remove_file(path).unwrap();
    }
}
