//! Windowless Windows Media Foundation video/audio, decoded on a private MTA.
//! Build `video_windows.cpp` into `claudex_video_windows.lib` (C++17, /EHsc, /MD),
//! then link mfplat, mf, mfuuid, ole32, oleaut32, windowscodecs and msvcrt.
//! `open` starts loading paused; poll at ~30 Hz, including while paused for the
//! poster/seek frame. Controls enqueue without blocking Slint; native failures
//! are returned by the next poll. Supported codecs come from Windows Media
//! Foundation (no bundled WebM/Ogg codec). Drop/close signals native shutdown.

use std::path::Path;
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    /// Tightly packed, top-left RGBA8; longest edge at most 1280 pixels.
    pub rgba: Vec<u8>,
}

#[derive(Default)]
pub struct VideoUpdate {
    pub frame: Option<VideoFrame>,
    pub position: f64,
    pub duration: f64,
    pub playing: bool,
    pub ended: bool,
}

#[derive(Default)]
struct Shared {
    update: VideoUpdate,
    error: Option<String>,
}

enum Command {
    Control(i32, f64),
    Close,
}

pub struct VideoPlayer {
    commands: Option<mpsc::Sender<Command>>,
    shared: Arc<Mutex<Shared>>,
    // A potentially slow codec shutdown must not block the Slint UI thread.
    worker: Option<JoinHandle<()>>,
}

#[repr(C)]
#[derive(Default)]
struct NativePoll {
    rgba: *const u8,
    width: u32,
    height: u32,
    position: f64,
    duration: f64,
    playing: i32,
    ended: i32,
}

#[link(name = "claudex_video_windows", kind = "static")]
unsafe extern "C" {
    fn claudex_video_open(path: *const u16, engine: *mut *mut std::ffi::c_void) -> i32;
    fn claudex_video_poll(engine: *mut std::ffi::c_void, update: *mut NativePoll) -> i32;
    fn claudex_video_command(engine: *mut std::ffi::c_void, command: i32, value: f64) -> i32;
    fn claudex_video_close(engine: *mut std::ffi::c_void);
}

fn checked(result: i32, operation: &str) -> Result<(), String> {
    if result < 0 {
        Err(format!(
            "Windows video {operation}: HRESULT 0x{:08X}",
            result as u32
        ))
    } else {
        Ok(())
    }
}

impl VideoPlayer {
    pub fn open(path: &Path) -> Result<Self, String> {
        use std::os::windows::ffi::OsStrExt;
        // Only a local regular file. The caller retains catalog authorization;
        // MediaEngine must never receive remote URLs or UNC network resources.
        let path = path.canonicalize().map_err(|error| error.to_string())?;
        if !path.is_file() || path.to_string_lossy().starts_with(r"\\?\UNC\") {
            return Err("Video phải là tệp cục bộ".into());
        }
        let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        if wide.contains(&0) {
            return Err("Đường dẫn video không hợp lệ".into());
        }
        // Media Engine expects a DOS path rather than the canonical extended prefix.
        if wide.starts_with(&[92, 92, 63, 92]) {
            wide.drain(..4);
        }
        wide.push(0);
        let (commands, receiver) = mpsc::channel();
        let shared = Arc::new(Mutex::new(Shared::default()));
        let worker_shared = Arc::clone(&shared);
        let worker = std::thread::Builder::new()
            .name("claudex-video-windows".into())
            .spawn(move || {
                let mut native = std::ptr::null_mut();
                // The native object and all COM calls stay on this one MTA thread.
                let opened = checked(
                    unsafe { claudex_video_open(wide.as_ptr(), &mut native) },
                    "open",
                );
                if let Err(error) = opened {
                    if let Ok(mut shared) = worker_shared.lock() {
                        shared.error = Some(error);
                    }
                    if !native.is_null() {
                        unsafe { claudex_video_close(native) };
                    }
                    return;
                }
                loop {
                    match receiver.recv_timeout(Duration::from_millis(33)) {
                        Ok(Command::Close) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Ok(Command::Control(command, value)) => {
                            if let Err(error) = checked(
                                unsafe { claudex_video_command(native, command, value) },
                                "control",
                            ) {
                                if let Ok(mut shared) = worker_shared.lock() {
                                    shared.error = Some(error);
                                }
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                    let mut update = NativePoll::default();
                    let result =
                        checked(unsafe { claudex_video_poll(native, &mut update) }, "decode");
                    let Ok(mut shared) = worker_shared.lock() else {
                        break;
                    };
                    if let Err(error) = result {
                        shared.error = Some(error);
                        break;
                    }
                    shared.update.position = update.position;
                    shared.update.duration = update.duration;
                    shared.update.playing = update.playing != 0;
                    shared.update.ended = update.ended != 0;
                    if !update.rgba.is_null()
                        && update.width > 0
                        && update.height > 0
                        && update.width <= 1280
                        && update.height <= 1280
                    {
                        let length = update.width as usize * update.height as usize * 4;
                        let rgba =
                            unsafe { std::slice::from_raw_parts(update.rgba, length) }.to_vec();
                        shared.update.frame = Some(VideoFrame {
                            width: update.width,
                            height: update.height,
                            rgba,
                        });
                    }
                }
                unsafe { claudex_video_close(native) };
            })
            .map_err(|error| error.to_string())?;
        Ok(Self {
            commands: Some(commands),
            shared,
            worker: Some(worker),
        })
    }

    pub fn poll(&mut self) -> Result<VideoUpdate, String> {
        if self.commands.is_none() {
            return Err("Video đã đóng".into());
        }
        let mut shared = self
            .shared
            .lock()
            .map_err(|_| "Windows video: mất trạng thái")?;
        if let Some(error) = &shared.error {
            return Err(error.clone());
        }
        Ok(VideoUpdate {
            frame: shared.update.frame.take(),
            position: shared.update.position,
            duration: shared.update.duration,
            playing: shared.update.playing,
            ended: shared.update.ended,
        })
    }

    fn command(&self, command: i32, value: f64) -> Result<(), String> {
        self.commands
            .as_ref()
            .ok_or("Video đã đóng")?
            .send(Command::Control(command, value))
            .map_err(|_| "Windows video: bộ phát đã dừng".into())
    }
    pub fn play(&self) -> Result<(), String> {
        self.command(1, 0.0)
    }
    pub fn pause(&self) -> Result<(), String> {
        self.command(2, 0.0)
    }
    pub fn seek(&self, seconds: f64) -> Result<(), String> {
        if !seconds.is_finite() || seconds < 0.0 {
            return Err("Vị trí video không hợp lệ".into());
        }
        self.command(3, seconds)
    }
    pub fn set_volume(&self, volume: f64) -> Result<(), String> {
        if !volume.is_finite() || !(0.0..=1.0).contains(&volume) {
            return Err("Âm lượng không hợp lệ".into());
        }
        self.command(4, volume)
    }
    pub fn close(&mut self) {
        if let Some(commands) = self.commands.take() {
            let _ = commands.send(Command::Close);
        }
        self.worker.take();
        if let Ok(mut shared) = self.shared.lock() {
            shared.update = VideoUpdate::default();
        }
    }
}

impl Drop for VideoPlayer {
    fn drop(&mut self) {
        self.close();
    }
}
