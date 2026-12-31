//! Companion updates are independent of Claudex releases. Inspection is read-only.
//! Only an explicit click can download an installer or open a platform update UI.
use super::{Result, curl, fetch, hide, run};
use crate::{App, CompanionUpdate};
use serde_json::Value;
use slint::{ComponentHandle, Model, VecModel};
use std::{
    path::{Path, PathBuf},
    process::Command,
    rc::Rc,
    time::{Duration, Instant},
};

const CATALOG: &str =
    "https://github.com/jlcodes99/cockpit-tools/releases/latest/download/latest.json";
const SIGNER: &str = "RWQ9477Xel7+wVUCa7oVhUGW/pVBjcw3gZYMQmK4uppOptb5CU1BggCJ";
const LIMIT: u64 = 256 * 1024 * 1024;
const UNKNOWN: &str = "Chưa kiểm tra được phiên bản. Sẽ tự thử lại.";
const TOOLS: [&str; 3] = ["Cockpit Tools", "Claude Desktop", "Codex Desktop"];
fn version(s: &str) -> Option<[u32; 4]> {
    let mut n = [0; 4];
    let p = s.trim().split('.').collect::<Vec<_>>();
    if !(3..=4).contains(&p.len()) {
        return None;
    }
    for (i, d) in p.iter().enumerate() {
        if !d.bytes().all(|x| x.is_ascii_digit()) {
            return None;
        }
        n[i] = d.parse().ok()?;
    }
    Some(n)
}
fn output(cmd: &mut Command) -> Result<String> {
    hide(cmd);
    let x = cmd.output().map_err(|_| UNKNOWN)?;
    if !x.status.success() {
        return Err(UNKNOWN.into());
    }
    Ok(String::from_utf8_lossy(&x.stdout).trim().to_owned())
}
#[cfg(windows)]
fn ps(script: &str) -> Result<String> {
    let bin = PathBuf::from(std::env::var_os("SystemRoot").ok_or(UNKNOWN)?)
        .join("System32/WindowsPowerShell/v1.0/powershell.exe");
    output(Command::new(bin).args(["-NoProfile", "-NonInteractive", "-Command", script]))
}
#[cfg(any(windows, test))]
fn desktop_catalog_version(table: &str, current: &str) -> Result<String> {
    // WinGet's Desktop MSIX uses OpenAI.ChatGPT. OpenAI.Codex is the CLI.
    // A current package has an installed-version column and no upgrade
    // column. Never infer that an empty, failed or unrelated query is current.
    let installed = version(current).ok_or(UNKNOWN)?;
    for line in table.lines() {
        let mut fields = line.split_whitespace();
        if !fields.any(|field| field == "OpenAI.ChatGPT") {
            continue;
        }
        if fields.next().and_then(version) != Some(installed) {
            continue;
        }
        return match fields.next() {
            None | Some("winget") => Ok(current.to_owned()),
            Some(next) if version(next).is_some() => Ok(next.to_owned()),
            _ => Err(UNKNOWN.into()),
        };
    }
    Err(UNKNOWN.into())
}
fn installed(i: usize) -> Result<String> {
    #[cfg(windows)]
    let current = ps(match i {
        0 => {
            r#"$ErrorActionPreference='Stop'; $f=Join-Path $env:LOCALAPPDATA 'Cockpit Tools\cockpit-tools.exe';if(Test-Path -LiteralPath $f){(Get-Item -LiteralPath $f).VersionInfo.ProductVersion}"#
        }
        1 => {
            "$ErrorActionPreference='Stop'; (Get-AppxPackage -Name Claude | Where-Object PackageFamilyName -eq 'Claude_pzs8sxrjxfjjc').Version"
        }
        _ => {
            "$ErrorActionPreference='Stop'; (Get-AppxPackage -Name OpenAI.Codex | Where-Object PackageFamilyName -eq 'OpenAI.Codex_2p2nqsd0c76g0').Version"
        }
    })?;
    #[cfg(not(windows))]
    let current = {
        let name = ["Cockpit Tools", "Claude", "Codex"][i];
        let mut names = vec![name];
        if i == 2 {
            names.push("ChatGPT")
        }
        let Some(p) = names
            .iter()
            .flat_map(|n| {
                [
                    PathBuf::from("/Applications"),
                    std::env::home_dir()
                        .unwrap_or_default()
                        .join("Applications"),
                ]
                .map(|d| d.join(format!("{n}.app/Contents/Info.plist")))
            })
            .find(|p| p.is_file())
        else {
            return Ok(String::new());
        };
        output(
            Command::new("/usr/libexec/PlistBuddy")
                .args(["-c", "Print CFBundleShortVersionString"])
                .arg(p),
        )?
    };
    if current.is_empty() || version(&current).is_some() {
        Ok(current)
    } else {
        Err(UNKNOWN.into())
    }
}
fn metadata(url: &str) -> Result<Value> {
    let body = fetch(
        url,
        1024 * 1024,
        Instant::now() + Duration::from_secs(20),
        &mut None,
    )?;
    serde_json::from_slice(&body).map_err(|_| UNKNOWN.into())
}
fn platform() -> &'static str {
    match (cfg!(windows), cfg!(target_arch = "aarch64")) {
        (true, false) => "windows-x86_64-nsis",
        (true, true) => "windows-aarch64-nsis",
        (false, true) => "darwin-aarch64-app",
        _ => "darwin-x86_64-app",
    }
}
fn package(v: &Value, platform: &str) -> Result<(String, String, String)> {
    let n = v["version"]
        .as_str()
        .filter(|n| version(n).is_some())
        .ok_or(UNKNOWN)?;
    let p = &v["platforms"][platform];
    let url = p["url"].as_str().ok_or(UNKNOWN)?;
    let file = url
        .strip_prefix(&format!(
            "https://github.com/jlcodes99/cockpit-tools/releases/download/v{n}/"
        ))
        .ok_or(UNKNOWN)?;
    if file.is_empty()
        || !file
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
        || !file.ends_with(if platform.starts_with("windows") {
            "-setup.exe"
        } else {
            ".app.tar.gz"
        })
    {
        return Err(UNKNOWN.into());
    }
    Ok((
        n.into(),
        url.into(),
        p["signature"].as_str().ok_or(UNKNOWN)?.into(),
    ))
}
fn verify(data: &[u8], encoded: &str, n: &str) -> Result<()> {
    use base64::Engine;
    use minisign_verify::{PublicKey, Signature};
    let bad = "Chữ ký gói Cockpit không hợp lệ. Đã dừng.";
    let raw = base64::engine::general_purpose::STANDARD
        .decode(encoded.trim())
        .map_err(|_| bad)?;
    let signature =
        Signature::decode(std::str::from_utf8(&raw).map_err(|_| bad)?).map_err(|_| bad)?;
    PublicKey::from_base64(SIGNER)
        .map_err(|_| bad)?
        .verify(data, &signature, false)
        .map_err(|_| bad)?;
    if !signature
        .trusted_comment()
        .split('\t')
        .any(|field| field == format!("version:{n}"))
    {
        return Err(bad.into());
    }
    Ok(())
}
fn latest(i: usize, current: &str) -> Result<String> {
    if i == 0 {
        return Ok(package(&metadata(CATALOG)?, platform())?.0);
    }
    #[cfg(windows)]
    {
        if i == 1 {
            let mut c = curl(
                "https://claude.ai/api/desktop/win32/x64/msix/latest/redirect",
                65536,
                15,
            );
            c.args([
                "--no-location",
                "--output",
                "NUL",
                "--write-out",
                "%{redirect_url}",
            ]);
            let s = output(&mut c)?;
            let n = s
                .strip_prefix("https://downloads.claude.ai/releases/win32/x64/")
                .and_then(|s| s.split('/').next())
                .filter(|s| version(s).is_some())
                .ok_or(UNKNOWN)?;
            if !s.ends_with(".msix") {
                return Err(UNKNOWN.into());
            }
            return Ok(n.into());
        }
        let exe = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or(UNKNOWN)?)
            .join("Microsoft/WindowsApps/winget.exe");
        let text = output(Command::new(exe).args([
            "list",
            "--id",
            "OpenAI.ChatGPT",
            "--exact",
            "--source",
            "winget",
            "--disable-interactivity",
        ]))?;
        desktop_catalog_version(&text, current)
    }
    #[cfg(not(windows))]
    {
        let _ = current;
        let v = metadata(if i == 1 {
            "https://formulae.brew.sh/api/cask/claude.json"
        } else {
            "https://formulae.brew.sh/api/cask/chatgpt.json"
        })?;
        let url = v["url"].as_str().ok_or(UNKNOWN)?;
        if !url.starts_with(if i == 1 {
            "https://downloads.claude.ai/"
        } else {
            "https://persistent.oaistatic.com/codex-app-prod/"
        }) {
            return Err(UNKNOWN.into());
        }
        v["version"]
            .as_str()
            .and_then(|s| s.split(',').next())
            .filter(|n| version(n).is_some())
            .map(str::to_owned)
            .ok_or(UNKNOWN.into())
    }
}
fn open(url: &str) -> Result<()> {
    #[cfg(windows)]
    let mut c = Command::new(
        PathBuf::from(std::env::var_os("SystemRoot").ok_or(UNKNOWN)?).join("explorer.exe"),
    );
    #[cfg(not(windows))]
    let mut c = Command::new("/usr/bin/open");
    hide(&mut c);
    c.arg(url)
        .spawn()
        .map_err(|_| "Không mở được trình cập nhật")?;
    Ok(())
}
fn launch(i: usize, expected: &str, folder: &Path) -> Result<()> {
    if i == 1 {
        return open("https://claude.com/download");
    }
    if i == 2 {
        return open(if cfg!(windows) {
            "ms-windows-store://pdp/?PFN=OpenAI.Codex_2p2nqsd0c76g0"
        } else {
            "https://openai.com/codex/desktop/"
        });
    }
    let (n, url, sig) = package(&metadata(CATALOG)?, platform())?;
    let current = installed(i)?;
    if n != expected || (!current.is_empty() && version(&current) >= version(&n)) {
        return Err("Phiên bản đã đổi. Hãy kiểm tra lại.".into());
    }
    let dir = folder
        .join("updates")
        .join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&dir).map_err(|_| "Không tạo được thư mục tải về")?;
    let file = dir.join(url.rsplit('/').next().ok_or(UNKNOWN)?);
    let stage = || -> Result<()> {
        let mut c = curl(&url, LIMIT, 180);
        c.arg("--output").arg(&file);
        run(&mut c, Duration::from_secs(185))?;
        let data = std::fs::read(&file).map_err(|_| UNKNOWN)?;
        verify(&data, &sig, &n)?;
        Ok(())
    };
    if let Err(err) = stage() {
        let _ = std::fs::remove_file(&file);
        let _ = std::fs::remove_dir(dir);
        return Err(err);
    }
    // Interactive installers are intentionally launched only after a user click.
    open(file.to_str().ok_or(UNKNOWN)?)
}
fn check(i: usize) -> Result<(String, String, String, String)> {
    let current = installed(i)?;
    let name = TOOLS[i];
    let title = if current.is_empty() {
        name.into()
    } else {
        format!("{name} {current}")
    };
    if current.is_empty() && i != 0 {
        return Ok((
            title,
            "Chưa cài trên máy này".into(),
            "Cài đặt".into(),
            "install".into(),
        ));
    }
    let n = latest(i, &current)?;
    if current.is_empty() {
        return Ok((title, format!("Chưa cài · Có bản {n}"), "Cài đặt".into(), n));
    }
    if version(&n) > version(&current) {
        return Ok((title, format!("Có bản {n}"), "Cập nhật".into(), n));
    }
    Ok((
        title,
        "Chưa có bản mới hơn".into(),
        "Kiểm tra".into(),
        String::new(),
    ))
}
pub fn bind(ui: &App, folder: PathBuf) -> slint::Timer {
    let rows = Rc::new(VecModel::from(
        TOOLS
            .map(|name| CompanionUpdate {
                label: name.into(),
                status: "Tự kiểm tra mỗi 6 giờ".into(),
                action: "Kiểm tra".into(),
                busy: false,
            })
            .to_vec(),
    ));
    ui.set_companion_updates(rows.clone().into());
    let versions = Rc::new(std::cell::RefCell::new([
        String::new(),
        String::new(),
        String::new(),
    ]));
    let state = versions.clone();
    let model = rows.clone();
    ui.on_companion_result(move |idx, label, status, action, next| {
        state.borrow_mut()[idx as usize] = next.to_string();
        model.set_row_data(
            idx as usize,
            CompanionUpdate {
                label,
                status,
                action,
                busy: false,
            },
        );
    });
    let weak = ui.as_weak();
    let clone = versions.clone();
    ui.on_companion_check(move |i| {
        if let Some(ui) = weak.upgrade() {
            if ui
                .get_companion_updates()
                .row_data(i as usize)
                .is_some_and(|row| !row.busy)
            {
                clone.borrow_mut()[i as usize].clear();
                ui.invoke_companion_click(i);
            }
        }
    });
    let weak = ui.as_weak();
    ui.on_companion_click(move |index| {
        let Some(ui) = weak.upgrade() else { return };
        let i = index as usize;
        let Some(mut row) = rows.row_data(i) else {
            return;
        };
        if row.busy {
            return;
        }
        let expected = versions.borrow()[i].clone();
        let action = !expected.is_empty();
        row.busy = true;
        row.status = if action {
            "Đang mở trình cập nhật…"
        } else {
            "Đang kiểm tra… "
        }
        .into();
        rows.set_row_data(i, row);
        let dir = folder.clone();
        let weak = ui.as_weak();

        std::thread::spawn(move || {
            let result = if action {
                launch(i, &expected, &dir).map(|_| {
                    (
                        TOOLS[i].to_owned(),
                        "Đã mở gói cập nhật. Kiểm tra lại sau khi cài.".to_owned(),
                        "Kiểm tra".to_owned(),
                        String::new(),
                    )
                })
            } else {
                check(i)
            };
            let _ = weak.upgrade_in_event_loop(move |ui| {
                let (label, status, button, next) = result
                    .unwrap_or_else(|e| (TOOLS[i].into(), e, "Thử lại".into(), String::new()));
                ui.invoke_companion_result(
                    index,
                    label.into(),
                    status.into(),
                    button.into(),
                    next.into(),
                );
            });
        });
    });
    let weak = ui.as_weak();
    let poll = move || {
        if let Some(ui) = weak.upgrade() {
            for i in 0..3 {
                ui.invoke_companion_check(i);
            }
        }
    };
    slint::Timer::single_shot(Duration::from_secs(6), poll.clone());
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, Duration::from_secs(21600), poll);
    timer
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_catalog_recognizes_current_msix_without_treating_the_cli_as_desktop() {
        let parse = |s| desktop_catalog_version(s, "26.1218.6710.0");
        assert_eq!(
            parse("ChatGPT OpenAI.ChatGPT 26.1218.6710.0").unwrap(),
            "26.1218.6710.0"
        );
        assert_eq!(
            parse("ChatGPT OpenAI.ChatGPT 26.1218.6710 winget").unwrap(),
            "26.1218.6710.0"
        );
        assert_eq!(
            parse("ChatGPT OpenAI.ChatGPT 26.1218.6710.0 26.1218.14179.0").unwrap(),
            "26.1218.14179.0"
        );
        for bad in [
            "",
            "Codex CLI OpenAI.Codex 26.1218.6710.0",
            "ChatGPT OpenAI.ChatGPT 26.1218.6710.0 Unknown",
            "ChatGPT OpenAI.ChatGPT 26.1221.400.0 26.1221.555.0",
        ] {
            assert!(parse(bad).is_err());
        }
    }
    #[test]
    fn compare_versions() {
        assert!(version("20.10192.0") > version("20.3155.1.0"));
        assert_eq!(version("1.7.2"), version("1.7.2.0"));
        assert!(version("1.7.2/exe").is_none());
    }
    #[test]
    fn reject_redirect_and_untrusted_bytes() {
        let mut v = serde_json::json!({"version":"1.7.2","platforms":{"windows-x86_64-nsis":{"url":"https://github.com/jlcodes99/cockpit-tools/releases/download/v1.7.2/tool-setup.exe","signature":"bad"}}});
        assert!(package(&v, "windows-x86_64-nsis").is_ok());
        v["platforms"]["windows-x86_64-nsis"]["url"] =
            Value::String("https://example.org/fake-setup.exe".into());
        assert!(package(&v, "windows-x86_64-nsis").is_err());
        assert!(verify(b"bad", "bad", "1.7.2").is_err());
    }
    #[test]
    #[ignore]
    fn live_companions() {
        for i in 0..3 {
            println!("{:?}", check(i).unwrap());
        }
    }
}
