//! Device-local editor state. No outgoing operation is recreated on startup.
use crate::attachments::DraftFiles;
use dioxus::prelude::*;
use std::{collections::HashMap, rc::Rc};
type Texts = HashMap<String, String>;
fn load() -> Option<(rusqlite::Connection, Texts, DraftFiles)> {
    if crate::preferences::sandbox()
        && !(std::env::args_os().any(|a| a == "--smoke")
            && crate::relay::base().ok()?.join("fixture-only").is_file())
    {
        return None;
    }
    let root = crate::relay::base().ok()?.join("rust-preview");
    std::fs::create_dir_all(&root).ok()?;
    let db = rusqlite::Connection::open(root.join("drafts.sqlite")).ok()?;
    db.execute_batch(
        "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;
        CREATE TABLE IF NOT EXISTS drafts(id TEXT PRIMARY KEY,text TEXT);
        CREATE TABLE IF NOT EXISTS media(id TEXT PRIMARY KEY,files BLOB);",
    )
    .ok()?;
    let mut texts = Texts::new();
    let mut files = DraftFiles::new();
    for (sql, media) in [
        ("SELECT id,text FROM drafts", false),
        ("SELECT id,files FROM media", true),
    ] {
        let mut q = db.prepare(sql).ok()?;
        let mut rows = q.query([]).ok()?;
        while let Ok(Some(row)) = rows.next() {
            let id: String = row.get(0).ok()?;
            if media {
                if let Ok(v) = serde_json::from_slice(&row.get::<_, Vec<u8>>(1).ok()?) {
                    files.insert(id, v);
                }
            } else {
                texts.insert(id, row.get(1).ok()?);
            }
        }
    }
    Some((db, texts, files))
}
pub fn use_drafts() -> (Signal<Texts>, Signal<DraftFiles>) {
    // Move restored attachments into their signals. Retaining the original snapshot
    // in a hook kept discarded clipboard images alive for the entire process.
    let (state, drafts, files) = use_hook(|| {
        let (db, texts, media) = load()
            .map(|(db, t, m)| (Some(Rc::new(db)), t, m))
            .unwrap_or_default();
        (db, Signal::new(texts), Signal::new(media))
    });
    let old = use_hook(|| {
        std::rc::Rc::new(std::cell::RefCell::new((
            drafts.peek().clone(),
            files.peek().clone(),
        )))
    });
    use_effect(move || {
        let Some(db) = state.as_ref() else { return };
        let mut prior = old.borrow_mut();
        let t = drafts.read();
        let f = files.read();
        if *t == prior.0 && *f == prior.1 {
            return;
        }
        let result = (|| -> rusqlite::Result<()> {
            let tx = db.unchecked_transaction()?;
            for (id, value) in t.iter().filter(|(id, v)| prior.0.get(*id) != Some(*v)) {
                tx.execute("INSERT OR REPLACE INTO drafts VALUES(?1,?2)", (id, value))?;
            }
            for id in prior.0.keys().filter(|id| !t.contains_key(*id)) {
                tx.execute("DELETE FROM drafts WHERE id=?1", [id])?;
            }
            for (id, value) in f.iter().filter(|(id, v)| prior.1.get(*id) != Some(*v)) {
                let bytes = serde_json::to_vec(value)
                    .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
                tx.execute("INSERT OR REPLACE INTO media VALUES(?1,?2)", (id, bytes))?;
            }
            for id in prior.1.keys().filter(|id| !f.contains_key(*id)) {
                tx.execute("DELETE FROM media WHERE id=?1", [id])?;
            }
            tx.commit()
        })();
        if result.is_ok() {
            *prior = (t.clone(), f.clone())
        } else {
            eprintln!("Cannot persist Cockdex draft")
        }
    });
    (drafts, files)
}
