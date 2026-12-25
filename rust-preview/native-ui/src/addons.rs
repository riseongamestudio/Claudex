//! What Claudex works with on this computer, and one button to put each in
//! place: its own plugin for Claude, the bridge between Claude and Codex, and
//! Cockpit Tools. Nothing is installed without that button.
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Mutex,
        atomic::{AtomicI32, Ordering},
    },
};

const OURS: &str = "claudex@claudex";
const BRIDGE: &str = "https://github.com/KeeVeeG/multi-agent-bridge";
const COCKPIT: &str = "https://github.com/jlcodes99/cockpit-tools/releases/latest";
const NEW_SESSIONS: &str =
    "Đã xong. Phiên Claude mở sau lúc này dùng được ngay; phiên đang mở thì gõ /reload-plugins.";
/// The one being worked on, or -1.
static BUSY: AtomicI32 = AtomicI32::new(-1);

/// Where Claude keeps its settings.
fn claude_home() -> PathBuf {
    std::env::var_os("CLAUDE_CONFIG_DIR").map_or_else(
        || std::env::home_dir().unwrap_or_default().join(".claude"),
        PathBuf::from,
    )
}

/// The version of a plugin installed for every session of this person.
fn plugin(home: &Path, wanted: impl Fn(&str) -> bool) -> Option<String> {
    let bytes = std::fs::read(home.join("plugins/installed_plugins.json")).ok()?;
    let list: Value = serde_json::from_slice(&bytes).ok()?;
    list["plugins"]
        .as_object()?
        .iter()
        .filter(|(name, _)| wanted(name))
        .flat_map(|(_, copies)| copies.as_array().into_iter().flatten())
        .find(|copy| copy["scope"] == "user")
        .map(|copy| copy["version"].as_str().unwrap_or_default().to_owned())
}
fn ours(home: &Path) -> Option<String> {
    plugin(home, |name| name == OURS)
}
/// Whether every session Claude starts has our plugin.
pub(crate) fn in_claude() -> bool {
    ours(&claude_home()).is_some()
}
fn bridged(home: &Path) -> bool {
    plugin(home, |name| {
        name.starts_with("bridge-claude-codex@") || name.starts_with("multi-agent-bridge@")
    })
    .is_some()
}

/// A program by name, from where it usually is and then from PATH.
fn find(name: &str, usual: &[PathBuf]) -> Option<PathBuf> {
    let file = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_owned()
    };
    let path = std::env::var_os("PATH").unwrap_or_default();
    usual
        .iter()
        .cloned()
        .chain(std::env::split_paths(&path))
        .map(|folder| folder.join(&file))
        .find(|program| program.is_file())
}
/// An app opened from the Mac's Dock gets a PATH without these.
fn usual() -> Vec<PathBuf> {
    let home = std::env::home_dir().unwrap_or_default();
    let mut places = vec![home.join(".local/bin")];
    if cfg!(target_os = "macos") {
        places.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"].map(PathBuf::from));
    }
    places
}

fn run(program: &Path, arguments: &[&std::ffi::OsStr], folder: &Path) -> Result<String, String> {
    let mut command = Command::new(program);
    command
        .args(arguments)
        .current_dir(folder)
        .stdin(std::process::Stdio::null());
    if let Ok(path) = std::env::join_paths(usual().into_iter().chain(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ))) {
        command.env("PATH", path);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let output = command.output().map_err(|e| e.to_string())?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    let said = [output.stderr, output.stdout]
        .iter()
        .map(|bytes| String::from_utf8_lossy(bytes).trim().to_owned())
        .find(|text| !text.is_empty())
        .unwrap_or_default();
    let last = said.lines().last().unwrap_or("Không rõ lý do");
    Err(last.chars().take(300).collect())
}

