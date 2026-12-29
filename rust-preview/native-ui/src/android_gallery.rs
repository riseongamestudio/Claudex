//! Android side of the media panel. NativeGallery.java does the queries,
//! decoding and copying on its own threads; this module polls its results from
//! a UI timer and attaches what is tapped through the draft's `attach-path`.

#[path = "media_grid.rs"]
mod grid;

use crate::{App, MediaCell, MediaState};
use jni::{
    JNIEnv, JavaVM,
    objects::{JByteArray, JClass, JObject, JValue},
};
use serde_json::Value;
use slint::android::AndroidApp;
use slint::{ComponentHandle, Image, Model, ModelRc, Rgb8Pixel, SharedPixelBuffer, VecModel};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::Path,
    rc::Rc,
    time::Duration,
};

const FULL_DRAFT: &str = "Tối đa 6 tệp mỗi tin";
const DRAFT_FILES: usize = 6;
/// Results handled per tick, so a burst of thumbnails never stalls a frame.
const PER_TICK: usize = 12;
const RELEASE_TICKS: u32 = 15;

/// Run one call on NativeGallery. The class is loaded through the activity's
/// class loader: `FindClass` from a native thread only sees framework classes.
fn gallery<T>(
    app: &AndroidApp,
    call: impl FnOnce(&mut JNIEnv, &JClass, &JObject) -> jni::errors::Result<T>,
) -> Option<T> {
    // android-activity owns both pointers for the duration of android_main.
    unsafe {
        let vm = JavaVM::from_raw(app.vm_as_ptr() as *mut _).ok()?;
        let mut env = vm.attach_current_thread().ok()?;
        let activity = JObject::from_raw(app.activity_as_ptr() as *mut _);
        // The UI thread stays attached, so local references need their own frame.
        let result = env.with_local_frame(16, |env| {
            let loader = env
                .call_method(
                    &activity,
                    "getClassLoader",
                    "()Ljava/lang/ClassLoader;",
                    &[],
                )?
                .l()?;
            let name = env.new_string("com.riseon.cockdex.rust.NativeGallery")?;
            let class = env
                .call_method(
                    &loader,
                    "loadClass",
                    "(Ljava/lang/String;)Ljava/lang/Class;",
                    &[JValue::Object(&name)],
                )?
                .l()?;
            call(env, &JClass::from(class), &activity)
        });
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_describe();
            let _ = env.exception_clear();
            return None;
        }
        result.ok()
    }
}

fn state(app: &AndroidApp) -> Option<i32> {
    gallery(app, |env, class, activity| {
        env.call_static_method(
            class,
            "state",
            "(Landroid/app/Activity;)I",
            &[JValue::Object(activity)],
        )?
        .i()
    })
}

fn request_access(app: &AndroidApp, automatic: bool) {
    gallery(app, |env, class, activity| {
        env.call_static_method(
            class,
            "requestAccess",
            "(Landroid/app/Activity;Z)V",
            &[JValue::Object(activity), JValue::Bool(automatic.into())],
        )
        .map(drop)
    });
}

fn query(app: &AndroidApp, request: &grid::Request) {
    gallery(app, |env, class, activity| {
        env.call_static_method(
            class,
            "query",
            "(Landroid/app/Activity;JJJI)V",
            &[
                JValue::Object(activity),
                JValue::Long(request.ticket),
                JValue::Long(request.before_added),
                JValue::Long(request.before_id),
                JValue::Int(request.limit as i32),
            ],
        )
        .map(drop)
    });
}

fn thumbnails(app: &AndroidApp, items: &[grid::Item], pixels: i32) {
    let ids: Vec<i64> = items.iter().map(|item| item.id).collect();
    let videos: Vec<u8> = items.iter().map(|item| u8::from(item.video)).collect();
    gallery(app, |env, class, activity| {
        let id_array = env.new_long_array(ids.len() as i32)?;
        env.set_long_array_region(&id_array, 0, &ids)?;
        let video_array = env.new_boolean_array(videos.len() as i32)?;
        env.set_boolean_array_region(&video_array, 0, &videos)?;
        env.call_static_method(
            class,
            "thumbnails",
            "(Landroid/app/Activity;[J[ZI)V",
            &[
                JValue::Object(activity),
                JValue::Object(&id_array),
                JValue::Object(&video_array),
                JValue::Int(pixels),
            ],
        )
        .map(drop)
    });
}

fn copy(app: &AndroidApp, item: grid::Item) {
    gallery(app, |env, class, activity| {
        env.call_static_method(
            class,
            "copy",
            "(Landroid/app/Activity;JZ)V",
            &[
                JValue::Object(activity),
                JValue::Long(item.id),
                JValue::Bool(item.video.into()),
            ],
        )
        .map(drop)
    });
}

