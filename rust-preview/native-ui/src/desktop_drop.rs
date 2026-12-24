//! Native desktop file drag/drop for the Slint/winit window.
//!
//! Slint's winit event filter is installed on the window adapter, rather than
//! on the `App` component.  The registration therefore works before a native
//! window is first shown and remains attached when the window is hidden and
//! shown again.
//!
//! This module deliberately does not decide which chat owns an attachment or
//! write any files.  The caller supplies `accept_drop` and receives a regular
//! file path through `on_paths`; the caller should check the selected chat and
//! invoke its existing `attach-path` pathway there.

#![cfg(not(target_os = "android"))]

use std::{cell::RefCell, path::PathBuf, rc::Rc};

use crate::composition::{self, Composition, Step};
use slint::winit_030::{EventResult, WinitWindowAccessor, winit};

type AcceptDrop = dyn Fn() -> bool + 'static;
type PathSink = dyn FnMut(Vec<PathBuf>) + 'static;

/// Bind native Windows/macOS (and other desktop winit) file drops.
///
/// `accept_drop` is evaluated on the UI event-loop thread for every drop.  It
/// should return `true` only for a real, selected chat that can accept files
/// (for example: selected id is non-empty, history is ready, and no send is in
/// flight).  `on_paths` is called once per native drop event with a one-element
/// batch.  The batch shape lets the caller route every path through the
/// existing `ui.invoke_attach_path(chat_id, path)` callback without inventing
/// a second attachment store.
///
/// Binding before `App::show()` is supported by Slint's window adapter.  The
/// filter remains installed when a tray/background-started window is hidden
/// and later reopened.
pub fn bind<A, S>(window: &slint::Window, accept_drop: A, on_paths: S)
where
    A: Fn() -> bool + 'static,
    S: FnMut(Vec<PathBuf>) + 'static,
{
    let accept_drop: Rc<AcceptDrop> = Rc::new(accept_drop);
    let on_paths: Rc<RefCell<Box<PathSink>>> = Rc::new(RefCell::new(Box::new(on_paths)));
    // One filter per window: a second registration would replace this one.
    let composition = RefCell::new(Composition::default());
    window.on_winit_window_event(move |window, event| {
        composition::prepare(window, event);
        let step = composition.borrow_mut().observe(event);
        match step {
            Step::Commit(word) => composition::commit(window, word),
            Step::Swallow => return EventResult::PreventDefault,
            Step::Pass => {}
        }
        let winit::event::WindowEvent::DroppedFile(path) = event else {
            return EventResult::Propagate;
        };
        if !(accept_drop)() || !path.is_file() {
            return EventResult::Propagate;
        }
        (on_paths.borrow_mut())(vec![path.clone()]);
        EventResult::Propagate
    });
}
