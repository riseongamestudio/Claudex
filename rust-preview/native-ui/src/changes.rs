//! A phone that asks every few seconds learns of an answer seconds late. Here
//! its question stands until the list or the open chat says something else.
use serde_json::{Value, json};
use std::{
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

/// Every standing question holds a thread and one of the connection's places.
const MOST: usize = 6;
const STEP: Duration = Duration::from_millis(100);
const LONGEST: Duration = Duration::from_secs(20);

fn mark(value: impl Hash) -> String {
    let mut state = std::hash::DefaultHasher::new();
    value.hash(&mut state);
    format!("{:016x}", state.finish())
}

/// What a person sees change in the list. When a chat last wrote is left out:
/// one at work writes all the time.
fn of_list(rows: &[crate::Session]) -> String {
    let mut told: Vec<_> = rows
        .iter()
        .map(|r| {
            (
                (r.id.as_str(), r.title.as_str(), r.kind.as_str()),
                (r.active, r.pending, r.unread, r.behind, r.compacting),
                (r.failure.as_str(), r.control, r.reconnecting, r.since),
            )
        })
        .collect();
    told.sort();
    mark(told)
}
fn of_chat(path: Option<&Path>, row: Option<&crate::Session>) -> String {
    let file = path
        .and_then(|path| path.metadata().ok())
        .map(|meta| (meta.len(), meta.modified().ok()));
    mark((
        path,
        file,
        row.map(|r| (r.active, r.pending, r.compacting, r.since)),
    ))
}

struct Place;
static TAKEN: AtomicUsize = AtomicUsize::new(0);
impl Place {
    fn take() -> Option<Self> {
        TAKEN
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |taken| {
                (taken < MOST).then_some(taken + 1)
            })
            .ok()
            .map(|_| Self)
    }
}
impl Drop for Place {
    fn drop(&mut self) {
        TAKEN.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Look until something differs from what the caller knows, or time is up.
/// What it has not named yet differs.
fn until(
    limit: Duration,
    step: Duration,
    known: (&str, &str),
    mut look: impl FnMut() -> (String, String),
) -> (String, String) {
    let started = Instant::now();
    loop {
        let now = look();
        if (now.0.as_str(), now.1.as_str()) != known || started.elapsed() >= limit {
            return now;
        }
        std::thread::sleep(step.min(limit.saturating_sub(started.elapsed())));
    }
}

pub fn wait(request: &Value) -> Value {
    let Some(_place) = Place::take() else {
        return json!({"held":false});
    };
    let limit = Duration::from_millis(request["wait"].as_u64().unwrap_or_default()).min(LONGEST);
    let thread = request["thread"].as_str().unwrap_or_default();
    let path: Option<PathBuf> = (!thread.is_empty())
        .then(|| crate::transport::source_of(thread))
        .flatten();
    let known = (
        request["list"].as_str().unwrap_or_default(),
        request["chat"].as_str().unwrap_or_default(),
    );
    let mut scan = None;
    let mut list = String::new();
    let mut row = None;
    let (list, chat) = until(limit, STEP, known, || {
        let newest = crate::SCANS.load(Ordering::Acquire);
        if scan != Some(newest) {
            let rows = crate::actual_sessions();
            // Asking may itself have been what brought a new one.
            scan = Some(crate::SCANS.load(Ordering::Acquire));
            list = of_list(&rows);
            row = rows.into_iter().find(|r| r.id.as_str() == thread);
        }
        let chat = if thread.is_empty() {
            String::new()
        } else {
            of_chat(path.as_deref(), row.as_ref())
        };
        (list.clone(), chat)
    });
    json!({"held":true,"thread":thread,"list":list,"chat":chat})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_stands_until_something_differs_or_time_is_up() {
        let step = Duration::from_millis(1);
        let long = Duration::from_secs(20);
        let mut looks = 0;
        let told = until(long, step, ("l", "c"), || {
            looks += 1;
            ("l".into(), if looks < 5 { "c" } else { "d" }.into())
        });
        assert_eq!((told.1.as_str(), looks), ("d", 5));
        // Who knows nothing yet is answered at once.
        let started = Instant::now();
        until(long, step, ("", ""), || ("l".into(), "c".into()));
        assert!(started.elapsed() < Duration::from_secs(1));
        let same = until(Duration::from_millis(20), step, ("l", "c"), || {
            ("l".into(), "c".into())
        });
        assert_eq!(same, ("l".into(), "c".into()));
    }

    #[test]
    fn a_chat_that_only_writes_does_not_change_the_list() {
        let row = |epoch, active| crate::Session {
            id: "a".into(),
            updated_epoch: epoch,
            updated: format!("{epoch}").into(),
            active,
            ..Default::default()
        };
        assert_eq!(of_list(&[row(1, true)]), of_list(&[row(2, true)]));
        assert_ne!(of_list(&[row(1, true)]), of_list(&[row(1, false)]));

        let file = std::env::temp_dir().join(format!("claudex-changes-{}", uuid::Uuid::new_v4()));
        std::fs::write(&file, "a").unwrap();
        let before = of_chat(Some(&file), None);
        assert_eq!(before, of_chat(Some(&file), None));
        std::fs::write(&file, "ab").unwrap();
        assert_ne!(before, of_chat(Some(&file), None));
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn standing_questions_leave_room_for_others() {
        let taken: Vec<_> = (0..MOST).map(|_| Place::take().unwrap()).collect();
        assert!(Place::take().is_none());
        assert_eq!(wait(&json!({"action":"changes"}))["held"], false);
        drop(taken);
        assert!(Place::take().is_some());
    }
}