fn capture(app: &AndroidApp) {
    gallery(app, |env, class, activity| {
        env.call_static_method(
            class,
            "capture",
            "(Landroid/app/Activity;)V",
            &[JValue::Object(activity)],
        )
        .map(drop)
    });
}

fn next_result(app: &AndroidApp) -> Option<Vec<u8>> {
    gallery(app, |env, class, _| {
        let value = env.call_static_method(class, "next", "()[B", &[])?.l()?;
        if value.is_null() {
            return Ok(None);
        }
        env.convert_byte_array(JByteArray::from(value)).map(Some)
    })
    .flatten()
}

/// `id, width, height` (big endian) and RGBA pixels.
fn decode_thumbnail(bytes: &[u8]) -> Option<(i64, Image, usize)> {
    let id = i64::from_be_bytes(bytes.get(..8)?.try_into().ok()?);
    let width = u32::from_be_bytes(bytes.get(8..12)?.try_into().ok()?);
    let height = u32::from_be_bytes(bytes.get(12..16)?.try_into().ok()?);
    let pixels = bytes.get(16..)?;
    if pixels.len() != width as usize * height as usize * 4 {
        return None;
    }
    let mut buffer = SharedPixelBuffer::<Rgb8Pixel>::new(width, height);
    for (to, from) in buffer
        .make_mut_slice()
        .iter_mut()
        .zip(pixels.chunks_exact(4))
    {
        *to = Rgb8Pixel::new(from[0], from[1], from[2]);
    }
    let size = width as usize * height as usize * 3;
    Some((id, Image::from_rgb8(buffer), size))
}

fn draft(ui: &App) -> Vec<String> {
    ui.get_draft_files()
        .iter()
        .map(|file| file.path.to_string())
        .collect()
}

/// Remove a copy that no draft holds, with its `media-…` folder.
fn discard(path: &str) {
    if grid::media_id_of(path).is_some() {
        let _ = std::fs::remove_file(path);
        if let Some(folder) = Path::new(path).parent() {
            let _ = std::fs::remove_dir(folder);
        }
    }
}

struct Panel {
    app: AndroidApp,
    paging: grid::Paging,
    cells: Rc<VecModel<MediaCell>>,
    images: HashMap<i64, Image>,
    budget: grid::Budget,
    broken: HashSet<i64>,
    /// First visible cell, cells that fit, thumbnail pixels.
    window: (usize, usize, i32),
    /// Copies in flight and the chat each one is for.
    copying: HashMap<i64, String>,
    capturing: Option<String>,
    access: i32,
    focused: bool,
    changed: bool,
    /// Ticks since the panel closed. The list is kept while it slides away.
    closed: u32,
}

impl Panel {
    fn cell(&self, item: grid::Item, draft: &[String]) -> MediaCell {
        MediaCell {
            id: item.id.to_string().into(),
            thumb: self.images.get(&item.id).cloned().unwrap_or_default(),
            duration: if item.video {
                grid::duration_label(item.duration_ms).into()
            } else {
                Default::default()
            },
            video: item.video,
            order: grid::attached_at(draft.iter().map(String::as_str), item.id)
                .map_or(0, |index| index as i32 + 1),
            busy: self.copying.contains_key(&item.id),
        }
    }

    fn rebuild(&self, ui: &App) {
        let draft = draft(ui);
        self.cells.set_vec(
            self.paging
                .items
                .iter()
                .map(|item| self.cell(*item, &draft))
                .collect::<Vec<_>>(),
        );
    }

    /// The draft is the only record of what is selected, so removing a file
    /// from the strip or sending the message unmarks its cell here.
    fn mark(&self, ui: &App) {
        let draft = draft(ui);
        for (row, item) in self.paging.items.iter().enumerate() {
            let Some(mut cell) = self.cells.row_data(row) else {
                break;
            };
            let next = self.cell(*item, &draft);
            if cell.order != next.order || cell.busy != next.busy {
                cell.order = next.order;
                cell.busy = next.busy;
                self.cells.set_row_data(row, cell);
            }
        }
    }

    fn show_thumbnail(&self, id: i64) {
        let Some(row) = self.paging.items.iter().position(|item| item.id == id) else {
            return;
        };
        if let Some(mut cell) = self.cells.row_data(row) {
            cell.thumb = self.images.get(&id).cloned().unwrap_or_default();
            self.cells.set_row_data(row, cell);
        }
    }

    fn reload(&mut self, ui: &App) {
        self.changed = false;
        ui.global::<MediaState>().set_loading(true);
        let request = self.paging.reload();
        query(&self.app, &request);
    }

    fn visible(&self) -> HashSet<i64> {
        let (first, count, _) = self.window;
        grid::wanted(first, count, self.paging.items.len())
            .into_iter()
            .take(count)
            .map(|index| self.paging.items[index].id)
            .collect()
    }