/// Claude Desktop brings a Claude Code of its own, and most people have no
/// other: `claude-code/<version>/<build>/` in Desktop's folder. The newest.
fn bundled(folders: &[PathBuf]) -> Option<PathBuf> {
    let inside = |folder: PathBuf| {
        let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
        entries
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
    };
    let version = |path: &Path| -> Option<Vec<u32>> {
        let name = path.file_name()?.to_str()?;
        name.split('.').map(|part| part.parse().ok()).collect()
    };
    let mut versions: Vec<_> = folders
        .iter()
        .flat_map(|folder| inside(folder.join("claude-code")))
        .filter_map(|path| Some((version(&path)?, path)))
        .collect();
    versions.sort();
    let file = if cfg!(windows) {
        "claude.exe"
    } else {
        "claude.app/Contents/MacOS/claude"
    };
    versions.into_iter().rev().find_map(|(_, path)| {
        std::iter::once(path.clone())
            .chain(inside(path))
            .map(|folder| folder.join(file))
            .find(|program| program.is_file())
    })
}
fn desktop_folders() -> Vec<PathBuf> {
    let from = |name| std::env::var_os(name).map(PathBuf::from);
    if cfg!(windows) {
        let local = from("LOCALAPPDATA").map(|folder| folder.join("Claude-Data"));
        let entries = local.and_then(|folder| std::fs::read_dir(folder).ok());
        let mut folders: Vec<_> = entries
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .collect();
        folders.extend(from("APPDATA").map(|folder| folder.join("Claude")));
        folders
    } else {
        let home = std::env::home_dir().unwrap_or_default();
        vec![home.join("Library/Application Support/Claude")]
    }
}

/// Claude Code goes on with a session in the background, as it was set.
pub(crate) fn go_on(history: &str, row: &crate::data::claude::Listed) -> Result<(), String> {
    let program = bundled(&desktop_folders())
        .or_else(|| find("claude", &usual()))
        .ok_or("Không thấy Claude Code trên máy này.")?;
    let folder = Path::new(&row.cwd);
    if !folder.is_dir() {
        return Err("Thư mục của phiên không còn trên máy này.".into());
    }
    let known = run(
        &program,
        &["agents", "--json", "--all"].map(std::ffi::OsStr::new),
        folder,
    )?;
    let mut words = vec!["--bg".to_owned(), "--resume".into(), history.into()];
    let wanted = options(row);
    let job = history.split('-').next().unwrap_or_default();
    match again(&wanted, went_on(history, &known).then(|| kept(job))) {
        Again::Fresh => words.extend(wanted),
        Again::AsBefore => {}
        // Claude Code removes the folder of a background session with it, and
        // this one may work in a folder of that kind.
        Again::Anew if apart(folder) => return Err(CHANGED.into()),
        Again::Anew => {
            run(&program, &["rm", job].map(std::ffi::OsStr::new), folder)?;
            words.extend(wanted);
        }
    }
    let words: Vec<_> = words.iter().map(std::ffi::OsStr::new).collect();
    run(&program, &words, folder).map(drop).map_err(|error| {
        if error.contains("disclaimer") {
            BYPASS.into()
        } else {
            error
        }
    })
}
/// Only the person can agree to this, once for each computer.
const BYPASS: &str = "Phiên đặt chế độ bỏ qua hỏi quyền, và Claude Code cần bạn đồng ý một lần trên máy tính: mở terminal, chạy claude --dangerously-skip-permissions rồi gửi lại.";

const CHANGED: &str = "Phiên đã đổi model hoặc chế độ quyền từ lần chạy trước. Mở phiên trong Claude một lần rồi gửi lại.";

