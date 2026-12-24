#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
mod accounts;
mod activity;
mod attachments;
mod backdrop;
mod composer;
mod draft_store;
mod history;
mod incoming;
#[cfg(target_os = "macos")]
mod mac_setup;
mod markup;
mod mobile_notices;
mod monitor;
mod notices;
mod os_integration;
mod pairing;
mod preferences;
mod questions;
mod recovery;
mod rollout_media;
mod services;
mod stats_window;
mod tray;
mod ui;
mod updates;
mod viewprefs;
mod watchdog;
use dioxus::html::HasFileData;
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
const CSS: &str = concat!(include_str!("style.css"), include_str!("video-preview.css"));
fn main() {
    // Set WebView2's clear color before any worker or browser process starts.
    #[cfg(windows)]
    unsafe {
        std::env::set_var("WEBVIEW2_DEFAULT_BACKGROUND_COLOR", "00000000")
    };

    let args: Vec<_> = std::env::args().collect();
    // Install the toast activation handler before any background notification
    // worker can publish a clickable toast.
    #[cfg(windows)]
    if os_integration::ensure_protocol_registration().is_err() {
        eprintln!("Cockdex: không đăng ký được liên kết mở thông báo");
    }
    if args
        .iter()
        .skip(1)
        .any(|a| matches!(a.as_str(), "--notice-uri" | "--notice-thread"))
        && tray::notice_arg(&args).is_none()
    {
        std::process::exit(2);
    }
    if let Some(flag @ ("--quota5-notify" | "--quota5-inspect")) = args.get(1).map(String::as_str) {
        if quota_notify::run(flag == "--quota5-inspect").is_err() {
            std::process::exit(1);
        }
        return;
    }
    if args.get(1).map(String::as_str) == Some("--check-updates") {
        match updates::check(env!("CARGO_PKG_VERSION")) {
            Ok(result) => println!("{}", serde_json::json!(result)),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        return;
    }
    if args.get(1).map(String::as_str) == Some("--dashboard-check") {
        for page in ["accounts", "sessions", "statistics"] {
            let now = std::time::Instant::now();
            let data = sync_host::dispatch(&serde_json::json!({
                "action": if page == "accounts" { "accounts" } else { "overview" },
                "page": page, "days": 7
            }))
            .expect("dashboard read failed");
            if page == "statistics" {
                for key in ["days", "models"] {
                    let rows = data[key].as_array().unwrap();
                    let total =
                        |name: &str| rows.iter().filter_map(|r| r[name].as_i64()).sum::<i64>();
                    println!(
                        "{key} at={} count={} failed={} tokens={}",
                        data["now"],
                        total("count"),
                        total("failed"),
                        total("tokens")
                    );
                }
            }
            if page == "sessions" {
                let sessions = data["sessions"].as_array().unwrap();
                println!(
                    "preview coverage={}/{} bytes={}",
                    sessions
                        .iter()
                        .filter(|v| v["messages"].as_array().is_some_and(|a| !a.is_empty()))
                        .count(),
                    sessions.len(),
                    data.to_string().len()
                );
            }
            let count = |key: &str| data[key].as_array().map_or(0, Vec::len);
            println!(
                "{page}: accounts={} sessions={} days={} models={} requests={} warnings={} ms={}",
                count("accounts"),
                count("sessions"),
                count("days"),
                count("models"),
                count("requests"),
                count("warnings"),
                now.elapsed().as_millis()
            );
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
            "reported={:?} hours={:?} week={:?} auth={:?} speed={:?} active={:?} partial={}",
            s.reported_hours,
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
    #[cfg(windows)]
    if args.get(1).map(String::as_str) == Some("--upgrade-relay") {
        match relay_setup::inspect() {
            Ok(relay_setup::Mode::Upgrade) => {
                match relay_setup::apply(relay_setup::Mode::Upgrade) {
                    Ok(s) => println!("{s}"),
                    Err(s) => {
                        eprintln!("{s}");
                        std::process::exit(1)
                    }
                }
            }
            _ => {
                eprintln!("Không có relay được quản lý cần nâng cấp.");
                std::process::exit(1)
            }
        }
        return;
    }
    if args.get(1).map(String::as_str) == Some("--relay-status") {
        match relay::status() {
            Ok(status) => println!("{status}"),
            Err(reason) => {
                eprintln!("{reason}");
                std::process::exit(1)
            }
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
            a.starts_with("--")
                && !matches!(
                    a.as_str(),
                    "--smoke" | "--demo" | "--background" | "--notice-thread" | "--notice-uri"
                )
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
        let claim = relay::base().and_then(|home| {
            tray::acquire(
                &home.join("rust-preview"),
                args.iter().any(|a| a == "--background"),
            )
            .map_err(|e| e.to_string())
        });
        match claim {
            Ok(Some(owner)) => Some(owner),
            Ok(None) => return,
            Err(e) => {
                eprintln!("Cockdex: {e}");
                std::process::exit(1);
            }
        }
    };
    let window = dioxus::desktop::WindowBuilder::new()
        .with_transparent(true)
        .with_visible(show)
        .with_focused(show)
        .with_focusable(!smoke)
        .with_title("Cockdex")
        .with_min_inner_size(dioxus::desktop::LogicalSize::new(420., 480.))
        .with_inner_size(dioxus::desktop::LogicalSize::new(1050., 720.));
    // Leave the WebView2 composition surface unobstructed, including after
    // switching decorations. An opaque host bitmap defeats per-pixel alpha.
    #[cfg(windows)]
    let window = {
        use dioxus::desktop::tao::platform::windows::WindowBuilderExtWindows;
        window.with_no_redirection_bitmap(true)
    };
    let config = dioxus::desktop::Config::new()
        .with_background_color((0, 0, 0, 0))
        .with_window(window)
        .with_icon({
            let pixels = image::load_from_memory(include_bytes!("../assets/cockdex.ico"))
                .expect("embedded Cockdex icon")
                .resize_exact(32, 32, image::imageops::FilterType::Lanczos3)
                .into_rgba8();
            dioxus::desktop::tao::window::Icon::from_rgba(pixels.into_raw(), 32, 32).unwrap()
        })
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
    dioxus::LaunchBuilder::desktop()
        .with_cfg(config)
        .launch(App)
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
        if !newer
            || !context
                .iter()
                .any(|m| m.pos == key.pos && m.text == key.text)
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
                blocks: vec![],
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
// Keep mounted through exit, including Escape, backdrop and successful actions.
fn use_presence(open: Signal<bool>) -> bool {
    let mut retained = use_signal(|| *open.peek());
    use_effect(move || {
        if open() {
            retained.set(true);
        } else if *retained.peek() {
            spawn(async move {
                tokio::time::sleep(Duration::from_millis(155)).await;
                if !*open.peek() {
                    retained.set(false);
                }
            });
        }
    });
    open() || retained()
}
#[component]
fn App() -> Element {
    pairing::use_host();
    accounts::use_dashboard();
    preferences::use_relay_progress();
    let update_state = updates::use_background_updates();
    let update_available = update_state.read().available.is_some();
    let settings_label = if update_available {
        "Cài đặt · Có bản cập nhật"
    } else {
        "Cài đặt"
    };
    let demo = std::env::args().any(|a| a == "--demo" || a == "--demo-html");
    use_future(move || async move {
        if std::env::args().any(|a| a == "--smoke") {
            tokio::time::sleep(Duration::from_millis(350)).await;
            let script = if std::env::var_os("COCKDEX_QA_LOCAL_CLIPBOARD").is_some() {
                format!(
                    "window.localClipboardOnly=true;{}",
                    include_str!("smoke.js")
                )
            } else if std::env::var_os("COCKDEX_REOPEN_ONLY").is_some() {
                format!("window.reopenOnly=true;{}", include_str!("smoke.js"))
            } else if std::env::var_os("COCKDEX_QA_REOPEN").is_some() {
                format!("window.saveForReopen=true;{}", include_str!("smoke.js"))
            } else {
                include_str!("smoke.js").into()
            };
            // Hidden WebKit throttles DOM timers when there is no native activity.
            // Keep the isolated smoke window responsive without activating it.
            #[cfg(target_os = "macos")]
            spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    let _ = document::eval("return document.readyState").await;
                }
            });
            let result = document::eval(&script).await;
            eprintln!("Smoke: {result:?}");
            std::process::exit(
                if matches!(result,Ok(ref v) if v==if std::env::var_os("COCKDEX_QA_LOCAL_CLIPBOARD").is_some(){"local-clipboard-ok"}else if std::env::var_os("COCKDEX_QA_VIDEO").is_some() && std::env::var_os("COCKDEX_REOPEN_ONLY").is_none(){"pass-video"}else{"pass"})
                {
                    0
                } else {
                    1
                },
            );
        }
    });
    let monitor_stats = monitor::use_stats(demo || std::env::args().any(|a| a == "--smoke"));
    let mut landing = use_signal(|| accounts::AccountView::Accounts);
    // Toast activation is delivered to the already running owner process.
    // Keep it as a signal so the route change happens in Rust instead of
    // relying on a JS function that may not exist in the current WebView.
    let mut notice_target = use_signal(|| tray::notice_arg(&std::env::args().collect::<Vec<_>>()));
    use_future(move || async move {
        let mut events = document::eval(concat!(
            include_str!("../android/app/src/main/assets/quotes.js"),
            "\n",
            include_str!("interactions.js")
        ));
        while let Ok(path) = events.recv::<String>().await {
            std::thread::spawn(move || {
                let path = std::path::Path::new(&path);
                if !path.is_absolute()
                    || path.to_string_lossy().starts_with(['\\', '/']) && cfg!(windows)
                {
                    return;
                }
                #[cfg(windows)]
                if !matches!(path.components().next(),Some(std::path::Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_)))
                {
                    return;
                }
                if !path.exists() {
                    return;
                }
                #[cfg(windows)]
                let _ = std::process::Command::new("explorer.exe")
                    .arg("/select,")
                    .arg(path)
                    .spawn();
                #[cfg(target_os = "macos")]
                let _ = std::process::Command::new("/usr/bin/open")
                    .arg("-R")
                    .arg(path)
                    .spawn();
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
    let mut busy = use_signal(|| false);
    let (drafts, mut files) = draft_store::use_drafts();
    let mut drop_error = use_signal(|| None::<(String, String)>);
    let mut sending = use_signal(Vec::<composer::Sending>::new);

    let mut filter = use_signal(String::new);
    let mut q = use_signal(String::new);
    let mut limit = use_signal(|| 60usize);
    // Older-page loading is edge-triggered. A prepend changes scrollHeight
    // and emits another scroll event, so without this latch every remaining
    // page can be loaded recursively while the user is still at the edge.
    let mut history_load_armed = use_signal(|| true);
    let mut history_load_chat = use_signal(String::new);
    let prefs = use_signal(|| preferences::load().unwrap_or_default());
    let welcome = use_signal(preferences::first_launch);
    let mut settings = use_signal(|| false);
    let saving_prefs = use_signal(|| false);
    let prefs_error = use_signal(String::new);
    let health = use_signal(String::new);
    let mut accounts = use_signal(|| false);
    let mut rail = use_signal(|| viewprefs::get("rail", 0) == 1);
    let rail_right = use_signal(|| viewprefs::get("rail-right", 0) == 1);
    let mut rail_width = use_signal(|| viewprefs::get("rail-width", 0));
    let requested_width = match rail_width() {
        0 => "clamp(244px,25vw,314px)".to_owned(),
        w => format!("{}px", w.clamp(244, 640)),
    };
    let mut peek_rail = use_signal(|| false);
    let sessions_view = use_signal(|| viewprefs::get("sessions_view", 0).min(2));
    let mut readonly = use_signal(|| false);
    let mut missing_source = use_signal(|| false);
    let mut inspector = use_signal(|| false);
    let mut agent_target = use_signal(|| None::<(String, String)>);
    let mut opts = use_signal(|| false);
    let mut state_filter = use_signal(|| viewprefs::get("state_filter", 0).min(5));
    let mut order = use_signal(|| viewprefs::get("order", 0).min(3));
    let mut density = use_signal(|| viewprefs::get("density", 1).min(2));
    let mut grouping = use_signal(|| viewprefs::get("grouping", 0).min(2));
    let show_opts = use_presence(opts);
    let show_welcome = use_presence(welcome);
    let show_settings = use_presence(settings);
    let show_inspector = use_presence(inspector);
    let mut search = use_signal(|| false);
    // Navigation alone requests focus. A background history refresh must never move the caret.
    let mut entered = use_signal(|| 0u64);
    use_effect(move || {
        if entered() > 0 && !*readonly.peek() && !*inspector.peek() && !*settings.peek() {
            let _ = document::eval(
                "document.querySelector('.chatPane .composer > textarea')?.focus({preventScroll:true})",
            );
        }
    });
    use_effect(move || {
        if search() {
            let _ = document::eval(
                "document.querySelector('.chatPane .searchSlide input')?.focus({preventScroll:true})",
            );
        }
    });
    let mut dark = use_signal(|| ["auto", "dark", "light"][viewprefs::get("theme", 0).min(2)]);
    let mut source = use_signal(|| viewprefs::get("sidebar_source", 1).min(3));
    let mut reverse = use_signal(|| viewprefs::get("sidebar_reverse", 0).min(1));
    let mut view = use_signal(|| viewprefs::get("sidebar_layout", 0).min(2));
    use_effect(move || {
        for (k, v) in [
            ("rail", rail() as usize),
            (
                "theme",
                match dark() {
                    "dark" => 1,
                    "light" => 2,
                    _ => 0,
                },
            ),
            ("state_filter", state_filter()),
            ("order", order()),
            ("density", density()),
            ("grouping", grouping()),
            ("sidebar_source", source()),
            ("sidebar_reverse", reverse()),
            ("sidebar_layout", view()),
            ("sessions_view", sessions_view()),
        ] {
            viewprefs::set(k, v);
        }
    });
    let mut tick = use_signal(|| 0u64);
    let extra = use_resource(move || {
        let kind = source();
        let _ = tick();
        async move {
            if kind == 1 || demo {
                return vec![];
            }
            tokio::task::spawn_blocking(move || viewprefs::extras(kind))
                .await
                .unwrap_or_default()
        }
    });
    let mut away = use_signal(|| false);
    let mut mobile = use_signal(|| false);
    let mut focus = use_signal(|| None::<u64>);
    use_effect(move || {
        let Some(id) = notice_target() else { return };
        let local = chats
            .read()
            .as_ref()
            .ok()
            .and_then(|items| items.iter().find(|c| c.id == id).cloned());
        let external = local.is_none();
        let Some(chat) = local.or_else(|| accounts::local_source(&id)) else {
            return;
        };
        selected.set(Some(chat));
        accounts.set(false);
        mobile.set(true);
        readonly.set(external);
        inspector.set(false);
        settings.set(false);
        search.set(false);
        entered += 1;
        q.set(String::new());
        opts.set(false);
        limit.set(60);
        focus.set(None);
        away.set(false);
        notice_target.set(None);
    });

    let open_child = use_callback(move |(path, reference): (std::path::PathBuf, String)| {
        let Some(parent) = chats
            .peek()
            .as_ref()
            .ok()
            .and_then(|all| all.iter().find(|c| c.path == path))
            .cloned()
        else {
            return;
        };
        let Some(child) = status::child_id(&parent.id, &reference) else {
            return;
        };
        let Ok(c) = status::child(&parent.id, &child) else {
            return;
        };
        if selected.peek().as_ref().is_none_or(|s| s.id != parent.id) {
            selected.set(Some(parent));
            q.set(String::new());
            limit.set(60);
            focus.set(None);
            search.set(false);
            away.set(false);
        }
        readonly.set(false);
        mobile.set(true);
        accounts.set(false);
        agent_target.set(Some((child, c.name)));
        inspector.set(true);
    });
    use_context_provider(|| ui::OpenChild(open_child));
    use_future(move || async move {
        if demo {
            return;
        }
        loop {
            // Keep the visible conversation current without requiring a tab
            // switch. The JSONL cache is invalidated by file length/mtime, so
            // this is a cheap metadata check when nothing changed.
            tokio::time::sleep(Duration::from_secs(2)).await;
            if let Ok(new) = tokio::task::spawn_blocking(|| history::list(&history::home())).await {
                if let Ok(list) = &new {
                    let current = selected.peek().clone();
                    let next = current
                        .as_ref()
                        .and_then(|c| list.iter().find(|x| x.id == c.id))
                        .or_else(|| list.first())
                        .cloned();
                    if !busy()
                        && !*readonly.peek()
                        && current.as_ref().map(|c| &c.id) != next.as_ref().map(|c| &c.id)
                    {
                        q.set(String::new());
                        limit.set(60);
                        focus.set(None);
                        selected.set(next)
                    }
                }
                if *chats.peek() != new {
                    chats.set(new)
                }
                if q.peek().is_empty() && focus.peek().is_none() {
                    // Keep enough history to fill tall windows after tool groups collapse.
                    // Do this even while the reader is scrolled up. The DOM
                    // keeps the user's scroll position, while new messages
                    // become available immediately instead of leaving a stale
                    // conversation until the next navigation.
                    tick += 1;
                }
            }
        }
    });
    let mut partial =
        use_signal(|| None::<((String, String, usize, Option<u64>), u64, Vec<Arc<Msg>>)>);
    let pages = use_hook(|| {
        std::rc::Rc::new(std::cell::RefCell::new(
            None::<(String, Vec<Arc<Msg>>, bool)>,
        ))
    });
    let recent_pages = use_hook(|| {
        std::rc::Rc::new(std::cell::RefCell::new(std::collections::VecDeque::<(
            String,
            Vec<Arc<Msg>>,
            bool,
        )>::new()))
    });
    let saved_pages = recent_pages.clone();
    let results = use_resource(move || {
        let recent_pages = saved_pages.clone();
        let pages = pages.clone();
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
                    return tokio::task::spawn_blocking(move || {
                        history::context_page(&c.path, pos, n / 2)
                    })
                    .await
                    .map_err(|e| e.to_string())?;
                }
                if query.is_empty() {
                    let prior = pages
                        .borrow()
                        .clone()
                        .filter(|(id, rows, _)| *id == c.id && n > 60 && !rows.is_empty());
                    let cursor = prior
                        .as_ref()
                        .filter(|(_, rows, more)| *more && n > rows.len())
                        .and_then(|(_, rows, _)| rows.first().map(|m| m.pos));
                    let path = c.path.clone();
                    let (mut batch, mut more) = tokio::task::spawn_blocking(move || {
                        history::before_page(&path, "", 60, cursor)
                    })
                    .await
                    .map_err(|e| e.to_string())??;
                    if let Some((_, rows, old_more)) = prior {
                        if cursor.is_some() {
                            batch.extend(rows)
                        } else if let Some(first) = batch.first()
                            && let Ok(i) = rows.binary_search_by_key(&first.pos, |m| m.pos)
                        {
                            let start = i.saturating_sub(n.saturating_sub(batch.len()));
                            batch.splice(..0, rows[start..i].iter().cloned());
                            more = old_more || start > 0;
                        }
                    }
                    {
                        let mut cache = recent_pages.borrow_mut();
                        cache.retain(|v| v.0 != c.id);
                        let start = batch.len().saturating_sub(60);
                        cache.push_front((
                            c.id.clone(),
                            batch[start..].to_vec(),
                            more || start != 0,
                        ));
                        cache.truncate(8);
                    }
                    *pages.borrow_mut() = Some((c.id, batch.clone(), more));
                    return Ok((batch, more, false));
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
                job.await
                    .map_err(|e| e.to_string())?
                    .map(|(rows, more)| (rows, more, false))
            }
            .await;
            (tag, value)
        }
    });
    use_effect(move || {
        let view = results.read();
        // The edge latch is released only after the requested page has
        // committed.  This prevents the browser's anchor-restoration event
        // from recursively loading every older page, while allowing the next
        // real scroll event from a continuous upward drag to fetch again.
        let Some((tag, Ok((rows, _, _)))) = view.as_ref() else {
            return;
        };
        if !tag.1.is_empty() || tag.3.is_some() {
            return;
        }
        let queue = sending.read();
        if queue.is_empty() {
            return;
        }
        let mut seen = std::collections::HashSet::new();
        let mut done = Vec::new();
        for item in queue.iter().filter(|m| m.thread == tag.0) {
            if let Some(row) = rows
                .iter()
                .find(|r| !seen.contains(&r.pos) && item.matches(r))
            {
                seen.insert(row.pos);
                done.push((item.op, row.pos));
            }
        }
        drop(queue);
        if !done.is_empty() {
            let mut queue = sending.write();
            for (op, pos) in done {
                if let Some(i) = queue.iter().position(|m| m.op == op) {
                    let sent = queue.remove(i);
                    for m in queue
                        .iter_mut()
                        .skip(i)
                        .filter(|m| m.thread == sent.thread && m.text == sent.text)
                    {
                        m.start = m.start.max(pos + 1);
                    }
                }
            }
        }
    });
    let needle = fold(&filter());
    let active = monitor_stats.read().active_ids.clone().unwrap_or_default();
    let mut visible_chats = chats.read().as_ref().cloned().unwrap_or_default();
    let external = extra.read();
    if source() > 1 {
        visible_chats.clear()
    }
    let mut active = active;
    if source() != 1
        && let Some(data) = external.as_ref()
    {
        for (kind, chat, running) in data {
            if source() != 0 && source() != *kind {
                continue;
            }
            if *running {
                active.push(chat.id.clone());
            }
            visible_chats.push(chat.clone());
        }
    }
    let now = ui::use_minutes();
    visible_chats.retain(|c| {
        let running = active.contains(&c.id);
        let recent = now.saturating_sub(c.updated) <= 1800;
        (needle.is_empty() || fold(&c.name).contains(&needle) || c.id.contains(&needle))
            && match state_filter() {
                1 => running,
                2 => !running,
                3 => recent && !running,
                4 => recent || running,
                5 => monitor_stats.read().pending_ids.contains(&c.id),
                _ => true,
            }
    });
    match order() {
        1 => visible_chats.sort_by_cached_key(|c| fold(&c.name)),
        2 | 3 => {
            let stats = monitor_stats.read();
            let pending = stats.pending_ids.clone();
            let running_first = order() == 2;
            visible_chats.sort_by_cached_key(|c| {
                (
                    running_first && !active.contains(&c.id),
                    !pending.contains(&c.id),
                    std::cmp::Reverse(stats.active_since.get(&c.id).copied().unwrap_or(c.updated)),
                )
            });
        }
        _ => {}
    }
    if reverse() == 1 {
        visible_chats.reverse();
    }
    let group = |c: &Chat| match grouping() {
        1 => {
            if active.contains(&c.id) {
                "Đang chạy"
            } else {
                "Đang nghỉ"
            }
        }
        2 => {
            if now.saturating_sub(c.updated) < 86400 {
                "Gần đây"
            } else {
                "Trước đó"
            }
        }
        _ => "",
    };
    if grouping() != 0 {
        visible_chats.sort_by_key(|c| match group(c) {
            "Đang chạy" | "Gần đây" => 0,
            _ => 1,
        });
    }
    let cur = selected();
    let id = cur.as_ref().map(|c| c.id.clone()).unwrap_or_default();
    let path = cur.as_ref().map(|c| c.path.clone()).unwrap_or_default();
    let title = cur
        .as_ref()
        .map(|c| c.name.clone())
        .unwrap_or("Chọn phiên".into());
    let panel = if demo {
        Some(Ok((demo_msgs(&id, &q()), false, false)))
    } else {
        results
            .read()
            .as_ref()
            .filter(|(tag, _)| tag.0 == id && tag.1 == q() && tag.2 <= limit() && tag.3 == focus())
            .map(|(_, page)| page.clone())
    };

    let panel = panel.or_else(|| {
        if !q().is_empty() || focus().is_some() {
            return None;
        }
        recent_pages
            .borrow()
            .iter()
            .find(|v| v.0 == id)
            .map(|v| Ok((v.1.clone(), v.2, false)))
    });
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
    let (has_older, has_newer) = match &panel {
        Some(Ok((_, older, newer)))
            if progress.is_none()
                && results
                    .read()
                    .as_ref()
                    .is_some_and(|(tag, _)| tag.2 == limit()) =>
        {
            (*older, *newer)
        }
        _ => (false, false),
    };
    let waiting_history = panel.is_none();
    let inline = std::env::args().any(|a| a == "--mini-html") && demo;
    let mut monitor_input = use_signal(|| viewprefs::get("monitor-input", 1) != 0);
    let mut mini = stats_window::use_monitor(monitor_stats, chats, dark, monitor_input);

    let layout = if mobile() { "reader" } else { "library" };
    rsx! {
    style {"{CSS}"}
    style{{include_str!("accounts.css")}}
    main {class:layout,style:"--rail-request:{requested_width}","data-side":if rail_right(){"right"}else{"left"},"data-rail":if !rail(){"wide"}else if peek_rail(){"peek"}else{"small"},"data-mode":dark(),"data-mini":if inline{"yes"}else{"no"},
    if !preferences::sandbox(){tray::Tray{hide:prefs().tray,notice_target} services::Background{prefs,chats,health}}
    if show_welcome{preferences::Welcome{prefs,opened:welcome}}

    if show_settings{preferences::Settings{rail_right,prefs,opened:settings,health,chats,saving:saving_prefs,failure:prefs_error}}
    if inline{monitor::Panel{interactive:monitor_input,expanded:mini,stats:monitor_stats,chats}}
    aside{
    onmouseenter:move|_|{if rail(){peek_rail.set(true)}},
    onmouseleave:move|_|{if !opts(){peek_rail.set(false)}},
    onkeydown:move|e|{if rail()&&e.key()==Key::Escape {peek_rail.set(false)}},
    div{class:"railGrip",role:"separator",tabindex:"0",aria_orientation:"vertical",aria_label:"Độ rộng thanh bên",title:"Kéo để đổi độ rộng · Nhấp đúp để đặt lại",
        ondoubleclick:move |_|{rail_width.set(0);viewprefs::set("rail-width",0);},
        onkeydown:move|e|{
            let current=rail_width();
            let next=match e.key(){
                Key::ArrowLeft if !rail_right()=>Some(if current==0{298}else{current.saturating_sub(16).max(244)}),
                Key::ArrowRight if !rail_right()=>Some((if current==0{298}else{current+16}).min(640)),
                Key::ArrowLeft=>Some((if current==0{298}else{current+16}).min(640)),
                Key::ArrowRight=>Some(if current==0{298}else{current.saturating_sub(16).max(244)}),
                Key::Home=>Some(0),
                _=>None,
            };
            if let Some(width)=next{e.prevent_default();rail_width.set(width);viewprefs::set("rail-width",width);}
        },
        input{r#type:"text",hidden:true,oninput:move|e|{
            if let Ok(w)=e.value().parse::<usize>(){rail_width.set(w);viewprefs::set("rail-width",w)}
        }}
    }
    header {button{class:"icon railToggle",title:if rail(){"Ghim thanh bên"}else{"Thu gọn thanh bên"},aria_label:if rail(){"Ghim thanh bên"}else{"Thu gọn thanh bên"},aria_pressed:rail(),onclick:move|_|{rail.toggle();peek_rail.set(false)},Icon{name:"sidebar"}} button{class:"icon shrink",title:"Stats Monitor",aria_label:"Stats Monitor",aria_pressed:mini(),onclick:move|_|mini.toggle(),Icon{name:"mini"}}
    button{class:"icon monitorInput",role:"switch",aria_checked:monitor_input(),aria_label:"Cho Stats Monitor nhận thao tác",title:if monitor_input(){"Bấm xuyên qua Stats Monitor"}else{"Cho Stats Monitor nhận thao tác"},onclick:move|_|{
        monitor_input.toggle();viewprefs::set("monitor-input",monitor_input() as usize);
    },if monitor_input(){Icon{name:"pointer"}}else{Icon{name:"pointerOff"}}}
    button{class:"icon theme",title:"Đổi giao diện",aria_label:"Đổi giao diện",onclick:move|_|{let mode=match dark(){"auto"=>"dark","dark"=>"light",_=>"auto"};dark.set(mode)},Icon{name:"theme"}} button{class:"icon prefOpen",class:if update_available {"updateAvailable"},aria_label:settings_label,title:settings_label,onclick:move|_|settings.set(true),Icon{name:"adjust"}}}
    Overview{stats:monitor_stats}
    div{class:"destinations",
      for (view,label,icon) in [(accounts::AccountView::Accounts,"Tài khoản","account"),(accounts::AccountView::Sessions,"Phiên","sessions"),(accounts::AccountView::Statistics,"Thống kê","chart")] {
        button{title:label,aria_label:label,class:if accounts() && landing()==view{"current"}else{""},onclick:move|_|{landing.set(view);missing_source.set(false);accounts.set(true);mobile.set(true)},Icon{name:icon} "{label}"}
      }
    }
    div{class:"sideSearch",onkeydown:move|e|if e.key()==Key::Escape{opts.set(false)},
        div{class:"field",Icon{name:"find"} input{placeholder:"Tìm phiên",value:filter,oninput:move|e|filter.set(e.value())}
            button{class:"icon listOptions",title:"Tùy chỉnh danh sách",aria_label:"Tùy chỉnh danh sách",aria_expanded:opts(),onclick:move|_|opts.toggle(),Icon{name:"filter"}}
        }
        if show_opts{
            div{class:"listShade","data-closing":!opts(),onclick:move|_|opts.set(false)}
            div{class:"listPanel",role:"dialog",aria_label:"Tùy chỉnh danh sách","data-closing":!opts(),
                for (name,mut value,labels) in [
                    ("Hiển thị",view,vec!["Danh sách","Thẻ lớn","Bảng"]),
                    ("Loại phiên",source,vec!["Mọi loại phiên","Desktop","CLI","Agent"]),
                    ("Trạng thái",state_filter,vec!["Tất cả","Đang chạy","Đang nghỉ","Vừa cập nhật · 30 phút","Đang chạy + gần đây","Cần phản hồi"]),
                    ("Nhóm theo",grouping,vec!["Không nhóm","Trạng thái","Thời gian"]),
                    ("Sắp xếp",order,vec!["Theo Codex","Tên A–Z","Đang chạy trước","Hoạt động gần nhất"]),
                    ("Chiều sắp xếp",reverse,vec!["Mặc định","Đảo ngược"]),
                    ("Mật độ",density,vec!["Rộng","Vừa","Gọn"])
                ]{
                    label{"{name}" select{aria_label:name,value:"{value}",onchange:move|e|value.set(e.value().parse().unwrap_or_default()),
                        for (i,label) in labels.iter().enumerate(){option{value:"{i}","{label}"}}
                    }}
                }
                button{onclick:move|_|{view.set(0);source.set(1);reverse.set(0);state_filter.set(0);grouping.set(0);order.set(0);density.set(1);filter.set(String::new())},"Đặt lại"}
            }
        }
    }
    nav{"data-view":"{view}","data-density":"{density}",
    if chats.read().is_err(){p{"Không đọc được danh sách."}}
    else if visible_chats.is_empty(){p{"Không có phiên phù hợp"}}
    for (idx,c) in visible_chats.iter().cloned().enumerate(){
    if grouping()!=0&&(idx==0||group(&visible_chats[idx-1])!=group(&c)){small{class:"sideGroup",{group(&c)}}}
    {let ext=!chats.read().as_ref().is_ok_and(|v|v.iter().any(|x|x.id==c.id));
     let running=active.contains(&c.id);
     let card=c.clone();
     let kind=if !ext{"Desktop"}else if external.as_ref().is_some_and(|r|r.iter().any(|(k,x,_)|*k==3&&x.id==c.id)){"Agent"}else{"CLI"};
     rsx!{
    button{disabled:busy(),class:if !accounts()&&c.id==id{"current"}else{""},onclick:move|_|{accounts.set(false);readonly.set(ext);selected.set(Some(c.clone()));entered+=1;q.set(String::new());limit.set(60);focus.set(None);mobile.set(true);search.set(false);away.set(false)}, if monitor_stats.read().pending_ids.contains(&c.id){small{class:"pendingStatus","Cần phản hồi"}}else if running{small{class:"lastSeen liveClock",ui::Elapsed{since:monitor_stats.read().active_since.get(&c.id).copied().unwrap_or_default()} i{class:"liveDot",title:"Đang chạy",aria_label:"Đang chạy"}}}else{small{class:"lastSeen",{ui::since(now,c.updated)}}} span{"{c.name}"} if view()==2||source()==0{small{class:"sideKind","{kind}"}} }
    if view()==1{accounts::SessionCardBody{key:"side-{card.id}",revision:card.updated,since:monitor_stats.read().active_since.get(&card.id).copied().unwrap_or_default(),running,pending:monitor_stats.read().pending_ids.contains(&card.id),chat:card}}
    }}
    }
    }
    }
    for dest in [accounts::AccountView::Accounts,accounts::AccountView::Sessions,accounts::AccountView::Statistics]{
      div{class:if accounts()&&landing()==dest{"dashboardSlot visiblePage"}else{"dashboardSlot inactivePage"},
        accounts::AccountsPage{open:accounts,destination:landing,stats:monitor_stats,sessions_view,initial:dest,missing_source:missing_source(),onchat:move|target:String|{
            let next=chats.peek().as_ref().ok().and_then(|list|list.iter().find(|c|c.id==target)).cloned();
            let external=next.is_none();
            let next=next.or_else(||accounts::local_source(&target));
            missing_source.set(next.is_none());
            if let Some(c)=next{accounts.set(false);readonly.set(external);selected.set(Some(c));entered+=1;q.set(String::new());limit.set(60);focus.set(None);mobile.set(true);search.set(false);away.set(false)}
        }}
    }
    }
    section{"data-route":"{id}",class:if accounts(){"chatHidden"}else{"chatPane"},
    ondragover:move|e|e.prevent_default(),
    ondrop:move|e|{
        e.prevent_default();
        if busy()||readonly()||accounts()||search()||demo{return}
        let Some(chat)=selected().map(|c|c.id) else{return};
        let paths:Vec<_>=e.files().into_iter().map(|f|f.path()).collect();
        if paths.is_empty(){return}
        busy.set(true);drop_error.set(None);
        spawn(async move{
            match tokio::task::spawn_blocking(move||attachments::prepare_paths(paths,attachments::Source::Paste)).await{
                Ok(Ok(add))=>files.write().entry(chat).or_default().extend(add),
                Ok(Err(err))=>drop_error.set(Some((chat,err))),
                Err(_)=>drop_error.set(Some((chat,"Không đọc được tệp".into()))),
            }
            busy.set(false);
        });
    },
    header{button{class:"icon back",aria_label:"Quay lại",onclick:move|_|mobile.set(false),Icon{name:"back"}} strong{"{title}"}
    button{class:"icon shrink smallScreen",title:"Stats Monitor",aria_label:"Stats Monitor",aria_pressed:mini(),onclick:move|_|mini.toggle(),Icon{name:"mini"}} button{class:"icon find",aria_label:"Tìm trong chat",title:"Tìm trong chat",disabled:busy(),onclick:move|_|{search.toggle();q.set(String::new());limit.set(60);focus.set(None)}, if search(){Icon{name:"close"}}else{Icon{name:"find"}}}
    button{class:"icon inspect",aria_label:"Trạng thái chat",title:"Trạng thái chat",disabled:busy()||readonly()||id.is_empty(),onclick:move|_|{agent_target.set(None);inspector.set(true)},Icon{name:"more"}}
    }
    if show_inspector {status::Inspector{key:"{id}",initial_agent:agent_target(),id:id.clone(),visible:inspector,chats:chats.read().as_ref().cloned().unwrap_or_default(),onopen:move|target:String|{
        let next=chats.peek().as_ref().ok().and_then(|list|list.iter().find(|c|c.id==target)).cloned();
        if !busy(){if let Some(c)=next{readonly.set(false);inspector.set(false);selected.set(Some(c));entered+=1;q.set(String::new());limit.set(60);focus.set(None);search.set(false);away.set(false)}}
    }}}
    div{class:"disclosure searchSlide","data-open":search(),aria_hidden:!search(),inert:if !search(){Some("inert")}else{None},div{class:"disclosureClip",div{class:"field",Icon{name:"find"} input{disabled:busy()||!search(),r#type:"search",placeholder:"Tìm trong toàn bộ hội thoại",value:q,oninput:move|e|{q.set(e.value());focus.set(None);limit.set(60)},onkeydown:move|e|if e.key()==Key::Escape{q.set(String::new());focus.set(None);search.set(false);limit.set(60)}}}}}
    if focus().is_some(){button{class:"older",onclick:move|_|focus.set(None),"← Kết quả tìm kiếm"}}
    if let Some(pct)=progress{div{class:"scan",role:"status","Đang quét lịch sử · {pct}%" progress{max:"100",value:"{pct}"}}}
    div{class:"stream",key:"{id}","data-chat-id":"{id}",aria_busy:waiting_history,onscroll:move|e|{let offset=e.scroll_top().abs();
        if history_load_chat.peek().as_str()!=id.as_str() {
            history_load_chat.set(id.clone());
            history_load_armed.set(true);
        }
        let far=offset>180.;if far!=away(){away.set(far)}
        let top=(e.scroll_height()-e.client_height()) as f64-offset;
        // Re-arm after the user has moved a short distance away from the
        // edge.  A large threshold makes a continuous upward drag stall at
        // the newly loaded page boundary, while zero threshold reintroduces
        // the recursive prepend loop.
        if top >= 96. { history_load_armed.set(true); }
        let near_history_edge = (has_older && top<480. && (offset>0. || (top<=1. && e.client_height()>0 && focus.peek().is_none()))) || (has_newer && offset<120. && top>0.);
        if near_history_edge
            && *history_load_armed.peek()
            && results
                .peek()
                .as_ref()
                .is_some_and(|(tag, _)| tag.2 == *limit.peek())
        {
            history_load_armed.set(false);
            limit += 60;
        }},
    if !search(){
        for item in sending.read().iter().rev().filter(|m|m.thread==id){
            article{class:"mine optimistic",key:"{item.op}",role:"status",
                small{"Đang gửi"}
                for name in item.names.iter(){span{class:"historyFile","{name}"}}
                if let Some(parts)=history::display_reply(&item.text){div{class:"replyBody",for (quoted,value) in parts{if quoted{blockquote{"{value}"}}else{span{"{value}"}}}}}else if !item.text.is_empty(){div{"{item.text}"}}
            }
        }
    }
    match panel{
    None=>rsx!{p{class:"historyWait","Đang đọc lịch sử…"}},
    Some(Err(e))=>rsx!{p{"Không đọc được hội thoại. {e}"}},
    Some(Ok((rows,more,newer)))=>rsx!{
    if !search() && (active.contains(&id)||monitor_stats.read().pending_ids.contains(&id)){ui::ResponseStatus{since:monitor_stats.read().active_since.get(&id).copied().unwrap_or_default(),pending:monitor_stats.read().pending_ids.contains(&id)}}
    if newer{div{class:"pageEdge newerEdge"}}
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
    }else{
        ui::ChatGroup{key:"{id}-{pos}",rows:group,path:path.clone(),chats:chats.read().as_ref().cloned().unwrap_or_default(),located:focus()==Some(pos),expanded:!q().is_empty()&&focus().is_none(),onopen:move|target:String|{
        let next=chats.peek().as_ref().ok().and_then(|list|list.iter().find(|c|c.id==target)).cloned();
        if !busy(){if let Some(c)=next{readonly.set(false);selected.set(Some(c));entered+=1;q.set(String::new());limit.set(60);focus.set(None);search.set(false);away.set(false)}}
        }}
    }
    }
    if more && has_older{div{class:"pageEdge olderEdge","data-page":limit()}}
    }
    }
    }
    if away()&&!search(){div{class:"jumpWrap",button{class:"icon jump",aria_label:"Xuống cuối chat",onclick:move|_|{let _=document::eval("document.querySelector('.stream').scrollTo({top:0,behavior:matchMedia('(prefers-reduced-motion: reduce)').matches?'instant':'smooth'})");},Icon{name:"down"}}}}
    if let Some((_,err))=drop_error().filter(|(chat,_)|chat==&id){button{class:"warning",onclick:move|_|drop_error.set(None),"{err} ×"}}
    if readonly(){small{class:"scan","Chỉ đọc · Phiên ngoài danh sách chat Desktop"}}
    if demo{div{class:"composer demo","Nhắn cho Codex" div{class:"actions",Icon{name:"goal"} button{class:"models","GPT-6.3-Astra · High"} button{class:"send",disabled:true,Icon{name:"send"}}}}}
    if !demo && !readonly() && !id.is_empty() && !search(){questions::Questions{key:"question-{id}",id:id.clone()}} if !demo && !readonly() && !id.is_empty() && !search(){composer::Composer{key:"{id}",id:id.clone(),path:path.clone(),tick,drafts,sending,busy,files,inspector,search,settings}}
    }
    }
    }
}

#[component]
fn Overview(stats: Signal<monitor::Stats>) -> Element {
    let s = stats.read();
    let percent = |n: Option<f64>| n.map(|v| format!("{v:.0}%")).unwrap_or_else(|| "—".into());
    let rate = s
        .speed
        .map(|v| format!("{}{v:.1}%", if s.depletion_partial { "≥ " } else { "" }))
        .unwrap_or_else(|| "—".into());
    let auth = s.auth.map(|n| n.to_string()).unwrap_or_else(|| "—".into());
    rsx! {div{class:"overview",
        for (label,value,tip) in [("5 giờ",percent(s.reported_hours.or(s.hours)),"Tổng hạn mức 5 giờ còn lại"),("Tuần",percent(s.week),"Tổng hạn mức tuần còn lại"),("5h / giờ",rate,"Mức tiêu hao hạn mức 5 giờ trong 60 phút qua"),("Lỗi auth",auth,"Số tài khoản lỗi xác thực")]{
            div{title:if label=="5 giờ"{format!("{tip} · Khả dụng sau giới hạn tuần và xác thực: {}",percent(s.hours))}else{tip.to_string()},small{"{label}"} b{class:if label=="Lỗi auth" && s.auth.unwrap_or(0)>0{"authAlert"}else{""},"{value}"}}
        }
    }}
}
