//! An explicit session/page choice supersedes a late notification lookup.
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Pending(Option<(String, Instant)>);

impl Pending {
    pub fn replace(&mut self, target: String, now: Instant) {
        self.0 = Some((target, now));
    }

    pub fn cancel(&mut self) {
        self.0 = None;
    }

    pub fn expire(&mut self, now: Instant) -> bool {
        if self.0.as_ref().is_some_and(|(_, since)| {
            now.saturating_duration_since(*since) >= Duration::from_secs(45)
        }) {
            self.cancel();
            return true;
        }
        false
    }

    pub fn resolve(&mut self, now: Instant, exists: impl FnOnce(&str) -> bool) -> Option<String> {
        let (id, since) = self.0.as_ref()?;
        if now.saturating_duration_since(*since) < Duration::from_secs(45) && exists(id) {
            self.0.take().map(|(id, _)| id)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_latest_click_can_navigate_and_only_once() {
        let mut pending = Pending::default();
        let now = Instant::now();
        pending.replace("first".into(), now);
        assert!(pending.resolve(now, |_| false).is_none());
        pending.replace("second".into(), now);
        assert!(pending.resolve(now, |id| id == "first").is_none());
        assert_eq!(pending.resolve(now, |_| true).as_deref(), Some("second"));
        assert!(pending.resolve(now, |_| true).is_none());
    }
    #[test]
    fn user_choice_and_expiry_prevent_delayed_navigation() {
        let mut pending = Pending::default();
        let now = Instant::now();
        pending.replace("missing".into(), now);
        pending.cancel();
        assert!(pending.resolve(now, |_| true).is_none());
        pending.replace("gone".into(), now);
        let late = now + Duration::from_secs(45);
        assert!(pending.resolve(late, |_| true).is_none());
        assert!(pending.expire(late));
        assert!(!pending.expire(late));
    }
}
