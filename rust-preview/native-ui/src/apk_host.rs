//! Read-only, history-authorized download of an APK or a finished document.
//! Request paths are never used. The wire keeps its original `apk_chunk` name.
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Component, Path},
    sync::{Mutex, OnceLock},
};

const MAX_APK: u64 = 512 * 1024 * 1024;
const CHUNK: u64 = 512 * 1024;
const CHANGED: &str = "Tệp vừa thay đổi. Hãy tải lại từ đầu.";

fn hex(bytes: impl AsRef<[u8]>) -> String {
    bytes.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}
fn reference(path: &str) -> String {
    hex(Sha256::digest(path.as_bytes()))
}
fn is_hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn authorized_image_path(rows: &[crate::data::Row], wanted: &str) -> Option<String> {
    rows.iter()
        .filter(|row| row.0 == "Codex" && row.2.is_empty())
        .flat_map(|row| crate::display::file_links::links(&row.1))
        .find(|path| crate::display::linked_images::image(path) && reference(path) == wanted)
}

/// Same authorization and no-follow local open as a document download, bounded
/// to an image preview. Never accepts the caller's filesystem path or a URL.
pub(super) fn linked_image_bytes(thread: &str, wanted: &str) -> Result<Vec<u8>, String> {
    super::valid_thread(thread)?;
    if !is_hash(wanted) {
        return Err("Mã ảnh không hợp lệ".into());
    }
    let rows = super::remote_history::try_rows(thread)?;
    let path = authorized_image_path(&rows, wanted)
        .ok_or("Ảnh không có trong tin assistant của phiên này")?;
    image_bytes(&path)
}

