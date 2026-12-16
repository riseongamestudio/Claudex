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
use std::{
    fs::{self, File, OpenOptions},
    io,
    path::Path,
    time::Duration,
};

// The owner retains this OS lock until process exit, including when hidden
// in the tray. A crashed process leaves a harmless, unlocked file behind.
// Only a manual second launch requests a window. No arguments are forwarded.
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
            consume_restore(root)?;
            Ok(Some(owner))
        }
        Err(std::fs::TryLockError::WouldBlock) => {
            if !background {
                open("restore.request")?;
            }
            Ok(None)
        }
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}

fn consume_restore(root: &Path) -> io::Result<bool> {
    let path = root.join("restore.request");
    if !path.try_exists()? {
        return Ok(false);
    }
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn build() -> Option<trayicon::TrayIcon> {
    let menu = Menu::new();
    let show = MenuItem::with_id("cockdex.open", "Mở Cockdex", true, None);
    let exit = MenuItem::with_id("cockdex.quit", "Thoát Cockdex", true, None);
    menu.append_items(&[&show, &exit]).ok()?;
    let image = image::load_from_memory(include_bytes!("../../app/monitor.ico"))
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
pub fn Tray(hide: bool, mut mini: Signal<bool>) -> Element {
    use_future(move || async move {
        let Ok(home) = crate::relay::base() else {
            return;
        };
        let root = home.join("rust-preview");
        loop {
            if consume_restore(&root).unwrap_or(false) {
                if *mini.peek() {
                    mini.set(false);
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
