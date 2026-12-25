//! Where the words being selected lie in the window, for the bar that floats over them.
use crate::{App, SelectedPlace, TextFocus};
use i_slint_core::{
    item_tree::ParentItemTraversalMode,
    items::{Flickable, TextCursorAffinity, TextInput},
    lengths::LogicalPoint,
    window::WindowInner,
};
use slint::ComponentHandle;

pub fn bind(ui: &App) {
    let weak = ui.as_weak();
    ui.global::<TextFocus>().on_place(move |_| {
        weak.upgrade()
            .and_then(|ui| place(ui.window()))
            .unwrap_or_default()
    });
}

/// Everything read here is a property, so whoever asks hears of it when the text scrolls or the
/// selection moves. Only another text getting the focus has to be told: that is `serial`.
fn place(window: &slint::Window) -> Option<SelectedPlace> {
    let window = WindowInner::from_pub(window);
    let item = window.focus_item.borrow().upgrade()?;
    let text = item.downcast::<TextInput>()?;
    let text = text.as_pin_ref();
    let (from, to) = text.selection_anchor_and_cursor();
    if !text.read_only() || from == to {
        return None;
    }
    let (clip, geometry) = item.absolute_clip_rect_and_geometry();
    let adapter = window.window_adapter();
    let caret = |at, affinity| {
        adapter
            .renderer()
            .text_input_cursor_rect_for_byte_offset(text, &item, at, affinity)
            .translate(geometry.origin.to_vector())
    };
    let first = caret(from, TextCursorAffinity::NextCharacter);
    // The end of a line, not the beginning of the next.
    let last = caret(to, TextCursorAffinity::PreviousCharacter);
    let (top, bottom) = (first.min_y(), last.max_y());
    let one_line = last.min_y() < first.max_y() - 1.;
    let (left, right) = if one_line {
        (first.min_x(), last.min_x())
    } else {
        (geometry.min_x(), geometry.max_x())
    };
    let seen = |y| clip.contains(LogicalPoint::new(clip.center().x, y));
    let shown =
        seen(top + 1.) || seen(bottom - 1.) || (top < clip.min_y() && bottom > clip.max_y());
    // A message cuts what is drawn at its own edge. The bar lies over all of them, within what
    // scrolls them.
    let mut view = clip;
    let mut above = item.parent_item(ParentItemTraversalMode::StopAtPopups);
    while let Some(outer) = above {
        if outer.downcast::<Flickable>().is_some() {
            view = outer.absolute_clip_rect_and_geometry().1;
        }
        above = outer.parent_item(ParentItemTraversalMode::StopAtPopups);
    }
    shown.then(|| SelectedPlace {
        shown,
        // Wide text: near where the selection begins, not in the middle of the window.
        middle: ((left + right) / 2.).min(first.min_x() + 60.),
        top,
        bottom,
        left: view.min_x(),
        right: view.max_x(),
        ceiling: view.min_y(),
        floor: view.max_y(),
    })
}
