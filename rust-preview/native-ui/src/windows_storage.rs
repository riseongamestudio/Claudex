//! App identity is insufficient: an unpackaged child of a packaged launcher
//! can still inherit file and registry virtualization. Check the actual handle
//! before loading pairing, acquiring the singleton or opening any database.
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
};
use uuid::Uuid;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetFinalPathNameByHandleW(
        file: *mut std::ffi::c_void,
        buffer: *mut u16,
        capacity: u32,
        flags: u32,
    ) -> u32;
}

fn normalized(path: &str) -> String {
    let path = path.replace('/', "\\").to_lowercase();
    if let Some(rest) = path.strip_prefix(r"\\?\unc\") {
        return format!(r"\\{rest}");
    }
    path.strip_prefix(r"\\?\").unwrap_or(&path).to_owned()
}

fn redirected(root: &Path) -> io::Result<bool> {
    let probe = root.join(format!(".claudex-scope-{}.tmp", Uuid::new_v4()));
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .custom_flags(0x04000000) // FILE_FLAG_DELETE_ON_CLOSE
        .open(&probe)?;
    let mut buffer = vec![0u16; 32768];
    let len = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            buffer.as_mut_ptr(),
            buffer.len() as u32,
            0,
        )
    };
    if len == 0 || len as usize >= buffer.len() {
        return Err(io::Error::last_os_error());
    }
    let actual = normalized(&String::from_utf16_lossy(&buffer[..len as usize]));
    Ok(actual != normalized(&probe.to_string_lossy())
        || actual.contains(r"\localcache\local\")
        || actual.contains(r"\localcache\roaming\"))
}

fn event(dir: &Path, state: &str) {
    let path = dir.join("storage-scope.log");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    if path.metadata().is_ok_and(|m| m.len() > 64 * 1024) {
        let _ = fs::rename(&path, dir.join("storage-scope.previous.log"));
    }
    if let Ok(mut log) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(log, "{now} pid={} {state}", std::process::id());
    }
}

fn shell_launch(dir: &Path) -> io::Result<()> {
    // Children of a packaged app inherit its redirection, including anything
    // they start through Explorer. The WMI service creates the process itself,
    // in this user's session, so nothing is inherited. No pairing secret or
    // environment override crosses the handoff.
    let exe = std::env::current_exe()?;
    let id = Uuid::new_v4();
    let ticket = dir.join(format!("handoff-{id}"));
    fs::write(&ticket, "")?;
    let mut line = format!("\"{}\" --storage-handoff={id}", exe.display());
    for flag in ["--background", "--show-monitor"] {
        if std::env::args_os().any(|a| a == flag) {
            line.push(' ');
            line.push_str(flag);
        }
    }
    let system = PathBuf::from(std::env::var_os("SystemRoot").ok_or(io::ErrorKind::NotFound)?);
    let started = Command::new(system.join(r"System32\WindowsPowerShell\v1.0\powershell.exe"))
        .creation_flags(0x08000000)
        .env("CLAUDEX_HANDOFF", line)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "$r=Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments \
             @{CommandLine=$env:CLAUDEX_HANDOFF} -ErrorAction Stop; exit [int]$r.ReturnValue",
        ])
        .status();
    let result = started.and_then(|status| {
        if !status.success() {
            return Err(io::Error::other("Windows không mở lại được Claudex"));
        }
        // The new process removes the ticket as its first step.
        for _ in 0..100 {
            if !ticket.try_exists()? {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "Claudex mở lại nhưng chưa phản hồi",
        ))
    });
    let _ = fs::remove_file(ticket);
    result
}

pub fn enter() -> Result<Option<&'static str>, String> {
    let dir = std::env::home_dir()
        .ok_or("Thiếu hồ sơ Windows")?
        .join(".claudex/rust-preview");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let handoff = std::env::args().find_map(|a| {
        a.strip_prefix("--storage-handoff=")
            .and_then(|s| Uuid::parse_str(s).ok())
    });
    if let Some(id) = handoff {
        let _ = fs::remove_file(dir.join(format!("handoff-{id}")));
    }
    for name in ["LOCALAPPDATA", "APPDATA"] {
        let root = PathBuf::from(std::env::var_os(name).ok_or("Thiếu thư mục dữ liệu Windows")?);
        let virtualized = redirected(&root).map_err(|e| {
            event(&dir, "storage-probe-failed");
            format!("Không kiểm tra được thư mục {name}: {e}")
        })?;
        if virtualized {
            event(&dir, "redirected-storage-detected");
            if handoff.is_some() {
                event(&dir, "shell-still-redirected");
                return Err("Kho Windows vẫn bị chuyển hướng. Mở Claudex từ menu Bắt đầu.".into());
            }
            shell_launch(&dir).map_err(|e| {
                event(&dir, "shell-launch-failed");
                e.to_string()
            })?;
            return Ok(None);
        }
    }
    event(
        &dir,
        if handoff.is_some() {
            "shell-restored-normal-storage"
        } else {
            "normal-storage"
        },
    );
    Ok(Some(if handoff.is_some() {
        "Dữ liệu Windows · Đã phát hiện chuyển hướng và mở lại ở hồ sơ thật"
    } else {
        // Nothing to report: the event log already records the normal case.
        ""
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn final_paths_preserve_unc_roots_and_distinguish_the_package_cache() {
        assert_eq!(
            normalized(r"\\?\C:\Users\An\AppData\Local"),
            normalized("c:/users/an/appdata/local")
        );
        assert_eq!(
            normalized(r"\\?\UNC\Server\Home"),
            normalized(r"\\server\home")
        );
        assert_ne!(
            normalized(r"\\?\C:\Users\An\AppData\Local\Packages\Pkg\LocalCache\Local\a"),
            normalized(r"C:\Users\An\AppData\Local\a")
        );
    }
}

pub(crate) fn note(state: &str) {
    if let Some(home) = std::env::home_dir() {
        event(&home.join(".claudex/rust-preview"), state);
    }
}
