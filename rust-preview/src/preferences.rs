use crate::{
    os_integration::{self, NotificationPreferences, StartupSettings},
    relay,
    ui::Icon,
};
use dioxus::prelude::*;
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::Path;
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub notifications: NotificationPreferences,
    pub startup: StartupSettings,
    pub retry: bool,
    pub retry_since_ms: i64,
    pub tray: bool,
}
impl Default for Prefs {
    fn default() -> Self {
        Self {
            notifications: NotificationPreferences {
                enabled: true,
                ..Default::default()
            },
            startup: StartupSettings {
                enabled: false,
                show_window: false,
            },
            retry: false,
            retry_since_ms: 0,
            tray: true,
        }
    }
}
fn db(root: &Path) -> Result<Connection, String> {
    std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let c = Connection::open(root.join("preferences.sqlite")).map_err(|e| e.to_string())?;
    c.execute_batch("CREATE TABLE IF NOT EXISTS settings (id INTEGER PRIMARY KEY CHECK(id=1), value TEXT NOT NULL);").map_err(|e|e.to_string())?;
    Ok(c)
}
fn read_at(root: &Path) -> Result<Prefs, String> {
    if !root.join("preferences.sqlite").exists() {
        return Ok(Prefs::default());
    }
    let raw: Option<String> = db(root)?
        .query_row("SELECT value FROM settings WHERE id=1", [], |row| {
            row.get(0)
        })
        .optional()
        .map_err(|e| e.to_string())?;
    raw.map(|s| serde_json::from_str(&s).map_err(|e| e.to_string()))
        .transpose()
        .map(|v| v.unwrap_or_default())
}
pub(crate) fn write_at(root: &Path, value: Prefs) -> Result<(), String> {
    db(root)?
        .execute(
            "INSERT OR REPLACE INTO settings(id,value) VALUES(1,?1)",
            [serde_json::to_string(&value).map_err(|e| e.to_string())?],
        )
        .map_err(|e| e.to_string())?;
    Ok(())
}
pub fn sandbox() -> bool {
    std::env::args().any(|a| {
        matches!(
            a.as_str(),
            "--demo" | "--smoke" | "--demo-html" | "--sync-fixture"
        )
    })
}
pub fn load() -> Result<Prefs, String> {
    if sandbox() {
        return Ok(Prefs::default());
    }
    read_at(&relay::base()?.join("rust-preview"))
}
fn apply(old: Prefs, new: Prefs) -> Result<(), String> {
    if sandbox() {
        return Ok(());
    }
    let root = relay::base()?.join("rust-preview");
    if old.startup != new.startup {
        let before = os_integration::startup_registration(&old.startup)?;
        if before.enabled && !before.command_matches {
            return Err(
                "Đã có mục khởi động từ vị trí khác. Hãy mở đúng bản Cockdex đã đăng ký.".into(),
            );
        }
        os_integration::apply_startup(&new.startup)?;
        let actual = os_integration::startup_registration(&new.startup);
        if !actual.is_ok_and(|v| {
            v.enabled == new.startup.enabled
                && v.show_window == new.startup.show_window
                && v.command_matches
        }) {
            let _ = os_integration::apply_startup(&old.startup);
            return Err("Không xác nhận được cài đặt khởi động.".into());
        }
    }
    if let Err(e) = write_at(&root, new) {
        if old.startup != new.startup {
            let _ = os_integration::apply_startup(&old.startup);
        }
        return Err(e);
    }
    Ok(())
}
pub fn first_launch() -> bool {
    if std::env::args_os().any(|a| a == "--smoke") {
        return true;
    }
    if sandbox() || std::env::args_os().len() != 1 {
        return false;
    }
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    if !matches!(
        exe.file_name().and_then(|s| s.to_str()),
        Some("Cockdex.exe" | "Cockdex")
    ) {
        return false;
    }
    relay::base().is_ok_and(|base| {
        matches!(
            base.join("rust-preview/preferences.sqlite").try_exists(),
            Ok(false)
        )
    })
}
#[component]
pub fn Welcome(mut prefs: Signal<Prefs>, mut opened: Signal<bool>) -> Element {
    let startup = use_signal(|| true);
    let retry = use_signal(|| true);
    let notices = use_signal(|| true);
    let mut saving = use_signal(|| false);
    let mut error = use_signal(String::new);
    let finish = use_callback(move |enable: bool| {
        if saving() {
            return;
        }
        let old = prefs();
        let mut next = old;
        next.startup.enabled = enable && startup();
        next.startup.show_window = false;
        next.retry = enable && retry();
        next.retry_since_ms = chrono::Utc::now().timestamp_millis();
        next.notifications.enabled = enable && notices();
        saving.set(true);
        spawn(async move {
            let result = tokio::task::spawn_blocking(move || apply(old, next)).await;
            match result {
                Ok(Ok(())) => {
                    prefs.set(next);
                    opened.set(false)
                }
                Ok(Err(e)) => error.set(e),
                Err(_) => error.set("Chưa lưu được lựa chọn.".into()),
            }
            saving.set(false);
        });
    });
    rsx! {
        div{class:"prefShade","data-closing":!opened(),onclick:move|_|finish.call(false),onkeydown:move|e|if e.key()==Key::Escape{finish.call(false)},
            div{class:"prefDialog",role:"dialog",aria_modal:"true",aria_label:"Thiết lập Cockdex",onclick:move|e|e.stop_propagation(),
                div{class:"prefHeader",strong{"Thiết lập Cockdex"}button{class:"icon",disabled:saving(),aria_label:"Để sau",onclick:move|_|finish.call(false),Icon{name:"close"}}}
                div{class:"prefScroll",
                for (name,mut value) in [("Khởi động ở khay khi đăng nhập",startup),("Báo câu hỏi và kết quả",notices),("Thử lại khi chat gặp lỗi",retry)]{
                    button{class:"prefRow",role:"switch",aria_checked:value(),disabled:saving(),onclick:move|_|value.toggle(),span{"{name}"}span{class:"switchTrack"}}
                }
                small{"Chỉ thử lại lỗi mới. Giữ nguyên model, effort và các phiên bạn đã chủ động dừng."}
                if !error().is_empty(){p{role:"alert","{error}"}}
                div{class:"setupActions",button{disabled:saving(),onclick:move|_|finish.call(false),"Để sau"}
                    button{disabled:saving(),onclick:move|_|finish.call(true),"Bắt đầu"}}}
            }
        }
    }
}
#[component]
pub fn Settings(
    mut rail_right: Signal<bool>,
    mut prefs: Signal<Prefs>,
    mut opened: Signal<bool>,
    health: Signal<String>,
    chats: Signal<crate::history::Res<Vec<crate::history::Chat>>>,
    mut saving: Signal<bool>,
    mut failure: Signal<String>,
) -> Element {
    // Freeze section order for this opening so a background check cannot move a tap target.
    let checks = use_context::<Signal<crate::updates::CheckState>>();
    let mut phone = use_signal(|| false);
    let update_first = use_hook(move || checks.peek().available.is_some());
    let p = prefs();
    let change = use_callback(move |i: usize| {
        if saving() {
            return;
        }
        let old = prefs.peek().clone();
        let mut next = old;
        let value = match i {
            0 => &mut next.notifications.enabled,
            1 => &mut next.notifications.questions,
            2 => &mut next.notifications.completions,
            3 => &mut next.notifications.muted,
            4 => &mut next.retry,
            5 => &mut next.startup.enabled,
            6 => &mut next.startup.show_window,
            _ => &mut next.tray,
        };
        *value = !*value;
        if i == 4 && next.retry {
            next.retry_since_ms = chrono::Utc::now().timestamp_millis();
        }
        saving.set(true);
        failure.set(String::new());
        dioxus::dioxus_core::spawn_forever(async move {
            match tokio::task::spawn_blocking(move || apply(old, next)).await {
                Ok(Ok(())) => prefs.set(next),
                Ok(Err(e)) => failure.set(e),
                Err(_) => failure.set("Không lưu được cài đặt.".into()),
            }
            saving.set(false)
        });
    });
    let transfer = use_callback(move |_: ()| {
        if saving() || sandbox() {
            return;
        }
        saving.set(true);
        failure.set(String::new());
        dioxus::dioxus_core::spawn_forever(async move {
            match tokio::task::spawn_blocking(crate::recovery::transfer_retry).await {
                Ok(Ok(next)) => prefs.set(next),
                Ok(Err(e)) => failure.set(e),
                Err(_) => failure.set("Chưa xác nhận được việc chuyển thử lại.".into()),
            }
            saving.set(false);
        });
    });
    let rows = [
        ("Thông báo", p.notifications.enabled),
        ("Có câu hỏi cần trả lời", p.notifications.questions),
        ("Hoàn thành tác vụ", p.notifications.completions),
        ("Tắt âm thanh", p.notifications.muted),
        ("Thử lại khi chat gặp lỗi", p.retry),
        ("Khởi động khi đăng nhập", p.startup.enabled),
        ("Hiện cửa sổ lúc khởi động", p.startup.show_window),
        ("Thu vào khay khi đóng", p.tray),
    ];
    rsx! {
    div{class:"prefShade","data-closing":!opened(),onclick:move|_|opened.set(false),onkeydown:move|e|if e.key()==Key::Escape{opened.set(false)},
    div{class:"prefDialog",role:"dialog",aria_modal:"true",aria_label:"Cài đặt",onclick:move|e|e.stop_propagation(),
    div{class:"prefHeader",strong{"Cài đặt"}button{class:"icon",aria_label:"Đóng",onmounted:move|e|async move{let _=e.set_focus(true).await;},onclick:move|_|opened.set(false),Icon{name:"close"}}}
    div{class:"prefTabs",role:"tablist",
      for (label,is_phone) in [("Chung",false),("Điện thoại",true)]{
        button{role:"tab",aria_selected:phone()==is_phone,onclick:move|_|{phone.set(is_phone);let _=document::eval("document.querySelector('.prefScroll').scrollTop=0");},"{label}"}
      }
    }
    div{class:"prefScroll",
    if phone(){div{class:"prefTabBody",crate::pairing::Pairing{}}}else{
    div{class:"prefTabBody",
    button{class:"prefRow railPlacement",role:"switch",aria_checked:rail_right(),onclick:move|_|{
        rail_right.toggle();crate::viewprefs::set("rail-right",rail_right() as usize);
    },span{"Thanh bên ở bên phải"}span{class:"switchTrack"}}
    if update_first {UpdateSettings{}}
    RelayStatus{}
    RelaySetup{}
    for (i,(name,value)) in rows.into_iter().enumerate(){
    if i==4{div{class:"prefGroup","Khôi phục"}}
    if i==5{div{class:"prefGroup","Ứng dụng"}}
    button{class:"prefRow",role:"switch",aria_checked:value,disabled:saving()||(i>0&&i<4&&!p.notifications.enabled),onclick:move|_|change.call(i),span{"{name}"}span{class:"switchTrack"}}
    if i==4{small{"Giữ model và effort của phiên. Không tự tiếp tục khi bạn chủ động dừng."} if cfg!(windows) && p.retry && health().contains(crate::services::OLD_RETRY) {
        button{class:"prefRow",disabled:saving(),onclick:move|_|transfer.call(()),
            span{"Chuyển tự thử lại sang Cockdex Rust"}Icon{name:"chevron"}}
        small{"Tắt thử lại ở bản cũ và chỉ nhận các lỗi mới từ lúc chuyển."}
    }
    RecoveryLog{chats}}
    }
    if !update_first {UpdateSettings{}}
    }}
    if !health().is_empty(){p{role:"status","{health}"}}
    if !failure().is_empty(){p{role:"alert","{failure}"}}
    }
    }
    }
    }
}
#[derive(Clone, PartialEq, Serialize)]
pub(crate) struct RecoveryEntry {
    thread: String,
    at: String,
    state: String,
    label: String,
}

