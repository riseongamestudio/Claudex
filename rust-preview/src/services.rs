//! Background workers are owned by the application, never by a chat view.
use crate::{
    history::{Chat, Res},
    notices,
    preferences::{self, Prefs},
    recovery, relay,
    watchdog::Watchdog,
};
use dioxus::prelude::*;
use std::{path::PathBuf, time::Duration};
fn folder() -> Res<PathBuf> {
    let root = relay::base()?.join("rust-preview");
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    Ok(root)
}
// Keep the last completed observation in process. A phone reading the
// journal must not run a second watchdog tick or probe Desktop on each poll.
static RETRY_HEALTH: std::sync::Mutex<Option<(bool, String)>> = std::sync::Mutex::new(None);
pub(crate) fn retry_health() -> Option<(bool, String)> {
    RETRY_HEALTH.lock().ok().and_then(|status| status.clone())
}
pub const OLD_RETRY: &str = "Bản cũ vẫn bật thử lại. Cockdex Rust đang chờ chuyển.";
fn describe(code: &str) -> String {
    match code {
        "legacy_watchdog_enabled" => OLD_RETRY.into(),
        "legacy_watchdog_state_unknown" => {
            "Chưa xác nhận được trạng thái tự khôi phục của bản cũ.".into()
        }
        "native_recovery_unavailable" => "Relay hiện tại chưa hỗ trợ tự khôi phục.".into(),
        "owner_changed" | "source_changed" | "failed_turn_changed" => {
            "Trạng thái phiên thay đổi. Đang kiểm tra lại.".into()
        }
        "Không kết nối được với Codex Desktop" | "Chưa kết nối được với Codex Desktop" => {
            "Chưa kết nối được với Codex Desktop".into()
        }
        "watchdog_ledger_unavailable" => "Không mở được nhật ký khôi phục".into(),
        _ => "Chưa tự khôi phục được. Kiểm tra kết nối với Codex Desktop.".into(),
    }
}
#[component]
pub fn Background(
    prefs: Signal<Prefs>,
    chats: Signal<Res<Vec<Chat>>>,
    mut health: Signal<String>,
) -> Element {
    let mut notify_issue = use_signal(String::new);
    let mut retry_issue = use_signal(String::new);
    use_effect(move || {
        let status = [notify_issue(), retry_issue()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        if *health.peek() != status {
            health.set(status)
        }
    });
    use_future(move || async move {
        if preferences::sandbox() {
            return;
        }
        let mut reader = None;
        loop {
            let preference = prefs.peek().notifications;
            if !preference.enabled {
                reader = None;
                if !notify_issue.peek().is_empty() {
                    notify_issue.set(String::new())
                }
            } else if let Ok(list) = {
                let snapshot = chats.peek().clone();
                snapshot
            } {
                let old = reader.take();
                let result = tokio::task::spawn_blocking(move || {
                    let mut watcher = match old {
                        Some(w) => w,
                        None => notices::Watcher::new(&folder()?)?,
                    };
                    watcher.poll(&list, &preference)?;
                    Ok::<_, String>(watcher)
                })
                .await;
                match result {
                    Ok(Ok(w)) => {
                        reader = Some(w);
                        if !notify_issue.peek().is_empty() {
                            notify_issue.set(String::new())
                        }
                    }
                    _ => notify_issue.set("Không đọc được sự kiện thông báo".into()),
                }
            }
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
    });
    use_future(move || async move {
        if preferences::sandbox() {
            return;
        }
        let mut ledger = None;
        loop {
            let mut delay = 2;
            let mut issue = String::new();
            let before = prefs.peek().retry;
            let since = prefs.peek().retry_since_ms;
            if before {
                let old = ledger.take();
                let result = tokio::task::spawn_blocking(move || {
                    let mut watchdog = match old {
                        Some(w) => w,
                        None => Watchdog::open(&folder()?.join("recovery.sqlite"), Some(true))?,
                    };
                    let result = recovery::tick(&mut watchdog);
                    Ok::<_, String>((watchdog, result))
                })
                .await;
                match result {
                    Ok(Ok((w, res))) => {
                        ledger = Some(w);
                        if let Err(e) = res {
                            issue = describe(&e)
                        }
                    }
                    _ => issue = "Không mở được nhật ký khôi phục".into(),
                }
                delay = if issue.is_empty() { 12 } else { 30 };
            } else {
                ledger = None
            }
            if prefs.peek().retry != before || prefs.peek().retry_since_ms != since {
                continue;
            }
            if let Ok(mut status) = RETRY_HEALTH.lock() {
                *status = Some((before, issue.clone()));
            }
            if issue != *retry_issue.peek() {
                retry_issue.set(issue)
            }
            for _ in 0..delay {
                tokio::time::sleep(Duration::from_secs(1)).await;
                if prefs.peek().retry != before || prefs.peek().retry_since_ms != since {
                    break;
                }
            }
        }
    });
    rsx! {}
}
