//! Native-owned derived quota observations, compatible with the previous monitor.
//! Account metadata and account/source databases remain read-only.
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

fn quota_ro(path: &Path) -> Option<Connection> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    db.busy_timeout(std::time::Duration::from_millis(150))
        .ok()?;
    Some(db)
}

fn record_quota(path: &Path, ids: &[String], data: &Value, now: i64) -> rusqlite::Result<()> {
    if let Some(parent) = path.parent() {
        // Only this generated cache is created; never the account/source DBs.
        std::fs::create_dir_all(parent)
            .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    }
    let mut db = Connection::open(path)?;
    db.busy_timeout(std::time::Duration::from_millis(150))?;
    db.execute_batch("PRAGMA journal_mode=WAL;
        CREATE TABLE IF NOT EXISTS quota_points(account_key TEXT NOT NULL,observed_at REAL NOT NULL,remaining REAL NOT NULL,reset_at REAL,PRIMARY KEY(account_key,observed_at)) WITHOUT ROWID;
        CREATE INDEX IF NOT EXISTS quota_points_time ON quota_points(observed_at);")?;
    let tx = db.transaction()?;
    {
        let mut insert = tx.prepare("INSERT OR IGNORE INTO quota_points VALUES(?,?,?,?)")?;
        for id in ids {
            let row = &data[id];
            let (Some(at), Some(remaining)) = (
                row["usage_updated_at"].as_f64(),
                row["hourly_percentage"].as_f64(),
            ) else {
                continue;
            };
            if row["hourly_window_present"] == false
                || !(now as f64 - 1200. ..=now as f64 + 5.).contains(&at)
                || !(0. ..=100.).contains(&remaining)
            {
                continue;
            }
            let (account, _) = observation_key(id, row);
            insert.execute(rusqlite::params![
                account,
                at,
                remaining,
                row["hourly_reset_time"].as_f64()
            ])?;
        }
    }
    tx.execute(
        "DELETE FROM quota_points WHERE observed_at < ?",
        [now - 14 * 86400],
    )?;
    tx.commit()
}

fn account_key(id: &str) -> String {
    Sha256::digest(id.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

// Keep observations raw. A plan change starts a new series so it cannot
// masquerade as usage. Existing base-plan history keeps its original key.
fn observation_key(id: &str, row: &Value) -> (String, u8) {
    let units = crate::pools::quota_units(row, id.starts_with("claude:"));
    let key = if units == 1 {
        account_key(id)
    } else {
        account_key(&format!("{id}\0units={units}"))
    };
    (key, units)
}

pub(crate) fn quota_rate(
    profile: &Path,
    ids: &[String],
    data: &Value,
    now: i64,
) -> Option<(f64, bool)> {
    let local = if std::env::home_dir().as_deref() == Some(profile) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        None
    };
    let path = local
        .unwrap_or_else(|| profile.join("AppData/Local"))
        .join("Claudex/quota_history.sqlite");
    // This derived cache used to be populated by the retired desktop monitor.
    // Preserve actual source observation times; never sample at UI refresh time.
    let _ = record_quota(&path, ids, data, now);
    let db = quota_ro(&path)?;
    let accounts = ids
        .iter()
        .filter(|id| data[*id]["hourly_window_present"] != false)
        .map(|id| observation_key(id, &data[id]))
        .collect::<HashMap<_, _>>();
    let mut query = db.prepare("SELECT account_key,observed_at,remaining,reset_at FROM quota_points WHERE observed_at BETWEEN ? AND ? ORDER BY observed_at,account_key").ok()?;
    let rows = query
        .query_map([now - 5400, now], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, f64>(1)?,
                row.get::<_, f64>(2)?,
                row.get::<_, Option<f64>>(3)?,
            ))
        })
        .ok()?
        .collect::<rusqlite::Result<Vec<_>>>()
        .ok()?;
    let cutoff = now as f64 - 3600.;
    let mut previous = HashMap::<String, (f64, f64, Option<f64>)>::new();
    let mut valid = HashSet::new();
    let mut covered = HashMap::<String, f64>::new();
    let (mut used, mut first, mut last) = (0., now as f64, 0_f64);
    let mut partial = false;
    for (id, at, remaining, reset) in rows {
        let Some(&units) = accounts.get(&id) else {
            continue;
        };
        if !at.is_finite() || at > now as f64 || !(0. ..=100.).contains(&remaining) {
            continue;
        }
        first = first.min(at.max(cutoff));
        last = last.max(at);
        let Some((old_at, old, old_reset)) = previous.insert(id.clone(), (at, remaining, reset))
        else {
            continue;
        };
        let overlap = at.min(now as f64) - old_at.max(cutoff);
        if overlap <= 0. || at <= old_at {
            continue;
        }
        // A refill, reset, or long observation gap hides consumption. Do not
        // subtract it or invent an extrapolated hourly rate.
        if at - old_at > 1800.
            || remaining > old
            || reset
                .zip(old_reset)
                .is_some_and(|(a, b)| (a - b).abs() > 60.)
        {
            partial = true;
            continue;
        }
        used += (old - remaining).max(0.) * f64::from(units) * overlap / (at - old_at);
        *covered.entry(id.clone()).or_default() += overlap;
        valid.insert(id);
    }
    if valid.is_empty() || now as f64 - last > 1200. {
        return None;
    }
    partial |= valid.len() < accounts.len()
        || first > cutoff
        || accounts
            .keys()
            .any(|id| covered.get(id).copied().unwrap_or(0.) < 3600.);
    Some((used, partial))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Profile(PathBuf);
    impl Profile {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("claudex-quota-test-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn history(&self) -> PathBuf {
            self.0.join("AppData/Local/Claudex/quota_history.sqlite")
        }
    }
    impl Drop for Profile {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn native_records_real_observations_and_survives_monitor_retirement() {
        let profile = Profile::new();
        let ids = vec!["fixture-account".to_owned()];
        let mut data = json!({"fixture-account":{"usage_updated_at":1000.25,"hourly_percentage":80,"hourly_reset_time":9000}});
        assert_eq!(quota_rate(&profile.0, &ids, &data, 1001), None);
        // A UI refresh does not manufacture a new observation.
        assert_eq!(quota_rate(&profile.0, &ids, &data, 1100), None);
        assert_eq!(
            quota_ro(&profile.history())
                .unwrap()
                .query_row(
                    "SELECT count(*),min(observed_at) FROM quota_points",
                    [],
                    |r| Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?))
                )
                .unwrap(),
            (1, 1000.25)
        );
        data["fixture-account"]["usage_updated_at"] = json!(1300.25);
        data["fixture-account"]["hourly_percentage"] = json!(70);
        let result = quota_rate(&profile.0, &ids, &data, 1301).unwrap();
        assert_eq!(result, (10., true)); // Observed usage, never extrapolated to 120%/h.
        assert_eq!(
            quota_ro(&profile.history())
                .unwrap()
                .query_row("SELECT count(*) FROM quota_points", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            2
        );
    }

    #[test]
    fn boosts_weight_observed_deltas_but_do_not_turn_plan_changes_into_spending() {
        let p = Profile::new();
        let ids = vec!["base".into(), "boosted".into(), "claude:fixture".into()];
        let rows = |at: i64, left: i64, plan: &str| {
            let q =
                |name: &str| json!({"plan":name,"hourly_percentage":left,"usage_updated_at":at});
            json!({"base":q("Pro"),"boosted":q(plan),"claude:fixture":q("Ultra")})
        };
        assert_eq!(quota_rate(&p.0, &ids, &rows(1000, 90, "20x"), 1001), None);
        assert_eq!(
            quota_rate(&p.0, &ids, &rows(1300, 80, "20x"), 1301),
            Some((310., true))
        );
        assert_eq!(
            quota_rate(&p.0, &ids[1..2], &rows(1600, 20, "5x"), 1601),
            None
        );
        assert_eq!(
            quota_rate(&p.0, &ids[1..2], &rows(1900, 10, "5x"), 1901),
            Some((50., true))
        );
    }

    #[test]
    fn excludes_stale_future_invalid_and_weekly_only_observations() {
        let profile = Profile::new();
        let data = json!({
            "stale":{"usage_updated_at":1000,"hourly_percentage":80},
            "future":{"usage_updated_at":4000,"hourly_percentage":80},
            "invalid":{"usage_updated_at":3000,"hourly_percentage":101},
            "weekly":{"usage_updated_at":3000,"hourly_percentage":80,"hourly_window_present":false}
        });
        let ids = data
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(quota_rate(&profile.0, &ids, &data, 3000), None);
        assert_eq!(
            quota_ro(&profile.history())
                .unwrap()
                .query_row("SELECT count(*) FROM quota_points", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn reset_refill_and_long_gap_are_not_invented_consumption() {
        for (later_at, later_remaining, later_reset) in
            [(1300, 90, 9000), (1300, 70, 15000), (4000, 70, 9000)]
        {
            let profile = Profile::new();
            let ids = vec!["fixture".to_owned()];
            let mut data = json!({"fixture":{"usage_updated_at":1000,"hourly_percentage":80,"hourly_reset_time":9000}});
            assert_eq!(quota_rate(&profile.0, &ids, &data, 1001), None);
            data["fixture"] = json!({"usage_updated_at":later_at,"hourly_percentage":later_remaining,"hourly_reset_time":later_reset});
            assert_eq!(quota_rate(&profile.0, &ids, &data, later_at + 1), None);
        }
    }
}
