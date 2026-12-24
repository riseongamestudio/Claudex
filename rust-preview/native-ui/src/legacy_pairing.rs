//! Windows cutover reads the existing OS vault without exporting its credential.
//! Retain the legacy owner lock for the complete native process lifetime.

pub struct Startup {
    pub key: String,
    pub error: Option<String>,
    pub _owner: Option<std::fs::File>,
}

pub fn load(fallback: impl FnOnce() -> String) -> Result<Startup, String> {
    let fixture = std::env::args().any(|a| matches!(a.as_str(), "--smoke" | "--sync-fixture"));
    if fixture {
        if std::env::var_os("CLAUDEX_TEST_HOME").is_none() {
            return Err("Fixture cần thư mục dữ liệu riêng".into());
        }
        // A fixture must never read the user's native file, vault or owner lock.
        return Ok(Startup {
            key: std::env::var("CLAUDEX_PAIRING_KEY").unwrap_or_default(),
            error: None,
            _owner: None,
        });
    }
    #[cfg(windows)]
    {
        let _ = fallback;
        windows::load()
    }
    #[cfg(not(windows))]
    {
        let root = std::env::home_dir()
            .ok_or("Không xác định được thư mục người dùng")?
            .join(".claudex/rust-preview");
        std::fs::create_dir_all(&root).map_err(|_| "Không tạo được thư mục Claudex")?;
        let owner = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(root.join("desktop.lock"))
            .map_err(|_| "Không mở được khóa Claudex")?;
        owner.try_lock().map_err(|_| "Claudex đang chạy")?;
        Ok(Startup {
            key: std::env::var("CLAUDEX_PAIRING_KEY").unwrap_or_else(|_| fallback()),
            error: None,
            _owner: Some(owner),
        })
    }
}

#[cfg(windows)]
mod windows {
    use super::Startup;
    use serde_json::Value;
    use std::{fs, net::Ipv4Addr, path::PathBuf};

    fn generation(value: &Value) -> Result<Option<&str>, String> {
        if value["version"] != 1 {
            return Err("Không đọc được phiên bản cài đặt chia sẻ cũ".into());
        }
        // Do not reinterpret a missing or malformed opt-in as consent.
        for field in ["enabled", "remote", "has_key"] {
            if !value[field].is_boolean() {
                return Err("Cài đặt chia sẻ cũ không hợp lệ".into());
            }
        }
        if value["enabled"] != true || value["remote"] != true {
            return Ok(None);
        }
        let id = value["generation"]
            .as_str()
            .filter(|id| uuid::Uuid::parse_str(id).is_ok());
        let ip = value["ip"]
            .as_str()
            .and_then(|v| v.parse::<Ipv4Addr>().ok());
        if value["has_key"] != true
            || value["interface"].as_str().is_none_or(str::is_empty)
            || value["port"]
                .as_u64()
                .is_none_or(|v| !(1024..=65535).contains(&v))
            || !ip.is_some_and(|v| v.is_private() && !v.is_unspecified())
            || id.is_none()
        {
            return Err("Cài đặt chia sẻ cũ không hợp lệ".into());
        }
        Ok(id)
    }

    fn read_intent(path: &std::path::Path) -> Result<Option<Value>, String> {
        let file = match fs::File::open(path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err("Không đọc được lựa chọn chia sẻ cũ".into()),
        };
        use std::io::Read;
        let mut raw = Vec::new();
        file.take(8193)
            .read_to_end(&mut raw)
            .map_err(|_| "Không đọc được lựa chọn chia sẻ cũ")?;
        if raw.len() > 8192 {
            return Err("Cài đặt chia sẻ cũ vượt giới hạn".into());
        }
        serde_json::from_slice(&raw)
            .map(Some)
            .map_err(|_| "Cài đặt chia sẻ cũ không hợp lệ".into())
    }