    fn load_thumbnails(&mut self) {
        let (first, count, pixels) = self.window;
        if pixels <= 0 {
            return;
        }
        let mut missing = Vec::new();
        for index in grid::wanted(first, count, self.paging.items.len()) {
            let item = self.paging.items[index];
            if self.budget.contains(item.id) {
                self.budget.touch(item.id);
            } else if !self.broken.contains(&item.id) {
                missing.push(item);
            }
        }
        // Also with nothing missing: it drops work for cells scrolled away.
        thumbnails(&self.app, &missing, pixels);
    }

    fn release(&mut self) {
        thumbnails(&self.app, &[], 1);
        self.images.clear();
        self.budget.clear();
        self.broken.clear();
        self.window = (0, 0, 0);
        self.paging = Default::default();
        self.cells.set_vec(Vec::new());
    }
}

enum Attach {
    None,
    Copied(String, String),
    Captured(String, String),
}

fn handle(panel: &mut Panel, ui: &App, result: &[u8]) -> Attach {
    let Some((kind, body)) = result.split_first() else {
        return Attach::None;
    };
    if *kind == b'T' {
        if let Some((id, image, size)) = decode_thumbnail(body)
            && ui.global::<MediaState>().get_open()
        {
            let keep = panel.visible();
            panel.images.insert(id, image);
            panel.show_thumbnail(id);
            for old in panel.budget.insert(id, size, grid::CACHE_BYTES, &keep) {
                panel.images.remove(&old);
                panel.show_thumbnail(old);
            }
        }
        return Attach::None;
    }
    let Ok(event) = serde_json::from_slice::<Value>(body) else {
        return Attach::None;
    };
    let id = event["id"].as_i64().unwrap_or(-1);
    let path = event["path"].as_str().unwrap_or_default().to_owned();
    match event["type"].as_str().unwrap_or_default() {
        "page" => {
            let items = event["items"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|item| {
                    Some(grid::Item {
                        id: item["id"].as_i64()?,
                        video: item["video"].as_bool()?,
                        added: item["added"].as_i64()?,
                        duration_ms: item["duration"].as_i64().unwrap_or(0),
                    })
                })
                .collect();
            let ticket = event["ticket"].as_i64().unwrap_or(-1);
            let more = event["more"].as_bool().unwrap_or(false);
            if panel.paging.accept(ticket, items, more) {
                ui.global::<MediaState>().set_loading(false);
                panel.rebuild(ui);
                panel.load_thumbnails();
            }
        }
        "queryFailed" => {
            panel.paging.failed(event["ticket"].as_i64().unwrap_or(-1));
            ui.global::<MediaState>().set_loading(false);
        }
        "changed" => panel.changed = true,
        "noThumbnail" => {
            panel.broken.insert(id);
        }
        "copied" => match panel.copying.remove(&id) {
            Some(thread) => return Attach::Copied(thread, path),
            // Tapped again while copying: the user no longer wants it.
            None => discard(&path),
        },
        "copyFailed" => {
            if panel.copying.remove(&id).is_some() {
                ui.set_attachment_notice("Không đọc được tệp đã chọn".into());
            }
        }
        "captured" => {
            if let Some(thread) = panel.capturing.take() {
                return Attach::Captured(thread, path);
            }
        }
        "captureFailed" => {
            panel.capturing = None;
            match event["reason"].as_str() {
                Some("denied") => ui.set_attachment_notice("Chưa được phép dùng máy ảnh".into()),
                Some("camera") => ui.set_attachment_notice("Không mở được máy ảnh".into()),
                _ => {}
            }
        }
        _ => {}
    }
    Attach::None
}

/// One timer tick. Returns false once there is nothing left to wait for.
fn tick(panel: &RefCell<Panel>, ui: &App) -> bool {
    let media = ui.global::<MediaState>();
    let app = panel.borrow().app.clone();
    if media.get_open()
        && let Some(state) = state(&app)
    {
        let (access, focused) = (state & 7, state & 8 != 0);
        let mut panel = panel.borrow_mut();
        // Coming back from Android's dialog, settings or the camera.
        let returned = focused && !panel.focused;
        panel.focused = focused;
        if access != panel.access || returned {
            panel.access = access;
            media.set_access(access);
            panel.reload(ui);
        }
    }
    for _ in 0..PER_TICK {
        let Some(result) = next_result(&app) else {
            break;
        };
        let attach = handle(&mut panel.borrow_mut(), ui, &result);
        // The panel is not borrowed here: attaching calls back into the draft.
        match attach {
            Attach::None => {}
            Attach::Copied(thread, path) => {
                ui.invoke_attach_path(thread.into(), path.as_str().into());
                // Refused: another chat is open, or the draft filled up.
                if !draft(ui).contains(&path) {
                    discard(&path);
                }
            }
            // A photo just taken is kept even if it could not be attached.
            Attach::Captured(thread, path) => ui.invoke_attach_path(thread.into(), path.into()),
        }
    }
    let mut panel = panel.borrow_mut();
    if media.get_open() {
        if panel.changed && !media.get_loading() {
            panel.reload(ui);
        }
        panel.closed = 0;
        panel.mark(ui);
        return true;
    }
    panel.closed += 1;
    if panel.closed == RELEASE_TICKS {
        panel.release();
    }
    panel.closed < RELEASE_TICKS || !panel.copying.is_empty() || panel.capturing.is_some()
}

