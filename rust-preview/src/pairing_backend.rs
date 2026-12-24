//! Opt-in LAN listener. Intent is nonsecret; the pairing key lives only in the OS vault.
use cockdex_sync::Credential;
use serde::{Deserialize, Serialize};
use std::{
    net::{Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

type Res<T> = Result<T, String>;
const DEFAULT_PORT: u16 = 48192;
const VAULT_SERVICE: &str = "Cockdex.RustPreview.Pairing";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interface {
    pub name: String,
    pub ip: Ipv4Addr,
}
impl Interface {
    pub fn label(&self) -> String {
        format!("{} · {}", self.name, self.ip)
    }
    pub fn value(&self) -> String {
        format!("{}|{}", self.name, self.ip)
    }
}
pub fn private(ip: Ipv4Addr) -> bool {
    ip.is_private() && !ip.is_unspecified()
}
fn interfaces() -> Res<Vec<Interface>> {
    let mut result: Vec<_> = if_addrs::get_if_addrs()
        .map_err(|_| "Không đọc được địa chỉ mạng riêng".to_string())?
        .into_iter()
        .filter_map(|i| match i.ip() {
            std::net::IpAddr::V4(ip) if private(ip) => Some(Interface { name: i.name, ip }),
            _ => None,
        })
        .collect();
    result.sort_by(|a, b| (&a.name, a.ip).cmp(&(&b.name, b.ip)));
    result.dedup();
    Ok(result)
}

#[derive(Clone, Serialize, Deserialize)]
struct Intent {
    version: u8,
    enabled: bool,
    interface: String,
    ip: Ipv4Addr,
    port: u16,
    generation: String,
    has_key: bool,
    #[serde(default)]
    remote: bool,
}
impl Intent {
    fn new(interface: &Interface) -> Self {
        Self {
            version: 1,
            enabled: false,
            interface: interface.name.clone(),
            ip: interface.ip,
            port: DEFAULT_PORT,
            generation: uuid::Uuid::new_v4().to_string(),
            has_key: false,
            remote: false,
        }
    }
    fn validate(&self) -> Res<()> {
        if self.version != 1
            || !private(self.ip)
            || self.interface.is_empty()
            || self.port < 1024
            || (self.enabled && !self.has_key)
            || uuid::Uuid::parse_str(&self.generation).is_err()
        {
            return Err("Cài đặt kết nối không hợp lệ; chưa mở chia sẻ".into());
        }
        Ok(())
    }
}
fn resolve(intent: &Intent, list: &[Interface]) -> Option<Ipv4Addr> {
    list.iter()
        .find(|i| i.name == intent.interface && i.ip == intent.ip)
        .or_else(|| list.iter().find(|i| i.name == intent.interface))
        .filter(|i| private(i.ip))
        .map(|i| i.ip)
}
fn revoked(intent: &Intent) -> Intent {
    let mut next = intent.clone();
    next.enabled = false;
    next.remote = false;
    next.has_key = false;
    next.generation = uuid::Uuid::new_v4().to_string();
    next
}
fn settings_path() -> Res<PathBuf> {
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(target_os = "macos")]
    let base =
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"));
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let base: Option<PathBuf> = None;
    base.map(|b| b.join("Cockdex/RustPreview/pairing.json"))
        .ok_or_else(|| "Chia sẻ chỉ hỗ trợ kho khóa Windows hoặc macOS".into())
}
fn load(path: &Path) -> Res<Option<Intent>> {
    let bytes = match std::fs::read(path) {
        Ok(v) => v,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("Không đọc được lựa chọn chia sẻ đã lưu".into()),
    };
    let intent: Intent = serde_json::from_slice(&bytes)
        .map_err(|_| "Lựa chọn chia sẻ đã lưu bị lỗi; chưa mở chia sẻ".to_string())?;
    intent.validate()?;
    Ok(Some(intent))
}
fn save(path: &Path, intent: &Intent) -> Res<()> {
    intent.validate()?;
    let parent = path.parent().ok_or("Không có thư mục cài đặt")?;
    std::fs::create_dir_all(parent).map_err(|_| "Không lưu được lựa chọn chia sẻ".to_string())?;
    // Named temp is unique and contains no credential; never leave a partially written intent.
    let temp = parent.join(format!("pairing-{}.tmp", uuid::Uuid::new_v4()));
    use std::io::Write;
    let result = (|| {
        let mut file = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temp)
            .map_err(|_| "Không lưu được lựa chọn chia sẻ".to_string())?;
        file.write_all(&serde_json::to_vec(intent).map_err(|_| "Không mã hóa được cài đặt")?)
            .and_then(|_| file.sync_all())
            .map_err(|_| "Không lưu được lựa chọn chia sẻ".to_string())?;
        replace(&temp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}
#[cfg(target_os = "windows")]
fn replace(temp: &Path, path: &Path) -> Res<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
    }
    let from: Vec<u16> = temp.as_os_str().encode_wide().chain(Some(0)).collect();
    let to: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // Replace existing + write through, without deleting the prior safe intent first.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 1 | 8) } == 0 {
        Err("Không lưu được lựa chọn chia sẻ".into())
    } else {
        Ok(())
    }
}
#[cfg(not(target_os = "windows"))]
fn replace(temp: &Path, path: &Path) -> Res<()> {
    std::fs::rename(temp, path).map_err(|_| "Không lưu được lựa chọn chia sẻ".into())
}

