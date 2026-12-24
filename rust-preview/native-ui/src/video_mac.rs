//! AVFoundation video/audio playback for the native Slint attachment viewer.
//!
//! Call on the macOS main thread and poll from a Slint timer (about 30 Hz).
//! Opening does not autoplay. `poll` also delivers the asynchronously decoded
//! poster while paused; no NSView, browser, subprocess, or WebView is created.
//! Frames are straight RGBA8, tightly packed, top row first, display-oriented,
//! with the longest edge at most 1280 pixels. A missing frame means keep the
//! previous image. Loading is represented by duration 0 and no frame.
//!
//! Build `video_mac.m` with clang -fobjc-arc -fblocks, archive it as
//! libclaudex_video_mac.a, and add OUT_DIR to rustc-link-search. Frameworks and
//! the archive are linked here as well because this crate has a separate bin.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::marker::PhantomData;
use std::path::Path;
use std::ptr::NonNull;
use std::rc::Rc;

#[derive(Debug)]
pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Debug)]
pub struct VideoUpdate {
    pub frame: Option<VideoFrame>,
    pub position: f64,
    pub duration: f64,
    pub playing: bool,
    pub ended: bool,
}

#[repr(C)]
#[derive(Default)]
struct NativeUpdate {
    pixels: *mut u8,
    length: usize,
    width: u32,
    height: u32,
    position: f64,
    duration: f64,
    playing: c_int,
    ended: c_int,
}

#[link(name = "claudex_video_mac", kind = "static")]
#[link(name = "AVFoundation", kind = "framework")]
#[link(name = "Foundation", kind = "framework")]
#[link(name = "CoreMedia", kind = "framework")]
#[link(name = "CoreVideo", kind = "framework")]
#[link(name = "CoreImage", kind = "framework")]
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn claudex_video_mac_open(path: *const c_char, error: *mut *mut c_char) -> *mut c_void;
    fn claudex_video_mac_poll(
        player: *mut c_void,
        update: *mut NativeUpdate,
        error: *mut *mut c_char,
    ) -> c_int;
    fn claudex_video_mac_play(player: *mut c_void, error: *mut *mut c_char) -> c_int;
    fn claudex_video_mac_pause(player: *mut c_void, error: *mut *mut c_char) -> c_int;
    fn claudex_video_mac_seek(player: *mut c_void, seconds: f64, error: *mut *mut c_char) -> c_int;
    fn claudex_video_mac_volume(player: *mut c_void, volume: f64, error: *mut *mut c_char)
    -> c_int;
    fn claudex_video_mac_close(player: *mut c_void);
    fn claudex_video_mac_free(allocation: *mut c_void);
}

/// Main-thread-owned native player. `close` is idempotent and Drop closes too.
pub struct VideoPlayer {
    handle: Option<NonNull<c_void>>,
    _main_thread: PhantomData<Rc<()>>,
}

fn take_error(error: *mut c_char, fallback: &str) -> String {
    if error.is_null() {
        return fallback.to_owned();
    }
    let message = unsafe { CStr::from_ptr(error) }
        .to_string_lossy()
        .into_owned();
    unsafe { claudex_video_mac_free(error.cast()) };
    message
}

impl VideoPlayer {
    pub fn open(path: &Path) -> Result<Self, String> {
        if !path.is_absolute() || !path.is_file() {
            return Err("Video path must be an existing absolute local file".into());
        }
        let path = path.to_str().ok_or("Video path is not valid UTF-8")?;
        let path = CString::new(path).map_err(|_| "Video path contains NUL")?;
        let mut error = std::ptr::null_mut();
        let handle = unsafe { claudex_video_mac_open(path.as_ptr(), &mut error) };
        let handle = NonNull::new(handle)
            .ok_or_else(|| take_error(error, "AVFoundation could not open video"))?;
        Ok(Self {
            handle: Some(handle),
            _main_thread: PhantomData,
        })
    }

    fn handle(&self) -> Result<*mut c_void, String> {
        self.handle
            .map(NonNull::as_ptr)
            .ok_or_else(|| "Video player is closed".into())
    }

    pub fn poll(&mut self) -> Result<VideoUpdate, String> {
        let mut native = NativeUpdate::default();
        let mut error = std::ptr::null_mut();
        let status = unsafe { claudex_video_mac_poll(self.handle()?, &mut native, &mut error) };
        if status == 0 {
            return Err(take_error(error, "AVFoundation video decode failed"));
        }
        let frame = if native.pixels.is_null() {
            None
        } else {
            let expected = (native.width as usize)
                .checked_mul(native.height as usize)
                .and_then(|value| value.checked_mul(4));
            let valid = native.width > 0
                && native.height > 0
                && native.width <= 1280
                && native.height <= 1280
                && expected == Some(native.length);
            // Always return the native allocation, including a malformed frame.
            let rgba = if valid {
                unsafe { std::slice::from_raw_parts(native.pixels, native.length) }.to_vec()
            } else {
                Vec::new()
            };
            unsafe { claudex_video_mac_free(native.pixels.cast()) };
            if !valid {
                return Err("AVFoundation returned an invalid RGBA frame".into());
            }
            Some(VideoFrame {
                width: native.width,
                height: native.height,
                rgba,
            })
        };
        Ok(VideoUpdate {
            frame,
            position: native.position,
            duration: native.duration,
            playing: native.playing != 0,
            ended: native.ended != 0,
        })
    }

    pub fn play(&mut self) -> Result<(), String> {
        let mut error = std::ptr::null_mut();
        if unsafe { claudex_video_mac_play(self.handle()?, &mut error) } != 0 {
            Ok(())
        } else {
            Err(take_error(error, "AVFoundation play failed"))
        }
    }

    pub fn pause(&mut self) -> Result<(), String> {
        let mut error = std::ptr::null_mut();
        if unsafe { claudex_video_mac_pause(self.handle()?, &mut error) } != 0 {
            Ok(())
        } else {
            Err(take_error(error, "AVFoundation pause failed"))
        }
    }

    pub fn seek(&mut self, seconds: f64) -> Result<(), String> {
        if !seconds.is_finite() || seconds < 0.0 {
            return Err("Video seek must be a finite nonnegative time".into());
        }
        let mut error = std::ptr::null_mut();
        if unsafe { claudex_video_mac_seek(self.handle()?, seconds, &mut error) } != 0 {
            Ok(())
        } else {
            Err(take_error(error, "AVFoundation seek failed"))
        }
    }

    pub fn set_volume(&mut self, volume: f64) -> Result<(), String> {
        if !volume.is_finite() || !(0.0..=1.0).contains(&volume) {
            return Err("Video volume must be between 0 and 1".into());
        }
        let mut error = std::ptr::null_mut();
        if unsafe { claudex_video_mac_volume(self.handle()?, volume, &mut error) } != 0 {
            Ok(())
        } else {
            Err(take_error(error, "AVFoundation volume change failed"))
        }
    }

    pub fn close(&mut self) {
        if let Some(handle) = self.handle.take() {
            unsafe { claudex_video_mac_close(handle.as_ptr()) };
        }
    }
}

impl Drop for VideoPlayer {
    fn drop(&mut self) {
        self.close();
    }
}
