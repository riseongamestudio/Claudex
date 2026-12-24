//! Clock times on this device, the short way people say them.
use chrono::{Datelike, Local, TimeZone};

pub fn local(at: i64) -> chrono::DateTime<Local> {
    Local
        .timestamp_opt(at, 0)
        .earliest()
        .unwrap_or_else(|| chrono::DateTime::from(std::time::UNIX_EPOCH))
}

pub fn weekday(day: chrono::Weekday) -> &'static str {
    ["T2", "T3", "T4", "T5", "T6", "T7", "CN"][day.num_days_from_monday() as usize]
}

/// `14:20` today, `T6 14:20` this week, `26/12` further away.
pub fn brief(at: i64, now: i64) -> String {
    let (at, now) = (local(at), local(now));
    match (at.date_naive() - now.date_naive()).num_days() {
        0 => at.format("%H:%M").to_string(),
        1..=6 => format!("{} {}", weekday(at.weekday()), at.format("%H:%M")),
        _ => at.format("%d/%m").to_string(),
    }
}

/// How many midnights lie between a moment and now.
pub fn days_ago(at: i64, now: i64) -> i64 {
    (local(now).date_naive() - local(at).date_naive()).num_days()
}