// Opening Settings must never run Watchdog::initialize: it converts interrupted
// submissions to uncertain and would race a live dispatch.
pub(crate) fn recovery_entries() -> rusqlite::Result<Vec<RecoveryEntry>> {
    let file = relay::base()
        .map_err(|_| rusqlite::Error::InvalidPath("recovery".into()))?
        .join("rust-preview/recovery.sqlite");
    if matches!(file.try_exists(), Ok(false)) {
        return Ok(Vec::new());
    }
    let db = Connection::open_with_flags(file, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(std::time::Duration::from_millis(180))?;
    let mut q = db.prepare(
        "SELECT thread_id,updated_at,state,reason,due_at FROM
          (SELECT thread_id,updated_at,state,reason,due_at FROM operations ORDER BY updated_at DESC LIMIT 8)
         UNION ALL SELECT json_extract(payload_json,'$.thread_id'),created_at,
            json_extract(payload_json,'$.kind'),'',0 FROM
          (SELECT payload_json,created_at FROM alerts ORDER BY created_at DESC LIMIT 8)
          WHERE json_valid(payload_json) AND json_type(payload_json,'$.thread_id')='text'
         ORDER BY 2 DESC LIMIT 8")?;
    let rows = q.query_map([], |r| {
        let state: String = r.get(2)?;
        let reason: String = r.get(3)?;
        let clock = |seconds: f64| {
            chrono::DateTime::from_timestamp(seconds as i64, 0)
                .map(|t| {
                    t.with_timezone(&chrono::Local)
                        .format("%d/%m · %H:%M")
                        .to_string()
                })
                .unwrap_or_default()
        };
        let label = match state.as_str() {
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
                "configuration_changed" => "Đã đổi model hoặc effort",
                "superseded" => "Đã bỏ lượt chờ vì chat có hoạt động mới",
                "retry_window_expired" => "Đã hết thời gian thử lại",
                "pending_native_request" => "Đang chờ bạn trả lời",
                "pending_uncertain_operation" => "Còn thao tác chưa rõ kết quả",
                "goal_identity_changed" | "goal_not_resumable" => {
                    "Mục tiêu đã thay đổi hoặc tạm dừng"
                }
                "failed_turn_changed" => "Trạng thái chat đã thay đổi",
                _ => "Không thể tiếp tục tự động",
            },
        };
        let due: f64 = r.get(4)?;
        let label = if state == "queued" && due > chrono::Utc::now().timestamp() as f64 {
            format!("Chờ thử lại lúc {}", clock(due))
        } else {
            label.to_owned()
        };
        Ok(RecoveryEntry {
            thread: r.get(0)?,
            at: clock(r.get(1)?),
            state,
            label,
        })
    })?;
    rows.collect()
}

#[component]
fn RecoveryLog(chats: Signal<crate::history::Res<Vec<crate::history::Chat>>>) -> Element {
    let mut entries = use_signal(|| None);
    use_future(move || async move {
        loop {
            let snapshot = tokio::task::spawn_blocking(recovery_entries)
                .await
                .ok()
                .and_then(Result::ok);
            if *entries.peek() != Some(snapshot.clone()) {
                entries.set(Some(snapshot));
            }
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        }
    });
    let Some(snapshot) = entries() else {
        return rsx! {};
    };
    let Some(rows) = snapshot else {
        return rsx! {small{"Chưa đọc được nhật ký khôi phục."}};
    };
    if rows.is_empty() {
        return rsx! {};
    }
    rsx! {
        details {class:"retryLog",
            summary {"Nhật ký khôi phục"}
            for row in rows {
                {
                    let name=chats.read().as_ref().ok().and_then(|list|list.iter()
                        .find(|chat|chat.id==row.thread).map(|chat|chat.name.clone()))
                        .unwrap_or_else(||format!("Chat …{}",row.thread.chars().rev().take(6).collect::<Vec<_>>().into_iter().rev().collect::<String>()));
                    rsx!{div{class:"retryItem","data-state":row.state,strong{"{name}"} {crate::ui::timestamp(&row.at)} span{"{row.label}"}}}
                }
            }
        }
    }
}

#[component]
fn RelayStatus() -> Element {
    let mut summary = use_context::<RelayProgress>().summary;
    use_future(move || async move {
        if sandbox() {
            summary.set("Chế độ kiểm thử".into());
            return;
        }
        loop {
            let previous = summary.peek().clone();
            let text = tokio::task::spawn_blocking(relay::status)
                .await
                .unwrap_or_else(|_| Err("Không đọc được trạng thái kết nối".into()))
                .unwrap_or_else(|e| e);
            if *summary.peek() == previous && previous != text {
                summary.set(text);
            }
            tokio::time::sleep(std::time::Duration::from_secs(10)).await;
        }
    });
    rsx! {small{role:"status","{summary}"}}
}
#[derive(Clone, Copy)]
struct RelayProgress {
    summary: Signal<String>,
    busy: Signal<bool>,
    note: Signal<String>,
    #[cfg(windows)]
    state: Signal<Option<crate::relay_setup::Mode>>,
}

pub fn use_relay_progress() {
    use_context_provider(|| RelayProgress {
        summary: Signal::new("Đang kiểm tra kết nối…".to_string()),
        busy: Signal::new(false),
        note: Signal::new(String::new()),
        #[cfg(windows)]
        state: Signal::new(None),
    });
}

#[component]
fn RelaySetup() -> Element {
    let progress = use_context::<RelayProgress>();
    let mut busy = progress.busy;
    let mut note = progress.note;
    #[cfg(target_os = "macos")]
    {
        return rsx! {
            button{class:"prefRow",disabled:busy()||sandbox(),onclick:move|_|{
                if busy() || sandbox(){return;}
                busy.set(true);
                note.set("Đang xác minh chữ ký Codex…".into());
                dioxus::dioxus_core::spawn_forever(async move{
                    let result=tokio::task::spawn_blocking(crate::mac_setup::open_desktop).await;
                    note.set(match result {
                        Ok(Ok(status))=>{let mut summary=progress.summary;summary.set(status);String::new()},
                        Ok(Err(e))=>e.into(),
                        Err(_)=>"Chưa xác nhận được kết nối.".into(),
                    });
                    busy.set(false);
                });
            },span{"Mở Codex kèm relay"} Icon{name:"chevron"}}
            small{"Chỉ áp dụng cho lần mở này. Nếu Codex đang chạy, hãy thoát khi công việc đã lưu."}
            if !note().is_empty(){small{role:"status","{note}"}}
        };
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        rsx! {}
    }
    #[cfg(windows)]
    {
        use crate::relay_setup::{self, Mode};
        let mut state = progress.state;
        use_future(move || async move {
            if sandbox() || *busy.peek() {
                return;
            }
            state.set(None);
            match tokio::task::spawn_blocking(relay_setup::inspect).await {
                Ok(Ok(mode)) => state.set(Some(mode)),
                Ok(Err(e)) => note.set(e),
                Err(_) => note.set("Không đọc được cấu hình kết nối.".into()),
            }
        });
        let run = use_callback(move |mode: Mode| {
            if busy() || sandbox() {
                return;
            }
            busy.set(true);
            note.set("Đang xác minh kết nối…".into());
            dioxus::dioxus_core::spawn_forever(async move {
                match tokio::task::spawn_blocking(move || relay_setup::apply(mode)).await {
                    Ok(Ok(msg)) => {
                        state.set(Some(if mode == Mode::Restore {
                            Mode::Enable
                        } else {
                            Mode::Restore
                        }));
                        note.set(msg)
                    }
                    Ok(Err(e)) => note.set(e),
                    Err(_) => note.set("Chưa xác nhận được cấu hình kết nối.".into()),
                }
                busy.set(false);
            });
        });
        rsx! {
            if let Some(mode)=state(){
                if mode!=Mode::Restore{
                    button{class:"prefRow",disabled:busy(),onclick:move|_|run.call(mode),
                        span{if mode==Mode::Upgrade{"Cập nhật relay Codex"}else{"Dùng relay đi kèm Cockdex"}}
                        Icon{name:"chevron"}
                    }
                    small{"Thay đường dẫn kết nối cho lần mở Codex tiếp theo. Có thể hoàn tác."}
                }
                if mode!=Mode::Enable{
                    button{class:"prefRow",disabled:busy(),onclick:move|_|run.call(Mode::Restore),
                        span{"Khôi phục đường dẫn trước đây"}Icon{name:"back"}
                    }
                }
            }
            if !note().is_empty(){small{role:"status","{note}"}}
        }
    }
}
#[component]
fn UpdateSettings() -> Element {
    let mut checks = use_context::<Signal<crate::updates::CheckState>>();
    let sandbox = sandbox();
    let current = env!("CARGO_PKG_VERSION");
    let state = checks();
    let check_disabled = state.busy || state.cooling_down() || sandbox;
    let check = move |_| {
        if checks.peek().busy || sandbox {
            return;
        }
        dioxus::dioxus_core::spawn_forever(crate::updates::refresh(checks));
    };
    let transfer = move |_| {
        if checks.peek().busy || sandbox {
            return;
        }
        let Some(update) = checks.peek().available.clone() else {
            return;
        };
        let package = checks.peek().verified.clone();
        let opening = package.is_some();
        {
            let mut s = checks.write();
            s.busy = true;
            s.message = if opening {
                "Đang xác minh trước khi mở…"
            } else {
                "Đang tải và xác minh gói cập nhật…"
            }
            .into();
        }
        // The settings sheet may disappear while curl is still writing.
        dioxus::dioxus_core::spawn_forever(async move {
            let result = tokio::task::spawn_blocking(move || {
                if let Some(package) = package {
                    crate::updates::open_verified(&package)?;
                    Ok(package)
                } else {
                    let root = relay::base()?.join("rust-preview");
                    crate::updates::stage(&update, &root)
                }
            })
            .await;
            let mut s = checks.write();
            match result {
                Ok(Ok(package)) => {
                    s.verified = Some(package);
                    s.message = if opening {
                        "Đã yêu cầu mở gói cập nhật."
                    } else {
                        "Đã tải và xác minh gói cập nhật."
                    }
                    .into();
                }
                failure => {
                    s.verified = None;
                    s.message = match failure {
                        Ok(Err(e)) => e,
                        _ => "Không thể xử lý gói cập nhật. Hãy thử lại.".into(),
                    };
                }
            }
            s.busy = false;
        });
    };
    rsx! {
        div{class:"prefGroup","Cập nhật Cockdex"}
        small{"Phiên bản hiện tại: {current}"}
        small{"Tự kiểm tra sau khi khởi động và mỗi 6 giờ. Chỉ tải gói khi bạn chọn."}
        button{class:"prefRow",disabled:check_disabled,onclick:check,span{"Kiểm tra cập nhật"}Icon{name:"find"}}
        if sandbox{small{"Chế độ kiểm thử không tải hoặc mở gói cập nhật."}}
        p{role:"status","{state.message}"}
        if let Some(update)=state.available{
            small{"Cockdex {update.version}"}
            small{style:"display:block;overflow-wrap:anywhere","{update.release_url}"}
            button{class:"prefRow",disabled:state.busy||sandbox,onclick:transfer,
                if state.verified.is_some(){span{"Mở gói đã xác minh"}Icon{name:"expand"}}
                else{span{"Tải gói cập nhật"}Icon{name:"down"}}
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prefs_round_trip_and_first_read_has_no_effect() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let mut p = read_at(&root).unwrap();
        assert!(p.notifications.enabled);
        assert!(!root.exists());
        p.notifications.muted = true;
        p.tray = false;
        write_at(&root, p).unwrap();
        let r = read_at(&root).unwrap();
        assert!(r.notifications.muted && !r.tray);
        std::fs::remove_file(root.join("preferences.sqlite")).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
}
