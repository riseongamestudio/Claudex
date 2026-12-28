//! The sidebar and Android conversation shortcuts use one identity and palette.
//! A title edit changes the monogram but never recolors the conversation.
pub fn identity(id: &str, title: &str) -> (String, u32, bool) {
    const COLORS: [u32; 12] = [
        0x6e3f22, 0x74303c, 0x635018, 0x23593f, 0x6a3156, 0x1f547a, 0x7d3a1c, 0x3a4289, 0x475a1f,
        0x553580, 0x50515a, 0x185b5c,
    ];
    let hash = id.bytes().fold(2166136261u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(16777619)
    });
    let title = title
        .trim()
        .trim_end_matches(" · Cần trả lời")
        .trim_end_matches(" · Đã hoàn thành");
    let mut initials = title
        .split(|c: char| !c.is_alphanumeric())
        .filter_map(|w| w.chars().next())
        .flat_map(char::to_uppercase)
        .take(2)
        .collect::<String>();
    if initials.is_empty() {
        initials = id
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .rev()
            .take(2)
            .collect::<String>()
            .to_ascii_uppercase();
        if initials.is_empty() {
            initials.push('•');
        }
    }
    (
        initials,
        COLORS[hash as usize % COLORS.len()],
        hash & 0x80 != 0,
    )
}

pub fn app_owner(kind: &str) -> &'static str {
    match kind {
        "Claude" | "Claude CLI" => "claude",
        "Desktop" | "Agent" | "CLI" => "codex",
        _ => "",
    }
}

#[cfg(target_os = "android")]
static OWNERS: std::sync::LazyLock<
    std::sync::RwLock<std::collections::HashMap<String, &'static str>>,
> = std::sync::LazyLock::new(Default::default);
#[cfg(target_os = "android")]
pub fn update_owners(rows: &[crate::Session]) {
    let next = rows
        .iter()
        .map(|r| (r.id.to_string(), app_owner(&r.kind)))
        .collect();
    *OWNERS.write().unwrap_or_else(|e| e.into_inner()) = next;
}

pub fn line(item: crate::Session) -> crate::SessionLine {
    let (text, rgb, flip) = identity(&item.id, &item.title);
    crate::SessionLine {
        initial: text.into(),
        tint: slint::Color::from_rgb_u8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8),
        flip,
        item,
        ..Default::default()
    }
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_riseon_cockdex_NativeBubbleBridge_avatar(
    mut env: jni::JNIEnv,
    _: jni::objects::JClass,
    id: jni::objects::JString,
    title: jni::objects::JString,
) -> jni::sys::jstring {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let id: String = env.get_string(&id).ok()?.into();
        let title: String = env.get_string(&title).ok()?.into();
        let (text, color, flip) = identity(&id, &title);
        let owner=OWNERS.read().unwrap_or_else(|e|e.into_inner()).get(&id).copied().unwrap_or("");
        let raw = serde_json::json!({"text":text,"color":format!("#{color:06x}"),"flip":flip,"app_owner":owner});
        Some(env.new_string(raw.to_string()).ok()?.into_raw())
    }))
    .ok()
    .flatten()
    .unwrap_or(std::ptr::null_mut())
}
use sha2::{Digest, Sha256};
use slint::ComponentHandle;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

