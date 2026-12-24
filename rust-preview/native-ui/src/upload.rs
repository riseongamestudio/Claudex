use crate::remote::peer_request;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{io::Read, path::PathBuf};

// Only the content chosen locally crosses the device boundary. Mutations are
// never replayed. On a lost ACK a read-only probe can prove that chunk landed.
pub fn upload(code: &str, thread: &str, paths: &[PathBuf]) -> Result<Vec<Value>, String> {
    let mut files = Vec::new();
    for path in paths {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("Tên tệp không hợp lệ")?;
        let mut file = std::fs::File::open(path).map_err(|_| format!("Không mở được {name}"))?;
        let meta = file
            .metadata()
            .map_err(|_| "Không đọc được thông tin tệp")?;
        if !meta.is_file() || meta.len() > 2 * 1024 * 1024 * 1024 {
            return Err("Tệp không hợp lệ hoặc lớn hơn 2 GiB".into());
        }
        let upload = uuid::Uuid::new_v4().to_string();
        let mut offset = 0u64;
        let mut buffer = vec![0u8; 1024 * 1024];
        loop {
            let size = (meta.len() - offset).min(buffer.len() as u64) as usize;
            file.read_exact(&mut buffer[..size])
                .map_err(|_| "Không đọc đủ dữ liệu tệp")?;
            let end = offset + size as u64;
            let last = end == meta.len();
            let request = json!({"action":"upload","thread":thread,"upload":upload,"offset":offset,"final":last,"data":STANDARD.encode(&buffer[..size])});
            let ack = match peer_request(code, &request) {
                Ok(value) => value,
                Err(_) => peer_request(
                    code,
                    &json!({"action":"upload_status","thread":thread,"upload":upload}),
                )?,
            };
            if let Some(error) = ack["error"].as_str() {
                return Err(error.to_owned());
            }
            if ack["upload"] != upload || ack["offset"] != end || ack["final"] != last {
                return Err(format!("Máy tính chưa xác nhận đủ dữ liệu của {name}"));
            }
            if last {
                break;
            }
            offset = end;
        }
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let image = matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif");
        files.push(json!({"name":name,"upload":upload,"image":image}));
    }
    Ok(files)
}
