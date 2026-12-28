//! One set of chat pictures on the computer and its phones.
//!
//! A picture is dated by its file, and one taken down leaves an empty file with
//! its date, so whichever side changed it last is the one both end up with.
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// When each picture was set or taken down, in ms, and whether it is there.
pub type Held = BTreeMap<String, (u64, bool)>;

const LARGEST: usize = 1024 * 1024;
// A relay may carry some 45 KB a second, and nothing else should wait on it.
const AT_ONCE: usize = 128 * 1024;

static ROOT: OnceLock<PathBuf> = OnceLock::new();
static WRITER: Mutex<()> = Mutex::new(());

/// Where this machine keeps them, for the requests of its phones.
pub fn keep(root: &Path) {
    let _ = ROOT.set(root.to_owned());
}

fn is_key(key: &str) -> bool {
    key.len() == 64
        && key
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn ms(at: SystemTime) -> u64 {
    at.duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

pub fn read(root: &Path) -> Held {
    let mut held = Held::new();
    for entry in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let (key, there) = match name.rsplit_once('.') {
            Some((key, "png")) => (key, true),
            Some((key, "gone")) => (key, false),
            _ => continue,
        };
        let Some(at) = entry
            .metadata()
            .ok()
            .filter(|meta| meta.is_file() && meta.len() <= LARGEST as u64)
            .and_then(|meta| meta.modified().ok())
            .filter(|_| is_key(key))
        else {
            continue;
        };
        let now = (ms(at), there);
        let kept = held.entry(key.to_owned()).or_insert(now);
        *kept = (*kept).max(now);
    }
    held
}

/// The same on both sides once they hold the same pictures.
pub fn mark(held: &Held) -> String {
    let mut sum = Sha256::new();
    for (key, (at, there)) in held {
        sum.update(format!("{key} {at} {there}\n"));
    }
    sum.finalize()[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn kept_mark() -> Option<String> {
    ROOT.get().map(|root| mark(&read(root)))
}

/// Set a picture or, with none, take it down. One that comes from the other
/// side keeps its date and gives way to a later one here; a change made here
/// is always the latest, even where the two clocks disagree.
pub fn put(root: &Path, key: &str, png: Option<&[u8]>, at: Option<u64>) -> std::io::Result<bool> {
    let _one = WRITER.lock().unwrap_or_else(|e| e.into_inner());
    let new = png.is_some();
    let before = read(root).get(key).copied();
    let at = match (at, before) {
        (Some(at), Some(before)) if (at, new) <= before => return Ok(false),
        (Some(at), _) => at,
        (None, before) => ms(SystemTime::now()).max(before.map_or(0, |(at, _)| at + 1)),
    };
    std::fs::create_dir_all(root)?;
    let part = root.join(format!("{}.tmp", uuid::Uuid::new_v4()));
    let (here, other) = if new {
        ("png", "gone")
    } else {
        ("gone", "png")
    };
    let done = (|| {
        std::fs::write(&part, png.unwrap_or_default())?;
        std::fs::File::options()
            .write(true)
            .open(&part)?
            .set_modified(UNIX_EPOCH + Duration::from_millis(at))?;
        std::fs::rename(&part, root.join(format!("{key}.{here}")))?;
        match std::fs::remove_file(root.join(format!("{key}.{other}"))) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    })();
    if done.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    done.map(|_| true)
}

fn sound(png: &[u8]) -> bool {
    png.len() <= LARGEST
        && image::ImageReader::with_format(std::io::Cursor::new(png), image::ImageFormat::Png)
            .into_dimensions()
            .is_ok_and(|size| size == (192, 192))
}

/// Far enough for clocks that disagree, and no date a file cannot carry.
fn sane(at: u64) -> bool {
    at <= ms(SystemTime::now()) + 366 * 24 * 3600 * 1000
}

fn wire(root: &Path, key: &str, at: u64, there: bool) -> Option<Value> {
    let png = match there {
        true => Some(STANDARD.encode(std::fs::read(root.join(format!("{key}.png"))).ok()?)),
        false => None,
    };
    Some(json!({"key":key,"at":at,"png":png}))
}

fn take(root: &Path, item: &Value) -> Result<bool, &'static str> {
    let bad = "Ảnh đại diện không hợp lệ";
    let key = item["key"].as_str().filter(|key| is_key(key)).ok_or(bad)?;
    let at = item["at"].as_u64().filter(|at| sane(*at)).ok_or(bad)?;
    let png = match &item["png"] {
        Value::Null => None,
        Value::String(text) if text.len() <= LARGEST * 4 / 3 + 4 => {
            Some(STANDARD.decode(text).map_err(|_| bad)?)
        }
        _ => return Err(bad),
    };
    if png.as_deref().is_some_and(|png| !sound(png)) {
        return Err(bad);
    }
    put(root, key, png.as_deref(), Some(at)).map_err(|_| "Không lưu được ảnh đại diện")
}

/// What the other side lacks, a few at a time, and what it has that we lack.
fn compare(root: &Path, known: &Value) -> Value {
    let held = read(root);
    let theirs = |key: &str| {
        let said = &known[key];
        Some((said[0].as_u64()?, said[1].as_bool()?))
    };
    let (mut items, mut size, mut more) = (Vec::new(), 0, false);
    for (key, now) in &held {
        if theirs(key).is_some_and(|said| said >= *now) {
            continue;
        }
        if size >= AT_ONCE {
            more = true;
            break;
        }
        if let Some(item) = wire(root, key, now.0, now.1) {
            size += item["png"].as_str().map_or(0, str::len);
            items.push(item);
        }
    }
    let want: Vec<_> = known
        .as_object()
        .into_iter()
        .flatten()
        .map(|(key, _)| key)
        .filter(|key| is_key(key) && theirs(key) > held.get(*key).copied())
        .collect();
    json!({"items":items,"want":want,"more":more})
}

pub fn reply(request: &Value) -> Value {
    match ROOT.get() {
        Some(root) => compare(root, &request["known"]),
        None => json!({"error":"Chưa sẵn sàng"}),
    }
}

pub fn accept(request: &Value) -> Value {
    match ROOT
        .get()
        .ok_or("Chưa sẵn sàng")
        .and_then(|root| take(root, request))
    {
        Ok(_) => json!({"ok":true}),
        Err(error) => json!({"ok":false,"error":error}),
    }
}

/// Bring both sides together. Gives the pictures that changed here.
fn exchange(
    root: &Path,
    ask: &dyn Fn(&Value) -> Result<Value, String>,
    got: &mut HashSet<String>,
) -> Result<(), String> {
    loop {
        let held = read(root);
        let known: serde_json::Map<_, _> = held
            .iter()
            .map(|(key, (at, there))| (key.clone(), json!([at, there])))
            .collect();
        let reply = ask(&json!({"action":"avatars","known":known}))?;
        let items = reply["items"].as_array().ok_or("Trả lời không hợp lệ")?;
        let mut kept = 0;
        for item in items {
            if take(root, item) == Ok(true) {
                got.extend(item["key"].as_str().map(str::to_owned));
                kept += 1;
            }
        }
        // One that cannot be kept here would be sent again for ever.
        if reply["more"] == true && kept > 0 {
            continue;
        }
        for key in reply["want"].as_array().into_iter().flatten() {
            let Some((key, (at, there))) = key.as_str().and_then(|key| held.get_key_value(key))
            else {
                continue;
            };
            if let Some(mut item) = wire(root, key, *at, *there) {
                item["action"] = json!("avatar_set");
                ask(&item)?;
            }
        }
        return Ok(());
    }
}

/// One exchange at a time, and none again for the same two sides.
pub fn settle(
    root: PathBuf,
    ours: String,
    theirs: String,
    ask: impl Fn(&Value) -> Result<Value, String> + Send + 'static,
    done: impl FnOnce(HashSet<String>) + Send + 'static,
) {
    static STATE: Mutex<(bool, Option<(String, String)>)> = Mutex::new((false, None));
    let pair = (ours, theirs);
    {
        let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
        if state.0 || state.1.as_ref() == Some(&pair) {
            return;
        }
        state.0 = true;
    }
    std::thread::spawn(move || {
        let mut got = HashSet::new();
        let result = exchange(&root, &ask, &mut got);
        eprintln!(
            "claudex_native_ui: pictures took={} ok={}",
            got.len(),
            result.is_ok()
        );
        if !got.is_empty() {
            done(got);
        }
        let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
        state.0 = false;
        if result.is_ok() {
            state.1 = Some(pair);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(shade: u8) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(192, 192, image::Rgba([shade, 1, 2, 255]))
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    struct Side(PathBuf);
    impl Side {
        fn new() -> Self {
            Self(std::env::temp_dir().join(format!("claudex-avatars-{}", uuid::Uuid::new_v4())))
        }
        fn set(&self, key: &str, png: Option<&[u8]>) {
            assert!(put(&self.0, key, png, None).unwrap());
        }
        fn png(&self, key: &str) -> Option<Vec<u8>> {
            std::fs::read(self.0.join(format!("{key}.png"))).ok()
        }
        fn sync(&self, host: &Side) -> usize {
            let host = host.0.clone();
            let mut got = HashSet::new();
            exchange(
                &self.0,
                &move |body| {
                    Ok(match body["action"].as_str() {
                        Some("avatars") => compare(&host, &body["known"]),
                        _ => json!({"ok":take(&host, body).is_ok()}),
                    })
                },
                &mut got,
            )
            .unwrap();
            got.len()
        }
    }
    impl Drop for Side {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn both_sides_end_with_the_latest_of_each_picture() {
        let (phone, host) = (Side::new(), Side::new());
        let (a, b, c) = ("a".repeat(64), "b".repeat(64), "c".repeat(64));
        host.set(&a, Some(&png(1)));
        phone.set(&b, Some(&png(2)));
        assert_eq!(phone.sync(&host), 1);
        assert_eq!(phone.png(&a), Some(png(1)));
        assert_eq!(host.png(&b), Some(png(2)));
        assert_eq!(mark(&read(&phone.0)), mark(&read(&host.0)));

        // Changed there, taken down here: each reaches the other.
        host.set(&a, Some(&png(3)));
        phone.set(&b, None);
        host.set(&c, None);
        phone.sync(&host);
        assert_eq!(phone.png(&a), Some(png(3)));
        assert_eq!(host.png(&b), None);
        assert_eq!(mark(&read(&phone.0)), mark(&read(&host.0)));
        assert_eq!(phone.sync(&host), 0);

        // Set again after it was taken down.
        host.set(&b, Some(&png(4)));
        phone.sync(&host);
        assert_eq!(phone.png(&b), Some(png(4)));
        assert_eq!(mark(&read(&phone.0)), mark(&read(&host.0)));
    }

    #[test]
    fn many_pictures_come_over_several_replies() {
        let (phone, host) = (Side::new(), Side::new());
        let mut noise = image::RgbaImage::new(192, 192);
        let mut seed = 7u32;
        for pixel in noise.pixels_mut() {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            pixel.0 = seed.to_le_bytes();
        }
        let mut big = std::io::Cursor::new(Vec::new());
        noise.write_to(&mut big, image::ImageFormat::Png).unwrap();
        for n in 0..5 {
            host.set(&format!("{n:064x}"), Some(big.get_ref()));
        }
        assert!(compare(&host.0, &json!({}))["more"] == true);
        assert_eq!(phone.sync(&host), 5);
        assert_eq!(mark(&read(&phone.0)), mark(&read(&host.0)));
    }

    #[test]
    fn a_change_here_is_later_than_a_clock_that_runs_ahead() {
        let side = Side::new();
        let key = "d".repeat(64);
        let ahead = ms(SystemTime::now()) + 3_600_000;
        assert!(put(&side.0, &key, Some(&png(1)), Some(ahead)).unwrap());
        side.set(&key, None);
        assert_eq!(read(&side.0)[&key], (ahead + 1, false));
        assert!(!put(&side.0, &key, Some(&png(1)), Some(ahead)).unwrap());
    }

    #[test]
    fn nothing_but_a_picture_under_its_own_name_is_kept() {
        let side = Side::new();
        let ok = STANDARD.encode(png(1));
        let key = "e".repeat(64);
        for bad in [
            json!({"key":"../x","at":1,"png":ok}),
            json!({"key":key,"at":u64::MAX,"png":ok}),
            json!({"key":key,"at":1,"png":STANDARD.encode(b"no picture")}),
            json!({"key":key,"at":1,"png":7}),
            json!({"key":key,"png":ok}),
        ] {
            assert!(take(&side.0, &bad).is_err());
        }
        assert!(read(&side.0).is_empty());
        assert_eq!(
            take(&side.0, &json!({"key":key,"at":1000,"png":ok})),
            Ok(true)
        );
    }
}
