//! OS login-start registration for the native package.
//!
//! The preference is useful only when it changes the platform's real login
//! registration.  This module keeps the registration owned by this package
//! and never overwrites another application's entry.

use std::path::Path;
#[cfg(target_os = "macos")]
use std::path::PathBuf;

const RUN_NAME: &str = "ClaudexNativeUI";
/// The entries of earlier versions, from the time the app was called Cockdex.
#[cfg(windows)]
const RETIRED: [&str; 2] = ["CockdexNativeUI", "Cockdex"];
#[cfg(target_os = "macos")]
const MAC_LABEL: &str = "com.riseon.cockdex.native-ui";
#[cfg(target_os = "macos")]
const MAC_MARKER: &str = "<!-- Cockdex native-ui managed entry -->";

pub fn apply(enabled: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        return match apply_windows(enabled)? {
            true => Ok(()),
            false if !enabled => Ok(()),
            false => Err(
                "Khởi động Claudex đang bị tắt trong Windows Startup Apps; hãy bật lại tại đó"
                    .into(),
            ),
        };
    }
    #[cfg(target_os = "macos")]
    {
        return apply_macos(enabled);
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = enabled;
        Err("Khởi động cùng hệ thống chưa được hỗ trợ trên nền tảng này".into())
    }
}

/// Reconcile the saved preference at launch without undoing an OS-level disable.
/// The return value is the effective state, not a replacement for the saved
/// preference: Windows Startup Apps can independently disable a registration.
pub fn reconcile(enabled: bool) -> Result<bool, String> {
    #[cfg(windows)]
    {
        return apply_windows(enabled);
    }
    #[cfg(not(windows))]
    {
        apply(enabled)?;
        Ok(enabled)
    }
}

#[cfg(windows)]
fn apply_windows(enabled: bool) -> Result<bool, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let command = windows_command(&exe)?;
    let mut roots = Vec::new();
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        roots.push(normalized_path(&Path::new(&local).to_string_lossy()));
    }
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        roots.push(normalized_path(
            &Path::new(&profile).join("AppData/Local").to_string_lossy(),
        ));
    }
    let native = registry::read(RUN_KEY, RUN_NAME)?;
    // Only an exact known executable, with no unexpected arguments, belongs to
    // us. A dead but foreign command is never a deletion candidate.
    let mut retired = Vec::new();
    for name in RETIRED {
        if let Some(value) = registry::read(RUN_KEY, name)?
            && value.text().is_some_and(|text| owned_legacy(text, &roots))
        {
            retired.push((name, value));
        }
    }
    let current = normalized_path(&exe.to_string_lossy());
    // Read every relevant value before mutating anything. Never rewrite
    // StartupApproved: it represents the user's explicit Windows preference.
    let mut disabled = false;
    if enabled {
        for suffix in ["Run", "Run32"] {
            let key = format!(
                r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\{suffix}"
            );
            let old = retired.iter().map(|(name, value)| (*name, Some(value)));
            for (name, entry) in std::iter::once((RUN_NAME, None)).chain(old) {
                if let Some(value) = registry::read(&key, name)? {
                    // Unknown approval must never authorize a new startup.
                    // A retired name cannot change an already exact native
                    // registration. Explicit disabled flags still win.
                    let gone = native.as_ref().and_then(|v| v.text()) == Some(command.as_str())
                        && entry
                            .and_then(|v| v.text())
                            .and_then(command_executable)
                            .is_some_and(|p| matches!(Path::new(&p).try_exists(), Ok(false)));
                    disabled |= match value.approval_disabled() {
                        Ok(v) => v,
                        Err(_) if gone => false,
                        Err(e) => return Err(e),
                    };
                }
            }
        }
    }
    let plan = windows_plan(
        enabled,
        run_entry(native.as_ref()),
        run_entry(retired.first().map(|(_, value)| value)),
        &current,
        &command,
        &roots,
        disabled,
    )?;
    if plan.write_native {
        registry::write_text(RUN_KEY, RUN_NAME, &command)?;
    }
    if plan.delete_native {
        registry::delete(RUN_KEY, RUN_NAME)?;
    }
    if plan.delete_legacy {
        for (name, _) in &retired {
            registry::delete(RUN_KEY, name)?;
        }
    }
    Ok(plan.effective)
}

