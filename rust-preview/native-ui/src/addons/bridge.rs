//! The bridge shipped with this Claudex, installed only by its Settings button.
//! Inspection reads the clients' user registrations, never a project's files.
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    io::Write,
    path::{Component, Path, PathBuf},
};

const NAME: &str = "bridge-claude-codex";
const FILES: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/claudex_bridge.rs"));

#[derive(Debug, PartialEq)]
enum State {
    Missing,
    Current(String),
    Old(String),
    Disabled,
    Unknown,
}
impl State {
    fn label(&self) -> String {
        let released = |version: &str| version.split('+').next().unwrap_or(version).to_owned();
        match self {
            Self::Missing => "chưa cài".into(),
            Self::Current(version) => released(version),
            Self::Old(version) => format!("{} (cũ)", released(version)),
            Self::Disabled => "đã tắt".into(),
            Self::Unknown => "chưa xác minh được".into(),
        }
    }
}

pub(super) struct Status {
    pub ready: bool,
    pub detail: String,
    pub action: &'static str,
}

fn version(files: &[(&str, &[u8])]) -> Option<String> {
    let (_, bytes) = files.iter().find(|(name, _)| *name == "package.json")?;
    let package: Value = serde_json::from_slice(bytes).ok()?;
    (package["name"] == "claude-codex-bridge")
        .then(|| package["version"].as_str().map(str::to_owned))?
}
fn semver(text: &str) -> Option<[u64; 3]> {
    let released = text.split('+').next()?;
    // The old installer used this suffix in Claude's cache; a prerelease of
    // some other kind is not evidence that a stable bundled release is loaded.
    let released = released.split("-codex.").next()?;
    let mut parts = released.split('.');
    let result = [
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    ];
    parts.next().is_none().then_some(result)
}
fn classify(found: &str, wanted: &str) -> State {
    match (semver(found), semver(wanted)) {
        (Some(found_version), Some(wanted_version)) if found_version >= wanted_version => {
            State::Current(found.to_owned())
        }
        (Some(_), Some(_)) => State::Old(found.to_owned()),
        _ => State::Unknown,
    }
}
fn json(path: &Path) -> Result<Option<Value>, ()> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
            .map(Some)
            .map_err(|_| ()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(()),
    }
}
fn bridge_selector(name: &str) -> bool {
    name.starts_with("bridge-claude-codex@") || name.starts_with("multi-agent-bridge@")
}
fn manifest(folder: &Path, app: &str, wanted: &str) -> State {
    let Ok(Some(doc)) = json(&folder.join(format!(".{app}-plugin/plugin.json"))) else {
        return State::Unknown;
    };
    if doc["name"] != NAME || !folder.join("scripts/mcp.mjs").is_file() {
        return State::Unknown;
    }
    doc["version"]
        .as_str()
        .map_or(State::Unknown, |found| classify(found, wanted))
}

fn claude(home: &Path, wanted: &str) -> State {
    let read = || -> Result<State, ()> {
        let Some(list) = json(&home.join("plugins/installed_plugins.json"))? else {
            return Ok(State::Missing);
        };
        let plugins = list["plugins"].as_object().ok_or(())?;
        let settings = json(&home.join("settings.json"))?.unwrap_or_default();
        if settings
            .get("enabledPlugins")
            .is_some_and(|value| !value.is_object())
        {
            return Err(());
        }
        let copies: Vec<_> = plugins
            .iter()
            .filter(|(name, _)| bridge_selector(name))
            .flat_map(|(name, copies)| {
                copies
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|copy| copy["scope"] == "user")
                    .map(move |copy| (name, copy))
            })
            .collect();
        if copies.is_empty() {
            return Ok(State::Missing);
        }
        if copies.iter().any(|(name, _)| {
            settings["enabledPlugins"]
                .get(name.as_str())
                .is_some_and(|value| !value.is_boolean())
        }) {
            return Err(());
        }
        let enabled: Vec<_> = copies
            .iter()
            .filter(|(name, _)| settings["enabledPlugins"][name.as_str()] != false)
            .collect();
        if enabled.is_empty() {
            return Ok(State::Disabled);
        }
        if enabled.len() != 1 {
            return Ok(State::Unknown);
        }
        let (name, copy) = enabled[0];
        if !name.starts_with(&format!("{NAME}@")) {
            return Ok(State::Old("multi-agent-bridge".into()));
        }
        let market = name.split_once('@').ok_or(())?.1;
        let markets = json(&home.join("plugins/known_marketplaces.json"))?.unwrap_or_default();
        let local = &markets[market];
        // Claude loads a directory marketplace in place. Its cache registry may
        // still name a previous version, so inspect that registered source first.
        let folder = if matches!(
            local["source"]["source"].as_str(),
            Some("directory" | "local")
        ) {
            local["source"]["path"]
                .as_str()
                .or_else(|| local["installLocation"].as_str())
                .map(PathBuf::from)
                .filter(|path| {
                    path.is_absolute() && path.join(".claude-plugin/plugin.json").is_file()
                })
        } else {
            None
        }
        .or_else(|| copy["installPath"].as_str().map(PathBuf::from));
        Ok(folder
            .filter(|path| path.is_absolute())
            .map_or(State::Unknown, |path| manifest(&path, "claude", wanted)))
    };
    read().unwrap_or(State::Unknown)
}

