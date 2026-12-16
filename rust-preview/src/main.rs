#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
mod accounts;
mod activity;
mod attachments;
mod composer;
mod history;
mod rollout_media;
mod incoming;
#[cfg(target_os = "macos")]
mod mac_setup;
mod markup;
mod monitor;
mod mobile_notices;
mod notices;
mod os_integration;
mod pairing;
mod preferences;
mod questions;
mod recovery;
mod services;
mod tray;
mod updates;
mod ui;
mod watchdog;
use ui::Icon;
mod quota_notify;
mod relay;
#[cfg(windows)]
mod relay_setup;
mod status;
mod sync_host;
use dioxus::prelude::*;
use history::{Chat, Msg, Res, fold};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
const CSS: &str = include_str!("style.css");
fn main() {
    let args: Vec<_> = std::env::args().collect();
    if let Some(flag @ ("--quota5-notify" | "--quota5-inspect")) = args.get(1).map(String::as_str) {
        if quota_notify::run(flag == "--quota5-inspect").is_err() { std::process::exit(1); }
        return;
    }
    if args.get(1).map(String::as_str) == Some("--check-updates") {
        match updates::check(env!("CARGO_PKG_VERSION")) {
            Ok(result) => println!("{}", serde_json::json!(result)),
            Err(e) => { eprintln!("{e}"); std::process::exit(1); }
        }
        return;
    }
    if args.iter().any(|a| a == "--metrics-check") {
        let s = monitor::sample();
        println!(
            "desktop_count={:?}",
            history::list(&history::home()).map(|l| l.len())
        );
        println!(
            "hours={:?} week={:?} auth={:?} speed={:?} active={:?} partial={}",
            s.hours,
            s.week,
            s.auth,
            s.speed,
            s.active.map(|a| a.len()),
            s.partial
        );
        return;
    }
    if args.iter().any(|a| a == "--sync-fixture") {
        sync_host::fixture().expect("Local fixture");
        return;
    }
    if args.get(1).map(String::as_str)==Some("--relay-status") {
        match relay::status(){
            Ok(status)=>println!("{status}"),
            Err(reason)=>{eprintln!("{reason}");std::process::exit(1)}
        }
        return;
    }
    if args.iter().any(|a| a == "--relay-check") {
        let id = args.get(2).expect("Thread UUID");
        let state = relay::read(id, false).expect("Read failed");
        let models = relay::read(id, true).expect("Models failed");
        println!(
            "read=true active={} goal={} models={}",
            state["status"]["type"] == "active",
            state["goal"]["status"],
            models["models"].as_array().unwrap().len()
        );
        return;
    }
    if args.iter().any(|a| a == "--check") {
        if let Err(s) = check() {
            eprintln!("{s}");
            std::process::exit(1)
        }
        return;
    }
    if args.iter().any(|a| a == "--demo-html") {
        println!(
            "<!doctype html><html lang='vi'><meta charset='utf-8'><meta name='viewport' content='width=device-width,initial-scale=1'><style>{CSS}</style><body>{}</body></html>",
            dioxus_ssr::render_element(rsx! {App{}})
        );
        return;
    }
    if args.len() > 1
        && args.iter().skip(1).any(|a| {
            a.starts_with("--") && !matches!(a.as_str(), "--smoke" | "--demo" | "--background")
        })
    {
        eprintln!("Unknown option");
        std::process::exit(2);
    }
    let smoke = args.iter().any(|a| a == "--smoke");
    let show = !smoke
        && !os_integration::start_hidden(&args, &preferences::load().unwrap_or_default().startup);
    // Command-line tools and isolated QA never compete with the user's GUI.
    let _owner = if preferences::sandbox() {
        None
    } else {
        let claim = relay::base().and_then(|home|
            tray::acquire(&home.join("rust-preview"), args.iter().any(|a| a=="--background"))
                .map_err(|e| e.to_string()));
        match claim {
            Ok(Some(owner)) => Some(owner),
            Ok(None) => return,
            Err(e) => { eprintln!("Cockdex: {e}"); std::process::exit(1); }
        }
    };
    let window = dioxus::desktop::WindowBuilder::new()
        .with_transparent(true)
        .with_visible(show)
        .with_focused(show)
        .with_focusable(!smoke)
        .with_title("Cockdex")
        .with_inner_size(dioxus::desktop::LogicalSize::new(1050., 720.));
    let config = dioxus::desktop::Config::new()
        .with_background_color((0, 0, 0, 0))
        .with_window(window)
        .with_menu(None);
    #[cfg(target_os = "macos")]
    let config = if !show {
        use dioxus::desktop::tao::{
            event_loop::EventLoopBuilder,
            platform::macos::{ActivationPolicy, EventLoopExtMacOS},
        };
        // Hiding a window alone does not stop AppKit from activating the app.
        let mut events = EventLoopBuilder::with_user_event().build();
        events.set_activate_ignoring_other_apps(false);
        events.set_activation_policy(if smoke {
            ActivationPolicy::Prohibited
        } else {
            ActivationPolicy::Accessory
        });
        config.with_event_loop(events)
    } else {
        config
    };
    dioxus::LaunchBuilder::desktop().with_cfg(config).launch(App)
}
fn check() -> Res<()> {
    let start = Instant::now();
    let list = history::list(&history::home())?;
    println!(
        "desktop chats={} list_ms={}",
        list.len(),
        start.elapsed().as_millis()
    );
    let chat = list
        .iter()
        .find(|c| c.name == std::env::args().nth(2).unwrap_or_else(|| "Cockdex".into()))
        .ok_or("Không tìm thấy phiên")?;
    let t = Instant::now();
    let (rows, _) = history::messages(&chat.path, "", 60)?;
    println!(
        "bytes={} tail={} open_ms={}",
        chat.path.metadata().unwrap().len(),
        rows.len(),
        t.elapsed().as_millis()
    );
    let early = history::scan(&chat.path, 0, 16 * 1024 * 1024)?.0;
    let key = early
        .iter()
        .find(|m| m.text.len() > 65 && m.who == "Bạn" && m.tool.is_none())
        .ok_or("Thiếu dữ liệu")?;
    let q = fold(&key.text).chars().take(65).collect::<String>();
    for mode in ["cold", "warm"] {
        let t = Instant::now();
        let mut first = None;
        let (hits, _) = history::progressive(&chat.path, &q, 10000, None, |_, batch| {
            if first.is_none() && batch.iter().any(|m| m.pos == key.pos) {
                first = Some(t.elapsed())
            }
            true
        })?;
        println!(
            "first_hit_ms={:.2}",
            first.unwrap_or_else(|| t.elapsed()).as_secs_f64() * 1000.
        );
        if rows.iter().any(|m| m.pos == key.pos) {
            return Err("Cần phiên dài hơn để đo".into());
        }
        if !hits.iter().any(|m| m.pos == key.pos) {
            return Err("Thiếu kết quả".into());
        }
        let elapsed_ms = t.elapsed().as_secs_f64() * 1000.;
        let (context, _, newer) = history::context_page(&chat.path, key.pos, 30)?;
        if !newer || !context.iter().any(|m| m.pos == key.pos && m.text == key.text)
            || !context.iter().any(|m| m.pos > key.pos)
        {
            return Err("Thiếu ngữ cảnh của kết quả".into());
        }
        println!(
            "{mode} hits={} ms={:.2} context={}",
            hits.len(),
            elapsed_ms,
            context.len()
        );
    }
    Ok(())
}
fn demo_list() -> Vec<Chat> {
    ["Thiết kế giao diện", "Kế hoạch tuần", "Ghi chú phát hành"]
        .into_iter()
        .enumerate()
        .map(|(i, name)| Chat {
            id: i.to_string(),
            name: name.into(),
            path: Default::default(),
            updated: 0,
        })
        .collect()
}
fn demo_msgs(idx: &str, q: &str) -> Vec<Arc<Msg>> {
    let data = match idx {
        "0" => [
            "Kiểm tra tìm kiếm tiếng Việt trong lịch sử.",
            "Bạn có thể gõ “thiet ke” để tìm cả cụm “thiết kế”.",
            "Còn khi thu nhỏ cửa sổ?",
            "Danh sách phiên sẽ thu lại. Dùng mũi tên để quay về danh sách.",
        ],
        "1" => [
            "Thứ hai làm gì?",
            "Kiểm tra giao diện.",
            "Thứ ba?",
            "Đo tốc độ tìm kiếm.",
        ],
        _ => [
            "Bản này có gì?",
            "Chế độ đọc lịch sử.",
            "Có gửi tin được chưa?",
            "Đây là bản thử nghiệm chỉ đọc.",
        ],
    };
    data.iter()
        .enumerate()
        .filter(|(_, s)| fold(s).contains(&fold(q)))
        .map(|(i, s)| {
            Arc::new(Msg {
                images: 0,
                filenames: Vec::new(),
                pos: i as u64,
                tool: None,
                peer: None,
                who: if i % 2 == 0 { "Bạn" } else { "Codex" }.into(),
                text: s.to_string(),
                at: format!("09:0{i}"),
            })
        })
        .collect()
}
#[component]
fn App() -> Element {
    preferences::use_relay_progress();
    let update_state = updates::use_background_updates();
    let update_available = update_state.read().available.is_some();
    let settings_label = if update_available { "Cài đặt · Có bản cập nhật" } else { "Cài đặt" };
    let demo = std::env::args().any(|a| a == "--demo" || a == "--demo-html");
    use_future(move || async move {
        if std::env::args().any(|a| a == "--smoke") {
            tokio::time::sleep(Duration::from_millis(350)).await;
            let result = document::eval(include_str!("smoke.js")).await;
            eprintln!("Smoke: {result:?}");
            std::process::exit(if matches!(result,Ok(ref v) if v=="pass") {
                0
            } else {
                1
            });
        }
    });
    let mut chats = use_signal(move || {
        if demo {
            Ok(demo_list())
        } else {
            history::list(&history::home())
        }
    });
    let mut selected =
        use_signal(move || chats.read().as_ref().ok().and_then(|l| l.first().cloned()));
    let busy = use_signal(|| false);
    let files = use_signal(attachments::DraftFiles::new);
    let drafts = use_signal(std::collections::HashMap::<String, String>::new);
    let mut filter = use_signal(String::new);
    let mut q = use_signal(String::new);
    let mut limit = use_signal(|| 60usize);
    let prefs = use_signal(|| preferences::load().unwrap_or_default());
    let welcome=use_signal(preferences::first_launch);
    let mut settings = use_signal(|| false);
    let saving_prefs = use_signal(|| false);
    let prefs_error = use_signal(String::new);
    let health = use_signal(String::new);
    let mut accounts = use_signal(|| false);
    let mut inspector = use_signal(|| false);
    let mut search = use_signal(|| false);
    let mut dark = use_signal(|| "auto");
    let mut away = use_signal(|| false);
    let mut mobile = use_signal(|| false);
    let mut focus = use_signal(|| None::<u64>);
    let mut tick = use_signal(|| 0u64);
    use_future(move || async move {
        if demo {
            return;
        }
        loop {
            tokio::time::sleep(Duration::from_secs(6)).await;
            if let Ok(new) = tokio::task::spawn_blocking(|| history::list(&history::home())).await {
                if let Ok(list) = &new {
                    let current = selected.peek().clone();
                    let next = current
                        .as_ref()
                        .and_then(|c| list.iter().find(|x| x.id == c.id))
                        .or_else(|| list.first())
                        .cloned();
                    if !busy() && current.as_ref().map(|c| &c.id) != next.as_ref().map(|c| &c.id) {
                        q.set(String::new());
                        limit.set(60);
                        focus.set(None);
                        selected.set(next)
                    }
                }
                if *chats.peek() != new {
                    chats.set(new)
                }
                if q.peek().is_empty() && *limit.peek() == 60 && focus.peek().is_none() {
                    tick += 1;
                }
            }
        }
    });
    let mut partial =
        use_signal(|| None::<((String, String, usize, Option<u64>), u64, Vec<Arc<Msg>>)>);
    let results = use_resource(move || {
        let chat = selected();
        let query = q();
        let n = limit();
        let _ = tick();
        let anchor = focus();
        let tag = (
            chat.as_ref().map(|c| c.id.clone()).unwrap_or_default(),
            query.clone(),
            n,
            anchor,
        );
        async move {
            let value = async {
                let Some(c) = chat else {
                    return Ok((vec![], false, false));
                };
                if demo {
                    return Ok((demo_msgs(&c.id, &query), false, false));
                }
                if let Some(pos) = anchor {
                    return tokio::task::spawn_blocking(move || history::context_page(&c.path, pos, n / 2))
                        .await.map_err(|e| e.to_string())?;
                }
                if !query.is_empty() {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
                let (tx, mut rx) = tokio::sync::watch::channel(None);
                let job = tokio::task::spawn_blocking(move || {
                    history::progressive(&c.path, &query, n, anchor, |percent, rows| {
                        tx.send(Some((percent, rows))).is_ok()
                    })
                });
                while rx.changed().await.is_ok() {
                    if let Some((percent, rows)) = rx.borrow_and_update().clone() {
                        partial.set(Some((tag.clone(), percent, rows)));
                    }
                }
                job.await.map_err(|e| e.to_string())?.map(|(rows, more)| (rows, more, false))
            }
            .await;
            (tag, value)
        }
    });
    let needle = fold(&filter());
    let cur = selected();
    let id = cur.as_ref().map(|c| c.id.clone()).unwrap_or_default();
    let path = cur.as_ref().map(|c| c.path.clone()).unwrap_or_default();
    let title = cur
        .as_ref()
        .map(|c| c.name.clone())
        .unwrap_or("Chọn cuộc trò chuyện".into());
    let panel = if demo {
        Some(Ok((demo_msgs(&id, &q()), false, false)))
    } else {
        results
            .read()
            .as_ref()
            .filter(|(tag, _)| tag == &(id.clone(), q(), limit(), focus()))
            .map(|(_, page)| page.clone())
    };

    let mut progress = None;
    let panel = panel.or_else(|| {
        let value = partial.read();
        let (tag, percent, rows) = value.as_ref()?;
        if tag != &(id.clone(), q(), limit(), focus()) {
            return None;
        }
        progress = Some(*percent);
        Some(Ok((rows.clone(), false, false)))
    });
    let mut mini = use_signal(|| {
        std::env::args().any(|a| a == "--mini-html") && std::env::args().any(|a| a == "--demo-html")
    });
    let mut original = use_signal(|| None);
    use_effect(move || {
        let enabled = mini();
        if !enabled && original.peek().is_none() {
            return;
        }
        let ctx = dioxus::desktop::window();
        let w = &ctx.window;
        if enabled {
            let was = w.is_maximized();
            original.set(Some((w.inner_size(), w.outer_position().ok(), was)));
            if was {
                w.set_maximized(false)
            }
            w.set_decorations(false);
            w.set_inner_size(dioxus::desktop::LogicalSize::new(342., 224.));
            w.set_always_on_top(true);
        } else if let Some((size, pos, was)) = original.write().take() {
            w.set_always_on_top(false);
            w.set_decorations(true);
            w.set_inner_size(size);
            if let Some(pos) = pos {
                w.set_outer_position(pos)
            }
            if was {
                w.set_maximized(true)
            }
        }
    });
    let layout = if mobile() { "reader" } else { "library" };
    rsx! {
    style {"{CSS}"}
    main {class:layout,"data-mode":dark(),"data-mini":if mini(){"yes"}else{"no"},
    if !preferences::sandbox(){tray::Tray{hide:prefs().tray,mini} services::Background{prefs,chats,health}}
    if welcome(){preferences::Welcome{prefs,opened:welcome}}
    if accounts(){accounts::Accounts{open:accounts}}
    if settings(){preferences::Settings{prefs,opened:settings,health,chats,saving:saving_prefs,failure:prefs_error}}
    if mini(){monitor::Panel{expanded:mini}}
    aside{
    header {span{class:"brand",Icon{name:"logo"}} strong{"Cockdex"} button{class:"icon shrink",title:"Cửa sổ nổi",aria_label:"Cửa sổ nổi",onclick:move|_|mini.set(true),Icon{name:"mini"}} button{class:"icon theme",title:"Đổi giao diện",aria_label:"Đổi giao diện",onclick:move|_|{let mode=match dark(){"auto"=>"dark","dark"=>"light",_=>"auto"};dark.set(mode)},Icon{name:"theme"}}}
    div{class:"field",Icon{name:"find"} input{placeholder:"Tìm cuộc trò chuyện", value:filter, oninput:move|e|filter.set(e.value())}}
    div{class:"eyebrow","Cuộc trò chuyện" button{class:"icon",aria_label:"Tài khoản",title:"Tài khoản",onclick:move|_|accounts.set(true),Icon{name:"account"}}} nav{
    match &*chats.read(){
    Err(e)=>rsx!{p{"Không đọc được danh sách. {e}"}},
    Ok(list)=>rsx!{
    for c in list.iter().filter(|c|fold(&c.name).contains(&needle)).cloned(){
    button{disabled:busy(),key:"{c.id}",class:if c.id==id{"current"}else{""},onclick:move|_|{selected.set(Some(c.clone()));q.set(String::new());limit.set(60);focus.set(None);mobile.set(true);search.set(false);away.set(false)}, Icon{name:"chat"} span{"{c.name}"} }
    }
    if !list.iter().any(|c|fold(&c.name).contains(&needle)){p{"Không có phiên phù hợp"}}
    }
    }
    }
    footer{pairing::Pairing{} button{class:"icon prefOpen",class:if update_available {"updateAvailable"},aria_label:settings_label,title:settings_label,onclick:move|_|settings.set(true),Icon{name:"adjust"}}}
    }
    section{
    header{button{class:"icon back",aria_label:"Quay lại",onclick:move|_|mobile.set(false),Icon{name:"back"}} strong{"{title}"}
    button{class:"icon shrink smallScreen",title:"Cửa sổ nổi",aria_label:"Cửa sổ nổi",onclick:move|_|mini.set(true),Icon{name:"mini"}} button{class:"icon find",aria_label:"Tìm trong chat",title:"Tìm trong chat",disabled:busy(),onclick:move|_|{search.toggle();q.set(String::new());limit.set(60);focus.set(None)}, if search(){Icon{name:"close"}}else{Icon{name:"find"}}}
    button{class:"icon inspect",aria_label:"Trạng thái chat",title:"Trạng thái chat",disabled:busy()||id.is_empty(),onclick:move|_|inspector.set(true),Icon{name:"more"}}
    }
    if inspector() {status::Inspector{key:"{id}",id:id.clone(),visible:inspector,chats:chats.read().as_ref().cloned().unwrap_or_default(),onopen:move|target:String|{
        let next=chats.peek().as_ref().ok().and_then(|list|list.iter().find(|c|c.id==target)).cloned();
        if !busy(){if let Some(c)=next{inspector.set(false);selected.set(Some(c));q.set(String::new());limit.set(60);focus.set(None);search.set(false);away.set(false)}}
    }}}
    if search(){div{class:"field",Icon{name:"find"} input{onmounted:move|e|async move{let _=e.set_focus(true).await;},disabled:busy(),r#type:"search",placeholder:"Tìm trong toàn bộ hội thoại",value:q,oninput:move|e|{q.set(e.value());focus.set(None);limit.set(60)},onkeydown:move|e|if e.key()==Key::Escape{q.set(String::new());focus.set(None);search.set(false);limit.set(60)}}}}
    if focus().is_some(){button{class:"older",onclick:move|_|focus.set(None),"← Kết quả tìm kiếm"}}
    if let Some(pct)=progress{div{class:"scan",role:"status","Đang quét lịch sử · {pct}%" progress{max:"100",value:"{pct}"}}}
    div{class:"stream",key:"{id}",onscroll:move|e|{let far=e.scroll_top().abs()>180.;if far!=away(){away.set(far)}},
    match panel{
    None=>rsx!{p{"Đang đọc lịch sử…"}},
    Some(Err(e))=>rsx!{p{"Không đọc được hội thoại. {e}"}},
    Some(Ok((rows,more,newer)))=>rsx!{
    if newer{button{class:"older",onclick:move|_|limit+=60,"Xem thêm tin mới hơn"}}
    if rows.is_empty()&&progress.is_none(){p{if q().is_empty(){"Chưa có tin nhắn văn bản"}else{"Không tìm thấy kết quả"}}}
    for (group,pos,m) in ui::groups(rows,!q().is_empty()).into_iter().rev().map(|g|{let m=g[0].clone();(g,m.pos,m)}){
    if focus()==Some(pos){
        div{key:"locator-{pos}",class:"locator",aria_label:"Vị trí kết quả",onmounted:move|_|{
            // A hidden WebKit window may suspend animation frames indefinitely.
            // Mount has committed the siblings. Scroll only the conversation.
            let _=document::eval(r#"{
                const hit=document.querySelector('.stream>.locator')?.nextElementSibling;
                if(hit){
                    const pane=hit.parentElement, box=hit.getBoundingClientRect();
                    const offset=box.top-pane.getBoundingClientRect().top-pane.clientTop;
                    pane.scrollTop += offset-Math.max(0,(pane.clientHeight-box.height)/2);
                }
            }"#);
        }}
    }
    if !demo && focus().is_none() && !fold(&q()).is_empty(){
        ui::SearchHit{key:"hit-{id}-{pos}",row:m.clone(),query:q(),peer:history::peer_label(&m,chats.read().as_deref().unwrap_or(&[])),open:move |_|{limit.set(60);focus.set(Some(pos))}}
    }else if m.who==history::SWITCH_NOTICE{ui::RoutingNotice{key:"switch-{id}-{pos}",row:m.clone()}}
    else if let Some(peer)=history::peer_label(&m,chats.read().as_deref().unwrap_or(&[])){
    ui::PeerMessage{key:"peer-{id}-{pos}",path:path.clone(),row:m.clone(),peer,expanded:focus()==Some(pos)||(!q().is_empty()&&focus().is_none()),onopen:move|target:String|{
        let next=chats.peek().as_ref().ok().and_then(|list|list.iter().find(|c|c.id==target)).cloned();
        if !busy(){if let Some(c)=next{selected.set(Some(c));q.set(String::new());limit.set(60);focus.set(None);search.set(false);away.set(false)}}
    }}
    }else if m.tool.is_some(){div{key:"{pos}",class:"toolBlock",ui::Steps{rows:group,path:path.clone(),located:focus()==Some(pos)}}}else{article{key:"{m.pos}",class:if m.who=="Bạn"{"mine"}else if m.who=="Codex"{"other"}else{"incoming"},
    small{"{m.who} · {m.at}"}
    if m.images>0{attachments::Gallery{path:path.clone(),pos:m.pos}}
    for filename in m.filenames.iter(){span{class:"historyFile",Icon{name:"file"} "{filename}"}}

    if m.who=="Codex"{div{class:"md", dangerous_inner_html:markup::html_text(&m.text)}}else if !m.text.is_empty(){div{"{m.text}"}}
    }}
    }
    if more{button{class:"older",onclick:move|_|limit+=60,"Xem thêm tin cũ"}}
    }
    }
    }
    if away()&&!search(){div{class:"jumpWrap",button{class:"icon jump",aria_label:"Xuống cuối chat",onclick:move|_|{let _=document::eval("document.querySelector('.stream').scrollTo({top:0,behavior:matchMedia('(prefers-reduced-motion: reduce)').matches?'instant':'smooth'})");},Icon{name:"down"}}}}
    if demo{div{class:"composer demo","Nhắn cho Codex" div{class:"actions",Icon{name:"goal"} button{class:"models","GPT-6.3-Astra · High"} button{class:"send",disabled:true,Icon{name:"send"}}}}}
    if !demo && !id.is_empty() && !search(){questions::Questions{key:"question-{id}",id:id.clone()}} if !demo && !id.is_empty() && !search(){composer::Composer{key:"{id}",id:id.clone(),path:path.clone(),tick,drafts,busy,files,inspector,search,settings}}
    }
    }
    }
}
