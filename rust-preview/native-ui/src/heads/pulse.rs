//! The beat everything that floats moves to. On Windows it is that of the
//! screen itself: a clock of its own falls in and out of step with it, which
//! is seen as a stutter. There is no beat while nothing moves.
use std::cell::{Cell, RefCell};

type Step = Box<dyn FnMut() -> bool>;
thread_local! {
    static STEPS: RefCell<Vec<Step>> = const { RefCell::new(Vec::new()) };
    static BEATING: Cell<bool> = const { Cell::new(false) };
}

/// Calls `step` for every picture until it says that it is done.
pub fn each(hertz: f32, step: impl FnMut() -> bool + 'static) {
    STEPS.with_borrow_mut(|steps| steps.push(Box::new(step)));
    if !BEATING.replace(true) {
        begin(hertz);
    }
}
fn beat() {
    // A step may well add another.
    let mut steps = STEPS.take();
    steps.retain_mut(|step| step());
    let idle = STEPS.with_borrow_mut(|added| {
        steps.append(added);
        *added = steps;
        added.is_empty()
    });
    if idle && BEATING.replace(false) {
        end();
    }
}

#[cfg(windows)]
mod clock {
    use std::{
        sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst},
        time::{Duration, Instant},
    };
    /// Which beat is the one in use; any other ends itself.
    static TURN: AtomicU64 = AtomicU64::new(0);
    static ASKED: AtomicBool = AtomicBool::new(false);
    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmFlush() -> i32;
    }
    /// Around a hundred pictures a second look no worse than twice that.
    const LEAST: Duration = Duration::from_micros(7800);
    pub fn begin(_hertz: f32) {
        let mine = TURN.fetch_add(1, SeqCst) + 1;
        ASKED.store(false, SeqCst);
        std::thread::spawn(move || {
            while TURN.load(SeqCst) == mine {
                let begun = Instant::now();
                loop {
                    let asked = Instant::now();
                    let told = unsafe { DwmFlush() } >= 0;
                    // Without a screen it returns at once.
                    if !told || asked.elapsed() < Duration::from_micros(100) {
                        std::thread::sleep(Duration::from_millis(8));
                    }
                    if begun.elapsed() >= LEAST {
                        break;
                    }
                }
                // One that is late is not asked for twice.
                if !ASKED.swap(true, SeqCst)
                    && slint::invoke_from_event_loop(move || {
                        ASKED.store(false, SeqCst);
                        if TURN.load(SeqCst) == mine {
                            super::beat();
                        }
                    })
                    .is_err()
                {
                    return;
                }
            }
        });
    }
    pub fn end() {
        TURN.fetch_add(1, SeqCst);
    }
}
#[cfg(not(windows))]
mod clock {
    use std::time::Duration;
    thread_local! {
        static TIMER: slint::Timer = slint::Timer::default();
    }
    pub fn begin(hertz: f32) {
        let every = if hertz < 1. {
            8
        } else {
            (1000. / hertz) as u64
        };
        let every = Duration::from_millis(every.max(8));
        TIMER.with(|timer| timer.start(slint::TimerMode::Repeated, every, super::beat));
    }
    pub fn end() {
        TIMER.with(slint::Timer::stop);
    }
}
use clock::{begin, end};
