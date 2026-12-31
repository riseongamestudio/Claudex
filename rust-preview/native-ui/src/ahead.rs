//! Chats a person is likely to open next, read before they do. Only in memory,
//! and only the newest page: opening one then shows it at once, and what came
//! since is read on top of it.
use crate::Session;
use serde_json::Value;
use std::time::{Duration, Instant};

const MOST: usize = 4;
const MAX_BYTES: usize = 1024 * 1024;
const MAX_AGE: Duration = Duration::from_secs(600);
/// A chat at work writes all the time; its page is only read again now and then.
const REST: Duration = Duration::from_secs(20);
const REST_AT_WORK: Duration = Duration::from_secs(120);

/// The preview counts conversation turns and can contain many folded tool
/// calls. The indexed page counts raw rows. Preserve those already displayed
/// and leave room for a further batch while the server indexes the file.
pub(crate) fn indexed_tail_limit(preview_rows: usize, weak: bool) -> usize {
    let initial = if weak { 32 } else { 96 };
    initial.max(preview_rows.saturating_add(32)).min(500)
}

struct Page {
    id: String,
    reply: Value,
    at: Instant,
    epoch: i32,
}
#[derive(Default)]
pub struct Ahead {
    owner: String,
    pages: Vec<Page>,
}
impl Ahead {
    fn scope(&mut self, owner: &str) {
        if self.owner != owner {
            self.pages.clear();
            self.owner = owner.to_owned();
        }
        self.pages.retain(|page| page.at.elapsed() < MAX_AGE);
    }
    /// What to read now, the likeliest first: who waits for an answer, what is
    /// unread, what is at work, and then the latest.
    pub fn wanted(&mut self, owner: &str, rows: &[Session], open: &str) -> Vec<(String, i32)> {
        self.scope(owner);
        let mut rows: Vec<_> = rows
            .iter()
            .filter(|r| r.id.as_str() != open && !r.kind.ends_with("Agent"))
            .collect();
        rows.sort_by_key(|r| {
            (
                !r.pending,
                !r.unread,
                !(r.active || r.behind),
                std::cmp::Reverse(r.updated_epoch),
            )
        });
        rows.truncate(MOST);
        self.pages
            .retain(|page| rows.iter().any(|r| r.id.as_str() == page.id));
        rows.into_iter()
            .filter(|r| {
                let rest = if r.active { REST_AT_WORK } else { REST };
                self.pages
                    .iter()
                    .find(|page| page.id == r.id.as_str())
                    .is_none_or(|page| page.epoch != r.updated_epoch && page.at.elapsed() >= rest)
            })
            .map(|r| (r.id.to_string(), r.updated_epoch))
            .collect()
    }
    pub fn keep(&mut self, owner: &str, id: &str, epoch: i32, reply: Value) {
        let fits = reply["thread"] == id
            && reply["messages"].is_array()
            && reply.to_string().len() <= MAX_BYTES;
        if self.owner != owner || !fits {
            return;
        }
        self.pages.retain(|page| page.id != id);
        self.pages.push(Page {
            id: id.to_owned(),
            reply,
            at: Instant::now(),
            epoch,
        });
    }
    pub fn take(&mut self, owner: &str, id: &str) -> Option<Value> {
        self.scope(owner);
        let at = self.pages.iter().position(|page| page.id == id)?;
        Some(self.pages.remove(at).reply)
    }
}

pub static AHEAD: std::sync::LazyLock<std::sync::Mutex<Ahead>> =
    std::sync::LazyLock::new(Default::default);

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn row(id: &str, epoch: i32) -> Session {
        Session {
            id: id.into(),
            updated_epoch: epoch,
            ..Default::default()
        }
    }
    fn ids(wanted: Vec<(String, i32)>) -> Vec<String> {
        wanted.into_iter().map(|(id, _)| id).collect()
    }

    #[test]
    fn the_likeliest_chats_are_read_once_and_the_open_one_never() {
        let mut ahead = Ahead::default();
        let mut rows: Vec<_> = (1..9).map(|n| row(&format!("c{n}"), n)).collect();
        rows[0].unread = true;
        rows[1].pending = true;
        rows[2].active = true;
        rows[6].kind = "Agent".into();
        assert_eq!(
            ids(ahead.wanted("pc", &rows, "c8")),
            ["c2", "c1", "c3", "c6"]
        );
        let page = |id: &str| json!({"thread":id,"messages":[]});
        ahead.keep("pc", "c1", 1, page("c1"));
        ahead.keep("pc", "c2", 2, json!({"thread":"other","messages":[]}));
        ahead.keep("other pc", "c3", 3, page("c3"));
        assert_eq!(ids(ahead.wanted("pc", &rows, "c8")), ["c2", "c3", "c6"]);
        // It wrote more, but was read a moment ago.
        rows[0].updated_epoch = 50;
        assert_eq!(ids(ahead.wanted("pc", &rows, "c8")), ["c2", "c3", "c6"]);
        assert_eq!(ahead.take("pc", "c1").unwrap()["thread"], "c1");
        assert!(ahead.take("pc", "c1").is_none());
    }

    #[test]
    fn another_computer_is_never_shown_the_pages_of_this_one() {
        let mut ahead = Ahead::default();
        ahead.wanted("pc", &[row("a", 1)], "");
        ahead.keep("pc", "a", 1, json!({"thread":"a","messages":[]}));
        assert!(ahead.take("mac", "a").is_none());
        assert!(ahead.take("pc", "a").is_none());
    }
}