trait Vault {
    fn read(&self, generation: &str) -> Res<Credential>;
    fn create(&self, generation: &str) -> Res<Credential>;
    fn delete(&self, generation: &str) -> Res<()>;
}
fn restore_key(intent: Option<&Intent>, vault: &impl Vault) -> Res<Option<Credential>> {
    intent
        .filter(|i| i.enabled)
        .map(|i| vault.read(&i.generation))
        .transpose()
}
struct NativeVault;
impl NativeVault {
    fn entry(generation: &str) -> Res<keyring::Entry> {
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        {
            keyring::Entry::new(VAULT_SERVICE, generation)
                .map_err(|_| "Không mở được kho khóa của hệ điều hành".into())
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            let _ = generation;
            Err("Cần kho khóa Windows hoặc macOS".into())
        }
    }
}
impl Vault for NativeVault {
    fn read(&self, generation: &str) -> Res<Credential> {
        let code = Self::entry(generation)?
            .get_password()
            .map_err(|_| "Không đọc được khóa đã lưu; chia sẻ vẫn tắt".to_string())?;
        Credential::parse(&code).map_err(|_| "Khóa đã lưu không hợp lệ; chia sẻ vẫn tắt".into())
    }
    fn create(&self, generation: &str) -> Res<Credential> {
        let credential = Credential::new().map_err(str::to_string)?;
        let entry = Self::entry(generation)?;
        entry
            .set_password(&credential.code())
            .map_err(|_| "Không lưu được khóa an toàn; chưa mở chia sẻ".to_string())?;
        // Readback before advertising or persisting enabled intent.
        if entry.get_password().ok().as_deref() != Some(credential.code().as_str()) {
            return Err("Chưa xác minh được khóa an toàn; chưa mở chia sẻ".into());
        }
        Ok(credential)
    }
    fn delete(&self, generation: &str) -> Res<()> {
        match Self::entry(generation)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err("Đã ngừng chia sẻ; chưa xóa được khóa cũ khỏi kho hệ điều hành".into()),
        }
    }
}