#[cfg(windows)]
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

#[cfg(windows)]
fn run_entry(value: Option<&registry::Value>) -> RunEntry<'_> {
    match value {
        None => RunEntry::Missing,
        Some(registry::Value::Text(text)) => RunEntry::Command(text),
        Some(_) => RunEntry::Other,
    }
}

#[cfg(any(windows, test))]
fn approval_disabled(bytes: &[u8]) -> Result<bool, String> {
    let state = bytes
        .get(..4)
        .and_then(|state| state.try_into().ok())
        .map(u32::from_le_bytes);
    match (bytes.len() >= 12, state) {
        (true, Some(2 | 6)) => Ok(false),
        (true, Some(3 | 7)) => Ok(true),
        _ => Err("StartupApproved không đúng định dạng; giữ nguyên cấu hình khởi động".into()),
    }
}

#[cfg(any(windows, test))]
fn normalized_path(path: &str) -> String {
    path.replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

#[cfg(any(windows, test))]
#[derive(Clone, Copy)]
enum RunEntry<'a> {
    Missing,
    Command(&'a str),
    Other,
}

#[cfg(any(windows, test))]
#[derive(Debug, PartialEq, Eq)]
struct WindowsPlan {
    effective: bool,
    write_native: bool,
    delete_native: bool,
    delete_legacy: bool,
}

/// Pure policy layer. All ownership and StartupApproved checks finish before
/// the caller changes Run; a disabled Windows entry is never re-created under
/// a different name to sidestep the user's choice.
#[cfg(any(windows, test))]
fn windows_plan(
    enabled: bool,
    native: RunEntry<'_>,
    legacy: RunEntry<'_>,
    current: &str,
    command: &str,
    roots: &[String],
    disabled: bool,
) -> Result<WindowsPlan, String> {
    let native_owned = match native {
        RunEntry::Missing => false,
        RunEntry::Command(text) if owned_native(text, current, roots) => true,
        _ => return Err("Mục ClaudexNativeUI hiện tại không thuộc Claudex; giữ nguyên".into()),
    };
    let legacy_owned = matches!(legacy, RunEntry::Command(text) if owned_legacy(text, roots));
    let effective = enabled && !disabled;
    Ok(WindowsPlan {
        effective,
        write_native: effective && !matches!(native, RunEntry::Command(text) if text == command),
        delete_native: !enabled && native_owned,
        delete_legacy: legacy_owned && (!enabled || effective),
    })
}

#[cfg(any(windows, test))]
fn command_executable(command: &str) -> Option<String> {
    if command.chars().any(char::is_control) {
        return None;
    }
    let command = command.trim();
    let path = command
        .strip_suffix(" --background")
        .unwrap_or(command)
        .trim();
    let quoted = path.starts_with('"');
    let path = if quoted {
        path.strip_prefix('"')?.strip_suffix('"')?
    } else {
        path
    };
    // An unquoted executable containing whitespace may resolve to a different
    // program in Windows. Dot components/alternate streams likewise cannot be
    // treated as an exact known installation path.
    if path.is_empty()
        || path.contains('"')
        || (!quoted && path.chars().any(char::is_whitespace))
        || !path.to_ascii_lowercase().ends_with(".exe")
        || path.as_bytes().get(1) != Some(&b':')
        || !path.as_bytes()[0].is_ascii_alphabetic()
        || !matches!(path.as_bytes().get(2), Some(b'\\' | b'/'))
        || path[2..].contains(':')
        || path[3..]
            .split(['\\', '/'])
            .any(|part| part.is_empty() || part.ends_with(['.', ' ']) || matches!(part, "." | ".."))
    {
        return None;
    }
    Some(normalized_path(path))
}

#[cfg(any(windows, test))]
fn owned_legacy(command: &str, roots: &[String]) -> bool {
    command_executable(command).is_some_and(|exe| {
        roots.iter().any(|root| {
            exe == format!(r"{root}\programs\cockdex\cockdex.exe")
                || versioned(&exe, root, "cockdex-rust", "cockdex")
        })
    })
}

#[cfg(any(windows, test))]
fn owned_native(command: &str, current: &str, roots: &[String]) -> bool {
    command_executable(command).is_some_and(|exe| {
        exe == current
            || roots
                .iter()
                .any(|root| versioned(&exe, root, "claudex", "claudex"))
    })
}

/// `<root>\programs\<folder>\<version>\<app>.exe`
#[cfg(any(windows, test))]
fn versioned(exe: &str, root: &str, folder: &str, app: &str) -> bool {
    let version = exe
        .strip_prefix(&format!(r"{root}\programs\{folder}\"))
        .and_then(|rest| rest.strip_suffix(&format!(r"\{app}.exe")));
    version.is_some_and(|version| {
        version.as_bytes().first().is_some_and(u8::is_ascii_digit)
            && version
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".-_".contains(&c))
    })
}

#[cfg(windows)]
fn windows_command(exe: &Path) -> Result<String, String> {
    let path = exe.to_str().ok_or("Đường dẫn ứng dụng không hợp lệ")?;
    if path.is_empty() || path.contains(['"', '\0', '\r', '\n']) {
        return Err("Đường dẫn ứng dụng không hợp lệ".into());
    }
    Ok(format!("\"{path}\" --background"))
}

// Call the registry API directly: reg.exe output is localized and cannot
// reliably distinguish a missing value from permission or parsing failures.
#[cfg(windows)]
mod registry {
    use std::ffi::c_void;
    type Hkey = *mut c_void;
    const HKCU: Hkey = -2147483647isize as Hkey;
    const NOT_FOUND: i32 = 2;
    const MORE_DATA: i32 = 234;
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegOpenKeyExW(
            key: Hkey,
            path: *const u16,
            options: u32,
            access: u32,
            result: *mut Hkey,
        ) -> i32;
        fn RegCreateKeyExW(
            key: Hkey,
            path: *const u16,
            reserved: u32,
            class: *mut u16,
            options: u32,
            access: u32,
            security: *const c_void,
            result: *mut Hkey,
            disposition: *mut u32,
        ) -> i32;
        fn RegQueryValueExW(
            key: Hkey,
            name: *const u16,
            reserved: *mut u32,
            kind: *mut u32,
            data: *mut u8,
            size: *mut u32,
        ) -> i32;
        fn RegSetValueExW(
            key: Hkey,
            name: *const u16,
            reserved: u32,
            kind: u32,
            data: *const u8,
            size: u32,
        ) -> i32;
        fn RegDeleteValueW(key: Hkey, name: *const u16) -> i32;
        fn RegCloseKey(key: Hkey) -> i32;
    }
    struct Key(Hkey);
    impl Drop for Key {
        fn drop(&mut self) {
            unsafe {
                RegCloseKey(self.0);
            }
        }
    }
    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(Some(0)).collect()
    }
    fn checked(code: i32, operation: &str) -> Result<(), String> {
        if code == 0 {
            Ok(())
        } else {
            Err(format!("Registry {operation}: Windows error {code}"))
        }
    }
    pub(super) enum Value {
        Text(String),
        Binary(Vec<u8>),
        Other,
    }
    impl Value {
        pub(super) fn text(&self) -> Option<&str> {
            match self {
                Self::Text(value) => Some(value),
                _ => None,
            }
        }
        pub(super) fn approval_disabled(&self) -> Result<bool, String> {
            match self {
                Self::Binary(bytes) => super::approval_disabled(bytes),
                _ => Err(
                    "StartupApproved không đúng định dạng; giữ nguyên cấu hình khởi động".into(),
                ),
            }
        }
    }
    pub(super) fn read(path: &str, name: &str) -> Result<Option<Value>, String> {
        let mut raw = std::ptr::null_mut();
        let code = unsafe { RegOpenKeyExW(HKCU, wide(path).as_ptr(), 0, 1, &mut raw) };
        if code == NOT_FOUND {
            return Ok(None);
        }
        checked(code, "open/read")?;
        let key = Key(raw);
        let name = wide(name);
        for _ in 0..3 {
            let mut size = 0;
            let mut kind = 0;
            let code = unsafe {
                RegQueryValueExW(
                    key.0,
                    name.as_ptr(),
                    std::ptr::null_mut(),
                    &mut kind,
                    std::ptr::null_mut(),
                    &mut size,
                )
            };
            if code == NOT_FOUND {
                return Ok(None);
            }
            checked(code, "query size")?;
            if size > 1024 * 1024 {
                return Err("Mục registry quá lớn; giữ nguyên".into());
            }
            let mut bytes = vec![0; size as usize];
            let code = unsafe {
                RegQueryValueExW(
                    key.0,
                    name.as_ptr(),
                    std::ptr::null_mut(),
                    &mut kind,
                    bytes.as_mut_ptr(),
                    &mut size,
                )
            };
            if code == MORE_DATA {
                continue;
            }
            if code == NOT_FOUND {
                return Ok(None);
            }
            checked(code, "query value")?;
            bytes.truncate(size as usize);
            return Ok(Some(match kind {
                1 if bytes.len().is_multiple_of(2) => {
                    let mut units: Vec<u16> = bytes
                        .chunks_exact(2)
                        .map(|c| u16::from_le_bytes([c[0], c[1]]))
                        .collect();
                    if units.last() == Some(&0) {
                        units.pop();
                    }
                    match String::from_utf16(&units) {
                        Ok(text) if !text.contains('\0') => Value::Text(text),
                        _ => Value::Other,
                    }
                }
                3 => Value::Binary(bytes),
                _ => Value::Other,
            }));
        }
        Err("Mục registry thay đổi trong khi đọc; chưa cập nhật".into())
    }
    pub(super) fn write_text(path: &str, name: &str, value: &str) -> Result<(), String> {
        let mut raw = std::ptr::null_mut();
        checked(
            unsafe {
                RegCreateKeyExW(
                    HKCU,
                    wide(path).as_ptr(),
                    0,
                    std::ptr::null_mut(),
                    0,
                    2,
                    std::ptr::null(),
                    &mut raw,
                    std::ptr::null_mut(),
                )
            },
            "open/write",
        )?;
        let key = Key(raw);
        let value = wide(value);
        checked(
            unsafe {
                RegSetValueExW(
                    key.0,
                    wide(name).as_ptr(),
                    0,
                    1,
                    value.as_ptr().cast(),
                    (value.len() * 2) as u32,
                )
            },
            "write",
        )
    }
    pub(super) fn delete(path: &str, name: &str) -> Result<(), String> {
        let mut raw = std::ptr::null_mut();
        let code = unsafe { RegOpenKeyExW(HKCU, wide(path).as_ptr(), 0, 2, &mut raw) };
        if code == NOT_FOUND {
            return Ok(());
        }
        checked(code, "open/delete")?;
        let key = Key(raw);
        let code = unsafe { RegDeleteValueW(key.0, wide(name).as_ptr()) };
        if code == NOT_FOUND {
            Ok(())
        } else {
            checked(code, "delete")
        }
    }
}