pub(super) fn image_bytes(raw: &str) -> Result<Vec<u8>, String> {
    if !crate::display::linked_images::image(raw) {
        return Err("Tệp không phải ảnh cục bộ được hỗ trợ".into());
    }
    let path = local_path(raw)?;
    let mut opened = open_local(path)?;
    let before = stamp(&opened.file)?;
    let size = opened.file.metadata().map_err(|_| CHANGED)?.len();
    if size == 0 || size > 32 * 1024 * 1024 {
        return Err("Ảnh vượt giới hạn xem trước".into());
    }
    let mut bytes = Vec::new();
    opened
        .file
        .by_ref()
        .take(size + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Không đọc được ảnh")?;
    if bytes.len() as u64 != size
        || stamp(&opened.file)? != before
        || stamp(&open_local(path)?.file)? != before
    {
        return Err(CHANGED.into());
    }
    Ok(bytes)
}

pub(super) fn dispatch(request: &Value) -> Result<Value, String> {
    let thread = request["thread"].as_str().ok_or("Thiếu phiên")?;
    super::valid_thread(thread)?;
    let wanted = request["ref"]
        .as_str()
        .filter(|s| is_hash(s))
        .ok_or("Mã tệp không hợp lệ")?;
    let offset = request["offset"].as_u64().ok_or("Thiếu vị trí tệp")?;
    let version = request["version"].as_str().ok_or("Thiếu phiên bản tệp")?;
    if (!version.is_empty() && !is_hash(version)) || (version.is_empty() && offset != 0) {
        return Err("Cần phiên bản tệp từ khối đầu tiên".into());
    }
    // try_rows independently revalidates the exact genuine catalog thread on
    // every request. Only assistant prose, never user/tool/action strings.
    let rows = super::remote_history::try_rows(thread)?;
    let path = rows
        .iter()
        .filter(|row| row.0 == "Codex" && row.2.is_empty())
        .flat_map(|row| crate::display::file_links::links(&row.1))
        .find(|path| reference(path) == wanted)
        .ok_or("Tệp không có trong tin Codex của phiên này")?;
    chunk(thread, wanted, &path, offset, version)
}

fn local_path(raw: &str) -> Result<&Path, String> {
    checked_path(raw, false)
}
fn checked_path(raw: &str, for_display: bool) -> Result<&Path, String> {
    if raw.is_empty()
        || raw.len() > 32_768
        || raw.chars().any(char::is_control)
        || raw.starts_with(['\\'])
        || raw.starts_with("//")
        || raw.split(['/', '\\']).any(|p| p == "." || p == "..")
    {
        return Err("Đường dẫn tệp không hợp lệ".into());
    }
    #[cfg(windows)]
    {
        let bytes = raw.as_bytes();
        if bytes.len() < 4
            || !bytes[0].is_ascii_alphabetic()
            || bytes[1] != b':'
            || !matches!(bytes[2], b'/' | b'\\')
            || raw[2..].contains(':')
            || raw.split(['/', '\\']).any(|p| {
                let stem = p.split('.').next().unwrap_or("").to_ascii_uppercase();
                p.ends_with(['.', ' '])
                    || matches!(
                        stem.as_str(),
                        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
                    )
                    || stem
                        .strip_prefix("COM")
                        .or_else(|| stem.strip_prefix("LPT"))
                        .is_some_and(|n| n.len() == 1 && matches!(n.as_bytes()[0], b'1'..=b'9'))
            })
        {
            return Err("Chỉ tải tệp từ ổ đĩa cục bộ".into());
        }
    }
    #[cfg(not(windows))]
    if !raw.starts_with('/') || raw.contains(['\\', ':']) {
        return Err("Chỉ tải tệp từ đường dẫn cục bộ tuyệt đối".into());
    }
    let path = Path::new(raw);
    if !path.is_absolute()
        || path
            .components()
            .any(|p| matches!(p, Component::ParentDir | Component::CurDir))
        || (crate::display::file_links::kind(raw).is_none()
            && !(for_display && crate::display::file_links::report(raw)))
    {
        return Err("Loại tệp này không tải về được".into());
    }
    Ok(path)
}

// The ancestor handles survive until the request finishes. No process starts,
// filesystem writes or locks retained between RPC calls.
struct Opened {
    file: File,
    _ancestors: Vec<File>,
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn open_local(path: &Path) -> Result<Opened, String> {
    use std::{
        ffi::CString,
        os::{
            fd::{AsRawFd, FromRawFd},
            unix::ffi::OsStrExt,
        },
    };
    unsafe extern "C" {
        fn openat(fd: i32, path: *const std::ffi::c_char, flags: i32, ...) -> i32;
    }
    #[cfg(target_os = "macos")]
    const FLAGS: (i32, i32, i32) = (0x100, 0x100000, 0x1000000);
    #[cfg(target_os = "linux")]
    const FLAGS: (i32, i32, i32) = (0x20000, 0x10000, 0x80000);
    let mut ancestors = vec![File::open("/").map_err(|_| "Không mở được ổ đĩa")?];
    let parts = path
        .components()
        .filter_map(|c| {
            if let Component::Normal(v) = c {
                Some(v)
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    for (i, part) in parts.iter().enumerate() {
        let name = CString::new(part.as_bytes()).map_err(|_| "Đường dẫn không hợp lệ")?;
        let last = i + 1 == parts.len();
        let flags = FLAGS.0 | FLAGS.2 | if last { 0 } else { FLAGS.1 };
        // Each component is resolved relative to a held real directory and
        // O_NOFOLLOW; a swapped parent symlink cannot redirect the read.
        let fd = unsafe { openat(ancestors.last().unwrap().as_raw_fd(), name.as_ptr(), flags) };
        if fd < 0 {
            return Err("Không mở được tệp thường; không theo liên kết".into());
        }
        let file = unsafe { File::from_raw_fd(fd) };
        if last {
            return Ok(Opened {
                file,
                _ancestors: ancestors,
            });
        }
        ancestors.push(file);
    }
    Err("Thiếu tên tệp".into())
}

#[cfg(windows)]
fn open_local(path: &Path) -> Result<Opened, String> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDriveTypeW(root: *const u16) -> u32;
    }
    // A mapped SMB drive has no UNC spelling but is still not a local source.
    let mut root = [0u16; 4];
    let drive = path.as_os_str().to_string_lossy();
    root[0] = drive.as_bytes()[0] as u16;
    root[1] = b':' as u16;
    root[2] = b'\\' as u16;
    if !matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3 | 6) {
        return Err("Không tải tệp từ ổ đĩa mạng".into());
    }
    let mut ancestors = Vec::new();
    let mut current = std::path::PathBuf::new();
    let parts = path.components().collect::<Vec<_>>();
    for (i, part) in parts.iter().enumerate() {
        current.push(part.as_os_str());
        if matches!(part, Component::Prefix(_)) {
            continue;
        }
        let last = i + 1 == parts.len();
        let mut options = std::fs::OpenOptions::new();
        // OPEN_REPARSE_POINT prevents even the final name from being followed.
        // Denying write/delete sharing on held directory/file handles prevents
        // junction replacement during this bounded read, without global locks.
        options
            .read(true)
            .share_mode(1)
            .custom_flags(0x00200000 | if last { 0 } else { 0x02000000 });
        let file = options
            .open(&current)
            .map_err(|_| "Không mở được tệp thường; tệp có thể đang được ghi")?;
        let meta = file.metadata().map_err(|_| CHANGED)?;
        if meta.file_attributes() & 0x400 != 0 || (!last && !meta.is_dir()) {
            return Err("Không tải tệp qua symlink hoặc reparse point".into());
        }
        if last {
            return Ok(Opened {
                file,
                _ancestors: ancestors,
            });
        }
        ancestors.push(file);
    }
    Err("Thiếu tên tệp".into())
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
fn open_local(_: &Path) -> Result<Opened, String> {
    Err("Nền tảng chưa hỗ trợ tải tệp an toàn".into())
}

/// A compact local preview, never returned by apk_chunk. Do not load remote
/// targets, render HTML, decompress archives or display JSON field values.
pub(super) fn summary(raw: &str) -> Option<String> {
    use crate::display::file_links::{kind, report};
    if raw.starts_with("https://") {
        return None;
    }
    let path = checked_path(raw, true).ok()?;
    let Ok(opened) = open_local(path) else {
        return Some("Không tìm thấy hoặc không thể mở tệp".into());
    };
    let info = opened.file.metadata().ok()?;
    if !info.is_file() {
        return None;
    }
    let n = info.len();
    let size = if n >= 1024 * 1024 {
        format!("{:.1} MB", n as f64 / 1048576.)
    } else if n >= 1024 {
        format!("{:.1} KB", n as f64 / 1024.)
    } else {
        format!("{n} B")
    };
    let ext = kind(raw);
    let json = report(raw);
    let text = if (json && n <= 65536) || matches!(ext, Some("csv" | "md")) {
        let mut bytes = Vec::new();
        opened
            .file
            .take(if json { 65536 } else { 4096 })
            .read_to_end(&mut bytes)
            .ok()?;
        document_excerpt(&bytes, json)
    } else {
        None
    };
    Some(match text {
        Some(t) => format!("{size} · {t}"),
        None => format!("{size} · Mở vị trí"),
    })
}

fn document_excerpt(bytes: &[u8], json: bool) -> Option<String> {
    if json {
        let report: Value = serde_json::from_slice(bytes).ok()?;
        let fields = report.as_object()?;
        let labels = [
            ("build", "Bản dựng"),
            ("device", "Thiết bị"),
            ("proof", "Bằng chứng"),
            ("tests", "Kiểm thử"),
            ("results", "Kết quả"),
            ("logChecks", "Nhật ký"),
            ("store", "Cửa hàng"),
        ];
        let titles: Vec<_> = labels
            .into_iter()
            .filter(|(key, _)| fields.contains_key(*key))
            .map(|(_, name)| name)
            .collect();
        return Some(if titles.is_empty() {
            format!("Báo cáo · {} mục", fields.len())
        } else {
            titles.join(" · ")
        });
    }
    let s = String::from_utf8_lossy(bytes);
    if s.contains('\0') {
        return None;
    }
    let first = s
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && *line != "---")?;
    let clean: String = first
        .trim_start_matches('#')
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(140)
        .collect();
    (!clean.is_empty()).then_some(clean)
}

#[cfg(test)]
#[test]
fn report_preview_does_not_grant_download_or_expose_values() {
    use crate::display::file_links::{links, visible_links};
    let raw = "[Report](/D:/Temp/check/receipt.json) [Settings](/D:/Temp/settings.json)";
    assert_eq!(visible_links(raw), ["D:/Temp/check/receipt.json"]);
    assert!(links(raw).is_empty());
    assert!(local_path("D:/Temp/check/receipt.json").is_err());
    assert_eq!(
        document_excerpt(
            br#"{"build":"private","credential":"private","proof":[]}"#,
            true
        )
        .as_deref(),
        Some("Bản dựng · Bằng chứng")
    );
    assert_eq!(
        document_excerpt(b"\n# Heading\nbody", false).as_deref(),
        Some("Heading")
    );
    assert!(document_excerpt(b"broken-json", true).is_none());
}

fn stamp(file: &File) -> Result<String, String> {
    let meta = file.metadata().map_err(|_| CHANGED)?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_APK {
        return Err("Chỉ tải tệp thường từ 1 byte đến 512 MiB".into());
    }
    let mut value = format!(
        "{}:{:?}:{:?}",
        meta.len(),
        meta.modified().ok(),
        meta.created().ok()
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        value.push_str(&format!(
            ":{}:{}:{}:{}",
            meta.dev(),
            meta.ino(),
            meta.ctime(),
            meta.ctime_nsec()
        ));
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        #[repr(C)]
        struct Basic {
            creation: i64,
            access: i64,
            write: i64,
            change: i64,
            attributes: u32,
        }
        #[repr(C)]
        struct Identity {
            volume: u64,
            id: [u8; 16],
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetFileInformationByHandleEx(
                handle: *mut std::ffi::c_void,
                class: i32,
                data: *mut std::ffi::c_void,
                size: u32,
            ) -> i32;
        }
        let mut basic = std::mem::MaybeUninit::<Basic>::zeroed();
        let mut identity = std::mem::MaybeUninit::<Identity>::zeroed();
        let ok = unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                0,
                basic.as_mut_ptr().cast(),
                std::mem::size_of::<Basic>() as u32,
            ) != 0
                && GetFileInformationByHandleEx(
                    file.as_raw_handle(),
                    18,
                    identity.as_mut_ptr().cast(),
                    std::mem::size_of::<Identity>() as u32,
                ) != 0
        };
        if !ok {
            return Err("Không xác minh được phiên bản tệp".into());
        }
        let basic = unsafe { basic.assume_init() };
        let identity = unsafe { identity.assume_init() };
        value.push_str(&format!(
            ":{}:{}:{}:{}:{}",
            basic.creation,
            basic.write,
            basic.change,
            identity.volume,
            hex(identity.id)
        ));
    }
    Ok(value)
}

