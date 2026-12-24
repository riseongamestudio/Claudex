//! Native desktop tray ownership and window restore behavior.
//!
//! The tray is deliberately desktop-only. Android has its own activity and
//! notification entry points, while Windows/macOS keep one tray owner for the
//! process so closing the window never strands a running background app.

use crate::App;
use slint::{CloseRequestResponse, ComponentHandle, Timer, TimerMode};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

pub struct Controller {
    // Both values must live for the lifetime of the native event loop.
    _icon: Rc<RefCell<Option<TrayIcon>>>,
    _poll: Timer,
    ready: Rc<Cell<bool>>,
    #[cfg(windows)]
    _owner: windows_owner::Owner,
}

impl Drop for Controller {
    fn drop(&mut self) {
        // The callback also holds an Rc to the icon. Remove it explicitly
        // while the event-loop thread and Windows owner are still alive,
        // rather than relying on the timer/context's callback drop order.
        self._poll.stop();
        self.ready.set(false);
        self._icon.borrow_mut().take();
    }
}

#[cfg(windows)]
#[path = "windows_tray_owner.rs"]
mod windows_owner;

/// The mark without its tile, in the ink that shows on the taskbar.
fn mark(light: bool) -> Result<Icon, String> {
    let bytes: &[u8] = if light {
        include_bytes!("../../assets/claudex-tray-light.png")
    } else {
        include_bytes!("../../assets/claudex-tray-dark.png")
    };
    let image = image::load_from_memory(bytes)
        .map_err(|error| format!("Không đọc được icon Claudex: {error}"))?
        .into_rgba8();
    let (width, height) = image.dimensions();
    Icon::from_rgba(image.into_raw(), width, height).map_err(|error| error.to_string())
}

/// The taskbar has its own light setting, apart from the one for apps.
#[cfg(windows)]
fn light_bar() -> bool {
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegGetValueW(
            key: *mut std::ffi::c_void,
            path: *const u16,
            name: *const u16,
            flags: u32,
            kind: *mut u32,
            data: *mut u32,
            size: *mut u32,
        ) -> i32;
    }
    const HKCU: *mut std::ffi::c_void = -2147483647isize as _;
    const DWORD_ONLY: u32 = 0x10;
    let wide = |text: &str| text.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let path = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let (mut value, mut size) = (0u32, 4u32);
    let code = unsafe {
        RegGetValueW(
            HKCU,
            path.as_ptr(),
            wide("SystemUsesLightTheme").as_ptr(),
            DWORD_ONLY,
            std::ptr::null_mut(),
            &mut value,
            &mut size,
        )
    };
    code == 0 && value != 0
}

/// macOS colours a template image itself.
#[cfg(not(windows))]
fn light_bar() -> bool {
    false
}

fn build(light: bool) -> Result<TrayIcon, String> {
    let menu = Menu::new();
    let open = MenuItem::with_id("claudex.open", "Mở Claudex", true, None);
    let quit = MenuItem::with_id("claudex.quit", "Thoát Claudex", true, None);
    menu.append_items(&[&open, &quit])
        .map_err(|error| error.to_string())?;
    let icon = mark(light)?;
    TrayIconBuilder::new()
        .with_tooltip("Claudex")
        .with_icon(icon)
        .with_icon_as_template(cfg!(target_os = "macos"))
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .build()
        .map_err(|error| error.to_string())
}

pub fn install(app: &App) -> Result<Controller, String> {
    #[cfg(windows)]
    let owner = windows_owner::Owner::acquire()?;
    #[cfg(target_os = "macos")]
    {
        let theme = app.global::<crate::Theme>();
        crate::mac_notifications::shell_install(theme.get_panel_dark(), theme.get_panel_light());
    }
    let close_weak = app.as_weak();
    let tray_ready = Rc::new(Cell::new(false));
    let close_ready = Rc::clone(&tray_ready);
    app.window().on_close_requested(move || {
        if !close_ready.get() {
            return CloseRequestResponse::KeepWindowShown;
        }
        if let Some(app) = close_weak.upgrade() {
            if app.get_media_viewer_visible() {
                app.invoke_close_media();
            }
            let _ = app.window().hide();
        }
        CloseRequestResponse::HideWindow
    });

    let weak = app.as_weak();
    let icon = Rc::new(RefCell::new(None));
    let icon_for_poll = Rc::clone(&icon);
    let attempted = Rc::new(RefCell::new(false));
    let attempted_for_poll = Rc::clone(&attempted);
    let ready_for_poll = Rc::clone(&tray_ready);
    let light = Cell::new(light_bar());
    let ticks = Cell::new(0u32);
    let poll = Timer::default();
    poll.start(TimerMode::Repeated, Duration::from_millis(200), move || {
        if icon_for_poll.borrow().is_none() && !*attempted_for_poll.borrow() {
            *attempted_for_poll.borrow_mut() = true;
            match build(light.get()) {
                Ok(tray) => {
                    *icon_for_poll.borrow_mut() = Some(tray);
                    ready_for_poll.set(true);
                }
                Err(error) => {
                    eprintln!("claudex_native_ui: tray unavailable: {error}");
                    if let Some(app) = weak.upgrade() {
                        let _ = app.show();
                    }
                }
            }
        }
        ticks.set(ticks.get().wrapping_add(1));
        if ticks.get().is_multiple_of(10) && light.replace(light_bar()) != light.get() {
            if let (Some(tray), Ok(icon)) = (icon_for_poll.borrow().as_ref(), mark(light.get())) {
                let _ = tray.set_icon(Some(icon));
            }
        }
        #[cfg(target_os = "macos")]
        if crate::mac_notifications::take_reopen()
            && let Some(app) = weak.upgrade()
        {
            crate::present_window(&app);
        }
        while let Ok(event) = TrayIconEvent::receiver().try_recv() {
            // This receiver is process-global: an unrelated tray icon must
            // not restore Claudex, nor should a right-button double click.
            if !icon_for_poll
                .borrow()
                .as_ref()
                .is_some_and(|tray| tray.id() == event.id())
            {
                continue;
            }
            let open = matches!(
                event,
                TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                } | TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            );
            if open {
                if let Some(app) = weak.upgrade() {
                    crate::present_window(&app);
                }
            }
        }
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            match event.id().0.as_str() {
                "claudex.open" => {
                    if let Some(app) = weak.upgrade() {
                        crate::present_window(&app);
                    }
                }
                "claudex.quit" => {
                    // Exit through the event loop so the tray and notification
                    // sink drop their Shell icons instead of leaving ghosts.
                    crate::life_log::note("quit", "tray-menu");
                    if let Err(error) = slint::quit_event_loop() {
                        eprintln!("claudex_native_ui: quit failed: {error}");
                    }
                }
                _ => {}
            }
        }
    });
    Ok(Controller {
        _icon: icon,
        _poll: poll,
        ready: tray_ready,
        #[cfg(windows)]
        _owner: owner,
    })
}
