use crate::{history::{Chat,Res},monitor::{self,Stats},viewprefs};
use dioxus::{desktop,prelude::*};
use tokio::sync::watch;
type Frame=(Stats,Res<Vec<Chat>>,&'static str);
#[derive(Clone)]
struct Feed{ updates:watch::Receiver<Frame>,closed:watch::Sender<bool>,smoke:bool,second:bool,ready:watch::Sender<bool> }

fn panel(feed:Feed)->Element{
    let (first,list,mode)=feed.updates.borrow().clone();
    let mut stats=use_signal(||first);
    let mut chats=use_signal(||list);
    let mut theme=use_signal(||mode);
    let open=use_signal(||true);
    // Desktop applies the FIRST window's startup visibility to every new WebView.
    // Restore the child only after its own first DOM mount, including tray starts.
    let smoke=feed.smoke;
    let mounted=move |_| {
        let ctx=desktop::window();
        #[cfg(windows)]
        {
            use desktop::tao::platform::windows::WindowExtWindows;
            use windows::Win32::{Foundation::HWND,UI::WindowsAndMessaging::*};
            let h=HWND(ctx.window.hwnd() as _);
            unsafe {
                let style=GetWindowLongW(h,GWL_EXSTYLE);
                SetWindowLongW(h,GWL_EXSTYLE,(style & !(WS_EX_APPWINDOW.0 as i32)) | WS_EX_TOOLWINDOW.0 as i32);
                let mut flags=SWP_NOMOVE|SWP_NOSIZE|SWP_NOZORDER|SWP_NOACTIVATE|SWP_FRAMECHANGED;
                if !smoke { flags|=SWP_SHOWWINDOW; }
                let _=SetWindowPos(h,None,0,0,0,0,flags);
            }
        }
        #[cfg(not(windows))]
        if !smoke {ctx.window.set_visible(true);}
    };
    let closed=feed.closed.clone();
    use_drop(move||{let _=closed.send(true);});
    use_future(move||{
        let mut rx=feed.updates.clone();
        async move{
            while rx.changed().await.is_ok(){
                let (s,c,t)=rx.borrow_and_update().clone();
                stats.set(s);chats.set(c);theme.set(t);
            }
            desktop::window().close();
        }
    });
    use_effect(move||if !open(){desktop::window().close()});
    use_future(move||{let ready=feed.ready.clone();async move{
        if feed.smoke {
            let js=include_str!("monitor-smoke.js");
            let js=if std::env::var_os("COCKDEX_COMPOSITOR_QA").is_some(){
                js.replace(" panel.style.setProperty('--alpha','20%');", " for(const a of [0,50,100]){panel.style.setProperty('--alpha',a+'%');await new Promise(r=>setTimeout(r,1700))} panel.style.setProperty('--alpha','20%');")
            }else{js.to_string()};
            let js=if feed.second { "document.querySelector('.restore').click();return 'pass'".to_string() }else{js};
            let result=document::eval(&js).await;
            if !matches!(result,Ok(ref v) if v=="pass"){eprintln!("Monitor: {result:?}");std::process::exit(1)}
            let _=ready.send(true);
        }
    }});
    rsx!{style{"{crate::CSS}"} main{onmounted:mounted,"data-mode":theme(),"data-mini":"yes",monitor::Panel{expanded:open,stats,chats}}}
}

pub fn use_monitor(stats:Signal<Stats>,chats:Signal<Res<Vec<Chat>>>,theme:Signal<&'static str>)->Signal<bool>{
    let mut enabled=use_signal(||viewprefs::get("monitor",0)==1);
    let mut pipe=use_signal(||None::<watch::Sender<Frame>>);
    let mut generation=use_signal(||0u64);
    use_effect(move||{
        let show=enabled();
        viewprefs::set("monitor",show as usize);
        let seq=*generation.peek()+1;
        generation.set(seq);
        if !show{pipe.set(None);return}
        let smoke=std::env::args().any(|a|a=="--smoke");
        let window=desktop::WindowBuilder::new().with_title("Stats Monitor")
            .with_visible(false).with_focused(false).with_focusable(!smoke)
            .with_decorations(false).with_transparent(true).with_always_on_top(true)
            .with_min_inner_size(desktop::LogicalSize::new(342.,202.))
            .with_inner_size(desktop::LogicalSize::new(342.,224.));
        #[cfg(windows)]
        let window={
            use desktop::tao::platform::windows::WindowBuilderExtWindows;
            window.with_no_redirection_bitmap(true).with_skip_taskbar(true)
        };
        let config=desktop::Config::new().with_window(window).with_menu(None).with_background_color((0,0,0,0));
        let (tx,updates)=watch::channel((stats.peek().clone(),chats.peek().clone(),*theme.peek()));
        let (closed,mut done)=watch::channel(false);
        pipe.set(Some(tx));
        let second=smoke&&seq>2;
        let (ready,mut tested)=watch::channel(false);
        let dom=VirtualDom::new_with_props(panel,Feed{updates,closed,smoke,second,ready});
        let child=desktop::window().new_window(dom,config);
        spawn(async move{
            if let Ok(ctx)=child.try_resolve().await{
                drop(ctx);
                if smoke {let _=document::eval("document.body.dataset.qaMonitor='open'").await;}
                if smoke && !second && tested.changed().await.is_ok(){let _=document::eval("document.body.dataset.qaMonitor='tested'").await;}
                let _=done.changed().await;
                if smoke {let _=document::eval(if second{"document.body.dataset.qaMonitor='selfclosed'"}else{"document.body.dataset.qaMonitor='closed'"}).await;}
            }
            if *generation.peek()==seq {enabled.set(false);}
        });
    });
    use_effect(move||{
        if let Some(tx)=pipe.read().as_ref(){let _=tx.send_replace((stats(),chats(),theme()));}
    });
    enabled
}
