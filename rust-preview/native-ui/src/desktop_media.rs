//! Desktop attachments are identified by a local file approved at send time
//! or a catalog-bound inline image. Neither is a path supplied by a peer.
use crate::{App, MediaTile, Message, desktop_video};
use sha2::{Digest, Sha256};
use slint::{ComponentHandle, Image, Model, ModelRc, VecModel};
use std::{
    cell::RefCell,
    collections::VecDeque,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

fn video_ext(p: &Path) -> bool {
    matches!(
        p.extension()
            .and_then(|v| v.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "mp4" | "m4v" | "mov" | "webm" | "ogv"
    )
}
fn local(p: &Path) -> bool {
    p.is_absolute()
        && !p.to_string_lossy().starts_with(r"\\")
        && !p.to_string_lossy().starts_with("//")
        && !p
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        && !p.to_string_lossy().contains(['\0', '\r', '\n'])
}
fn grant(thread: &str, path: &Path) -> Option<PathBuf> {
    let id = uuid::Uuid::parse_str(thread).ok()?;
    let mut digest = Sha256::new();
    digest.update(id.as_bytes());
    digest.update(path.to_str()?.as_bytes());
    Some(
        crate::settings_root().join("video-attachments").join(
            digest
                .finalize()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>(),
        ),
    )
}
fn stamp(path: &Path) -> Option<String> {
    let info = path.symlink_metadata().ok()?;
    if !info.is_file() || info.file_type().is_symlink() {
        return None;
    }
    Some(format!(
        "{}:{}",
        info.len(),
        info.modified()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_nanos()
    ))
}
pub fn remember(thread: &str, files: &[PathBuf]) {
    for p in files.iter().filter(|p| video_ext(p) && local(p)) {
        if let (Some(marker), Some(bytes)) = (grant(thread, p), stamp(p))
            && let Some(parent) = marker.parent()
            && std::fs::create_dir_all(parent).is_ok()
        {
            let _ = std::fs::write(marker, bytes);
        }
    }
}
fn approved(thread: &str, path: &Path) -> bool {
    if !local(path) || !video_ext(path) {
        return false;
    }
    let Ok(id) = uuid::Uuid::parse_str(thread) else {
        return false;
    };
    let Some(marker) = grant(thread, path) else {
        return false;
    };
    if let Ok(saved) = std::fs::read_to_string(marker) {
        return stamp(path).as_deref() == Some(saved.as_str());
    }
    // Older messages still name the folder the app had as Cockdex.
    let received = |app: &str| {
        let home = std::env::home_dir()?.join(app);
        Some(home.join("rust-preview/received").join(id.to_string()))
    };
    let roots = [
        received(".claudex"),
        received(".cockdex"),
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .map(|p| p.join("Packages/Microsoft.ScreenSketch_8wekyb3d8bbwe/TempState/Recordings")),
    ];
    roots.into_iter().flatten().any(|root| {
        path.starts_with(&root)
            && root
                .canonicalize()
                .ok()
                .zip(path.canonicalize().ok())
                .is_some_and(|(r, p)| p.starts_with(r))
            && stamp(path).is_some()
    })
}

struct Job {
    ui: slint::Weak<App>,
    session: slint::SharedString,
    reference: String,
    edge: u32,
    video: bool,
    apply: Box<dyn FnOnce(Image)>,
}
thread_local! {
    static QUEUE:RefCell<VecDeque<Job>>=const{RefCell::new(VecDeque::new())};
    static RUNNING:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
}
fn same_window(had: &slint::Weak<App>, ui: &App) -> bool {
    had.upgrade()
        .is_none_or(|had| std::ptr::eq(had.window(), ui.window()))
}
fn enqueue(
    ui: &App,
    reference: String,
    video: bool,
    logical: u32,
    apply: impl FnOnce(Image) + 'static,
) {
    let session = ui.get_selected_id();
    QUEUE.with_borrow_mut(|jobs| {
        // What this window has moved on from; another one keeps its own.
        jobs.retain(|j| j.session == session || !same_window(&j.ui, ui));
        jobs.push_back(Job {
            ui: ui.as_weak(),
            session,
            reference,
            edge: desktop_video::tiles::physical_edge(logical, ui.window().scale_factor()),
            video,
            apply: Box::new(apply),
        });
    });
    if !RUNNING.replace(true) {
        schedule();
    }
}
fn schedule() {
    slint::Timer::single_shot(Duration::from_millis(1), || {
        let Some(job) = QUEUE.with_borrow_mut(|q| q.pop_front()) else {
            RUNNING.set(false);
            return;
        };
        if !job.valid() {
            schedule();
            return;
        }
        let edge = job.edge;
        if !job.video {
            let reference = job.reference.clone();
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            std::thread::spawn(move || {
                let _ = tx.send(match inline(&reference) {
                    Some((thread, offset, index)) => {
                        crate::desktop_photos::decode(&thread, offset, index, edge, true)
                    }
                    None if crate::display::linked_images::parse(&reference).is_some() => {
                        decode_linked(&reference, edge, false)
                    }
                    None => crate::desktop_photos::draft(Path::new(&reference), edge),
                });
            });
            check(job, Instant::now(), move || match rx.try_recv() {
                Ok(Ok(p)) => Ok(Some(desktop_video::rgba(p))),
                Err(std::sync::mpsc::TryRecvError::Empty) => Ok(None),
                _ => Err(()),
            });
        } else if let Ok(mut player) = desktop_video::VideoPlayer::open(Path::new(&job.reference)) {
            check(job, Instant::now(), move || {
                player
                    .poll()
                    .map(|u| u.frame.map(|f| desktop_video::image(f, Some(edge))))
                    .map_err(|_| ())
            });
        } else {
            schedule();
        }
    });
}
impl Job {
    fn valid(&self) -> bool {
        self.ui
            .upgrade()
            .is_some_and(|a| a.get_selected_id() == self.session)
    }
}
fn check(job: Job, start: Instant, mut poll: impl FnMut() -> Result<Option<Image>, ()> + 'static) {
    if !job.valid() || start.elapsed() > Duration::from_secs(8) {
        schedule();
        return;
    }
    match poll() {
        Ok(Some(image)) => {
            (job.apply)(image);
            schedule();
        }
        Ok(None) => {
            slint::Timer::single_shot(Duration::from_millis(24), move || check(job, start, poll))
        }
        Err(()) => schedule(),
    }
}
fn inline(reference: &str) -> Option<(String, u64, usize)> {
    let mut fields = reference.strip_prefix("inline:")?.split(':');
    Some((
        fields.next()?.to_owned(),
        fields.next()?.parse().ok()?,
        fields.next()?.parse().ok()?,
    ))
}
fn open_photo(ui: &App, label: &str) {
    let source = inline(label).or_else(|| {
        crate::display::linked_images::parse(label).map(|(thread, _)| (thread.to_owned(), 0, 0))
    });
    let Some((thread, offset, index)) = source else {
        if local(Path::new(label)) {
            ui.set_media_viewer_image(Image::load_from_path(Path::new(label)).unwrap_or_default());
            ui.set_media_viewer_ready(true);
            ui.set_media_viewer_visible(true);
        }
        return;
    };
    if ui.get_selected_id() != thread {
        return;
    }
    let weak = ui.as_weak();
    let label = label.to_owned();
    let (late, slow) = (weak.clone(), label.clone());
    slint::Timer::single_shot(Duration::from_millis(700), move || {
        if let Some(ui) = late.upgrade()
            && ui.get_media_viewer_label() == slow
            && !ui.get_media_viewer_ready()
        {
            ui.set_media_viewer_visible(true);
        }
    });
    std::thread::spawn(move || {
        let result = if crate::display::linked_images::parse(&label).is_some() {
            decode_linked(&label, 3072, false)
        } else {
            crate::desktop_photos::decode(&thread, offset, index, 3072, false)
        };
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(ui) = weak.upgrade()
                && ui.get_media_viewer_label() == label
                && ui.get_selected_id() == thread
            {
                match result {
                    Ok(p) => ui.set_media_viewer_image(desktop_video::rgba(p)),
                    Err(error) => ui.set_media_viewer_error(error.into()),
                }
                ui.set_media_viewer_ready(true);
                ui.set_media_viewer_visible(true);
            }
        });
    });
}

