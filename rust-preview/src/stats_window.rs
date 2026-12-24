use crate::{
    history::{Chat, Res},
    monitor::{self, Stats},
    viewprefs,
};
use dioxus::{desktop, prelude::*};
use tokio::sync::watch;
type Frame = (Stats, Res<Vec<Chat>>, &'static str, bool);
#[derive(Clone)]
struct Feed {
    updates: watch::Receiver<Frame>,
    closed: watch::Sender<bool>,
    smoke: bool,
    second: bool,
    ready: watch::Sender<bool>,
}

// Mirror the CSS header, quota band and four complete chat rows in logical pixels.
fn minimum(input: bool) -> desktop::LogicalSize<f64> {
    desktop::LogicalSize::new(
        342.,
        // Reserve the full four-row list plus its scrollbar/padding.  The
        // previous minimum left the list at 94px in the real WebView, which
        // clipped the fourth row and made the monitor look empty on reopen.
        8. + if input { 31. } else { 0. } + 6. + 55. + 2. + 4. * 26. + 20.,
    )
}
fn panel(feed: Feed) -> Element {
    let (first, list, mode, input) = feed.updates.borrow().clone();
    let mut stats = use_signal(|| first);
    let mut chats = use_signal(|| list);
    let mut theme = use_signal(|| mode);
    let open = use_signal(|| true);
    let mut interactive = use_signal(|| input);
    let mut initialized = use_signal(|| false);
    let mut last_input = use_signal(|| input);
    let mut resize_seq = use_signal(|| 0u64);
    let mut content_height = use_signal(|| None::<u32>);
    // Closing the child window must also clear the owner's `enabled` signal.
    // Relying only on the child destructor is racy on Windows, where a
    // frameless child can be hidden before Dioxus drops its context.  Sending
    // the close receipt before calling close makes a later reopen deterministic.
    use_effect(move || {
        if !initialized() {
            return;
        }
        let enabled = interactive();
        let ctx = desktop::window();
        let previous = *last_input.peek();
        let size = ctx.window.inner_size();
        let header = (31. * ctx.window.scale_factor()).round() as u32;
        if previous != enabled {
            last_input.set(enabled);
            let base = content_height.peek().unwrap_or_else(|| {
                size.height
                    .saturating_sub(if previous { header } else { 0 })
            });
            content_height.set(Some(base));
            let target = base + if enabled { header } else { 0 };
            let seq = *resize_seq.peek() + 1;
            resize_seq.set(seq);
            ctx.window.set_min_inner_size(Some(minimum(false)));
            let w = ctx.clone();
            spawn(async move {
                let start = std::time::Instant::now();
                loop {
                    if *resize_seq.peek() != seq {
                        return;
                    }
                    let t = (start.elapsed().as_secs_f64() / 0.22).min(1.);
                    let height = (target as f64
                        + (size.height as f64 - target as f64) * (1. - t).powi(3))
                    .round() as u32;
                    w.window
                        .set_inner_size(desktop::tao::dpi::PhysicalSize::new(size.width, height));
                    if t >= 1. {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(15)).await;
                }
                w.window.set_min_inner_size(Some(minimum(enabled)));
                content_height.set(None);
            });
        } else {
            ctx.window.set_min_inner_size(Some(minimum(enabled)));
        }
        #[cfg(target_os = "macos")]
        {
            use desktop::tao::platform::macos::WindowExtMacOS;
            ctx.window.set_has_shadow(false);
        }
        #[cfg(not(windows))]
        let _ = ctx.window.set_ignore_cursor_events(!enabled);
        #[cfg(windows)]
        {
            use desktop::tao::platform::windows::WindowExtWindows;
            use windows::Win32::{Foundation::HWND, Graphics::Dwm::*, UI::WindowsAndMessaging::*};
            // Stats Monitor is a frameless utility surface. Keep the native
            // compositor shadow disabled even while interactive, so it does
            // not reappear merely because the window loses focus.
            ctx.window.set_undecorated_shadow(false);
            let hwnd = HWND(ctx.window.hwnd() as _);
            unsafe {
                let prev = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
                let mask = WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0;
                let next = if enabled {
                    (prev & !mask) | if feed.smoke { WS_EX_NOACTIVATE.0 } else { 0 }
                } else {
                    prev | mask
                };
                SetWindowLongW(
                    hwnd,
                    GWL_EXSTYLE,
                    ((next & !WS_EX_APPWINDOW.0) | WS_EX_TOOLWINDOW.0) as i32,
                );
                if !enabled {
                    let _ = SetLayeredWindowAttributes(hwnd, Default::default(), 255, LWA_ALPHA);
                }
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
                // An input-disabled monitor is click-through and must have no
                // compositor border or shadow. The previous near-white border
                // value remained visible as a halo around the transparent
                // window even after the native shadow was disabled.
                // DWMWA_COLOR_NONE disables the compositor outline. A black
                // COLORREF merely changed the halo colour and left the line
                // visible around the transparent monitor.
                let border = 0xFFFF_FFFEu32;
                let _ =
                    DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &border as *const _ as _, 4);
                let policy = DWMNCRP_DISABLED;
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_NCRENDERING_POLICY,
                    &policy as *const _ as _,
                    4,
                );
                let corner = DWMWCP_DONOTROUND;
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_WINDOW_CORNER_PREFERENCE,
                    &corner as *const _ as _,
                    4,
                );
            }
        }
    });
    // Desktop applies the FIRST window's startup visibility to every new WebView.
    // Restore the child only after its own first DOM mount, including tray starts.
    let smoke = feed.smoke;
    let mounted = move |_| {
        initialized.set(true);
        let ctx = desktop::window();
        #[cfg(windows)]
        {
            use desktop::tao::platform::windows::WindowExtWindows;
            use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};
            let h = HWND(ctx.window.hwnd() as _);
            unsafe {
                let style = GetWindowLongW(h, GWL_EXSTYLE);
                SetWindowLongW(
                    h,
                    GWL_EXSTYLE,
                    (style & !(WS_EX_APPWINDOW.0 as i32)) | WS_EX_TOOLWINDOW.0 as i32,
                );
                let mut flags =
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED;
                if !smoke {
                    flags |= SWP_SHOWWINDOW;
                }
                let _ = SetWindowPos(h, None, 0, 0, 0, 0, flags);
            }
        }
        #[cfg(not(windows))]
        if !smoke {
            ctx.window.set_visible(true);
        }
    };
    let closed = feed.closed.clone();
    use_drop({
        let closed = closed.clone();
        move || {
            let _ = closed.send(true);
        }
    });
    use_future(move || {
        let mut rx = feed.updates.clone();
        async move {
            while rx.changed().await.is_ok() {
                let (s, c, t, input) = rx.borrow_and_update().clone();
                if *interactive.peek() != input {
                    interactive.set(input)
                }
                stats.set(s);
                chats.set(c);
                theme.set(t);
            }
            desktop::window().close();
        }
    });
    let closed_for_close = closed.clone();
    use_effect(move || {
        if !open() {
            let _ = closed_for_close.send(true);
            desktop::window().set_close_behavior(desktop::WindowCloseBehaviour::WindowCloses);
            desktop::window().close()
        }
    });
    use_future(move || {
        let ready = feed.ready.clone();
        async move {
            if feed.smoke {
                if let Ok(items) = chats.peek().as_ref()
                    && items.len() == 2
                {
                    let now = chrono::Utc::now().timestamp();
                    let mut sample = stats.write();
                    sample.active_ids = Some(items.iter().map(|c| c.id.clone()).collect());
                    sample.active_since = std::collections::HashMap::from([
                        (items[0].id.clone(), now - 12),
                        (items[1].id.clone(), now - 2),
                    ]);
                }
                let js = include_str!("monitor-smoke.js");
                let js = if std::env::var_os("COCKDEX_COMPOSITOR_QA").is_some() {
                    js.replace(" panel.style.setProperty('--monitor-alpha','20%');", " for(const a of [0,50,100]){panel.style.setProperty('--monitor-alpha',a+'%');await new Promise(r=>setTimeout(r,1700))} panel.style.setProperty('--monitor-alpha','20%');")
                } else {
                    js.to_string()
                };
                let js = if feed.second {
                    "document.querySelector('.restore').click();return 'pass'".to_string()
                } else {
                    js
                };
                let result = document::eval(&js).await;
                if !matches!(result,Ok(ref v) if v=="pass") {
                    eprintln!("Monitor: {result:?}");
                    std::process::exit(1)
                }
                let _ = ready.send(true);
            }
        }
    });
    rsx! {style{"{crate::CSS}"} main{onmounted:mounted,"data-mode":theme(),"data-mini":"yes","data-input":interactive().to_string(),monitor::Panel{interactive,expanded:open,stats,chats}}}
}

