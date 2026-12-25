//! Codex Desktop takes messages from outside only through a relay that starts
//! its engine. Claudex carries that relay, puts it in place when asked to, and
//! has Codex find it through CODEX_CLI_PATH from its next start on.
use std::path::{Path, PathBuf};

/// Nothing in a build made without it.
const RELAY: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/codex-relay"));
/// Named after its source: the same source is never put in place twice.
const ID: &str = env!("CLAUDEX_RELAY_ID");
const FILE: &str = if cfg!(windows) {
    "CodexDesktopRelay.exe"
} else {
    "CodexDesktopRelay"
};
const NAME: &str = "CODEX_CLI_PATH";

pub fn carried() -> bool {
    !RELAY.is_empty()
}
fn root() -> Option<PathBuf> {
    Some(std::env::home_dir()?.join(".cockdex/desktop-relay"))
}
fn ours(root: &Path, path: &Path) -> bool {
    path.starts_with(root) && path.file_name() == Some(FILE.as_ref())
}

pub fn installed() -> bool {
    root().is_some_and(|root| {
        place::read().is_ok_and(|now| ours(&root, Path::new(&now)) && Path::new(&now).is_file())
    })
}

/// Writes the relay where it stays while a Codex runs it, also through an
/// update of Claudex.
fn put(root: &Path) -> Result<PathBuf, String> {
    let folder = root.join("rust").join(ID);
    let relay = folder.join(FILE);
    if std::fs::read(&relay).is_ok_and(|there| there == RELAY) {
        return Ok(relay);
    }
    let write = || -> std::io::Result<()> {
        std::fs::create_dir_all(&folder)?;
        let part = folder.join(format!("{}.part", uuid::Uuid::new_v4()));
        std::fs::write(&part, RELAY)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let private = |path: &Path| {
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
            };
            private(root)?;
            private(&part)?;
        }
        std::fs::rename(&part, &relay).inspect_err(|_| {
            let _ = std::fs::remove_file(&part);
        })
    };
    write().map_err(|error| format!("Không ghi được cầu nối: {error}"))?;
    Ok(relay)
}

/// The ones before the last two. A Codex left open may still start its own.
fn tidy(root: &Path) {
    let mut old: Vec<_> = std::fs::read_dir(root.join("rust"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_name() != ID && entry.path().join(FILE).is_file())
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .collect();
    old.sort();
    old.pop();
    old.pop();
    for (_, folder) in old {
        let _ = std::fs::remove_dir_all(folder);
    }
}

pub fn install() -> Result<String, String> {
    if crate::is_fixture() || !carried() {
        return Err("Bản Claudex này không kèm cầu nối Codex.".into());
    }
    let root = root().ok_or("Không thấy thư mục người dùng")?;
    let now = place::read()?;
    if !now.is_empty() && !ours(&root, Path::new(&now)) {
        return Err(format!(
            "Codex đang dùng đường dẫn riêng ({NAME}). Claudex giữ nguyên."
        ));
    }
    let relay = put(&root)?;
    // It knows the Codex it can work with, and touches nothing to find out.
    let check = if cfg!(windows) {
        "--prepare-desktop"
    } else {
        "--check-desktop"
    };
    let mut command = std::process::Command::new(&relay);
    command
        .arg(check)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    if !command.status().is_ok_and(|status| status.success()) {
        return Err("Chưa thấy Codex Desktop hợp lệ. Cài và mở Codex một lần rồi thử lại.".into());
    }
    let path = relay.to_str().ok_or("Đường dẫn không đọc được")?;
    if now != path || !place::lasting() {
        place::write(path)?;
    }
    tidy(&root);
    Ok("Đã xong. Thoát hẳn rồi mở lại Codex để điều khiển từ đây.".into())
}

pub fn remove() -> Result<String, String> {
    if crate::is_fixture() || !installed() {
        return Err("Cấu hình đã thay đổi. Mở lại Cài đặt.".into());
    }
    place::clear()?;
    Ok("Đã gỡ. Codex đang mở còn dùng tới khi đóng.".into())
}

/// After Claudex is updated, so is the relay it put in place.
pub fn refresh() {
    let Some(root) = root().filter(|_| carried() && installed()) else {
        return;
    };
    let wanted = root.join("rust").join(ID).join(FILE);
    if place::read().is_ok_and(|now| Path::new(&now) == wanted) && place::lasting() {
        return;
    }
    if let Err(error) = install() {
        eprintln!("claudex_native_ui: Codex relay not updated: {error}");
    }
}

/// Where Windows keeps this person's environment.
#[cfg(windows)]
mod place {
    use super::NAME;
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
    };
    const REFUSED: &str = "Windows không cho đổi cấu hình.";

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }
    /// Empty where there is none.
    pub fn read() -> Result<String, String> {
        let (key, name) = (wide("Environment"), wide(NAME));
        let mut text = vec![0u16; 32768];
        let mut size = (text.len() * 2) as u32;
        let code = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                text.as_mut_ptr().cast(),
                &mut size,
            )
        };
        match code {
            0 => Ok(String::from_utf16_lossy(
                &text[..(size as usize / 2).saturating_sub(1)],
            )),
            2 => Ok(String::new()), // ERROR_FILE_NOT_FOUND
            _ => Err("Không đọc được cấu hình Codex.".into()),
        }
    }
    pub fn lasting() -> bool {
        true
    }
    /// Programs opened from now on see the change without signing in again.
    fn tell() {
        let what = wide("Environment");
        unsafe {
            SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                0,
                what.as_ptr() as isize,
                SMTO_ABORTIFHUNG,
                2000,
                std::ptr::null_mut(),
            );
        }
    }
    pub fn write(path: &str) -> Result<(), String> {
        let (key, name, value) = (wide("Environment"), wide(NAME), wide(path));
        let code = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                value.as_ptr().cast(),
                (value.len() * 2) as u32,
            )
        };
        if code != 0 {
            return Err(REFUSED.into());
        }
        tell();
        Ok(())
    }
    pub fn clear() -> Result<(), String> {
        let (key, name) = (wide("Environment"), wide(NAME));
        if unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) } != 0 {
            return Err(REFUSED.into());
        }
        tell();
        Ok(())
    }
}

