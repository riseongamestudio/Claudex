#![cfg_attr(windows, windows_subsystem = "windows")]
slint::include_modules!();
mod account_list;
mod addon_list;
mod addons;
mod apk_client;
#[path = "avatar.rs"]
mod avatar;
mod blur;
mod cards;
#[cfg(not(target_os = "android"))]
mod claude_accounts;
mod claude_host;
mod claude_trust;
mod composer;
#[cfg(not(target_os = "android"))]
mod composition;
#[cfg(not(target_os = "android"))]
mod context_host;
mod context_window;
#[cfg(not(target_os = "android"))]
mod data;
mod desktop_drop;
#[cfg(any(windows, target_os = "macos"))]
mod desktop_media;
#[cfg(any(windows, target_os = "macos"))]
mod desktop_photos;
#[cfg(not(target_os = "android"))]
mod desktop_reading;
#[cfg(any(windows, target_os = "macos"))]
mod desktop_video;
mod display;
#[cfg(windows)]
mod gl_check;
mod glyphs;
mod history_find;
mod history_model;
#[cfg(not(target_os = "android"))]
mod homes;
mod inspector;
#[cfg(not(target_os = "android"))]
mod legacy_pairing;
#[cfg(not(target_os = "android"))]
mod life_log;
mod list_delta;
#[cfg(target_os = "macos")]
mod mac_clipboard;
#[cfg(target_os = "macos")]
mod mac_notifications;
#[cfg(test)]
mod mobile_metrics;
#[cfg(not(target_os = "android"))]
mod mobile_notices;
mod mobile_push;
#[cfg(any(windows, target_os = "macos"))]
mod native_notify;
#[cfg(test)]
mod notice_route;
#[cfg(not(target_os = "android"))]
mod picker;
mod questions;
mod read_state;
mod remote;
#[cfg(not(target_os = "android"))]
mod retry;
mod scroll;
#[cfg(not(target_os = "android"))]
mod session_index;
mod session_list;
mod slash;
#[cfg(not(target_os = "android"))]
mod startup;
mod statistics;
mod tool_details;
#[cfg(not(target_os = "android"))]
mod transport;
#[cfg(not(target_os = "android"))]
mod tray;
mod updates;
#[cfg(not(target_os = "android"))]
mod window_state;
#[cfg(windows)]
mod windows_clipboard;
#[cfg(windows)]
mod windows_monitor;
#[cfg(windows)]
mod windows_storage;
#[cfg(not(target_os = "android"))]
use slint::{Model, ModelRc, VecModel};
#[cfg(not(target_os = "android"))]
use std::{rc::Rc, sync::Arc, thread};

