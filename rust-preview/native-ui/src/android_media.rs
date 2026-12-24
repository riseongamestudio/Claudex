//! Android media transport for the native history surface.
//!
//! History deliberately contains only counts and attachment names.  A media
//! tile carries an opaque reference (`photo:<thread>:<pos>:<index>` or
//! `video:<thread>:<pos>:<index>`); previews are resolved off the UI thread for loaded pages.  Results are kept in the app-private cache and keyed by the
//! pairing owner as well as the complete reference, so a changed host can
//! never display a stale attachment from another chat or account.

use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::json;
use sha2::{Digest, Sha256};
use slint::android::AndroidApp;
use std::{fs, path::PathBuf, time::Duration};

const MAX_IMAGE: usize = 8 * 1024 * 1024;
const MAX_VIDEO: usize = 32 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ref {
    Photo {
        thread: String,
        pos: u64,
        index: usize,
    },
    Video {
        thread: String,
        pos: u64,
        index: usize,
    },
}

pub fn parse(value: &str) -> Option<Ref> {
    let mut parts = value.split(':');
    let kind = parts.next()?;
    let thread = parts.next()?.to_owned();
    let pos = parts.next()?.parse::<u64>().ok()?;
    let index = parts.next()?.parse::<usize>().ok()?;
    if parts.next().is_some() || uuid::Uuid::parse_str(&thread).is_err() || index >= 256 {
        return None;
    }
    match kind {
        "photo" => Some(Ref::Photo { thread, pos, index }),
        "video" => Some(Ref::Video { thread, pos, index }),
        _ => None,
    }
}

pub struct Client {
    app: AndroidApp,
    root: PathBuf,
}

impl Client {
    pub fn new(app: AndroidApp) -> Self {
        let root = app
            .internal_data_path()
            .map(|path| path.join("media-cache"))
            .unwrap_or_else(|| PathBuf::from("media-cache"));
        let _ = fs::create_dir_all(&root);
        Self { app, root }
    }

    fn cache_path(&self, pairing: &str, reference: &str, extension: &str) -> PathBuf {
        cache_path(&self.root, pairing, reference, extension)
    }

    fn request(&self, pairing: &str, reference: &Ref) -> Result<(Vec<u8>, bool, String), String> {
        let (thread, pos, index, video) = match reference {
            Ref::Photo { thread, pos, index } => (thread, *pos, *index, false),
            Ref::Video { thread, pos, index } => (thread, *pos, *index, true),
        };
        let request = if video {
            json!({"action":"video","thread":thread,"session":true,"pos":pos,"index":index})
        } else {
            // Without `single` the host sends every later picture as well.
            json!({"action":"photo","thread":thread,"session":true,"pos":pos,"first":index,"index":index,"single":true})
        };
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
        let png = call_java_thumbnail(&self.app, &path, false, 1080).ok()?;
        Some(Box::new(move || {
            slint::Image::load_from_data(&png, Some("png")).ok()
        }))
    }

    /// Fetch once and return a private cache path.  Existing complete cache
    /// entries never trigger another RPC request.
    pub fn media_path(
        &self,
        pairing: &str,
        reference_text: &str,
    ) -> Result<(PathBuf, bool), String> {
        let parsed = parse(reference_text).ok_or("Tham chiếu media không hợp lệ")?;
        let video = matches!(parsed, Ref::Video { .. });
        let ext = if video { "mp4" } else { "png" };
        let path = self.cache_path(pairing, reference_text, ext);
        if let Ok(meta) = fs::metadata(&path) {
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
                        call_java_tile_thumbnail(&thumb_client.app, &path, video, edge)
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
                            if row.media.row_count() == 1 {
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
                            if let Ok(image) = slint::Image::load_from_data(&data, Some("png")) {
                                tile.preview = image;
                                row.media.set_row_data(i, tile);
                            }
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
            for t in m.media.iter() {
                if t.preview.size().width != edge as u32 || t.preview.size().height != edge as u32 {
                    refs.push((t.ref_id.to_string(), edge));
                }
            }
        }
        if !refs.is_empty() {
            let _ = tx.send((id, owner.lock().unwrap().clone(), refs));
        }
    });
    let weak = ui.as_weak();
    ui.on_open_media(move |kind, label| {
        let Some(ui) = weak.upgrade() else { return };
        let reference = label.to_string();
        let key = pairing.lock().unwrap().clone();
        let Some(target) = parse(&reference) else {
            ui.set_attachment_notice("Tệp không có sẵn".into());
            return;
        };
        let id = match target {
            Ref::Photo { thread, .. } | Ref::Video { thread, .. } => thread,
        };
        if key.is_empty() || ui.get_selected_id() != id.as_str() {
            return;
        }
        ui.set_media_viewer_label(label.clone());
        ui.set_media_viewer_zoom(1.);
        ui.set_media_viewer_kind(kind.clone());
        ui.set_attachment_notice("Đang mở…".into());
        let (client, owner, weak) = (client.clone(), pairing.clone(), ui.as_weak());
        std::thread::spawn(move || {
            let result = client
                .media_path(&key, &reference)
                .and_then(|(path, video)| {
                    if video {
                        Ok((path, None))
                    } else {
                        call_java_thumbnail(&client.app, &path, false, 2048)
                            .map(|png| (path, Some(png)))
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
                ui.set_attachment_notice("".into());
                match result {
                    Ok((_, Some(png))) => match slint::Image::load_from_data(&png, Some("png")) {
                        Ok(image) => {
                            ui.set_media_viewer_image(image);
                            ui.set_media_viewer_visible(true);
                        }
                        Err(_) => ui.set_attachment_notice("Không mở được ảnh".into()),
                    },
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
) -> Result<Vec<u8>, String> {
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
) -> Result<Vec<u8>, String> {
    call_java_image(app, path, video, edge, "mediaTileThumbnail")
}

fn call_java_image(
    app: &AndroidApp,
    path: &std::path::Path,
    video: bool,
    edge: i32,
    method: &str,
) -> Result<Vec<u8>, String> {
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
        Ok(bytes)
    }
}
