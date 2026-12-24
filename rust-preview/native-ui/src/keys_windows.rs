//! Typing into a window that is in front without holding the keyboard, as one
//! can be after it was shown again or its owner changed. Windows then sends
//! every key as a system key, as if Alt were down, and rings for each letter.
use std::ffi::c_void;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, HC_ACTION, MSG, PM_REMOVE, SetWindowsHookExW, WH_GETMESSAGE, WM_KEYDOWN,
    WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

#[link(name = "user32")]
unsafe extern "system" {
    fn GetActiveWindow() -> *mut c_void;
    fn GetFocus() -> *mut c_void;
    fn SetFocus(hwnd: *mut c_void) -> *mut c_void;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentThreadId() -> u32;
}

/// What an ordinary key would have come as; nothing for one that belongs to
/// Alt or F10, which are system keys in their own right.
fn ordinary(message: u32, key: usize, state: isize) -> Option<u32> {
    const ALT: usize = 0x12;
    const F10: usize = 0x79;
    if state & (1 << 29) != 0 || matches!(key, ALT | F10 | 0xa4 | 0xa5) {
        return None;
    }
    match message {
        WM_SYSKEYDOWN => Some(WM_KEYDOWN),
        WM_SYSKEYUP => Some(WM_KEYUP),
        _ => None,
    }
}

unsafe extern "system" fn taken(code: i32, removed: usize, message: isize) -> isize {
    if code == HC_ACTION as i32 && message != 0 {
        // SAFETY: the hook is given a message it may change, before the letter
        // is made of it.
        let message = unsafe { &mut *(message as *mut MSG) };
        if let Some(kind) = ordinary(message.message, message.wParam, message.lParam) {
            message.message = kind;
            if removed == PM_REMOVE as usize
                && unsafe { GetFocus().is_null() && GetActiveWindow() == message.hwnd }
            {
                unsafe { SetFocus(message.hwnd) };
            }
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, removed, message) }
}

/// For every window of the calling thread, for as long as it runs.
pub fn install() {
    // SAFETY: a hook of this very thread needs no module of its own.
    unsafe {
        SetWindowsHookExW(
            WH_GETMESSAGE,
            Some(taken),
            std::ptr::null_mut(),
            GetCurrentThreadId(),
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_keys_without_alt_become_ordinary() {
        assert_eq!(ordinary(WM_SYSKEYDOWN, 0x41, 1), Some(WM_KEYDOWN));
        assert_eq!(ordinary(WM_SYSKEYUP, 0x41, 1), Some(WM_KEYUP));
        assert_eq!(ordinary(WM_SYSKEYDOWN, 0x41, 1 << 29), None);
        assert_eq!(ordinary(WM_SYSKEYDOWN, 0x79, 1), None);
        assert_eq!(ordinary(WM_SYSKEYUP, 0x12, 1), None);
        assert_eq!(ordinary(WM_KEYDOWN, 0x41, 1), None);
    }
}