fn reveal_pairing(ui: &App, key: &str) {
    let Ok(code) = qrcode::QrCode::new(format!("cockdex:pair:v1:{key}")) else {
        ui.set_host_status("Không tạo được mã QR".into());
        return;
    };
    let n = code.width();
    let side = (n + 8) as u32;
    let mut pixels = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(side, side);
    pixels.make_mut_bytes().fill(255);
    for y in 0..n {
        for x in 0..n {
            if code[(x, y)] == qrcode::Color::Dark {
                let i = ((y + 4) * (n + 8) + x + 4) * 3;
                pixels.make_mut_bytes()[i..i + 3].fill(0);
            }
        }
    }
    ui.set_pairing_qr(slint::Image::from_rgb8(pixels));
    ui.set_display_key(key.into());
}
fn is_fixture() -> bool {
    std::env::args().any(|arg| matches!(arg.as_str(), "--smoke" | "--sync-fixture"))
}
fn settings_root() -> std::path::PathBuf {
    if is_fixture() {
        return std::path::PathBuf::from(
            std::env::var_os("CLAUDEX_TEST_HOME").expect("isolated home"),
        );
    }
    std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::home_dir().map(|home| home.join("Library/Application Support")))
        .expect("application data directory")
        .join("Claudex")
}
fn monitor_pref_path() -> std::path::PathBuf {
    settings_root().join("native-ui-monitor.txt")
}
fn app_pref_path() -> std::path::PathBuf {
    settings_root().join("native-ui-preferences.txt")
}
fn load_app_prefs() -> (bool, bool, bool, i32) {
    let raw = std::fs::read_to_string(app_pref_path()).unwrap_or_default();
    let mut lines = raw.lines().map(str::trim);
    let notifications = lines.next().map(|v| v != "0").unwrap_or(true);
    let startup = lines.next().map(|v| v != "0").unwrap_or(true);
    let show = lines.next() == Some("1");
    let sources = lines
        .next()
        .and_then(|s| s.parse::<i32>().ok())
        .filter(|n| (0..=native_notify::NOTICE_BITS).contains(n))
        .unwrap_or(1);
    (notifications, startup, show, sources)
}
fn write_pref(path: std::path::PathBuf, content: String) -> std::io::Result<()> {
    let parent = path.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    std::fs::create_dir_all(parent)?;
    let tmp = parent.join(format!(".settings-{}.tmp", uuid::Uuid::new_v4()));
    let result = std::fs::write(&tmp, content).and_then(|_| std::fs::rename(&tmp, &path));
    if result.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    result
}
fn save_app_prefs(notifications: bool, startup: bool, show: bool, sources: i32) {
    if let Err(error) = write_pref(
        app_pref_path(),
        format!(
            "{}\n{}\n{}\n{}\n",
            notifications as u8,
            startup as u8,
            show as u8,
            sources & native_notify::NOTICE_BITS
        ),
    ) {
        eprintln!("Could not save Claudex settings: {error}");
    }
}
fn pairing_pref_path() -> std::path::PathBuf {
    if std::env::args().any(|a| matches!(a.as_str(), "--smoke" | "--sync-fixture")) {
        return std::path::PathBuf::from(
            std::env::var_os("CLAUDEX_TEST_HOME").expect("isolated fixture home"),
        )
        .join("native-pairing-key.txt");
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        return std::path::PathBuf::from(local)
            .join("Claudex")
            .join("native-pairing-key.txt");
    }
    std::env::home_dir()
        .unwrap_or_default()
        .join("Library/Application Support/Claudex/native-pairing-key.txt")
}
fn load_pairing_key() -> String {
    std::fs::read_to_string(pairing_pref_path())
        .unwrap_or_default()
        .trim()
        .to_owned()
}
fn save_pairing_key(key: &str) -> std::io::Result<()> {
    use std::io::Write;
    #[cfg(windows)]
    if !is_fixture() {
        return legacy_pairing::save_native(key);
    }
    let path = pairing_pref_path();
    let parent = path.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    std::fs::create_dir_all(parent)?;
    let tmp = parent.join(format!(".pair-{}.tmp", uuid::Uuid::new_v4()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp)?;
    let result = (|| {
        file.write_all(key.as_bytes())?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, &path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    result
}
fn monitor_surface_color(alpha: f32) -> slint::Color {
    let opacity = (alpha.clamp(0.0, 100.0) * 2.55).round() as u8;
    slint::Color::from_argb_u8(opacity, 27, 27, 26)
}
fn load_monitor_prefs() -> (f32, f32, bool) {
    let raw = std::fs::read_to_string(monitor_pref_path()).unwrap_or_default();
    let mut it = raw.lines();
    let alpha: f32 = it
        .next()
        .and_then(|v| v.parse::<f32>().ok())
        .unwrap_or(20.0)
        .clamp(0.0_f32, 100.0_f32);
    let blur: f32 = it
        .next()
        .and_then(|v| v.parse::<f32>().ok())
        .unwrap_or(100.0)
        .clamp(0.0_f32, 100.0_f32);
    let input = it.next().map(|v| v != "0").unwrap_or(true);
    (alpha, blur, input)
}
fn save_monitor_prefs(alpha: f32, blur: f32, input: bool) {
    if let Err(error) = write_pref(
        monitor_pref_path(),
        format!(
            "{alpha:.0}
{blur:.0}
{}
",
            input as u8
        ),
    ) {
        eprintln!("Could not save Claudex settings: {error}");
    }
}

fn apply_monitor_blur(monitor: &StatsMonitor) {
    if !monitor.window().is_visible() {
        return;
    }
    let radius = monitor.get_monitor_blur();
    let (result, reason) = blur::apply_diagnostic(monitor.window(), radius);
    monitor.set_blur_available(
        cfg!(any(windows, target_os = "macos")) && result != blur::BlurResult::Unsupported,
    );
    if let Some(path) = std::env::var_os("CLAUDEX_BLUR_PROBE_PATH") {
        #[cfg(windows)]
        let deferred = !stats_backdrop::windows_integration::on_input_desktop();
        #[cfg(not(windows))]
        let deferred = false;
        let probe = serde_json::json!({
            "deferred_inactive_desktop": deferred,
            "alpha_percent": monitor.get_monitor_alpha(),
            "radius": radius,
            "result": blur::result_name(result),
            "reason": reason,
            "surface_semantics": "opacity",
            "radius_semantics": if cfg!(target_os="macos") { "AppKit system material on/off" } else { "Finite radius = round(percent * 0.4) physical pixels" }
        });
        let _ = std::fs::write(path, probe.to_string());
    }
}

fn schedule_monitor_blur(monitor: &StatsMonitor) {
    // A first show before the winit loop can defer HWND creation. A zero
    // delay timer may run before the backend has delivered its first frame.
    fn attach(weak: slint::Weak<StatsMonitor>, attempt: u8) {
        let Some(monitor) = weak.upgrade() else {
            return;
        };
        if !monitor.window().is_visible() {
            return;
        }
        let configured = configure_monitor_native(monitor.window(), monitor.get_monitor_input());
        if matches!(configured, Err("window-handle")) && attempt < 8 {
            slint::Timer::single_shot(
                std::time::Duration::from_millis(20u64 << attempt.min(3)),
                move || attach(weak, attempt + 1),
            );
            return;
        }
        if let Err(reason) = configured {
            eprintln!("Stats Monitor attachment failed: {reason}");
        }
        apply_monitor_blur(&monitor);
        monitor.window().request_redraw();
    }
    let weak = monitor.as_weak();
    slint::Timer::single_shot(std::time::Duration::ZERO, move || attach(weak, 0));
}

fn configure_monitor_native(window: &slint::Window, input: bool) -> Result<(), &'static str> {
    // Install the persistent frame guard before Winit or the input mode can
    // refresh styles, then reassert DWM policy after input configuration.
    #[cfg(windows)]
    windows_monitor::configure(window)?;
    blur::configure_diagnostic(window, input)?;
    #[cfg(windows)]
    windows_monitor::configure(window)?;
    Ok(())
}

fn fixture_sessions() -> Vec<Session> {
    let mut rows = vec![
        Session {
            unread: false,
            compacting: false,
            failure: Default::default(),
            control: true,
            task: Default::default(),
            id: "abook-lead".into(),
            title: "ABook Lead".into(),
            kind: "Desktop".into(),
            updated: "đang hoạt động".into(),
            active: true,
            since: 0,
            pending: false,
            updated_epoch: 2_000_000_000,
        },
        Session {
            unread: true,
            compacting: false,
            failure: Default::default(),
            control: true,
            task: Default::default(),
            id: "fish-sort".into(),
            title: "Fish Sort".into(),
            kind: "Android".into(),
            updated: "12 phút trước".into(),
            active: false,
            since: 0,
            pending: false,
            updated_epoch: 1_999_999_280,
        },
        Session {
            unread: false,
            compacting: false,
            failure: Default::default(),
            control: true,
            task: Default::default(),
            id: "model-research".into(),
            title: "Model Research".into(),
            kind: "Agent".into(),
            updated: "đang hoạt động".into(),
            active: true,
            since: 0,
            pending: true,
            updated_epoch: 2_000_000_100,
        },
        Session {
            unread: false,
            compacting: false,
            failure: Default::default(),
            control: true,
            task: Default::default(),
            id: "package-tools".into(),
            title: "Package tools".into(),
            kind: "CLI".into(),
            updated: "1 giờ trước".into(),
            active: false,
            since: 0,
            pending: false,
            updated_epoch: 1_999_996_400,
        },
        Session {
            unread: false,
            compacting: false,
            failure: Default::default(),
            control: true,
            task: Default::default(),
            id: "ui-review".into(),
            title: "UI review".into(),
            kind: "Agent".into(),
            updated: "hôm qua".into(),
            active: false,
            since: 0,
            pending: false,
            updated_epoch: 1_999_913_600,
        },
    ];
    sort_sessions(&mut rows);
    rows
}
#[cfg(not(target_os = "android"))]
fn actual_sessions() -> Vec<Session> {
    sessions_within(std::time::Duration::from_secs(2))
}
static LIST_WAKE: (std::sync::Mutex<bool>, std::sync::Condvar) =
    (std::sync::Mutex::new(false), std::sync::Condvar::new());
/// A turn began or ended: the list must not show the old state until its next
/// periodic scan.
#[cfg(not(target_os = "android"))]
fn wake_list() {
    *LIST_WAKE.0.lock().unwrap_or_else(|e| e.into_inner()) = true;
    LIST_WAKE.1.notify_all();
}
/// Wait for the next periodic scan, or for a sign that a turn began or ended.
#[cfg(not(target_os = "android"))]
fn list_wait(limit: std::time::Duration, before: u64) {
    use std::time::{Duration, Instant};
    let started = Instant::now();
    while started.elapsed() < limit {
        let woken = LIST_WAKE.0.lock().unwrap_or_else(|e| e.into_inner());
        let (mut woken, _) = LIST_WAKE
            .1
            .wait_timeout_while(woken, Duration::from_secs(1), |woken| !*woken)
            .unwrap_or_else(|e| e.into_inner());
        let told = std::mem::take(&mut *woken);
        drop(woken);
        if told || data::claude::pulse() != before {
            // Let a scan that was under way at that moment go stale.
            thread::sleep(Duration::from_millis(250));
            return;
        }
    }
}
/// Reuse the last scan for ten times what it cost, so readers can never keep
/// more than a tenth of one core busy, but never longer than `limit`.
#[cfg(not(target_os = "android"))]
fn sessions_within(limit: std::time::Duration) -> Vec<Session> {
    // Only a display snapshot: permission checks and mutations read their own
    // live sources. Fixtures must never consume or populate the live snapshot.
    if cfg!(test) || is_fixture() || std::env::var_os("CLAUDEX_NATIVE_FIXTURE").is_some() {
        return actual_sessions_uncached();
    }
    static SNAPSHOT: std::sync::LazyLock<
        std::sync::Mutex<Option<(std::time::Instant, std::time::Duration, Vec<Session>)>>,
    > = std::sync::LazyLock::new(Default::default);
    let mut snapshot = SNAPSHOT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, cost, rows)) = snapshot.as_ref()
        && at.elapsed()
            < (*cost * 10)
                .max(std::time::Duration::from_millis(250))
                .min(limit)
    {
        return rows.clone();
    }
    // Hold one admission through collection so concurrent list/metrics reads
    // share the completed result instead of duplicating the catalog scan.
    *snapshot = None;
    let started = std::time::Instant::now();
    let rows = actual_sessions_uncached();
    transport::expire_idle_history();
    // Empty also represents an unavailable source. Never retain a prior
    // success or cache that failure as a newly authoritative empty inventory.
    if !rows.is_empty() {
        *snapshot = Some((std::time::Instant::now(), started.elapsed(), rows.clone()));
    }
    rows
}

