//! Selected-thread context snapshot; never cumulative token billing.
use crate::App;
use serde_json::{Value, json};
use slint::ComponentHandle;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

fn values(value: &Value) -> Option<(u64, u64)> {
    Some((
        value["used"].as_u64()?,
        value["window"].as_u64().filter(|n| *n > 0)?,
    ))
}

fn count(value: u64) -> String {
    let digits = value.to_string();
    let mut result = String::new();
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            result.push('.');
        }
        result.push(ch);
    }
    result
}

pub fn publish(ui: &App, value: &Value) {
    if let Some((used, window)) = values(value) {
        ui.set_context_used(count(used).into());
        ui.set_context_limit(count(window).into());
        ui.set_context_ratio((used as f64 / window as f64).clamp(0., 1.) as f32);
    } else {
        clear(ui);
    }
}

pub fn clear(ui: &App) {
    ui.set_context_used("".into());
    ui.set_context_limit("".into());
    ui.set_context_ratio(-1.);
}

/// How the chat runs, as a chat that cannot be controlled from here shows it.
fn tell(ui: &App, facts: &Value) {
    let word = |key: &str| facts[key].as_str().unwrap_or_default();
    ui.set_seen_model(crate::display::model_label(word("model")).into());
    ui.set_seen_effort(crate::picker::title(word("effort")).into());
    ui.set_seen_access(word("access").into());
    ui.set_seen_goal(word("goal").into());
    let used = facts["used"].as_u64().filter(|used| *used > 0);
    ui.set_seen_used(used.map(count).unwrap_or_default().into());
}

fn matches_selection(current: (&str, i32), requested: (&str, i32), reply: &Value) -> bool {
    current == requested && reply["thread"].as_str() == Some(requested.0)
}

/// Keep the returned timer alive with the app. This independent read-only lane
/// also covers CLI/Agent rows that cannot use Desktop model/goal controls.
pub fn bind(
    ui: &App,
    call: impl Fn(&Value) -> Result<Value, String> + Send + Sync + 'static,
) -> slint::Timer {
    let rpc = Arc::new(call);
    let weak = ui.as_weak();
    let busy = Arc::new(AtomicBool::new(false));
    let mut selected = (String::new(), -1);
    let mut polled = None::<std::time::Instant>;
    let timer = slint::Timer::default();
    clear(ui);
    timer.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_millis(250),
        move || {
            let Some(ui) = weak.upgrade() else { return };
            let id = ui.get_selected_id().to_string();
            let generation = ui.get_picker_generation();
            if selected != (id.clone(), generation) {
                selected = (id.clone(), generation);
                polled = None;
                clear(&ui);
                tell(&ui, &Value::Null);
            }
            if id.is_empty()
                || ui.get_current_view() != "sessions"
                || (cfg!(target_os = "android") && !ui.get_chat_exposed() && !ui.get_context_open())
                || polled.is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(5))
                || busy.swap(true, Ordering::AcqRel)
            {
                return;
            }
            polled = Some(std::time::Instant::now());
            let request = rpc.clone();
            let weak = weak.clone();
            let busy = busy.clone();
            std::thread::spawn(move || {
                let reply = request(&json!({"action":"context","thread":id}));
                let _ = slint::invoke_from_event_loop(move || {
                    busy.store(false, Ordering::Release);
                    let Some(ui) = weak.upgrade() else { return };
                    let current = ui.get_selected_id();
                    if current != id || ui.get_picker_generation() != generation {
                        return;
                    }
                    match reply {
                        Ok(value)
                            if matches_selection(
                                (current.as_str(), ui.get_picker_generation()),
                                (&id, generation),
                                &value,
                            ) =>
                        {
                            publish(&ui, &value["context"]);
                            tell(&ui, &value["facts"]);
                        }
                        _ => clear(&ui),
                    }
                });
            });
        },
    );
    timer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_values_keep_zero_and_reject_unknown_or_cumulative_usage() {
        assert_eq!(
            values(&json!({"used":0,"window":475000})),
            Some((0, 475000))
        );
        for value in [
            Value::Null,
            json!({"used":1,"window":0}),
            json!({"used":-1,"window":100}),
            json!({"total_token_usage":100,"window":200}),
        ] {
            assert_eq!(values(&value), None);
        }
        assert_eq!(count(475000), "475.000");
        assert_eq!(count(0), "0");
    }

    #[test]
    fn context_reply_cannot_cross_thread_or_selection_generation() {
        let value = json!({"thread":"one","context":{"used":7,"window":10}});
        assert!(matches_selection(("one", 1), ("one", 1), &value));
        assert!(!matches_selection(("two", 1), ("one", 1), &value));
        assert!(!matches_selection(("one", 2), ("one", 1), &value));
        assert!(!matches_selection(("two", 2), ("two", 2), &value));
    }
}
