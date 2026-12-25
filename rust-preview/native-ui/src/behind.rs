//! Which chats have agents or commands at work behind them, for the list. Seen
//! to apart from the list, which is made often and must not wait for it.
use crate::{Session, data::inspector_host};
use std::{
    collections::HashSet,
    sync::{LazyLock, Mutex, MutexGuard, Once},
    time::Duration,
};

const EVERY: Duration = Duration::from_secs(5);
/// Codex itself has to be asked about each chat, so only the latest, less often.
const ASKED: usize = 8;
const ROUNDS: u32 = 3;

#[derive(Default)]
struct Known {
    chats: Vec<String>,
    working: Vec<String>,
    behind: HashSet<String>,
}
static KNOWN: LazyLock<Mutex<Known>> = LazyLock::new(Default::default);
fn known() -> MutexGuard<'static, Known> {
    KNOWN.lock().unwrap_or_else(|e| e.into_inner())
}

/// Marks the rows as last seen, and remembers them for the next look.
pub fn mark(rows: &mut [Session]) {
    static STARTED: Once = Once::new();
    let mut known = known();
    for row in rows.iter_mut() {
        row.behind = known.behind.contains(row.id.as_str());
    }
    let day = crate::session_list::now() - 86_400;
    let codex = |row: &&Session| !row.kind.starts_with("Claude");
    let mut chats: Vec<_> = rows.iter().filter(codex).collect();
    known.working = chats
        .iter()
        .filter(|row| row.active)
        .map(|row| row.id.to_string())
        .collect();
    chats.retain(|row| row.kind == "Desktop" && row.updated_epoch > day);
    chats.sort_by_key(|row| std::cmp::Reverse(row.updated_epoch));
    known.chats = chats
        .iter()
        .take(ASKED)
        .map(|row| row.id.to_string())
        .collect();
    drop(known);
    STARTED.call_once(|| {
        std::thread::spawn(look);
    });
}

/// Whether something works behind this chat, as last seen.
pub(crate) fn at_work(id: &str) -> bool {
    known().behind.contains(id)
}

/// Changes with the answer, so the list is made anew.
pub fn pulse() -> u64 {
    use std::hash::{Hash, Hasher};
    let known = known();
    let mut ids: Vec<_> = known.behind.iter().collect();
    ids.sort_unstable();
    let mut hash = std::hash::DefaultHasher::new();
    ids.hash(&mut hash);
    hash.finish()
}

fn look() {
    let mut commands = HashSet::new();
    for round in 0.. {
        let (chats, working) = {
            let known = known();
            (known.chats.clone(), known.working.clone())
        };
        if round % ROUNDS == 0 {
            commands = chats
                .into_iter()
                .filter(|id| crate::transport::has_terminals(id))
                .collect();
        }
        let mut behind = inspector_host::at_work(&working);
        behind.extend(commands.iter().cloned());
        known().behind = behind;
        std::thread::sleep(EVERY);
    }
}
