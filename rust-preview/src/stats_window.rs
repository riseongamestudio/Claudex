use crate::{history::{Chat,Res},monitor::{self,Stats},viewprefs};
use dioxus::{desktop,prelude::*};
use tokio::sync::watch;
type Frame=(Stats,Res<Vec<Chat>>,&'static str);
#[derive(Clone)]
struct Feed{ updates:watch::Receiver<Frame>,closed:watch::Sender<bool>,smoke:bool }

fn panel(feed:Feed)->Element{
    let (first,list,mode)=feed.updates.borrow().clone();
    let mut stats=use_signal(||first);
    let mut chats=use_signal(||list);
    let mut theme=use_signal(||mode);
    let open=use_signal(||true);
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
    use_future(move||async move{
        if feed.smoke {
            let js=include_str!("monitor-smoke.js");
            let js=if std::env::var_os("COCKDEX_COMPOSITOR_QA").is_some(){
                js.replace(" panel.style.setProperty('--alpha','88%');", " for(const a of [0,50,100]){panel.style.setProperty('--alpha',a+'%');await new Promise(r=>setTimeout(r,1700))} panel.style.setProperty('--alpha','88%');")
            }else{js.to_string()};
            let result=document::eval(&js).await;
            if !matches!(result,Ok(ref v) if v=="pass"){eprintln!("Monitor: {result:?}");std::process::exit(1)}
        }
    });
    rsx!{style{"{crate::CSS}"} main{"data-mode":theme(),"data-mini":"yes",monitor::Panel{expanded:open,stats,chats}}}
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
            .with_visible(!smoke).with_focused(false).with_focusable(!smoke)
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
        let dom=VirtualDom::new_with_props(panel,Feed{updates,closed,smoke});
        let child=desktop::window().new_window(dom,config);
        spawn(async move{
            if let Ok(ctx)=child.try_resolve().await{
                #[cfg(windows)]
                {
                    use desktop::tao::platform::windows::WindowExtWindows;
                    // Make the monitor a tool window even when Explorer rebuilds its taskbar.
                    #[link(name="user32")]
                    unsafe extern "system" {
                        fn GetWindowLongW(hwnd:isize,index:i32)->i32;
                        fn SetWindowLongW(hwnd:isize,index:i32,value:i32)->i32;
                        fn SetWindowPos(hwnd:isize,after:isize,x:i32,y:i32,w:i32,h:i32,flags:u32)->i32;
                    }
                    let hwnd=ctx.window.hwnd();
                    unsafe {
                        let style=GetWindowLongW(hwnd,-20);
                        if style!=0 {
                            SetWindowLongW(hwnd,-20,(style & !0x40000)|0x80);
                            SetWindowPos(hwnd,0,0,0,0,0,0x37);
                        }
                    }
                    let _=ctx.window.set_skip_taskbar(true);
                }
                drop(ctx);
                let _=done.changed().await;
            }
            if *generation.peek()==seq {enabled.set(false);}
        });
    });
    use_effect(move||{
        if let Some(tx)=pipe.read().as_ref(){let _=tx.send_replace((stats(),chats(),theme()));}
    });
    enabled
}
