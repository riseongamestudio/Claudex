//! Explicit per-user registration. Never stop, replace or launch the live Desktop.
use crate::{os_integration, relay};
use base64::{Engine, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
type Res<T> = Result<T, String>;
const FILE: &str = "CodexDesktopRelay.exe";
const IO: &str = "Không xác minh được tệp kết nối.";
const FOREIGN: &str = "Đã có đường dẫn Codex riêng. Cockdex giữ nguyên cấu hình đó.";

fn current() -> Res<String> {
    let s = os_integration::powershell_output(
        r#"$ErrorActionPreference='Stop';$k=[Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment');$v='';if($k){try{if($k.GetValueNames() -contains 'CODEX_CLI_PATH'){if($k.GetValueKind('CODEX_CLI_PATH') -ne 'String'){throw 'custom value'};$v=$k.GetValue('CODEX_CLI_PATH')}}finally{$k.Dispose()}};[Console]::Write([Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes([string]$v)))"#,
    )?;
    String::from_utf8(STANDARD.decode(s.trim()).map_err(|_| IO)?).map_err(|_| IO.into())
}
fn change(before: &str, after: &str) -> Res<()> {
    let data = STANDARD.encode(serde_json::json!([before, after]).to_string());
    let code = format!(
        r#"$ErrorActionPreference='Stop';$v=[Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{data}'))|ConvertFrom-Json;
if([string][Environment]::GetEnvironmentVariable('CODEX_CLI_PATH','User') -cne [string]$v[0]){{throw 'changed'}}
[Environment]::SetEnvironmentVariable('CODEX_CLI_PATH',[string]$v[1],'User')"#
    );
    let result = os_integration::powershell_output(&code);
    if current()? == after {
        Ok(())
    } else {
        result.and(Err(
            "Đường dẫn đã thay đổi. Chưa xác nhận được thiết lập.".into()
        ))
    }
}
fn digest(p: &Path) -> Res<String> {
    let m = fs::symlink_metadata(p).map_err(|_| IO)?;
    if !m.is_file() || m.len() == 0 || m.len() > 64 * 1024 * 1024 {
        return Err(IO.into());
    }
    let mut sha = Sha256::new();
    std::io::copy(&mut File::open(p).map_err(|_| IO)?, &mut sha).map_err(|_| IO)?;
    Ok(format!("{:x}", sha.finalize()))
}
fn paths() -> Res<(PathBuf, PathBuf, PathBuf)> {
    let source = std::env::current_exe()
        .map_err(|_| IO)?
        .parent()
        .ok_or(IO)?
        .join("desktop-relay")
        .join(FILE);
    let root = relay::base()?.join("desktop-relay").join("rust");
    let legacy = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or(IO)?)
        .join("Programs/Cockdex/desktop-relay")
        .join(FILE);
    Ok((source, root, legacy))
}
fn managed(root: &Path, path: &Path) -> bool {
    let Some(dir) = path.parent() else {
        return false;
    };
    dir.parent() == Some(root)
        && path.file_name() == Some(FILE.as_ref())
        && dir
            .file_name()
            .and_then(|x| x.to_str())
            .is_some_and(|s| s.len() == 64 && s.bytes().all(|v| v.is_ascii_hexdigit()))
}
fn allowed(s: &str, legacy: &Path) -> bool {
    s.is_empty() || Path::new(s) == legacy
}
fn previous(root: &Path, old: &str, legacy: &Path) -> Res<String> {
    if allowed(old, legacy) {
        return Ok(old.to_owned());
    }
    let p = Path::new(old);
    if !managed(root, p) {
        return Err(FOREIGN.into());
    }
    let s = fs::read_to_string(p.with_file_name("previous.txt")).map_err(|_| IO)?;
    if !allowed(&s, legacy) {
        return Err(FOREIGN.into());
    }
    Ok(s)
}
#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Enable,
    Upgrade,
    Restore,
}
pub fn inspect() -> Res<Mode> {
    let (source, root, legacy) = paths()?;
    let old = current()?;
    previous(&root, &old, &legacy)?;
    if !managed(&root, Path::new(&old)) {
        return Ok(Mode::Enable);
    }
    if source.is_file() && root.join(digest(&source)?).join(FILE) != Path::new(&old) {
        Ok(Mode::Upgrade)
    } else {
        Ok(Mode::Restore)
    }
}
fn put(path: &Path, bytes: &[u8]) -> Res<()> {
    if path.try_exists().map_err(|_| IO)? {
        if fs::symlink_metadata(path).map_err(|_| IO)?.is_file()
            && fs::read(path).map_err(|_| IO)? == bytes
        {
            return Ok(());
        }
        return Err(IO.into());
    }
    let temp = path.with_extension(uuid::Uuid::new_v4().to_string());
    let result = (|| -> std::io::Result<()> {
        let mut f = File::create_new(&temp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        fs::hard_link(&temp, path)
    })();
    let _ = fs::remove_file(temp);
    result.map_err(|_| IO.into())
}
pub fn apply(mode: Mode) -> Res<String> {
    if crate::preferences::sandbox() {
        return Err("Chế độ kiểm thử".into());
    }
    let (source, root, legacy) = paths()?;
    fs::create_dir_all(&root).map_err(|_| IO)?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join("setup.lock"))
        .map_err(|_| IO)?;
    lock.try_lock()
        .map_err(|_| "Một cửa sổ khác đang thiết lập kết nối.")?;
    let old = current()?;
    let prior = previous(&root, &old, &legacy)?;
    let ours = managed(&root, Path::new(&old));
    if (mode == Mode::Enable) == ours {
        return Err("Cấu hình đã thay đổi. Hãy mở lại Cài đặt.".into());
    }
    if mode == Mode::Restore {
        if !prior.is_empty() && !Path::new(&prior).is_file() {
            return Err("Không tìm thấy relay cũ để khôi phục.".into());
        }
        change(&old, &prior)?;
        return Ok("Đã khôi phục đường dẫn cũ cho lần mở Codex tiếp theo.".into());
    }
    let key = digest(&source)?;
    let dir = root.join(&key);
    fs::create_dir_all(&dir).map_err(|_| IO)?;
    let dest = dir.join(FILE);
    put(&dest, &fs::read(&source).map_err(|_| IO)?)?;
    if digest(&dest)? != key {
        return Err(IO.into());
    }
    put(&dir.join("previous.txt"), prior.as_bytes())?;
    let status = Command::new(&dest)
        .arg("--prepare-desktop")
        .creation_flags(0x08000000)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|_| IO)?;
    if !status.success() {
        return Err("Chưa xác minh được Codex Desktop. Hãy mở Codex và kiểm tra phiên bản tương thích. Đường dẫn khởi động được giữ nguyên.".into());
    }
    if digest(&dest)? != key {
        return Err(IO.into());
    }
    change(&old, dest.to_str().ok_or(IO)?)?;
    Ok("Đã thiết lập. Kết nối mới có hiệu lực sau khi thoát hẳn và mở lại Codex.".into())
}
