//! Short-lived UI-thread history retention. Never persist transcript content,
//! credentials or read revisions, and discard everything on a host change.
use crate::{App, Message};
use slint::{ComponentHandle, Model, ModelRc};
use std::{
    cell::RefCell,
    collections::VecDeque,
    time::{Duration, Instant},
};

const MAX_CHATS: usize = 8;
/// Of one chat, and of all that are kept.
const MAX_PAGE: usize = 8 * 1024 * 1024;
const MAX_BYTES: usize = 24 * 1024 * 1024;
const MAX_ROWS: usize = 4000;
// What came since is read on top of it, so age alone does not spoil a page.
const MAX_AGE: Duration = Duration::from_secs(900);

pub struct Page {
    pub messages: ModelRc<Message>,
    pub before: Option<u64>,
    pub after: u64,
    pub generation: String,
}
struct Entry {
    id: String,
    at: Instant,
    bytes: usize,
    page: Page,
}
#[derive(Default)]
struct Cache {
    owner: String,
    pages: VecDeque<Entry>,
    generation: Option<String>,
}
impl Cache {
    fn scope(&mut self, owner: &str) {
        if self.owner != owner || owner.is_empty() {
            self.pages.clear();
            self.generation = None;
            self.owner = owner.to_owned();
        }
    }
    fn prune(&mut self, now: Instant) {
        self.pages
            .retain(|entry| now.saturating_duration_since(entry.at) < MAX_AGE);
    }
}
thread_local! { static CACHE: RefCell<Cache> = RefCell::new(Cache::default()); }

pub fn clear() {
    CACHE.with(|cache| *cache.borrow_mut() = Cache::default());
}

pub fn expire() {
    CACHE.with(|cache| cache.borrow_mut().prune(Instant::now()));
}

pub fn remember_generation(reply: &serde_json::Value) {
    set_generation(
        reply["session"]["read_revision"]["generation"]
            .as_str()
            .map(str::to_owned),
    );
}

pub fn set_generation(generation: Option<String>) {
    CACHE.with(|cache| cache.borrow_mut().generation = generation);
}

pub fn generation_changed(reply: &serde_json::Value) -> bool {
    CACHE.with(|cache| {
        cache.borrow().generation.as_deref().is_some_and(|old| {
            reply["session"]["read_revision"]["generation"].as_str() != Some(old)
        })
    })
}

// Count decoded pixel allocations too: retaining only strings would hide a
// potentially very large thumbnail cache behind inexpensive ModelRc clones.
fn model_bytes(model: &ModelRc<Message>) -> Option<usize> {
    if model.row_count() == 0 || model.row_count() > MAX_ROWS {
        return None;
    }
    let mut bytes = 0usize;
    for m in model.iter() {
        if m.local_echo {
            return None;
        }
        bytes = bytes.saturating_add(std::mem::size_of::<Message>());
        for text in [
            &m.body,
            &m.wire_body,
            &m.media_label,
            &m.media_kind,
            &m.author,
            &m.time,
            &m.peer_label,
            &m.sender,
            &m.recipient,
            &m.direction,
            &m.status,
            &m.duration,
        ] {
            bytes = bytes.saturating_add(text.len());
        }
        for part in m.parts.iter() {
            bytes = bytes.saturating_add(
                std::mem::size_of_val(&part)
                    + part.text.len()
                    + part.copy_text.len()
                    + part.language.len()
                    + part.family.len(),
            );
        }
        for action in m.actions.iter() {
            bytes = bytes.saturating_add(
                std::mem::size_of_val(&action)
                    + action.id.len()
                    + action.kind.len()
                    + action.title.len()
                    + action.detail.len()
                    + action.status.len()
                    + action.duration.len(),
            );
        }
        for tile in m.media.iter() {
            let size = tile.preview.size();
            bytes = bytes.saturating_add(
                (size.width as usize)
                    .saturating_mul(size.height as usize)
                    .saturating_mul(4),
            );
            bytes = bytes.saturating_add(
                std::mem::size_of_val(&tile)
                    + tile.ref_id.len()
                    + tile.label.len()
                    + tile.kind.len(),
            );
        }
        for reply in m.replies.iter() {
            bytes = bytes.saturating_add(
                std::mem::size_of_val(&reply) + reply.quote.len() + reply.answer.len(),
            );
        }
        for apk in m.apks.iter() {
            bytes =
                bytes.saturating_add(std::mem::size_of_val(&apk) + apk.name.len() + apk.path.len());
        }
        if bytes > MAX_PAGE {
            return None;
        }
    }
    Some(bytes)
}

