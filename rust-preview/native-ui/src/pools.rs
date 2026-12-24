//! What is left for Codex and for Claude, said the same way wherever it shows.
use crate::Pool;
use serde_json::Value;
use slint::{ModelRc, SharedString, VecModel};
use std::rc::Rc;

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
