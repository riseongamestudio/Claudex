//! Platform-free state of the media panel: selection, paging, the visible
//! window and the thumbnail budget. Cell 0 of the grid is the camera, so the
//! media item `i` sits in cell `i + 1`.

use std::{
    collections::{HashSet, VecDeque},
    ops::Range,
    path::Path,
};

pub const PAGE: usize = 60;
/// Decoded thumbnails kept in memory.
pub const CACHE_BYTES: usize = 24 * 1024 * 1024;

/// The media id of a file the panel copied: its folder is `media-<id>-<uuid>`.
pub fn media_id_of(path: &str) -> Option<i64> {
    let folder = Path::new(path).parent()?.file_name()?.to_str()?;
    let (id, unique) = folder.strip_prefix("media-")?.split_once('-')?;
    (!unique.is_empty()).then(|| id.parse().ok()).flatten()
}

/// Where the item is in the draft, if it is attached.
pub fn attached_at<'a>(draft: impl IntoIterator<Item = &'a str>, id: i64) -> Option<usize> {
    draft
        .into_iter()
        .position(|path| media_id_of(path) == Some(id))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Item {
    pub id: i64,
    pub video: bool,
    pub added: i64,
    pub duration_ms: i64,
}

/// Keyset paging, newest first. A reload starts a new ticket, so a late reply
/// for the old list is dropped.
#[derive(Default)]
pub struct Paging {
    pub items: Vec<Item>,
    ticket: i64,
    loading: bool,
    more: bool,
    fresh: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Request {
    pub ticket: i64,
    pub before_added: i64,
    pub before_id: i64,
    pub limit: usize,
}

impl Paging {
    /// Read the newest items again. The old list stays until the reply arrives,
    /// and as many items as were loaded are asked for, so the scroll holds.
    pub fn reload(&mut self) -> Request {
        self.ticket += 1;
        self.loading = true;
        self.fresh = true;
        Request {
            ticket: self.ticket,
            before_added: i64::MAX,
            before_id: i64::MAX,
            limit: self.items.len().max(PAGE),
        }
    }

    /// The next page, once the grid shows cells close to the end.
    pub fn near_end(&mut self, last_cell: usize, ahead: usize) -> Option<Request> {
        if !self.more || self.loading || last_cell + ahead < self.items.len() {
            return None;
        }
        let last = self.items.last()?;
        self.loading = true;
        Some(Request {
            ticket: self.ticket,
            before_added: last.added,
            before_id: last.id,
            limit: PAGE,
        })
    }

    pub fn accept(&mut self, ticket: i64, page: Vec<Item>, more: bool) -> bool {
        if ticket != self.ticket {
            return false;
        }
        if std::mem::take(&mut self.fresh) {
            self.items.clear();
        }
        let known: HashSet<i64> = self.items.iter().map(|item| item.id).collect();
        self.items
            .extend(page.into_iter().filter(|item| !known.contains(&item.id)));
        self.more = more;
        self.loading = false;
        true
    }

    pub fn failed(&mut self, ticket: i64) {
        if ticket == self.ticket {
            self.loading = false;
            self.fresh = false;
            self.more = false;
        }
    }
}

/// Items worth a thumbnail: the visible cells, then one screen below and above.
pub fn wanted(first_cell: usize, cells: usize, items: usize) -> Vec<usize> {
    let slice = |range: Range<usize>| {
        // Cells to items: the camera takes cell 0.
        let from = range.start.saturating_sub(1).min(items);
        let to = range.end.saturating_sub(1).min(items);
        from..to
    };
    let end = first_cell + cells;
    slice(first_cell..end)
        .chain(slice(end..end + cells))
        .chain(slice(first_cell.saturating_sub(cells)..first_cell))
        .collect()
}

/// Least recently used thumbnails, bounded in bytes.
#[derive(Default)]
pub struct Budget {
    entries: VecDeque<(i64, usize)>,
    bytes: usize,
}

impl Budget {
    pub fn contains(&self, id: i64) -> bool {
        self.entries.iter().any(|(entry, _)| *entry == id)
    }

    pub fn touch(&mut self, id: i64) {
        if let Some(index) = self.entries.iter().position(|(entry, _)| *entry == id) {
            let entry = self.entries.remove(index).expect("index was just found");
            self.entries.push_back(entry);
        }
    }

    pub fn remove(&mut self, id: i64) {
        if let Some(index) = self.entries.iter().position(|(entry, _)| *entry == id) {
            self.bytes -= self.entries.remove(index).expect("index was just found").1;
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
    }

    /// Returns the ids to drop. Older entries go first, never one in `keep`
    /// unless the kept ones alone are over the limit.
    pub fn insert(&mut self, id: i64, bytes: usize, limit: usize, keep: &HashSet<i64>) -> Vec<i64> {
        self.remove(id);
        self.entries.push_back((id, bytes));
        self.bytes += bytes;
        let mut dropped = Vec::new();
        while self.bytes > limit && !self.entries.is_empty() {
            let index = self
                .entries
                .iter()
                .position(|(entry, _)| !keep.contains(entry))
                .unwrap_or(0);
            let (old, size) = self.entries.remove(index).expect("index is in range");
            self.bytes -= size;
            dropped.push(old);
        }
        dropped
    }
}

/// `m:ss`, or `h:mm:ss` from one hour up.
pub fn duration_label(milliseconds: i64) -> String {
    let seconds = (milliseconds.max(0) + 500) / 1000;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(ids: Range<i64>) -> Vec<Item> {
        ids.rev()
            .map(|id| Item {
                id,
                video: false,
                added: id * 10,
                duration_ms: 0,
            })
            .collect()
    }

    #[test]
    fn selection_follows_the_draft() {
        let draft = [
            "/data/files/native-picker/0f1e/notes.txt",
            "/data/files/native-picker/media-42-9a8b-77/IMG.jpg",
            "/data/files/native-picker/media-7-ab/clip.mp4",
        ];
        assert_eq!(attached_at(draft, 42), Some(1));
        assert_eq!(attached_at(draft, 7), Some(2));
        assert_eq!(attached_at(draft, 4), None);
        assert_eq!(media_id_of("/x/media-12/IMG.jpg"), None);
        assert_eq!(media_id_of("/x/media-nope-1/IMG.jpg"), None);
        assert_eq!(media_id_of("media-3-a"), None);
    }

    #[test]
    fn paging_appends_once_and_drops_stale_replies() {
        let mut paging = Paging::default();
        let first = paging.reload();
        assert_eq!((first.limit, first.before_id), (PAGE, i64::MAX));
        assert!(paging.accept(first.ticket, items(40..100), true));
        assert_eq!(paging.near_end(10, 8), None);
        let next = paging.near_end(55, 8).unwrap();
        assert_eq!((next.before_added, next.before_id), (400, 40));
        assert_eq!(paging.near_end(59, 8), None, "one request at a time");
        assert!(paging.accept(next.ticket, items(10..41), false));
        assert_eq!(
            paging.items.len(),
            90,
            "the repeated row is not added twice"
        );
        assert_eq!(paging.near_end(89, 8), None, "nothing more to read");

        let again = paging.reload();
        assert_eq!(again.limit, 90);
        assert!(!paging.accept(first.ticket, items(0..1), true));
        assert_eq!(paging.items.len(), 90, "the old list stays until the reply");
        assert!(paging.accept(again.ticket, items(20..101), false));
        assert_eq!((paging.items.len(), paging.items[0].id), (81, 100));
    }

    #[test]
    fn thumbnails_cover_visible_cells_first() {
        // Cells 0..6 are visible: the camera and items 0..5.
        assert_eq!(wanted(0, 6, 100)[..6], [0, 1, 2, 3, 4, 5]);
        let middle = wanted(30, 9, 100);
        assert_eq!(middle[0], 29);
        assert_eq!(middle.len(), 27);
        assert!(middle.contains(&20) && middle.contains(&46) && !middle.contains(&47));
        assert_eq!(wanted(0, 9, 2), [0, 1]);
        assert!(wanted(0, 9, 0).is_empty());
    }

    #[test]
    fn budget_drops_the_oldest_unkept_thumbnail() {
        let mut budget = Budget::default();
        let keep = HashSet::from([1]);
        assert!(budget.insert(1, 40, 100, &keep).is_empty());
        assert!(budget.insert(2, 40, 100, &keep).is_empty());
        assert_eq!(budget.insert(3, 40, 100, &keep), [2]);
        budget.touch(1);
        assert_eq!(budget.insert(4, 40, 100, &HashSet::new()), [3]);
        assert!(budget.contains(1) && budget.contains(4) && !budget.contains(3));
        budget.remove(1);
        assert!(budget.insert(5, 60, 100, &keep).is_empty());
    }

    #[test]
    fn durations_read_like_a_player() {
        assert_eq!(duration_label(0), "0:00");
        assert_eq!(duration_label(9_600), "0:10");
        assert_eq!(duration_label(125_000), "2:05");
        assert_eq!(duration_label(3_723_000), "1:02:03");
    }
}
