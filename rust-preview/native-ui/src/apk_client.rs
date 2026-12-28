//! Only explicit taps resolve a file. No device path is ever accepted by the host.
use crate::{ApkActions, App};
use slint::ComponentHandle;

fn start(ui: &App, thread: &str, path: &str) {
    let a = ui.global::<ApkActions>();
    a.set_path(path.into());
    a.set_thread(thread.into());
    a.set_busy(true);
    a.set_status("Đang mở…".into());
}
fn done(weak: slint::Weak<App>, result: Result<String, String>) {
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(ui) = weak.upgrade() {
            let a = ui.global::<ApkActions>();
            a.set_busy(false);
            a.set_status(result.unwrap_or_else(|e| e).into());
        }
    });
}
#[cfg(not(target_os = "android"))]
pub fn bind(ui: &App) {
    let weak = ui.as_weak();
    ui.global::<ApkActions>().on_activate(move |thread, path| {
        let Some(ui) = weak.upgrade() else { return };
        if ui.global::<ApkActions>().get_busy() {
            return;
        }
        start(&ui, &thread, &path);
        let weak = weak.clone();
        let path = path.to_string();
        std::thread::spawn(move || done(weak, reveal(&path)));
    });
}
/// Hand a link this app built itself to the app that owns its scheme.
#[cfg(not(target_os = "android"))]
pub fn open_app(link: &str) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        let uri: Vec<u16> = link.encode_utf16().chain([0]).collect();
        let p = std::ptr::null();
        unsafe { ShellExecuteW(std::ptr::null_mut(), p, uri.as_ptr(), p, p, 1) as isize > 32 }
    }
    #[cfg(not(windows))]
    {
        let program = if cfg!(target_os = "macos") {
            "/usr/bin/open"
        } else {
            "xdg-open"
        };
        std::process::Command::new(program)
            .arg(link)
            .spawn()
            .is_ok()
    }
}
#[cfg(not(target_os = "android"))]
fn reveal(path: &str) -> Result<String, String> {
    use std::process::Command;
    let web = path.starts_with("https://");
    if !web
        && (!std::path::Path::new(path).is_absolute()
            || (crate::display::file_links::kind(path).is_none()
                && !crate::display::file_links::report(path))
            || !std::path::Path::new(path).is_file())
    {
        return Err("Không tìm thấy tệp trên máy này".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        if web {
            use windows_sys::Win32::UI::Shell::ShellExecuteW;
            let uri: Vec<u16> = path.encode_utf16().chain([0]).collect();
            let p = std::ptr::null();
            if unsafe { ShellExecuteW(std::ptr::null_mut(), p, uri.as_ptr(), p, p, 1) } as isize
                <= 32
            {
                return Err("Không mở được liên kết".into());
            }
        } else {
            Command::new("explorer.exe")
                .arg("/select,")
                .arg(path.replace('/', "\\"))
                .creation_flags(0x08000000)
                .spawn()
                .map_err(|_| "Không mở được thư mục")?;
        }
    }
    #[cfg(target_os = "macos")]
    {
        let mut cmd = Command::new("/usr/bin/open");
        if !web {
            cmd.arg("-R");
        }
        cmd.arg(path).spawn().map_err(|_| "Không mở được vị trí")?;
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Command::new("xdg-open")
            .arg(if web {
                std::path::Path::new(path)
            } else {
                std::path::Path::new(path).parent().ok_or("Thiếu thư mục")?
            })
            .spawn()
            .map_err(|_| "Không mở được vị trí")?;
    }
    Ok(String::new())
}
#[cfg(target_os = "android")]
use {
    slint::android::AndroidApp,
    std::sync::{Arc, Mutex},
};
#[cfg(target_os = "android")]
pub fn bind(ui: &App, app: AndroidApp, owner: Arc<Mutex<String>>) {
    let weak = ui.as_weak();
    let actions = ui.global::<ApkActions>();
    actions.set_mobile(true);
    actions.on_activate(move |id, path| {
        let Some(ui) = weak.upgrade() else { return };
        if ui.global::<ApkActions>().get_busy() {
            return;
        }
        if path.starts_with("https://") {
            crate::open_external_uri(&app, &path);
            return;
        }
        start(&ui, &id, &path);
        let (app, owner, weak, id, path) = (
            app.clone(),
            owner.clone(),
            weak.clone(),
            id.to_string(),
            path.to_string(),
        );
        let key = owner.lock().unwrap().clone();
        std::thread::spawn(move || {
            done(
                weak.clone(),
                download(&app, &owner, &key, &id, &path, &weak),
            )
        });
    });
}
#[cfg(target_os = "android")]
fn download(
    app: &AndroidApp,
    owner: &Mutex<String>,
    key: &str,
    id: &str,
    path: &str,
    weak: &slint::Weak<App>,
) -> Result<String, String> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use serde_json::json;
    use sha2::{Digest, Sha256};
    use std::{fs, io::Write, time::Duration};
    let fail = "Không tải được tệp";
    let bad = "Tệp đã thay đổi hoặc dữ liệu không hợp lệ";
    let name = path.rsplit('/').next().ok_or(fail)?;
    let kind = crate::display::file_links::kind(path).ok_or(fail)?;
    if key.is_empty() || uuid::Uuid::parse_str(id).is_err() {
        return Err("Kiểm tra kết nối máy tính".into());
    }
    let root = app.internal_data_path().ok_or(fail)?.join("apk-downloads");
    fs::create_dir_all(&root).map_err(|_| fail)?;
    let tmp = root.join(format!("{}.{kind}", uuid::Uuid::new_v4()));
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&tmp)
        .map_err(|_| fail)?;
    let result = (|| -> Result<String, String> {
        let mut offset = 0u64;
        let mut version = String::new();
        let mut size = 0u64;
        let reference = Sha256::digest(path.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        let mut last = 101;
        loop {
            if *owner.lock().unwrap() != key {
                return Err("Máy tính đã đổi".into());
            }
            let req = json!({"action":"apk_chunk","thread":id,"ref":reference,"offset":offset,"version":version});
            let reply = crate::remote::peer_request_bounded(key, &req, Duration::from_secs(40))
                .map_err(|_| "Mất kết nối khi tải tệp")?;
            if reply.get("error").is_some() {
                return Err("Máy tính không cung cấp tệp này".into());
            }
            if offset == 0 {
                version = reply["version"].as_str().ok_or(bad)?.to_owned();
                size = reply["size"].as_u64().ok_or(bad)?;
            }
            if version.is_empty()
                || size == 0
                || size > 512 * 1024 * 1024
                || reply["thread"] != id
                || reply["ref"] != reference
                || reply["version"] != version
                || reply["offset"] != offset
                || reply["size"] != size
            {
                return Err(bad.into());
            }
            let data = STANDARD
                .decode(reply["data"].as_str().ok_or(bad)?)
                .map_err(|_| bad)?;
            if data.is_empty()
                || data.len() > 512 * 1024
                || offset + data.len() as u64 > size
                || offset == 0 && kind == "apk" && !data.starts_with(b"PK\x03\x04")
            {
                return Err(bad.into());
            }
            file.write_all(&data).map_err(|_| "Không đủ dung lượng")?;
            offset += data.len() as u64;
            if offset == size {
                break;
            }
            let pct = offset * 100 / size;
            if last != pct {
                last = pct;
                let weak = weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.global::<ApkActions>()
                            .set_status(format!("Đang tải · {pct}%").into());
                    }
                });
            }
        }
        file.sync_all().map_err(|_| fail)?;
        drop(file);
        if *owner.lock().unwrap() != key {
            return Err("Máy tính đã đổi".into());
        }
        let arg = json!({"path":tmp,"name":name}).to_string();
        match crate::android_upgrade::application_call(app, "saveNativeFile", Some(&arg))
            .ok()
            .flatten()
            .as_deref()
        {
            Some("unsupported") => Err("Cần Android 10 để lưu tệp".into()),
            Some(s) if !s.is_empty() => Ok("Đã lưu vào Download/Claudex".into()),
            _ => Err("Không lưu được tệp".into()),
        }
    })();
    let _ = fs::remove_file(tmp);
    result
}
