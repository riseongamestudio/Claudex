//! Read-only media from catalog-bound genuine user rollout records.
//! No RPC path, URL fetch or arbitrary disk access. Inline pictures come from
//! user/tool records; linked pictures use the same history-authorized, no-follow
//! local file reader as downloads and return only bounded decoded pixels.
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::io::{BufRead, Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

const CHUNK: usize = 256 * 1024;
const MAX_METADATA: usize = 16 * 1024 * 1024;

pub(crate) fn inline_url(value: &Value) -> Option<&str> {
    if value["type"] != "input_image" {
        return None;
    }
    let url = value["image_url"].as_str()?;
    let (head, body) = url.split_once(',')?;
    (matches!(
        head,
        "data:image/png;base64"
            | "data:image/jpeg;base64"
            | "data:image/gif;base64"
            | "data:image/webp;base64"
    ) && !body.is_empty())
    .then_some(url)
}

/// Names a picture sent to Claude from here, as the URL of a block. No picture's own data
/// begins this way, and only a name `message` in `claude_host` gives is taken.
pub(crate) fn kept_url(path: &str) -> Option<String> {
    let rest = Path::new(path).strip_prefix(kept_folder()?).ok()?;
    let name = rest.to_str()?.replace('\\', "/");
    let kind = match name.rsplit_once('.')?.1 {
        "jpg" => "jpeg",
        kind @ ("png" | "gif" | "webp") => kind,
        _ => return None,
    };
    let url = format!("data:image/{kind};base64,@{name}");
    kept_path(&url)?.is_file().then_some(url)
}
fn kept_folder() -> Option<PathBuf> {
    #[cfg(test)]
    return Some(std::env::temp_dir().join("claudex-kept-pictures"));
    #[cfg(not(test))]
    crate::claude_host::picture_folder()
}
fn kept_path(url: &str) -> Option<PathBuf> {
    let (folder, name) = url.split_once(",@")?.1.split_once('/')?;
    let (number, kind) = name.strip_prefix("anh-")?.split_once('.')?;
    let plain =
        |s: &str| !s.is_empty() && s.len() < 8 && s.bytes().all(|b| b.is_ascii_alphanumeric());
    (uuid::Uuid::parse_str(folder).is_ok() && plain(number) && plain(kind))
        .then(|| kept_folder().map(|root| root.join(folder).join(name)))?
}
/// The picture such a URL names, encoded as if it had been in the record; None for any other.
pub(crate) fn kept(url: &str) -> Option<Result<String, String>> {
    let path = kept_path(url)?;
    let read = || {
        let link = std::fs::symlink_metadata(&path).map_err(|_| "Ảnh không còn trên máy tính")?;
        if !link.is_file() || link.len() > 32 * 1024 * 1024 {
            return Err("Ảnh vượt giới hạn xem trước".to_owned());
        }
        let bytes = std::fs::read(&path).map_err(|_| "Không đọc được ảnh")?;
        Ok(STANDARD.encode(bytes))
    };
    Some(read())
}

/// The blocks of a record that may hold pictures: a user message or the result
/// of a tool call. Assistant text and hidden reasoning are never a source.
pub(crate) fn pictures(record: &Value) -> Option<&Vec<Value>> {
    let payload = &record["payload"];
    if record["type"] != "response_item" {
        return None;
    }
    match payload["type"].as_str()? {
        "message" if payload["role"] == "user" && payload["channel"] != "analysis" => {
            payload["content"].as_array()
        }
        "function_call_output" | "custom_tool_call_output" => payload["output"].as_array(),
        _ => None,
    }
}

pub(crate) fn clipboard_name(name: &str) -> bool {
    name.strip_prefix("codex-clipboard-")
        .and_then(|value| value.strip_suffix(".png"))
        .is_some_and(|value| uuid::Uuid::parse_str(value).is_ok())
}

pub(super) fn dispatch(request: &Value) -> Result<Value, String> {
    if request["action"] == "photo" && request.get("ref").is_some() {
        return linked_photo(request);
    }
    let thread = request["thread"].as_str().ok_or("Thiếu phiên")?;
    super::valid_thread(thread)?;
    // Native history has always used display-row indices. Do not reinterpret
    // the peer's pos as a byte offset or accept any supplied filesystem path.
    let pos = request["pos"]
        .as_u64()
        .and_then(|value| usize::try_from(value).ok())
        .ok_or("Thiếu vị trí tin")?;
    let at = request["media_at"].as_u64();
    let (path, offset) = super::remote_history::media_source(thread, pos, at)?;
    let mut input = reader(&path, offset)?;
    let mut spans = Spans::default();
    let mut line = Vec::new();
    let (_, complete) =
        record(&mut input, &mut line, Some(&mut spans)).map_err(|error| error.to_string())?;
    if !complete {
        return Err("Tin gốc chưa hoàn tất".into());
    }
    let record: Value = serde_json::from_slice(&line).map_err(|_| "Không đọc được tin gốc")?;
    let record = crate::data::claude::native(record);
    let content = pictures(&record).ok_or("Tin không có ảnh")?;
    if request["action"] == "photo" {
        let (first, single) = photo_window(request)?;
        let mut images = Vec::new();
        let mut used = 0usize;
        let mut next = None;
        for (index, url) in content
            .iter()
            .filter_map(inline_url)
            .enumerate()
            .skip(first)
        {
            let (prefix, encoded) = url.split_once(',').ok_or("Ảnh không hợp lệ")?;
            let file = kept(url).transpose()?;
            let encoded = file.as_deref().unwrap_or(encoded);
            let span = spans.range(url);
            let size = span.map_or(encoded.len(), |(_, length)| length);
            if size
                > if single {
                    8 * 1024 * 1024 * 4 / 3 + 4
                } else {
                    64 * 1024 * 1024
                }
            {
                return Err("Ảnh vượt giới hạn xem trước".into());
            }
            if !images.is_empty()
                && (used.saturating_add(size) > 8 * 1024 * 1024 || images.len() >= 12)
            {
                next = Some(index);
                break;
            }
            let encoded = if let Some((start, length)) = span {
                input
                    .seek(SeekFrom::Start(offset + start))
                    .map_err(|_| "Tin đã thay đổi")?;
                let mut bytes = vec![0; length];
                input
                    .read_exact(&mut bytes)
                    .map_err(|_| "Tin đã thay đổi")?;
                String::from_utf8(bytes).map_err(|_| "Dữ liệu ảnh không hợp lệ")?
            } else {
                encoded.to_owned()
            };
            let bytes = STANDARD
                .decode(&encoded)
                .map_err(|_| "Dữ liệu ảnh không hợp lệ")?;
            if single && (bytes.is_empty() || bytes.len() > 8 * 1024 * 1024) {
                return Err("Ảnh vượt giới hạn xem trước".into());
            }
            let valid = match prefix {
                "data:image/png;base64" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
                "data:image/jpeg;base64" => bytes.starts_with(&[0xff, 0xd8, 0xff]),
                "data:image/gif;base64" => {
                    bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")
                }
                "data:image/webp;base64" => {
                    bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP".as_slice())
                }
                _ => false,
            };
            if !valid {
                return Err("Nội dung không khớp định dạng ảnh".into());
            }
            used += size;
            images.push(format!("{prefix},{encoded}"));
            if single {
                break;
            }
        }
        if images.is_empty() {
            return Err("Không tìm thấy ảnh trong tin này".into());
        }
        return Ok(if single {
            json!({"thread":thread,"pos":pos,"index":first,"images":images,"next":null})
        } else {
            json!({"images":images,"next":next})
        });
    }
    // The header below names a file on disk, so only the user may have written it.
    if record["payload"]["type"] != "message" {
        return Err("Chỉ xem video do người dùng đính kèm".into());
    }
    let index = request["index"]
        .as_u64()
        .filter(|index| *index < 256)
        .and_then(|value| usize::try_from(value).ok())
        .ok_or("Thiếu chỉ số video")?;
    let text = content
        .iter()
        .filter(|part| part["type"] == "input_text")
        .filter_map(|part| part["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let header = text
        .trim_start()
        .strip_prefix("# Files mentioned by the user:")
        .and_then(|body| body.split_once("## My request:").map(|(head, _)| head))
        .ok_or("Tin gốc không có tệp đính kèm")?;
    let has_images = content.iter().any(|part| inline_url(part).is_some());
    let (name, path) = header
        .lines()
        .filter_map(|line| line.strip_prefix("## ")?.split_once(": "))
        .filter(|(name, _)| !has_images || !clipboard_name(name))
        .nth(index)
        .ok_or("Không tìm thấy video đính kèm")?;
    Ok(json!({"video":video(Path::new(path), name, thread)?}))
}

#[cfg(any(windows, target_os = "macos"))]
fn linked_photo(request: &Value) -> Result<Value, String> {
    let thread = request["thread"].as_str().ok_or("Thiếu phiên")?;
    let reference = request["ref"].as_str().ok_or("Thiếu mã ảnh")?;
    let bytes = super::apk_host::linked_image_bytes(thread, reference)?;
    let pixels = crate::desktop_photos::linked_bytes(&bytes, 3072, false)?;
    let mut encoded = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(pixels)
        .write_to(&mut encoded, image::ImageFormat::Png)
        .map_err(|_| "Không mã hoá được ảnh xem trước")?;
    if encoded.get_ref().len() > 8 * 1024 * 1024 {
        return Err("Ảnh vượt giới hạn xem trước".into());
    }
    Ok(
        json!({"thread":thread,"ref":reference,"images":[format!("data:image/png;base64,{}",STANDARD.encode(encoded.into_inner()))],"next":null}),
    )
}
#[cfg(not(any(windows, target_os = "macos")))]
fn linked_photo(_: &Value) -> Result<Value, String> {
    Err("Máy tính chưa hỗ trợ ảnh liên kết".into())
}

/// The opt-in single-image API is explicitly scoped; legacy pagination keeps
/// its existing request and response shape for installed hosts and clients.
fn photo_window(request: &Value) -> Result<(usize, bool), String> {
    let single = match request.get("single") {
        None => false,
        Some(value) => value.as_bool().ok_or("Sai chế độ ảnh")?,
    };
    let first = match request.get("first") {
        None => 0,
        Some(value) => value
            .as_u64()
            .and_then(|value| usize::try_from(value).ok())
            .ok_or("Sai chỉ số ảnh")?,
    };
    if single && (first >= 256 || request["index"].as_u64() != Some(first as u64)) {
        return Err("Sai chỉ số ảnh".into());
    }
    Ok((first, single))
}

fn video(path: &Path, name: &str, thread: &str) -> Result<String, String> {
    if !path.is_absolute()
        || path
            .components()
            .any(|part| matches!(part, Component::ParentDir))
        || path.file_name().and_then(|name| name.to_str()) != Some(name)
        || path.to_string_lossy().contains(['\r', '\n', '\0'])
    {
        return Err("Đường dẫn video không hợp lệ".into());
    }
    let canonical = path.canonicalize().map_err(|_| "Không tìm thấy video")?;
    let mut roots = vec![
        super::base()?.join("rust-preview/received").join(
            uuid::Uuid::parse_str(thread)
                .map_err(|_| "Sai phiên")?
                .to_string(),
        ),
    ];
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        roots.push(
            PathBuf::from(local)
                .join("Packages/Microsoft.ScreenSketch_8wekyb3d8bbwe/TempState/Recordings"),
        );
    }
    if !roots
        .into_iter()
        .filter_map(|root| root.canonicalize().ok())
        .any(|root| canonical.starts_with(root))
    {
        return Err("Video ngoài thư mục đính kèm được phép".into());
    }
    let meta = std::fs::symlink_metadata(path).map_err(|_| "Không đọc được video")?;
    if !meta.is_file()
        || meta.file_type().is_symlink()
        || meta.len() == 0
        || meta.len() > 32 * 1024 * 1024
    {
        return Err("Chỉ xem trước video thường tối đa 32 MiB".into());
    }
    let mime = match path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "ogv" => "video/ogg",
        _ => return Err("Chưa hỗ trợ định dạng video".into()),
    };
    let file = std::fs::File::open(&canonical).map_err(|_| "Không đọc được video")?;
    let mut bytes = Vec::new();
    file.take(32 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Không đọc được video")?;
    if bytes.len() > 32 * 1024 * 1024 {
        return Err("Video vượt giới hạn xem trước".into());
    }
    let valid = match mime {
        "video/mp4" => bytes.get(4..8) == Some(b"ftyp".as_slice()),
        "video/webm" => bytes.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]),
        "video/ogg" => bytes.starts_with(b"OggS"),
        _ => false,
    };
    if !valid {
        return Err("Nội dung không khớp định dạng video".into());
    }
    Ok(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
}

#[derive(Default)]
pub struct Spans {
    nonce: String,
    ranges: Vec<(u64, usize)>,
}

impl Spans {
    pub fn range(&self, url: &str) -> Option<(u64, usize)> {
        if self.nonce.is_empty() {
            return None;
        }
        let index = url
            .split_once(',')?
            .1
            .strip_prefix(&self.nonce)?
            .parse::<usize>()
            .ok()?;
        self.ranges.get(index).copied()
    }
}

pub fn reader(
    path: &std::path::Path,
    pos: u64,
) -> Result<std::io::BufReader<std::fs::File>, String> {
    let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    if pos > 0 {
        f.seek(SeekFrom::Start(pos - 1))
            .map_err(|e| e.to_string())?;
        let mut prev = [0];
        f.read_exact(&mut prev).map_err(|_| "Vị trí không hợp lệ")?;
        if prev[0] != b'\n' {
            return Err("Vị trí không hợp lệ".into());
        }
    }
    Ok(std::io::BufReader::with_capacity(128 * 1024, f))
}

pub(crate) fn discard(reader: &mut impl BufRead, mut used: u64) -> std::io::Result<(u64, bool)> {
    loop {
        let buf = reader.fill_buf()?;
        if buf.is_empty() {
            return Ok((used, false));
        }
        let end = memchr::memchr(b'\n', buf);
        let n = end.map_or(buf.len(), |i| i + 1);
        reader.consume(n);
        used += n as u64;
        if end.is_some() {
            return Ok((used, true));
        }
    }
}

/// Returns consumed bytes and whether the record ended at a newline. A tail
/// being appended must be retried from its beginning, even for large images.
pub fn record(
    reader: &mut impl BufRead,
    line: &mut Vec<u8>,
    mut spans: Option<&mut Spans>,
) -> std::io::Result<(u64, bool)> {
    line.clear();
    let mut used = 0u64;
    let mut scan = 0;
    let mut open = None;
    loop {
        let n = reader.by_ref().take(CHUNK as u64).read_until(b'\n', line)?;
        used += n as u64;
        let done = line.last() == Some(&b'\n');
        if n == 0 || (!done && n < CHUNK) {
            line.clear();
            return Ok((used, false));
        }
        if done && used <= CHUNK as u64 {
            return Ok((used, true));
        }
        // Restrict the match to a JSON key. Escaped examples in message text
        // have a backslash before the closing quote and cannot match.
        static URL: OnceLock<regex::bytes::Regex> = OnceLock::new();
        let url = URL.get_or_init(|| {
            regex::bytes::Regex::new(
                // Codex first, then the two places Claude keeps a picture.
                concat!(
                    r#""image_url"[ \t]{0,32}:[ \t]{0,32}"data:image/(?:png|jpeg|gif|webp);base64,|"#,
                    r#""source":\{"type":"base64",(?:"media_type":"[a-z/]{1,32}",)?"data":"|"#,
                    r#""file":\{(?:"[a-z]{1,16}":"[^"\\]{0,64}",)?"base64":""#,
                ),
            )
            .unwrap()
        });
        loop {
            let (start, raw) = if let Some(pair) = open.take() {
                pair
            } else {
                let Some(found) = url.find_at(line, scan) else {
                    // A key or MIME prefix can straddle the chunk boundary.
                    scan = line.len().saturating_sub(128);
                    break;
                };
                let start = found.end();
                (start, used - (line.len() - start) as u64)
            };
            let end = memchr::memchr3(b'"', b'\\', b'\n', &line[start..]).map(|i| start + i);
            match end {
                None => {
                    line.truncate(start);
                    open = Some((start, raw));
                    break;
                }
                Some(end) => {
                    let size = (used - (line.len() - end) as u64 - raw) as usize;
                    if line[end] != b'"' {
                        // Escaped or malformed bodies cannot be addressed by
                        // plain byte ranges. Never emit a truncated image.
                        if size != end - start {
                            line.clear();
                            if !done {
                                return discard(reader, used);
                            }
                            return Ok((used, true));
                        }
                        scan = end + 1;
                        continue;
                    }
                    if size < 256 && size == end - start {
                        scan = end + 1;
                        continue;
                    }
                    let replacement = if let Some(map) = spans.as_deref_mut() {
                        if map.nonce.is_empty() {
                            map.nonce = uuid::Uuid::new_v4().to_string();
                        }
                        let token = format!("{}{}", map.nonce, map.ranges.len());
                        map.ranges.push((raw, size));
                        token
                    } else {
                        "x".to_owned()
                    };
                    scan = start + replacement.len() + 1;
                    line.splice(start..end, replacement.bytes());
                }
            }
        }
        if line.len() > MAX_METADATA {
            line.clear();
            if !done {
                return discard(reader, used);
            }
        }
        if done {
            return Ok((used, true));
        }
    }
}

#[cfg(test)]
mod photo_request_tests {
    use super::*;

    #[test]
    fn pictures_come_from_the_user_or_a_tool_and_nothing_else() {
        let block = json!([{"type":"input_image"}]);
        for (payload, allowed) in [
            (
                json!({"type":"message","role":"user","content":block}),
                true,
            ),
            (json!({"type":"function_call_output","output":block}), true),
            (
                json!({"type":"custom_tool_call_output","output":block}),
                true,
            ),
            (
                json!({"type":"message","role":"assistant","content":block}),
                false,
            ),
            (
                json!({"type":"message","role":"user","channel":"analysis","content":block}),
                false,
            ),
            (json!({"type":"function_call_output","output":"[]"}), false),
        ] {
            let record = json!({"type":"response_item","payload":payload});
            assert_eq!(pictures(&record).is_some(), allowed, "{record}");
        }
    }

    #[test]
    fn legacy_photo_pagination_is_unchanged() {
        assert_eq!(photo_window(&json!({})).unwrap(), (0, false));
        assert_eq!(photo_window(&json!({"first":1024})).unwrap(), (1024, false));
    }

    #[test]
    fn single_photo_requires_matching_bounded_index() {
        assert_eq!(
            photo_window(&json!({"single":true,"first":3,"index":3})).unwrap(),
            (3, true)
        );
        for request in [
            json!({"single":true,"first":3}),
            json!({"single":true,"first":3,"index":4}),
            json!({"single":true,"first":256,"index":256}),
            json!({"single":"true","first":0,"index":0}),
            json!({"single":true,"first":-1,"index":0}),
        ] {
            assert!(photo_window(&request).is_err());
        }
    }
}
