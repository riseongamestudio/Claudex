//! Android media transport for the native history surface.
//!
//! History deliberately contains only counts and attachment names.  A media
//! tile carries an opaque reference (`photo:<thread>:@<place>:<index>` or
//! `video:<thread>:@<place>:<index>`; without `@` it is only the number of a row); previews are resolved off the UI thread for loaded pages.  Results are kept in the app-private cache and keyed by the
//! pairing owner as well as the complete reference, so a changed host can
//! never display a stale attachment from another chat or account.

use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::json;
use sha2::{Digest, Sha256};
use slint::android::AndroidApp;
use std::{fs, path::PathBuf, time::Duration};

const MAX_IMAGE: usize = 8 * 1024 * 1024;
const MAX_VIDEO: usize = 32 * 1024 * 1024;

/// Which message it is of. The number of a row means another message once the
/// computer reads the history another way, so nothing is kept under it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Record(u64),
    Row(u64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ref {
    Linked {
        thread: String,
        reference: String,
    },
    Photo {
        thread: String,
        place: Place,
        index: usize,
    },
    Video {
        thread: String,
        place: Place,
        index: usize,
    },
}

pub fn parse(value: &str) -> Option<Ref> {
    if let Some((thread, hash)) = crate::display::linked_images::parse(value) {
        return Some(Ref::Linked {
            thread: thread.to_owned(),
            reference: hash.to_owned(),
        });
    }
    let mut parts = value.split(':');
    let kind = parts.next()?;
    let thread = parts.next()?.to_owned();
    let place = parts.next()?;
    let place = match place.strip_prefix('@') {
        Some(at) => Place::Record(at.parse().ok()?),
        None => Place::Row(place.parse().ok()?),
    };
    let index = parts.next()?.parse::<usize>().ok()?;
    if parts.next().is_some() || uuid::Uuid::parse_str(&thread).is_err() || index >= 256 {
        return None;
    }
    match kind {
        "photo" => Some(Ref::Photo {
            thread,
            place,
            index,
        }),
        "video" => Some(Ref::Video {
            thread,
            place,
            index,
        }),
        _ => None,
    }
}

pub struct Client {
    app: AndroidApp,
    root: PathBuf,
}

impl Client {
    pub fn new(app: AndroidApp) -> Self {
        let kept = app
            .internal_data_path()
            .unwrap_or_default()
            .join("media-cache");
        let root = kept.join("records");
        // Those right in the folder were kept by the number of their row, which
        // came to mean others. The rest go when nobody looked for long.
        const LONG: Duration = Duration::from_secs(30 * 24 * 60 * 60);
        for (folder, all) in [(&kept, true), (&root, false)] {
            for file in fs::read_dir(folder).into_iter().flatten().flatten() {
                let Ok(meta) = file.metadata() else { continue };
                let age = meta.modified().ok().and_then(|at| at.elapsed().ok());
                if meta.is_file() && (all || age.is_some_and(|age| age > LONG)) {
                    let _ = fs::remove_file(file.path());
                }
            }
        }
        let _ = fs::create_dir_all(&root);
        Self { app, root }
    }

    fn cache_path(&self, pairing: &str, reference: &str, extension: &str) -> PathBuf {
        cache_path(&self.root, pairing, reference, extension)
    }

    fn request(&self, pairing: &str, reference: &Ref) -> Result<(Vec<u8>, bool, String), String> {
        if let Ref::Linked { thread, reference } = reference {
            let reply = crate::remote::peer_request_bounded(
                pairing,
                &json!({"action":"photo","thread":thread,"ref":reference}),
                Duration::from_secs(25),
            )?;
            if let Some(error) = reply["error"].as_str() {
                return Err(error.to_owned());
            }
            if reply["thread"] != *thread || reply["ref"] != *reference {
                return Err("Máy tính trả ảnh của tham chiếu khác".into());
            }
            let encoded = reply["images"]
                .as_array()
                .filter(|images| images.len() == 1)
                .and_then(|images| images[0].as_str())
                .ok_or("Máy tính không trả ảnh")?;
            let body = encoded
                .strip_prefix("data:image/png;base64,")
                .ok_or("Định dạng ảnh không hợp lệ")?;
            if body.len() > MAX_IMAGE * 4 / 3 + 4 {
                return Err("Ảnh vượt giới hạn xem trước".into());
            }
            let bytes = STANDARD
                .decode(body)
                .map_err(|_| "Dữ liệu ảnh không hợp lệ")?;
            if bytes.is_empty()
                || bytes.len() > MAX_IMAGE
                || !bytes.starts_with(b"\x89PNG\r\n\x1a\n")
            {
                return Err("Dữ liệu ảnh không hợp lệ".into());
            }
            return Ok((bytes, false, "png".into()));
        }
        let (thread, place, index, video) = match reference {
            Ref::Linked { .. } => unreachable!(),
            Ref::Photo {
                thread,
                place,
                index,
            } => (thread, *place, *index, false),
            Ref::Video {
                thread,
                place,
                index,
            } => (thread, *place, *index, true),
        };
        let pos = match place {
            Place::Record(_) => 0,
            Place::Row(pos) => pos,
        };
        let mut request = if video {
            json!({"action":"video","thread":thread,"session":true,"pos":pos,"index":index})
        } else {
            // Without `single` the host sends every later picture as well.
            json!({"action":"photo","thread":thread,"session":true,"pos":pos,"first":index,"index":index,"single":true})
        };
        if let Place::Record(at) = place {
            request["media_at"] = json!(at);
        }
        let reply =
            crate::remote::peer_request_bounded(pairing, &request, Duration::from_secs(25))?;
        if let Some(error) = reply["error"].as_str() {
            return Err(error.to_owned());
        }
        if video {
            let encoded = reply["video"].as_str().ok_or("Máy tính không trả video")?;
            let (mime, body) = encoded.split_once(',').ok_or("Video không hợp lệ")?;
            if !mime.starts_with("data:video/") || !mime.ends_with(";base64") {
                return Err("Định dạng video không được hỗ trợ".into());
            }
            let data = STANDARD
                .decode(body)
                .map_err(|_| "Dữ liệu video không hợp lệ")?;
            if data.is_empty() || data.len() > MAX_VIDEO {
                return Err("Video vượt giới hạn xem trước".into());
            }
            let ext = if mime.contains("webm") {
                "webm"
            } else if mime.contains("ogg") {
                "ogv"
            } else {
                "mp4"
            };
            return Ok((data, true, ext.into()));
        }
        let encoded = reply["images"]
            .as_array()
            .and_then(|values| values.first())
            .and_then(|v| v.as_str())
            .ok_or("Máy tính không trả ảnh")?;
        let (mime, body) = encoded.split_once(',').ok_or("Ảnh không hợp lệ")?;
        if !mime.starts_with("data:image/") || !mime.ends_with(";base64") {
            return Err("Định dạng ảnh không được hỗ trợ".into());
        }
        let data = STANDARD
            .decode(body)
            .map_err(|_| "Dữ liệu ảnh không hợp lệ")?;
        if data.is_empty() || data.len() > MAX_IMAGE {
            return Err("Ảnh vượt giới hạn xem trước".into());
        }
        Ok((data, false, "png".into()))
    }

    /// A picture shown inside an opened action, sized for the transcript.
    pub fn detail_picture(
        &self,
        pairing: &str,
        reference: &str,
    ) -> Option<crate::tool_details::Picture> {
        let (path, _) = self.media_path(pairing, reference).ok()?;
        let pixels = call_java_thumbnail(&self.app, &path, false, 1080).ok()?;
        Some(Box::new(move || Some(picture(pixels))))
    }

    /// Return a private cache path. Immutable inline records are fetched once;
    /// mutable linked files are revalidated when requested again.
    pub fn media_path(
        &self,
        pairing: &str,
        reference_text: &str,
    ) -> Result<(PathBuf, bool), String> {
        let parsed = parse(reference_text).ok_or("Tham chiếu media không hợp lệ")?;
        let video = matches!(parsed, Ref::Video { .. });
        let ext = if video { "mp4" } else { "png" };
        let path = self.cache_path(pairing, reference_text, ext);
        let immutable = matches!(
            parsed,
            Ref::Photo {
                place: Place::Record(_),
                ..
            } | Ref::Video {
                place: Place::Record(_),
                ..
            }
        );
        // Linked files can be replaced at the same path; opening a viewer
        // revalidates history membership and fetches current bytes from host.
        if immutable && let Ok(meta) = fs::metadata(&path) {
            if meta.is_file()
                && meta.len() > 0
                && meta.len() <= (if video { MAX_VIDEO } else { MAX_IMAGE }) as u64
            {
                return Ok((path, video));
            }
            let _ = fs::remove_file(&path);
        }
        let (bytes, video, actual_ext) = self.request(pairing, &parsed)?;
        let path = self.cache_path(pairing, reference_text, &actual_ext);
        let temp = path.with_extension(format!("{actual_ext}.{}.tmp", uuid::Uuid::new_v4()));
        fs::write(&temp, bytes).map_err(|_| "Không ghi được bộ nhớ media")?;
        fs::rename(&temp, &path).map_err(|_| "Không hoàn tất bộ nhớ media")?;
        Ok((path, video))
    }
}

fn cache_path(root: &std::path::Path, pairing: &str, reference: &str, extension: &str) -> PathBuf {
    let mut hash = Sha256::new();
    hash.update(pairing.trim().as_bytes());
    hash.update([0]);
    hash.update(reference.as_bytes());
    let name = hash
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    root.join(format!("{name}.{extension}"))
}

/// The side of a tile of a message with this many pictures.
fn tile_edge(ui: &crate::App, tiles: usize) -> i32 {
    use slint::ComponentHandle;
    let side = if tiles == 1 { 186.0 } else { 116.0 };
    tile_pixel_edge(side, ui.window().scale_factor())
}

/// The pictures of what is on its way: they are files of this phone still.
fn hydrate_own(ui: &crate::App, app: &AndroidApp) {
    use slint::Model;
    let rows = ui.get_messages();
    let rows = rows.iter().filter(|row| row.local_echo);
    let tiles = rows.map(|row| row.media);
    for tiles in tiles.chain([ui.get_outgoing_message().media]) {
        let edge = tile_edge(ui, tiles.row_count());
        let blank = |tile: &crate::MediaTile| tile.preview.size().width != edge as u32;
        let all = tiles.iter().enumerate();
        let wanted: Vec<_> = all
            .filter(|(_, tile)| parse(&tile.ref_id).is_none() && blank(tile))
            .map(|(at, tile)| (at, tile.ref_id.to_string(), tile.kind == "video"))
            .collect();
        if wanted.is_empty() {
            continue;
        }
        let key = OWN.with_borrow_mut(|own| {
            own.0 += 1;
            let key = own.0;
            own.1.insert(key, tiles);
            key
        });
        let app = app.clone();
        std::thread::spawn(move || {
            for (at, file, video) in wanted {
                let path = std::path::Path::new(&file);
                let Ok(pixels) = call_java_tile_thumbnail(&app, path, video, edge) else {
                    continue;
                };
                let _ = slint::invoke_from_event_loop(move || {
                    let tiles = OWN.with_borrow(|own| own.1.get(&key).cloned());
                    if let Some(tiles) = tiles
                        && let Some(mut tile) = tiles.row_data(at)
                        && tile.ref_id == file.as_str()
                    {
                        tile.preview = picture(pixels);
                        tiles.set_row_data(at, tile);
                    }
                });
            }
            let _ = slint::invoke_from_event_loop(move || {
                OWN.with_borrow_mut(|own| own.1.remove(&key));
            });
        });
    }
}
type Tiles = slint::ModelRc<crate::MediaTile>;
thread_local! {
    /// Those whose pictures are being made, which only the UI thread may hold.
    static OWN: std::cell::RefCell<(u64, std::collections::HashMap<u64, Tiles>)> =
        std::cell::RefCell::default();
}

pub fn bind(
    ui: &crate::App,
    client: std::sync::Arc<Client>,
    pairing: std::sync::Arc<std::sync::Mutex<String>>,
) {
    use slint::{ComponentHandle, Model};
    use std::sync::{Arc, Mutex};
    // Only one preview RPC in flight. The worker drops superseded pages on navigation.
    let (tx, rx) = std::sync::mpsc::channel::<(String, String, Vec<(String, i32)>)>();
    let selected = Arc::new(Mutex::new(String::new()));
    let current = selected.clone();
    let thumb_client = client.clone();
    let owner = pairing.clone();
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        for (id, key, refs) in rx {
            for (reference, edge) in refs {
                if *current.lock().unwrap() != id || *owner.lock().unwrap() != key {
                    break;
                }
                let result = thumb_client
                    .media_path(&key, &reference)
                    .and_then(|(path, video)| {
                        if reference.starts_with("linked:") {
                            call_java_thumbnail(&thumb_client.app, &path, video, edge)
                        } else {
                            call_java_tile_thumbnail(&thumb_client.app, &path, video, edge)
                        }
                    });
                let Ok(data) = result else {
                    eprintln!("claudex_native_ui: media thumbnail unavailable");
                    continue;
                };
                let (weak, owner, key, id) = (weak.clone(), owner.clone(), key.clone(), id.clone());
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = weak.upgrade() else { return };
                    if ui.get_selected_id() != id.as_str() || *owner.lock().unwrap() != key {
                        return;
                    }
                    for row in ui.get_messages().iter() {
                        let current_edge = tile_pixel_edge(
                            if reference.starts_with("linked:") {
                                200.0
                            } else if row.media.row_count() == 1 {
                                186.0
                            } else {
                                116.0
                            },
                            ui.window().scale_factor(),
                        );
                        for (i, mut tile) in row.media.iter().enumerate() {
                            if tile.ref_id != reference.as_str() {
                                continue;
                            }
                            if current_edge != edge {
                                ui.invoke_hydrate_media();
                                return;
                            }
                            tile.preview = picture(data);
                            row.media.set_row_data(i, tile);
                            return;
                        }
                    }
                });
            }
        }
    });
    let weak = ui.as_weak();
    let owner = pairing.clone();
    ui.on_hydrate_media(move || {
        let Some(ui) = weak.upgrade() else { return };
        let id = ui.get_selected_id().to_string();
        *selected.lock().unwrap() = id.clone();
        let scale = ui.window().scale_factor();
        let mut refs = Vec::new();
        for m in ui.get_messages().iter() {
            let edge = tile_pixel_edge(
                if m.media.row_count() == 1 {
                    186.0
                } else {
                    116.0
                },
                scale,
            );
            for t in m.media.iter().filter(|t| parse(&t.ref_id).is_some()) {
                let linked = t.ref_id.starts_with("linked:");
                let edge = if linked {
                    tile_pixel_edge(200.0, scale)
                } else {
                    edge
                };
                let size = t.preview.size();
                if (linked && size.width == 0)
                    || (!linked && (size.width != edge as u32 || size.height != edge as u32))
                {
                    refs.push((t.ref_id.to_string(), edge));
                }
            }
        }
        if !refs.is_empty() {
            let _ = tx.send((id, owner.lock().unwrap().clone(), refs));
        }
    });
    let weak = ui.as_weak();
    let own_app = client.app.clone();
    ui.on_refresh_tiles(move |_| {
        if let Some(ui) = weak.upgrade() {
            hydrate_own(&ui, &own_app);
        }
    });
    let weak = ui.as_weak();
    ui.on_open_media(move |kind, label| {
        let Some(ui) = weak.upgrade() else { return };
        let reference = label.to_string();
        // Only what this phone is sending itself is known by the name of a file.
        let own = |tile: crate::MediaTile| tile.ref_id == label;
        let rows = ui.get_messages();
        let mut sending = rows.iter().filter(|row| row.local_echo);
        if sending.any(|row| row.media.iter().any(own))
            || ui.get_outgoing_message().media.iter().any(own)
        {
            open_own(&ui, &client.app, &kind, &reference);
            return;
        }
        let key = pairing.lock().unwrap().clone();
        let Some(target) = parse(&reference) else {
            ui.set_attachment_notice("Tệp không có sẵn".into());
            return;
        };
        let id = match target {
            Ref::Photo { thread, .. } | Ref::Video { thread, .. } | Ref::Linked { thread, .. } => {
                thread
            }
        };
        if key.is_empty() || ui.get_selected_id() != id.as_str() {
            return;
        }
        ui.set_media_viewer_label(label.clone());
        ui.set_media_viewer_zoom(1.);
        ui.set_media_viewer_kind(kind.clone());
        ui.set_attachment_notice("".into());
        // What this phone has is there at once; only a long way is told of.
        let came = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (late, weak) = (came.clone(), ui.as_weak());
        slint::Timer::single_shot(Duration::from_millis(700), move || {
            if !late.load(std::sync::atomic::Ordering::Relaxed)
                && let Some(ui) = weak.upgrade()
                && ui.get_media_viewer_label() == label
            {
                ui.set_attachment_notice("Đang tải từ máy tính…".into());
            }
        });
        let (client, owner, weak) = (client.clone(), pairing.clone(), ui.as_weak());
        std::thread::spawn(move || {
            let result = client
                .media_path(&key, &reference)
                .and_then(|(path, video)| {
                    if video {
                        Ok((path, None))
                    } else {
                        call_java_thumbnail(&client.app, &path, false, 2048)
                            .map(|pixels| (path, Some(pixels)))
                    }
                });
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = weak.upgrade() else { return };
                if *owner.lock().unwrap() != key
                    || ui.get_selected_id() != id.as_str()
                    || ui.get_media_viewer_label() != reference.as_str()
                {
                    return;
                }
                came.store(true, std::sync::atomic::Ordering::Relaxed);
                ui.set_attachment_notice("".into());
                match result {
                    Ok((_, Some(pixels))) => {
                        ui.set_media_viewer_image(picture(pixels));
                        ui.set_media_viewer_visible(true);
                    }
                    Ok((path, None)) => {
                        if let Err(e) = call_java_play(&client.app, &path) {
                            ui.set_attachment_notice(e.into());
                        }
                    }
                    Err(e) => ui.set_attachment_notice(e.into()),
                }
            });
        });
    });
}

