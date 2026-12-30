//! OpenGL can break on a running PC so that everything reports success and
//! the windows stay blank. Before the first window opens, paint a tiny one far
//! off the screens and look whether the colour arrived; if it did not, the
//! software renderer draws the app. It costs more while scrolling, so it is
//! only the way out.
use std::{ffi::c_void, ptr::null, time::Duration};
use windows_sys::Win32::{
    Graphics::{
        Gdi::{
            CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetPixel,
            HDC, ReleaseDC, SelectObject,
        },
        OpenGL::{
            ChoosePixelFormat, GL_COLOR_BUFFER_BIT, GL_RGBA, GL_UNSIGNED_BYTE, PFD_DOUBLEBUFFER,
            PFD_DRAW_TO_WINDOW, PFD_SUPPORT_OPENGL, PIXELFORMATDESCRIPTOR, SetPixelFormat,
            SwapBuffers, glClear, glClearColor, glFinish, glReadPixels, wglCreateContext,
            wglDeleteContext, wglMakeCurrent,
        },
    },
    UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP, WS_VISIBLE,
    },
};

#[link(name = "user32")]
unsafe extern "system" {
    fn PrintWindow(window: *mut c_void, dc: HDC, flags: u32) -> i32;
}

const SIDE: i32 = 16;
const RED: u32 = 0x0000ff;
const WHOLE_CONTENT: u32 = 2;

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Works,
    /// Drawn, swapped, and never shown.
    Lost,
    /// No usable OpenGL to test; Slint has its own way of handling that.
    Unknown,
}

/// What the window shows at its centre, as Windows itself sees it.
unsafe fn shown(window: *mut c_void, dc: HDC) -> u32 {
    unsafe {
        let copy = CreateCompatibleDC(dc);
        let bitmap = CreateCompatibleBitmap(dc, SIDE, SIDE);
        let old = SelectObject(copy, bitmap);
        PrintWindow(window, copy, WHOLE_CONTENT);
        let pixel = GetPixel(copy, SIDE / 2, SIDE / 2);
        SelectObject(copy, old);
        DeleteObject(bitmap);
        DeleteDC(copy);
        pixel
    }
}

unsafe fn paint(window: *mut c_void, dc: HDC) -> Outcome {
    unsafe {
        let mut drawn = false;
        // A working PC passes at the first or second look.
        for _ in 0..25 {
            let mut message: MSG = std::mem::zeroed();
            while PeekMessageW(&mut message, window, 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&message);
            }
            glClearColor(1.0, 0.0, 0.0, 1.0);
            glClear(GL_COLOR_BUFFER_BIT);
            let mut pixel = [0u8; 4];
            glReadPixels(
                SIDE / 2,
                SIDE / 2,
                1,
                1,
                GL_RGBA,
                GL_UNSIGNED_BYTE,
                pixel.as_mut_ptr().cast(),
            );
            drawn |= pixel[0] == 255 && pixel[1] == 0;
            SwapBuffers(dc);
            glFinish();
            std::thread::sleep(Duration::from_millis(16));
            if shown(window, dc) == RED {
                return Outcome::Works;
            }
        }
        if drawn {
            Outcome::Lost
        } else {
            Outcome::Unknown
        }
    }
}

// Cache only a failed pixel check. A successful check must never be
// assumed on a later launch: that can leave the entire window blank.
pub fn for_launch(root: &std::path::Path) -> Outcome {
    let marker = root.join("opengl-fallback.until");
    if marker.symlink_metadata().is_ok_and(|m| {
        m.is_file()
            && m.modified()
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age < Duration::from_secs(3600))
    }) {
        return Outcome::Lost;
    }
    let outcome = run();
    if outcome == Outcome::Lost && !marker.is_symlink() {
        let _ = std::fs::write(marker, b"software");
    }
    outcome
}

pub fn run() -> Outcome {
    let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
    unsafe {
        let window = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            class.as_ptr(),
            null(),
            WS_POPUP | WS_VISIBLE,
            -9000,
            100,
            SIDE,
            SIDE,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            null(),
        );
        if window.is_null() {
            return Outcome::Unknown;
        }
        let dc = GetDC(window);
        let mut format: PIXELFORMATDESCRIPTOR = std::mem::zeroed();
        format.nSize = size_of::<PIXELFORMATDESCRIPTOR>() as u16;
        format.nVersion = 1;
        format.dwFlags = PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER;
        format.cColorBits = 32;
        let chosen = ChoosePixelFormat(dc, &format);
        let mut outcome = Outcome::Unknown;
        if chosen != 0 && SetPixelFormat(dc, chosen, &format) != 0 {
            let context = wglCreateContext(dc);
            if !context.is_null() {
                if wglMakeCurrent(dc, context) != 0 {
                    outcome = paint(window, dc);
                    wglMakeCurrent(std::ptr::null_mut(), std::ptr::null_mut());
                }
                wglDeleteContext(context);
            }
        }
        ReleaseDC(window, dc);
        DestroyWindow(window);
        outcome
    }
}

#[cfg(test)]
mod tests {
    /// Shows what this PC does: `cargo test gl_check -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn this_pc() {
        let start = std::time::Instant::now();
        println!("{:?} in {:?}", super::run(), start.elapsed());
    }
}
