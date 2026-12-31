//! Every account of Codex and Claude in one list, arranged by the question a
//! person comes with: what can be used now, and when is the rest back.
use crate::{Account, App, ChipItem, Fleet, FleetBar, FleetLine, Menu};
use serde_json::{Value, json};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashSet},
    path::PathBuf,
    rc::Rc,
};

#[derive(Clone, Debug, Default, PartialEq)]
struct Entry {
    id: String,
    name: String,
    space: String,
    claude: bool,
    units: u8,
    short: Option<f64>,
    week: Option<f64>,
    resets: [Option<i64>; 2],
    auth: bool,
    current: bool,
}

const READY: i32 = 0;
const SOON: i32 = 1;
const WEEK: i32 = 2;
const SIGNED_OUT: i32 = 3;
const UNKNOWN: i32 = 4;

impl Entry {
    fn read(a: &Value, claude: bool, now: i64) -> Self {
        let reset = |i: usize| a["reset"][i].as_i64().filter(|at| *at > now);
        let quota = |i: usize| {
            a["quota"][i].as_f64().filter(|v| {
                (0.0..=100.0).contains(v)
                    && a["reset"][i].as_i64().is_none_or(|r| r <= 0 || r > now)
            })
        };
        let text = |key: &str| a[key].as_str().unwrap_or_default().trim().to_owned();
        let space = Some(text("workspace")).filter(|s| !s.is_empty());
        Self {
            id: text("id"),
            name: text("name"),
            space: space.unwrap_or_else(|| "Chưa rõ workspace".into()),
            claude,
            units: crate::pools::quota_units(a, claude),
            short: quota(0),
            week: quota(1),
            resets: [reset(0), reset(1)],
            auth: a["auth"] == true && a["auth_until"].as_i64().is_some_and(|t| t > now),
            current: a["current"] == true,
        }
    }
    fn key(&self) -> String {
        format!("{}{}", if self.claude { "claude:" } else { "" }, self.id)
    }
    /// What can be spent now, of five hours. A week holds seven of them.
    fn usable(&self) -> Option<f64> {
        let limit = self.week.map(|week| (week * 7.).min(100.));
        match (self.short, limit) {
            (Some(short), Some(limit)) => Some(short.min(limit)),
            (short, limit) => short.or(limit.filter(|_| !self.claude)),
        }
    }
    fn amount(&self, value: Option<f64>) -> Option<f64> {
        value.map(|v| v * f64::from(self.units.max(1)))
    }
    fn state(&self) -> i32 {
        let Some(usable) = self.usable().filter(|_| !self.auth) else {
            return if self.auth { SIGNED_OUT } else { UNKNOWN };
        };
        if usable >= 0.5 {
            READY
        } else if self.week.is_some_and(|week| week <= 0.) || self.short.is_some_and(|s| s >= 0.5) {
            WEEK
        } else {
            SOON
        }
    }
    /// When it can be used again.
    fn back(&self) -> Option<i64> {
        match self.state() {
            SOON => self.resets[0],
            WEEK => self.resets[1],
            _ => None,
        }
    }
}

const ORDERS: [&str; 5] = [
    "Dùng được trước",
    "Tuần còn nhiều nhất",
    "Về sớm nhất",
    "Email A–Z",
    "Workspace",
];

#[derive(Default)]
struct State {
    codex: Vec<Entry>,
    claude: Vec<Entry>,
    known: bool,
    order: usize,
    reversed: bool,
    compact: bool,
    kind: String,
    auth: bool,
    space: String,
    query: String,
    open: HashSet<String>,
    codex_notice: String,
    claude_notice: String,
    path: Option<PathBuf>,
}
thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn percent(value: Option<f64>) -> String {
    value.map_or("chưa rõ".into(), |v| format!("{v:.0}%"))
}

fn facts(e: &Entry, now: i64) -> String {
    let part = |name: &str, left: Option<f64>, reset: Option<i64>| {
        let when = reset
            .filter(|_| left != Some(100.))
            .map(|at| format!(", đầy lại {}", crate::when::brief(at, now)))
            .unwrap_or_default();
        format!("{name} còn {}{when}", percent(e.amount(left)))
    };
    format!(
        "{}\n{}",
        part("5 giờ", e.short, e.resets[0]),
        part("Tuần", e.week, e.resets[1])
    )
}

