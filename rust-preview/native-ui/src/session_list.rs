use crate::{App, Session, SessionLine, ViewOptions};
use slint::{Model, ModelExt, ModelRc, VecModel};
use std::rc::Rc;
pub fn sort(rows: &mut [Session]) {
    // Only compare labels on equal time buckets. Equal labels still need
    // a stable key across the list, overview and cached/offline snapshots.
    rows.sort_by(|a, b| {
        let key = |s: &Session| (!s.pending, !s.active, std::cmp::Reverse(stamp(s)));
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
    for row in rows {
        let id = row.id.as_str();
        if let Some(ids) = &unread {
            row.unread = reconcile(id, ids.contains(id), &metrics["read_revisions"][id]);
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
    let trail = Rc::new(std::cell::RefCell::new(PeerTrail::default()));
    let opened = trail.clone();
    app.on_peer_opened(move |from, to| opened.borrow_mut().open(&from, &to));
    app.on_peer_back(move |current| trail.borrow_mut().back(&current).into());
    timer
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
fn filtered(
    rows: ModelRc<Session>,
    query: slint::SharedString,
    opts: ViewOptions,
    minute: i32,
) -> ModelRc<SessionLine> {
    let q = query.trim().to_lowercase();
    let mut list = tracked_rows(&rows)
        .filter(|r| {
            let kind = opts.source;
            let recent = stamp(r) > 0 && minute.saturating_sub(stamp(r) / 60) < 30;
            let matches = match opts.status {
                1 => r.active && !r.pending,
                2 => !r.active && !r.pending && !r.unread,
                3 => recent,
                4 => r.active || recent,
                5 => r.pending,
                6 => r.unread && !r.active && !r.pending,
                _ => true,
            };
            matches
                && (kind == 0
                    || kind == 4 && r.kind.starts_with("Claude")
                    || r.kind
                        .as_str()
                        .eq_ignore_ascii_case(["", "Desktop", "CLI", "Agent", ""][kind as usize]))
                && (q.is_empty()
                    || r.title.to_lowercase().contains(&q)
                    || r.task.to_lowercase().contains(&q)
                    || r.id.contains(&q))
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
    let group = |r: &Session| -> usize {
        match opts.grouping {
            1 => {
                if r.pending {
                    1
                } else if r.active {
                    2
                } else if r.unread {
                    3
                } else {
                    8
                }
            }
            2 if opts.order == 0 && !opts.reverse && r.pending => 1,
            2 if opts.order == 0 && !opts.reverse && r.active => 2,
            2 => match minute.saturating_sub(stamp(r) / 60) {
                ..=29 => 4,
                30..=1439 => 5,
                1440..=10079 => 6,
                _ => 7,
            },
            _ => 0,
        }
    };
    if opts.grouping != 0 {
        // Stable grouping keeps the user's sort direction inside each section.
        list.sort_by_key(group);
    }
    let mut prev = 0;
    let mut groups = 0;
    let labels = [
        "",
        "Cần phản hồi",
        "Đang chạy",
        "Chưa đọc",
        "30 phút qua",
        "24 giờ qua",
        "7 ngày qua",
        "Cũ hơn",
        "Đang nghỉ",
    ];
    let items = list
        .into_iter()
        .map(|item| {
            let key = group(&item);
            let heading = if key == prev { "" } else { labels[key] };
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

fn prefs(v: &serde_json::Value) -> ViewOptions {
    let get = |key: &str, max: i64, default: i64| {
        v[key]
            .as_i64()
            .filter(|n| (0..=max).contains(n))
            .unwrap_or(default) as i32
    };
    ViewOptions {
        source: get("source", 4, 0),
        status: get("status", 6, 0),
        order: get("order", 3, 0),
        grouping: get("grouping", 2, 0),
        layout: get("layout", 2, 0),
        density: get("density", 2, 1),
        reverse: v["reverse"] == true,
    }
}
fn saved(v: &ViewOptions) -> serde_json::Value {
    serde_json::json!({"layout":v.layout,"source":v.source,"status":v.status,"grouping":v.grouping,"order":v.order,"reverse":v.reverse,"density":v.density})
}
/// The options after a press in the list dialog; a negative index resets them.
/// `prefs` alone knows which values exist.
fn chosen(now: &ViewOptions, index: i32, value: i32) -> Option<ViewOptions> {
    if index < 0 {
        return Some(prefs(&serde_json::Value::Null));
    }
    let key = *[
        "layout", "source", "status", "grouping", "order", "reverse", "density",
    ]
    .get(index as usize)?;
    let mut next = saved(now);
    next[key] = if key == "reverse" {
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
            ["Desktop", "CLI", "Agent", "Claude"]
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
                4
            );
            for source in 1..=4 {
                options = chosen(&options, 1, source).unwrap();
                let result = filtered(rows.clone(), "".into(), options.clone(), 0);
                assert_eq!(result.row_count(), 1);
                assert_eq!(
                    result.row_data(0).unwrap().item.kind,
                    ["", "Desktop", "CLI", "Agent", "Claude"][source as usize]
                );
            }
        }
        let reversed = chosen(&prefs(&serde_json::Value::Null), 5, 1).unwrap();
        assert!(reversed.reverse && !chosen(&reversed, 5, 0).unwrap().reverse);
        assert!(!chosen(&reversed, -1, 0).unwrap().reverse);
        assert!(chosen(&reversed, 7, 0).is_none());
        assert_eq!(view("agents"), "sessions");
        assert_eq!(view("sessions"), "sessions");
    }
}
