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
    pub tray: bool,
}
impl Default for Prefs {
    fn default() -> Self {
        Self {
            notifications: NotificationPreferences {
                enabled: false,
                ..Default::default()
            },
            startup: StartupSettings {
                enabled: false,
                show_window: false,
            },
            retry: false,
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
fn write_at(root: &Path, value: Prefs) -> Result<(), String> {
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
        os_integration::apply_startup(&new.startup)?;
        let actual = os_integration::startup_registration(&new.startup)?;
        if actual.enabled != new.startup.enabled || (actual.enabled && !actual.command_matches) {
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
#[component]
pub fn Settings(
    mut prefs: Signal<Prefs>,
    mut opened: Signal<bool>,
    health: Signal<String>,
) -> Element {
    let mut saving = use_signal(|| false);
    let mut failure = use_signal(String::new);
    let p = prefs();
    let change = use_callback(move |i: usize| {
        if saving() {
            return;
        }
        let mut next = p;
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
        saving.set(true);
        failure.set(String::new());
        spawn(async move {
            match tokio::task::spawn_blocking(move || apply(p, next)).await {
                Ok(Ok(())) => prefs.set(next),
                Ok(Err(e)) => failure.set(e),
                Err(_) => failure.set("Không lưu được cài đặt.".into()),
            }
            saving.set(false)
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
    div{class:"prefShade",onclick:move|_|opened.set(false),onkeydown:move|e|if e.key()==Key::Escape{opened.set(false)},
    div{class:"prefDialog",role:"dialog",aria_modal:"true",aria_label:"Cài đặt",onclick:move|e|e.stop_propagation(),
    div{class:"prefHeader",strong{"Cài đặt"}button{class:"icon",aria_label:"Đóng",onmounted:move|e|async move{let _=e.set_focus(true).await;},onclick:move|_|opened.set(false),Icon{name:"close"}}}
    RelayStatus{}
    for (i,(name,value)) in rows.into_iter().enumerate(){
    if i==4{div{class:"prefGroup","Khôi phục"}}
    if i==5{div{class:"prefGroup","Ứng dụng"}}
    button{class:"prefRow",role:"switch",aria_checked:value,disabled:saving()||(i>0&&i<4&&!p.notifications.enabled)||(i==6&&!p.startup.enabled),onclick:move|_|change.call(i),span{"{name}"}span{class:"switchTrack"}}
    if i==4{small{"Giữ model và effort của phiên. Không tự tiếp tục khi bạn chủ động dừng."}}
    }
    UpdateSettings{}
    if !health().is_empty(){p{role:"status","{health}"}}
    if !failure().is_empty(){p{role:"alert","{failure}"}}
    }
    }
    }
}
#[component]
fn RelayStatus() -> Element {
    let mut summary=use_signal(||"Đang kiểm tra kết nối…".to_string());
    use_future(move||async move{
        if sandbox(){summary.set("Chế độ kiểm thử".into());return}
        loop{
            let text=tokio::task::spawn_blocking(relay::status).await
                .unwrap_or_else(|_|Err("Không đọc được trạng thái kết nối".into()))
                .unwrap_or_else(|e|e);
            if *summary.peek()!=text {summary.set(text);}
            tokio::time::sleep(std::time::Duration::from_secs(10)).await;
        }
    });
    rsx!{small{role:"status","{summary}"}}
}
#[component]
fn UpdateSettings() -> Element {
    let mut busy = use_signal(|| false);
    let mut message = use_signal(|| "Chưa kiểm tra cập nhật.".to_string());
    let mut available = use_signal(|| None::<crate::updates::Update>);
    let mut verified = use_signal(|| None::<crate::updates::VerifiedPackage>);
    let sandbox = sandbox();
    let current = env!("CARGO_PKG_VERSION");
    let check = move |_| {
        if busy() || sandbox {
            return;
        }
        busy.set(true);
        available.set(None);
        verified.set(None);
        message.set("Đang kiểm tra…".into());
        spawn(async move {
            match tokio::task::spawn_blocking(|| crate::updates::check(env!("CARGO_PKG_VERSION")))
                .await
            {
                Ok(Ok(status)) => {
                    message.set(status.message);
                    available.set(status.available)
                }
                Ok(Err(e)) => message.set(e),
                Err(_) => message.set("Không kiểm tra được cập nhật. Hãy thử lại sau.".into()),
            }
            busy.set(false);
        });
    };
    rsx! {
        div{class:"prefGroup","Cập nhật Cockdex"}
        small{"Phiên bản hiện tại: {current}"}
        button{class:"prefRow",disabled:busy()||sandbox,onclick:check,span{"Kiểm tra cập nhật"}Icon{name:"find"}}
        if sandbox{small{"Chế độ kiểm thử không tải hoặc mở gói cập nhật."}}
        p{role:"status","{message}"}
        if let Some(update)=available(){
            small{"Cockdex {update.version}"}
            small{style:"display:block;overflow-wrap:anywhere","{update.release_url}"}
            if verified().is_none(){
                button{class:"prefRow",disabled:busy()||sandbox,onclick:move |_|{
                    if busy()||sandbox{return}
                    let update=update.clone();busy.set(true);message.set("Đang tải và xác minh gói cập nhật…".into());
                    spawn(async move{
                        let result=tokio::task::spawn_blocking(move||{
                            let root=relay::base()?.join("rust-preview");crate::updates::stage(&update,&root)
                        }).await;
                        match result{
                            Ok(Ok(package))=>{verified.set(Some(package));message.set("Đã tải và xác minh. Mở gói khi bạn sẵn sàng cập nhật Cockdex.".into())},
                            Ok(Err(e))=>message.set(e),
                            Err(_)=>message.set("Không tải được gói cập nhật.".into()),
                        }
                        busy.set(false);
                    });
                },span{"Tải gói cập nhật"}Icon{name:"down"}}
            }
        }
        if let Some(package)=verified(){
            button{class:"prefRow",disabled:busy()||sandbox,onclick:move |_|{
                if busy()||sandbox{return}
                let package=package.clone();busy.set(true);
                spawn(async move{
                    match tokio::task::spawn_blocking(move||crate::updates::open_verified(&package)).await{
                        Ok(Ok(()))=>message.set("Đã yêu cầu mở gói cập nhật. Cockdex đang chạy vẫn được giữ nguyên.".into()),
                        Ok(Err(e))=>message.set(e),
                        Err(_)=>message.set("Chưa mở được gói cập nhật.".into()),
                    }
                    busy.set(false);
                });
            },span{"Mở gói đã xác minh"}Icon{name:"expand"}}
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
        assert!(!p.notifications.enabled);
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