#[derive(Clone, Default, PartialEq)]
pub struct View {
    pub loaded: bool,
    pub enabled: bool,
    pub remote: bool,
    pub online: bool,
    pub has_pairing: bool,
    pub interfaces: Vec<Interface>,
    pub selected: String,
    pub endpoint: Option<String>,
    pub code: Option<String>,
    pub error: Option<String>,
}
pub enum Command {
    Enable(String),
    Remote(bool),
    Disable,
    Revoke,
}
struct Inner {
    tx: mpsc::Sender<Command>,
    view: Arc<Mutex<View>>,
    stop: Arc<AtomicBool>,
}
impl Drop for Inner {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}
#[derive(Clone)]
pub struct Controller(Arc<Inner>);
impl Controller {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        let view = Arc::new(Mutex::new(View::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let result = Self(Arc::new(Inner {
            tx,
            view: view.clone(),
            stop: stop.clone(),
        }));
        std::thread::spawn(move || worker(rx, view, stop));
        result
    }
    pub fn snapshot(&self) -> View {
        self.0
            .view
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
    pub fn send(&self, command: Command) {
        let _ = self.0.tx.send(command);
    }
}
fn worker(rx: mpsc::Receiver<Command>, state: Arc<Mutex<View>>, stop: Arc<AtomicBool>) {
    let mut view = View::default();
    let path = match settings_path() {
        Ok(p) => p,
        Err(e) => {
            view.loaded = true;
            view.error = Some(e);
            *state.lock().unwrap() = view;
            return;
        }
    };
    let mut intent = match load(&path) {
        Ok(v) => v,
        Err(e) => {
            view.error = Some(e);
            None
        }
    };
    let mut key = None;
    // Never ask the OS vault anything on the first, unpaired launch.
    match restore_key(intent.as_ref(), &NativeVault) {
        Ok(v) => key = v,
        Err(e) => view.error = Some(e),
    }
    let mut host: Option<crate::sync_host::Host> = None;
    let mut remote: Option<peerlink::RemoteHost> = None;
    let mut next_remote = std::time::Instant::now();
    let mut retry_at = std::time::Instant::now();
    let mut last_scan = std::time::Instant::now() - Duration::from_secs(4);
    while !stop.load(Ordering::Acquire) {
        let command = match rx.recv_timeout(Duration::from_millis(150)) {
            Ok(c) => Some(c),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        if last_scan.elapsed() >= Duration::from_secs(3) || command.is_some() {
            match interfaces() {
                Ok(v) => view.interfaces = v,
                Err(e) => {
                    view.interfaces.clear();
                    view.error = Some(e);
                }
            }
            last_scan = std::time::Instant::now();
        }
        if let Some(command) = command {
            view.error = None;
            match command {
                Command::Remote(on) => {
                    if let Some(mut next) = intent.clone().filter(|i| i.enabled && key.is_some()) {
                        next.remote = on;
                        if !on {
                            remote = None
                        }
                        match save(&path, &next) {
                            Ok(()) => {
                                intent = Some(next);
                                next_remote = std::time::Instant::now();
                            }
                            Err(e) => {
                                view.error = Some(e);
                                if !on {
                                    intent = Some(next)
                                }
                            }
                        }
                    }
                }
                Command::Enable(selected) => {
                    remote = None;
                    host = None;
                    retry_at = std::time::Instant::now();
                    if let Some(interface) = view.interfaces.iter().find(|i| i.value() == selected)
                    {
                        let mut next = intent.clone().unwrap_or_else(|| Intent::new(interface));
                        next.interface = interface.name.clone();
                        next.ip = interface.ip;
                        next.enabled = true;
                        if !next.has_key {
                            next.remote = true;
                        }
                        let found = if next.has_key {
                            NativeVault.read(&next.generation)
                        } else {
                            NativeVault.create(&next.generation)
                        };
                        next.has_key = true;
                        match found.and_then(|k| {
                            save(&path, &next)?;
                            Ok(k)
                        }) {
                            Ok(k) => {
                                key = Some(k);
                                intent = Some(next);
                            }
                            Err(e) => {
                                key = None;
                                view.error = Some(e);
                            }
                        }
                    } else {
                        view.error = Some("Hãy chọn địa chỉ mạng riêng đang có trên PC".into());
                    }
                }
                Command::Disable | Command::Revoke => {
                    remote = None;
                    // Stop first. A failed save/delete can never leave the listener running.
                    host = None;
                    key = None;
                    if let Some(mut next) = intent.clone() {
                        next.enabled = false;
                        let old = next.generation.clone();
                        let revoke = matches!(command, Command::Revoke);
                        if revoke {
                            next = revoked(&next);
                        }
                        match save(&path, &next) {
                            Ok(()) => {
                                intent = Some(next);
                                if revoke {
                                    if let Err(e) = NativeVault.delete(&old) {
                                        view.error = Some(e);
                                    }
                                }
                            }
                            Err(e) => {
                                // If intent cannot be persisted, invalidate the old secret as a second
                                // fail-closed path. Never silently promise durable revocation on failure.
                                let removed = NativeVault.delete(&old).is_ok();
                                view.error = Some(if removed {
                                    format!("{e}. Khóa cũ đã vô hiệu; cần ghép đôi lại.")
                                } else {
                                    format!(
                                        "{e}. Chưa bảo đảm tắt sau khi mở lại PC; hãy thử thu hồi lại trước khi thoát."
                                    )
                                });
                                if let Some(i) = intent.as_mut() {
                                    i.enabled = false;
                                }
                            }
                        }
                    }
                }
            }
        }
        let enabled = intent.as_ref().is_some_and(|i| i.enabled) && key.is_some();
        view.remote = enabled && intent.as_ref().is_some_and(|i| i.remote);
        if !view.remote {
            remote = None
        } else if remote.is_none() && std::time::Instant::now() >= next_remote {
            if let Some(k) = key.as_ref() {
                match peerlink::PairKey::new("com.riseon.cockdex", &k.code()).and_then(|key| {
                    peerlink::RemoteHost::start(&key, |v| crate::sync_host::answer(&v))
                }) {
                    Ok(server) => {
                        remote = Some(server);
                        view.error = None
                    }
                    Err(_) => {
                        view.error = Some("Chưa tạo được kết nối Internet. Đang thử lại.".into());
                        next_remote = std::time::Instant::now() + Duration::from_secs(30)
                    }
                }
            }
        }
        view.online = remote.is_some();
        let desired = intent
            .as_ref()
            .filter(|_| enabled)
            .and_then(|i| resolve(i, &view.interfaces).map(|ip| SocketAddr::from((ip, i.port))));
        if host
            .as_ref()
            .map(|h| h.addr)
            .is_some_and(|a| Some(a) != desired)
        {
            host = None;
        }
        if host.is_none() && desired.is_some() && std::time::Instant::now() >= retry_at {
            host = None;
            if let (Some(addr), Some(key)) = (desired, key.as_ref()) {
                match crate::sync_host::start(addr, key.clone()) {
                    Ok(h) => host = Some(h),
                    Err(_) => {
                        view.error = Some(
                            "Chưa mở được cổng mạng riêng; kiểm tra cổng 48192 hoặc tường lửa"
                                .into(),
                        );
                        retry_at = std::time::Instant::now() + Duration::from_secs(3);
                    }
                }
            }
        }
        view.loaded = true;
        view.enabled = enabled;
        view.has_pairing = intent.as_ref().is_some_and(|i| i.has_key);
        view.selected = intent
            .as_ref()
            .and_then(|i| {
                resolve(i, &view.interfaces).map(|ip| {
                    Interface {
                        name: i.interface.clone(),
                        ip,
                    }
                    .value()
                })
            })
            .unwrap_or_default();
        view.endpoint = host.as_ref().map(|h| h.addr.to_string());
        view.code = host.as_ref().map(|h| h.code.clone()).or_else(|| {
            if view.online {
                key.as_ref().map(|k| k.code())
            } else {
                None
            }
        });
        let mut current = state.lock().unwrap_or_else(|e| e.into_inner());
        if *current != view {
            *current = view.clone();
        }
    }
    drop(host);
}

#[cfg(test)]
mod tests {
    use super::*;
    fn nic(name: &str, ip: &str) -> Interface {
        Interface {
            name: name.into(),
            ip: ip.parse().unwrap(),
        }
    }
    #[test]
    fn only_rfc1918_unicast_is_advertised() {
        for ip in [
            "127.0.0.1",
            "0.0.0.0",
            "8.8.8.8",
            "169.254.1.1",
            "100.64.0.1",
            "224.0.0.1",
        ] {
            assert!(!private(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["10.0.1.2", "172.16.1.2", "192.168.1.2"] {
            assert!(private(ip.parse().unwrap()));
        }
    }
    #[test]
    fn dhcp_rebind_stays_on_the_explicit_interface() {
        let old = nic("Wi-Fi", "192.168.1.4");
        let i = Intent::new(&old);
        assert_eq!(resolve(&i, &[nic("Ethernet", "10.1.1.1")]), None);
        assert_eq!(
            resolve(&i, &[nic("Wi-Fi", "192.168.1.9")]),
            Some("192.168.1.9".parse().unwrap())
        );
        assert_eq!(resolve(&i, &[nic("Wi-Fi", "8.8.8.8")]), None);
    }
    #[test]
    fn intent_is_nonsecret_atomic_and_fails_closed_on_corruption() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("cockdex-pairing-test-{}", uuid::Uuid::new_v4()));
        let path = dir.join("pairing.json");
        assert!(load(&path).unwrap().is_none());
        let mut intent = Intent::new(&nic("Wi-Fi", "192.168.1.4"));
        save(&path, &intent).unwrap();
        intent.enabled = true;
        intent.has_key = true;
        save(&path, &intent).unwrap();
        assert!(load(&path).unwrap().unwrap().enabled);
        let contents = std::fs::read_to_string(&path).unwrap();
        let json: serde_json::Value = serde_json::from_str(&contents).unwrap();
        assert!(
            json.get("key").is_none()
                && json.get("code").is_none()
                && json.get("credential").is_none()
        );
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::write(&path, b"{broken").unwrap();
        assert!(load(&path).is_err());
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn intent_rejects_public_wildcard_privileged_port_and_unknown_versions() {
        let mut i = Intent::new(&nic("Wi-Fi", "192.168.1.4"));
        i.ip = Ipv4Addr::UNSPECIFIED;
        assert!(i.validate().is_err());
        i.ip = "192.168.1.4".parse().unwrap();
        i.port = 80;
        assert!(i.validate().is_err());
        i.port = DEFAULT_PORT;
        i.version = 2;
        assert!(i.validate().is_err());
    }
    #[test]
    fn first_launch_and_saved_off_never_touch_the_native_vault() {
        struct ForbiddenVault;
        impl Vault for ForbiddenVault {
            fn read(&self, _: &str) -> Res<Credential> {
                panic!("unexpected vault prompt")
            }
            fn create(&self, _: &str) -> Res<Credential> {
                panic!("unexpected vault write")
            }
            fn delete(&self, _: &str) -> Res<()> {
                panic!("unexpected vault delete")
            }
        }
        assert!(restore_key(None, &ForbiddenVault).unwrap().is_none());
        let i = Intent::new(&nic("Wi-Fi", "192.168.1.4"));
        assert!(restore_key(Some(&i), &ForbiddenVault).unwrap().is_none());
    }
    #[test]
    fn restart_restores_exact_saved_credential_and_missing_vault_fails_closed() {
        struct FakeVault(Credential);
        impl Vault for FakeVault {
            fn read(&self, generation: &str) -> Res<Credential> {
                if generation == "known" {
                    Ok(self.0.clone())
                } else {
                    Err("missing credential".into())
                }
            }
            fn create(&self, _: &str) -> Res<Credential> {
                panic!("restore must not create")
            }
            fn delete(&self, _: &str) -> Res<()> {
                unreachable!()
            }
        }
        let vault = FakeVault(Credential::new().unwrap());
        let mut i = Intent::new(&nic("Wi-Fi", "192.168.1.4"));
        i.enabled = true;
        i.has_key = true;
        i.generation = "known".into();
        assert_eq!(
            restore_key(Some(&i), &vault).unwrap().unwrap().code(),
            vault.0.code()
        );
        i.generation = "revoked".into();
        assert!(restore_key(Some(&i), &vault).is_err());
    }
    #[test]
    fn revoke_persists_a_new_generation_even_if_old_vault_delete_fails() {
        let mut i = Intent::new(&nic("Wi-Fi", "192.168.1.4"));
        i.enabled = true;
        i.has_key = true;
        let next = revoked(&i);
        assert_ne!(next.generation, i.generation);
        assert!(!next.enabled && !next.has_key);
        assert!(next.validate().is_ok());
        // Revoke has no dependency on successfully deleting the old OS entry:
        // no subsequent enabled intent will reference that key generation.
        assert_eq!(next.interface, i.interface);
    }
    #[test]
    fn multiple_ips_keep_preferred_address_and_no_interface_fallback() {
        let old = nic("Wi-Fi", "192.168.1.4");
        let intent = Intent::new(&old);
        assert_eq!(
            resolve(&intent, &[nic("Wi-Fi", "10.1.1.4"), old.clone()]),
            Some(old.ip)
        );
        assert_eq!(resolve(&intent, &[]), None);
    }
}
