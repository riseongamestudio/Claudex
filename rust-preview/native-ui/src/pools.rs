//! What is left for Codex and for Claude, said the same way wherever it shows.
use crate::Pool;
use serde_json::Value;
use slint::{ModelRc, SharedString, VecModel};
use std::rc::Rc;

// The provider reports a fraction of its own plan. Keep that fraction for
// progress bars, reset boundaries and routing. Only comparable amounts scale.
pub(crate) fn plan_units(plan: &str, claude: bool) -> u8 {
    let text = plan.trim().to_ascii_lowercase().replace(['×', '✕'], "x");
    let compact: String = text.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let name = compact.strip_prefix("default").unwrap_or(&compact);
    let name = if claude {
        name.strip_prefix("claude").unwrap_or(name)
    } else {
        name.strip_prefix("codex")
            .or_else(|| name.strip_prefix("chatgpt"))
            .unwrap_or(name)
    };
    match (claude, name) {
        (false, "5x" | "pro5x" | "prolite" | "pro100" | "pro1005x") => 5,
        (false, "20x" | "pro20x" | "pro200" | "pro20020x") => 20,
        (true, "5x" | "max" | "max5x" | "5xmax") => 5,
        // Older Cockpit records call the Ultra badge "Max 20x".
        (true, "10x" | "ultra" | "ultra10x" | "10xultra" | "max10x" | "max20x") => 10,
        _ => 1,
    }
}

pub(crate) fn quota_units(row: &Value, claude: bool) -> u8 {
    if let Some(n) = row["quota_units"].as_u64() {
        if matches!((claude, n), (_, 1 | 5) | (false, 20) | (true, 10)) {
            return n as u8;
        }
    }
    let plan = row["plan"]
        .as_str()
        .filter(|p| !p.trim().is_empty())
        .or_else(|| row["plan_type"].as_str())
        .unwrap_or_default();
    plan_units(plan, claude)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Balance {
    pub claude: bool,
    pub hours: Option<f64>,
    pub week: Option<f64>,
    pub speed: Option<f64>,
    pub auth: Option<u64>,
}

/// As a computer reports them; one without Claude's accounts has one row.
pub fn told(metrics: &Value) -> Vec<Balance> {
    let read = |row: &Value, claude| {
        let number = |key: &str| row[key].as_f64().filter(|n| n.is_finite() && *n >= 0.);
        Balance {
            claude,
            hours: number("reported_hours").or(number("hours")),
            week: number("week"),
            speed: number("speed"),
            auth: row["auth"].as_u64(),
        }
    };
    let mut rows = vec![read(metrics, false)];
    if metrics["claude"].is_object() {
        rows.push(read(&metrics["claude"], true));
    }
    rows
}

fn percent(value: Option<f64>) -> String {
    match value {
        None => "—".into(),
        Some(value) if value >= 100. || value.fract().abs() < 0.05 => format!("{value:.0}%"),
        Some(value) => format!("{value:.1}%"),
    }
}

fn span(hours: f64) -> String {
    let minutes = (hours * 60.).round() as i64;
    match (minutes / 60, minutes % 60 / 10 * 10) {
        (0, _) => format!("{} phút", minutes.max(1)),
        (hours, 0) => format!("{hours} giờ"),
        (hours, minutes) => format!("{hours} giờ {minutes} phút"),
    }
}

/// Five hours at the present pace are all there is to worry about: every
/// allowance is full again by then.
fn lasts(row: &Balance) -> Option<f64> {
    let speed = row.speed.filter(|speed| *speed >= 0.05)?;
    Some(row.hours? / speed).filter(|hours| *hours < 5.)
}

fn headline(rows: &[Balance]) -> String {
    let name = |row: &Balance| if row.claude { "Claude" } else { "Codex" };
    let known: Vec<_> = rows.iter().filter(|row| row.hours.is_some()).collect();
    if known.is_empty() {
        return "Chưa đọc được hạn mức".into();
    }
    let empty: Vec<_> = known.iter().filter(|row| row.hours < Some(0.5)).collect();
    if !empty.is_empty() {
        let names: Vec<_> = empty.iter().map(|row| name(row)).collect();
        return format!("{} đã hết lượt 5 giờ", names.join(" và "));
    }
    let first = known
        .iter()
        .filter_map(|row| Some((lasts(row)?, name(row))))
        .min_by(|a, b| a.0.total_cmp(&b.0));
    match first {
        Some((hours, name)) => format!("{name} còn đủ ~{}", span(hours)),
        None => "Dư dùng, chưa lo hết".into(),
    }
}

pub fn rows(balances: &[Balance]) -> (Vec<Pool>, SharedString) {
    let rows = balances
        .iter()
        .map(|row| Pool {
            name: if row.claude { "Claude" } else { "Codex" }.into(),
            claude: row.claude,
            short: percent(row.hours).into(),
            week: percent(row.week).into(),
            rate: percent(row.speed).into(),
            auth: row.auth.map_or("—".into(), |n| n.to_string()).into(),
            lasts: lasts(row)
                .map(|hours| format!("đủ ~{}", span(hours)))
                .unwrap_or_default()
                .into(),
        })
        .collect();
    (rows, headline(balances).into())
}

pub fn show(screen: crate::Pools, balances: &[Balance]) {
    let (rows, headline) = rows(balances);
    screen.set_headline(headline);
    screen.set_rows(ModelRc::from(Rc::new(VecModel::from(rows))));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn plans_use_their_own_capacity_and_never_use_the_workspace_name() {
        for (name, claude, units) in [
            ("Pro", false, 1),
            ("Pro", true, 1),
            ("codex-pro-5x", false, 5),
            ("ChatGPTProLite", false, 5),
            ("Pro 20×", false, 20),
            ("Pro 200", false, 20),
            ("Max", true, 5),
            ("default_claude_max_5x", true, 5),
            ("Ultra (10x)", true, 10),
            ("Claude Ultra", true, 10),
            ("10x", true, 10),
            ("20x", true, 1),
            ("Enterprise", false, 1),
            ("Ultra", false, 1),
            ("Pro 500", false, 1),
        ] {
            assert_eq!(plan_units(name, claude), units, "{name}");
        }
        assert_eq!(
            quota_units(&json!({"workspace":"Ultra","quota_units":20}), true),
            1
        );
        assert_eq!(
            quota_units(&json!({"workspace":"Pro 20x","quota_units":500}), false),
            1
        );
    }
    #[test]
    fn both_are_read_alike_and_the_tighter_one_is_named() {
        let told = told(
            &json!({"reported_hours":1445.2,"hours":10,"week":305,"speed":60.04,"auth":8,
            "claude":{"hours":90,"week":44.44,"speed":60,"auth":null}}),
        );
        let (rows, headline) = rows(&told);
        assert_eq!(headline, "Claude còn đủ ~1 giờ 30 phút");
        let seen =
            |row: &Pool| [&row.short, &row.week, &row.rate, &row.auth].map(|s| s.to_string());
        assert_eq!(seen(&rows[0]), ["1445%", "305%", "60%", "8"]);
        assert_eq!(seen(&rows[1]), ["90%", "44.4%", "60%", "—"]);
        assert_eq!(rows[0].lasts, "");
    }
    #[test]
    fn an_older_computer_tells_of_codex_alone() {
        assert_eq!(told(&json!({"hours":0,"speed":3})).len(), 1);
        assert_eq!(
            headline(&told(&json!({"hours":0,"speed":3}))),
            "Codex đã hết lượt 5 giờ"
        );
        assert_eq!(headline(&told(&json!({}))), "Chưa đọc được hạn mức");
    }
}
