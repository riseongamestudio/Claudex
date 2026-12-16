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
pub fn Tray(hide: bool) -> Element {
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