    pub(super) fn load() -> Result<Startup, String> {
        let home = std::env::home_dir().ok_or("Không xác định được thư mục người dùng")?;
        let root = home.join(".claudex/rust-preview");
        fs::create_dir_all(&root).map_err(|_| "Không mở được khóa sở hữu Claudex")?;
        let owner = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(root.join("desktop.lock"))
            .map_err(|_| "Không mở được khóa sở hữu Claudex")?;
        owner.try_lock().map_err(|_| "Claudex cũ đang hoạt động hoặc chưa xác minh được quyền sở hữu; chưa mở bản native")?;

        let (key, error) = match imported_key() {
            Ok(key) => (key, None),
            Err(_) => {
                crate::windows_storage::note("pairing-read-failed-no-automatic-replacement");
                (String::new(), Some(UNREADABLE.to_string()))
            }
        };
        Ok(Startup {
            key,
            error,
            _owner: Some(owner),
        })
    }

    const UNREADABLE: &str = "Không đọc được khóa ghép nối trong Windows. Hãy kiểm tra Trình quản lý thông tin xác thực hoặc ghép lại điện thoại.";
    const PAIRED: &str = "windows-vault-v1";
    const DISABLED: &str = "disabled-v1";

    fn marker() -> PathBuf {
        crate::settings_root().join("native-pairing-state")
    }

