//! Read a clipboard image only in response to an explicit composer paste.
//! No clipboard observation, mutation, focus change, or background polling.
use std::{
    ffi::{CStr, c_char},
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

const MAX_BYTES: usize = 256 * 1024 * 1024;

unsafe extern "C" {
    // 1 = image, 0 = no supported image (normal text paste may continue),
    // -1 = error. Both allocated outputs use the bridge's existing free API.
    fn claudex_clipboard_files() -> *mut std::ffi::c_char;
    fn claudex_clipboard_image_png(
        bytes: *mut *mut u8,
        length: *mut usize,
        error: *mut *mut c_char,
    ) -> i32;
    fn claudex_notifications_free(value: *mut c_char);
}

struct NativeBuffer(*mut u8);
impl Drop for NativeBuffer {
    fn drop(&mut self) {
        // SAFETY: the bridge returns malloc-owned buffers, or NULL.
        unsafe { claudex_notifications_free(self.0.cast()) };
    }
}

/// Save one explicitly pasted PNG/TIFF image in the host/thread draft directory.
/// Call on the macOS UI thread. `None` lets the normal text paste proceed.
/// The caller owns attachment cleanup and must never invoke this on a timer,
/// clipboard-change notification, or focus change.
pub fn paste_image(directory: &Path) -> Result<Option<PathBuf>, String> {
    let mut bytes = std::ptr::null_mut();
    let mut length = 0usize;
    let mut error = std::ptr::null_mut();
    // SAFETY: outputs are valid for the call; all returned allocations are
    // immediately guarded and stay alive through the bounded file write.
    let status = unsafe { claudex_clipboard_image_png(&mut bytes, &mut length, &mut error) };
    let bytes = NativeBuffer(bytes);
    let error = NativeBuffer(error.cast());
    if status < 0 {
        return Err(if error.0.is_null() {
            "Không đọc được ảnh trong clipboard".into()
        } else {
            // SAFETY: error is a NUL-terminated strdup-owned bridge string.
            unsafe { CStr::from_ptr(error.0.cast()) }
                .to_string_lossy()
                .into_owned()
        });
    }
    if status == 0 {
        return Ok(None);
    }
    if status != 1 || bytes.0.is_null() || length == 0 || length > MAX_BYTES {
        return Err("Dữ liệu ảnh dán rỗng hoặc vượt giới hạn 256 MiB".into());
    }
    // Native code has already checked dimensions before decode and produced
    // a bounded PNG. No clipboard reference escapes the native call.
    let png = unsafe { std::slice::from_raw_parts(bytes.0, length) };
    save_png(directory, png).map(Some)
}

/// The files and folders that were copied, if it was those.
pub fn copied_files() -> Vec<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    // SAFETY: a NUL-terminated string of ours to free, or null.
    let list = NativeBuffer(unsafe { claudex_clipboard_files() }.cast());
    if list.0.is_null() {
        return vec![];
    }
    let list = unsafe { CStr::from_ptr(list.0.cast()) }.to_bytes();
    list.split(|byte| *byte == b'\n')
        .filter(|path| !path.is_empty())
        .map(|path| PathBuf::from(std::ffi::OsStr::from_bytes(path)))
        .collect()
}

fn save_png(directory: &Path, png: &[u8]) -> Result<PathBuf, String> {
    std::fs::create_dir_all(directory).map_err(|e| e.to_string())?;
    let path = directory.join(format!("codex-clipboard-{}.png", uuid::Uuid::new_v4()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .map_err(|e| format!("Không tạo được tệp ảnh dán: {e}"))?;
    if let Err(error) = file.write_all(png).and_then(|()| file.sync_all()) {
        // Only remove this invocation's successfully created private UUID file.
        drop(file);
        let _ = std::fs::remove_file(&path);
        return Err(format!("Không lưu được ảnh dán: {error}"));
    }
    Ok(path)
}
