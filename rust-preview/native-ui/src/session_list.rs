use crate::{App, Session, SessionLine, ViewOptions};
use slint::{Model, ModelExt, ModelRc, VecModel};
use std::rc::Rc;
/// At work itself, or answered with an agent or a command still at work. The
/// filters, the parts of the list and its order all go by this.
fn at_work(r: &Session) -> bool {
    r.active || r.behind
}
pub fn sort(rows: &mut [Session]) {
    // Only compare labels on equal time buckets. Equal labels still need
    // a stable key across the list, overview and cached/offline snapshots.
    rows.sort_by(|a, b| {
        let key = |s: &Session| (!s.pending, !at_work(s), std::cmp::Reverse(stamp(s)));
        key(a)
            .cmp(&key(b))
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
            .then_with(|| a.id.as_str().cmp(b.id.as_str()))
    });
}
pub fn apply_activity(
    rows: &mut [Session],
    metrics: &serde_json::Value,
    reconcile: impl Fn(&str, bool, &serde_json::Value) -> bool,
) {
    let ids = |key: &str| {
        metrics[key].as_array().map(|list| {
            list.iter()
                .filter_map(serde_json::Value::as_str)
                .collect::<std::collections::HashSet<_>>()
        })
    };
    let active = ids("active_ids");
    let pending = ids("pending_ids");
    let unread = ids("unread_ids");
    let compacting = ids("compacting_ids");
    let behind = ids("behind_ids");
    for row in rows {
        let id = row.id.as_str();
        if matches!(row.kind.as_str(), "Claude" | "Claude CLI")
            && let Some(route @ ("ready" | "reconnecting" | "readonly")) =
                metrics["claude_control"][id].as_str()
        {
            row.control = route == "ready";
            row.reconnecting = route == "reconnecting";
        }
        if let Some(ids) = &unread {
            row.unread = reconcile(id, ids.contains(id), &metrics["read_revisions"][id]);
        }
        if let Some(retries) = metrics["retries"].as_object() {
            row.retry = retries
                .get(id)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .into();
        }
        if let Some(failures) = metrics["failures"].as_object() {
            row.failure = failures
                .get(id)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .into();
        }
        if let Some(ids) = &pending {
            row.pending = ids.contains(id);
        }
        if let Some(ids) = &active {
            row.active = ids.contains(id);
        }
        if let Some(ids) = &behind {
            row.behind = ids.contains(id);
        }
        if row.active {
            row.failure = Default::default();
        }
        row.compacting = row.active
            && compacting
                .as_ref()
                .map_or(row.compacting, |ids| ids.contains(id));
        if !row.active {
            row.since = 0;
        } else if let Some(stamp) = metrics["active_since"][id].as_i64() {
            row.since = stamp as i32;
        }
    }
}

// Preserve the primary list's row when an overview repeats an ID.
pub fn merge_supplemental(rows: &mut Vec<Session>, extra: impl IntoIterator<Item = Session>) {
    let mut seen: std::collections::HashSet<String> =
        rows.iter().map(|row| row.id.to_string()).collect();
    rows.extend(
        extra
            .into_iter()
            .filter(|row| seen.insert(row.id.to_string())),
    );
}

pub fn now() -> i32 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i32
}
pub fn bind(app: &App) -> slint::Timer {
    use slint::ComponentHandle;
    app.set_now(now());
    let weak = app.as_weak();
    let timer = slint::Timer::default();
    timer.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_secs(1),
        move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_now(now());
            }
        },
    );
    app.on_selected_state(|rows, id| tracked_rows(&rows).find(|r| r.id == id).unwrap_or_default());
    app.on_filtered_sessions(filtered);
    app.on_list_chips(|rows, opts, minute| {
        let all = chips(rows, opts, minute).into_iter();
        ModelRc::from(Rc::new(VecModel::from(
            all.filter(|chip| chip.chosen).collect::<Vec<_>>(),
        )))
    });
    let trail = Rc::new(std::cell::RefCell::new(PeerTrail::default()));
    let opened = trail.clone();
    app.on_peer_opened(move |from, to| opened.borrow_mut().open(&from, &to));
    app.on_peer_back(move |current| trail.borrow_mut().back(&current).into());
    timer
}

