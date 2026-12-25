//! Unpackaged WinRT notifications. The shell sees a one-use random handle,
//! never a chat id. Each activation wakes the existing process only.
use super::{CLICK_TTL, NotificationRequest};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, Sender},
};
use std::thread;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};

static SINK_OWNED: AtomicBool = AtomicBool::new(false);

#[link(name = "windowsapp")]
#[link(name = "advapi32")]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn WaitForSingleObject(h: HANDLE, milliseconds: u32) -> u32;
}
#[link(name = "claudex_toast", kind = "static")]
unsafe extern "C" {
    fn claudex_toast_show(
        title: *const u16,
        body: *const u16,
        key: *const u16,
        handle: *mut HANDLE,
    ) -> i32;
    fn claudex_toast_click(uri: *const u16) -> i32;
    fn claudex_toast_blocked() -> i32;
}

/// Whether Windows holds our notices back. Only on a thread of its own.
pub fn blocked() -> bool {
    unsafe { claudex_toast_blocked() != 0 }
}

fn wide(text: &str) -> Vec<u16> {
    text.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t' | '\r'))
        .collect::<String>()
        .encode_utf16()
        .chain([0])
        .collect()
}
fn valid_uri(uri: &str) -> bool {
    uri.strip_prefix("claudex-native://notice/")
        .is_some_and(|token| {
            token.len() == 32
                && token
                    .bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        })
}
pub fn dispatch_activation() -> bool {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new("--native-notice")) {
        return false;
    }
    if let Some(raw) = args.next()
        && args.next().is_none()
        && let Some(uri) = raw.to_str()
        && valid_uri(uri)
    {
        unsafe {
            claudex_toast_click(wide(uri).as_ptr());
        }
    }
    true
}

#[cfg(not(test))]
fn status(stage: &str, hr: i32) {
    let Some(base) = std::env::var_os("LOCALAPPDATA") else {
        return;
    };
    let root = std::path::PathBuf::from(base).join("Claudex");
    let state = serde_json::json!({"pid":std::process::id(),"stage":stage,"hresult":hr,"epoch_ms":std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0,|d|d.as_millis())});
    let temp = root.join("native-notification-status.tmp");
    if std::fs::write(&temp, state.to_string()).is_ok() {
        let _ = std::fs::rename(temp, root.join("native-notification-status.json"));
    }
}
#[cfg(test)]
fn status(_: &str, _: i32) {}

