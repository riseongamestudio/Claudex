//! Keep the word an input method is still composing when the person clicks
//! elsewhere or leaves the window.
//!
//! While a word is being composed (macOS Telex, Windows IMEs) it lives in the
//! input method, not in the field. Slint drops it as soon as the field loses
//! focus, so a click on Send, a filter or another session silently erased the
//! last word. Native fields commit it instead. Doing that here, before Slint
//! handles the click, covers every text field at once.
#![cfg(not(target_os = "android"))]

use slint::winit_030::winit::event::{ElementState, Ime, WindowEvent};

#[derive(Default)]
pub struct Composition {
    pending: String,
    /// Committed by us; some input methods then commit the same word again.
    settled: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    Pass,
    /// Put this word into the field, then drop the composition.
    Commit(String),
    /// The input method repeats a word that is already in the field.
    Swallow,
}

impl Composition {
    pub fn observe(&mut self, event: &WindowEvent) -> Step {
        match event {
            WindowEvent::Ime(Ime::Preedit(text, _)) => {
                self.pending.clone_from(text);
                if !text.is_empty() {
                    self.settled = None;
                }
            }
            WindowEvent::Ime(Ime::Commit(text)) => {
                self.pending.clear();
                if self.settled.take().as_ref() == Some(text) {
                    return Step::Swallow;
                }
            }
            WindowEvent::Ime(Ime::Disabled) => self.pending.clear(),
            WindowEvent::KeyboardInput { .. } => self.settled = None,
            WindowEvent::Focused(false)
            | WindowEvent::MouseInput {
                state: ElementState::Pressed,
                ..
            } if !self.pending.is_empty() => {
                let word = std::mem::take(&mut self.pending);
                self.settled = Some(word.clone());
                return Step::Commit(word);
            }
            _ => {}
        }
        Step::Pass
    }
}

/// Insert `word` at the caret as typed text and end the native composition.
pub fn commit(window: &slint::Window, word: String) {
    use slint::platform::WindowEvent as Input;
    let text = slint::SharedString::from(word);
    let _ = window.dispatch_event_with_result(Input::KeyPressed { text: text.clone() });
    let _ = window.dispatch_event_with_result(Input::KeyReleased { text });
    discard(window);
}

/// macOS: keep the space or punctuation that ends a composed word. Call when a
/// window gains focus, before its first key; see `claudex_keep_text_after_word`.
pub fn prepare(window: &slint::Window, event: &WindowEvent) {
    #[cfg(target_os = "macos")]
    if matches!(event, WindowEvent::Focused(true)) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        unsafe extern "C" {
            fn claudex_keep_text_after_word(view: *mut std::ffi::c_void);
        }
        let handle = window.window_handle();
        if let Ok(RawWindowHandle::AppKit(view)) = handle.window_handle().map(|h| h.as_raw()) {
            // SAFETY: a live NSView, on the main thread that runs the event loop.
            unsafe { claudex_keep_text_after_word(view.ns_view.as_ptr()) }
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (window, event);
}

#[cfg(any(windows, target_os = "macos"))]
fn discard(window: &slint::Window) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = window.window_handle();
    match handle.window_handle().map(|handle| handle.as_raw()) {
        #[cfg(target_os = "macos")]
        Ok(RawWindowHandle::AppKit(view)) => {
            unsafe extern "C" {
                fn claudex_discard_composition(view: *mut std::ffi::c_void);
            }
            // SAFETY: a live NSView, on the main thread that runs the event loop.
            unsafe { claudex_discard_composition(view.ns_view.as_ptr()) }
        }
        #[cfg(windows)]
        Ok(RawWindowHandle::Win32(view)) => {
            use std::ffi::c_void;
            #[link(name = "imm32")]
            unsafe extern "system" {
                fn ImmGetContext(hwnd: *mut c_void) -> *mut c_void;
                fn ImmNotifyIME(himc: *mut c_void, action: u32, index: u32, value: u32) -> i32;
                fn ImmReleaseContext(hwnd: *mut c_void, himc: *mut c_void) -> i32;
            }
            const NI_COMPOSITIONSTR: u32 = 0x15;
            const CPS_CANCEL: u32 = 4;
            let hwnd = view.hwnd.get() as *mut c_void;
            // SAFETY: a live HWND owned by this thread; the context is released.
            unsafe {
                let context = ImmGetContext(hwnd);
                if !context.is_null() {
                    ImmNotifyIME(context, NI_COMPOSITIONSTR, CPS_CANCEL, 0);
                    ImmReleaseContext(hwnd, context);
                }
            }
        }
        _ => {}
    }
}
#[cfg(not(any(windows, target_os = "macos")))]
fn discard(_: &slint::Window) {}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::winit_030::winit::event::{DeviceId, MouseButton};

    fn preedit(text: &str) -> WindowEvent {
        WindowEvent::Ime(Ime::Preedit(text.into(), None))
    }
    fn commit(text: &str) -> WindowEvent {
        WindowEvent::Ime(Ime::Commit(text.into()))
    }
    fn click(state: ElementState) -> WindowEvent {
        WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state,
            button: MouseButton::Left,
        }
    }

    #[test]
    fn a_click_or_leaving_the_window_keeps_the_word_once() {
        for leave in [click(ElementState::Pressed), WindowEvent::Focused(false)] {
            let mut c = Composition::default();
            assert_eq!(c.observe(&preedit("tiế")), Step::Pass);
            assert_eq!(c.observe(&preedit("tiếng")), Step::Pass);
            assert_eq!(c.observe(&leave), Step::Commit("tiếng".into()));
            assert_eq!(c.observe(&click(ElementState::Released)), Step::Pass);
            assert_eq!(c.observe(&click(ElementState::Pressed)), Step::Pass);
        }
    }

    #[test]
    fn a_finished_or_erased_word_is_not_added_again() {
        let mut c = Composition::default();
        c.observe(&preedit("a"));
        c.observe(&preedit(""));
        assert_eq!(c.observe(&click(ElementState::Pressed)), Step::Pass);
        c.observe(&preedit("a"));
        c.observe(&commit("a"));
        assert_eq!(c.observe(&click(ElementState::Pressed)), Step::Pass);
    }

    #[test]
    fn a_space_committed_after_a_word_is_kept() {
        let mut c = Composition::default();
        for event in [
            preedit("tiếng"),
            preedit(""),
            commit("tiếng"),
            preedit(""),
            preedit(" "),
            preedit(""),
            commit(" "),
        ] {
            assert_eq!(c.observe(&event), Step::Pass);
        }
        assert_eq!(c.observe(&click(ElementState::Pressed)), Step::Pass);
    }

    #[test]
    fn only_the_repeat_of_the_kept_word_is_swallowed() {
        let mut c = Composition::default();
        c.observe(&preedit("chữ"));
        c.observe(&click(ElementState::Pressed));
        assert_eq!(c.observe(&preedit("")), Step::Pass);
        assert_eq!(c.observe(&commit("chữ")), Step::Swallow);
        assert_eq!(c.observe(&commit("chữ")), Step::Pass);
        c.observe(&preedit("chữ"));
        c.observe(&click(ElementState::Pressed));
        c.observe(&preedit("chữ"));
        assert_eq!(c.observe(&commit("chữ")), Step::Pass);
    }
}