pub fn bind(ui: &App, app: AndroidApp) {
    let media = ui.global::<MediaState>();
    let cells = Rc::new(VecModel::<MediaCell>::default());
    media.set_cells(ModelRc::from(cells.clone()));
    media.set_supported(true);
    let panel = Rc::new(RefCell::new(Panel {
        app,
        paging: Default::default(),
        cells,
        images: HashMap::new(),
        budget: Default::default(),
        broken: HashSet::new(),
        window: (0, 0, 0),
        copying: HashMap::new(),
        capturing: None,
        access: -1,
        focused: true,
        changed: false,
        closed: 0,
    }));
    let timer = Rc::new(slint::Timer::default());
    let start = {
        let panel = panel.clone();
        let weak = ui.as_weak();
        let timer = timer.clone();
        Rc::new(move || {
            if timer.running() {
                return;
            }
            let panel = panel.clone();
            let weak = weak.clone();
            let own = Rc::downgrade(&timer);
            timer.start(
                slint::TimerMode::Repeated,
                Duration::from_millis(40),
                move || {
                    let Some(ui) = weak.upgrade() else { return };
                    if !tick(&panel, &ui)
                        && let Some(timer) = own.upgrade()
                    {
                        timer.stop();
                    }
                },
            );
        })
    };

    let shared = panel.clone();
    let weak = ui.as_weak();
    let run = start.clone();
    media.on_shown(move || {
        let Some(ui) = weak.upgrade() else { return };
        i_slint_backend_android_activity::open_media_panel();
        let mut panel = shared.borrow_mut();
        let access = state(&panel.app).map_or(0, |state| state & 7);
        panel.access = access;
        ui.global::<MediaState>().set_access(access);
        request_access(&panel.app, true);
        panel.reload(&ui);
        drop(panel);
        run();
    });

    let shared = panel.clone();
    media.on_window(move |first, count, pixels| {
        let mut panel = shared.borrow_mut();
        panel.window = (first.max(0) as usize, count.max(0) as usize, pixels);
        let (first, count, _) = panel.window;
        if let Some(request) = panel.paging.near_end(first + count, count) {
            query(&panel.app, &request);
        }
        panel.load_thumbnails();
    });

    let shared = panel.clone();
    let weak = ui.as_weak();
    let run = start.clone();
    media.on_toggle(move |id| {
        let Some(ui) = weak.upgrade() else { return };
        let Ok(id) = id.parse::<i64>() else { return };
        let thread = ui.get_selected_id().to_string();
        if thread.is_empty() || !ui.get_outgoing().is_empty() {
            return;
        }
        let files = draft(&ui);
        if let Some(index) = grid::attached_at(files.iter().map(String::as_str), id) {
            ui.invoke_remove_file(index as i32);
            if !draft(&ui).contains(&files[index]) {
                discard(&files[index]);
            }
        } else {
            let mut panel = shared.borrow_mut();
            if panel.copying.remove(&id).is_none() {
                let pending = panel
                    .copying
                    .values()
                    .filter(|for_| **for_ == thread)
                    .count();
                if files.len() + pending >= DRAFT_FILES {
                    ui.set_attachment_notice(FULL_DRAFT.into());
                } else if let Some(item) = panel
                    .paging
                    .items
                    .iter()
                    .find(|item| item.id == id)
                    .copied()
                {
                    panel.copying.insert(id, thread);
                    copy(&panel.app, item);
                }
            }
        }
        shared.borrow().mark(&ui);
        run();
    });

    let shared = panel.clone();
    let weak = ui.as_weak();
    let run = start.clone();
    media.on_camera(move || {
        let Some(ui) = weak.upgrade() else { return };
        let thread = ui.get_selected_id().to_string();
        if thread.is_empty() || !ui.get_outgoing().is_empty() {
            return;
        }
        if draft(&ui).len() >= DRAFT_FILES {
            ui.set_attachment_notice(FULL_DRAFT.into());
            return;
        }
        let mut panel = shared.borrow_mut();
        panel.capturing = Some(thread);
        capture(&panel.app);
        drop(panel);
        run();
    });

    let shared = panel.clone();
    media.on_allow(move || request_access(&shared.borrow().app, false));
}
