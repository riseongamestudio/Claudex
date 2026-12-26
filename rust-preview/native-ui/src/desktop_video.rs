//! Slint owns the viewer, native decoders own presentation time and audio.
//! One live player per viewer. No timer exists while the viewer is closed.
use crate::App;
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer};
use std::{
    cell::RefCell,
    path::Path,
    rc::Rc,
    time::{Duration, Instant},
};

#[cfg(windows)]
#[path = "video_windows.rs"]
mod backend;
#[cfg(target_os = "macos")]
#[path = "video_mac.rs"]
mod backend;
#[cfg(windows)]
#[link(name = "mfplat")]
#[link(name = "mf")]
#[link(name = "mfuuid")]
#[link(name = "ole32")]
#[link(name = "oleaut32")]
#[link(name = "windowscodecs")]
#[link(name = "msvcrt")]
unsafe extern "C" {}

pub use backend::VideoPlayer;
#[path = "media_tiles.rs"]
pub mod tiles;
pub fn image(frame: backend::VideoFrame, tile: Option<u32>) -> Image {
    let Some(pixels) = image::RgbaImage::from_raw(frame.width, frame.height, frame.rgba) else {
        return Image::default();
    };
    match tile {
        Some(edge) => rgba(tiles::square(&pixels, edge)),
        None => rgba(pixels),
    }
}
pub fn rgba(pixels: image::RgbaImage) -> Image {
    Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
        pixels.as_raw(),
        pixels.width(),
        pixels.height(),
    ))
}
struct State {
    player: Option<VideoPlayer>,
    clock: slint::Timer,
    ended: bool,
}
impl State {
    fn shutdown(&mut self) {
        self.clock.stop();
        if let Some(mut p) = self.player.take() {
            p.close();
        }
        self.ended = false;
    }
    fn fail(&mut self, ui: &App, err: String) {
        self.shutdown();
        ui.set_media_viewer_playing(false);
        ui.set_media_viewer_ready(false);
        ui.set_media_viewer_error(
            "Không thể phát video này. Kiểm tra tệp và định dạng video.".into(),
        );
        eprintln!("Claudex video: {err}");
    }
}
#[allow(dead_code)]
pub fn bind(ui: &App) {
    bind_with_photo(ui, |ui, label| {
        ui.set_media_viewer_image(Image::load_from_path(Path::new(label)).unwrap_or_default());
    });
}
pub fn bind_with_photo(ui: &App, photo: impl Fn(&App, &str) + 'static) {
    let state = Rc::new(RefCell::new(State {
        player: None,
        clock: slint::Timer::default(),
        ended: false,
    }));
    let s = state.clone();
    let weak = ui.as_weak();
    ui.on_open_media(move |kind, label| {
        let Some(a) = weak.upgrade() else { return };
        let mut st = s.borrow_mut();
        st.shutdown();
        a.set_media_viewer_image(Default::default());
        a.set_media_viewer_kind(kind.clone());
        a.set_media_viewer_label(label.clone());
        a.set_media_viewer_zoom(1.);
        a.set_media_viewer_playing(false);
        a.set_media_viewer_position(0.);
        a.set_media_viewer_duration(0.);
        a.set_media_viewer_ready(false);
        a.set_media_viewer_error("".into());
        // A picture comes with its shape: nothing stands there before it.
        a.set_media_viewer_visible(kind == "video");
        if kind != "video" {
            photo(&a, label.as_str());
            return;
        }
        #[allow(unused_mut)]
        let mut p = match VideoPlayer::open(Path::new(label.as_str())) {
            Ok(p) => p,
            Err(e) => return st.fail(&a, e),
        };
        if let Err(e) = p.set_volume(a.get_media_viewer_volume() as f64) {
            return st.fail(&a, e);
        }
        st.player = Some(p);
        let weak = weak.clone();
        let ws = Rc::downgrade(&s);
        let start = Instant::now();
        st.clock.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(33),
            move || {
                let (Some(a), Some(s)) = (weak.upgrade(), ws.upgrade()) else {
                    return;
                };
                let mut st = s.borrow_mut();
                if !a.get_media_viewer_visible() {
                    st.shutdown();
                    return;
                }
                let Some(p) = st.player.as_mut() else { return };
                let next = match p.poll() {
                    Ok(v) => v,
                    Err(e) => return st.fail(&a, e),
                };
                if let Some(frame) = next.frame {
                    a.set_media_viewer_image(image(frame, None));
                    a.set_media_viewer_ready(true);
                } else if !a.get_media_viewer_ready() && start.elapsed() > Duration::from_secs(12) {
                    return st.fail(&a, "decoder timed out".into());
                }
                st.ended = next.ended;
                a.set_media_viewer_playing(next.playing && !next.ended);
                a.set_media_viewer_position(next.position.max(0.) as f32);
                a.set_media_viewer_duration(next.duration.max(0.) as f32);
            },
        );
    });
    let weak = ui.as_weak();
    let s = state.clone();
    ui.on_toggle_media_play(move || {
        let Some(a) = weak.upgrade() else { return };
        let mut st = s.borrow_mut();
        let ended = st.ended;
        let Some(p) = st.player.as_mut() else { return };
        let result = if a.get_media_viewer_playing() {
            p.pause()
        } else if ended {
            p.seek(0.).and_then(|_| p.play())
        } else {
            p.play()
        };
        if let Err(e) = result {
            st.fail(&a, e);
        }
    });
    let weak = ui.as_weak();
    let s = state.clone();
    ui.on_media_seek(move |seconds| {
        let Some(a) = weak.upgrade() else { return };
        let mut st = s.borrow_mut();
        if let Some(p) = st.player.as_mut()
            && let Err(e) = p.seek(seconds.clamp(0., a.get_media_viewer_duration().max(0.)) as f64)
        {
            st.fail(&a, e);
        }
    });
    let weak = ui.as_weak();
    let s = state.clone();
    ui.on_media_volume_changed(move |volume| {
        let Some(a) = weak.upgrade() else { return };
        let mut st = s.borrow_mut();
        let volume = volume.clamp(0., 1.);
        a.set_media_viewer_volume(volume);
        if let Some(p) = st.player.as_mut()
            && let Err(e) = p.set_volume(volume as f64)
        {
            st.fail(&a, e);
        }
    });
    let weak = ui.as_weak();
    ui.on_close_media(move || {
        state.borrow_mut().shutdown();
        if let Some(a) = weak.upgrade() {
            a.set_media_viewer_visible(false);
            let weak = weak.clone();
            slint::Timer::single_shot(Duration::from_millis(200), move || {
                if let Some(a) = weak.upgrade()
                    && !a.get_media_viewer_visible()
                {
                    a.set_media_viewer_image(Default::default());
                    a.set_media_viewer_label("".into());
                }
            });
        }
    });
}