#[cfg(target_os = "macos")]
fn apply_macos(enabled: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let path = launch_agent_path()?;
    if path.exists() {
        let old = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        if !old.contains(MAC_MARKER) || !old.contains(MAC_LABEL) {
            return Err("Mục khởi động hiện tại không thuộc Claudex native-ui".into());
        }
    }
    if !enabled {
        if path.exists() {
            std::fs::remove_file(path).map_err(|e| e.to_string())?;
        }
        return Ok(());
    }
    let parent = path.parent().ok_or("Thiếu thư mục LaunchAgents")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let xml = mac_plist(&exe)?;
    // macOS tells about the background work of apps each time one is written.
    if std::fs::read_to_string(&path).is_ok_and(|there| there == xml) {
        return Ok(());
    }
    let tmp = parent.join(format!(".{MAC_LABEL}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, xml).map_err(|e| e.to_string())?;
    if let Err(error) = std::fs::rename(&tmp, &path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(error.to_string());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn launch_agent_path() -> Result<PathBuf, String> {
    Ok(std::env::home_dir()
        .ok_or("Thiếu thư mục người dùng")?
        .join("Library/LaunchAgents")
        .join(format!("{MAC_LABEL}.plist")))
}

#[cfg(target_os = "macos")]
fn xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(target_os = "macos")]
fn mac_plist(exe: &Path) -> Result<String, String> {
    let path = exe.to_str().ok_or("Đường dẫn ứng dụng không hợp lệ")?;
    if path.is_empty() || path.chars().any(char::is_control) {
        return Err("Đường dẫn ứng dụng không hợp lệ".into());
    }
    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n{MAC_MARKER}\n<plist version=\"1.0\"><dict><key>Label</key><string>{MAC_LABEL}</string><key>ProgramArguments</key><array><string>{}</string><string>--background</string></array><key>RunAtLoad</key><true/></dict></plist>\n",
        xml(path)
    ))
}

#[cfg(test)]
mod tests {
    use super::{
        RunEntry, WindowsPlan, approval_disabled, command_executable, normalized_path,
        owned_legacy, owned_native, windows_plan,
    };

    const LOCAL: &str = r"c:\users\test user\appdata\local";
    const CURRENT: &str =
        r"c:\users\test user\appdata\local\programs\claudex\0.3.0-native\claudex.exe";
    const COMMAND: &str = r#""C:\Users\Test User\AppData\Local\Programs\Claudex\0.3.0-native\Claudex.exe" --background"#;
    const LEGACY: &str =
        r#""C:\Users\Test User\AppData\Local\Programs\Cockdex\Cockdex.exe" --background"#;
    const RENAMED: &str = r#""C:\Users\Test User\AppData\Local\Programs\Cockdex-Rust\0.3.0-native\Cockdex.exe" --background"#;

    fn plan(
        enabled: bool,
        native: RunEntry<'_>,
        legacy: RunEntry<'_>,
        disabled: bool,
    ) -> Result<WindowsPlan, String> {
        windows_plan(
            enabled,
            native,
            legacy,
            CURRENT,
            COMMAND,
            &[LOCAL.into()],
            disabled,
        )
    }

    #[test]
    fn owned_commands_require_exact_executable_and_allowed_arguments() {
        let roots = [LOCAL.into()];
        assert!(owned_legacy(LEGACY, &roots) && owned_legacy(RENAMED, &roots));
        assert!(!owned_native(RENAMED, CURRENT, &roots));
        assert!(owned_native(COMMAND, CURRENT, &roots));
        assert!(owned_native(
            r#""C:\Users\Test User\AppData\Local\Programs\Claudex\0.2.24\Claudex.exe""#,
            CURRENT,
            &roots
        ));
        assert!(owned_native(
            r#""D:\Own build\Claudex.exe" --background"#,
            &normalized_path(r"D:\Own build\Claudex.exe"),
            &roots
        ));
        for foreign in [
            r#""C:\Users\Test User\AppData\Local\Programs\Cockdex\Cockdex.exe" --other"#,
            r#""C:\Users\Test User\AppData\Local\Programs\Cockdex\Cockdex.exe.bak""#,
            r#""C:\Users\Test User\AppData\Local\Programs\Cockdex-other\Cockdex.exe""#,
            r#""C:\Users\Test User\AppData\Local\Programs\Cockdex-Rust\..\Cockdex.exe""#,
            r#""C:\Users\Test User\AppData\Local\Programs\Cockdex-Rust\unrelated\Cockdex.exe""#,
            r#""C:\Users\Test User\AppData\Local\Programs\Claudex\0.3.0-native\other.exe""#,
            r#""C:\Users\Test User\AppData\Local\Programs\Claudex\..\Claudex.exe""#,
            r#""C:\Users\Test User\AppData\Local\Programs\Claudex\unrelated\Claudex.exe""#,
            r#""C:\Users\Test User\AppData\Local\Programs\Claudex\0.3.0-native\Claudex.exe" --background --other"#,
        ] {
            assert!(!owned_legacy(foreign, &roots), "legacy: {foreign}");
            assert!(!owned_native(foreign, CURRENT, &roots), "native: {foreign}");
        }
    }

    #[test]
    fn ambiguous_or_nonabsolute_commands_are_never_owned() {
        for command in [
            r"C:\Program Files\Claudex\Claudex.exe --background",
            r"Claudex.exe",
            r"C:Claudex.exe",
            r"\\server\Claudex.exe",
            r"C:\folder\..\Claudex.exe",
            r"C:\folder.\Claudex.exe",
            r"C:\folder\Claudex.exe:stream.exe",
            r"C:\folder\\Claudex.exe",
            "\"C:\\Claudex.exe\"\n",
            "",
            "é:foo.exe",
        ] {
            assert!(command_executable(command).is_none(), "{command:?}");
        }
        assert_eq!(
            command_executable(r"C:/Claudex/Claudex.exe --background"),
            Some(r"c:\claudex\claudex.exe".into())
        );
    }

    #[test]
    fn migration_writes_once_and_deletes_only_known_legacy() {
        assert_eq!(
            plan(true, RunEntry::Missing, RunEntry::Command(LEGACY), false).unwrap(),
            WindowsPlan {
                effective: true,
                write_native: true,
                delete_native: false,
                delete_legacy: true,
            }
        );
        assert_eq!(
            plan(true, RunEntry::Missing, RunEntry::Command(RENAMED), false).unwrap(),
            plan(true, RunEntry::Missing, RunEntry::Command(LEGACY), false).unwrap()
        );
        assert_eq!(
            plan(true, RunEntry::Command(COMMAND), RunEntry::Missing, false).unwrap(),
            WindowsPlan {
                effective: true,
                write_native: false,
                delete_native: false,
                delete_legacy: false,
            }
        );
        let old = r#""C:\Users\Test User\AppData\Local\Programs\Claudex\0.2.24\Claudex.exe" --background"#;
        assert!(
            plan(true, RunEntry::Command(old), RunEntry::Missing, false)
                .unwrap()
                .write_native
        );
        assert!(
            !plan(
                true,
                RunEntry::Missing,
                RunEntry::Command(r"C:\Other\Claudex.exe"),
                false
            )
            .unwrap()
            .delete_legacy
        );
        assert!(
            !plan(true, RunEntry::Missing, RunEntry::Other, false)
                .unwrap()
                .delete_legacy
        );
    }

    #[test]
    fn windows_opt_out_never_migrates_or_reenables_registration() {
        for native in [RunEntry::Missing, RunEntry::Command(COMMAND)] {
            assert_eq!(
                plan(true, native, RunEntry::Command(LEGACY), true).unwrap(),
                WindowsPlan {
                    effective: false,
                    write_native: false,
                    delete_native: false,
                    delete_legacy: false,
                }
            );
        }
    }

    #[test]
    fn preference_off_removes_owned_run_entries_without_touching_approval() {
        for disabled in [false, true] {
            assert_eq!(
                plan(
                    false,
                    RunEntry::Command(COMMAND),
                    RunEntry::Command(LEGACY),
                    disabled
                )
                .unwrap(),
                WindowsPlan {
                    effective: false,
                    write_native: false,
                    delete_native: true,
                    delete_legacy: true,
                }
            );
        }
        assert_eq!(
            plan(false, RunEntry::Missing, RunEntry::Other, false).unwrap(),
            WindowsPlan {
                effective: false,
                write_native: false,
                delete_native: false,
                delete_legacy: false,
            }
        );
    }

    #[test]
    fn foreign_native_entry_blocks_every_mutation() {
        for enabled in [false, true] {
            assert!(plan(enabled, RunEntry::Other, RunEntry::Command(LEGACY), false).is_err());
            assert!(
                plan(
                    enabled,
                    RunEntry::Command(r"C:\Other\Claudex.exe"),
                    RunEntry::Command(LEGACY),
                    false
                )
                .is_err()
            );
        }
    }

    #[test]
    fn startup_approval_checks_full_state_and_rejects_unknown_data() {
        for (state, disabled) in [(2u32, false), (6, false), (3, true), (7, true)] {
            let mut bytes = [0; 12];
            bytes[..4].copy_from_slice(&state.to_le_bytes());
            assert_eq!(approval_disabled(&bytes).unwrap(), disabled);
        }
        for state in [0u32, 1, 0x102, u32::MAX] {
            let mut bytes = [0; 12];
            bytes[..4].copy_from_slice(&state.to_le_bytes());
            assert!(approval_disabled(&bytes).is_err());
        }
        assert!(approval_disabled(&[2, 0, 0, 0]).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn startup_command_quotes_executable() {
        let command = super::windows_command(std::path::Path::new(
            r"C:\Program Files\Claudex\claudex.exe",
        ))
        .expect("valid path");
        assert_eq!(
            command,
            r#""C:\Program Files\Claudex\claudex.exe" --background"#
        );
    }
}
