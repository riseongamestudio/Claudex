#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    pub offset: f32,
    pub content_height: f32,
}

/// Preserve the same message under the viewport after older rows are inserted.
/// The newly inserted height is added to the previous content offset. Values
/// are clamped to the valid scroll range by the caller/renderer.
#[allow(dead_code)]
pub fn after_prepend(anchor: Anchor, new_content_height: f32) -> f32 {
    let delta = (new_content_height - anchor.content_height).max(0.0);
    (anchor.offset + delta).max(0.0)
}

/// A newly selected session always opens at its own latest message. It never
/// inherits the previous session's offset.
pub fn on_session_switch(content_height: f32, viewport_height: f32) -> f32 {
    (content_height - viewport_height).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prepend_keeps_anchor_position() {
        assert_eq!(
            after_prepend(
                Anchor {
                    offset: 320.0,
                    content_height: 1000.0
                },
                1400.0
            ),
            720.0
        );
    }
    #[test]
    fn no_growth_does_not_move_anchor() {
        assert_eq!(
            after_prepend(
                Anchor {
                    offset: 320.0,
                    content_height: 1000.0
                },
                900.0
            ),
            320.0
        );
    }
    #[test]
    fn switch_starts_at_latest_message() {
        assert_eq!(on_session_switch(2400.0, 600.0), 1800.0);
        assert_eq!(on_session_switch(400.0, 600.0), 0.0);
    }
}