#[path = "avatar_share.rs"]
pub mod share;
type Changed = Box<dyn Fn(&str)>;
#[derive(Default)]
struct Photos {
    root: PathBuf,
    present: HashSet<String>,
    cache: HashMap<String, slint::Image>,
    changed: Option<Changed>,
    /// What the pictures on disk came to when they were last looked at.
    mark: String,
    windows: Vec<slint::Weak<crate::App>>,
}
thread_local! {static PHOTOS:RefCell<Photos>=RefCell::default();}
fn key(id: &str) -> String {
    Sha256::digest(id.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>()
}
fn photo(id: &str) -> slint::Image {
    PHOTOS.with_borrow_mut(|s| {
        if s.present.is_empty() {
            return Default::default();
        }
        let k = key(id);
        if !s.present.contains(&k) {
            return Default::default();
        }
        if let Some(value) = s.cache.get(&k) {
            return value.clone();
        }
        let read = || {
            let path = s.root.join(format!("{k}.png"));
            let meta = path.symlink_metadata().ok()?;
            if !meta.is_file() || meta.len() > 1024 * 1024 {
                return None;
            }
            let bytes = std::fs::read(&path).ok()?;
            if image::ImageReader::new(std::io::Cursor::new(&bytes))
                .with_guessed_format()
                .ok()?
                .into_dimensions()
                .ok()?
                != (192, 192)
            {
                return None;
            }
            let img = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
                .ok()?
                .into_rgba8();
            Some(slint::Image::from_rgba8(
                slint::SharedPixelBuffer::clone_from_slice(img.as_raw(), 192, 192),
            ))
        };
        let value = read().unwrap_or_default();
        if s.cache.len() >= 96 {
            s.cache.clear();
        }
        s.cache.insert(k, value.clone());
        value
    })
}
fn shown(held: &share::Held) -> HashSet<String> {
    held.iter()
        .filter(|(_, (_, there))| *there)
        .map(|(k, _)| k.clone())
        .collect()
}

/// Show what the disk holds now: another process of this app, or the other
/// machine, may have set or taken down a picture.
pub fn reread() {
    let (windows, told) = PHOTOS.with_borrow_mut(|s| {
        if s.root.as_os_str().is_empty() {
            return Default::default();
        }
        let held = share::read(&s.root);
        let mark = share::mark(&held);
        if s.mark == mark {
            return Default::default();
        }
        s.mark = mark;
        s.present = shown(&held);
        s.cache.clear();
        (s.windows.clone(), true)
    });
    if !told {
        return;
    }
    for ui in windows.iter().filter_map(slint::Weak::upgrade) {
        ui.set_avatar_revision(ui.get_avatar_revision().wrapping_add(1));
    }
}

/// The notices and shortcuts of the chats these pictures belong to.
fn tell(ui: &crate::App, keys: &HashSet<String>) {
    use slint::Model;
    let ids: Vec<_> = ui
        .get_sessions()
        .iter()
        .filter(|row| keys.contains(&key(&row.id)))
        .map(|row| row.id)
        .collect();
    PHOTOS.with_borrow(|s| {
        if let Some(changed) = &s.changed {
            ids.iter().for_each(|id| changed(id));
        }
    });
}

/// Keep the pictures the same as the computer's, whichever side changed one.
/// `mark` is what its pictures come to; an older computer does not say.
#[allow(dead_code)] // Only a phone asks.
pub fn follow(
    ui: &crate::App,
    mark: Option<&str>,
    ask: impl Fn(&serde_json::Value) -> Result<serde_json::Value, String> + Send + 'static,
) {
    reread();
    let Some(theirs) = mark.map(str::to_owned) else {
        return;
    };
    let (root, ours) = PHOTOS.with_borrow(|s| (s.root.clone(), s.mark.clone()));
    if root.as_os_str().is_empty() || ours == theirs {
        return;
    }
    let weak = ui.as_weak();
    share::settle(root, ours, theirs, ask, move |keys| {
        let _ = slint::invoke_from_event_loop(move || {
            reread();
            if let Some(ui) = weak.upgrade() {
                tell(&ui, &keys);
            }
        });
    });
}

pub fn bind(ui: &crate::App, base: PathBuf, changed: impl Fn(&str) + 'static) {
    let root = base.join("avatars-v1");
    share::keep(&root);
    let held = share::read(&root);
    PHOTOS.set(Photos {
        root,
        present: shown(&held),
        cache: Default::default(),
        changed: Some(Box::new(changed)),
        mark: share::mark(&held),
        windows: Vec::new(),
    });
    join(ui);
}
/// The chat the menu is about: one of the list, or the open one.
pub(crate) fn acted(ui: &crate::App) -> slint::SharedString {
    let listed = ui.get_acted_id();
    if listed.is_empty() {
        ui.get_selected_id()
    } else {
        listed
    }
}

/// A window that shows the same pictures.
pub fn join(ui: &crate::App) {
    PHOTOS.with_borrow_mut(|s| {
        s.windows.retain(|window| window.upgrade().is_some());
        s.windows.push(ui.as_weak());
    });
    ui.on_avatar_for(|item, _| {
        let mut entry = line(item);
        entry.photo = photo(&entry.item.id);
        entry
    });
    let weak = ui.as_weak();
    ui.on_reset_avatar(move || {
        if let Some(ui) = weak.upgrade() {
            save(&ui, acted(&ui).to_string(), None);
        }
    });
}
fn write(root: &Path, id: &str, source: Option<&Path>) -> Result<(), String> {
    let Some(source) = source else {
        return share::put(root, &key(id), None, None)
            .map(|_| ())
            .map_err(|_| "Không xóa được ảnh cũ".into());
    };
    let bad = "Chọn ảnh PNG, JPEG, GIF hoặc WebP hợp lệ";
    let src = std::fs::File::open(source).map_err(|_| bad)?;
    if src.metadata().map_err(|_| bad)?.len() > 32 * 1024 * 1024 {
        return Err("Ảnh vượt quá 32 MB".into());
    }
    use image::ImageDecoder;
    let mut reader = image::ImageReader::new(std::io::BufReader::new(src))
        .with_guessed_format()
        .map_err(|_| bad)?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(192 * 1024 * 1024);
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|_| bad)?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 36_000_000 {
        return Err("Kích thước ảnh quá lớn".into());
    }
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = image::DynamicImage::from_decoder(decoder).map_err(|_| bad)?;
    img.apply_orientation(orientation);
    let side = img.width().min(img.height());
    let square = img
        .crop_imm(
            (img.width() - side) / 2,
            (img.height() - side) / 2,
            side,
            side,
        )
        .resize_exact(192, 192, image::imageops::FilterType::Lanczos3);
    let fail = "Không lưu được ảnh đại diện";
    let mut png = std::io::Cursor::new(Vec::new());
    square
        .write_to(&mut png, image::ImageFormat::Png)
        .map_err(|_| fail)?;
    share::put(root, &key(id), Some(png.get_ref()), None).map_err(|_| fail)?;
    Ok(())
}
pub fn save(ui: &crate::App, id: String, source: Option<PathBuf>) {
    if id.is_empty() || ui.get_avatar_busy() {
        return;
    }
    let root = PHOTOS.with_borrow(|state| state.root.clone());
    if root.as_os_str().is_empty() {
        return;
    }
    let weak = ui.as_weak();
    ui.set_avatar_busy(true);
    std::thread::spawn(move || {
        let result = write(&root, &id, source.as_deref());
        #[cfg(target_os = "android")]
        if let Some(file) = &source {
            let _ = std::fs::remove_file(file);
        }
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else { return };
            ui.set_avatar_busy(false);
            if let Err(err) = result {
                if acted(&ui) == id.as_str() {
                    ui.set_avatar_error(err.into());
                }
                return;
            }
            reread();
            PHOTOS.with_borrow(|s| {
                if let Some(changed) = &s.changed {
                    changed(&id);
                }
            });
        });
    });
}
#[cfg(not(target_os = "android"))]
pub fn desktop_picker(ui: &crate::App) {
    let weak = ui.as_weak();
    ui.on_choose_avatar(move || {
        let Some(ui) = weak.upgrade() else { return };
        let id = acted(&ui).to_string();
        if id.is_empty() || ui.get_choosing_file() || ui.get_avatar_busy() {
            return;
        }
        ui.set_choosing_file(true);
        let weak = weak.clone();
        std::thread::spawn(move || {
            let file = rfd::FileDialog::new()
                .set_title("Chọn ảnh đại diện")
                .add_filter("Ảnh", &["png", "jpg", "jpeg", "webp", "gif"])
                .pick_file();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = weak.upgrade() {
                    ui.set_choosing_file(false);
                    if file.is_some() {
                        save(&ui, id, file)
                    }
                }
            });
        });
    });
}
