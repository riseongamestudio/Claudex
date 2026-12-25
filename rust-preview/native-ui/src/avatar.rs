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
        let raw = serde_json::json!({"text":text,"color":format!("#{color:06x}"),"flip":flip});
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
type Changed = Box<dyn Fn(&str)>;
#[derive(Default)]
struct Photos {
    root: PathBuf,
    present: HashSet<String>,
    cache: HashMap<String, slint::Image>,
    changed: Option<Changed>,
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
pub fn bind(ui: &crate::App, base: PathBuf, changed: impl Fn(&str) + 'static) {
    let root = base.join("avatars-v1");
    let present = std::fs::read_dir(&root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let k = name.strip_suffix(".png")?;
            (k.len() == 64 && k.bytes().all(|b| b.is_ascii_hexdigit())).then(|| k.to_owned())
        })
        .collect();
    PHOTOS.set(Photos {
        root,
        present,
        cache: Default::default(),
        changed: Some(Box::new(changed)),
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
    let dest = root.join(format!("{}.png", key(id)));
    let Some(source) = source else {
        return match std::fs::remove_file(dest) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err("Không xóa được ảnh cũ".into()),
        };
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
    std::fs::create_dir_all(root).map_err(|_| fail)?;
    let tmp = root.join(format!("{}.tmp", uuid::Uuid::new_v4()));
    if square
        .save_with_format(&tmp, image::ImageFormat::Png)
        .is_err()
        || std::fs::rename(&tmp, dest).is_err()
    {
        let _ = std::fs::remove_file(tmp);
        return Err(fail.into());
    }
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
            PHOTOS.with_borrow_mut(|s| {
                let k = key(&id);
                s.cache.remove(&k);
                if source.is_some() {
                    s.present.insert(k);
                } else {
                    s.present.remove(&k);
                }
                if let Some(cb) = &s.changed {
                    cb(&id)
                }
            });
            ui.set_avatar_revision(ui.get_avatar_revision().wrapping_add(1));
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
