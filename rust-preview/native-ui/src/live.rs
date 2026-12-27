//! The phone's side of `changes`: one question stands at the computer while
//! somebody looks, and what it answers is read at once instead of at the next
//! tick. Everything here runs on the thread of the window.
use crate::App;
use serde_json::{Value, json};
use slint::ComponentHandle;
use std::{
    cell::RefCell,
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

/// Something to read that the last read did not bring.
pub static CHAT_DUE: AtomicBool = AtomicBool::new(false);
pub static LIST_DUE: AtomicBool = AtomicBool::new(false);
/// Chats to read before they are opened, once the network has room for it. A
/// new connection often starts out over a slow relay.
pub static AHEAD_DUE: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
struct Live {
    code: String,
    thread: String,
    list: String,
    chat: String,
    asking: bool,
    answered: Option<Instant>,
    rest: Option<Instant>,
}
type Run = Rc<dyn Fn()>;
thread_local! {
    static LIVE: RefCell<Live> = RefCell::default();
    static TAIL: RefCell<Option<Run>> = const { RefCell::new(None) };
    static AGAIN: RefCell<Option<Run>> = const { RefCell::new(None) };
    static BACK: RefCell<Option<Instant>> = const { RefCell::new(None) };
}

pub fn bind(tail: Run, again: Run) {
    TAIL.set(Some(tail));
    AGAIN.set(Some(again));
}
fn run(what: &'static std::thread::LocalKey<RefCell<Option<Run>>>) {
    let run = what.with_borrow(Clone::clone);
    if let Some(run) = run {
        run();
    }
}
pub fn read_chat() {
    run(&TAIL);
}
/// A read ended; what became due meanwhile follows it.
pub fn chat_read() {
    if CHAT_DUE.load(Ordering::Acquire) {
        slint::Timer::single_shot(Duration::from_millis(30), || {
            if CHAT_DUE.load(Ordering::Acquire) {
                read_chat();
            }
        });
    }
}
/// Whether the computer tells of changes, so that asking on a tick is only a
/// safeguard.
pub fn told() -> bool {
    LIVE.with_borrow(|live| {
        live.answered
            .is_some_and(|at| at.elapsed() < Duration::from_secs(30))
    })
}

/// The app is before the person again. The clock of the timers may have stood
/// still for hours, so none is waited for.
pub fn back(ui: &App) {
    let recent = BACK.with_borrow_mut(|back| {
        let recent = back.is_some_and(|at| at.elapsed() < Duration::from_secs(1));
        if !recent {
            *back = Some(Instant::now());
        }
        recent
    });
    if !recent {
        ui.invoke_catch_up();
    }
    LIVE.with_borrow_mut(|live| live.rest = None);
    CHAT_DUE.store(true, Ordering::Release);
    read_chat();
    run(&AGAIN);
}
pub fn just_back() -> bool {
    BACK.with_borrow(|back| back.is_some_and(|at| at.elapsed() < Duration::from_secs(5)))
}

/// Let the question stand, about the chat that is open now.
pub fn ask(ui: &App, code: &str, thread: &str) {
    let body = LIVE.with_borrow_mut(|live| {
        if live.asking {
            if live.thread != thread || live.code != code {
                // It asks about what is no longer looked at.
                std::thread::spawn(peerlink::release_held);
            }
            return None;
        }
        if code.is_empty() || live.rest.is_some_and(|until| Instant::now() < until) {
            return None;
        }
        if live.code != code {
            *live = Live {
                code: code.to_owned(),
                ..Default::default()
            };
        }
        if live.thread != thread {
            live.thread = thread.to_owned();
            live.chat.clear();
        }
        live.asking = true;
        Some(json!({"action":"changes","wait":20_000,"thread":thread,
            "list":live.list,"chat":live.chat}))
    });
    let Some(body) = body else { return };
    let weak = ui.as_weak();
    let code = code.to_owned();
    std::thread::spawn(move || {
        let reply = crate::remote::peer_request(&code, &body);
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else { return };
            heard(&ui, reply);
        });
    });
}

fn heard(ui: &App, reply: Result<Value, String>) {
    let (list, chat, soon) = LIVE.with_borrow_mut(|live| {
        live.asking = false;
        let rest = |seconds| Some(Instant::now() + Duration::from_secs(seconds));
        let reply = match reply {
            Ok(reply) if reply["held"] == true && reply["thread"] == live.thread.as_str() => reply,
            other => {
                live.answered = None;
                live.rest = match other {
                    // One of an earlier version: asked again once it may have
                    // been updated.
                    Ok(reply) if reply["error"].is_string() => rest(300),
                    Ok(_) => rest(5),
                    // Let go for another chat, or for a new route.
                    Err(_) => None,
                };
                return (false, false, false);
            }
        };
        live.answered = Some(Instant::now());
        let changed = |old: &mut String, new: &Value| {
            let new = new.as_str().unwrap_or_default();
            let differs = old != new;
            *old = new.to_owned();
            differs
        };
        // The first answer names what is there; the list was only just read.
        let named = !live.list.is_empty();
        let list = changed(&mut live.list, &reply["list"]) && named;
        let chat = changed(&mut live.chat, &reply["chat"]) && !live.thread.is_empty();
        (list, chat, true)
    });
    if chat {
        CHAT_DUE.store(true, Ordering::Release);
        read_chat();
    }
    if list {
        LIST_DUE.store(true, Ordering::Release);
        ui.invoke_catch_up();
        if !ui.get_question_thread_id().is_empty() {
            ui.invoke_question_refresh();
        }
    }
    // Not a loop without a breath, whatever the computer answers. After a loss
    // the next tick asks.
    if soon {
        slint::Timer::single_shot(Duration::from_millis(250), || run(&AGAIN));
    }
}