/// Shows a file of this phone that is yet to be sent.
pub(crate) fn open_own(ui: &crate::App, app: &AndroidApp, kind: &str, file: &str) {
    use slint::ComponentHandle;
    let path = PathBuf::from(file);
    if kind == "video" {
        if let Err(e) = call_java_play(app, &path) {
            ui.set_attachment_notice(e.into());
        }
        return;
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    ui.set_media_viewer_kind("image".into());
    ui.set_media_viewer_label(name.as_ref().into());
    ui.set_media_viewer_zoom(1.);
    let (app, weak) = (app.clone(), ui.as_weak());
    std::thread::spawn(move || {
        let pixels = call_java_thumbnail(&app, &path, false, 2048);
        let _ = weak.upgrade_in_event_loop(move |ui| match pixels {
            Ok(pixels) => {
                ui.set_media_viewer_image(picture(pixels));
                ui.set_media_viewer_visible(true);
            }
            Err(_) => ui.set_attachment_notice("Không mở được ảnh".into()),
        });
    });
}

pub(crate) fn call_java_play(app: &AndroidApp, path: &std::path::Path) -> Result<(), String> {
    use jni::{
        JavaVM,
        objects::{JObject, JValue},
    };
    unsafe {
        let vm = JavaVM::from_raw(app.vm_as_ptr() as *mut _).map_err(|e| e.to_string())?;
        let mut env = vm.attach_current_thread().map_err(|e| e.to_string())?;
        let activity = JObject::from_raw(app.activity_as_ptr() as *mut _);
        let application = env
            .call_method(
                &activity,
                "getApplication",
                "()Landroid/app/Application;",
                &[],
            )
            .and_then(|v| v.l())
            .map_err(|e| e.to_string())?;
        let value = env
            .new_string(path.to_string_lossy().as_ref())
            .map_err(|e| e.to_string())?;
        env.call_method(
            &application,
            "playVideo",
            "(Landroid/app/Activity;Ljava/lang/String;)V",
            &[
                JValue::Object(&activity),
                JValue::Object(&JObject::from(value)),
            ],
        )
        .map_err(|e| e.to_string())?;
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_clear();
            return Err("Không mở được trình phát video".into());
        }
    }
    Ok(())
}