// This cache contains only links parsed from assistant prose in the current
// desktop UI. Never consult it from a phone request. Looking up the same file
// by reparsing a multi-GB rollout for every thumbnail can outlast the UI job.
static DISPLAYED: std::sync::Mutex<VecDeque<(String, String)>> =
    std::sync::Mutex::new(VecDeque::new());
fn remember_link(reference: &str, path: &str) {
    let mut entries = DISPLAYED.lock().unwrap_or_else(|e| e.into_inner());
    entries.retain(|(key, _)| key != reference);
    entries.push_front((reference.to_owned(), path.to_owned()));
    entries.truncate(512);
}
fn decode_linked(reference: &str, edge: u32, tile: bool) -> Result<image::RgbaImage, String> {
    let (thread, hash) =
        crate::display::linked_images::parse(reference).ok_or("Tham chiếu ảnh không hợp lệ")?;
    let displayed = DISPLAYED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|(key, _)| key == reference)
        .map(|(_, path)| path.clone());
    let bytes = if let Some(path) = displayed {
        crate::transport::document_image_bytes(&path)?
    } else {
        crate::transport::linked_image_bytes(thread, hash)?
    };
    crate::desktop_photos::linked_bytes(&bytes, edge, tile)
}
/// A picture shown inside an opened action, sized for the transcript.
pub fn detail_picture(reference: &str) -> Option<crate::tool_details::Picture> {
    let (thread, offset, index) = inline(reference)?;
    let pixels = crate::desktop_photos::decode(&thread, offset, index, 1200, false).ok()?;
    Some(Box::new(move || Some(desktop_video::rgba(pixels))))
}
pub fn bind(ui: &App) {
    desktop_video::bind_with_photo(ui, open_photo);
    let weak = ui.as_weak();
    ui.on_refresh_tiles(move |echo_only| {
        let Some(ui) = weak.upgrade() else { return };
        if !echo_only {
            QUEUE.with_borrow_mut(|q| q.clear());
            for i in 0..ui.get_draft_files().row_count() {
                ui.invoke_preview_draft(i as i32);
            }
        }
        let going = ui.get_outgoing_message().media;
        if going.row_count() > 0 {
            hydrate(&ui, &going, true);
        }
        let rows = ui.get_messages();
        for i in (0..rows.row_count()).rev() {
            let Some(row) = rows.row_data(i) else {
                continue;
            };
            if echo_only && !row.local_echo {
                break;
            }
            if row.media.row_count() > 0 {
                hydrate(&ui, &row.media, row.local_echo);
            }
            if echo_only {
                break;
            }
        }
    });
    let weak = ui.as_weak();
    ui.on_preview_draft(move |i| {
        let Some(ui) = weak.upgrade() else { return };
        let model = ui.get_draft_files();
        let idx = i as usize;
        let Some(file) = model.row_data(idx) else {
            return;
        };
        if file.tile.kind.is_empty() || !local(Path::new(file.path.as_str())) {
            return;
        }
        let reference = file.path.clone();
        enqueue(
            &ui,
            reference.to_string(),
            file.tile.kind == "video",
            66,
            move |image| {
                if let Some(mut file) = model.row_data(idx)
                    && file.path == reference
                {
                    file.tile.preview = image;
                    model.set_row_data(idx, file);
                }
            },
        );
    });
}
/// On the rollout reader thread, never resolve a filesystem path on the UI thread.
pub fn resolve(thread: &str, author: &str, kind: &str, label: &str) -> Vec<(String, String)> {
    if author != "Bạn" || !kind.is_empty() {
        return vec![];
    }
    let Ok(meta) = serde_json::from_str::<serde_json::Value>(label) else {
        return vec![];
    };
    let mut out = Vec::new();
    if let Some(offset) = meta["source_pos"].as_u64() {
        for i in 0..meta["images"].as_u64().unwrap_or(0).min(256) {
            out.push(("image".into(), format!("inline:{thread}:{offset}:{i}")));
        }
    }
    for v in meta["local_videos"]
        .as_array()
        .into_iter()
        .flatten()
        .take(6)
    {
        if let Some(p) = v.as_str()
            && approved(thread, Path::new(p))
        {
            out.push(("video".into(), p.to_owned()));
        }
    }
    out
}
pub fn attach(ui: &App, mut message: Message, mut media: Vec<(String, String)>) -> Message {
    let mut filenames = std::collections::HashMap::new();
    for file in message.apks.iter().take(32) {
        if let Some(reference) =
            crate::display::linked_images::reference(&ui.get_selected_id(), file.path.as_str())
        {
            remember_link(&reference, file.path.as_str());
            if let Some(name) = file.path.as_str().rsplit('/').next() {
                filenames.insert(reference.clone(), name.to_owned());
            }
            if !media.iter().any(|(_, had)| had == &reference) {
                media.push(("image".into(), reference));
            }
        }
    }
    if media.is_empty() {
        return message;
    }
    let model = ModelRc::new(VecModel::from(
        media
            .into_iter()
            .map(|(kind, reference)| MediaTile {
                label: if let Some(name) = filenames.get(&reference) {
                    name.as_str().into()
                } else if kind == "image" {
                    "Ảnh".into()
                } else {
                    "Video".into()
                },
                kind: kind.into(),
                ref_id: reference.into(),
                preview: Default::default(),
            })
            .collect::<Vec<_>>(),
    ));
    hydrate(ui, &model, false);
    message.media = model;
    message
}
fn hydrate(ui: &App, model: &ModelRc<MediaTile>, local_echo: bool) {
    let logical = if model.row_count() > 1 { 116 } else { 186 };
    for (i, tile) in model.iter().enumerate() {
        if tile.kind == "image"
            && inline(&tile.ref_id).is_none()
            && crate::display::linked_images::parse(&tile.ref_id).is_none()
            && !(local_echo && local(Path::new(tile.ref_id.as_str())))
        {
            continue;
        }
        if tile.kind == "video" && !local(Path::new(tile.ref_id.as_str())) {
            continue;
        }
        let tiles = model.clone();
        enqueue(
            ui,
            tile.ref_id.to_string(),
            tile.kind == "video",
            if tile.ref_id.starts_with("linked:") {
                200
            } else {
                logical
            },
            move |preview| {
                if let Some(mut t) = tiles.row_data(i) {
                    t.preview = preview;
                    tiles.set_row_data(i, t);
                }
            },
        );
    }
}

#[cfg(test)]
#[path = "linked_review.rs"]
mod linked_review;
#[cfg(test)]
pub(crate) use linked_review::render_test_history;