    fn read_optional(path: &std::path::Path) -> Result<Option<String>, String> {
        match fs::read_to_string(path) {
            Ok(s) => Ok(Some(s.trim().to_owned())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(UNREADABLE.into()),
        }
    }

    fn entry() -> Result<keyring::Entry, String> {
        keyring::Entry::new("Cockdex.Native.Pairing.v1", "desktop").map_err(|_| UNREADABLE.into())
    }

    fn read_vault() -> Result<Option<String>, String> {
        match entry()?.get_password() {
            Ok(key) => Ok(Some(key)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(UNREADABLE.into()),
        }
    }

    fn valid(key: &str) -> Result<(), String> {
        peerlink::PairKey::new("com.riseon.cockdex", key)
            .map(|_| ())
            .map_err(|_| UNREADABLE.into())
    }

    fn record(value: &str) -> Result<(), String> {
        crate::write_pref(marker(), value.to_owned())
            .map_err(|_| "Không lưu được trạng thái ghép nối".into())
    }

    pub(super) fn store(key: &str) -> Result<(), String> {
        valid(key)?;
        let vault = entry()?;
        vault
            .set_password(key)
            .map_err(|_| "Không lưu được khóa ghép nối trong Windows".to_owned())?;
        if vault.get_password().ok().as_deref() != Some(key) {
            return Err(UNREADABLE.into());
        }
        record(PAIRED)
    }

    enum Source {
        Paired(String),
        Disabled,
        Absent,
    }

    fn legacy() -> Result<Source, String> {
        let path = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .ok_or(UNREADABLE)?
            .join("Claudex/RustPreview/pairing.json");
        let Some(intent) = read_intent(&path)? else {
            return Ok(Source::Absent);
        };
        let Some(id) = generation(&intent)? else {
            return Ok(Source::Disabled);
        };
        let key = keyring::Entry::new("Cockdex.RustPreview.Pairing", id)
            .and_then(|entry| entry.get_password())
            .map_err(|_| UNREADABLE.to_owned())?;
        if read_intent(&path)?.as_ref() != Some(&intent) {
            return Err(UNREADABLE.into());
        }
        Ok(Source::Paired(key))
    }

    // No migration input is evaluated after a successful import. In particular,
    // a vault error can never silently select an old text file or a new key.
    fn resolve(
        state: Option<&str>,
        vault: Result<Option<String>, String>,
        old: impl FnOnce() -> Result<Source, String>,
        text: impl FnOnce() -> Result<Option<String>, String>,
        commit: impl FnOnce(&str) -> Result<(), String>,
        mark: impl FnOnce(&str) -> Result<(), String>,
        conflict: impl FnOnce(),
    ) -> Result<String, String> {
        if !matches!(state, None | Some(PAIRED | DISABLED)) {
            return Err(UNREADABLE.into());
        }
        if let Some(key) = vault? {
            valid(&key)?;
            if state != Some(PAIRED) {
                mark(PAIRED)?;
            }
            return Ok(key);
        }
        match state {
            Some(PAIRED) => return Err(UNREADABLE.into()),
            Some(DISABLED) => return Ok(String::new()),
            _ => {}
        }
        let key = match old()? {
            Source::Disabled => {
                mark(DISABLED)?;
                return Ok(String::new());
            }
            Source::Paired(key) => {
                valid(&key)?;
                if let Ok(Some(other)) = text()
                    && other != key
                {
                    conflict();
                }
                key
            }
            Source::Absent => match text()? {
                Some(key) => key,
                None => return Ok(String::new()),
            },
        };
        valid(&key)?;
        commit(&key)?;
        Ok(key)
    }

    fn imported_key() -> Result<String, String> {
        let state = read_optional(&marker())?;
        resolve(
            state.as_deref(),
            read_vault(),
            legacy,
            || read_optional(&crate::pairing_pref_path()),
            store,
            record,
            || {
                crate::windows_storage::note(
                    "pairing-sources-differ-selected-verified-legacy-vault",
                );
            },
        )
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use serde_json::json;

        fn sample(byte: u8) -> String {
            use base64::Engine;
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode([byte; 32])
        }
        #[test]
        fn first_import_uses_existing_vault_with_or_without_text() {
            for other in [None, Some(sample(2)), Some(sample(1))] {
                let warning = std::cell::Cell::new(false);
                let expected = other.as_ref().is_some_and(|v| v != &sample(1));
                let got = resolve(
                    None,
                    Ok(None),
                    || Ok(Source::Paired(sample(1))),
                    || Ok(other),
                    |k| {
                        assert!(k == sample(1));
                        Ok(())
                    },
                    |_| panic!(),
                    || warning.set(true),
                )
                .unwrap();
                assert!(got == sample(1));
                assert_eq!(expected, warning.get());
            }
        }
        #[test]
        fn missing_json_imports_text_once_and_never_reopens_it() {
            let got = resolve(
                None,
                Ok(None),
                || Ok(Source::Absent),
                || Ok(Some(sample(3))),
                |k| {
                    assert!(k == sample(3));
                    Ok(())
                },
                |_| panic!(),
                || panic!(),
            )
            .unwrap();
            let next = resolve(
                Some(PAIRED),
                Ok(Some(got)),
                || panic!(),
                || panic!(),
                |_| panic!(),
                |_| panic!(),
                || panic!(),
            )
            .unwrap();
            assert!(next == sample(3));
        }
        #[test]
        fn missing_or_locked_native_vault_never_reverts_or_regenerates() {
            for vault in [
                Ok(None),
                Err(UNREADABLE.to_owned()),
                Ok(Some(String::new())),
            ] {
                assert!(
                    resolve(
                        Some(PAIRED),
                        vault,
                        || panic!(),
                        || panic!(),
                        |_| panic!(),
                        |_| panic!(),
                        || panic!()
                    )
                    .is_err()
                );
            }
            assert!(
                resolve(
                    None,
                    Ok(None),
                    || Err(UNREADABLE.into()),
                    || panic!(),
                    |_| panic!(),
                    |_| panic!(),
                    || panic!()
                )
                .is_err()
            );
        }
        #[test]
        fn explicit_off_blocks_stale_plaintext_and_a_failed_import_stays_offline() {
            let got = resolve(
                None,
                Ok(None),
                || Ok(Source::Disabled),
                || panic!(),
                |_| panic!(),
                |v| {
                    assert_eq!(v, DISABLED);
                    Ok(())
                },
                || panic!(),
            )
            .unwrap();
            assert!(got.is_empty());
            assert!(
                resolve(
                    None,
                    Ok(None),
                    || Ok(Source::Paired(sample(1))),
                    || Ok(None),
                    |_| Err(UNREADABLE.into()),
                    |_| panic!(),
                    || panic!()
                )
                .is_err()
            );
        }

        #[test]
        fn reuse_requires_explicit_valid_remote_opt_in() {
            let mut value = json!({"version":1,"enabled":true,"remote":true,"has_key":true,
                "generation":"00000000-0000-4000-8000-000000000001","ip":"192.168.1.2","interface":"Wi-Fi","port":48192});
            assert!(generation(&value).unwrap().is_some());
            value["remote"] = json!(false);
            assert!(generation(&value).unwrap().is_none());
            value["remote"] = Value::Null;
            assert!(generation(&value).is_err());
            value["remote"] = json!(true);
            value["generation"] = json!("invalid");
            assert!(generation(&value).is_err());
        }
    }
}

#[cfg(windows)]
pub fn save_native(key: &str) -> std::io::Result<()> {
    windows::store(key).map_err(std::io::Error::other)
}