pub(crate) fn call_java_thumbnail(
    app: &AndroidApp,
    path: &std::path::Path,
    video: bool,
    edge: i32,
) -> Result<Pixels, String> {
    call_java_image(app, path, video, edge, "mediaThumbnail")
}

/// Exact physical-pixel square for chat/draft tiles; never the fullscreen path.
pub(crate) fn tile_pixel_edge(logical_edge: f32, scale: f32) -> i32 {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    (logical_edge * scale).ceil().clamp(1.0, 768.0) as i32
}

pub(crate) fn call_java_tile_thumbnail(
    app: &AndroidApp,
    path: &std::path::Path,
    video: bool,
    edge: i32,
) -> Result<Pixels, String> {
    call_java_image(app, path, video, edge, "mediaTileThumbnail")
}

type Pixels = slint::SharedPixelBuffer<slint::Rgba8Pixel>;
/// Android keeps its pixels multiplied by how opaque they are.
pub(crate) fn picture(pixels: Pixels) -> slint::Image {
    slint::Image::from_rgba8_premultiplied(pixels)
}

fn call_java_image(
    app: &AndroidApp,
    path: &std::path::Path,
    video: bool,
    edge: i32,
    method: &str,
) -> Result<Pixels, String> {
    use jni::{
        JavaVM,
        objects::{JByteArray, JObject, JValue},
    };
    unsafe {
        let vm = JavaVM::from_raw(app.vm_as_ptr() as *mut _).map_err(|e| e.to_string())?;
        let mut env = vm.attach_current_thread().map_err(|e| e.to_string())?;
        let activity = JObject::from_raw(app.activity_as_ptr() as *mut _);
        let application = env
            .call_method(
                &activity,
                "getApplication",
                "()Landroid/app/Application;",
                &[],
            )
            .and_then(|v| v.l())
            .map_err(|e| e.to_string())?;
        let value = env
            .new_string(path.to_string_lossy().as_ref())
            .map_err(|e| e.to_string())?;
        let bytes = env
            .call_method(
                &application,
                method,
                "(Ljava/lang/String;ZI)[B",
                &[
                    JValue::Object(&JObject::from(value)),
                    JValue::Bool(video as u8),
                    JValue::Int(edge),
                ],
            )
            .and_then(|v| v.l())
            .map_err(|e| e.to_string())?;
        if bytes.is_null() {
            return Err("Không tạo được ảnh xem trước".into());
        }
        let bytes = JByteArray::from_raw(bytes.into_raw() as jni::sys::jbyteArray);
        let bytes = env.convert_byte_array(&bytes).map_err(|e| e.to_string())?;
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_clear();
            return Err("Bộ giải mã media Android lỗi".into());
        }
        let side = |at: usize| Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
        let (width, height) = side(0).zip(side(4)).ok_or("Ảnh xem trước không hợp lệ")?;
        if width == 0 || height == 0 || bytes.len() != 8 + width as usize * height as usize * 4 {
            return Err("Ảnh xem trước không hợp lệ".into());
        }
        Ok(Pixels::clone_from_slice(&bytes[8..], width, height))
    }
}