// Multiple versions can coexist while old conversations are still open.
// Ask the native catalog which exact version new sessions use. Never
// assume that the newest directory is the one the user enabled.
fn selected_copy(cache: &Path, selector: &str, installed: &Value, wanted: &str) -> State {
    let mut rows = installed["installed"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| row["pluginId"] == selector && row["installed"] == true);
    let Some(row) = rows.next() else {
        return State::Unknown;
    };
    if rows.next().is_some() {
        return State::Unknown;
    }
    if row["enabled"] == false {
        return State::Disabled;
    }
    let Some(id) = row["version"]
        .as_str()
        .filter(|v| safe_name(v) && !v.contains('/') && semver(v).is_some())
    else {
        return State::Unknown;
    };
    let found = manifest(&cache.join(id), "codex", wanted);
    match &found {
        State::Old(v) | State::Current(v) if v == id => found,
        _ => State::Unknown,
    }
}

fn registered_copy(cache: &Path, selector: &str, wanted: &str, home: &Path) -> State {
    let read = || {
        let exe = super::find("codex", &super::usual())
            .or_else(|| {
                let path = PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
                    .join("Programs/OpenAI/Codex/bin/codex.exe");
                path.is_file().then_some(path)
            })
            .or_else(|| {
                let path = PathBuf::from("/Applications/Codex.app/Contents/Resources/codex");
                path.is_file().then_some(path)
            })?;
        let raw = super::run(
            &exe,
            &["plugin".as_ref(), "list".as_ref(), "--json".as_ref()],
            home,
        )
        .ok()?;
        let installed = serde_json::from_str(&raw).ok()?;
        Some(selected_copy(cache, selector, &installed, wanted))
    };
    read().unwrap_or(State::Unknown)
}

fn codex(home: &Path, wanted: &str) -> State {
    let read = || -> Result<State, ()> {
        let text = match fs::read_to_string(home.join("config.toml")) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(State::Missing);
            }
            Err(_) => return Err(()),
        };
        let doc: toml::Value =
            toml::from_str(text.trim_start_matches('\u{feff}')).map_err(|_| ())?;
        let Some(plugins) = doc.get("plugins") else {
            return Ok(State::Missing);
        };
        let copies: Vec<_> = plugins
            .as_table()
            .ok_or(())?
            .iter()
            .filter(|(name, _)| bridge_selector(name))
            .collect();
        if copies.is_empty() {
            return Ok(State::Missing);
        }
        if copies.iter().any(|(_, value)| {
            !value.is_table()
                || value
                    .get("enabled")
                    .is_some_and(|enabled| !enabled.is_bool())
        }) {
            return Err(());
        }
        let enabled: Vec<_> = copies
            .iter()
            .filter(|(_, value)| value.get("enabled").and_then(toml::Value::as_bool) != Some(false))
            .collect();
        if enabled.is_empty() {
            return Ok(State::Disabled);
        }
        if enabled.len() != 1 {
            return Err(());
        }
        let (name, _) = enabled[0];
        if !name.starts_with(&format!("{NAME}@")) {
            return Ok(State::Old("multi-agent-bridge".into()));
        }
        let market = name.split_once('@').ok_or(())?.1;
        if !safe_name(market) || market.contains('/') {
            return Err(());
        }
        let cache = home.join("plugins/cache").join(market).join(NAME);
        let copies: Vec<_> = fs::read_dir(&cache)
            .map_err(|_| ())?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| ())?
            .into_iter()
            .filter(|path| path.is_dir())
            .collect();
        Ok(if copies.len() == 1 {
            manifest(&copies[0], "codex", wanted)
        } else if copies.len() > 1 {
            registered_copy(&cache, name, wanted, home)
        } else {
            State::Unknown
        })
    };
    read().unwrap_or(State::Unknown)
}

