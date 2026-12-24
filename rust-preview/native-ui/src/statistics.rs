use crate::{App, UsageRow};
use serde_json::{Value, json};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::{
    path::PathBuf,
    rc::Rc,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

fn number(n: i64) -> String {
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
fn groups(rows: &[Value]) -> (Vec<UsageRow>, [i64; 3]) {
    let max = rows
        .iter()
        .filter_map(|r| r["count"].as_i64())
        .max()
        .unwrap_or(1)
        .max(1);
    let mut sums = [0; 3];
    let items = rows
        .iter()
        .map(|r| {
            let n = r["count"].as_i64().unwrap_or(0);
            let errors = r["failed"].as_i64().unwrap_or(0);
            let tokens = r["tokens"].as_i64().unwrap_or(0);
            sums[0] += n;
            sums[1] += errors;
            sums[2] += tokens;
            let label = r["label"].as_str().unwrap_or("—");
            let label = if label.len() == 10
                && label.as_bytes()[4] == b'-'
                && label.as_bytes()[7] == b'-'
                && label.is_ascii()
            {
                format!("{}/{}/{}", &label[8..], &label[5..7], &label[..4])
            } else {
                crate::display::model_label(label)
            };
            UsageRow {
                label: label.into(),
                count: number(n).into(),
                failed: number(errors).into(),
                tokens: number(tokens).into(),
                fraction: n as f32 / max as f32,
                failed_fraction: errors as f32 / max as f32,
            }
        })
        .collect();
    (items, sums)
}
fn show(ui: &App, value: &Value, days: i32) -> bool {
    let (Some(dates), Some(models)) = (value["days"].as_array(), value["models"].as_array()) else {
        return false;
    };
    let (daily, n) = groups(dates);
    let (by_model, m) = groups(models);
    if n != m {
        return false;
    }
    ui.set_daily_rows(ModelRc::from(Rc::new(VecModel::from(daily))));
    ui.set_model_rows(ModelRc::from(Rc::new(VecModel::from(by_model))));
    ui.set_usage_count(number(n[0]).into());
    ui.set_usage_errors(number(n[1]).into());
    ui.set_usage_tokens(number(n[2]).into());
    ui.set_loaded_days(days);
    ui.set_usage_error(false);
    true
}
pub fn bind(
    ui: &App,
    path: PathBuf,
    read: impl Fn(&Value) -> Result<Value, String> + Send + Sync + 'static,
) {
    if let Ok(raw) = std::fs::read(&path)
        && let Ok(v) = serde_json::from_slice::<Value>(&raw)
    {
        if let Some(d) = v["days"].as_i64().filter(|d| matches!(d, 1 | 7 | 30)) {
            ui.set_usage_days(d as i32);
        }
        ui.set_by_model(v["models"] == true);
    }
    let weak = ui.as_weak();
    ui.on_usage_view(move |days, models| {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        if !matches!(days, 1 | 7 | 30) {
            return;
        }
        ui.set_by_model(models);
        ui.set_usage_days(days);
        if let Some(folder) = path.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        let tmp = path.with_extension("tmp");
        if std::fs::write(&tmp, json!({"days":days,"models":models}).to_string()).is_ok() {
            let _ = std::fs::rename(tmp, &path);
        }
        ui.invoke_refresh_usage(false);
    });
    type Cache = std::collections::HashMap<i32, (Instant, Value)>;
    let cache = Arc::new(Mutex::new(Cache::new()));
    let state = Arc::new(Mutex::new((0u64, std::collections::HashSet::new())));
    let read = Arc::new(read);
    let weak = ui.as_weak();
    ui.on_refresh_usage(move |reset| {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        let days = ui.get_usage_days();
        let mut st = state.lock().unwrap();
        if reset {
            st.0 += 1;
            st.1.clear();
            cache.lock().unwrap().clear();
            ui.set_loaded_days(0);
            ui.set_daily_rows(ModelRc::default());
            ui.set_model_rows(ModelRc::default());
        }
        if let Some((at, v)) = cache.lock().unwrap().get(&days) {
            if ui.get_loaded_days() != days {
                show(&ui, v, days);
            }
            if ui.get_loaded_days() == days && at.elapsed() < Duration::from_secs(60) {
                ui.set_usage_error(false);
                ui.set_usage_busy(false);
                return;
            }
        }
        ui.set_usage_busy(true);
        ui.set_usage_error(false);
        if !st.1.insert(days) {
            return;
        }
        let generation = st.0;
        drop(st);
        let state = state.clone();
        let cache = cache.clone();
        let read = read.clone();
        let weak = weak.clone();
        std::thread::spawn(move || {
            let value = read(&json!({"action":"overview","page":"statistics","days":days}))
                .ok()
                .filter(|v| {
                    v["days"].is_array()
                        && v["models"].is_array()
                        && !v["warnings"].as_array().is_some_and(|warnings| {
                            !warnings.is_empty() && v["days"].as_array().unwrap().is_empty()
                        })
                })
                .map(|mut v| json!({"days":v["days"].take(),"models":v["models"].take()}));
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
                let selected = ui.get_usage_days() == days;
                if selected {
                    ui.set_usage_busy(false);
                }
                if let Some(value) = value
                    && (!selected || show(&ui, &value, days))
                {
                    cache.lock().unwrap().insert(days, (Instant::now(), value));
                } else if selected {
                    ui.set_usage_error(true);
                }
            });
        });
    });
}
