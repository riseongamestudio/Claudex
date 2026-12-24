//! Codex packs a session left alone for about a week from `.jsonl` into
//! `.jsonl.zst` and keeps the old name in its table. Such a session is at rest:
//! lists show it as stopped, and a reader gets an unpacked copy.
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::SystemTime,
};

/// Enough for several of the largest sessions seen, about 350 MB each.
const KEPT: u64 = 1 << 30;

pub fn is(path: &Path) -> bool {
    path.extension().is_some_and(|kind| kind == "zst")
}

/// The file that holds a session now, whichever form it has.
pub fn locate(raw: &Path) -> Option<PathBuf> {
    raw.canonicalize().ok().or_else(|| {
        let mut name = raw.as_os_str().to_owned();
        name.push(".zst");
        PathBuf::from(name).canonicalize().ok()
    })
}

fn folder() -> PathBuf {
    crate::settings_root().join("unpacked-sessions")
}

/// Copies only serve the run that made them.
pub fn clear() {
    let _ = fs::remove_dir_all(folder());
}

/// A plain copy of a packed session; any other path comes back as it is.
pub fn plain(path: PathBuf) -> Option<PathBuf> {
    if is(&path) {
        unpack(&path, &folder(), KEPT)
    } else {
        Some(path)
    }
}

fn unpack(path: &Path, folder: &Path, kept: u64) -> Option<PathBuf> {
    static ONE: Mutex<()> = Mutex::new(());
    let copy = folder.join(path.file_stem()?);
    // The copy carries the time of its source, so a repacked one is redone.
    let modified = path.metadata().ok()?.modified().ok()?;
    let ready = || {
        copy.metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|at| at == modified)
    };
    if ready() {
        return Some(copy);
    }
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    if ready() {
        return Some(copy);
    }
    fs::create_dir_all(folder).ok()?;
    let part = copy.with_extension("part");
    let written = (|| -> std::io::Result<()> {
        let mut out = fs::File::create(&part)?;
        zstd::stream::copy_decode(fs::File::open(path)?, &mut out)?;
        out.set_modified(modified)?;
        drop(out);
        fs::rename(&part, &copy)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&part);
        return None;
    }
    trim(folder, &copy, kept);
    Some(copy)
}

/// Drop the oldest copies, never the one just made.
fn trim(folder: &Path, newest: &Path, kept: u64) {
    let mut copies: Vec<(SystemTime, u64, PathBuf)> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let meta = entry.metadata().ok()?;
            Some((meta.created().ok()?, meta.len(), entry.path()))
        })
        .collect();
    let mut total: u64 = copies.iter().map(|copy| copy.1).sum();
    copies.sort();
    for (_, size, path) in copies {
        if total <= kept {
            break;
        }
        if path != newest && fs::remove_file(&path).is_ok() {
            total -= size;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);
    impl Folder {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("claudex-packed-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn pack(&self, name: &str, text: &str) -> PathBuf {
            let path = self.0.join(format!("{name}.zst"));
            fs::write(&path, zstd::encode_all(text.as_bytes(), 1).unwrap()).unwrap();
            path
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_packed_session_is_found_under_its_old_name_and_read_plain() {
        let home = Folder::new();
        let raw = home.0.join("a.jsonl");
        assert!(locate(&raw).is_none());
        home.pack("a.jsonl", "one\ntwo\n");
        let found = locate(&raw).unwrap();
        assert!(is(&found));
        let copies = home.0.join("copies");
        let copy = unpack(&found, &copies, KEPT).unwrap();
        assert_eq!(copy.file_name().unwrap(), "a.jsonl");
        assert_eq!(fs::read_to_string(&copy).unwrap(), "one\ntwo\n");
        // Once Codex goes on with the session, the plain file wins.
        fs::write(&raw, "three\n").unwrap();
        assert!(!is(&locate(&raw).unwrap()));
    }

    #[test]
    fn copies_follow_their_source_stay_bounded_and_never_come_out_half_done() {
        let home = Folder::new();
        let copies = home.0.join("copies");
        let first = unpack(&home.pack("a.jsonl", "aaaa"), &copies, 6).unwrap();
        let source = home.pack("a.jsonl", "bbbb");
        fs::File::options()
            .write(true)
            .open(&source)
            .unwrap()
            .set_modified(SystemTime::now() + std::time::Duration::from_secs(9))
            .unwrap();
        unpack(&source, &copies, 6).unwrap();
        assert_eq!(fs::read_to_string(&first).unwrap(), "bbbb");
        std::thread::sleep(std::time::Duration::from_millis(30));
        let second = unpack(&home.pack("b.jsonl", "cccc"), &copies, 6).unwrap();
        assert!(second.exists() && !first.exists());
        let broken = home.0.join("c.jsonl.zst");
        fs::write(&broken, b"not packed").unwrap();
        assert!(unpack(&broken, &copies, 6).is_none());
        assert_eq!(fs::read_dir(&copies).unwrap().count(), 1);
    }
}
