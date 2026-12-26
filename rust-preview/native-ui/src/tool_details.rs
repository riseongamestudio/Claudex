//! Loads what an opened action did. A row only knows where to ask; the text
//! and pictures are fetched once it is unfolded and dropped when many others
//! were opened after it.
use crate::{App, ToolBlock, ToolDetail, ToolDetails};
use serde_json::Value;
use slint::{ComponentHandle, Image, Model, ModelRc, VecModel};
use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc};

const KEEP: usize = 48;

/// Made on a worker, turned into an image on the UI thread.
pub type Picture = Box<dyn FnOnce() -> Option<Image> + Send>;
pub type Fetch = Arc<dyn Fn(&str, &str) -> Result<Value, String> + Send + Sync>;
pub type Load = Arc<dyn Fn(&str) -> Option<Picture> + Send + Sync>;

struct Entry {
    details: ToolDetails,
    used: u64,
    failed: bool,
}

#[derive(Default)]
struct Store {
    entries: HashMap<String, Entry>,
    clock: u64,
}

thread_local! {
    static STORE: RefCell<Store> = RefCell::default();
}

/// The same action keeps its key's head while its result changes.
fn head(thread: &str, source: &str) -> String {
    format!("{thread}|{}|", source.split(':').next().unwrap_or(source))
}

fn key(thread: &str, source: &str, state: &str) -> String {
    let outs = source.split_once(':').map_or("", |(_, outs)| outs);
    format!("{}{outs}|{state}", head(thread, source))
}

fn find(key: &str, head: &str) -> (Option<ToolDetails>, bool) {
    STORE.with_borrow_mut(|store| {
        store.clock += 1;
        let clock = store.clock;
        if let Some(entry) = store.entries.get_mut(key) {
            entry.used = clock;
            return (Some(entry.details.clone()), true);
        }
        // Until the new result is here, keep showing the previous one.
        let last = store
            .entries
            .iter()
            .filter(|(name, entry)| name.starts_with(head) && entry.details.ready)
            .max_by_key(|(_, entry)| entry.used)
            .map(|(_, entry)| entry.details.clone());
        (last, false)
    })
}

fn insert(key: String, details: ToolDetails, failed: bool) {
    STORE.with_borrow_mut(|store| {
        store.clock += 1;
        let used = store.clock;
        store.entries.insert(
            key,
            Entry {
                details,
                used,
                failed,
            },
        );
        while store.entries.len() > KEEP {
            let Some(oldest) = store
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.used)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            store.entries.remove(&oldest);
        }
    });
}

fn blocks(thread: &str, reply: &Value, phone: bool) -> Vec<ToolBlock> {
    reply["blocks"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|block| {
            let text = |field: &str| block[field].as_str().unwrap_or_default().into();
            let place = block["at"].as_u64().zip(block["index"].as_u64());
            ToolBlock {
                kind: text("kind"),
                title: text("title"),
                body: text("text"),
                reference: place
                    .map(
                        |(at, index)| match block["media_at"].as_u64().filter(|_| phone) {
                            Some(place) => format!("photo:{thread}:@{place}:{index}"),
                            None if phone => format!("photo:{thread}:{at}:{index}"),
                            None => format!("inline:{thread}:{at}:{index}"),
                        },
                    )
                    .unwrap_or_default()
                    .into(),
                picture: Image::default(),
            }
        })
        .collect()
}

pub fn bind(ui: &App, phone: bool, fetch: Fetch, load: Load) {
    let global = ui.global::<ToolDetail>();
    global.set_family(crate::display::code_family().into());
    let weak = ui.as_weak();
    global.on_retry(|thread, source| {
        let head = head(&thread, &source);
        STORE.with_borrow_mut(|store| {
            store
                .entries
                .retain(|name, entry| !(entry.failed && name.starts_with(&head)));
        });
    });
    global.on_lookup(move |thread, source, state, _| {
        let key = key(&thread, &source, &state);
        let (found, current) = find(&key, &head(&thread, &source));
        if !current {
            let details = found.clone().unwrap_or_default();
            insert(key.clone(), details, false);
            let (fetch, load, weak) = (fetch.clone(), load.clone(), weak.clone());
            let (thread, source) = (thread.to_string(), source.to_string());
            std::thread::spawn(move || {
                let reply = fetch(&thread, &source);
                let refs: Vec<String> = reply
                    .as_ref()
                    .map(|reply| blocks_refs(&thread, reply, phone))
                    .unwrap_or_default();
                let done = key.clone();
                let shown = weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = shown.upgrade() else { return };
                    let (details, failed) = match reply {
                        Ok(reply) => (
                            ToolDetails {
                                ready: true,
                                error: "".into(),
                                blocks: ModelRc::from(Rc::new(VecModel::from(blocks(
                                    &thread, &reply, phone,
                                )))),
                            },
                            false,
                        ),
                        Err(error) => (
                            ToolDetails {
                                ready: true,
                                error: error.into(),
                                blocks: ModelRc::default(),
                            },
                            true,
                        ),
                    };
                    insert(done, details, failed);
                    let global = ui.global::<ToolDetail>();
                    global.set_serial(global.get_serial().wrapping_add(1));
                });
                for reference in refs {
                    let Some(picture) = load(&reference) else {
                        continue;
                    };
                    let key = key.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        let rows = STORE.with_borrow(|store| {
                            store.entries.get(&key).map(|e| e.details.blocks.clone())
                        });
                        let Some(rows) = rows else { return };
                        let Some(at) = rows.iter().position(|b| b.reference == reference.as_str())
                        else {
                            return;
                        };
                        if let (Some(mut block), Some(image)) = (rows.row_data(at), picture()) {
                            block.picture = image;
                            rows.set_row_data(at, block);
                        }
                    });
                }
            });
        }
        found.unwrap_or_default()
    });
}

fn blocks_refs(thread: &str, reply: &Value, phone: bool) -> Vec<String> {
    blocks(thread, reply, phone)
        .into_iter()
        .filter(|block| !block.reference.is_empty())
        .map(|block| block.reference.to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_result_keeps_showing_the_last_one_until_it_arrives() {
        let (thread, first, second) = ("t", "10:20", "10:20,30");
        let ready = ToolDetails {
            ready: true,
            ..Default::default()
        };
        insert(key(thread, first, "running"), ready, false);
        let (shown, current) = find(&key(thread, second, "ok"), &head(thread, second));
        assert!(shown.is_some_and(|details| details.ready) && !current);
        let (shown, _) = find(&key(thread, "100:20", "ok"), &head(thread, "100:20"));
        assert!(shown.is_none());
        for n in 0..KEEP * 2 {
            insert(format!("k{n}"), ToolDetails::default(), false);
        }
        assert_eq!(STORE.with_borrow(|store| store.entries.len()), KEEP);
    }

    #[test]
    fn picture_references_name_the_right_reader() {
        let reply = serde_json::json!({"blocks":[{"kind":"image","at":7,"index":1}]});
        assert_eq!(blocks_refs("t", &reply, true), ["photo:t:7:1"]);
        assert_eq!(blocks_refs("t", &reply, false), ["inline:t:7:1"]);
        let reply = serde_json::json!({"blocks":[{"kind":"image","at":7,"index":1,"media_at":90}]});
        assert_eq!(blocks_refs("t", &reply, true), ["photo:t:@90:1"]);
    }
}