fn options(row: &crate::data::claude::Listed) -> Vec<String> {
    let mode = match row.permission.as_str() {
        "default" => "manual",
        mode => mode,
    };
    [
        ("--model", row.model.as_str()),
        ("--effort", row.effort.as_str()),
        ("--permission-mode", mode),
    ]
    .into_iter()
    .filter(|(_, value)| !value.is_empty())
    .flat_map(|(flag, value)| [flag.to_owned(), value.to_owned()])
    .collect()
}
/// Whether Claude Code lists it among those that went on in the background.
fn went_on(history: &str, known: &str) -> bool {
    let known: Value = serde_json::from_str(known).unwrap_or_default();
    let mut jobs = known.as_array().into_iter().flatten();
    jobs.any(|job| job["kind"] == "background" && job["sessionId"] == history)
}
/// How it was set when it did.
fn kept(job: &str) -> Option<Vec<String>> {
    let file = claude_home().join("jobs").join(job).join("state.json");
    let state: Value = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    let flags = state["respawnFlags"].as_array()?.iter();
    flags.map(|flag| Some(flag.as_str()?.to_owned())).collect()
}
#[derive(Debug, PartialEq)]
enum Again {
    Fresh,
    AsBefore,
    Anew,
}
/// One that went on before keeps how it was set, and saying it again would begin
/// a copy. It must not go on with more than it is allowed by now.
fn again(wanted: &[String], before: Option<Option<Vec<String>>>) -> Again {
    let sorted = |flags: &[String]| {
        let mut pairs: Vec<_> = flags.chunks(2).map(<[String]>::to_vec).collect();
        pairs.sort();
        pairs
    };
    match before {
        None => Again::Fresh,
        Some(Some(kept)) if sorted(&kept) == sorted(wanted) => Again::AsBefore,
        Some(_) => Again::Anew,
    }
}
/// Whether a folder is a worktree of its own.
fn apart(folder: &Path) -> bool {
    folder.ancestors().any(|path| path.join(".git").is_file())
}
/// Ends it again. The conversation stays.
pub(crate) fn leave(history: &str) -> Result<(), String> {
    let job = history.split('-').next().unwrap_or_default();
    claude(&["stop", job].map(std::ffi::OsStr::new))
}

fn claude(arguments: &[&std::ffi::OsStr]) -> Result<(), String> {
    let program = find("claude", &usual())
        .or_else(|| bundled(&desktop_folders()))
        .ok_or("Không thấy Claude Code trên máy này. Cài Claude Code trước.")?;
    run(
        &program,
        arguments,
        &std::env::home_dir().unwrap_or_default(),
    )
    .map(drop)
}

fn install_ours() -> Result<String, String> {
    let folder = crate::claude_host::plugin_folder().ok_or("Không thấy thư mục người dùng")?;
    claude(&[
        "plugin".as_ref(),
        "install".as_ref(),
        "claudex".as_ref(),
        "--marketplace".as_ref(),
        folder.as_os_str(),
        "--scope".as_ref(),
        "user".as_ref(),
        "-y".as_ref(),
    ])?;
    Ok(NEW_SESSIONS.into())
}
fn remove_ours() -> Result<String, String> {
    claude(&["plugin", "uninstall", OURS, "--scope", "user"].map(std::ffi::OsStr::new))?;
    Ok("Đã gỡ. Phiên Claude đang mở còn dùng tới khi đóng.".into())
}

fn install_bridge() -> Result<String, String> {
    let (Some(git), Some(node)) = (find("git", &usual()), find("node", &usual())) else {
        return Err("Cần Git và Node.js để cài cầu nối.".into());
    };
    let plugins = std::env::home_dir().unwrap_or_default().join("plugins");
    let folder = plugins.join("multi-agent-bridge");
    std::fs::create_dir_all(&plugins).map_err(|e| e.to_string())?;
    if folder.join(".git").is_dir() {
        run(
            &git,
            &["pull", "--ff-only"].map(std::ffi::OsStr::new),
            &folder,
        )?;
    } else {
        run(
            &git,
            &[
                "clone".as_ref(),
                "--depth".as_ref(),
                "1".as_ref(),
                BRIDGE.as_ref(),
                folder.as_os_str(),
            ],
            &plugins,
        )?;
    }
    run(&node, &["scripts/install.mjs".as_ref()], &folder)?;
    Ok("Đã xong. Thoát hẳn rồi mở lại Claude và Codex để dùng cầu nối.".into())
}