fn compare(a: &Entry, b: &Entry, order: usize, reversed: bool) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    // What is not known comes last whichever way the list runs.
    let by = |a: Option<f64>, b: Option<f64>, most_first: bool| match (a, b) {
        (Some(a), Some(b)) if most_first != reversed => b.total_cmp(&a),
        (Some(a), Some(b)) => a.total_cmp(&b),
        (a, b) => b.is_some().cmp(&a.is_some()),
    };
    let words = |a: &str, b: &str| {
        let order = a.to_lowercase().cmp(&b.to_lowercase());
        if reversed { order.reverse() } else { order }
    };
    let back = |e: &Entry| match e.state() {
        READY => Some(0.),
        _ => e.back().map(|at| at as f64),
    };
    match order {
        1 => by(a.amount(a.week), b.amount(b.week), true),
        2 => by(back(a), back(b), false),
        3 => Ordering::Equal,
        4 => words(&a.space, &b.space),
        _ => by(a.amount(a.usable()), b.amount(b.usable()), true),
    }
    .then_with(|| words(&a.name, &b.name))
    .then_with(|| a.key().cmp(&b.key()))
}

struct Layout {
    lines: Vec<FleetLine>,
    y: f32,
    now: i64,
}
impl Layout {
    fn push(&mut self, line: FleetLine, height: f32) {
        self.lines.push(FleetLine {
            y: self.y,
            height,
            ..line
        });
        self.y += height;
    }
    fn heading(&mut self, title: String) {
        let height = if self.y > 0. { 40. } else { 30. };
        let line = FleetLine {
            title: title.into(),
            ..FleetLine::default()
        };
        self.push(line, height);
    }
    fn account(&mut self, e: &Entry, state: &State) {
        let own = e.state();
        let open = state.open.contains(&e.key());
        let base = if state.compact || own != READY {
            46.
        } else {
            70.
        };
        let note = match own {
            READY => e.resets[0].filter(|_| e.short < Some(100.)),
            _ => e.back(),
        };
        let note = match (own, note) {
            (SIGNED_OUT, _) => "Đăng nhập lại".into(),
            (READY, Some(at)) => format!("đầy lại {}", crate::when::brief(at, self.now)),
            (_, Some(at)) => format!("về {}", crate::when::brief(at, self.now)),
            _ => String::new(),
        };
        let line = FleetLine {
            kind: 1,
            key: e.key().into(),
            title: e.name.as_str().into(),
            detail: format!("{} · tuần {}", e.space, percent(e.amount(e.week))).into(),
            note: note.into(),
            value: percent(e.amount(e.usable())).into(),
            level: (e.usable().unwrap_or(0.) / 100.) as f32,
            week: (e.week.unwrap_or(0.) / 100.) as f32,
            week_known: e.week.is_some(),
            claude: e.claude,
            state: own,
            current: e.current,
            open,
            facts: facts(e, self.now).into(),
            ..FleetLine::default()
        };
        self.push(line, base + if open { 94. } else { 0. });
    }
    fn fold(&mut self, key: &str, title: String, rows: &[&Entry], state: &State, forced: bool) {
        if rows.is_empty() {
            return;
        }
        let open = forced || state.open.contains(key);
        let claude = rows.iter().filter(|e| e.claude).count();
        let mut parts = vec![format!("{} tài khoản", rows.len())];
        if claude > 0 {
            parts.push(format!("{claude} của Claude"));
        }
        if key == "week"
            && let Some(first) = rows.iter().filter_map(|e| e.back()).min()
        {
            parts.push(format!("sớm nhất {}", crate::when::brief(first, self.now)));
        }
        let line = FleetLine {
            kind: 2,
            key: key.into(),
            title: title.into(),
            detail: parts.join(" · ").into(),
            open,
            ..FleetLine::default()
        };
        self.push(line, 60.);
        if open {
            for row in rows {
                self.account(row, state);
            }
        }
    }
}

