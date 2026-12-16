//! Android uploads are staged in a per-thread directory. No client-supplied paths.
use crate::{
    attachments::{self, Attached},
    history::Res,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use uuid::Uuid;
const MAX_CHUNK: usize = 1024 * 1024;
const MAX_FILE: u64 = 2 * 1024 * 1024 * 1024;
static WRITER: Mutex<()> = Mutex::new(());
fn root(thread: &str) -> Res<PathBuf> {
    let id = Uuid::parse_str(thread).map_err(|_| "Phiên không hợp lệ")?;
    Ok(crate::relay::base()?
        .join("rust-preview/received")
        .join(id.to_string()))
}
fn key(v: &Value) -> Res<String> {
    let u = Uuid::parse_str(v.as_str().unwrap_or_default()).map_err(|_| "Thiếu mã tệp")?;
    if u.get_version_num() != 4 {
        return Err("Mã tệp không hợp lệ".into());
    }
    Ok(u.to_string())
}
fn bytes(v: &Value, max: usize) -> Res<Vec<u8>> {
    let raw = v["data"].as_str().ok_or("Thiếu dữ liệu tệp")?;
    if raw.len() > max.div_ceil(3) * 4 {
        return Err("Phần dữ liệu quá lớn".into());
    }
    STANDARD
        .decode(raw)
        .ok()
        .filter(|b| b.len() <= max)
        .ok_or_else(|| "Dữ liệu tệp không hợp lệ".into())
}
fn write_chunk(dir: &Path, v: &Value) -> Res<Value> {
    let id = key(&v["upload"])?;
    let offset = v["offset"].as_u64().ok_or("Thiếu vị trí")?;
    let last = v["final"].as_bool().ok_or("Thiếu trạng thái tệp")?;
    let data = bytes(v, MAX_CHUNK)?;
    let end = offset
        .checked_add(data.len() as u64)
        .filter(|n| *n <= MAX_FILE)
        .ok_or("Tệp quá lớn")?;
    if data.is_empty() && !last {
        return Err("Dữ liệu rỗng".into());
    }
    let _lock = WRITER.lock().map_err(|_| "Kho tệp đang bận")?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tmp = dir.join(format!("{id}.part"));
    let ready = dir.join(format!("{id}.ready"));
    if ready.exists() {
        return Err("Đã nhận đủ tệp".into());
    }
    let mut f = OpenOptions::new()
        .append(true)
        .create_new(offset == 0)
        .open(&tmp)
        .map_err(|_| "Sai thứ tự gửi")?;
    if f.metadata().map_err(|e| e.to_string())?.len() != offset {
        return Err("Sai vị trí gửi".into());
    }
    f.write_all(&data).map_err(|e| e.to_string())?;
    if last {
        f.sync_all().map_err(|e| e.to_string())?;
        drop(f);
        fs::rename(tmp, ready).map_err(|e| e.to_string())?
    }
    Ok(json!({"offset":end,"upload":id,"final":last}))
}
// Use the writer lock so a probe never observes the gap between sync and
// rename. A lost reply can mean either a partial write or a completed file.
fn progress(dir: &Path, id: &str) -> Res<Value> {
    let _lock = WRITER.lock().map_err(|_| "Kho tệp đang bận")?;
    for (extension, complete) in [("ready", true), ("part", false)] {
        match dir.join(format!("{id}.{extension}")).symlink_metadata() {
            Ok(m) if m.is_file() && m.len() <= MAX_FILE => {
                return Ok(json!({"upload":id,"offset":m.len(),"final":complete}));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            _ => return Err("Không kiểm tra được tệp đã nhận.".into()),
        }
    }
    Ok(json!({"upload":id,"offset":0,"final":false,"missing":true}))
}
pub fn upload_status(thread: &str, v: &Value) -> Res<Value> {
    progress(&root(thread)?, &key(&v["upload"])?)
}
pub fn upload(id: &str, v: &Value) -> Res<Value> {
    write_chunk(&root(id)?, v)
}
fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 220
        && !name.ends_with(['.', ' '])
        && !name
            .chars()
            .any(|c| c.is_control() || "\\/<>:\"|?*".contains(c))
        && !matches!(
            name.split('.')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_uppercase()
                .as_str(),
            "NUL"
                | "CON"
                | "PRN"
                | "AUX"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        )
}
fn materialize(dir: &Path, files: &[Value]) -> Res<Vec<Arc<Attached>>> {
    let mut out = vec![];
    let mut available = 6 * MAX_CHUNK;
    for v in files {
        let name = v["name"]
            .as_str()
            .filter(|n| safe_name(n))
            .ok_or("Tên tệp không hợp lệ")?;
        let target = dir.join(Uuid::new_v4().to_string());
        fs::create_dir_all(&target).map_err(|e| e.to_string())?;
        let path = target.join(name);
        if !v["upload"].is_null() {
            let src = dir.join(format!("{}.ready", key(&v["upload"])?));
            if !src.symlink_metadata().is_ok_and(|m| m.is_file()) {
                return Err("Tệp chưa gửi xong".into());
            }
            fs::hard_link(&src, &path)
                .or_else(|_| fs::copy(&src, &path).map(|_| ()))
                .map_err(|e| e.to_string())?;
        } else {
            let data = bytes(v, available)?;
            available -= data.len();
            OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&path)
                .and_then(|mut f| f.write_all(&data))
                .map_err(|e| e.to_string())?;
        }
        out.push(attachments::from_path(path, v["image"] == true)?)
    }
    Ok(out)
}
pub fn files(id: &str, v: &Value) -> Res<Vec<Arc<Attached>>> {
    if v.is_null() {
        return Ok(vec![]);
    }
    materialize(
        &root(id)?,
        v.as_array().ok_or("Danh sách tệp không hợp lệ")?,
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scoped_upload() {
        let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
        let id = Uuid::new_v4().to_string();
        let mut v = json!({"upload":id,"data":"YWJj","offset":0,"final":false});
        assert_eq!(progress(&dir, &id).unwrap()["missing"], true);
        let first = write_chunk(&dir, &v).unwrap();
        assert_eq!(first["offset"], 3);
        assert_eq!(progress(&dir, &id).unwrap(), first);
        assert!(write_chunk(&dir, &v).is_err());
        let f = json!({"upload":id,"name":"Ghi chú.txt"});
        assert!(materialize(&dir, &[f.clone()]).is_err());
        v["offset"] = 3.into();
        v["final"] = true.into();
        let last = write_chunk(&dir, &v).unwrap();
        assert_eq!(progress(&dir, &id).unwrap(), last);
        assert_eq!(progress(&dir.join("other"), &id).unwrap()["missing"], true);
        assert!(write_chunk(&dir, &v).is_err());
        assert!(materialize(&dir.join("other"), &[f.clone()]).is_err());
        let batch = materialize(&dir, &[f, json!({"name":"a.bin","data":"AAE="})]).unwrap();
        assert_eq!(batch.len(), 2);
        assert_eq!(
            fs::read(dir.join(format!("{id}.ready"))).unwrap(),
            b"abcabc"
        );
        for bad in ["../x", "a:b", "C:\\a", "NUL.txt", "..", "ABC\n.txt", "/x"] {
            assert!(!safe_name(bad))
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