/// What the last press came to, until the next one.
static OUTCOME: Mutex<Option<Result<String, String>>> = Mutex::new(None);

pub fn reply() -> Value {
    let home = claude_home();
    let busy = BUSY.load(Ordering::Acquire);
    let row = |at: i32, title: &str, detail: &str, there: bool, action: &str| {
        json!({"title":title,"detail":detail,"installed":there,"enabled":busy < 0,
            "action":if busy == at { "Đang làm…" } else { action }})
    };
    let ours = ours(&home).is_some();
    let bridge = bridged(&home);
    let cockpit = crate::claude_accounts::program().is_some();
    let codex = crate::codex_relay::installed();
    let outcome = OUTCOME.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let mut addons = vec![
        row(
            0,
            "Điều khiển phiên Claude",
            "Nhắn tin, trả lời câu hỏi, dừng phiên Claude từ đây",
            ours,
            if ours { "Gỡ" } else { "Cài" },
        ),
        row(
            1,
            "Cầu nối Claude và Codex",
            "Cho phiên Claude và phiên Codex nhắn cho nhau",
            bridge,
            if bridge { "" } else { "Cài" },
        ),
        row(
            2,
            "Cockpit Tools",
            "Giữ tài khoản Codex và Claude, xem hạn mức, đổi tài khoản",
            cockpit,
            if cockpit {
                ""
            } else if crate::claude_accounts::outdated() {
                "Cập nhật"
            } else {
                "Tải về"
            },
        ),
    ];
    // Last: a phone names a row by its place.
    if crate::codex_relay::carried() || codex {
        addons.push(row(
            3,
            "Điều khiển phiên Codex",
            "Nhắn tin, trả lời câu hỏi, dừng phiên Codex từ đây",
            codex,
            if codex { "Gỡ" } else { "Cài" },
        ));
    }
    json!({"busy":busy >= 0,
    "failed":matches!(outcome, Some(Err(_))),
    "notice":outcome.map(|done| done.unwrap_or_else(|error| error)),
    "addons":addons})
}

/// Does what the button said when it was pressed. `installed` is what the
/// person saw: a late press never undoes what was done meanwhile.
pub fn press(request: &Value) -> Value {
    let done = |outcome| {
        *OUTCOME.lock().unwrap_or_else(|e| e.into_inner()) = outcome;
    };
    let home = claude_home();
    let there = request["installed"] == true;
    let work: fn() -> Result<String, String> = match request["addon"].as_i64() {
        Some(0) if ours(&home).is_some() != there => return reply(),
        Some(0) if there => remove_ours,
        Some(0) => install_ours,
        Some(1) if bridged(&home) => return reply(),
        Some(1) => install_bridge,
        Some(2) => {
            done(Some(if crate::apk_client::open_app(COCKPIT) {
                Ok("Tải bản cho máy này trên trang vừa mở rồi cài đặt.".into())
            } else {
                Err("Không mở được trình duyệt.".into())
            }));
            return reply();
        }
        Some(3) if crate::codex_relay::installed() != there => return reply(),
        Some(3) if there => crate::codex_relay::remove,
        Some(3) => crate::codex_relay::install,
        _ => return json!({"error":"Bản Claudex trên máy tính cần cập nhật"}),
    };
    let at = request["addon"].as_i64().unwrap_or(0) as i32;
    if BUSY
        .compare_exchange(-1, at, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        done(None);
        std::thread::spawn(move || {
            let outcome = work();
            *OUTCOME.lock().unwrap_or_else(|e| e.into_inner()) = Some(outcome);
            BUSY.store(-1, Ordering::Release);
        });
    }
    reply()
}