fn lines(state: &State, now: i64) -> (Vec<FleetLine>, f32) {
    let needle = crate::session_list::plain(&state.query);
    let words: Vec<_> = needle.split_whitespace().collect();
    let mut rows: Vec<&Entry> = state
        .codex
        .iter()
        .chain(&state.claude)
        .filter(|e| {
            let text = crate::session_list::plain(&format!(
                "{} {} {}",
                e.name,
                e.space,
                if e.claude { "claude" } else { "codex" }
            ));
            (state.kind.is_empty() || (state.kind == "claude") == e.claude)
                && (!state.auth || e.auth)
                && (state.space.is_empty() || state.space == e.space)
                && words.iter().all(|word| text.contains(word))
        })
        .collect();
    rows.sort_by(|a, b| compare(a, b, state.order, state.reversed));
    let mut out = Layout {
        lines: Vec::new(),
        y: 0.,
        now,
    };
    if rows.is_empty() {
        if state.known {
            out.heading("Không có tài khoản phù hợp".into());
        }
        return (out.lines, out.y);
    }
    match state.order {
        0 => {
            let of = |wanted: i32| -> Vec<&Entry> {
                rows.iter()
                    .copied()
                    .filter(|e| e.state() == wanted)
                    .collect()
            };
            let ready = of(READY);
            if !ready.is_empty() {
                out.heading(format!("Dùng được ngay · {}", ready.len()));
                ready.iter().for_each(|e| out.account(e, state));
            }
            let forced = !words.is_empty() || state.auth || !state.space.is_empty();
            let mut hours: BTreeMap<i64, Vec<&Entry>> = BTreeMap::new();
            for e in of(SOON) {
                let hour = e.back().map_or(i64::MAX, |at| at - at.rem_euclid(3600));
                hours.entry(hour).or_default().push(e);
            }
            if !hours.is_empty() {
                out.heading("Sắp về".into());
            }
            for (hour, rows) in hours {
                let title = if hour == i64::MAX {
                    "Chưa rõ lúc nào về".into()
                } else {
                    format!(
                        "Về trong khoảng {} giờ",
                        crate::when::local(hour).format("%H")
                    )
                };
                out.fold(&format!("h{hour}"), title, &rows, state, forced);
            }
            let rest = [
                (WEEK, "week", "Hết hạn mức tuần"),
                (SIGNED_OUT, "auth", "Cần đăng nhập lại"),
                (UNKNOWN, "unknown", "Chưa có số liệu"),
            ];
            if rest.iter().any(|(wanted, ..)| !of(*wanted).is_empty()) {
                out.heading("Chưa dùng được".into());
            }
            for (wanted, key, title) in rest {
                out.fold(key, title.into(), &of(wanted), state, forced);
            }
        }
        order => {
            let mut last = None;
            for e in rows {
                if order == 4 && last != Some(&e.space) {
                    out.heading(e.space.clone());
                    last = Some(&e.space);
                }
                out.account(e, state);
            }
        }
    }
    (out.lines, out.y)
}

fn chips(state: &State) -> Vec<ChipItem> {
    let all = || state.codex.iter().chain(&state.claude);
    let chip = |key: String, label: &str, count: usize, chosen: bool, tone: i32| ChipItem {
        group: match key.as_str() {
            "auth" => "Trạng thái",
            "codex" | "claude" => "Trợ lý",
            _ => "Workspace",
        }
        .into(),
        key: key.into(),
        label: label.into(),
        count: count as i32,
        chosen,
        tone,
    };
    let mut out = Vec::new();
    let auth = all().filter(|e| e.auth).count();
    if auth > 0 || state.auth {
        out.push(chip("auth".into(), "Cần đăng nhập", auth, state.auth, 3));
    }
    if !state.codex.is_empty() && !state.claude.is_empty() || !state.kind.is_empty() {
        for (key, label, rows) in [
            ("codex", "Codex", &state.codex),
            ("claude", "Claude", &state.claude),
        ] {
            out.push(chip(key.into(), label, rows.len(), state.kind == key, 0));
        }
    }
    let mut spaces: BTreeMap<&str, usize> = BTreeMap::new();
    for e in all() {
        *spaces.entry(&e.space).or_default() += 1;
    }
    if spaces.len() > 1 || !state.space.is_empty() {
        let mut spaces: Vec<_> = spaces.into_iter().collect();
        spaces.sort_by_key(|(name, count)| (std::cmp::Reverse(*count), *name));
        for (name, count) in spaces {
            out.push(chip(
                format!("ws:{name}"),
                name,
                count,
                state.space == name,
                0,
            ));
        }
    }
    out
}

fn headline(state: &State, now: i64) -> (String, String) {
    let all: Vec<_> = state.codex.iter().chain(&state.claude).collect();
    if all.is_empty() {
        let text = if state.known {
            "Chưa có tài khoản"
        } else {
            "Tài khoản"
        };
        return (text.into(), String::new());
    }
    let count = |wanted: i32| all.iter().filter(|e| e.state() == wanted).count();
    let title = match count(READY) {
        0 => "Chưa tài khoản nào dùng được ngay".into(),
        n if n == all.len() => format!("Cả {n} tài khoản đều dùng được ngay"),
        n => format!("Dùng được ngay {n}/{} tài khoản", all.len()),
    };
    let first = all.iter().filter_map(|e| e.back()).min();
    let detail = match (count(SOON), first) {
        (0, Some(at)) => format!("Tài khoản về sớm nhất lúc {}", crate::when::brief(at, now)),
        (n, Some(at)) => format!(
            "{n} tài khoản sắp về, sớm nhất {}",
            crate::when::brief(at, now)
        ),
        _ => String::new(),
    };
    (title, detail)
}