/// A chat that can be opened: one of the list, or the worker just chosen.
pub fn openable(ui: &App, id: &str) -> Option<Session> {
    let listed = ui.get_sessions().iter().find(|row| row.id == id);
    listed.or_else(|| Some(ui.get_worker()).filter(|row| !id.is_empty() && row.id == id))
}

/// Chats entered from a name inside another chat, as (from, to).
#[derive(Default)]
struct PeerTrail(Vec<(String, String)>);
impl PeerTrail {
    fn open(&mut self, from: &str, to: &str) {
        // Arriving any other way (list, notification) starts a new trail.
        if self.0.last().is_some_and(|(_, at)| at != from) {
            self.0.clear();
        }
        if !from.is_empty() && from != to {
            self.0.push((from.to_owned(), to.to_owned()));
        }
        if self.0.len() > 32 {
            self.0.remove(0);
        }
    }
    /// The chat to return to, or empty for the session list.
    fn back(&mut self, current: &str) -> String {
        match self.0.pop() {
            Some((from, to)) if to == current => from,
            _ => {
                self.0.clear();
                String::new()
            }
        }
    }
}
#[cfg(test)]
mod peer_trail_tests {
    use super::PeerTrail;
    #[test]
    fn back_retraces_names_and_ends_at_the_list() {
        let mut trail = PeerTrail::default();
        trail.open("a", "b");
        trail.open("b", "c");
        assert_eq!(trail.back("c"), "b");
        assert_eq!(trail.back("b"), "a");
        assert_eq!(trail.back("a"), "");
    }
    #[test]
    fn a_chat_opened_elsewhere_does_not_follow_an_old_trail() {
        let mut trail = PeerTrail::default();
        trail.open("a", "b");
        assert_eq!(trail.back("x"), "");
        assert_eq!(trail.back("b"), "");
        trail.open("a", "b");
        trail.open("x", "y");
        assert_eq!(trail.back("y"), "x");
        assert_eq!(trail.back("x"), "");
    }
}

// Native callbacks run inside Slint bindings. Model::iter() uses untracked
// reads, leaving filtered rows stale after an in-place acknowledgement.
fn tracked_rows(rows: &ModelRc<Session>) -> impl Iterator<Item = Session> + '_ {
    rows.model_tracker().track_row_count_changes();
    (0..rows.row_count()).filter_map(|i| rows.row_data_tracked(i))
}

#[cfg(not(target_os = "android"))]
pub fn bind_monitor(app: &App, monitor: &crate::StatsMonitor) {
    use slint::ComponentHandle;
    let weak = monitor.as_weak();
    let publish = move |lines: ModelRc<SessionLine>| {
        if let Some(monitor) = weak.upgrade() {
            // Map lazily, so the monitor keeps its compact delegate and only
            // reads the sessions needed for the visible viewport.
            monitor.set_sessions(Rc::new(lines.map(|line| line.item)).into());
        }
    };
    publish(app.get_visible_rows());
    app.on_sidebar_rows_changed(publish);
}

