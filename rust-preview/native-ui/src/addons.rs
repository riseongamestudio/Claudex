//! What Claudex works with on this computer, and one button to put each in
//! place: its own plugin for Claude, the bridge between Claude and Codex, and
//! Cockpit Tools. Nothing is installed without that button.
use crate::{Addon, App};
use serde_json::Value;
use slint::{ComponentHandle, ModelRc, VecModel};
use std::{
    path::{Path, PathBuf},
    process::Command,
    rc::Rc,
    sync::atomic::{AtomicI32, Ordering},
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

fn run(program: &Path, arguments: &[&std::ffi::OsStr], folder: &Path) -> Result<(), String> {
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
        return Ok(());
    }
    let said = [output.stderr, output.stdout]
        .iter()
        .map(|bytes| String::from_utf8_lossy(bytes).trim().to_owned())
        .find(|text| !text.is_empty())
        .unwrap_or_default();
    let last = said.lines().last().unwrap_or("Không rõ lý do");
    Err(last.chars().take(300).collect())
}

fn claude(arguments: &[&std::ffi::OsStr]) -> Result<(), String> {
    let program = find("claude", &usual())
        .ok_or("Không thấy Claude Code trên máy này. Cài Claude Code trước.")?;
    run(
        &program,
        arguments,
        &std::env::home_dir().unwrap_or_default(),
    )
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

fn rows() -> Vec<Addon> {
    let home = claude_home();
    let busy = BUSY.load(Ordering::Acquire);
    let row = |at: i32, title: &str, detail: &str, there: bool, action: &str| Addon {
        title: title.into(),
        detail: detail.into(),
        installed: there,
        action: if busy == at { "Đang làm…" } else { action }.into(),
        enabled: busy < 0,
    };
    let ours = plugin(&home, |name| name == OURS).is_some();
    let bridge = bridged(&home);
    let cockpit = crate::claude_accounts::program().is_some();
    vec![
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
            if cockpit { "" } else { "Tải về" },
        ),
    ]
}

fn show(ui: &App) {
    ui.set_addons(ModelRc::from(Rc::new(VecModel::from(rows()))));
}

pub fn bind(ui: &App) {
    let weak = ui.as_weak();
    ui.on_read_addons(move || {
        if let Some(ui) = weak.upgrade() {
            show(&ui);
        }
    });
    let weak = ui.as_weak();
    ui.on_use_addon(move |at| {
        let Some(ui) = weak.upgrade() else { return };
        ui.set_addon_failed(false);
        if at == 2 {
            ui.set_addon_notice(
                if crate::apk_client::open_app(COCKPIT) {
                    "Tải bản cho máy này trên trang vừa mở rồi cài đặt."
                } else {
                    "Không mở được trình duyệt."
                }
                .into(),
            );
            return;
        }
        if BUSY
            .compare_exchange(-1, at, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        ui.set_addon_notice("".into());
        show(&ui);
        let weak = weak.clone();
        std::thread::spawn(move || {
            let there = plugin(&claude_home(), |name| name == OURS).is_some();
            let result = match at {
                0 if there => remove_ours(),
                0 => install_ours(),
                _ => install_bridge(),
            };
            BUSY.store(-1, Ordering::Release);
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = weak.upgrade() else { return };
                ui.set_addon_failed(result.is_err());
                ui.set_addon_notice(result.unwrap_or_else(|error| error).into());
                show(&ui);
            });
        });
    });
}

/// Claude runs its own copy of the plugin. After Claudex is updated, so is that.
pub fn refresh_ours() {
    std::thread::spawn(|| {
        let ours = crate::claude_host::plugin_version();
        if plugin(&claude_home(), |name| name == OURS).is_some_and(|there| there != ours) {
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