fn put<T: Clone + PartialEq + 'static>(old: ModelRc<T>, new: Vec<T>) -> Option<ModelRc<T>> {
    // The same number of rows keeps its elements, so that they can move.
    if old.row_count() == new.len() && old.as_any().is::<VecModel<T>>() {
        for (i, row) in new.into_iter().enumerate() {
            if old.row_data(i).as_ref() != Some(&row) {
                old.set_row_data(i, row);
            }
        }
        return None;
    }
    Some(ModelRc::from(Rc::new(VecModel::from(new))))
}

fn render(ui: &App) {
    let now = crate::session_list::now() as i64;
    let screen = ui.global::<Fleet>();
    STATE.with_borrow(|state| {
        let (title, detail) = headline(state, now);
        screen.set_headline(title.into());
        screen.set_summary(detail.into());
        let notes = [&state.codex_notice, &state.claude_notice];
        let notes: Vec<_> = notes.into_iter().filter(|n| !n.is_empty()).collect();
        let notes: Vec<_> = notes.iter().map(|n| n.as_str()).collect();
        screen.set_notice(notes.join("\n").into());
        screen.set_ready(state.known);
        screen.set_compact(state.compact);
        let mut all: Vec<_> = state.codex.iter().chain(&state.claude).collect();
        all.sort_by(|a, b| {
            a.state()
                .cmp(&b.state())
                .then_with(|| compare(a, b, 0, false))
        });
        let bars = all.iter().map(|e| FleetBar {
            id: e.key().into(),
            level: (e.usable().unwrap_or(0.) / 100.) as f32,
            state: e.state(),
            claude: e.claude,
            chosen: state.open.contains(&e.key()),
        });
        if let Some(bars) = put(screen.get_bars(), bars.collect()) {
            screen.set_bars(bars);
        }
        if let Some(chips) = put(
            screen.get_chips(),
            chips(state).into_iter().filter(|c| c.chosen).collect(),
        ) {
            screen.set_chips(chips);
        }
        let (lines, height) = lines(state, now);
        if let Some(lines) = put(screen.get_lines(), lines) {
            screen.set_lines(lines);
        }
        screen.set_lines_height(height);
    });
}

/// Claude's accounts, or nothing where the computer has no Cockpit Tools.
pub fn publish_claude(ui: &App, reply: &Value) {
    let busy = reply["busy"] == true;
    ui.global::<Fleet>().set_switching(busy);
    STATE.with_borrow_mut(|state| {
        let said = reply["failure"].as_str().filter(|text| !text.is_empty());
        state.claude_notice = if busy {
            "Đang chuyển tài khoản, Claude Desktop sẽ mở lại…"
        } else {
            said.or(reply["error"].as_str()).unwrap_or_default()
        }
        .into();
        if let Some(items) = reply["accounts"].as_array() {
            let now = crate::session_list::now() as i64;
            state.claude = items.iter().map(|a| Entry::read(a, true, now)).collect();
            state.known |= !state.claude.is_empty();
        }
    });
    render(ui);
}

/// Ask for Claude's accounts when the screen opens, while it stays open, and
/// closely while Claude Desktop changes to another.
pub fn bind_claude(
    app: &App,
    fetch: impl Fn(&Value) -> Result<Value, String> + Send + Sync + 'static,
) -> slint::Timer {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    let fetch = Arc::new(fetch);
    let asking = Arc::new(AtomicBool::new(false));
    let ask = move |ui: slint::Weak<App>, body: Value| {
        // A change the person asked for never gives way to a refresh.
        if asking.swap(true, Ordering::AcqRel) && body["action"] != "claude_switch" {
            return;
        }
        let (fetch, asking) = (fetch.clone(), asking.clone());
        std::thread::spawn(move || {
            let mut failure = None;
            if body["action"] == "claude_switch" {
                failure = match fetch(&body) {
                    Ok(reply) => reply["error"].as_str().map(str::to_owned),
                    Err(error) => Some(error),
                };
            }
            let reply = fetch(&json!({"action":"claude_accounts"}));
            let _ = slint::invoke_from_event_loop(move || {
                asking.store(false, Ordering::Release);
                let Some(ui) = ui.upgrade() else { return };
                // A dropped connection says nothing about the accounts.
                if let Ok(reply) = reply {
                    publish_claude(&ui, &reply);
                }
                if let Some(failure) = failure {
                    STATE.with_borrow_mut(|state| state.claude_notice = failure);
                    render(&ui);
                }
            });
        });
    };
    let ask = Rc::new(ask);
    let weak = app.as_weak();
    let read = ask.clone();
    app.on_refresh_claude(move || read(weak.clone(), json!({"action":"claude_accounts"})));
    let weak = app.as_weak();
    let change = ask.clone();
    app.global::<Fleet>().on_switch(move |key| {
        let Some(id) = key.strip_prefix("claude:") else {
            return;
        };
        if let Some(ui) = weak.upgrade() {
            ui.global::<Fleet>().set_switching(true);
        }
        change(weak.clone(), json!({"action":"claude_switch","account":id}));
    });
    let weak = app.as_weak();
    let mut waited = 0;
    let timer = slint::Timer::default();
    timer.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_secs(3),
        move || {
            let Some(ui) = weak.upgrade() else { return };
            waited += 1;
            let shown = ui.window().is_visible() && ui.get_current_view() == "accounts";
            if ui.global::<Fleet>().get_switching() || (shown && waited >= 10) {
                waited = 0;
                ask(weak.clone(), json!({"action":"claude_accounts"}));
            }
        },
    );
    timer
}