/// A Mac's sign-in session has its own environment; an agent of ours fills it
/// in again at every sign-in.
#[cfg(not(windows))]
mod place {
    use super::NAME;
    use std::{path::PathBuf, process::Command};
    const LABEL: &str = "com.riseon.claudex.codex-relay";

    fn agent() -> Option<PathBuf> {
        Some(
            std::env::home_dir()?
                .join("Library/LaunchAgents")
                .join(format!("{LABEL}.plist")),
        )
    }
    pub(super) fn plist(path: &str) -> String {
        let path = path
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        let run: String = ["/bin/launchctl", "setenv", NAME, &path]
            .iter()
            .map(|part| format!("<string>{part}</string>"))
            .collect();
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
             \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <plist version=\"1.0\"><dict><key>Label</key><string>{LABEL}</string>\
             <key>RunAtLoad</key><true/>\
             <key>ProgramArguments</key><array>{run}</array></dict></plist>\n"
        )
    }
    fn launchctl(arguments: &[&str]) -> Result<String, String> {
        let done = Command::new("/bin/launchctl")
            .args(arguments)
            .output()
            .map_err(|error| error.to_string())?;
        if !done.status.success() {
            return Err("macOS không cho đổi cấu hình.".into());
        }
        Ok(String::from_utf8_lossy(&done.stdout).trim().to_owned())
    }
    /// Empty where there is none.
    pub fn read() -> Result<String, String> {
        launchctl(&["getenv", NAME])
    }
    /// Whether the next sign-in has it too.
    pub fn lasting() -> bool {
        let there = agent().and_then(|file| std::fs::read_to_string(file).ok());
        there.is_some_and(|there| read().is_ok_and(|now| there == plist(&now)))
    }
    pub fn write(path: &str) -> Result<(), String> {
        let file = agent().ok_or("Không thấy thư mục người dùng")?;
        let save = || {
            std::fs::create_dir_all(file.parent().unwrap_or(&file))?;
            std::fs::write(&file, plist(path))
        };
        save().map_err(|error: std::io::Error| error.to_string())?;
        launchctl(&["setenv", NAME, path]).map(drop)
    }
    pub fn clear() -> Result<(), String> {
        if let Some(file) = agent().filter(|file| file.exists()) {
            std::fs::remove_file(file).map_err(|error| error.to_string())?;
        }
        launchctl(&["unsetenv", NAME]).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_relay_in_our_folder_is_ours() {
        let root = Path::new("/home/a/.cockdex/desktop-relay");
        assert!(ours(root, &root.join("rust/abc").join(FILE)));
        assert!(!ours(root, &root.join("rust/abc/codex")));
        assert!(!ours(root, &Path::new("/opt/codex").join(FILE)));
        assert!(!ours(root, Path::new("")));
    }

    #[test]
    fn a_relay_is_written_once_and_the_last_two_before_it_stay() {
        let root = std::env::temp_dir().join(format!("claudex-relay-{}", uuid::Uuid::new_v4()));
        for name in ["1", "2", "3", "4"] {
            let folder = root.join("rust").join(name);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join(FILE), name).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        let relay = put(&root).unwrap();
        assert_eq!(std::fs::read(&relay).unwrap(), RELAY);
        assert_eq!(put(&root).unwrap(), relay);
        assert_eq!(
            std::fs::read_dir(relay.parent().unwrap()).unwrap().count(),
            1
        );
        tidy(&root);
        let left = |name: &str| root.join("rust").join(name).exists();
        assert_eq!(
            ["1", "2", "3", "4", ID].map(left),
            [false, false, true, true, true]
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(not(windows))]
    #[test]
    fn the_agent_names_the_relay() {
        let text = place::plist("/Users/a&b/x");
        assert!(text.contains(
            "<string>setenv</string><string>CODEX_CLI_PATH</string><string>/Users/a&amp;b/x</string>"
        ));
    }
}
