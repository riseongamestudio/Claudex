//! Reading state is scoped to a chat on the current host, never a sidebar row number.
//! Keep the first visible message and its viewport offset, rather than a
//! distance from the tail (which changes with incoming messages and reflow).
use crate::{App, Message};
use sha2::{Digest, Sha256};
use slint::{ComponentHandle, Model};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex},
};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Identity {
    Source(u64, String),
    Communication(String),
    Action(String),
    Fallback([u8; 32]),
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Key(Identity, usize);

#[derive(Default)]
struct RowIndex {
    keys: Vec<Key>,
    by_key: HashMap<Key, usize>,
}

fn index_rows(model: &slint::ModelRc<Message>) -> RowIndex {
    fn identity(m: &Message) -> Identity {
        let metadata =
            serde_json::from_str::<serde_json::Value>(m.media_label.as_str()).unwrap_or_default();
        if let Some(position) = metadata["source_pos"].as_u64() {
            return Identity::Source(
                position,
                metadata["at"].as_str().unwrap_or_default().to_owned(),
            );
        }
        if m.communication
            && let Some(id) = metadata["id"].as_str().filter(|id| !id.is_empty())
        {
            return Identity::Communication(id.to_owned());
        }
        let mut hash = Sha256::new();
        // Legacy/media rows without a source identity keep the content-based
        // fallback. Normal rollout and communication rows never hash prose.
        let fields = vec![
            m.author.to_string(),
            m.time.to_string(),
            m.wire_body.to_string(),
            m.body.to_string(),
            m.media_label.to_string(),
        ];
        for field in fields {
            hash.update((field.len() as u64).to_le_bytes());
            hash.update(field.as_bytes());
        }
        Identity::Fallback(hash.finalize().into())
    }
    let mut result = RowIndex::default();
    let mut occurrences = HashMap::new();
    let mut register = |id: Identity, index: usize| {
        let count = occurrences.entry(id.clone()).or_insert(0usize);
        let key = Key(id, *count);
        *count += 1;
        result.by_key.insert(key.clone(), index);
        key
    };
    for (index, row) in model.iter().enumerate() {
        // Paging groups the two sides of a page boundary independently.
        // Reopening the same range can fold them into one group. Every call
        // must still resolve to its containing row, including non-leading IDs.
        let mut first = None;
        for action in row.actions.iter().filter(|a| !a.id.is_empty()) {
            let key = register(Identity::Action(action.id.to_string()), index);
            first.get_or_insert(key);
        }
        result
            .keys
            .push(first.unwrap_or_else(|| register(identity(&row), index)));
    }
    result
}

#[derive(Clone)]
struct Position {
    key: Key,
    offset: f32,
    fallback: f32,
    before: u64,
}

#[derive(Default)]
struct State {
    saved: HashMap<String, Position>,
    rows: BTreeMap<usize, (f32, f32)>,
    pending: Option<Position>,
    before: u64,
    index: RowIndex,
    changing: bool,
    scheduled: bool,
    /// Viewport position when an older page was inserted. Until the retained
    /// row is laid out again only movement from here is known.
    unplaced: Option<f32>,
}

#[derive(Clone, Default)]
pub struct Reading(Arc<Mutex<State>>);

impl Reading {
    #[cfg(target_os = "android")]
    pub fn reset(&self, ui: &App) {
        *self.0.lock().unwrap() = State::default();
        ui.set_desktop_reading_index(-1);
        ui.set_follow_end(true);
    }

    pub fn bind(ui: &App) -> Self {
        let reading = Self::default();
        ui.set_desktop_reading_enabled(true);
        let geometry = reading.clone();
        let weak = ui.as_weak();
        ui.on_desktop_reading_row(move |index, y, height| {
            if index >= 0 && y.is_finite() && height.is_finite() {
                if let Some(ui) = weak.upgrade()
                    && ui.get_desktop_reading_index() == index
                {
                    geometry.settle(&ui);
                }
                geometry
                    .0
                    .lock()
                    .unwrap()
                    .rows
                    .insert(index as usize, (y, height));
                if let Some(ui) = weak.upgrade() {
                    geometry.schedule(&ui);
                }
            }
        });
        let weak = ui.as_weak();
        let scroll = reading.clone();
        ui.on_desktop_reading_scrolled(move || {
            let cancelled = scroll.0.lock().unwrap().pending.take().is_some();
            if let Some(ui) = weak.upgrade() {
                if cancelled {
                    // The first layout can arrive after the reader has already
                    // scrolled. Cancel its Slint target as well as the timer.
                    ui.set_desktop_reading_index(-1);
                    let id = ui.get_selected_id().to_string();
                    scroll.0.lock().unwrap().saved.remove(&id);
                }
                scroll.capture(&ui);
            }
        });
        reading
    }

    fn schedule(&self, ui: &App) {
        let mut state = self.0.lock().unwrap();
        if state.pending.is_none() || state.scheduled || state.changing {
            return;
        }
        state.scheduled = true;
        drop(state);
        let weak = ui.as_weak();
        let reading = self.clone();
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            reading.0.lock().unwrap().scheduled = false;
            if let Some(ui) = weak.upgrade() {
                reading.restore_ready(&ui);
            }
        });
    }

    /// Hash/index only on transcript mutations, never during user scrolling.
    pub fn model_changed(&self, ui: &App) {
        let index = index_rows(&ui.get_messages());
        let following = ui.get_follow_end();
        let current = ui.get_desktop_reading_index();
        let previous_offset = ui.get_desktop_reading_offset();
        let position = ui.get_chat_position();
        let mut state = self.0.lock().unwrap();
        // Reconcile live removals by identity. A prepend already translated the
        // retained index, so it must not be translated a second time.
        let retained = if let Some(pending) = &state.pending {
            index.by_key.get(&pending.key).map(|&i| (i, pending.offset))
        } else if !state.changing && !following {
            let old = usize::try_from(current).ok();
            let next = old
                .and_then(|i| state.index.keys.get(i))
                .and_then(|key| index.by_key.get(key))
                .copied();
            // Its geometry is filed under the old index: carry it along.
            let placed = old.and_then(|i| state.rows.get(&i)).copied();
            next.map(|i| match placed {
                Some((y, height)) if state.unplaced.is_none() => {
                    state.rows.insert(i, (y, height));
                    (i, y + position)
                }
                _ => (i, previous_offset),
            })
        } else {
            None
        };
        state.rows.retain(|&i, _| i < index.keys.len());
        state.index = index;
        state.changing = false;
        drop(state);
        if let Some((i, offset)) = retained {
            // Install the target before layout, so the delegate's first
            // geometry callback can compensate in the same frame.
            ui.set_desktop_reading_offset(offset);
            ui.set_desktop_reading_index(i as i32);
        }
        self.schedule(ui);
    }

    /// Called only for real scroll intent and before leaving a chat. Layout
    /// compensation must not recapture a different message as the anchor.
    pub fn capture(&self, ui: &App) {
        if ui.get_history_ready() {
            self.capture_visible(ui);
        }
    }

    /// Bring the retained row's offset up to what is on screen now. Slint
    /// reports a wheel step or fling once, when its animation starts, so the
    /// offset captured then trails the text until the next report.
    fn settle(&self, ui: &App) {
        let Ok(index) = usize::try_from(ui.get_desktop_reading_index()) else {
            return;
        };
        let position = ui.get_chat_position();
        let mut state = self.0.lock().unwrap();
        let offset = if let Some(from) = state.unplaced.take() {
            ui.get_desktop_reading_offset() + position - from
        } else if state.pending.is_some() || state.changing {
            return;
        } else if let Some(&(y, _)) = state.rows.get(&index) {
            y + position
        } else {
            return;
        };
        drop(state);
        ui.set_desktop_reading_offset(offset);
    }

    /// Stage the preview's visible row without making the preview eligible
    /// for read acknowledgements, pagination or writes.
    #[allow(dead_code)]
    pub fn before_replace(&self, ui: &App) {
        if ui.get_follow_end() {
            return;
        }
        self.capture_visible(ui);
        let id = ui.get_selected_id().to_string();
        let mut state = self.0.lock().unwrap();
        if state.pending.is_none() {
            state.pending = state.saved.get(&id).cloned();
        }
        state.changing = true;
    }

    fn capture_visible(&self, ui: &App) {
        if ui.get_follow_end() {
            self.0.lock().unwrap().unplaced = None;
        }
        if {
            let state = self.0.lock().unwrap();
            state.pending.is_some() || state.changing || state.unplaced.is_some()
        } {
            return;
        }
        let id = ui.get_selected_id().to_string();
        if id.is_empty() {
            return;
        }
        if ui.get_follow_end() {
            self.0.lock().unwrap().saved.remove(&id);
            ui.set_desktop_reading_index(-1);
            return;
        }
        let position = ui.get_chat_position();
        let row = self
            .0
            .lock()
            .unwrap()
            .rows
            .iter()
            .filter(|(_, (y, h))| *h > 0. && *y + *h + position > 0.)
            .min_by(|a, b| a.1.0.total_cmp(&b.1.0))
            .map(|(&index, &(y, _))| (index, y));
        let Some((index, y)) = row else {
            return;
        };
        let Some(key) = self.0.lock().unwrap().index.keys.get(index).cloned() else {
            return;
        };
        let offset = y + position;
        let before = self.0.lock().unwrap().before;
        self.0.lock().unwrap().saved.insert(
            id,
            Position {
                key,
                offset,
                fallback: position,
                before,
            },
        );
        ui.set_desktop_reading_offset(offset);
        ui.set_desktop_reading_index(index as i32);
    }

    /// Returns the oldest loaded byte boundary to reload, including all paged
    /// history. A fresh open/explicit notification deliberately starts at tail.
    pub fn select(&self, ui: &App, id: &str, notice: bool) -> Option<u64> {
        self.capture(ui);
        let mut state = self.0.lock().unwrap();
        if notice {
            state.saved.remove(id);
        }
        state.pending = state.saved.get(id).cloned();
        let boundary = state.pending.as_ref().map(|p| p.before);
        state.before = boundary.unwrap_or(0);
        state.rows.clear();
        state.unplaced = None;
        state.index = RowIndex::default();
        state.changing = true;
        drop(state);
        ui.set_desktop_reading_index(-1);
        ui.set_follow_end(boundary.is_none());
        boundary
    }

    pub fn loaded(&self, before: u64) {
        self.0.lock().unwrap().before = before;
    }

    /// Native offscreen verification reads the delegate's actual viewport Y.
    #[allow(dead_code)]
    pub fn viewport_anchor(&self, ui: &App) -> Option<(usize, f32)> {
        let index = usize::try_from(ui.get_desktop_reading_index()).ok()?;
        self.0
            .lock()
            .unwrap()
            .rows
            .get(&index)
            .map(|&(y, _)| (index, y + ui.get_chat_position()))
    }

    pub fn before_prepend(&self, ui: &App, count: usize) {
        if count == 0 {
            return;
        }
        self.settle(ui);
        let index = ui.get_desktop_reading_index();
        let mut state = self.0.lock().unwrap();
        state.changing = true;
        state.rows.clear();
        state.unplaced = (index >= 0).then(|| ui.get_chat_position());
        drop(state);
        if index >= 0 {
            ui.set_desktop_reading_index(index + count as i32);
        }
    }

    pub fn restore_ready(&self, ui: &App) {
        if !ui.get_history_ready() {
            return;
        }
        let Some(saved) = self.0.lock().unwrap().pending.clone() else {
            return;
        };
        let index = self.0.lock().unwrap().index.by_key.get(&saved.key).copied();
        let Some(index) = index else {
            // A truncated/replaced transcript can lose the message. Remain at
            // its previous absolute position, never jump silently to the tail.
            ui.set_chat_position(saved.fallback.min(0.));
            self.0.lock().unwrap().pending = None;
            return;
        };
        let Some((y, _)) = self.0.lock().unwrap().rows.get(&index).copied() else {
            return;
        };
        ui.set_desktop_reading_offset(saved.offset);
        ui.set_desktop_reading_index(index as i32);
        ui.set_chat_position((saved.offset - y).min(0.));
        self.0.lock().unwrap().pending = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;
    fn key(model: &slint::ModelRc<Message>, index: usize) -> Option<Key> {
        index_rows(model).keys.get(index).cloned()
    }
    fn model(texts: &[&str]) -> slint::ModelRc<Message> {
        Rc::new(slint::VecModel::from(
            texts
                .iter()
                .map(|text| Message {
                    author: "Codex".into(),
                    body: (*text).into(),
                    ..Default::default()
                })
                .collect::<Vec<_>>(),
        ))
        .into()
    }
    #[test]
    fn anchor_identity_survives_prepend_and_tail_append() {
        let old = model(&["A", "B", "C"]);
        let updated = model(&["earlier", "A", "B", "C", "incoming"]);
        assert_eq!(key(&old, 1), key(&updated, 2));
        assert_ne!(key(&old, 0), key(&old, 1));
    }
    #[test]
    fn repeated_identical_rows_have_distinct_keys() {
        let rows = model(&["same", "same"]);
        assert_ne!(key(&rows, 0), key(&rows, 1));
        assert_eq!(key(&rows, 2), None);
    }
    #[test]
    fn group_aliases_retain_occurrence_and_skip_empty_ids() {
        let group = |ids: &[&str]| Message {
            actions: slint::ModelRc::new(slint::VecModel::from(
                ids.iter()
                    .map(|id| crate::ActionRow {
                        id: (*id).into(),
                        ..Default::default()
                    })
                    .collect::<Vec<_>>(),
            )),
            ..Default::default()
        };
        let old = index_rows(&slint::ModelRc::new(slint::VecModel::from(vec![
            group(&["a", "repeated"]),
            group(&["", "repeated", "c"]),
        ])));
        let merged = index_rows(&slint::ModelRc::new(slint::VecModel::from(vec![
            Message::default(),
            Message::default(),
            group(&["a", "repeated", "repeated", "c"]),
        ])));
        assert_eq!(old.keys[1], Key(Identity::Action("repeated".into()), 1));
        assert_eq!(merged.by_key.get(&old.keys[1]), Some(&2));
        assert_eq!(merged.keys.len(), 3);
        assert_eq!(merged.by_key.len(), 6);
    }
    #[test]
    fn action_output_changes_preserve_identity() {
        let row = |body: &str| Message {
            body: body.into(),
            actions: Rc::new(slint::VecModel::from(vec![crate::ActionRow {
                id: "call-1".into(),
                ..Default::default()
            }]))
            .into(),
            ..Default::default()
        };
        let a = Rc::new(slint::VecModel::from(vec![row("running")])).into();
        let b = Rc::new(slint::VecModel::from(vec![row("done")])).into();
        assert_eq!(key(&a, 0), key(&b, 0));
    }

    #[test]
    fn index_reads_each_transcript_row_once() {
        struct Counted {
            reads: Rc<std::cell::Cell<usize>>,
            notify: slint::ModelNotify,
        }
        impl Model for Counted {
            type Data = Message;
            fn row_count(&self) -> usize {
                2000
            }
            fn row_data(&self, index: usize) -> Option<Message> {
                self.reads.set(self.reads.get() + 1);
                (index < 2000).then(Message::default)
            }
            fn model_tracker(&self) -> &dyn slint::ModelTracker {
                &self.notify
            }
        }
        let reads = Rc::new(std::cell::Cell::new(0));
        let model = slint::ModelRc::new(Counted {
            reads: reads.clone(),
            notify: Default::default(),
        });
        let index = index_rows(&model).keys;
        assert_eq!(index.len(), 2000);
        assert_eq!(reads.get(), 2000);
        assert_eq!(index[1999].1, 1999);
    }

    #[test]
    fn source_position_and_original_timestamp_survive_mutable_content_and_labels() {
        let row = |position: u64, at: &str, body: &str, images: i32| {
            Message {
            body:body.into(),wire_body:body.into(),
            media_label:serde_json::json!({"source_pos":position,"at":at,"images":images,"local_videos":[body]}).to_string().into(),
            ..Default::default()
        }
        };
        let model = |row| slint::ModelRc::new(slint::VecModel::from(vec![row]));
        let original = model(row(42, "2026-12-22T01:00:00Z", "partial", 0));
        let updated = model(row(42, "2026-12-22T01:00:00Z", "completed response", 2));
        assert_eq!(key(&original, 0), key(&updated, 0));
        assert_ne!(
            key(&original, 0),
            key(&model(row(43, "2026-12-22T01:00:00Z", "partial", 0)), 0)
        );
        assert_ne!(
            key(&original, 0),
            key(&model(row(42, "2026-12-22T02:00:00Z", "partial", 0)), 0)
        );
    }

    #[test]
    fn communication_identity_ignores_delivery_status_and_peer_label_changes() {
        let row = |id: &str, status: &str, label: &str| Message {
            communication: true,
            peer_label: label.into(),
            status: status.into(),
            media_label: serde_json::json!({"id":id,"status":status,"sender_label":label})
                .to_string()
                .into(),
            ..Default::default()
        };
        let model = |row| slint::ModelRc::new(slint::VecModel::from(vec![row]));
        let original = model(row("event-1", "pending", "Agent"));
        let updated = model(row("event-1", "delivered", "Orchid"));
        assert_eq!(key(&original, 0), key(&updated, 0));
        assert_ne!(
            key(&original, 0),
            key(&model(row("event-2", "delivered", "Orchid")), 0)
        );
    }
}