pub fn publish(ui: &App, reply: &Value) {
    let Some(items) = reply["accounts"].as_array() else {
        return notice(ui, "Không đọc được tài khoản Codex");
    };
    let now = reply["now"]
        .as_i64()
        .unwrap_or_else(|| crate::session_list::now() as i64);
    STATE.with_borrow_mut(|state| {
        state.codex = items.iter().map(|a| Entry::read(a, false, now)).collect();
        state.known = true;
        state.codex_notice.clear();
    });
    render(ui);
}
/// Say why Codex's accounts are not there, or are old.
pub fn notice(ui: &App, text: &str) {
    STATE.with_borrow_mut(|state| state.codex_notice = text.into());
    render(ui);
}
/// Another computer: nothing of the last one's stays.
#[allow(dead_code)]
pub fn clear(ui: &App) {
    STATE.with_borrow_mut(|state| {
        state.codex.clear();
        state.claude.clear();
        state.open.clear();
        state.codex_notice.clear();
        state.claude_notice.clear();
        state.known = false;
    });
    render(ui);
}
#[allow(dead_code)]
pub fn empty() -> bool {
    STATE.with_borrow(|state| state.codex.is_empty())
}

fn save(state: &State) {
    let Some(path) = &state.path else { return };
    let value = json!({"sort":state.order,"reversed":state.reversed,"compact":state.compact,
        "kind":state.kind,"auth_only":state.auth,"workspace":state.space});
    let tmp = path.with_extension("tmp");
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if std::fs::write(&tmp, value.to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

pub fn choices() -> Vec<ChipItem> {
    STATE.with_borrow(chips)
}
/// What the menu shows for this list.
pub fn menu(menu: &Menu) {
    STATE.with_borrow(|state| {
        let words = |list: &[&str]| -> ModelRc<SharedString> {
            ModelRc::from(Rc::new(VecModel::from(
                list.iter()
                    .map(|s| SharedString::from(*s))
                    .collect::<Vec<_>>(),
            )))
        };
        menu.set_orders(words(&ORDERS));
        menu.set_order(state.order as i32);
        menu.set_reversed(state.reversed);
        menu.set_extras(words(&[]));
        menu.set_looks(ModelRc::from(Rc::new(VecModel::from(vec![0, 2]))));
        menu.set_look(if state.compact { 2 } else { 0 });
        menu.set_groups(crate::chips::grouped(chips(state)));
    });
}
pub fn menu_pick(ui: &App, part: &str, value: i32) {
    STATE.with_borrow_mut(|state| {
        match part {
            "look" => state.compact = value == 2,
            "order" if state.order == value as usize => state.reversed = !state.reversed,
            "order" => {
                state.order = (value as usize).min(ORDERS.len() - 1);
                state.reversed = false;
            }
            _ => {}
        }
        save(state);
    });
    render(ui);
}

pub fn bind(app: &App, path: PathBuf) {
    let v = std::fs::read(&path)
        .ok()
        .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
        .unwrap_or_default();
    STATE.with_borrow_mut(|state| {
        let text = |key: &str| v[key].as_str().unwrap_or_default().to_owned();
        *state = State {
            order: v["sort"]
                .as_u64()
                .filter(|n| (*n as usize) < ORDERS.len())
                .unwrap_or(0) as usize,
            reversed: v["reversed"] == true,
            compact: v["compact"] == true,
            kind: Some(text("kind"))
                .filter(|k| k == "codex" || k == "claude")
                .unwrap_or_default(),
            auth: v["auth_only"] == true,
            space: text("workspace"),
            path: Some(path),
            ..State::default()
        };
    });
    let screen = app.global::<Fleet>();
    let weak = app.as_weak();
    let change = move |act: &dyn Fn(&mut State)| {
        let Some(ui) = weak.upgrade() else { return };
        STATE.with_borrow_mut(|state| act(state));
        render(&ui);
    };
    let change = Rc::new(change);
    let go = change.clone();
    screen.on_search(move |text| go(&|state| state.query = text.to_string()));
    let go = change.clone();
    screen.on_pick(move |key| {
        go(&|state| {
            fn flip(at: &mut String, to: &str) {
                *at = if at == to { "" } else { to }.into();
            }
            match key.strip_prefix("ws:") {
                Some(space) => flip(&mut state.space, space),
                None if key == "auth" => state.auth = !state.auth,
                None => flip(&mut state.kind, &key),
            }
            save(state);
        })
    });
    let go = change.clone();
    screen.on_toggle(move |key| {
        go(&|state| {
            if !state.open.remove(key.as_str()) {
                // One account at a time; groups stay as they were left.
                let accounts: HashSet<_> = state
                    .codex
                    .iter()
                    .chain(&state.claude)
                    .map(Entry::key)
                    .collect();
                if accounts.contains(key.as_str()) {
                    state.open.retain(|open| !accounts.contains(open));
                }
                state.open.insert(key.to_string());
            }
        })
    });
    let weak = app.as_weak();
    screen.on_find(move |key| {
        let Some(ui) = weak.upgrade() else { return 0. };
        STATE.with_borrow_mut(|state| {
            let entry = |e: &&Entry| e.key() == key.as_str();
            let Some(found) = state.codex.iter().chain(&state.claude).find(entry).cloned() else {
                return;
            };
            let group = match found.state() {
                SOON => {
                    let hour = found.back().map_or(i64::MAX, |at| at - at.rem_euclid(3600));
                    format!("h{hour}")
                }
                WEEK => "week".into(),
                SIGNED_OUT => "auth".into(),
                _ => "unknown".into(),
            };
            let accounts: HashSet<_> = state
                .codex
                .iter()
                .chain(&state.claude)
                .map(Entry::key)
                .collect();
            state.open.retain(|open| !accounts.contains(open));
            state.open.extend([key.to_string(), group]);
            // Whatever hid it gives way.
            (state.query, state.kind, state.space) = Default::default();
            state.auth = false;
        });
        ui.global::<Fleet>().set_query("".into());
        render(&ui);
        let lines = ui.global::<Fleet>().get_lines();
        lines
            .iter()
            .find(|line| line.key == key)
            .map_or(0., |line| line.y)
    });
    let weak = app.as_weak();
    screen.on_refresh(move || {
        if let Some(ui) = weak.upgrade() {
            ui.invoke_refresh_accounts();
            ui.invoke_refresh_claude();
        }
    });
    let weak = app.as_weak();
    screen.on_requests(move |key| {
        let Some(ui) = weak.upgrade() else { return };
        let found = STATE.with_borrow(|state| {
            state
                .codex
                .iter()
                .find(|e| e.key() == key.as_str())
                .cloned()
        });
        if let Some(e) = found {
            ui.invoke_open_requests(Account {
                id: e.id.into(),
                name: e.name.into(),
                workspace: e.space.into(),
            });
        }
    });
    render(app);
}

thread_local! {
    /// What was loaded of the history, whatever is being looked for in it.
    static HISTORY: RefCell<(Vec<crate::RequestRow>, crate::sift::Sift)> = RefCell::default();
}
fn request_kept(ui: &App, sift: &crate::sift::Sift, row: &crate::RequestRow) -> bool {
    (!ui.get_request_only() || !row.ok)
        && sift.keeps(&[&row.chat, &row.detail, &row.code, &row.time])
}
/// Look further back while too little was found to fill the list.
fn seek_requests(ui: &App) {
    let further = HISTORY.with_borrow_mut(|(_, sift)| {
        sift.further(ui.get_request_rows().row_count(), ui.get_request_only())
    });
    if further && ui.get_request_error().is_empty() {
        ui.invoke_next_requests();
    }
}

pub fn bind_requests(
    app: &App,
    fetch: impl Fn(&Value) -> Result<Value, String> + Send + Sync + 'static,
) {
    use std::sync::Arc;
    use std::sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    };
    let fetch = Arc::new(fetch);
    let epoch = Arc::new(AtomicU64::new(0));
    let cursor = Arc::new(Mutex::new(None::<(i64, i64)>));
    let weak = app.as_weak();
    let generation = epoch.clone();
    let position = cursor.clone();
    app.on_open_requests(move |account| {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        generation.fetch_add(1, Ordering::AcqRel);
        *position.lock().unwrap() = None;
        // Opened anew it shows everything; asked again it keeps what is typed.
        if !ui.get_requests_open() {
            ui.set_request_query("".into());
            ui.set_request_only(false);
        }
        HISTORY.with_borrow_mut(|(rows, sift)| {
            rows.clear();
            sift.look_for(&ui.get_request_query());
        });
        ui.set_request_account(account);
        ui.set_request_rows(ModelRc::from(Rc::new(VecModel::from(Vec::<
            crate::RequestRow,
        >::new()))));
        ui.set_request_error("".into());
        ui.set_request_busy(false);
        ui.set_request_more(true);
        ui.set_requests_open(true);
        ui.invoke_next_requests();
    });
    let weak = app.as_weak();
    app.on_search_requests(move |query| {
        let Some(ui) = weak.upgrade() else { return };
        let rows = HISTORY.with_borrow_mut(|(rows, sift)| {
            sift.look_for(&query);
            rows.iter()
                .filter(|row| request_kept(&ui, sift, row))
                .cloned()
                .collect::<Vec<_>>()
        });
        ui.set_request_rows(ModelRc::from(Rc::new(VecModel::from(rows))));
        seek_requests(&ui);
    });
    let weak = app.as_weak();
    app.on_next_requests(move || {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        if !ui.get_requests_open() || ui.get_request_busy() || !ui.get_request_more() {
            return;
        }
        let id = ui.get_request_account().id.to_string();
        let reverse = ui.get_request_reverse();
        let mut body = json!({"action":"accounts","account":id,"reverse":reverse,"only":ui.get_request_only()});
        let before = *cursor.lock().unwrap();
        if let Some((stamp, k)) = before {
            body["before_stamp"] = stamp.into();
            body["before_id"] = k.into();
        }
        let ticket = epoch.load(Ordering::Acquire);
        ui.set_request_busy(true);
        ui.set_request_error("".into());
        let weak = weak.clone();
        let fetch = fetch.clone();
        let generation = epoch.clone();
        let next = cursor.clone();
        std::thread::spawn(move || {
            let result = fetch(&body).and_then(|reply| {
                let items = reply["requests"]
                    .as_array()
                    .ok_or("Không đọc được nhật ký")?;
                let mut previous = before;
                let mut rows = Vec::new();
                for r in items {
                    let key = (
                        r["stamp"].as_i64().ok_or("Thiếu thời gian")?,
                        r["rowid"].as_i64().ok_or("Thiếu mã yêu cầu")?,
                    );
                    if previous.is_some_and(|v| if reverse { v >= key } else { v <= key })
                        || r["account"].as_str().is_some_and(|v| v != id)
                    {
                        return Err("Trang yêu cầu không khớp".into());
                    }
                    previous = Some(key);
                    let t = r["time"].as_str().unwrap_or_default();
                    let time = t
                        .split_once(" · ")
                        .filter(|(d, _)| d.contains('/'))
                        .map_or_else(|| t.to_string(), |(d, h)| format!("{h} · {d}"));
                    rows.push(crate::RequestRow {
                        time: time.into(),
                        chat: r["chat"].as_str().unwrap_or("Chưa xác định phiên").into(),
                        detail: r["detail"].as_str().unwrap_or_default().into(),
                        code: r["code"].as_str().unwrap_or("—").into(),
                        ok: r["ok"] == true,
                    });
                }
                Ok((rows, previous))
            });
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = weak.upgrade() else {
                    return;
                };
                if !ui.get_requests_open()
                    || ui.get_request_account().id != id.as_str()
                    || generation.load(std::sync::atomic::Ordering::Acquire) != ticket
                {
                    return;
                }
                ui.set_request_busy(false);
                match result {
                    Ok((rows, position)) => {
                        *next.lock().unwrap() = position;
                        ui.set_request_more(rows.len() == 100);
                        let model = ui.get_request_rows();
                        HISTORY.with_borrow_mut(|(all, sift)| {
                            for row in rows {
                                if request_kept(&ui, sift, &row) {
                                    let _ = model.push_row(row.clone());
                                }
                                all.push(row);
                            }
                        });
                        seek_requests(&ui);
                    }
                    Err(_) => ui.set_request_error("Không tải được lịch sử yêu cầu".into()),
                }
            });
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    const NOW: i64 = 1_798_000_000;
    fn state() -> State {
        let codex = [
            json!({"id":"a","name":"an@x.vn","workspace":"Nhà","quota":[80,50],"reset":[NOW + 600,NOW + 9000]}),
            json!({"id":"b","name":"binh@x.vn","workspace":"Xưởng","quota":[0,50],"reset":[NOW + 600,NOW + 9000]}),
            json!({"id":"c","name":"chi@x.vn","workspace":"Xưởng","quota":[100,0],"reset":[NOW + 600,NOW + 90000]}),
            json!({"id":"d","name":"dung@x.vn","workspace":"Nhà","quota":[90,90],"auth":true,"auth_until":NOW + 60}),
            json!({"id":"e","name":"em@x.vn","quota":[null,null]}),
            json!({"id":"f","name":"giang@x.vn","workspace":"Nhà","quota":[100,2]}),
        ];
        let claude =
            [json!({"id":"a","name":"an@x.vn","workspace":"Pro","quota":[60,2],"current":true})];
        State {
            codex: codex.iter().map(|a| Entry::read(a, false, NOW)).collect(),
            claude: claude.iter().map(|a| Entry::read(a, true, NOW)).collect(),
            known: true,
            ..State::default()
        }
    }
    fn titles(state: &State) -> Vec<String> {
        lines(state, NOW)
            .0
            .iter()
            .map(|l| l.title.to_string())
            .collect()
    }
    #[test]
    fn weighted_amounts_sort_and_render_without_overfilling_bars() {
        let entry = |plan: &str, h: u32| {
            Entry::read(
                &json!({"id":"x","name":"x","plan":plan,"quota":[h,100]}),
                false,
                NOW,
            )
        };
        let pro = entry("Pro", 100);
        let big = entry("Pro 20x", 50);
        assert!(compare(&big, &pro, 0, false).is_lt());
        assert!(compare(&big, &pro, 1, false).is_lt());
        let detail = facts(&big, NOW);
        assert!(detail.contains("1000%") && detail.contains("2000%") && !detail.contains("Pro"));
        assert_eq!(big.usable(), Some(50.));
        assert_eq!(entry("Pro 5x", 0).state(), SOON);
    }

    #[test]
    fn accounts_stand_by_what_they_can_do_now() {
        let mut state = state();
        let states: Vec<_> = state.codex.iter().map(Entry::state).collect();
        assert_eq!(states, [READY, SOON, WEEK, SIGNED_OUT, UNKNOWN, READY]);
        // A nearly spent week holds the hours back, of either.
        assert_eq!(state.codex[5].usable(), Some(14.));
        assert_eq!(state.claude[0].usable(), Some(14.));
        let seen = titles(&state);
        assert_eq!(
            seen[..4],
            ["Dùng được ngay · 3", "an@x.vn", "an@x.vn", "giang@x.vn"]
        );
        assert_eq!(seen[4], "Sắp về");
        assert_eq!(
            seen[6..],
            [
                "Chưa dùng được",
                "Hết hạn mức tuần",
                "Cần đăng nhập lại",
                "Chưa có số liệu"
            ]
        );
        assert_eq!(headline(&state, NOW).0, "Dùng được ngay 3/7 tài khoản");
        // Looking for one opens the group it is in.
        state.query = "xưởng".into();
        assert!(titles(&state).contains(&"binh@x.vn".into()));
        state.query = "XUONG chi".into();
        assert_eq!(titles(&state).last().unwrap(), "chi@x.vn");
    }
    #[test]
    fn orders_turn_round_and_keep_the_unknown_last() {
        let mut state = state();
        state.order = 1;
        let first = titles(&state);
        assert_eq!(
            (first[0].as_str(), first[6].as_str()),
            ("dung@x.vn", "em@x.vn")
        );
        state.reversed = true;
        let first = titles(&state);
        assert_eq!(
            (first[0].as_str(), first[6].as_str()),
            ("chi@x.vn", "em@x.vn")
        );
        (state.order, state.reversed) = (4, false);
        assert_eq!(titles(&state)[0], "Chưa rõ workspace");
    }
    #[test]
    fn rows_never_overlap_and_the_open_one_is_taller() {
        let mut state = state();
        let (_, closed) = lines(&state, NOW);
        state.open.insert("claude:a".into());
        let (rows, open) = lines(&state, NOW);
        assert_eq!(open - closed, 94.);
        for pair in rows.windows(2) {
            assert_eq!(pair[0].y + pair[0].height, pair[1].y);
        }
        assert_eq!(rows.iter().filter(|row| row.open).count(), 1);
    }
    #[test]
    fn only_what_narrows_the_list_is_offered() {
        let mut state = state();
        let keys: Vec<_> = chips(&state).iter().map(|c| c.key.to_string()).collect();
        assert_eq!(keys[..3], ["auth", "codex", "claude"]);
        state.claude.clear();
        state.codex.truncate(1);
        assert!(chips(&state).is_empty());
    }
}