#[cfg(not(target_os = "android"))]
fn actual_sessions_uncached() -> Vec<Session> {
    let (attention, scan_async) = transport::attention();
    let rows = data::sessions(scan_async);
    if rows.is_empty() && std::env::var_os("CLAUDEX_NATIVE_FIXTURE").is_some() {
        return fixture_sessions();
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let reachable = claude_host::reachable();
    let mut rows = rows;
    rows.sort_by(|a, b| b.2.cmp(&a.2));
    let mut rows: Vec<_> = rows
        .into_iter()
        .map(
            |(
                id,
                title,
                updated,
                kind,
                active,
                since,
                question,
                task,
                failure,
                compacting,
                checked,
            )| {
                let evidence = if checked {
                    read_state::evidence(&id)
                } else {
                    read_state::cached_evidence(&id)
                };
                // An agent reports to the session that started it, not to the user.
                let unread = read_state::observe(&id, &evidence) && kind != "Agent";
                let needs_answer = question || attention.contains(&id);
                let stamp = if updated > 10_000_000_000 {
                    updated / 1000
                } else {
                    updated
                };
                let age = now.saturating_sub(stamp);
                let label = if age < 60 {
                    "bây giờ".into()
                } else if age < 3600 {
                    format!("{} phút trước", age / 60)
                } else if age < 86400 {
                    format!("{} giờ trước", age / 3600)
                } else {
                    format!("{} ngày trước", age / 86400)
                };
                let control = kind == "Desktop" || reachable(&id);
                Session {
                    unread,
                    id: id.into(),
                    title: title.into(),
                    task: task.into(),
                    kind: kind.into(),
                    updated: label.into(),
                    active,
                    since: since as i32,
                    pending: needs_answer,
                    compacting,
                    control,
                    failure: failure.into(),
                    updated_epoch: stamp as i32,
                }
            },
        )
        .collect();
    read_state::flush();
    transport::reconcile(&mut rows);
    // Keep parity with the desktop list: active CLI/agent sessions precede
    // idle sessions, then recent activity and a stable title tie-breaker.
    sort_sessions(&mut rows);
    rows
}

fn sort_sessions(rows: &mut [Session]) {
    session_list::sort(rows);
}

/// Join only digests, never another copy of the session catalog. The widget
/// producer sees one revision for the latest pair, whichever reader finished first.
#[derive(Default)]
struct WidgetParts {
    balances: Option<u64>,
    sessions: Option<u64>,
}
impl WidgetParts {
    fn observe(&mut self, balances: bool, value: impl std::hash::Hash) -> Option<(u64, u64)> {
        use std::hash::Hasher;
        let mut hash = std::hash::DefaultHasher::new();
        value.hash(&mut hash);
        if balances {
            self.balances = Some(hash.finish());
        } else {
            self.sessions = Some(hash.finish());
        }
        let pair = (self.balances?, self.sessions?);
        mobile_push::observe_metrics(pair);
        Some(pair)
    }
}

#[cfg(test)]
mod tests {
    use super::{Session, sort_sessions};

    #[test]
    fn independent_widget_readers_join_the_latest_values_in_either_order() {
        let mut parts = super::WidgetParts::default();
        assert_eq!(parts.observe(false, "sessions"), None);
        let first = parts.observe(true, 7).unwrap();
        let second = parts.observe(true, 8).unwrap();
        assert_ne!(first.0, second.0);
        assert_eq!(first.1, second.1);
        assert_eq!(parts.observe(false, "sessions"), Some(second));
        let mut reverse = super::WidgetParts::default();
        assert_eq!(reverse.observe(true, 8), None);
        assert_eq!(reverse.observe(false, "sessions"), Some(second));
    }

    #[test]
    fn active_sessions_precede_idle_and_recent_idle_follows() {
        let mut rows = vec![
            Session {
                unread: false,
                compacting: false,
                failure: Default::default(),
                control: true,
                task: Default::default(),
                id: "idle-old".into(),
                title: "Old".into(),
                kind: "CLI".into(),
                updated: "1".into(),
                active: false,
                since: 0,
                pending: false,
                updated_epoch: 1,
            },
            Session {
                unread: false,
                compacting: false,
                failure: Default::default(),
                control: true,
                task: Default::default(),
                id: "active".into(),
                title: "Agent".into(),
                kind: "Agent".into(),
                updated: "2".into(),
                active: true,
                since: 0,
                pending: false,
                updated_epoch: 2,
            },
            Session {
                unread: false,
                compacting: false,
                failure: Default::default(),
                control: true,
                task: Default::default(),
                id: "idle-new".into(),
                title: "New".into(),
                kind: "Desktop".into(),
                updated: "3".into(),
                active: false,
                since: 0,
                pending: false,
                updated_epoch: 3,
            },
        ];
        sort_sessions(&mut rows);
        assert_eq!(
            rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["active", "idle-new", "idle-old"]
        );
    }
}
/// Slint asks Windows for one paint and waits for it before asking again. When
/// that one is lost the window stays white, so once it is open ask from outside.
#[cfg(windows)]
fn paint_again(ui: &App) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Graphics::Gdi::InvalidateRect;
    let weak = ui.as_weak();
    slint::Timer::single_shot(std::time::Duration::from_secs(1), move || {
        let Some(ui) = weak.upgrade().filter(|ui| ui.window().is_visible()) else {
            return;
        };
        let window = ui.window().window_handle();
        if let Ok(handle) = window.window_handle()
            && let RawWindowHandle::Win32(raw) = handle.as_raw()
        {
            // A live window of this thread; nothing is erased.
            unsafe { InvalidateRect(raw.hwnd.get() as _, std::ptr::null(), 0) };
        }
    });
}
// Only for explicit user activation (tray and notification clicks). Never
// raise the main window for a new notification or a background refresh.
#[cfg(not(target_os = "android"))]
fn present_window(ui: &App) {
    if ui.show().is_err() {
        return;
    }
    ui.window().set_minimized(false);
    #[cfg(windows)]
    paint_again(ui);
    #[cfg(target_os = "macos")]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let window = ui.window().window_handle();
        if let Ok(handle) = window.window_handle()
            && let RawWindowHandle::AppKit(raw) = handle.as_raw()
        {
            // Live Slint NSView, borrowed only on this UI thread.
            unsafe {
                mac_notifications::present_window(raw.ns_view.as_ptr());
            }
        }
    }
    #[cfg(windows)]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
            SetForegroundWindow, SetWindowPos,
        };
        let window = ui.window().window_handle();
        if let Ok(handle) = window.window_handle()
            && let RawWindowHandle::Win32(raw) = handle.as_raw()
        {
            let hwnd = raw.hwnd.get() as _;
            unsafe {
                // The shell can deny foreground activation even for a real
                // notification click. Preserve keyboard focus in that case,
                // but still make the requested chat visible. HWND_TOP alone
                // can return success while leaving an obscured window behind.
                if SetForegroundWindow(hwnd) == 0 {
                    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
                    if SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags) != 0
                        && SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, flags) == 0
                    {
                        eprintln!(
                            "Could not restore Claudex normal stacking: {}",
                            std::io::Error::last_os_error()
                        );
                        SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, flags);
                    }
                }
            }
        }
    }
}

// BEGIN MAC_NOTICE_CLICK_POLICY: pure, also exercised by an isolated rustc test.
#[cfg(any(target_os = "macos", test))]
fn mac_notice_target(
    raw: &str,
    enabled: bool,
    now_ms: u64,
    cutoff_ms: Option<u64>,
) -> Option<String> {
    if !enabled || raw.len() > 128 {
        return None;
    }
    let (delivered, id) = raw.split_once(':')?;
    let delivered = delivered.parse::<u64>().ok()?;
    let cutoff = cutoff_ms?;
    if delivered <= cutoff || now_ms.checked_sub(delivered)? > 30 * 60 * 1000 {
        return None;
    }
    if id.len() != 36
        || !id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
    {
        return None;
    }
    Some(id.to_owned())
}
// END MAC_NOTICE_CLICK_POLICY

#[cfg(target_os = "macos")]
fn mac_notice_clock_ms() -> Option<u64> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_millis()
        .try_into()
        .ok()
}