fn states(wanted: &str) -> (State, State) {
    let codex_home = std::env::var_os("CODEX_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::home_dir().unwrap_or_default().join(".codex"));
    (
        claude(&super::claude_home(), wanted),
        codex(&codex_home, wanted),
    )
}
// Registration and runtime dependencies are independent. Reading Settings
// never runs a package manager or starts the daemon.
fn prerequisites() -> String {
    let dirs = super::usual();
    let mut missing = Vec::new();
    if super::find("node", &dirs).is_none() {
        missing.push("Node.js 20+");
    }
    let python = std::env::var_os("CLAUDEX_WORKER_PYTHON")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .or_else(|| super::find(if cfg!(windows) { "python" } else { "python3" }, &dirs));
    if !python.is_some_and(|path| path.is_file()) {
        missing.push("Python 3.10+");
    }
    let native = super::find("codex", &dirs).is_some()
        || std::env::var_os("LOCALAPPDATA").is_some_and(|dir| {
            PathBuf::from(dir)
                .join("Programs/OpenAI/Codex/bin/codex.exe")
                .is_file()
        })
        || cfg!(target_os = "macos")
            && Path::new("/Applications/Codex.app/Contents/Resources/codex").is_file();
    if !native {
        missing.push("Codex CLI");
    }
    if missing.is_empty() {
        String::new()
    } else {
        format!("Thiếu {} để tạo worker. ", missing.join(", "))
    }
}

pub(super) fn status() -> Status {
    let wanted = version(FILES).unwrap_or_default();
    let (claude, codex) = states(&wanted);
    let ready = matches!(&claude, State::Current(_)) && matches!(&codex, State::Current(_));
    let disabled = claude == State::Disabled || codex == State::Disabled;
    let needs = |state: &State| matches!(state, State::Missing | State::Old(_));
    Status {
        ready,
        detail: format!(
            "{}Claude: {} · Codex: {} · Gói đi kèm {}{}",
            prerequisites(),
            claude.label(),
            codex.label(),
            if wanted.is_empty() {
                "không hợp lệ"
            } else {
                &wanted
            },
            if disabled {
                ". Giữ nguyên bên đã tắt."
            } else {
                ""
            }
        ),
        action: if ready {
            ""
        } else if needs(&claude) || needs(&codex) {
            if claude == State::Missing && codex == State::Missing {
                "Cài"
            } else {
                "Cập nhật"
            }
        } else if disabled {
            ""
        } else {
            "Kiểm tra"
        },
    }
}

/// A portable relative file name, including on Windows (no ADS or device names).
fn safe_name(name: &str) -> bool {
    if name.is_empty()
        || name
            .chars()
            .any(|ch| ch.is_control() || "\\:<>\"|?*".contains(ch))
        || name.starts_with('/')
    {
        return false;
    }
    Path::new(name)
        .components()
        .all(|part| matches!(part, Component::Normal(_)))
        && name.split('/').all(|part| {
            let stem = part
                .split('.')
                .next()
                .unwrap_or_default()
                .to_ascii_uppercase();
            !part.is_empty()
                && !part.ends_with(['.', ' '])
                && !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
                && !(stem.len() == 4
                    && (stem.starts_with("COM") || stem.starts_with("LPT"))
                    && stem.as_bytes()[3].is_ascii_digit())
        })
}
fn linked(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_type().is_symlink() || meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}
fn directory(path: &Path) -> Result<(), String> {
    let mut ancestors: Vec<_> = path.ancestors().collect();
    ancestors.reverse();
    for part in ancestors {
        match fs::symlink_metadata(part) {
            Ok(meta) if !linked(&meta) && meta.is_dir() => {}
            Ok(_) => return Err("Thư mục bộ cầu nối chứa liên kết hoặc tệp lạ; giữ nguyên.".into()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(part).map_err(|error| error.to_string())?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    fs::set_permissions(part, fs::Permissions::from_mode(0o700))
                        .map_err(|error| error.to_string())?;
                }
            }
            Err(error) => return Err(error.to_string()),
        }
    }
    Ok(())
}
fn matches_bundle(root: &Path, files: &[(&str, &[u8])]) -> bool {
    fn visit(root: &Path, here: &Path, seen: &mut BTreeSet<String>) -> std::io::Result<()> {
        if linked(&fs::symlink_metadata(here)?) {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        for entry in fs::read_dir(here)? {
            let entry = entry?;
            let path = entry.path();
            let meta = fs::symlink_metadata(&path)?;
            if linked(&meta) {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
            if meta.is_dir() {
                visit(root, &path, seen)?;
            } else if meta.is_file() {
                seen.insert(
                    path.strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
            } else {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
        }
        Ok(())
    }
    let mut seen = BTreeSet::new();
    visit(root, root, &mut seen).is_ok()
        && seen.len() == files.len()
        && files.iter().all(|(name, bytes)| {
            seen.contains(*name) && fs::read(root.join(name)).is_ok_and(|there| there == *bytes)
        })
}
fn put(root: &Path, files: &[(&str, &[u8])]) -> Result<PathBuf, String> {
    let mut names = BTreeSet::new();
    let mut hash = Sha256::new();
    for (name, bytes) in files {
        if !safe_name(name) || !names.insert(name.to_ascii_lowercase()) {
            return Err("Gói cầu nối có tên tệp không an toàn hoặc trùng lặp.".into());
        }
        hash.update((name.len() as u64).to_le_bytes());
        hash.update(name.as_bytes());
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(bytes);
    }
    if files.is_empty()
        || version(files).and_then(|text| semver(&text)).is_none()
        || !names.contains("scripts/install.mjs")
    {
        return Err("Bản Claudex này không kèm bộ cầu nối hợp lệ.".into());
    }
    directory(root)?;
    let stamp: String = hash
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let destination = root.join(stamp);
    if destination
        .try_exists()
        .map_err(|error| error.to_string())?
    {
        return if matches_bundle(&destination, files) {
            Ok(destination)
        } else {
            Err("Bộ cầu nối đã bị sửa ngoài Claudex; giữ nguyên, chưa cài đặt.".into())
        };
    }
    let staging = root.join(format!(".stage-{}", uuid::Uuid::new_v4()));
    directory(&staging)?;
    let prepare = || -> Result<(), String> {
        for (name, bytes) in files {
            let path = staging.join(name);
            directory(path.parent().ok_or("Tên tệp cầu nối không đúng")?)?;
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
                .map_err(|error| error.to_string())?;
            file.write_all(bytes).map_err(|error| error.to_string())?;
            file.sync_all().map_err(|error| error.to_string())?;
        }
        fs::rename(&staging, &destination).map_err(|error| error.to_string())
    };
    let result = prepare();
    if result.is_err() {
        // This random directory contains only files just created above. Never
        // remove or replace a pre-existing, unknown destination.
        let _ = fs::remove_dir_all(&staging);
    }
    result.map(|()| destination)
}

fn selection(claude: &State, codex: &State, wanted: &str) -> Result<&'static str, String> {
    if *claude == State::Unknown || *codex == State::Unknown {
        return Err("Không đọc chắc chắn được bản cầu nối hiện có. Kiểm tra đăng ký tiện ích trong Claude/Codex; chưa thay đổi gì.".into());
    }
    // A shared local stage can also be read in place by the other client.
    // Never replace it with an older app bundle, even when updating one side.
    if [claude, codex]
        .into_iter()
        .any(|state| matches!(state, State::Current(found) if semver(found) > semver(&wanted)))
    {
        return Err("Có bên đang dùng cầu nối mới hơn gói đi kèm. Hãy cập nhật Claudex trước; các bản hiện có được giữ nguyên.".into());
    }
    Ok(
        match (*claude == State::Disabled, *codex == State::Disabled) {
            (true, true) => {
                return Err(
                    "Cầu nối đã tắt ở cả Claude và Codex. Claudex giữ nguyên lựa chọn này.".into(),
                );
            }
            (true, false) => "--codex",
            (false, true) => "--claude",
            (false, false) => "--all",
        },
    )
}

pub(super) fn install() -> Result<String, String> {
    let wanted = version(FILES).ok_or("Bản Claudex này thiếu bộ cầu nối.")?;
    let (claude, codex) = states(&wanted);
    let selection = selection(&claude, &codex, &wanted)?;
    let node = super::find("node", &super::usual())
        .ok_or("Cần cài Node.js 20 trở lên rồi thử lại. Claudex không tự tải runtime.")?;
    let home = std::env::home_dir().ok_or("Không thấy thư mục người dùng")?;
    let node_version = super::run(&node, &["--version".as_ref()], &home)?;
    if node_version
        .trim()
        .trim_start_matches('v')
        .split('.')
        .next()
        .and_then(|part| part.parse::<u32>().ok())
        .is_none_or(|major| major < 20)
    {
        return Err("Cần Node.js 20 trở lên để cài cầu nối.".into());
    }
    let folder = put(&home.join(".claudex/bridge-bundles"), FILES)?;
    // Install at user scope. Keep all approvals and disabled states intact.
    super::run(
        &node,
        &[
            "scripts/install.mjs".as_ref(),
            selection.as_ref(),
            "--keep-permissions".as_ref(),
        ],
        &folder,
    )?;
    let (now_claude, now_codex) = states(&wanted);
    let selected_ready = (selection == "--codex" || matches!(now_claude, State::Current(_)))
        && (selection == "--claude" || matches!(now_codex, State::Current(_)));
    let disabled_preserved = (claude != State::Disabled || now_claude == State::Disabled)
        && (codex != State::Disabled || now_codex == State::Disabled);
    if !selected_ready || !disabled_preserved {
        return Err(format!(
            "Trình cài đã kết thúc nhưng chưa xác minh được bản mới. Claude: {}; Codex: {}. Không tự thử lại.",
            now_claude.label(),
            now_codex.label()
        ));
    }
    Ok(format!(
        "Đã cập nhật cầu nối {wanted}. {}{}Phiên mới sẽ dùng bản này. Phiên đang mở cần nạp lại plugin hoặc mở lại khi thuận tiện.",
        prerequisites(),
        if selection == "--all" {
            ""
        } else {
            "Bên đã tắt được giữ nguyên. "
        }
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temporary() -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("claudex-bridge-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        // macOS puts TMPDIR under /var, a system link to /private/var.
        // Resolve only the fresh fixture, never a caller's installation path.
        #[cfg(target_os = "macos")]
        let path = path.canonicalize().unwrap();
        path
    }
    fn write(path: &Path, value: Value) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, serde_json::to_vec(&value).unwrap()).unwrap();
    }
    fn runtime(path: &Path, app: &str, version: &str) {
        write(
            &path.join(format!(".{app}-plugin/plugin.json")),
            json!({"name":NAME,"version":version}),
        );
        fs::create_dir_all(path.join("scripts")).unwrap();
        fs::write(path.join("scripts/mcp.mjs"), "").unwrap();
    }
    #[test]
    fn installed_stamps_and_newer_versions_are_not_downgraded() {
        assert_eq!(
            classify("1.2.3+codex.123", "1.2.4"),
            State::Old("1.2.3+codex.123".into())
        );
        assert!(matches!(
            classify("1.2.4+codex.123", "1.2.4"),
            State::Current(_)
        ));
        assert!(matches!(classify("1.3.0", "1.2.4"), State::Current(_)));
        assert_eq!(classify("unknown", "1.2.4"), State::Unknown);
        assert_eq!(classify("1.2.4-beta", "1.2.4"), State::Unknown);
    }
    #[test]
    fn an_update_never_enables_a_disabled_peer_or_replaces_a_newer_stage() {
        assert_eq!(
            selection(&State::Disabled, &State::Missing, "1.2.4").unwrap(),
            "--codex"
        );
        assert_eq!(
            selection(&State::Missing, &State::Disabled, "1.2.4").unwrap(),
            "--claude"
        );
        assert_eq!(
            selection(&State::Missing, &State::Missing, "1.2.4").unwrap(),
            "--all"
        );
        assert!(selection(&State::Disabled, &State::Disabled, "1.2.4").is_err());
        assert!(selection(&State::Current("1.3.0".into()), &State::Missing, "1.2.4").is_err());
        assert!(selection(&State::Unknown, &State::Missing, "1.2.4").is_err());
    }
    #[test]
    fn a_codex_cache_without_registration_is_not_installed_and_disabled_stays_off() {
        let root = temporary();
        runtime(
            &root.join("plugins/cache/personal").join(NAME).join("1.2.4"),
            "codex",
            "1.2.4",
        );
        assert_eq!(codex(&root, "1.2.4"), State::Missing);
        fs::write(
            root.join("config.toml"),
            format!("[plugins.\"{NAME}@personal\"]\nenabled = false\n"),
        )
        .unwrap();
        assert_eq!(codex(&root, "1.2.4"), State::Disabled);
        fs::write(
            root.join("config.toml"),
            format!("[plugins.\"{NAME}@personal\"]\nenabled = true\n"),
        )
        .unwrap();
        assert_eq!(codex(&root, "1.2.4"), State::Current("1.2.4".into()));
        fs::write(root.join("config.toml"), "[broken").unwrap();
        assert_eq!(codex(&root, "1.2.4"), State::Unknown);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn stale_cache_cannot_choose_or_mask_the_registered_version() {
        let root = temporary();
        let selector = format!("{NAME}@personal");
        let catalog = |v: &str| json!({"installed":[{"pluginId":selector,"installed":true,"enabled":true,"version":v}]});
        for version in ["1.2.3+codex.1", "1.2.4+codex.2"] {
            runtime(&root.join(version), "codex", version);
            assert_eq!(
                selected_copy(&root, &selector, &catalog(version), "1.2.4"),
                classify(version, "1.2.4")
            );
        }
        assert_eq!(
            selected_copy(&root, &selector, &catalog("1.3.0"), "1.2.4"),
            State::Unknown
        );
        assert_eq!(
            selected_copy(&root, &selector, &catalog("../1.2.4"), "1.2.4"),
            State::Unknown
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "reads both native client registrations on the integration test system"]
    fn installed_bridge_matches_bundle() {
        let actual = status();
        assert!(actual.ready, "{}", actual.detail);
        println!("{}", actual.detail);
    }

    #[test]
    fn claude_reads_the_local_source_and_respects_its_disabled_setting() {
        let root = temporary();
        let source = root.join("stage");
        runtime(&source, "claude", "1.2.4+codex.123");
        write(
            &root.join("plugins/installed_plugins.json"),
            json!({"plugins":{
                "bridge-claude-codex@local":[{"scope":"user","version":"1.2.3","installPath":root.join("old-cache")}]
            }}),
        );
        write(
            &root.join("plugins/known_marketplaces.json"),
            json!({"local":{"source":{"source":"directory","path":source}}}),
        );
        assert_eq!(
            claude(&root, "1.2.4"),
            State::Current("1.2.4+codex.123".into())
        );
        write(
            &root.join("settings.json"),
            json!({"enabledPlugins":{"bridge-claude-codex@local":false}}),
        );
        assert_eq!(claude(&root, "1.2.4"), State::Disabled);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn unsafe_portable_names_and_case_collisions_are_refused() {
        for name in [
            "../escape",
            "/absolute",
            "C:/absolute",
            "a\\escape",
            "a:ads",
            "a/../escape",
            "CON.txt",
            "a/trailing.",
            "a//b",
        ] {
            assert!(!safe_name(name), "{name}");
        }
        assert!(safe_name(".claude-plugin/plugin.json"));
        let root = temporary();
        assert!(put(&root, &[("A.mjs", b"a"), ("a.mjs", b"b")]).is_err());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn bundle_staging_is_repeatable_and_preserves_modified_files() {
        let root = temporary();
        let files: &[(&str, &[u8])] = &[
            (
                "package.json",
                br#"{"name":"claude-codex-bridge","version":"1.2.4"}"#,
            ),
            ("scripts/install.mjs", b"// fixture: never executed"),
        ];
        let destination = put(&root, files).unwrap();
        assert_eq!(put(&root, files).unwrap(), destination);
        fs::write(destination.join("scripts/install.mjs"), "user edit").unwrap();
        assert!(put(&root, files).is_err());
        assert_eq!(
            fs::read_to_string(destination.join("scripts/install.mjs")).unwrap(),
            "user edit"
        );
        fs::remove_dir_all(root).unwrap();
    }
}
