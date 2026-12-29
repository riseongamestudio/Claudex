//! Native desktop retry service. Import and Settings reads never dispatch.
//! Policy is shared with the existing client; discovery/transport are narrow ports.
use rusqlite::{Connection, OpenFlags};
use std::{
    path::PathBuf,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
#[path = "retry_history.rs"]
mod history;
#[path = "retry_preferences.rs"]
mod preferences;
#[path = "retry_recovery.rs"]
mod recovery;
#[path = "retry_relay.rs"]
mod relay;
#[path = "../../src/watchdog.rs"]
pub mod watchdog;
pub type Result<T> = std::result::Result<T, String>;
static STARTED: AtomicBool = AtomicBool::new(false);
static HEALTH: OnceLock<Mutex<String>> = OnceLock::new();
fn health_cell() -> &'static Mutex<String> {
    HEALTH.get_or_init(|| Mutex::new(String::new()))
}
pub fn status() -> String {
    health_cell()
        .lock()
        .map(|s| s.clone())
        .unwrap_or_else(|_| "Không đọc được trạng thái khôi phục".into())
}
fn root() -> Result<PathBuf> {
    Ok(relay::base()?.join("rust-preview"))
}
fn legacy_root() -> Result<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .ok_or_else(|| "legacy_watchdog_state_unknown".into())
    }
    #[cfg(not(windows))]
    {
        std::env::home_dir()
            .map(|h| h.join("Library/Application Support"))
            .ok_or_else(|| "legacy_watchdog_state_unknown".into())
    }
}
pub fn enabled() -> Result<bool> {
    Ok(preferences::load()?.retry)
}
/// Explicit user setting only. Enabling starts at now; never revives historical errors.
pub fn set_enabled(value: bool) -> Result<()> {
    if preferences::sandbox() {
        return Err("Chế độ kiểm thử".into());
    }
    let mut prefs = preferences::load()?;
    if prefs.retry == value {
        return Ok(());
    }
    prefs.retry = value;
    if value {
        prefs.retry_since_ms = chrono::Utc::now().timestamp_millis();
    }
    preferences::write_at(&root()?, prefs)?;
    if value {
        // Switching it on is the user's explicit choice of owner. When an old
        // copy still holds the ledger this takes it over; a refusal (nothing to
        // take, or an unfinished old operation) stays visible through status().
        let _ = recovery::transfer_retry();
    }
    Ok(())
}
fn describe(code: &str) -> String {
    match code {
        "legacy_watchdog_enabled" => {
            "Bản cũ đang giữ quyền thử lại. Tắt rồi bật lại công tắc để Claudex nhận.".into()
        }
        "legacy_watchdog_state_unknown" => {
            "Chưa xác nhận được trạng thái thử lại của bản cũ.".into()
        }
        "native_recovery_unavailable" => "Relay hiện tại chưa hỗ trợ tự khôi phục.".into(),
        "watchdog_ledger_unavailable" => "Không mở được nhật ký khôi phục.".into(),
        "owner_changed" | "source_changed" | "failed_turn_changed" => {
            "Trạng thái phiên thay đổi. Đang kiểm tra lại.".into()
        }
        _ => "Chưa tự khôi phục được. Kiểm tra kết nối Codex Desktop.".into(),
    }
}
/// Call once at ordinary desktop startup. Never call this in fixture/demo/smoke mode.
/// The caller must ensure the retired desktop UI service is no longer running:
/// both implementations deliberately use the same durable recovery ledger.
pub fn start() {
    if preferences::sandbox() || STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    std::thread::spawn(|| {
        let mut ledger = None;
        loop {
            let mut issue = String::new();
            let before = preferences::load();
            let active = before.as_ref().is_ok_and(|p| p.retry);
            let mut delay = 2;
            if active {
                let result = (|| -> Result<()> {
                    if ledger.is_none() {
                        let folder = root()?;
                        std::fs::create_dir_all(&folder)
                            .map_err(|_| "watchdog_ledger_unavailable")?;
                        ledger = Some(watchdog::Watchdog::open(
                            &folder.join("recovery.sqlite"),
                            Some(true),
                        )?);
                    }
                    recovery::tick(ledger.as_mut().unwrap())?;
                    Ok(())
                })();
                if let Err(error) = result {
                    issue = describe(&error);
                }
                delay = if issue.is_empty() { 12 } else { 30 };
            } else {
                ledger = None;
                if before.is_err() {
                    issue = "Không đọc được cài đặt tự thử lại.".into();
                }
            }
            if let Ok(mut health) = health_cell().lock() {
                *health = issue;
            }
            for _ in 0..delay {
                std::thread::sleep(Duration::from_secs(1));
                let next = preferences::load();
                if next.as_ref().ok().map(|p| (p.retry, p.retry_since_ms))
                    != before.as_ref().ok().map(|p| (p.retry, p.retry_since_ms))
                {
                    break;
                }
            }
        }
    });
}
#[derive(Clone, Debug)]
pub struct Entry {
    pub thread: String,
    pub at: String,
    pub state: String,
    pub label: String,
}
/// Read-only journal: opening Settings never reinitializes the live watchdog.
pub fn entries() -> Result<Vec<Entry>> {
    let file = root()?.join("recovery.sqlite");
    if !file
        .try_exists()
        .map_err(|_| "watchdog_ledger_unavailable")?
    {
        return Ok(Vec::new());
    }
    let db = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|_| "watchdog_ledger_unavailable")?;
    db.busy_timeout(Duration::from_millis(180))
        .map_err(|_| "watchdog_ledger_unavailable")?;
    let mut q=db.prepare("SELECT thread_id,updated_at,state,reason,due_at FROM (SELECT thread_id,updated_at,state,reason,due_at FROM operations ORDER BY updated_at DESC LIMIT 8) UNION ALL SELECT json_extract(payload_json,'$.thread_id'),created_at,json_extract(payload_json,'$.kind'),'',0 FROM (SELECT payload_json,created_at FROM alerts ORDER BY created_at DESC LIMIT 8) WHERE json_valid(payload_json) AND json_type(payload_json,'$.thread_id')='text' ORDER BY 2 DESC LIMIT 8").map_err(|_|"watchdog_ledger_unavailable")?;
    let clock = |s: f64| {
        chrono::DateTime::from_timestamp(s as i64, 0)
            .map(|t| {
                t.with_timezone(&chrono::Local)
                    .format("%d/%m · %H:%M")
                    .to_string()
            })
            .unwrap_or_default()
    };
    let rows = q
        .query_map([], |r| {
            let state: String = r.get(2)?;
            let reason: String = r.get(3)?;
            let due: f64 = r.get(4)?;
            let label = if state == "queued" && due > chrono::Utc::now().timestamp() as f64 {
                format!("Chờ thử lại lúc {}", clock(due))
            } else {
                match state.as_str() {
                    "accepted" => "Codex đã nhận yêu cầu tiếp tục",
                    "submitted" => "Đang chờ biên nhận",
                    "uncertain" => "Chưa rõ kết quả · Không tự gửi lại",
                    "model_stall" => "Chưa có phản hồi từ model trong 40 phút",
                    "tool_stall" => "Công cụ chưa phản hồi trong 45 phút",
                    "queued" if reason == "relay_update_pending" => {
                        "Chờ Codex Desktop mở lại để nạp cầu nối mới"
                    }
                    "queued" => "Đang chờ kiểm tra lại",
                    _ => match reason.as_str() {
                        "failed_turn_changed" => "Trạng thái lượt đã thay đổi hoặc bị tạm dừng",
                        "configuration_changed" => "Đã đổi model hoặc effort",
                        "superseded" => "Chat có hoạt động mới",
                        "retry_window_expired" => "Đã hết thời gian thử lại",
                        "pending_native_request" => "Đang chờ bạn trả lời",
                        "pending_uncertain_operation" => "Còn thao tác chưa rõ kết quả",
                        "goal_identity_changed" | "goal_not_resumable" => {
                            "Mục tiêu đã thay đổi hoặc tạm dừng"
                        }
                        _ => "Không thể tiếp tục tự động",
                    },
                }
                .into()
            };
            Ok(Entry {
                thread: r.get(0)?,
                at: clock(r.get(1)?),
                state,
                label,
            })
        })
        .map_err(|_| "watchdog_ledger_unavailable")?;
    rows.collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|_| "watchdog_ledger_unavailable".into())
}
