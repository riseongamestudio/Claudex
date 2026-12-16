//! LaunchServices environment override scoped to one explicit app launch.
use crate::relay;
use std::{
    process::{Command, Stdio},
    time::{Duration, Instant},
};
const CHECK: &str = "Không xác minh được Codex trong Applications. Không thay đổi cấu hình.";
pub fn open_desktop() -> Result<String, &'static str> {
    if crate::preferences::sandbox() {
        return Err(CHECK);
    }
    if let Ok(status) = relay::status() {
        return Ok(status);
    }
    let helper = std::env::current_exe()
        .map_err(|_| CHECK)?
        .parent()
        .and_then(|p| p.parent())
        .ok_or(CHECK)?
        .join("Helpers/CodexDesktopRelay");
    if !helper.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return Err(CHECK);
    }
    let result = Command::new(&helper)
        .arg("--check-desktop")
        .stdin(Stdio::null())
        .output()
        .map_err(|_| CHECK)?;
    let bundle = std::str::from_utf8(&result.stdout)
        .map_err(|_| CHECK)?
        .trim();
    if !result.status.success()
        || !matches!(
            bundle,
            "/Applications/ChatGPT.app" | "/Applications/Codex.app"
        )
    {
        return Err(CHECK);
    }
    let ps = Command::new("/bin/ps")
        .args(["-axo", "comm="])
        .output()
        .map_err(|_| CHECK)?;
    if !ps.status.success() {
        return Err(CHECK);
    }
    if String::from_utf8_lossy(&ps.stdout).lines().any(|line| {
        line.trim()
            .strip_prefix(bundle)
            .is_some_and(|tail| matches!(tail, "/Contents/MacOS/ChatGPT" | "/Contents/MacOS/Codex"))
    }) {
        return Err("Codex đang chạy. Cockdex giữ nguyên phiên hiện tại.");
    }
    let key = format!("CODEX_CLI_PATH={}", helper.to_str().ok_or(CHECK)?);
    let status = Command::new("/usr/bin/open")
        .args(["-g", "--env", &key, bundle])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|_| CHECK)?;
    if !status.success() {
        return Err("macOS chưa mở được Codex.");
    }
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(25) {
        std::thread::sleep(Duration::from_millis(500));
        if let Ok(status) = relay::status() {
            return Ok(status);
        }
    }
    Err("Đã yêu cầu mở Codex nhưng chưa nhận được phản hồi từ relay.")
}
