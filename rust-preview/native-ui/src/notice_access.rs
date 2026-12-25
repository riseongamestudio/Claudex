//! Says in Settings when the system itself keeps Claudex's notices back: the
//! switch there would otherwise promise something nobody ever sees.
use crate::App;
use slint::ComponentHandle;

const SETTINGS: &str = if cfg!(windows) {
    "ms-settings:notifications"
} else {
    "x-apple.systempreferences:com.apple.Notifications-Settings.extension?id=com.riseon.cockdex"
};

fn blocked() -> bool {
    #[cfg(windows)]
    {
        crate::native_notify::windows_sink::blocked()
    }
    #[cfg(target_os = "macos")]
    {
        crate::mac_notifications::blocked()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        false
    }
}

pub fn bind(app: &App) {
    let weak = app.as_weak();
    app.on_read_notice_access(move || {
        let weak = weak.clone();
        // The system may take a moment to answer.
        std::thread::spawn(move || {
            let blocked = blocked();
            let _ = weak.upgrade_in_event_loop(move |ui| ui.set_notices_blocked(blocked));
        });
    });
    app.on_open_notice_access(|| {
        crate::apk_client::open_app(SETTINGS);
    });
}
