//! Whether Claude may work in a folder, as its own trust question records it.
//! Claude Desktop asks that only on the computer's screen; here the person can
//! answer it from wherever they are. Only an answered card calls `grant`.
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;

fn file() -> Option<PathBuf> {
    let folder = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from);
    Some(folder.or_else(std::env::home_dir)?.join(".claude.json"))
}

/// The way Claude writes a folder's name.
fn key(folder: &Path) -> String {
    let name = folder.to_string_lossy().replace('\\', "/");
    match name.trim_end_matches('/') {
        "" => "/".into(),
        name => name.into(),
    }
}
fn same(a: &str, b: &str) -> bool {
    let plain = |name: &str| key(Path::new(name));
    if cfg!(windows) {
        plain(a).to_lowercase() == plain(b).to_lowercase()
    } else {
        plain(a) == plain(b)
    }
}

/// A trusted folder covers what is inside it.
fn covered(config: &Value, folder: &Path) -> bool {
    let trusted: Vec<_> = config["projects"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, project)| project["hasTrustDialogAccepted"] == true)
        .map(|(name, _)| name)
        .collect();
    folder
        .ancestors()
        .any(|at| trusted.iter().any(|name| same(name, &key(at))))
}

/// The folder a request names, if it is one plain folder that can be answered
/// for here. Claude itself asks about anything wider or less clear: a drive,
/// the home folder, the network, a link that leads elsewhere.
fn plain(folder: &str, home: &Path) -> Option<PathBuf> {
    let named = match folder.strip_prefix('~') {
        Some(rest) => home.join(rest.trim_start_matches(['/', '\\'])),
        None => PathBuf::from(folder),
    };
    if !named.is_absolute() || !named.is_dir() || key(&named).starts_with("//") {
        return None;
    }
    let real = |path: &Path| {
        let path = path.canonicalize().ok()?;
        let name = path.to_string_lossy().into_owned();
        Some(PathBuf::from(name.strip_prefix(r"\\?\").unwrap_or(&name)))
    };
    let (at, home) = (real(&named)?, real(home)?);
    let wide = at.parent().is_none() || home.starts_with(&at);
    (!wide && same(&key(&at), &key(&named))).then_some(at)
}

/// The folder to ask about, or nothing when Claude needs no answer from here.
pub(crate) fn question(folder: &str) -> Option<PathBuf> {
    let at = plain(folder, &std::env::home_dir()?)?;
    let config: Value = serde_json::from_slice(&std::fs::read(file()?).ok()?).ok()?;
    (!covered(&config, &at)).then_some(at)
}

pub(crate) fn grant(folder: &str) -> Result<(), String> {
    let at = std::env::home_dir().and_then(|home| plain(folder, &home));
    let at = at.ok_or("Thư mục này phải duyệt trong Claude trên máy tính.")?;
    write(&file().ok_or("Không thấy thư mục người dùng")?, &at)
}

/// Every open Claude writes this file too, one at a time behind this folder.
struct Turn(PathBuf);
impl Turn {
    fn take(file: &Path) -> Result<Self, String> {
        let mut name = file.as_os_str().to_owned();
        name.push(".lock");
        let lock = PathBuf::from(name);
        for _ in 0..60 {
            match std::fs::create_dir(&lock) {
                Ok(()) => return Ok(Self(lock)),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(error) => return Err(error.to_string()),
            }
        }
        Err("Claude đang ghi cấu hình. Thử lại sau vài giây.".into())
    }
}
impl Drop for Turn {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir(&self.0);
    }
}

fn write(file: &Path, folder: &Path) -> Result<(), String> {
    let said = |error: std::io::Error| format!("Không ghi được cấu hình Claude: {error}");
    let file = file.canonicalize().map_err(said)?;
    let _turn = Turn::take(&file)?;
    let mut config: Value = serde_json::from_slice(&std::fs::read(&file).map_err(said)?)
        .map_err(|_| "Không đọc được cấu hình Claude")?;
    let top = config
        .as_object_mut()
        .ok_or("Không đọc được cấu hình Claude")?;
    let projects = top
        .entry("projects")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or("Không đọc được cấu hình Claude")?;
    // Claude leaves names written both ways; the one in use keeps its settings.
    let name = key(folder);
    let project = projects.entry(name).or_insert_with(|| json!({}));
    project
        .as_object_mut()
        .ok_or("Không đọc được cấu hình Claude")?
        .insert("hasTrustDialogAccepted".into(), json!(true));
    let body = serde_json::to_vec_pretty(&config).map_err(|e| e.to_string())?;
    let mut fresh = file.clone().into_os_string();
    fresh.push(format!(".tmp.{}", uuid::Uuid::new_v4()));
    let fresh = PathBuf::from(fresh);
    let done = std::fs::copy(&file, &fresh)
        .and_then(|_| std::fs::write(&fresh, body))
        .and_then(|()| std::fs::rename(&fresh, &file));
    if done.is_err() {
        let _ = std::fs::remove_file(&fresh);
    }
    done.map_err(said)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_yes_covers_that_folder_and_keeps_the_rest_of_the_file() {
        let root = std::env::temp_dir().join(format!("claudex-trust-{}", uuid::Uuid::new_v4()));
        let work = root.join("việc");
        std::fs::create_dir_all(work.join("trong")).unwrap();
        let file = root.join(".claude.json");
        std::fs::write(
            &file,
            r#"{"numStartups":3,"cost":1.25,"projects":{"/khác":{"allowedTools":["x"]}}}"#,
        )
        .unwrap();
        let read = || -> Value { serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap() };
        assert!(!covered(&read(), &work));
        write(&file, &work).unwrap();
        let after = read();
        assert!(covered(&after, &work) && covered(&after, &work.join("trong")));
        assert!(!covered(&after, &root));
        assert_eq!(after["numStartups"], 3);
        assert_eq!(after["cost"], 1.25);
        assert_eq!(after["projects"]["/khác"]["allowedTools"][0], "x");
        // Nothing is left behind, and a file being written is waited for.
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 2);
        std::fs::create_dir(root.join(".claude.json.lock")).unwrap();
        assert!(write(&file, &root).is_err());
        assert!(!covered(&read(), &root));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn wide_or_unclear_folders_are_left_to_claude() {
        let temp = std::env::temp_dir().canonicalize().unwrap();
        let temp = PathBuf::from(temp.to_string_lossy().trim_start_matches(r"\\?\"));
        let home = temp.join(format!("claudex-home-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(home.join("du-an")).unwrap();
        assert_eq!(plain("~/du-an", &home), Some(home.join("du-an")));
        assert_eq!(plain("~", &home), None);
        assert_eq!(plain(&temp.to_string_lossy(), &home), None);
        assert_eq!(plain("du-an", &home), None);
        assert_eq!(plain("~/khong-co", &home), None);
        assert_eq!(plain("//may/chung", &home), None);
        std::fs::remove_dir_all(home).unwrap();
    }
}
