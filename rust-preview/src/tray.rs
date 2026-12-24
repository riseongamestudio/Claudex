use dioxus::{
    desktop::{
        self, WindowCloseBehaviour,
        trayicon::{
            self,
            menu::{Menu, MenuItem},
        },
    },
    prelude::*,
};

/// Decode a toast activation without accepting arbitrary command arguments.
pub fn notice_arg(args: &[String]) -> Option<String> {
    // Protocol activation on Windows may append quoting/runtime arguments to
    // the command line.  Do not require the flag to be the only argument,
    // while still accepting exactly one validated payload.
    let mut found = None;
    for i in 1..args.len() {
        let flag = args[i].as_str();
        if !matches!(flag, "--notice-uri" | "--notice-thread") {
            continue;
        }
        if found.is_some() {
            return None;
        }
        let value = args.get(i + 1)?.as_str();
        let raw = match flag {
            "--notice-uri" => value.strip_prefix("cockdex-rust://thread/")?.to_owned(),
            "--notice-thread" => String::from_utf8(
                base64::Engine::decode(&base64::engine::general_purpose::STANDARD, value).ok()?,
            )
            .ok()?,
            _ => unreachable!(),
        };
        found = Some(raw);
    }
    let raw = found?;
    let id = uuid::Uuid::try_parse(&raw).ok()?.to_string();
    raw.eq_ignore_ascii_case(&id).then_some(id)
}

#[cfg(test)]
mod tests {
    use super::notice_arg;
    #[test]
    fn accepts_only_uuid_activation() {
        let id = "01234567-89ab-cdef-0123-456789abcdef";
        let uri = format!("cockdex-rust://thread/{id}");
        assert_eq!(
            notice_arg(&["Cockdex".into(), "--notice-uri".into(), uri.clone()]),
            Some(id.into())
        );
        assert_eq!(
            notice_arg(&[
                "Cockdex".into(),
                "--notice-uri".into(),
                uri.clone(),
                "--activated".into(),
            ]),
            Some(id.into())
        );
        assert!(
            notice_arg(&[
                "Cockdex".into(),
                "--notice-uri".into(),
                format!("{uri}?cmd=x")
            ])
            .is_none()
        );
        let encoded =
            base64::Engine::encode(&base64::engine::general_purpose::STANDARD, id.as_bytes());
        assert_eq!(
            notice_arg(&["Cockdex".into(), "--notice-thread".into(), encoded.clone()]),
            Some(id.into())
        );
        assert!(notice_arg(&["Cockdex".into(), "--notice-thread".into(), "bad".into()]).is_none());
        assert!(
            notice_arg(&[
                "Cockdex".into(),
                "--notice-uri".into(),
                uri,
                "--notice-thread".into(),
                encoded,
            ])
            .is_none()
        );
    }
}
use std::{
    fs::{self, File, OpenOptions},
    io,
    path::Path,
    time::Duration,
};

// The owner retains this OS lock until process exit, including when hidden
// in the tray. A crashed process leaves a harmless, unlocked file behind.
// Only forward validated thread UUIDs, never arbitrary activation arguments.
pub fn acquire(root: &Path, background: bool) -> io::Result<Option<File>> {
    fs::create_dir_all(root)?;
    let open = |name: &str| {
        OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(root.join(name))
    };
    // Serialize the owner election and removal of a stale restore request.
    let election = open("launch.lock")?;
    election.lock()?;
    let owner = open("desktop.lock")?;
    match owner.try_lock() {
        Ok(()) => {
            let _ = consume_restore(root)?;
            Ok(Some(owner))
        }
        Err(std::fs::TryLockError::WouldBlock) => {
            if !background {
                let target = notice_arg(&std::env::args().collect::<Vec<_>>()).unwrap_or_default();
                fs::write(root.join("restore.request"), target)?;
            }
            Ok(None)
        }
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}

fn consume_restore(root: &Path) -> io::Result<Option<String>> {
    let path = root.join("restore.request");
    if !path.try_exists()? {
        return Ok(None);
    }
    let target = fs::read_to_string(&path)?;
    match fs::remove_file(path) {
        Ok(()) => Ok(Some(target)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn build() -> Option<trayicon::TrayIcon> {
    let menu = Menu::new();
    let show = MenuItem::with_id("cockdex.open", "Mở Cockdex", true, None);
    let exit = MenuItem::with_id("cockdex.quit", "Thoát Cockdex", true, None);
    menu.append_items(&[&show, &exit]).ok()?;
    let image = image::load_from_memory(include_bytes!("../assets/cockdex.ico"))
        .ok()?
        .resize_exact(32, 32, image::imageops::FilterType::Lanczos3)
        .into_rgba8();
    let icon = trayicon::Icon::from_rgba(image.into_raw(), 32, 32).ok()?;
    trayicon::TrayIconBuilder::new()
        .with_tooltip("Cockdex")
        .with_icon(icon)
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(cfg!(target_os = "macos"))
        .build()
        .ok()
}
fn restore() {
    let ctx = desktop::window();
    ctx.window.set_visible(true);
    ctx.window.set_minimized(false);
    ctx.window.set_focus();
}
#[component]
pub fn Tray(hide: bool, mut notice_target: Signal<Option<String>>) -> Element {
    use_future(move || async move {
        let Ok(home) = crate::relay::base() else {
            return;
        };
        let root = home.join("rust-preview");
        loop {
            // Share the election lock to avoid reading a half-written restore request.
            let request = || -> Option<String> {
                if !root.join("restore.request").is_file() {
                    return None;
                }
                let election = OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(root.join("launch.lock"))
                    .ok()?;
                election.try_lock().ok()?;
                consume_restore(&root).ok().flatten()
            };
            if let Some(target) = request() {
                if let Ok(id) = uuid::Uuid::try_parse(&target) {
                    notice_target.set(Some(id.to_string()));
                }
                restore();
            }
            tokio::time::sleep(Duration::from_millis(600)).await;
        }
    });
    let icon = use_hook(build);
    let available = icon.is_some();
    use_effect(use_reactive!(|hide| {
        let ctx = desktop::window();
        ctx.set_close_behavior(if available && hide {
            WindowCloseBehaviour::WindowHides
        } else {
            WindowCloseBehaviour::WindowCloses
        });
        if !available {
            ctx.window.set_visible(true)
        }
    }));
    desktop::use_tray_menu_event_handler(move |event| match event.id.0.as_str() {
        "cockdex.open" => restore(),
        "cockdex.quit" => {
            let ctx = desktop::window();
            ctx.set_close_behavior(WindowCloseBehaviour::WindowCloses);
            ctx.close()
        }
        _ => {}
    });
    desktop::use_tray_icon_event_handler(move |event| {
        if cfg!(windows)
            && matches!(
                event,
                trayicon::TrayIconEvent::Click {
                    button: trayicon::MouseButton::Left,
                    button_state: trayicon::MouseButtonState::Up,
                    ..
                }
            )
        {
            restore()
        }
    });
    rsx! {}
}