pub fn use_monitor(
    stats: Signal<Stats>,
    chats: Signal<Res<Vec<Chat>>>,
    theme: Signal<&'static str>,
    input: Signal<bool>,
) -> Signal<bool> {
    let mut enabled = use_signal(|| viewprefs::get("monitor", 0) == 1);
    let mut pipe = use_signal(|| None::<watch::Sender<Frame>>);
    let mut generation = use_signal(|| 0u64);
    use_effect(move || {
        let show = enabled();
        viewprefs::set("monitor", show as usize);
        let seq = *generation.peek() + 1;
        generation.set(seq);
        if !show {
            pipe.set(None);
            return;
        }
        let smoke = std::env::args().any(|a| a == "--smoke");
        let window = desktop::WindowBuilder::new()
            .with_title("Stats Monitor")
            .with_visible(true)
            .with_focused(false)
            .with_focusable(!smoke)
            .with_decorations(false)
            // Keep the PiP surface user-resizable even though it is frameless.
            // Tao/Windows supplies the native resize hit-test; the minimum
            // geometry prevents the four metric columns from collapsing.
            .with_resizable(true)
            .with_transparent(true)
            .with_always_on_top(true)
            .with_min_inner_size(minimum(*input.peek()))
            .with_inner_size(minimum(*input.peek()));
        #[cfg(windows)]
        let window = {
            use desktop::tao::platform::windows::WindowBuilderExtWindows;
            window
                .with_no_redirection_bitmap(true)
                .with_skip_taskbar(true)
        };
        let config = desktop::Config::new()
            .with_window(window)
            .with_menu(None)
            .with_background_color((0, 0, 0, 0));
        let (tx, updates) = watch::channel((
            stats.peek().clone(),
            chats.peek().clone(),
            *theme.peek(),
            *input.peek(),
        ));
        let (closed, mut done) = watch::channel(false);
        pipe.set(Some(tx));
        let second = smoke && seq > 2;
        let (ready, mut tested) = watch::channel(false);
        let dom = VirtualDom::new_with_props(
            panel,
            Feed {
                updates,
                closed,
                smoke,
                second,
                ready,
            },
        );
        let child = desktop::window().new_window(dom, config);
        spawn(async move {
            if let Ok(ctx) = child.try_resolve().await {
                // Some Windows WebView2 builds do not deliver the first DOM
                // mount callback for a hidden child.  Make visibility
                // explicit after the native window exists so opening the
                // monitor cannot silently leave a ghost state in the owner.
                if !smoke {
                    ctx.window.set_visible(true);
                }
                // Keep the DesktopContext alive for the lifetime of the
                // monitor. Dropping it immediately destroys the child
                // window, which caused the monitor to flash and disappear.
                if smoke {
                    let _ = document::eval("document.body.dataset.qaMonitor='open'").await;
                }
                if smoke && !second && tested.changed().await.is_ok() {
                    let _ = document::eval("document.body.dataset.qaMonitor='tested'").await;
                }
                let _ = done.changed().await;
                // Publish the owner's closed state before notifying the smoke
                // harness.  Announcing `closed` first left a race where the
                // harness clicked reopen while `enabled` was still true; the
                // two signal updates could then be coalesced and no new child
                // window was created on Windows.
                let current = *generation.peek() == seq;
                if current {
                    enabled.set(false);
                }
                if smoke {
                    let _ = document::eval(if second {
                        "document.body.dataset.qaMonitor='selfclosed'"
                    } else {
                        "document.body.dataset.qaMonitor='closed'"
                    })
                    .await;
                }
            }
        });
    });
    use_effect(move || {
        if let Some(tx) = pipe.read().as_ref() {
            let _ = tx.send_replace((stats(), chats(), theme(), input()));
        }
    });
    enabled
}