fn le16(data: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(data[at..at + 2].try_into().unwrap())
}
fn le32(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(data[at..at + 4].try_into().unwrap())
}

// Parse the bounded ZIP directory, not an arbitrary occurrence of the manifest
// name in file bytes. Never extract or run package data. APK ZIP64/multidisk is
// deliberately unsupported; normal APKs below the size cap do not require it.
fn apk_zip(file: &mut File, size: u64) -> Result<(), String> {
    let fail = "APK không có cấu trúc ZIP/AndroidManifest.xml hợp lệ";
    if size < 22 {
        return Err(fail.into());
    }
    let mut signature = [0; 4];
    file.seek(SeekFrom::Start(0)).map_err(|_| fail)?;
    file.read_exact(&mut signature).map_err(|_| fail)?;
    if signature != *b"PK\x03\x04" {
        return Err(fail.into());
    }
    let n = size.min(65_557) as usize;
    let mut tail = vec![0; n];
    file.seek(SeekFrom::Start(size - n as u64))
        .map_err(|_| fail)?;
    file.read_exact(&mut tail).map_err(|_| fail)?;
    let end = (0..=n - 22)
        .rev()
        .find(|&i| tail[i..i + 4] == *b"PK\x05\x06" && i + 22 + le16(&tail, i + 20) as usize == n)
        .ok_or(fail)?;
    let e = &tail[end..];
    let count = le16(e, 10);
    let length = le32(e, 12) as u64;
    let start = le32(e, 16) as u64;
    let eocd = size - n as u64 + end as u64;
    if le16(e, 4) != 0
        || le16(e, 6) != 0
        || count == 0
        || count == u16::MAX
        || le16(e, 8) != count
        || start.checked_add(length) != Some(eocd)
        || length > 32 * 1024 * 1024
    {
        return Err(fail.into());
    }
    file.seek(SeekFrom::Start(start)).map_err(|_| fail)?;
    let mut directory = vec![0; length as usize];
    file.read_exact(&mut directory).map_err(|_| fail)?;
    let mut cursor = 0usize;
    let mut manifest = None;
    for _ in 0..count {
        let h = directory.get(cursor..cursor + 46).ok_or(fail)?;
        if h[..4] != *b"PK\x01\x02" || le16(h, 34) != 0 {
            return Err(fail.into());
        }
        let name_len = le16(h, 28) as usize;
        let extra_len = le16(h, 30) as usize;
        let comment_len = le16(h, 32) as usize;
        let next = cursor
            .checked_add(46 + name_len + extra_len + comment_len)
            .ok_or(fail)?;
        if next > directory.len() {
            return Err(fail.into());
        }
        let name = &directory[cursor + 46..cursor + 46 + name_len];
        let local = le32(h, 42) as u64;
        if local.checked_add(30).is_none_or(|end| end > start) {
            return Err(fail.into());
        }
        if name == b"AndroidManifest.xml" {
            if manifest.is_some()
                || le16(h, 8) & 1 != 0
                || !matches!(le16(h, 10), 0 | 8)
                || le32(h, 20) == 0
                || le32(h, 24) == 0
                || le32(h, 24) > 16 * 1024 * 1024
            {
                return Err(fail.into());
            }
            manifest = Some((local, le16(h, 8), le16(h, 10), le32(h, 20) as u64));
        }
        cursor = next;
    }
    if cursor != directory.len() {
        return Err(fail.into());
    }
    let (local, flags, method, compressed) = manifest.ok_or(fail)?;
    file.seek(SeekFrom::Start(local)).map_err(|_| fail)?;
    let mut header = [0; 30];
    file.read_exact(&mut header).map_err(|_| fail)?;
    if header[..4] != *b"PK\x03\x04"
        || le16(&header, 6) != flags
        || le16(&header, 8) != method
        || le16(&header, 26) != 19
    {
        return Err(fail.into());
    }
    let mut name = [0; 19];
    file.read_exact(&mut name).map_err(|_| fail)?;
    if &name != b"AndroidManifest.xml"
        || local
            .checked_add(30 + 19 + le16(&header, 28) as u64)
            .and_then(|v| v.checked_add(compressed))
            .is_none_or(|end| end > start)
    {
        return Err(fail.into());
    }
    Ok(())
}