/// Claude runs its own copy of the plugin, and Codex one of the relay. After
/// Claudex is updated, so are they.
pub fn refresh_ours() {
    std::thread::spawn(|| {
        crate::codex_relay::refresh();
        let ours = crate::claude_host::plugin_version();
        if self::ours(&claude_home()).is_some_and(|there| there != ours) {
            let name = |text| std::ffi::OsStr::new(text);
            let _ = claude(&["plugin", "marketplace", "update", "claudex"].map(name));
            let _ = claude(&["plugin", "update", OURS, "--scope", "user"].map(name));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_goes_on_as_it_was_set_and_never_as_a_copy() {
        let mut row = crate::data::claude::sample("id", "D:/work");
        row.model = "claude-opus-5-6".into();
        row.permission = "default".into();
        let wanted = options(&row);
        assert_eq!(
            wanted.join(" "),
            "--model claude-opus-5-6 --permission-mode manual"
        );
        let open = r#"[{"kind":"interactive","sessionId":"h"}]"#;
        let before = r#"[{"kind":"background","sessionId":"h"}]"#;
        assert!(!went_on("h", "[]") && !went_on("h", open) && went_on("h", before));
        assert_eq!(again(&wanted, None), Again::Fresh);
        let flags = |all: &str| Some(Some(all.split(' ').map(str::to_owned).collect()));
        let same = flags("--permission-mode manual --model claude-opus-5-6");
        assert_eq!(again(&wanted, same), Again::AsBefore);
        // Allowed less since, or nobody knows how much.
        let more = flags("--model claude-opus-5-6 --permission-mode bypassPermissions");
        assert_eq!(again(&wanted, more), Again::Anew);
        assert_eq!(again(&wanted, Some(None)), Again::Anew);
    }

    #[test]
    fn only_a_copy_for_every_session_counts() {
        let home = std::env::temp_dir().join(format!("claudex-addons-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(home.join("plugins")).unwrap();
        let write = |body: &str| {
            std::fs::write(home.join("plugins/installed_plugins.json"), body).unwrap();
        };
        let ours = || plugin(&home, |name| name == OURS);
        assert_eq!(ours(), None);
        write(r#"{"plugins":{"claudex@claudex":[{"scope":"project","version":"1.0.0"}]}}"#);
        assert_eq!(ours(), None);
        write(
            r#"{"plugins":{"claudex@claudex":[{"scope":"project","version":"1"},{"scope":"user","version":"2"}],
            "bridge-claude-codex@any":[{"scope":"user"}]}}"#,
        );
        assert_eq!(ours().as_deref(), Some("2"));
        assert!(bridged(&home));
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn the_newest_claude_that_desktop_brought_is_used() {
        let root = std::env::temp_dir().join(format!("claudex-bundled-{}", uuid::Uuid::new_v4()));
        let file = if cfg!(windows) {
            "claude.exe"
        } else {
            "claude.app/Contents/MacOS/claude"
        };
        assert_eq!(bundled(std::slice::from_ref(&root)), None);
        let program = |version: &str| {
            root.join("claude-code")
                .join(version)
                .join("abc")
                .join(file)
        };
        for version in ["2.1.99", "2.1.355"] {
            std::fs::create_dir_all(program(version).parent().unwrap()).unwrap();
            std::fs::write(program(version), "").unwrap();
        }
        std::fs::create_dir_all(root.join("claude-code/2.2.0")).unwrap(); // still downloading
        std::fs::create_dir_all(root.join("claude-code/predownload-version")).unwrap();
        assert_eq!(
            bundled(std::slice::from_ref(&root)),
            Some(program("2.1.355"))
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Installs, updates and removes the plugin in a Claude folder of its own:
    /// run with CLAUDE_CONFIG_DIR set to an empty folder.
    #[test]
    #[ignore]
    fn in_a_folder_of_its_own() {
        assert!(std::env::var_os("CLAUDE_CONFIG_DIR").is_some());
        crate::claude_host::write_plugin().unwrap();
        let ours = || plugin(&claude_home(), |name| name == OURS);
        assert_eq!(ours(), None);
        install_ours().unwrap();
        assert_eq!(ours(), Some(crate::claude_host::plugin_version()));
        remove_ours().unwrap();
        assert_eq!(ours(), None);
    }
}