fn stamp(s: &Session) -> i32 {
    if s.active && s.since > 0 {
        s.since
    } else {
        s.updated_epoch
    }
}
/// Where a chat runs, for Codex and Claude alike, as for notifications.
fn from(source: i32, kind: &str) -> bool {
    let named = |names: &[&str]| names.iter().any(|name| kind.eq_ignore_ascii_case(name));
    match source {
        1 => named(&["Desktop", "Claude"]),
        2 => named(&["CLI", "Claude CLI"]),
        3 => named(&["Agent"]),
        _ => true,
    }
}
/// Whose it is.
fn of(owner: i32, kind: &str) -> bool {
    match owner {
        1 => !kind.starts_with("Claude"),
        2 => kind.starts_with("Claude"),
        _ => true,
    }
}
/// Lower case and without marks, as people type when they look for something.
pub fn plain(text: &str) -> String {
    const MARKED: [(&str, char); 7] = [
        ("àáảãạăằắẳẵặâầấẩẫậ", 'a'),
        ("èéẻẽẹêềếểễệ", 'e'),
        ("ìíỉĩị", 'i'),
        ("òóỏõọôồốổỗộơờớởỡợ", 'o'),
        ("ùúủũụưừứửữự", 'u'),
        ("ỳýỷỹỵ", 'y'),
        ("đ", 'd'),
    ];
    text.to_lowercase()
        .chars()
        // A mark typed apart from its letter.
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .map(|c| match MARKED.iter().find(|(set, _)| set.contains(c)) {
            Some((_, base)) => *base,
            None => c,
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Trait {
    Pending,
    Unread,
    Active,
    Resting,
    Recent,
    Today,
    Failed,
    Claude,
    Codex,
    Place(i32),
}
/// Words the search field understands besides titles.
const SAID: [(&str, Trait); 19] = [
    ("can phan hoi", Trait::Pending),
    ("cho tra loi", Trait::Pending),
    ("can tra loi", Trait::Pending),
    ("can ban", Trait::Pending),
    ("dang chay", Trait::Active),
    ("dang nghi", Trait::Resting),
    ("chua doc", Trait::Unread),
    ("30 phut", Trait::Recent),
    ("gan day", Trait::Recent),
    ("hom nay", Trait::Today),
    ("bi loi", Trait::Failed),
    ("gap loi", Trait::Failed),
    ("loi", Trait::Failed),
    ("claude", Trait::Claude),
    ("codex", Trait::Codex),
    ("desktop", Trait::Place(1)),
    ("cli", Trait::Place(2)),
    ("agent", Trait::Place(3)),
    ("pending", Trait::Pending),
];
fn has(r: &Session, what: Trait, minute: i32) -> bool {
    match what {
        Trait::Pending => r.pending,
        Trait::Unread => r.unread && !r.active && !r.pending,
        Trait::Active => at_work(r) && !r.pending,
        Trait::Resting => !at_work(r) && !r.pending && !r.unread,
        Trait::Recent => stamp(r) > 0 && minute.saturating_sub(stamp(r) / 60) < 30,
        Trait::Today => crate::when::days_ago(stamp(r) as i64, minute as i64 * 60) <= 0,
        Trait::Failed => !r.failure.is_empty(),
        Trait::Claude => of(2, &r.kind),
        Trait::Codex => of(1, &r.kind),
        Trait::Place(at) => from(at, &r.kind),
    }
}
/// The words found in a search, and what is left of it to look for in titles.
fn understood(query: &str) -> (Vec<(&'static str, Trait)>, String) {
    let mut rest = format!(
        " {} ",
        plain(query)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    );
    let mut found = Vec::new();
    for (word, what) in SAID {
        if let Some(at) = rest.find(&format!(" {word} ")) {
            rest.replace_range(at..at + word.len() + 1, "");
            found.push((word, what));
        }
    }
    (found, rest.trim().to_owned())
}
fn status(r: &Session, status: i32, minute: i32) -> bool {
    match status {
        1 => has(r, Trait::Active, minute),
        2 => has(r, Trait::Resting, minute),
        3 => has(r, Trait::Recent, minute),
        4 => at_work(r) || has(r, Trait::Recent, minute),
        5 => r.pending,
        6 => has(r, Trait::Unread, minute),
        _ => true,
    }
}

/// What the list can be narrowed to now. A choice that would change nothing
/// is not offered; one that was made stays, to be taken back.
fn chips(rows: ModelRc<Session>, opts: ViewOptions, minute: i32) -> Vec<crate::ChipItem> {
    let rows: Vec<_> = tracked_rows(&rows).collect();
    let mut out = Vec::new();
    let mut offer = |key: String, label: &str, chosen: bool, count: usize, told: bool, tone| {
        let group = match key.as_bytes()[0] {
            b'2' => "Trạng thái",
            b'7' => "Trợ lý",
            _ => "Nơi chạy",
        };
        if chosen || (count > 0 && count < rows.len()) {
            out.push(crate::ChipItem {
                key: key.into(),
                group: group.into(),
                label: label.into(),
                chosen,
                count: if told { count as i32 } else { 0 },
                tone,
            });
        }
    };
    let states = [
        (5, "Cần bạn", true, 1),
        (6, "Chưa đọc", true, 1),
        (1, "Đang chạy", true, 2),
        (3, "30 phút qua", false, 0),
        (4, "Chạy + gần đây", false, 0),
        (2, "Đang nghỉ", false, 0),
    ];
    for (value, label, told, tone) in states {
        let count = rows.iter().filter(|r| status(r, value, minute)).count();
        let chosen = opts.status == value;
        // The last two can be typed, and stay for whoever chose them before.
        let count = if matches!(value, 2 | 4) { 0 } else { count };
        offer(format!("2:{value}"), label, chosen, count, told, tone);
    }
    for (value, label) in [(1, "Codex"), (2, "Claude")] {
        let count = rows.iter().filter(|r| of(value, &r.kind)).count();
        offer(
            format!("7:{value}"),
            label,
            opts.owner == value,
            count,
            false,
            0,
        );
    }
    for (value, label) in [(1, "Desktop"), (2, "CLI"), (3, "Agent")] {
        let count = rows.iter().filter(|r| from(value, &r.kind)).count();
        offer(
            format!("1:{value}"),
            label,
            opts.source == value,
            count,
            false,
            0,
        );
    }
    out
}

const SECTIONS: [&str; 7] = [
    "",
    "Cần bạn trả lời",
    "Đang chạy",
    "Hôm nay",
    "Hôm qua",
    "7 ngày qua",
    "Cũ hơn",
];
/// The part of the list a chat is in. Only the order that puts work first sets
/// it apart; one by time is by time alone, and one by name has no parts.
fn section(r: &Session, order: i32, now: i64) -> usize {
    let at = match order {
        1 => return 0,
        3 => r.updated_epoch,
        2 => stamp(r),
        _ if r.pending => return 1,
        _ if at_work(r) => return 2,
        _ => stamp(r),
    };
    match crate::when::days_ago(at as i64, now) {
        ..=0 => 3,
        1 => 4,
        2..=6 => 5,
        _ => 6,
    }
}

fn filtered(
    rows: ModelRc<Session>,
    query: slint::SharedString,
    opts: ViewOptions,
    minute: i32,
) -> ModelRc<SessionLine> {
    let (words, rest) = understood(&query);
    let mut list = tracked_rows(&rows)
        .filter(|r| {
            if !status(r, opts.status, minute)
                || !from(opts.source, &r.kind)
                || !of(opts.owner, &r.kind)
            {
                return false;
            }
            if words.is_empty() && rest.is_empty() {
                return true;
            }
            let text = plain(&format!("{} {}", r.title, r.task));
            // A word can also simply be in the title.
            words
                .iter()
                .all(|(word, what)| has(r, *what, minute) || text.contains(word))
                && (rest.is_empty() || text.contains(&rest) || r.id.contains(&rest))
        })
        .collect::<Vec<_>>();
    match opts.order {
        1 => list.sort_by_cached_key(|r| r.title.to_lowercase()),
        2 => list.sort_by_key(|r| std::cmp::Reverse(stamp(r))),
        3 => list.sort_by_key(|r| std::cmp::Reverse(r.updated_epoch)),
        _ => sort(&mut list),
    }
    if opts.reverse {
        list.reverse();
    }
    let now = minute as i64 * 60 + 59;
    let sections: Vec<usize> = if opts.sections {
        if opts.order == 0 {
            // Work stays first when the rest is turned around.
            list.sort_by_cached_key(|r| section(r, 0, now).min(3));
        }
        list.iter().map(|r| section(r, opts.order, now)).collect()
    } else {
        vec![0; list.len()]
    };
    let mut prev = 0;
    let mut groups = 0;
    let items = list
        .into_iter()
        .zip(sections)
        .map(|(item, key)| {
            let heading = if key == prev { "" } else { SECTIONS[key] };
            if key != prev {
                groups += 1;
            }
            prev = key;
            SessionLine {
                groups,
                heading: heading.into(),
                ..crate::avatar::line(item)
            }
        })
        .collect::<Vec<_>>();
    ModelRc::from(Rc::new(VecModel::from(items)))
}

const ORDERS: [&str; 4] = [
    "Đang chạy trước",
    "Tên A–Z",
    "Hoạt động gần nhất",
    "Tin mới nhất",
];
pub fn choices(app: &App) -> Vec<crate::ChipItem> {
    let opts = app.get_session_options();
    chips(app.get_sessions(), opts, now() / 60)
}
/// What the menu shows for this list.
pub fn menu(app: &App, menu: &crate::Menu) {
    let words = |list: &[&str]| -> ModelRc<slint::SharedString> {
        ModelRc::from(Rc::new(VecModel::from(
            list.iter().map(|s| (*s).into()).collect::<Vec<_>>(),
        )))
    };
    let now = app.get_session_options();
    menu.set_orders(words(&ORDERS));
    menu.set_order(now.order);
    menu.set_reversed(now.reverse);
    menu.set_extras(words(&["Chia nhóm", "Hàng thoáng", "Hàng gọn"]));
    menu.set_extra_on(ModelRc::from(Rc::new(VecModel::from(vec![
        now.sections,
        now.density == 0,
        now.density == 2,
    ]))));
    menu.set_looks(ModelRc::from(Rc::new(VecModel::from(vec![0, 1, 2]))));
    menu.set_groups(crate::chips::grouped(choices(app)));
    menu.set_look(now.layout);
}
pub fn menu_pick(app: &App, part: &str, value: i32) {
    let now = app.get_session_options();
    let (index, value) = match (part, value) {
        ("look", kind) => (0, kind),
        ("order", order) if order == now.order => (5, i32::from(!now.reverse)),
        ("order", order) => {
            app.invoke_set_view_option(5, 0);
            (4, order)
        }
        (_, 0) => (3, i32::from(!now.sections)),
        (_, 1) => (6, i32::from(now.density == 0)),
        (_, _) => (6, if now.density == 2 { 1 } else { 2 }),
    };
    app.invoke_set_view_option(index, value);
}

fn prefs(v: &serde_json::Value) -> ViewOptions {
    let get = |key: &str, max: i64, default: i64| {
        v[key]
            .as_i64()
            .filter(|n| (0..=max).contains(n))
            .unwrap_or(default) as i32
    };
    // Claude was once the fifth place to choose, next to Desktop and CLI.
    let owner = if v["source"] == 4 { 2 } else { 0 };
    ViewOptions {
        source: get("source", 3, 0),
        owner: get("owner", 2, owner),
        status: get("status", 6, 0),
        order: get("order", 3, 0),
        sections: v["sections"] != false,
        layout: get("layout", 2, 0),
        density: get("density", 2, 1),
        reverse: v["reverse"] == true,
    }
}
fn saved(v: &ViewOptions) -> serde_json::Value {
    serde_json::json!({"layout":v.layout,"source":v.source,"owner":v.owner,"status":v.status,"sections":v.sections,"order":v.order,"reverse":v.reverse,"density":v.density})
}
/// The options after a press in the list dialog; a negative index resets them.
/// `prefs` alone knows which values exist.
fn chosen(now: &ViewOptions, index: i32, value: i32) -> Option<ViewOptions> {
    if index < 0 {
        return Some(prefs(&serde_json::Value::Null));
    }
    let key = *[
        "layout", "source", "status", "sections", "order", "reverse", "density", "owner",
    ]
    .get(index as usize)?;
    let mut next = saved(now);
    next[key] = if matches!(key, "reverse" | "sections") {
        (value != 0).into()
    } else {
        value.into()
    };
    Some(prefs(&next))
}
pub fn bind_views(app: &App, path: std::path::PathBuf) {
    use slint::ComponentHandle;
    let initial = std::fs::read(&path)
        .ok()
        .and_then(|raw| serde_json::from_slice::<serde_json::Value>(&raw).ok())
        .unwrap_or_default();
    app.set_session_options(prefs(&initial["sessions"]));
    let weak = app.as_weak();
    app.on_pick_chip(move |key| {
        let Some(app) = weak.upgrade() else { return };
        let Some((index, value)) = key.split_once(':') else {
            return;
        };
        let (index, value): (i32, i32) = (index.parse().unwrap_or(0), value.parse().unwrap_or(0));
        let now = app.get_session_options();
        let chosen = match index {
            1 => now.source,
            2 => now.status,
            _ => now.owner,
        } == value;
        app.invoke_set_view_option(index, if chosen { 0 } else { value });
    });
    let weak = app.as_weak();
    app.on_set_view_option(move |index, value| {
        let Some(app) = weak.upgrade() else {
            return;
        };
        if index < 0 {
            app.set_query("".into());
        }
        let Some(o) = chosen(&app.get_session_options(), index, value) else {
            return;
        };
        app.set_session_options(o);
        app.set_sidebar_position(0.);
        let data = serde_json::json!({"sessions":saved(&app.get_session_options())});
        let tmp = path.with_extension("tmp");
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let ok = std::fs::write(&tmp, data.to_string())
            .and_then(|_| std::fs::rename(&tmp, &path))
            .is_ok();
        app.set_view_save_failed(!ok);
    });
}

/// Old notification/deep-link routes share the unified list.
pub fn view(name: &str) -> &str {
    if name == "agents" { "sessions" } else { name }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn claude_route_changes_survive_mobile_metrics_refresh() {
        let mut rows = [Session {
            id: "one".into(),
            kind: "Claude".into(),
            ..Default::default()
        }];
        for (route, expected) in [
            ("reconnecting", (false, true)),
            ("ready", (true, false)),
            ("readonly", (false, false)),
        ] {
            apply_activity(
                &mut rows,
                &serde_json::json!({"claude_control":{"one":route}}),
                |_, v, _| v,
            );
            apply_activity(
                &mut rows,
                &serde_json::json!({"active_ids":[]}),
                |_, v, _| v,
            );
            assert_eq!((rows[0].control, rows[0].reconnecting), expected);
        }
    }
    #[test]
    fn a_chat_with_work_left_behind_it_is_not_at_rest() {
        let row = Session {
            behind: true,
            ..Default::default()
        };
        assert!(status(&row, 1, 0) && !status(&row, 2, 0) && status(&row, 4, 0));
        assert_eq!(section(&row, 0, 0), 2);
        let mut rows = [
            Session {
                updated_epoch: 9,
                ..Default::default()
            },
            row,
        ];
        sort(&mut rows);
        assert!(rows[0].behind);
    }
    #[test]
    fn activity_snapshots_match_across_sources_and_stable_ties() {
        let apply_activity = |rows: &mut [Session], m: &serde_json::Value| {
            super::apply_activity(rows, m, |_, reported, _| reported)
        };
        let make = |id: &str, kind: &str| Session {
            id: id.into(),
            title: "Same".into(),
            kind: kind.into(),
            updated_epoch: 15,
            ..Default::default()
        };
        let mut rows = vec![make("d", "Desktop"), make("q", "Desktop")];
        merge_supplemental(
            &mut rows,
            [
                make("c", "CLI"),
                make("a", "Agent"),
                make("d", "CLI"),
                make("a", "Agent"),
            ],
        );
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].kind, "Desktop");
        let metrics = serde_json::json!({"active_ids":["a","c"],"active_since":{"a":33,"c":33},"compacting_ids":["a"],"pending_ids":["q"],"unread_ids":["d"],"failures":{"d":"Lỗi kết nối"}});
        apply_activity(&mut rows, &metrics);
        sort(&mut rows);
        let ids = |r: &[Session]| r.iter().map(|s| s.id.to_string()).collect::<Vec<_>>();
        assert_eq!(ids(&rows), ["q", "a", "c", "d"]);
        assert!(rows[1].compacting && rows[3].unread && !rows[3].failure.is_empty());
        rows.reverse();
        apply_activity(&mut rows, &serde_json::json!({"hours":1000}));
        sort(&mut rows);
        assert_eq!(ids(&rows), ["q", "a", "c", "d"]);
        apply_activity(
            &mut rows,
            &serde_json::json!({"active_ids":[],"failures":{},"pending_ids":[]}),
        );
        assert!(rows.iter().all(|r| !r.active
            && !r.compacting
            && !r.pending
            && r.since == 0
            && r.failure.is_empty()));
    }
    #[test]
    fn unified_sources_default_and_filters_apply_to_every_layout() {
        let rows: ModelRc<Session> = Rc::new(VecModel::from(
            ["Desktop", "CLI", "Agent", "Claude", "Claude CLI"]
                .into_iter()
                .map(|kind| Session {
                    id: kind.into(),
                    title: kind.into(),
                    kind: kind.into(),
                    ..Default::default()
                })
                .collect::<Vec<_>>(),
        ))
        .into();
        for layout in 0..=2 {
            let mut options = prefs(&serde_json::Value::Null);
            options.layout = layout;
            assert_eq!(
                filtered(rows.clone(), "".into(), options.clone(), 0).row_count(),
                5
            );
            for (owner, source, expected) in [
                (0, 1, vec!["Claude", "Desktop"]),
                (0, 2, vec!["CLI", "Claude CLI"]),
                (0, 3, vec!["Agent"]),
                (1, 0, vec!["Agent", "CLI", "Desktop"]),
                (2, 0, vec!["Claude", "Claude CLI"]),
                (1, 1, vec!["Desktop"]),
                (2, 1, vec!["Claude"]),
                (2, 3, vec![]),
            ] {
                options = chosen(&options, 1, source).unwrap();
                options = chosen(&options, 7, owner).unwrap();
                let result = filtered(rows.clone(), "".into(), options.clone(), 0);
                let mut kinds: Vec<_> = result.iter().map(|row| row.item.kind).collect();
                kinds.sort();
                assert_eq!(kinds, expected);
            }
        }
        // By time, neither what is unread nor what is at work comes first.
        let minute = 30_000_000;
        let at = |id: &str, ago: i32, unread: bool, active: bool| Session {
            id: id.into(),
            title: id.into(),
            kind: "Desktop".into(),
            updated_epoch: minute * 60 - ago,
            unread,
            active,
            ..Default::default()
        };
        let rows: ModelRc<Session> = Rc::new(VecModel::from(vec![
            at("unread", 300, true, false),
            at("busy", 200, false, true),
            at("read", 100, false, false),
        ]))
        .into();
        for (order, expected) in [
            (0, ["busy", "read", "unread"]),
            (1, ["busy", "read", "unread"]),
            (2, ["read", "busy", "unread"]),
            (3, ["read", "busy", "unread"]),
        ] {
            let mut by = prefs(&serde_json::Value::Null);
            by.order = order;
            let list = filtered(rows.clone(), "".into(), by, minute);
            let ids: Vec<_> = list.iter().map(|row| row.item.id).collect();
            assert_eq!(ids, expected, "order {order}");
            if order > 1 {
                assert_eq!(list.iter().map(|row| row.groups).max(), Some(1));
            }
        }
        let reversed = chosen(&prefs(&serde_json::Value::Null), 5, 1).unwrap();
        assert!(reversed.reverse && !chosen(&reversed, 5, 0).unwrap().reverse);
        assert!(!chosen(&reversed, -1, 0).unwrap().reverse);
        assert!(chosen(&reversed, 8, 0).is_none());
        let before = prefs(&serde_json::json!({"source":4}));
        assert_eq!((before.source, before.owner), (0, 2));
        let kept = prefs(&saved(&before));
        assert_eq!((kept.source, kept.owner), (0, 2));
        assert_eq!(view("agents"), "sessions");
        assert_eq!(view("sessions"), "sessions");
    }
}