type Versions = VecDeque<(String, String, String)>;
fn version(file: &mut File, path: &str, before: &str) -> Result<String, String> {
    static CACHE: OnceLock<Mutex<Versions>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(VecDeque::new()));
    if let Some((_, _, version)) = cache
        .lock()
        .map_err(|_| CHANGED)?
        .iter()
        .find(|(p, s, _)| p == path && s == before)
    {
        return Ok(version.clone());
    }
    let mut hash = Sha256::new();
    hash.update(before.as_bytes());
    file.seek(SeekFrom::Start(0)).map_err(|_| CHANGED)?;
    let mut buffer = [0; 128 * 1024];
    let mut total = 0u64;
    loop {
        let used = file.read(&mut buffer).map_err(|_| CHANGED)?;
        if used == 0 {
            break;
        }
        total += used as u64;
        if total > MAX_APK {
            return Err(CHANGED.into());
        }
        hash.update(&buffer[..used]);
    }
    if stamp(file)? != before {
        return Err(CHANGED.into());
    }
    let value = hex(hash.finalize());
    let mut entries = cache.lock().map_err(|_| CHANGED)?;
    entries.retain(|(p, _, _)| p != path);
    entries.push_back((path.to_owned(), before.to_owned(), value.clone()));
    while entries.len() > 8 {
        entries.pop_front();
    }
    Ok(value)
}

