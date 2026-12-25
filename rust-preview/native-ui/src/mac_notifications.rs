//! Native macOS notification bridge. Installation requests the user's permission;
//! successful `notify` means accepted for asynchronous scheduling, not delivered.
//! Call install once after the app event loop starts, from the packaged .app.

#[cfg(target_os = "macos")]
mod platform {
    use std::ffi::{CStr, CString, c_char};

    // The package also has a cdylib target: build-script rustc-link-lib alone
    // attaches to that library, while this module belongs to the binary.
    #[link(name = "claudex_mac_notifications", kind = "static")]
    #[link(name = "UserNotifications", kind = "framework")]
    #[link(name = "AppKit", kind = "framework")]
    unsafe extern "C" {
        fn claudex_notifications_install() -> *mut c_char;
        fn claudex_notifications_notify(
            id: *const c_char,
            title: *const c_char,
            body: *const c_char,
            question: bool,
            silent: bool,
        ) -> *mut c_char;
        fn claudex_notifications_poll_click() -> *mut c_char;
        fn claudex_notifications_blocked() -> i32;
        fn claudex_notifications_free(value: *mut c_char);
        fn claudex_present_window(view: *mut std::ffi::c_void) -> i32;
        fn claudex_float_window(view: *mut std::ffi::c_void, corner: f64);
        fn claudex_lay_under(view: *mut std::ffi::c_void, over: *mut std::ffi::c_void);
        fn claudex_scale_window(
            view: *mut std::ffi::c_void,
            scale: f64,
            x: f64,
            y: f64,
            alpha: f64,
        );
        fn claudex_pointer(x: *mut f64, y: *mut f64);
        fn claudex_chime();
        fn claudex_take_reopen() -> i32;
        fn claudex_shell_install(rgb: *const f64);
    }

    fn take(value: *mut c_char) -> Option<String> {
        if value.is_null() {
            return None;
        }
        let result = unsafe { CStr::from_ptr(value) }
            .to_string_lossy()
            .into_owned();
        unsafe { claudex_notifications_free(value) };
        Some(result)
    }

    pub fn install() -> Result<(), String> {
        take(unsafe { claudex_notifications_install() }).map_or(Ok(()), Err)
    }

    /// Call on the UI thread, after the Slint window exists.
    pub fn shell_install(dark: slint::Color, light: slint::Color) {
        let part = |v: u8| f64::from(v) / 255.0;
        let rgb = [dark, light].map(|c| [part(c.red()), part(c.green()), part(c.blue())]);
        // Read during the call only.
        unsafe { claudex_shell_install(rgb.as_flattened().as_ptr()) }
    }
    pub fn take_reopen() -> bool {
        unsafe { claudex_take_reopen() != 0 }
    }

    pub fn notify(
        id: &str,
        title: &str,
        body: &str,
        question: bool,
        silent: bool,
    ) -> Result<(), String> {
        if id.is_empty() {
            return Err("notification ID is empty".into());
        }
        let id = CString::new(id).map_err(|_| "notification ID contains NUL")?;
        let title = CString::new(title).map_err(|_| "notification title contains NUL")?;
        let body = CString::new(body).map_err(|_| "notification body contains NUL")?;
        take(unsafe {
            claudex_notifications_notify(
                id.as_ptr(),
                title.as_ptr(),
                body.as_ptr(),
                question,
                silent,
            )
        })
        .map_or(Ok(()), Err)
    }

    /// Whether macOS holds our notices back. Asks the system: not on the UI thread.
    pub fn blocked() -> bool {
        unsafe { claudex_notifications_blocked() != 0 }
    }

    pub fn poll_click() -> Option<String> {
        take(unsafe { claudex_notifications_poll_click() })
    }

    /// Raise the exact Slint window following an explicit user activation.
    /// `view` must be a live borrowed NSView on the main UI thread.
    pub unsafe fn present_window(view: *mut std::ffi::c_void) -> bool {
        unsafe { claudex_present_window(view) != 0 }
    }

    /// Follows the person to every desktop, with round corners if
    /// asked. Below zero it leaves the screen; at zero it stands square, without
    /// taking the keyboard.
    ///
    /// # Safety
    /// `view` is the live NSView of a window, and this is the UI thread.
    pub unsafe fn float_window(view: *mut std::ffi::c_void, corner: f64) {
        unsafe { claudex_float_window(view, corner) }
    }
    /// Lays a window right under another, or on top where that is null.
    ///
    /// # Safety
    /// Both are live NSViews of windows, or `over` null, and this is the UI thread.
    pub unsafe fn lay_under(view: *mut std::ffi::c_void, over: *mut std::ffi::c_void) {
        unsafe { claudex_lay_under(view, over) }
    }
    /// Draws a window at a part of its size, about a point given in pixels
    /// from its top left corner.
    /// # Safety
    /// `view` is the live NSView of a window, and this is the UI thread.
    pub unsafe fn scale_window(
        view: *mut std::ffi::c_void,
        scale: f32,
        tip: (f32, f32),
        alpha: f32,
    ) {
        let [scale, x, y, alpha] = [scale, tip.0, tip.1, alpha].map(f64::from);
        unsafe { claudex_scale_window(view, scale, x, y, alpha) }
    }
    /// The pointer, in points from the top left of the first screen.
    pub fn pointer() -> (f64, f64) {
        let (mut x, mut y) = (0., 0.);
        unsafe { claudex_pointer(&raw mut x, &raw mut y) };
        (x, y)
    }
    /// The sound of an answer, where no notification brings it.
    pub fn chime() {
        unsafe { claudex_chime() }
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    pub fn install() -> Result<(), String> {
        Err("macOS notifications unavailable on this platform".into())
    }
    pub fn notify(
        _id: &str,
        _title: &str,
        _body: &str,
        _question: bool,
        _silent: bool,
    ) -> Result<(), String> {
        Err("macOS notifications unavailable on this platform".into())
    }
    pub fn poll_click() -> Option<String> {
        None
    }
}

pub use platform::{blocked, install, notify, poll_click};

#[cfg(target_os = "macos")]
pub use platform::{
    chime, float_window, lay_under, pointer, present_window, scale_window, shell_install,
    take_reopen,
};
