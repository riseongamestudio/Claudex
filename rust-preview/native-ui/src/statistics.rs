//! The statistics screen: one set of numbers, cut by whatever is pressed.
use crate::{App, Usage, UsageBar, UsageModel};
use serde_json::{Value, json};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::{
    cell::RefCell,
    collections::HashMap,
    path::PathBuf,
    rc::Rc,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

fn dotted(n: i64) -> String {
    let text = n.to_string();
    let mut out = String::new();
    for (i, ch) in text.chars().enumerate() {
        if i > 0 && (text.len() - i) % 3 == 0 {
            out.push('.');
        }
        out.push(ch);
    }
    out
}
fn number(n: i64) -> String {
    let scaled = |by: f64, unit: &str| {
        let value = n as f64 / by;
        let digits = usize::from(value < 100.);
        format!("{value:.digits$} {unit}").replace('.', ",")
    };
    match n {
        1_000_000_000.. => scaled(1e9, "tỷ"),
        1_000_000.. => scaled(1e6, "triệu"),
        _ => dotted(n),
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Cell {
    bucket: String,
    claude: bool,
    model: String,
    /// Requests, words written, failures.
    counts: [i64; 3],
}
impl Cell {
    fn key(&self) -> String {
        format!(
            "{}:{}",
            if self.claude { "claude" } else { "codex" },
            self.model
        )
    }
}

/// What the screen shows and what is pressed on it.
#[derive(Default)]
struct Board {
    axis: Vec<String>,
    cells: Vec<Cell>,
    metric: usize,
    bar: String,
    model: String,
    alarm: String,
}

// A new peer owns every series and selection. Keep the user's choice
// of metric, taking only one borrow for the entire replacement.
fn reset_for_peer(board: &RefCell<Board>) {
    let mut current = board.borrow_mut();
    *current = Board {
        metric: current.metric,
        ..Board::default()
    };
}

fn cells(value: &Value) -> Option<(Vec<String>, Vec<Cell>)> {
    let text = |v: &Value| v.as_str().map(str::to_owned);
    let axis = value["axis"].as_array()?.iter().filter_map(text).collect();
    let cells = value["cells"].as_array()?.iter().filter_map(|row| {
        let count = |i: usize| row[i].as_i64().unwrap_or(0).max(0);
        Some(Cell {
            bucket: text(&row[0])?,
            claude: row[1] == "claude",
            model: text(&row[2])?,
            counts: [count(3), count(5), count(4)],
        })
    });
    Some((axis, cells.collect()))
}

const UNITS: [&str; 3] = ["yêu cầu", "token", "lỗi"];

/// The words for a moment on the axis: short below its bar, long when chosen.
fn moment(bucket: &str) -> (String, String) {
    use chrono::Datelike;
    let day = bucket.get(..10).unwrap_or(bucket);
    let Ok(date) = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d") else {
        return (bucket.into(), bucket.into());
    };
    let name = crate::when::weekday(date.weekday());
    match bucket.get(11..) {
        Some(hour) => (format!("{hour}h"), format!("{hour} giờ, {name}")),
        None => (name.into(), format!("{name} {}", date.format("%d/%m"))),
    }
}

fn total<'a>(rows: impl Iterator<Item = &'a Cell>) -> [i64; 3] {
    rows.fold([0; 3], |sum, row| {
        [0, 1, 2].map(|i: usize| sum[i] + row.counts[i])
    })
}

/// The model that fails far more often than all the others do.
fn alarm(cells: &[Cell]) -> Option<(String, String, String)> {
    let all = total(cells.iter());
    let mut models: HashMap<String, (bool, &str, [i64; 3])> = HashMap::new();
    for cell in cells {
        let row = models
            .entry(cell.key())
            .or_insert((cell.claude, &cell.model, [0; 3]));
        row.2 = [0, 1, 2].map(|i: usize| row.2[i] + cell.counts[i]);
    }
    let rate = |[asked, _, failed]: [i64; 3]| failed as f64 / asked.max(1) as f64;
    let (key, (_, name, own)) = models
        .into_iter()
        .filter(|(_, (_, _, own))| {
            let others = [0, 1, 2].map(|i: usize| all[i] - own[i]);
            own[2] >= 10 && rate(*own) >= 0.05 && others[0] > 0 && rate(*own) >= 3. * rate(others)
        })
        .max_by(|a, b| (a.1.2[2], &a.0).cmp(&(b.1.2[2], &b.0)))?;
    Some((
        key,
        format!("{} lỗi nhiều bất thường", crate::display::model_label(name)),
        format!(
            "{} trong {} yêu cầu không xong ({:.0}%). Chạm để xem lúc nào.",
            dotted(own[2]),
            dotted(own[0]),
            rate(own) * 100.
        ),
    ))
}

fn replace<T: Clone + PartialEq + 'static>(old: ModelRc<T>, new: Vec<T>) -> Option<ModelRc<T>> {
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

fn render(screen: &Usage, board: &mut Board) {
    let hourly = board.axis.first().is_some_and(|b| b.len() > 10);
    let metric = board.metric;
    if !board.axis.contains(&board.bar) {
        board.bar.clear();
    }
    if !board.cells.iter().any(|cell| cell.key() == board.model) {
        board.model.clear();
    }
    let of_model = |cell: &&Cell| board.model.is_empty() || cell.key() == board.model;
    let of_bar = |cell: &&Cell| board.bar.is_empty() || cell.bucket == board.bar;

    let mut sums: HashMap<&str, [i64; 2]> = HashMap::new();
    for cell in board.cells.iter().filter(of_model) {
        sums.entry(&cell.bucket).or_default()[usize::from(cell.claude)] += cell.counts[metric];
    }
    let highest = sums.values().map(|s| s[0] + s[1]).max().unwrap_or(0).max(1) as f32;
    let every = match board.axis.len() {
        0..=8 => 1,
        9..=26 => 6,
        _ => 7,
    };
    let count = board.axis.len();
    let bars = board.axis.iter().enumerate().map(|(i, bucket)| {
        let [codex, claude] = sums.get(bucket.as_str()).copied().unwrap_or_default();
        let (short, long) = moment(bucket);
        let chosen = *bucket == board.bar;
        // Counted from the end, which is now.
        let named = chosen || (count - 1 - i) % every == 0 && i > 0 || every == 1;
        UsageBar {
            key: bucket.into(),
            label: match (named, every) {
                (false, _) => String::new(),
                (true, 7) => long.split(' ').next_back().unwrap_or_default().into(),
                (true, _) => short,
            }
            .into(),
            codex: codex as f32 / highest,
            claude: claude as f32 / highest,
            chosen,
            faded: !board.bar.is_empty() && !chosen,
            spoken: format!("{long}: Codex {}, Claude {}", dotted(codex), dotted(claude)).into(),
        }
    });
    if let Some(bars) = replace(screen.get_bars(), bars.collect()) {
        screen.set_bars(bars);
    }

    let shown = |claude| {
        let rows = board.cells.iter().filter(of_model).filter(of_bar);
        number(total(rows.filter(|cell| cell.claude == claude))[metric])
    };
    screen.set_codex_total(shown(false).into());
    screen.set_claude_total(shown(true).into());
    let whole = total(board.cells.iter().filter(of_model).filter(of_bar));
    screen.set_totals(ModelRc::from(Rc::new(VecModel::from(
        whole.map(|n| SharedString::from(number(n))).to_vec(),
    ))));

    let mut models: HashMap<String, (bool, &str, [i64; 3])> = HashMap::new();
    for cell in board.cells.iter().filter(of_bar) {
        let row = models
            .entry(cell.key())
            .or_insert((cell.claude, &cell.model, [0; 3]));
        row.2 = [0, 1, 2].map(|i: usize| row.2[i] + cell.counts[i]);
    }
    let mut models: Vec<_> = models.into_iter().collect();
    models.sort_by(|(a, x), (b, y)| {
        (y.2[metric], y.2[0])
            .cmp(&(x.2[metric], x.2[0]))
            .then_with(|| a.cmp(b))
    });
    let most = models.first().map_or(1, |row| row.1.2[metric]).max(1) as f32;
    let picked = models.iter().find(|row| row.0 == board.model);
    let picked = picked.map(|row| crate::display::model_label(row.1.1));
    let rows = models.into_iter().map(|(key, (claude, name, counts))| {
        let told = |i: usize| format!("{} {}", number(counts[i]), UNITS[i]);
        UsageModel {
            name: crate::display::model_label(name).into(),
            claude,
            value: number(counts[metric]).into(),
            detail: [0, 1]
                .into_iter()
                .filter(|i| *i != metric)
                .map(told)
                .collect::<Vec<_>>()
                .join(" · ")
                .into(),
            failed: if metric != 2 && counts[2] > 0 {
                told(2)
            } else {
                String::new()
            }
            .into(),
            fraction: counts[metric] as f32 / most,
            chosen: key == board.model,
            faded: !board.model.is_empty() && key != board.model,
            key: key.into(),
        }
    });
    if let Some(rows) = replace(screen.get_models(), rows.collect()) {
        screen.set_models(rows);
    }
    let long = moment(&board.bar).1;
    screen.set_caption(
        match (&picked, board.bar.is_empty()) {
            (Some(name), true) => name.clone(),
            (Some(name), false) => format!("{name} · {long}"),
            (None, false) => long.clone(),
            (None, true) if hourly => "Theo giờ".into(),
            (None, true) => "Theo ngày".into(),
        }
        .into(),
    );
    screen.set_models_title(
        if board.bar.is_empty() {
            "Theo model, chạm để xem riêng".into()
        } else {
            format!("Model dùng lúc {long}")
        }
        .into(),
    );
    let found = alarm(&board.cells).filter(|found| found.0 != board.model);
    let (key, title, detail) = found.unwrap_or_default();
    board.alarm = key;
    screen.set_alarm(title.into());
    screen.set_alarm_detail(detail.into());
}

thread_local! {
    static SHOWN: RefCell<Option<Rc<RefCell<Board>>>> = const { RefCell::new(None) };
}
/// Show an answer without asking for one, for the picture review.
#[allow(dead_code)]
pub fn preview(ui: &App, value: &Value) {
    if let Some(board) = SHOWN.with(|shown| shown.borrow().clone()) {
        show(ui, &board, value);
    }
}

fn show(ui: &App, board: &RefCell<Board>, value: &Value) -> bool {
    let Some((axis, cells)) = cells(value) else {
        return false;
    };
    let screen = ui.global::<Usage>();
    {
        let mut board = board.borrow_mut();
        (board.axis, board.cells) = (axis, cells);
        render(&screen, &mut board);
    }
    screen.set_reading(
        value["reading"]
            .as_u64()
            .map(|part| format!("Đang đọc lịch sử Claude lần đầu… {part}%"))
            .unwrap_or_default()
            .into(),
    );
    screen.set_ready(true);
    screen.set_failed(false);
    true
}

pub fn bind(
    ui: &App,
    path: PathBuf,
    read: impl Fn(&Value) -> Result<Value, String> + Send + Sync + 'static,
) {
    let board = Rc::new(RefCell::new(Board::default()));
    let screen = ui.global::<Usage>();
    if let Ok(raw) = std::fs::read(&path)
        && let Ok(v) = serde_json::from_slice::<Value>(&raw)
    {
        if let Some(d) = v["days"].as_i64().filter(|d| matches!(d, 1 | 7 | 30)) {
            screen.set_days(d as i32);
        }
        let metric = v["metric"].as_i64().filter(|m| (0..3).contains(m));
        screen.set_metric(metric.unwrap_or(0) as i32);
        board.borrow_mut().metric = metric.unwrap_or(0) as usize;
    }
    let weak = ui.as_weak();
    let save = move |ui: &App| {
        let screen = ui.global::<Usage>();
        if let Some(folder) = path.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        let tmp = path.with_extension("tmp");
        let kept = json!({"days":screen.get_days(),"metric":screen.get_metric()});
        if std::fs::write(&tmp, kept.to_string()).is_ok() {
            let _ = std::fs::rename(tmp, &path);
        }
    };
    let save = Rc::new(save);
    let (ui_, keep) = (weak.clone(), save.clone());
    screen.on_set_days(move |days| {
        let Some(ui) = ui_.upgrade().filter(|_| matches!(days, 1 | 7 | 30)) else {
            return;
        };
        let screen = ui.global::<Usage>();
        if screen.get_days() != days {
            screen.set_days(days);
            screen.set_ready(false);
            keep(&ui);
        }
        ui.invoke_refresh_usage(false);
    });
    // Every press changes one thing about the same numbers.
    let press = {
        let (weak, board) = (weak.clone(), board.clone());
        move |change: &dyn Fn(&mut Board)| {
            let Some(ui) = weak.upgrade() else { return };
            let mut board = board.borrow_mut();
            change(&mut board);
            let screen = ui.global::<Usage>();
            screen.set_metric(board.metric as i32);
            render(&screen, &mut board);
        }
    };
    let (go, ui_) = (press.clone(), weak.clone());
    screen.on_set_metric(move |metric| {
        go(&|board| board.metric = metric.clamp(0, 2) as usize);
        if let Some(ui) = ui_.upgrade() {
            save(&ui);
        }
    });
    fn toggle(at: &mut String, key: &str) {
        *at = if at == key { "" } else { key }.into();
    }
    let go = press.clone();
    screen.on_pick_bar(move |key| go(&|board| toggle(&mut board.bar, &key)));
    let go = press.clone();
    screen.on_pick_model(move |key| go(&|board| toggle(&mut board.model, &key)));
    screen.on_pick_alarm(move || {
        press(&|board| {
            board.model = board.alarm.clone();
            board.bar.clear();
            board.metric = 2;
        })
    });
    let ui_ = weak.clone();
    screen.on_retry(move || {
        if let Some(ui) = ui_.upgrade() {
            ui.invoke_refresh_usage(false);
        }
    });

    type Cache = HashMap<i32, (Instant, Value)>;
    let cache = Arc::new(Mutex::new(Cache::new()));
    let state = Arc::new(Mutex::new((0u64, std::collections::HashSet::new())));
    let read = Arc::new(read);
    SHOWN.with(|shown| *shown.borrow_mut() = Some(board.clone()));
    ui.on_refresh_usage(move |reset| {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        let screen = ui.global::<Usage>();
        let days = screen.get_days();
        let mut st = state.lock().unwrap();
        if reset {
            st.0 += 1;
            st.1.clear();
            cache.lock().unwrap().clear();
            screen.set_ready(false);
            reset_for_peer(&board);
        }
        if let Some((at, v)) = cache.lock().unwrap().get(&days) {
            if !screen.get_ready() {
                show(&ui, &board, v);
            }
            // Claude's histories are read once, over minutes; follow that closely.
            let keep = if v["reading"].is_null() { 60 } else { 3 };
            if screen.get_ready() && at.elapsed() < Duration::from_secs(keep) {
                screen.set_failed(false);
                screen.set_busy(false);
                return;
            }
        }
        screen.set_busy(true);
        screen.set_failed(false);
        if !st.1.insert(days) {
            return;
        }
        let generation = st.0;
        drop(st);
        let (state, cache, read, weak) = (state.clone(), cache.clone(), read.clone(), weak.clone());
        std::thread::spawn(move || {
            let value = read(&json!({"action":"overview","page":"statistics","days":days}))
                .ok()
                .filter(|v| cells(v).is_some());
            let _ = slint::invoke_from_event_loop(move || {
                let mut st = state.lock().unwrap();
                if st.0 != generation {
                    return;
                }
                st.1.remove(&days);
                drop(st);
                let Some(ui) = weak.upgrade() else {
                    return;
                };
                let screen = ui.global::<Usage>();
                let selected = screen.get_days() == days;
                if selected {
                    screen.set_busy(false);
                }
                let Some(board) = SHOWN.with(|shown| shown.borrow().clone()) else {
                    return;
                };
                match value {
                    Some(value) if !selected || show(&ui, &board, &value) => {
                        let reading = !value["reading"].is_null();
                        cache.lock().unwrap().insert(days, (Instant::now(), value));
                        if reading && selected && ui.get_current_view() == "stats" {
                            slint::Timer::single_shot(Duration::from_secs(4), move || {
                                if let Some(ui) = weak.upgrade()
                                    && ui.get_current_view() == "stats"
                                {
                                    ui.invoke_refresh_usage(false);
                                }
                            });
                        }
                    }
                    _ if selected => screen.set_failed(true),
                    _ => {}
                }
            });
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    fn value() -> Value {
        json!({"axis":["2026-12-22","2026-12-23"],"cells":[
            ["2026-12-22","codex","gpt-5.6-sol",100,1,2_500_000],
            ["2026-12-23","codex","gpt-5.6-sol",300,3,10],
            ["2026-12-23","claude","claude-opus-5-6",50,25,900]]})
    }
    #[test]
    fn pairing_clears_the_old_board_and_keeps_only_the_selected_metric() {
        let (axis, cells) = cells(&value()).unwrap();
        let board = RefCell::new(Board {
            axis,
            cells,
            metric: 2,
            bar: "2026-12-23".into(),
            model: "codex:gpt-5.6-sol".into(),
            alarm: "claude:claude-opus-5-6".into(),
        });
        for _ in 0..2 {
            reset_for_peer(&board);
            let current = board.borrow();
            assert_eq!(current.metric, 2);
            assert!(current.axis.is_empty() && current.cells.is_empty());
            assert!(current.bar.is_empty() && current.model.is_empty() && current.alarm.is_empty());
        }
    }
    #[test]
    fn numbers_stay_short() {
        assert_eq!(number(1234567), "1,2 triệu");
        assert_eq!(number(999_999), "999.999");
        assert_eq!(number(123_456_789_000), "123 tỷ");
    }
    #[test]
    fn a_model_that_keeps_failing_is_named_and_the_rest_are_not() {
        let (_, mut rows) = cells(&value()).unwrap();
        let (key, title, _) = alarm(&rows).unwrap();
        assert_eq!(key, "claude:claude-opus-5-6");
        assert!(title.starts_with("Opus 5.6"), "{title}");
        rows[2].counts[2] = 1;
        assert!(alarm(&rows).is_none());
        // Alone, there is nothing to compare it with.
        assert!(alarm(&cells(&value()).unwrap().1[2..]).is_none());
    }
    #[test]
    fn moments_are_named_short_and_long() {
        assert_eq!(moment("2026-12-24"), ("T5".into(), "T5 24/12".into()));
        assert_eq!(moment("2026-12-24 08"), ("08h".into(), "08 giờ, T5".into()));
    }
    #[test]
    fn an_older_computer_s_answer_is_refused() {
        assert!(cells(&json!({"days":[],"models":[]})).is_none());
    }
}