fn chunk(
    thread: &str,
    reference: &str,
    raw: &str,
    offset: u64,
    expected: &str,
) -> Result<Value, String> {
    let path = local_path(raw)?;
    let mut opened = open_local(path)?;
    let before = stamp(&opened.file)?;
    let size = opened.file.metadata().map_err(|_| CHANGED)?.len();
    if offset > size {
        return Err("Vị trí vượt quá kích thước tệp".into());
    }
    if crate::display::file_links::kind(raw) == Some("apk") {
        apk_zip(&mut opened.file, size)?;
    }
    let version = version(&mut opened.file, raw, &before)?;
    if !expected.is_empty() && expected != version {
        return Err(CHANGED.into());
    }
    opened
        .file
        .seek(SeekFrom::Start(offset))
        .map_err(|_| CHANGED)?;
    let mut data = vec![0; (size - offset).min(CHUNK) as usize];
    opened.file.read_exact(&mut data).map_err(|_| CHANGED)?;
    if stamp(&opened.file)? != before {
        return Err(CHANGED.into());
    }
    // Reopen from the original local path with the same no-follow rules so a
    // replacement between chunks cannot silently serve an unlinked old file.
    if stamp(&open_local(path)?.file)? != before {
        return Err(CHANGED.into());
    }
    Ok(
        json!({"thread":thread,"ref":reference,"offset":offset,"version":version,"size":size,"data":STANDARD.encode(data)}),
    )
}

