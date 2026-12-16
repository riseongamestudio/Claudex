//! Keep JSON offsets in file coordinates while skipping large inline image
//! bodies. The index never needs the pixels. Gallery requests read only the
//! selected page from the same file handle after checking the parsed envelope.
use crate::history::Res;
use std::io::{BufRead, Read, Seek, SeekFrom};
use std::sync::OnceLock;

const CHUNK: usize = 256 * 1024;
const MAX_METADATA: usize = 16 * 1024 * 1024;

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

pub fn reader(path: &std::path::Path, pos: u64) -> Res<std::io::BufReader<std::fs::File>> {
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

fn discard(reader: &mut impl BufRead, mut used: u64) -> std::io::Result<(u64, bool)> {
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
                r#""image_url"[ \t]{0,32}:[ \t]{0,32}"data:image/(?:png|jpeg|gif|webp);base64,"#,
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