struct Ticket {
    signal: HANDLE,
    token: String,
    created: Instant,
}
impl Drop for Ticket {
    fn drop(&mut self) {
        if !self.signal.is_null() {
            unsafe {
                CloseHandle(self.signal);
            }
        }
    }
}
impl Ticket {
    fn submit(request: NotificationRequest) -> Option<Self> {
        let mut signal = std::ptr::null_mut();
        let hr = unsafe {
            claudex_toast_show(
                wide(&request.title).as_ptr(),
                wide(&request.body).as_ptr(),
                wide(&request.token).as_ptr(),
                &mut signal,
            )
        };
        if hr != 0 || signal.is_null() {
            status(
                if hr == 1 {
                    "disabled_by_windows"
                } else {
                    "toast_failed"
                },
                hr,
            );
            return None;
        }
        status("toast_accepted", hr);
        Some(Self {
            signal,
            token: request.token,
            created: Instant::now(),
        })
    }
    fn poll(&self, clicks: &Sender<String>) -> bool {
        if self.created.elapsed() >= CLICK_TTL {
            return false;
        }
        match unsafe { WaitForSingleObject(self.signal, 0) } {
            0 => {
                let _ = clicks.send(self.token.clone());
                status("clicked", 0);
                false
            }
            258 => true,
            _ => false,
        }
    }
}
pub struct WindowsNotificationSink {
    commands: Option<Sender<NotificationRequest>>,
    clicks: Receiver<String>,
    worker: Option<thread::JoinHandle<()>>,
}
impl WindowsNotificationSink {
    pub fn new() -> Result<Self, String> {
        if SINK_OWNED.swap(true, Ordering::AcqRel) {
            return Err("Windows notification sink already installed".into());
        }
        let (commands, rx) = mpsc::channel();
        let (tx, clicks) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("claudex-toast".into())
            .spawn(move || {
                let mut tickets = Vec::<Ticket>::new();
                status("sink_ready", 0);
                loop {
                    let message = if tickets.is_empty() {
                        match rx.recv() {
                            Ok(r) => Some(r),
                            Err(_) => break,
                        }
                    } else {
                        match rx.recv_timeout(Duration::from_millis(120)) {
                            Ok(r) => Some(r),
                            Err(mpsc::RecvTimeoutError::Timeout) => None,
                            Err(_) => break,
                        }
                    };
                    if let Some(request) = message
                        && let Some(ticket) = Ticket::submit(request)
                    {
                        tickets.push(ticket);
                    }
                    tickets.retain(|ticket| ticket.poll(&tx));
                }
            })
            .map_err(|err| {
                SINK_OWNED.store(false, Ordering::Release);
                err.to_string()
            })?;
        Ok(Self {
            commands: Some(commands),
            clicks,
            worker: Some(worker),
        })
    }
    pub fn show(&self, request: NotificationRequest) -> Result<(), String> {
        self.commands
            .as_ref()
            .unwrap()
            .send(request)
            .map_err(|_| "Windows notification worker stopped".into())
    }
    pub fn poll_click(&self) -> Option<String> {
        self.clicks.try_recv().ok()
    }
}
impl Drop for WindowsNotificationSink {
    fn drop(&mut self) {
        self.commands.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        SINK_OWNED.store(false, Ordering::Release);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn activation_accepts_only_one_opaque_handle() {
        let key = uuid::Uuid::new_v4().simple().to_string();
        let url = format!("claudex-native://notice/{key}");
        assert!(valid_uri(&url));
        for bad in [
            "".to_string(),
            key.clone(),
            format!("{url}?q=1"),
            format!("{url}/"),
            url.to_uppercase(),
            url.replace("notice", "thread"),
        ] {
            assert!(!valid_uri(&bad));
        }
    }
    #[test]
    fn only_one_owner_at_a_time() {
        let first = WindowsNotificationSink::new().unwrap();
        assert!(WindowsNotificationSink::new().is_err());
        drop(first);
        drop(WindowsNotificationSink::new().unwrap());
    }
    #[test]
    fn activations_route_once_and_never_select_a_replacement() {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn CreateEventW(
                sa: *const std::ffi::c_void,
                manual: i32,
                initial: i32,
                name: *const u16,
            ) -> HANDLE;
        }
        let make = || {
            let token = uuid::Uuid::new_v4().simple().to_string();
            let signal = unsafe {
                CreateEventW(
                    std::ptr::null(),
                    0,
                    0,
                    wide(&format!("Local\\Claudex.Native.Notice.{token}")).as_ptr(),
                )
            };
            assert!(!signal.is_null());
            Ticket {
                signal,
                token,
                created: Instant::now(),
            }
        };
        let a = make();
        let b = make();
        let (tx, rx) = mpsc::channel();
        let url = wide(&format!("claudex-native://notice/{}", b.token));
        assert_eq!(unsafe { claudex_toast_click(url.as_ptr()) }, 1);
        assert!(a.poll(&tx));
        assert!(!b.poll(&tx));
        assert_eq!(rx.try_recv().unwrap(), b.token);
        drop(b);
        assert_eq!(unsafe { claudex_toast_click(url.as_ptr()) }, 0);
        assert!(a.poll(&tx));
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn expiry_does_not_invoke_a_chat() {
        let (tx, rx) = mpsc::channel();
        let ticket = Ticket {
            signal: std::ptr::null_mut(),
            token: "unused".into(),
            created: Instant::now() - CLICK_TTL,
        };
        assert!(!ticket.poll(&tx));
        assert!(rx.try_recv().is_err());
        drop(ticket);
    }
}