#[cfg(test)]
mod linked_image_tests {
    use super::*;

    #[test]
    fn linked_image_authority_is_exact_assistant_prose_not_user_or_tool_text() {
        let path = "D:/Temp/sample-output/screen.png";
        let markdown = format!("[Ảnh gameplay](/{path})");
        let row = |author: &str, body: String, kind: &str| {
            (author.into(), body, kind.into(), String::new())
        };
        let wanted = reference(path);
        assert_eq!(
            authorized_image_path(&[row("Codex", markdown.clone(), "")], &wanted),
            Some(path.into())
        );
        for row in [
            row("Bạn", markdown.clone(), ""),
            row("Codex", markdown.clone(), "action"),
            row("Codex", markdown.clone(), "communication"),
            row("Codex", format!("```\n{markdown}\n```"), ""),
            row("Codex", "[web](https://example.com/a.png)".into(), ""),
        ] {
            assert!(authorized_image_path(&[row], &wanted).is_none());
        }
        assert!(
            authorized_image_path(&[row("Codex", markdown, "")], &reference("C:/other.png"))
                .is_none()
        );
    }

    #[test]
    fn linked_image_local_reader_fails_closed_and_keeps_missing_file_fallback() {
        let path = {
            let dir = std::env::temp_dir();
            #[cfg(target_os = "macos")]
            let dir = dir.canonicalize().unwrap();
            dir.join(format!("claudex-linked-{}.png", uuid::Uuid::new_v4()))
        };
        let raw = path.to_string_lossy().replace('\\', "/");
        let bytes = b"bounded bytes; codec validation happens before preview";
        std::fs::write(&path, bytes).unwrap();
        let got = image_bytes(&raw);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(got.unwrap(), bytes);
        assert!(image_bytes(&raw).is_err());
        for raw in [
            "https://example.com/a.png",
            "//server/share/a.png",
            "C:/x/../a.png",
            "C:/x/a.pdf",
        ] {
            assert!(image_bytes(raw).is_err(), "{raw}");
        }
    }
}
