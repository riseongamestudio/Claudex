//! One visible native tray owner per Windows login session.
//! Kernel handles are released on normal or abnormal process exit.

use std::ffi::c_void;
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateMutexW(attributes: *const c_void, initial_owner: i32, name: *const u16) -> HANDLE;
}

pub struct Owner(HANDLE);

impl Owner {
    pub fn acquire() -> Result<Self, String> {
        Self::acquire_named("Local\\Claudex.NativeUI.TrayOwner.v1")
    }

    fn acquire_named(name: &str) -> Result<Self, String> {
        let name: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
        if handle.is_null() {
            return Err(format!("Không tạo được tray owner: {}", unsafe {
                GetLastError()
            }));
        }
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            unsafe {
                CloseHandle(handle);
            }
            return Err("Claudex đã có một tray owner đang chạy".into());
        }
        Ok(Self(handle))
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_owner_is_rejected_until_the_first_drops() {
        let name = format!("Local\\Claudex.TrayRegression.{}", std::process::id());
        let first = Owner::acquire_named(&name).expect("first owner");
        assert!(Owner::acquire_named(&name).is_err());
        drop(first);
        let replacement = Owner::acquire_named(&name).expect("released owner");
        drop(replacement);
    }
}