#[cfg(target_os = "macos")]
fn mac_notice_cutoff() -> Option<u64> {
    match std::fs::read_to_string(settings_root().join("native-notice-optout.txt")) {
        Ok(raw) => raw.trim().parse().ok(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(0),
        Err(_) => None,
    }
}

#[cfg(target_os = "macos")]
fn record_mac_notice_optout() {
    let result = mac_notice_clock_ms()
        .ok_or_else(|| std::io::Error::other("macOS notification clock unavailable"))
        .and_then(|now| {
            write_pref(
                settings_root().join("native-notice-optout.txt"),
                format!("{now}\n"),
            )
        });
    if let Err(error) = result {
        eprintln!("Could not save macOS notification opt-out cutoff: {error}");
    }
}

#[cfg(test)]
mod mac_notice_policy_tests {
    use super::mac_notice_target;
    const ID: &str = "00000000-0000-0000-0000-000000000001";

    #[test]
    fn valid_delivery_survives_router_restart_but_not_optout() {
        let click = format!("1000:{ID}");
        for _ in 0..2 {
            assert_eq!(
                mac_notice_target(&click, true, 2000, Some(0)),
                Some(ID.into())
            );
            assert_eq!(mac_notice_target(&click, true, 2000, Some(1500)), None);
        }
        assert_eq!(mac_notice_target(&click, false, 2000, Some(0)), None);
        assert_eq!(mac_notice_target(&click, true, 2000, None), None);
    }

    #[test]
    fn delivery_ttl_future_date_and_invalid_payload_fail_closed() {
        let click = format!("1000:{ID}");
        assert_eq!(
            mac_notice_target(&click, true, 1_801_000, Some(0)),
            Some(ID.into())
        );
        assert_eq!(mac_notice_target(&click, true, 1_801_001, Some(0)), None);
        assert_eq!(mac_notice_target(&click, true, 999, Some(0)), None);
        for raw in ["", "1000", "1000:bad", "invalid:date"] {
            assert_eq!(mac_notice_target(raw, true, 2000, Some(0)), None);
        }
    }

    #[test]
    fn optin_accepts_only_deliveries_newer_than_saved_cutoff() {
        assert_eq!(
            mac_notice_target(&format!("2000:{ID}"), true, 3000, Some(2000)),
            None
        );
        assert_eq!(
            mac_notice_target(&format!("2001:{ID}"), true, 3000, Some(2000)),
            Some(ID.into())
        );
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn activate_notice(ui: &App, id: String) {
    present_window(ui);
    ui.invoke_reveal_notice(id.into());
}

#[cfg(windows)]
fn notice_activation_probe(app: &App) -> Option<slint::Timer> {
    if !is_fixture() || !std::env::args().any(|a| a == "--notice-activation-smoke") {
        return None;
    }
    let trigger = std::path::PathBuf::from(std::env::var_os("CLAUDEX_NOTICE_TRIGGER_PATH")?);
    let receipt = std::path::PathBuf::from(std::env::var_os("CLAUDEX_NOTICE_PROBE_PATH")?);
    let weak = app.as_weak();
    let timer = slint::Timer::default();
    let mut consumed = false;
    timer.start(slint::TimerMode::Repeated,std::time::Duration::from_millis(50),move || {
        if consumed || !trigger.is_file() {return;}
        let Some(ui) = weak.upgrade() else {return};
        consumed=true;
        ui.set_sessions(ModelRc::from(Rc::new(VecModel::from(fixture_sessions()))));
        let mut router = native_notify::NotificationRouter::new(true);
        let mut row = native_notify::SessionState {
            id:"abook-lead".into(),active:true,pending:false,updated_epoch:1,preview:None,
        };
        router.observe([row.clone()]);
        row.active=false;
        row.updated_epoch=2;
        if let Some(event) = router.observe([row]).pop()
            && let Some(id) = router.click(&event.token) {
            ui.set_selected_id(id.clone().into());
            ui.set_selected_title("covered fixture".into());
            ui.set_requests_open(true);
            ui.set_picker_visible(true);
            ui.set_goal_visible(true);
            ui.set_inspector_open(true);
            ui.set_context_open(true);
            ui.set_view_open(true);
            ui.set_turn_menu(true);
            ui.set_media_viewer_visible(true);
            let mut options=ui.get_session_options();
            options.source=2;
            ui.set_session_options(options.clone());
            activate_notice(&ui,id);
            if !ui.get_chat_exposed() || ui.get_session_options()!=options || ui.get_selected_title()!="ABook Lead" {
                return;
            }
        }
        let data=serde_json::json!({"selected_id":ui.get_selected_id().as_str(),"view":ui.get_current_view().as_str(),"remaining_tokens":router.pending_clicks()});
        let temp=receipt.with_extension("partial");
        if std::fs::write(&temp,data.to_string()).is_ok(){let _=std::fs::rename(temp,&receipt);}
    });
    Some(timer)
}

#[cfg(not(target_os = "android"))]
fn main() -> Result<(), slint::PlatformError> {
    // Handle toast protocol launches before acquiring the singleton or
    // opening a renderer. No activation arguments are passed to normal startup.
    #[cfg(windows)]
    if native_notify::windows_sink::dispatch_activation() {
        return Ok(());
    }
    if !is_fixture() {
        homes::profile();
    }
    #[cfg(windows)]
    let storage_diagnostic = if is_fixture() {
        ""
    } else {
        let Some(status) = windows_storage::enter().map_err(slint::PlatformError::Other)? else {
            return Ok(());
        };
        status
    };
    if !is_fixture() {
        homes::data();
    }
    let legacy_pairing::Startup {
        key: initial_key,
        error: pairing_error,
        _owner: _desktop_owner,
    } = legacy_pairing::load(load_pairing_key).map_err(slint::PlatformError::Other)?;
    if !is_fixture() {
        let root = settings_root();
        life_log::start(&root, &root.join("quota_history.sqlite-shm"));
    }
    // An explicit SLINT_BACKEND stays in charge.
    #[cfg(windows)]
    if std::env::var_os("SLINT_BACKEND").is_none() {
        let start = std::time::Instant::now();
        let outcome = gl_check::run();
        life_log::note("opengl", &format!("{outcome:?} {:?}", start.elapsed()));
        let mut backend = slint::BackendSelector::new().backend_name("winit".into());
        if outcome == gl_check::Outcome::Lost {
            backend = backend.renderer_name("software".into());
        }
        // Opened to be looked at by a check, not by the person at the keyboard.
        if is_fixture() || std::env::var_os("CLAUDEX_PARK").is_some() {
            backend = backend.with_winit_window_attributes_hook(|window| window.with_active(false));
        }
        backend.select()?;
    }
    let app = App::new()?;
    glyphs::install();
    #[cfg(windows)]
    app.set_storage_diagnostic(storage_diagnostic.into());
    // No session is selected at startup; keep the composer hidden until the
    // user enters a concrete chat instead of presenting a send field that can
    // only return "Chưa chọn phiên".
    app.set_session_readonly(true);
    let draft_root = settings_root();
    avatar::bind(&app, draft_root.clone(), |_| {});
    avatar::desktop_picker(&app);
    apk_client::bind(&app);
    statistics::bind(
        &app,
        draft_root.join("statistics-view.json"),
        data::statistics,
    );
    app.invoke_refresh_usage(false);
    account_list::bind_requests(&app, data::request_page);
    let _addons = addon_list::bind(&app, |body| {
        Ok(if is_fixture() {
            serde_json::Value::Null
        } else {
            transport::answer(body)
        })
    });
    let _claude_accounts = account_list::bind_claude(&app, |body| {
        Ok(if is_fixture() {
            serde_json::Value::Null
        } else {
            transport::answer(body)
        })
    });
    inspector::bind(&app, |body| Ok(data::inspector_host::page(body)));
    account_list::bind(&app, draft_root.join("account-view.json"));
    let _draft_writer = composer::bind(&app, draft_root.join("native-drafts"));
    let _outbox = transport::outbox::bind(
        &app,
        draft_root.join("native-queue.sqlite"),
        _draft_writer.after_enqueue(),
    );
    cards::bind(&app, cards::local);
    history_find::bind(&app, |request| Ok(transport::search_history(request)));
    let guard = app.as_weak();
    let sink = app.as_weak();
    desktop_drop::bind(
        app.window(),
        move || guard.upgrade().is_some_and(|ui| ui.get_accepts_drop()),
        move |paths| {
            let Some(ui) = sink.upgrade() else { return };
            for path in paths {
                ui.invoke_attach_path(
                    ui.get_selected_id(),
                    path.to_string_lossy().into_owned().into(),
                );
            }
        },
    );
    #[cfg(any(windows, target_os = "macos"))]
    {
        #[cfg(target_os = "macos")]
        use mac_clipboard as clipboard_image;
        #[cfg(windows)]
        use windows_clipboard as clipboard_image;
        let weak = app.as_weak();
        let dir = draft_root.join("native-drafts").join("screenshots");
        app.on_paste_image(move || {
            let Some(ui) = weak.upgrade() else {
                return false;
            };
            if !ui.get_accepts_drop() {
                return false;
            }
            if ui.get_draft_files().row_count() >= 6 {
                ui.set_attachment_notice("Tối đa 6 tệp mỗi tin".into());
                return false;
            }
            match clipboard_image::paste_image(&dir) {
                Ok(None) => return false,
                Ok(Some(path)) => ui.invoke_attach_path(
                    ui.get_selected_id(),
                    path.to_string_lossy().into_owned().into(),
                ),
                Err(e) => ui.set_attachment_notice(e.into()),
            }
            true
        });
    }
    session_list::bind_views(&app, draft_root.join("session-views.json"));
    let sidebar_file = draft_root.join("sidebar.json");
    if let Some(saved) = std::fs::read(&sidebar_file)
        .ok()
        .and_then(|raw| serde_json::from_slice::<serde_json::Value>(&raw).ok())
    {
        if let Some(width) = saved["width"].as_f64() {
            app.set_sidebar_width(width.clamp(316., 520.) as f32);
        }
        app.set_sidebar_right(saved["right"].as_bool().unwrap_or(false));
        app.set_sidebar_collapsed(saved["collapsed"].as_bool().unwrap_or(false));
    }
    let weak = app.as_weak();
    app.on_save_sidebar(move || {
        let Some(app) = weak.upgrade() else {
            return;
        };
        let state = serde_json::json!({
            "width":app.get_sidebar_width(),
            "right":app.get_sidebar_right(),
            "collapsed":app.get_sidebar_collapsed(),
        });
        let tmp = sidebar_file.with_extension("tmp");
        let result = std::fs::create_dir_all(sidebar_file.parent().unwrap())
            .and_then(|_| std::fs::write(&tmp, state.to_string()))
            .and_then(|_| std::fs::rename(&tmp, &sidebar_file));
        app.set_sidebar_save_failed(result.is_err());
    });
    let _clock = session_list::bind(&app);
    let read_ui = app.as_weak();
    let read_ack_ui = app.as_weak();
    let _read_clock = read_state::bind(
        &app,
        move || {
            read_ui
                .upgrade()
                .is_some_and(|ui| read_state::foreground(&ui))
        },
        move |id, evidence| {
            let weak = read_ack_ui.clone();
            thread::spawn(move || {
                if read_state::acknowledge(&id, &evidence) {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = weak.upgrade() {
                            read_state::acknowledged(&ui, &id, evidence);
                        }
                    });
                }
            });
        },
    );
    let monitor = StatsMonitor::new()?;
    monitor.global::<Theme>().set_light(false);
    session_list::bind_monitor(&app, &monitor);
    {
        use slint::winit_030::{EventResult, WinitWindowAccessor, winit};
        let weak = monitor.as_weak();
        monitor.window().on_winit_window_event(move |_, event| {
            if let winit::event::WindowEvent::Focused(focused) = event
                && let Some(m) = weak.upgrade()
            {
                m.set_monitor_focused(*focused);
            }
            EventResult::Propagate
        });
    }
    let drag_owner = monitor.as_weak();
    monitor.on_start_drag(move || {
        use slint::winit_030::WinitWindowAccessor;
        let Some(m) = drag_owner.upgrade() else {
            return;
        };
        if m.get_monitor_input() {
            m.window().with_winit_window(|window| {
                let _ = window.drag_window();
            });
        }
    });
    let monitor_clock = slint::Timer::default();
    let mw = monitor.as_weak();
    monitor.set_now(session_list::now());
    monitor_clock.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_secs(1),
        move || {
            if let Some(m) = mw.upgrade() {
                m.set_now(session_list::now())
            }
        },
    );
    app.set_messages(ModelRc::default());
    // Start the window immediately. Inventory and account reads run off-thread.
    #[cfg(any(windows, target_os = "macos"))]
    let (notice_tx, notice_rx) = std::sync::mpsc::sync_channel::<serde_json::Value>(2);
    #[cfg(any(windows, target_os = "macos"))]
    let _notice_timer = {
        let timer = slint::Timer::default();
        if !std::env::args().any(|arg| matches!(arg.as_str(), "--smoke" | "--sync-fixture")) {
            let weak = app.as_weak();
            let mut router = native_notify::NotificationRouter::new(false);
            #[cfg(windows)]
            let platform = native_notify::windows_sink::WindowsNotificationSink::new();
            #[cfg(target_os = "macos")]
            let platform = mac_notifications::install();
            if let Ok(_sink) = platform {
                // Exact rollout events retain short turns between inventory
                // snapshots. Blocking bounded send never discards a completion;
                // disconnect ends the reader when the UI owner is dropped.
                thread::spawn(move || {
                    let mut feed = mobile_notices::DesktopFeed::new();
                    loop {
                        if let Ok(batch) = feed.poll()
                            && notice_tx.send(batch).is_err()
                        {
                            break;
                        }
                        thread::sleep(std::time::Duration::from_millis(750));
                    }
                });
                timer.start(
                    slint::TimerMode::Repeated,
                    std::time::Duration::from_millis(180),
                    move || {
                        let Some(ui) = weak.upgrade() else { return };
                        router.set_enabled(ui.get_notifications_enabled());
                        router.set_sources(ui.get_notice_sources());
                        while let Ok(rows) = notice_rx.try_recv() {
                            for notice in router.observe_events(&rows) {
                                #[cfg(windows)]
                                if let Err(error) = _sink.show(notice) {
                                    eprintln!("claudex_native_ui: {error}");
                                }
                                #[cfg(target_os = "macos")]
                                if let Some(id) = router.click(&notice.token) {
                                    let _ = mac_notifications::notify(
                                        &id,
                                        &notice.title,
                                        &notice.body,
                                        notice.kind == native_notify::NoticeKind::Question,
                                        ui.get_notice_sources() & native_notify::MUTED != 0,
                                    );
                                }
                            }
                        }
                        loop {
                            #[cfg(windows)]
                            let Some(token) = _sink.poll_click() else {
                                break;
                            };
                            #[cfg(windows)]
                            let clicked = router.click(&token);
                            #[cfg(target_os = "macos")]
                            let clicked = match mac_notifications::poll_click() {
                                Some(payload) => mac_notice_clock_ms().and_then(|now| {
                                    mac_notice_target(
                                        &payload,
                                        ui.get_notifications_enabled(),
                                        now,
                                        mac_notice_cutoff(),
                                    )
                                }),
                                None => break,
                            };
                            if let Some(id) = clicked {
                                activate_notice(&ui, id);
                            }
                        }
                    },
                );
            }
        }
        timer
    };
    // Account observations and chat discovery have independent costs and
    // lifetimes. A catalog scan must never hold back a new balance.
    let app_metrics = app.as_weak();
    let monitor_metrics = monitor.as_weak();
    let widget = Arc::new(std::sync::Mutex::new(WidgetParts::default()));
    let quota_widget = widget.clone();
    thread::spawn(move || {
        use std::time::{Duration, Instant};
        let mut previous = None;
        let mut sampled = Instant::now();
        loop {
            let stamp = data::quota_source_stamp();
            // The periodic sample also expires observations at reset boundaries
            // and rolls the hourly rate forward when no files changed.
            if previous.as_ref() != Some(&stamp) || sampled.elapsed() >= Duration::from_secs(15) {
                let (accounts, values) = data::desktop_quota_snapshot();
                sampled = Instant::now();
                previous = Some(stamp);
                quota_widget
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .observe(true, &values);
                let a = app_metrics.clone();
                let m = monitor_metrics.clone();
                if slint::invoke_from_event_loop(move || {
                    let Some(app) = a.upgrade() else { return };
                    account_list::publish(&app, &accounts);
                    app.set_stats_5h(values.0.clone().into());
                    app.set_stats_week(values.1.clone().into());
                    app.set_stats_rate(values.2.clone().into());
                    app.set_stats_auth(values.3.clone().into());
                    if let Some(monitor) = m.upgrade() {
                        monitor.set_stats_5h(values.0.into());
                        monitor.set_stats_week(values.1.into());
                        monitor.set_stats_rate(values.2.into());
                        monitor.set_stats_auth(values.3.into());
                    }
                })
                .is_err()
                {
                    break;
                }
            }
            thread::sleep(Duration::from_millis(500));
        }
    });
    let inventory_ui = app.as_weak();
    thread::spawn(move || {
        loop {
            let pulse = data::claude::pulse();
            // After a wake the last scan is out of date, however recent it is.
            let rows = sessions_within(std::time::Duration::from_millis(250));
            let active: Vec<_> = rows
                .iter()
                .filter(|r| r.active || r.pending || r.unread)
                .map(|r| {
                    (
                        r.id.as_str(),
                        r.title.as_str(),
                        r.active,
                        r.pending,
                        r.unread,
                    )
                })
                .collect();
            widget
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .observe(false, &active);
            let a = inventory_ui.clone();
            if slint::invoke_from_event_loop(move || {
                let Some(app) = a.upgrade() else { return };
                if app.get_current_view() == "stats" {
                    app.invoke_refresh_usage(false);
                }
                let rows = rows
                    .into_iter()
                    .map(|mut row| {
                        row.unread = read_state::reported_unread(
                            row.id.as_str(),
                            row.unread,
                            &read_state::cached_evidence(row.id.as_str()),
                        );
                        row
                    })
                    .collect::<Vec<_>>();
                let model = ModelRc::from(Rc::new(VecModel::from(rows)));
                app.set_sessions(model);
            })
            .is_err()
            {
                break;
            }
            list_wait(std::time::Duration::from_secs(15), pulse);
        }
    });
    let (notifications_enabled, start_with_windows, show, sources) = load_app_prefs();
    app.set_notice_sources(sources);
    let source_ui = app.as_weak();
    app.on_toggle_notice_source(move |bit| {
        if let Some(ui) = source_ui.upgrade()
            && matches!(bit, 1 | 2 | 4 | 8 | 16 | 32)
        {
            let next = ui.get_notice_sources() ^ bit;
            ui.set_notice_sources(next);
            save_app_prefs(
                ui.get_notifications_enabled(),
                load_app_prefs().1,
                ui.get_show_at_login(),
                next,
            );
        }
    });
    app.set_show_at_login(show);
    app.set_notifications_enabled(notifications_enabled);
    #[cfg(target_os = "macos")]
    if !notifications_enabled {
        // Upgrade/restart from an older disabled preference must also
        // invalidate its delivered notifications before a later opt-in.
        record_mac_notice_optout();
    }
    app.set_start_with_windows(start_with_windows);
    if !is_fixture() && _desktop_owner.is_some() {
        data::packed::clear();
        app.set_retry_enabled(retry::enabled().unwrap_or(false));
        retry::start();
        let w = app.as_weak();
        app.on_toggle_retry(move || {
            let Some(ui) = w.upgrade() else { return };
            if ui.get_retry_busy() {
                return;
            }
            let enabled = !ui.get_retry_enabled();
            ui.set_retry_busy(true);
            let w = w.clone();
            std::thread::spawn(move || {
                let result = retry::set_enabled(enabled).and_then(|_| retry::enabled());
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(a) = w.upgrade() {
                        a.set_retry_busy(false);
                        match result {
                            Ok(v) => {
                                a.set_retry_enabled(v);
                                a.set_retry_error("".into())
                            }
                            Err(_) => a.set_retry_error("Không lưu được cài đặt thử lại".into()),
                        }
                    }
                });
            });
        });
        let w = app.as_weak();
        app.on_read_retry_health(move || {
            if let Some(a) = w.upgrade() {
                a.set_retry_health(retry::status().into())
            }
        });
    }
    if !is_fixture() {
        if let Err(error) = claude_host::start() {
            eprintln!("claudex_native_ui: Claude relay unavailable: {error}");
        }
        addons::refresh_ours();
    }
    if !is_fixture()
        && (cfg!(windows) || start_with_windows)
        && std::env::var_os("CLAUDEX_PAIRING_KEY").is_none()
    {
        match startup::reconcile(start_with_windows) {
            Ok(effective) => {
                app.set_start_with_windows(effective);
                if !effective && start_with_windows {
                    app.set_startup_error(
                        "Windows đã tắt Claudex trong Ứng dụng khởi động.".into(),
                    );
                }
            }
            Err(error) => {
                app.set_startup_error(error.clone().into());
                eprintln!("claudex_native_ui: startup registration failed: {error}");
            }
        }
    }
    let (alpha, blur, input) = load_monitor_prefs();
    app.set_monitor_alpha(alpha);
    app.set_monitor_blur(blur);
    let input = input || !cfg!(any(windows, target_os = "macos"));
    app.set_monitor_supported(cfg!(any(windows, target_os = "macos")));
    app.set_monitor_input(input);
    monitor.set_monitor_alpha(alpha);
    monitor.set_monitor_blur(blur);
    monitor.set_monitor_input(input);
    monitor.set_surface_color(monitor_surface_color(alpha));
    monitor.set_blur_available(cfg!(any(windows, target_os = "macos")));
    monitor.set_system_material(cfg!(target_os = "macos"));
    // The monitor is an independent surface, but it is opt-in. It opens at
    // startup only if the user left it open the last time.
    app.set_monitor_visible(false);
    let (_window_state, monitor_was_open) =
        window_state::bind(&app, &monitor, draft_root.join("window-state.json"));
    if monitor_was_open
        || std::env::var_os("CLAUDEX_BLUR_PROBE_PATH").is_some()
        || std::env::args().any(|arg| arg == "--show-monitor")
    {
        let _ = monitor.window().show();
        schedule_monitor_blur(&monitor);
        app.set_monitor_visible(true);
    }
    // Test windows are short-lived and deliberately never own a shell icon.
    let _tray = if is_fixture() {
        None
    } else {
        match tray::install(&app) {
            Ok(controller) => Some(controller),
            Err(error) => {
                eprintln!("claudex_native_ui: tray unavailable: {error}");
                None
            }
        }
    };
    let weak = app.as_weak();
    app.on_switch_view(move |view| {
        if let Some(a) = weak.upgrade() {
            let view: slint::SharedString = session_list::view(view.as_str()).into();
            if view == "stats" {
                a.invoke_refresh_usage(false);
            }
            if view == "accounts" {
                a.invoke_refresh_claude();
            }
            if view == "settings" {
                a.invoke_read_addons();
            }
            a.set_current_view(view);
        }
    });
    questions::bind(&app, |body| Ok(transport::answer(&body)));
    picker::bind(&app, |body| Ok(transport::answer(body)));
    let _context_timer = context_window::bind(&app, |body| {
        if is_fixture() {
            Ok(serde_json::json!({"thread":body["thread"],"context":null}))
        } else {
            Ok(transport::answer(body))
        }
    });
    let weak = app.as_weak();
    let (tx, rx) = std::sync::mpsc::channel::<Option<String>>();
    let quit_host = tx.clone();
    let (stopped, host_closed) = std::sync::mpsc::sync_channel(1);
    let status = app.as_weak();
    let current = std::rc::Rc::new(std::cell::RefCell::new(initial_key.clone()));
    let show_key = current.clone();
    let show_ui = app.as_weak();
    app.on_show_pairing(move || {
        use base64::Engine;
        let Some(ui) = show_ui.upgrade() else { return };
        let key = show_key.borrow();
        if key.is_empty() {
            let mut bytes = [0u8; 32];
            if getrandom::fill(&mut bytes).is_err() {
                ui.set_host_status("Không tạo được mã an toàn".into());
                return;
            }
            ui.invoke_connect_remote(
                base64::engine::general_purpose::URL_SAFE_NO_PAD
                    .encode(bytes)
                    .into(),
            );
        } else {
            reveal_pairing(&ui, key.as_str());
        }
    });
    let outcome = std::rc::Rc::downgrade(&current);
    app.on_host_ready(move |key| {
        if let Some(current) = outcome.upgrade() {
            *current.borrow_mut() = key.to_string();
        }
    });
    app.set_has_key(!initial_key.is_empty());
    if let Some(error) = pairing_error {
        app.set_pairing_failure(error.clone().into());
        app.set_host_status(error.into());
    }
    thread::spawn(move || {
        let mut saved = initial_key;
        let mut host = None;
        let mut delay = 2;
        'serve: loop {
            let manual = if host.is_none() && !saved.is_empty() {
                None
            } else {
                let Ok(Some(value)) = rx.recv() else { break };
                Some(value)
            };
            let mut request = manual;
            loop {
                let key = request.as_deref().unwrap_or(&saved);
                let result = if host.is_some() && key == saved {
                    Ok(None)
                } else {
                    transport::start_with_key(key).map(Some)
                };
                let result = result.and_then(|candidate| {
                    if let Some(value) = request.as_ref().filter(|value| *value != &saved) {
                        save_pairing_key(value)
                            .map_err(|_| "Không lưu được mã ghép nối".to_string())?;
                    }
                    Ok(candidate)
                });
                let success = result.is_ok();
                let reveal = success && request.is_some();
                let message = match result {
                    Ok(candidate) => {
                        if let Some(h) = candidate {
                            host = Some(h);
                        }
                        if let Some(value) = request.take() {
                            saved = value;
                        }
                        delay = 2;
                        "Đã mở kết nối từ xa".to_string()
                    }
                    Err(e) if request.is_some() => e,
                    Err(_) => format!("Đang khôi phục kết nối · thử lại sau {delay}s"),
                };
                let value = reveal.then(|| saved.clone());
                let w = status.clone();
                if slint::invoke_from_event_loop(move || {
                    if let Some(ui) = w.upgrade() {
                        ui.set_host_busy(false);
                        ui.set_host_status(message.into());
                        if let Some(value) = value {
                            ui.invoke_host_ready(value.as_str().into());
                            ui.set_has_key(true);
                            ui.set_pairing_failure("".into());
                            if !ui.get_sidebar_collapsed() {
                                reveal_pairing(&ui, &value);
                            }
                        }
                    }
                })
                .is_err()
                {
                    break 'serve;
                }
                if success || host.is_some() || saved.is_empty() {
                    break;
                }
                request = match rx.recv_timeout(std::time::Duration::from_secs(delay)) {
                    Ok(Some(key)) => Some(key),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => None,
                    Ok(None) | Err(_) => break 'serve,
                };
                delay = (delay * 2).min(30);
            }
        }
        // The lifetime of a detached thread ends with the process. Make the
        // QUIC close explicit while the runtime and identity still exist.
        let ok = host.is_none_or(|endpoint| endpoint.close().is_ok());
        let _ = stopped.send(ok);
    });
    app.on_connect_remote(move |code| {
        let Some(ui) = weak.upgrade() else { return };
        let key = code.trim();
        if key.is_empty() {
            ui.set_connection_status("Thiếu mã ghép nối".into());
            return;
        }
        let queued = tx.send(Some(key.to_owned())).is_ok();
        ui.set_host_busy(queued);
        ui.set_host_status(
            if queued {
                "Đang khởi động kết nối…"
            } else {
                "Chưa mở được kết nối"
            }
            .into(),
        );
    });
    let reading = desktop_reading::Reading::bind(&app);
    let paging = std::rc::Rc::new(std::cell::RefCell::new(
        None::<std::sync::mpsc::SyncSender<()>>,
    ));
    let loading_page = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let busy_page = loading_page.clone();
    let trigger = paging.clone();
    let weak_scroll = app.as_weak();
    app.on_chat_scrolled(move |y| {
        if let Some(ui) = weak_scroll.upgrade()
            && ui.get_history_ready()
            && !busy_page.load(std::sync::atomic::Ordering::Acquire)
            && ui.get_history_more()
            && !ui.get_older_error()
            && (!ui.get_follow_end() || ui.get_chat_height() <= ui.get_chat_visible())
            && -y <= (ui.get_chat_visible() * 1.5).max(480.)
            && let Some(tx) = trigger.borrow().as_ref()
        {
            busy_page.store(
                tx.try_send(()).is_ok(),
                std::sync::atomic::Ordering::Release,
            );
        }
    });
    let weak = app.as_weak();
    let selection = Arc::new(std::sync::atomic::AtomicU64::new(0));
    app.on_select_session(move |i| {
        if let Some(a) = weak.upgrade() {
            if let Some(s) = a.get_sessions().iter().find(|row| row.id == i) {
                let restore_before = reading.select(&a, s.id.as_str(), a.get_notice_tail());
                if a.get_media_viewer_visible() {
                    a.invoke_close_media();
                }
                a.set_destination("".into());
                loading_page.store(false, std::sync::atomic::Ordering::Release);
                let loading_page = loading_page.clone();
                let (tx, rx) = std::sync::mpsc::sync_channel(1);
                *paging.borrow_mut() = Some(tx);
                a.set_anchor_height(0.);
                a.set_session_readonly(!s.control);
                a.set_selected_title(s.title.clone());
                a.set_selected_id(s.id.clone());
                context_window::clear(&a);
                // On mobile the list is a drawer.  Selecting a row should
                // reveal its chat immediately; otherwise the drawer remains
                // over the conversation and the user must press Back once
                // before seeing the content they just selected.
                if a.get_mobile_layout() {
                    a.set_sidebar_collapsed(true);
                }
                read_state::forget(s.id.as_str());
                a.set_history_ready(false);
                a.set_history_error(false);
                a.set_older_error(false);
                a.set_history_more(false);
                a.invoke_open_draft(s.id.clone());
                if !a.get_session_readonly() {
                    a.invoke_read_settings();
                } else {
                    a.set_picker_visible(false);
                }
                // Fresh/notification opens tail; manual returns restore this
                // chat's stable message anchor after its paged range reloads.
                a.set_messages(ModelRc::default());
                a.set_connection_status("Đang đọc lịch sử…".into());
                let selected_id = s.id.to_string();
                let weak_done = a.as_weak();
                let generation = selection.clone();
                let ticket = generation.fetch_add(1, std::sync::atomic::Ordering::AcqRel) + 1;
                let reading_ui = reading.clone();
                thread::spawn(move || {
                    let Some(mut reader) = data::Rollout::open(&selected_id) else {
                        let _ = slint::invoke_from_event_loop(move || {
                            if generation.load(std::sync::atomic::Ordering::Acquire) == ticket
                                && let Some(ui) = weak_done.upgrade()
                                && ui.get_selected_id() == selected_id
                            {
                                ui.set_history_error(true);
                                ui.set_connection_status("Không mở được lịch sử".into());
                            }
                        });
                        return;
                    };
                    let Ok(mut before) = reader.tail_boundary() else {
                        let _ = slint::invoke_from_event_loop(move || {
                            if generation.load(std::sync::atomic::Ordering::Acquire) == ticket
                                && let Some(ui) = weak_done.upgrade()
                                && ui.get_selected_id() == selected_id
                            {
                                ui.set_history_error(true);
                                ui.set_connection_status("Không đọc được lịch sử".into());
                            }
                        });
                        return;
                    };
                    let mut first = true;
                    let mut edge = None;
                    while generation.load(std::sync::atomic::Ordering::Acquire) == ticket {
                        let prepend = !first
                            && match rx.recv_timeout(std::time::Duration::from_millis(950)) {
                                Ok(()) => before > 0,
                                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                                Err(_) => false,
                            };
                        if !first
                            && let Some(mut now) = reader.moved()
                            && let Ok(end) = now.tail_boundary()
                        {
                            (reader, before, first, edge) = (now, end, true, None);
                            let (view, current) = (weak_done.clone(), generation.clone());
                            let _ = slint::invoke_from_event_loop(move || {
                                if current.load(std::sync::atomic::Ordering::Acquire) == ticket
                                    && let Some(ui) = view.upgrade()
                                {
                                    ui.set_messages(ModelRc::default());
                                }
                            });
                        }
                        let read_evidence = match reader.followed() {
                            Some(path) => read_state::evidence_of(&selected_id, path),
                            None => read_state::evidence(&selected_id),
                        };
                        let rows = if first || prepend {
                            // Only commit a page boundary after the entire read succeeds.
                            let mut next = before;
                            let page = reader.earlier(&mut next).and_then(|rows| {
                                let mut pages = vec![rows];
                                if first && let Some(target) = restore_before {
                                    while next > target {
                                        if generation.load(std::sync::atomic::Ordering::Acquire)
                                            != ticket
                                        {
                                            return Err(std::io::Error::new(
                                                std::io::ErrorKind::Interrupted,
                                                "chat selection changed",
                                            ));
                                        }
                                        pages.push(reader.earlier(&mut next)?);
                                    }
                                }
                                Ok(pages.into_iter().rev().flatten().collect::<Vec<_>>())
                            });
                            match page {
                                Ok(rows) => {
                                    before = next;
                                    rows
                                }
                                Err(_) if prepend => {
                                    let view = weak_done.clone();
                                    let current = generation.clone();
                                    let busy = loading_page.clone();
                                    let _ = slint::invoke_from_event_loop(move || {
                                        if current.load(std::sync::atomic::Ordering::Acquire)
                                            == ticket
                                            && let Some(ui) = view.upgrade()
                                        {
                                            busy.store(false, std::sync::atomic::Ordering::Release);
                                            ui.set_history_more(false);
                                            ui.set_older_error(true);
                                        }
                                    });
                                    continue;
                                }
                                Err(_) => {
                                    let _ = slint::invoke_from_event_loop(move || {
                                        if generation.load(std::sync::atomic::Ordering::Acquire)
                                            == ticket
                                            && let Some(ui) = weak_done.upgrade()
                                            && ui.get_selected_id() == selected_id
                                        {
                                            ui.set_history_error(true);
                                            ui.set_connection_status(
                                                "Không đọc được trang lịch sử".into(),
                                            );
                                        }
                                    });
                                    break;
                                }
                            }
                        } else {
                            reader.next_batch()
                        };
                        let latest = reader.edge();
                        if !first && latest != edge {
                            wake_list();
                        }
                        edge = latest;
                        if !first && rows.is_empty() && !prepend {
                            loading_page.store(false, std::sync::atomic::Ordering::Release);
                            // A revision can advance between the previous marker
                            // and its parsed page, even without a new display row.
                            let weak = weak_done.clone();
                            let selected = selected_id.clone();
                            let current = generation.clone();
                            let _ = slint::invoke_from_event_loop(move || {
                                if current.load(std::sync::atomic::Ordering::Acquire) == ticket
                                    && let Some(ui) = weak.upgrade()
                                    && ui.get_selected_id() == selected
                                {
                                    read_state::loaded(&selected, read_evidence);
                                }
                            });
                            continue;
                        }
                        let loading_page = loading_page.clone();
                        let reading_ui = reading_ui.clone();
                        let loaded_before = before;
                        let more = before > 0;
                        let weak_done = weak_done.clone();
                        let generation = generation.clone();
                        let selected_id = selected_id.clone();
                        let initial = first;
                        first = false;
                        let rows = rows
                            .into_iter()
                            .map(|(a, b, c, d)| {
                                let paths = display::apk_paths(&a, &b, &c);
                                let (formatted, parts) = if c.starts_with("action") {
                                    (b, Vec::new())
                                } else {
                                    display::prepare_body(&a, &b)
                                };
                                #[cfg(any(windows, target_os = "macos"))]
                                let attachments = desktop_media::resolve(&selected_id, &a, &c, &d);
                                #[cfg(not(any(windows, target_os = "macos")))]
                                let attachments = ();
                                (
                                    (a, formatted, c, d, String::new()),
                                    attachments,
                                    parts,
                                    paths,
                                )
                            })
                            .collect::<Vec<_>>();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = weak_done.upgrade() {
                                if ui.get_selected_id().as_str() == selected_id {
                                    if generation.load(std::sync::atomic::Ordering::Acquire)
                                        != ticket
                                    {
                                        return;
                                    }
                                    if prepend || initial {
                                        reading_ui.loaded(loaded_before);
                                        ui.set_history_more(more);
                                    }
                                    let messages = display::grouped(rows.into_iter().map(
                                        |(row, attachments, parts, paths)| {
                                            let mut message = display::formatted_message(row);
                                            display::attach_parts(&mut message, parts);
                                            display::attach_apks(&mut message, paths);
                                            #[cfg(any(windows, target_os = "macos"))]
                                            let message =
                                                desktop_media::attach(&ui, message, attachments);
                                            message
                                        },
                                    ));
                                    if prepend {
                                        loading_page
                                            .store(false, std::sync::atomic::Ordering::Release);
                                        let mut messages = messages;
                                        display::seam(&ui, &mut messages);
                                        reading_ui.before_prepend(&ui, messages.len());
                                        history_model::insert_older(&ui, messages);
                                        reading_ui.model_changed(&ui);
                                        return;
                                    }
                                    read_state::loaded(&selected_id, read_evidence);
                                    if !initial {
                                        let model = ui.get_messages();
                                        let mut added = 0;
                                        for m in messages {
                                            if display::append(&model, &m) {
                                                continue;
                                            }
                                            if let Some(i) = (0..model.row_count()).find(|&i| {
                                                model.row_data(i).is_some_and(|v| {
                                                    v.local_echo
                                                        && v.wire_body == m.wire_body
                                                        && v.body == m.body
                                                        && v.author == m.author
                                                })
                                            }) {
                                                model.set_row_data(i, m);
                                            } else {
                                                let _ = model.push_row(m);
                                                added += 1;
                                            }
                                        }
                                        ui.global::<Motion>().set_appending(added);
                                        reading_ui.model_changed(&ui);
                                        return;
                                    }
                                    ui.set_messages(history_model::new(messages));
                                    ui.set_history_ready(true);
                                    reading_ui.model_changed(&ui);
                                    ui.set_connection_status(
                                        if more {
                                            "Đã kết nối"
                                        } else {
                                            "Đã tải toàn bộ lịch sử"
                                        }
                                        .into(),
                                    );
                                }
                            }
                        });
                    }
                });
            }
        }
    });
    let weak = app.as_weak();
    app.on_choose_file(move |photos| {
        let Some(ui) = weak.upgrade() else { return };
        let id = ui.get_selected_id();
        if id.is_empty() || ui.get_choosing_file() {
            return;
        }
        ui.set_choosing_file(true);
        let weak = weak.clone();
        thread::spawn(move || {
            let dialog = rfd::FileDialog::new();
            let dialog = if photos {
                dialog.set_title("Đính kèm ảnh hoặc video").add_filter(
                    "Ảnh và video",
                    &[
                        "png", "jpg", "jpeg", "webp", "gif", "bmp", "heic", "avif", "mp4", "m4v",
                        "mov", "webm", "mkv", "avi",
                    ],
                )
            } else {
                dialog.set_title("Đính kèm tệp")
            };
            let files = dialog.pick_files().unwrap_or_default();
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = weak.upgrade() else { return };
                ui.set_choosing_file(false);
                for path in files {
                    if let Some(value) = path.to_str() {
                        ui.invoke_attach_path(id.clone(), value.into());
                    }
                }
            });
        });
    });
    let weak = app.as_weak();
    app.on_send_message(move |text| {
        let text = text.trim().to_owned();
        let Some(a) = weak.upgrade() else {
            return;
        };
        let thread = a.get_selected_id().to_string();
        if thread.is_empty() {
            a.set_connection_status("Chưa chọn phiên".into());
            return;
        }
        let text = composer::wire_text(&a, &text);
        if !a.invoke_begin_send(thread.clone().into(), text.clone().into()) {
            return;
        }
        let files = a
            .get_draft_files()
            .iter()
            .map(|f| std::path::PathBuf::from(f.path.as_str()))
            .collect::<Vec<_>>();
        let weak_done = a.as_weak();
        thread::spawn(move || {
            let result = if files.is_empty() {
                transport::send_message(&thread, &text)
            } else {
                #[cfg(any(windows, target_os = "macos"))]
                desktop_media::remember(&thread, &files);
                transport::send_message_with_files(&thread, &text, &files)
            };
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = weak_done.upgrade() {
                    ui.invoke_finish_send(thread.into(), result.err().unwrap_or_default().into());
                }
            });
        });
    });
    #[cfg(any(windows, target_os = "macos"))]
    desktop_media::bind(&app);
    app.on_open_claude(|id| {
        let id = id.to_string();
        std::thread::spawn(move || {
            if let Some(link) = data::communications::claude_link(&id) {
                apk_client::open_app(&link);
            }
        });
    });
    slash::bind(&app);
    let _updates = (!is_fixture()).then(|| updates::bind(&app, settings_root()));
    tool_details::bind(
        &app,
        false,
        std::sync::Arc::new(data::action_detail::read),
        std::sync::Arc::new(desktop_media::detail_picture),
    );
    let weak = app.as_weak();
    app.on_media_zoom_in(move || {
        if let Some(a) = weak.upgrade() {
            a.set_media_viewer_zoom((a.get_media_viewer_zoom() * 1.25).min(4.0));
        }
    });
    let weak = app.as_weak();
    app.on_media_zoom_out(move || {
        if let Some(a) = weak.upgrade() {
            a.set_media_viewer_zoom((a.get_media_viewer_zoom() / 1.25).max(0.5));
        }
    });
    let weak = app.as_weak();
    let monitor_weak = monitor.as_weak();
    app.on_toggle_monitor(move || {
        if let (Some(a), Some(m)) = (weak.upgrade(), monitor_weak.upgrade()) {
            let visible = !m.window().is_visible();
            if visible {
                if m.window().show().is_err() {
                    return;
                }
                schedule_monitor_blur(&m);
            } else {
                blur::clear();
                let _ = m.window().hide();
            }
            a.set_monitor_visible(visible);
        }
    });
    let weak = app.as_weak();
    let monitor_weak = monitor.as_weak();
    monitor.on_close_monitor(move || {
        if let Some(m) = monitor_weak.upgrade() {
            blur::clear();
            let _ = m.window().hide();
        }
        if let Some(a) = weak.upgrade() {
            a.set_monitor_visible(false);
        }
    });
    let app_weak = app.as_weak();
    monitor.window().on_close_requested(move || {
        blur::clear();
        if let Some(a) = app_weak.upgrade() {
            a.set_monitor_visible(false);
        }
        slint::CloseRequestResponse::HideWindow
    });
    let app_weak = app.as_weak();
    monitor.on_toggle_monitor_input(move || {
        if let Some(a) = app_weak.upgrade() {
            a.invoke_toggle_monitor_input();
        }
    });
    let monitor_weak = monitor.as_weak();
    let app_weak = app.as_weak();
    monitor.on_monitor_settings_changed(move || {
        if let (Some(m), Some(a)) = (monitor_weak.upgrade(), app_weak.upgrade()) {
            a.set_monitor_alpha(m.get_monitor_alpha());
            a.set_monitor_blur(m.get_monitor_blur());
            a.invoke_monitor_settings_changed();
        }
    });
    let weak = app.as_weak();
    app.on_toggle_sidebar(move || {
        if let Some(a) = weak.upgrade() {
            a.set_sidebar_collapsed(!a.get_sidebar_collapsed());
            a.invoke_save_sidebar();
        }
    });
    let weak = app.as_weak();
    let monitor_weak = monitor.as_weak();
    app.on_toggle_monitor_input(move || {
        if let (Some(a), Some(m)) = (weak.upgrade(), monitor_weak.upgrade()) {
            let input = !m.get_monitor_input();
            if m.window().is_visible() && configure_monitor_native(m.window(), input).is_err() {
                a.set_connection_status("Không thể đổi chế độ nhận thao tác".into());
                return;
            }
            a.set_monitor_input(input);
            m.set_monitor_input(input);
            a.invoke_monitor_settings_changed();
        }
    });
    let weak = app.as_weak();
    app.on_toggle_notifications(move || {
        if let Some(a) = weak.upgrade() {
            let value = !a.get_notifications_enabled();
            #[cfg(target_os = "macos")]
            if !value {
                record_mac_notice_optout();
            }
            a.set_notifications_enabled(value);
            save_app_prefs(
                value,
                load_app_prefs().1,
                a.get_show_at_login(),
                a.get_notice_sources(),
            );
        }
    });
    let weak = app.as_weak();
    app.on_toggle_login_window(move || {
        if let Some(a) = weak.upgrade() {
            a.set_show_at_login(!a.get_show_at_login());
            save_app_prefs(
                a.get_notifications_enabled(),
                load_app_prefs().1,
                a.get_show_at_login(),
                a.get_notice_sources(),
            );
        }
    });
    let weak = app.as_weak();
    app.on_toggle_startup(move || {
        if let Some(a) = weak.upgrade() {
            let value = !a.get_start_with_windows();
            match if is_fixture() {
                Ok(())
            } else {
                startup::apply(value)
            } {
                Ok(()) => {
                    a.set_startup_error("".into());
                    a.set_start_with_windows(value);
                    save_app_prefs(
                        a.get_notifications_enabled(),
                        value,
                        a.get_show_at_login(),
                        a.get_notice_sources(),
                    );
                }
                Err(error) => {
                    a.set_startup_error(error.clone().into());
                    eprintln!("claudex_native_ui: startup registration failed: {error}");
                }
            }
        }
    });
    let weak = app.as_weak();
    let monitor_weak = monitor.as_weak();
    app.on_monitor_settings_changed(move || {
        if let (Some(a), Some(m)) = (weak.upgrade(), monitor_weak.upgrade()) {
            m.set_monitor_alpha(a.get_monitor_alpha());
            m.set_monitor_blur(a.get_monitor_blur());
            m.set_surface_color(monitor_surface_color(a.get_monitor_alpha()));
            if m.window().is_visible() {
                apply_monitor_blur(&m);
            }
            save_monitor_prefs(
                a.get_monitor_alpha(),
                a.get_monitor_blur(),
                a.get_monitor_input(),
            );
        }
    });
    if let Some(path) = std::env::var_os("CLAUDEX_MEDIA_VIEWER_PROBE_PATH") {
        let path = std::path::PathBuf::from(path);
        app.set_media_viewer_kind("image".into());
        app.set_media_viewer_label(path.to_string_lossy().to_string().into());
        app.set_media_viewer_zoom(1.0);
        if let Ok(image) = slint::Image::load_from_path(&path) {
            app.set_media_viewer_image(image);
        }
        app.set_media_viewer_visible(true);
    }
    let background = std::env::args().any(|arg| arg == "--background");
    if !background || (!is_fixture() && (_tray.is_none() || show)) {
        app.show()?;
        #[cfg(windows)]
        paint_again(&app);
    }
    #[cfg(windows)]
    let _activation_probe = notice_activation_probe(&app);
    let result = slint::run_event_loop_until_quit();
    life_log::note(
        "loop-ended",
        if result.is_ok() {
            "ok"
        } else {
            "platform-error"
        },
    );
    // Hiding to tray never ends the event loop. Only an actual quit retires
    // the host. A slow relay must not keep the app alive indefinitely.
    let _ = quit_host.send(None);
    blur::clear();
    if !matches!(
        host_closed.recv_timeout(std::time::Duration::from_millis(1800)),
        Ok(true)
    ) {
        eprintln!("claudex_peer: graceful shutdown unconfirmed");
    }
    result
}

#[cfg(target_os = "android")]
fn main() {}