pub fn save(ui: &App, owner: &str, before: Option<u64>, after: Option<u64>) {
    let id = ui.get_selected_id().to_string();
    if owner.is_empty() || id.is_empty() || !ui.get_history_ready() || !ui.get_outgoing().is_empty()
    {
        return;
    }
    let Some(after) = after else { return };
    let messages = ui.get_messages();
    let Some(bytes) = model_bytes(&messages) else {
        return;
    };
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache.scope(owner);
        cache.prune(Instant::now());
        // Restoring rows without their source generation could acknowledge a
        // replacement transcript after an empty tail response.
        let Some(generation) = cache.generation.clone() else {
            return;
        };
        cache.pages.retain(|entry| entry.id != id);
        while cache.pages.len() >= MAX_CHATS
            || cache
                .pages
                .iter()
                .map(|entry| entry.bytes)
                .sum::<usize>()
                .saturating_add(bytes)
                > MAX_BYTES
        {
            cache.pages.pop_front();
        }
        cache.pages.push_back(Entry {
            id,
            at: Instant::now(),
            bytes,
            page: Page {
                messages,
                before,
                after,
                generation,
            },
        });
    });
}

pub fn take(owner: &str, id: &str) -> Option<Page> {
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache.scope(owner);
        cache.prune(Instant::now());
        let index = cache.pages.iter().position(|entry| entry.id == id)?;
        cache.pages.remove(index).map(|entry| entry.page)
    })
}

fn should_prefetch(
    ready: bool,
    more: bool,
    error: bool,
    follow: bool,
    y: f32,
    visible: f32,
    height: f32,
) -> bool {
    ready
        && more
        && !error
        && visible > 0.
        && (!follow || height <= visible)
        && -y <= (visible * 1.5).max(480.)
}

pub fn prefetch(ui: &App) {
    let weak = ui.as_weak();
    let id = ui.get_selected_id();
    let model = ui.get_messages();
    slint::Timer::single_shot(Duration::from_millis(1), move || {
        let Some(ui) = weak.upgrade() else { return };
        if ui.get_selected_id() == id
            && ui.get_messages() == model
            && ui.get_chat_exposed()
            && should_prefetch(
                ui.get_history_ready(),
                ui.get_history_more(),
                ui.get_older_error(),
                ui.get_follow_end(),
                ui.get_chat_position(),
                ui.get_chat_visible(),
                ui.get_chat_height(),
            )
        {
            ui.invoke_chat_scrolled(ui.get_chat_position());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn host_change_discards_retained_models() {
        let mut cache = Cache::default();
        cache.scope("host-a");
        cache.pages.push_back(Entry {
            id: "same-thread".into(),
            at: Instant::now(),
            bytes: 1,
            page: Page {
                messages: Default::default(),
                before: Some(32),
                after: 99,
                generation: "one".into(),
            },
        });
        cache.scope("host-b");
        assert!(cache.pages.is_empty());
        assert_eq!(cache.owner, "host-b");
    }
    #[test]
    fn expired_ranges_cannot_be_restored() {
        let mut cache = Cache::default();
        let now = Instant::now();
        cache.pages.push_back(Entry {
            id: "a".into(),
            at: now,
            bytes: 1,
            page: Page {
                messages: Default::default(),
                before: None,
                after: 0,
                generation: "one".into(),
            },
        });
        cache.prune(now + MAX_AGE);
        assert!(cache.pages.is_empty());
    }
    #[test]
    fn short_pages_continue_prefetch_without_user_motion() {
        assert!(should_prefetch(true, true, false, true, 0., 600., 300.));
        assert!(should_prefetch(
            true, true, false, false, -100., 600., 1500.
        ));
        assert!(!should_prefetch(
            true, true, false, true, -900., 600., 1500.
        ));
        assert!(!should_prefetch(true, true, true, false, 0., 600., 300.));
        assert!(!should_prefetch(false, true, false, false, 0., 600., 300.));
    }

    #[test]
    fn changed_source_generation_requires_a_canonical_reload() {
        clear();
        remember_generation(
            &serde_json::json!({"session":{"read_revision":{"generation":"old","position":99}}}),
        );
        assert!(!generation_changed(
            &serde_json::json!({"session":{"read_revision":{"generation":"old","position":100}}})
        ));
        assert!(generation_changed(
            &serde_json::json!({"session":{"read_revision":{"generation":"new","position":1}}})
        ));
        assert!(generation_changed(&serde_json::json!({"session":{}})));
        clear();
    }

    #[test]
    fn decoded_previews_count_toward_the_retained_budget() {
        let pixels = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(1024, 1024);
        let image = slint::Image::from_rgba8(pixels);
        let row = Message {
            media: ModelRc::new(slint::VecModel::from(vec![crate::MediaTile {
                preview: image,
                ..Default::default()
            }])),
            ..Default::default()
        };
        let one = ModelRc::new(slint::VecModel::from(vec![row.clone()]));
        assert!(model_bytes(&one).unwrap() >= 4 * 1024 * 1024);
        let two = ModelRc::new(slint::VecModel::from(vec![row.clone(), row]));
        assert_eq!(model_bytes(&two), None);
    }
}
