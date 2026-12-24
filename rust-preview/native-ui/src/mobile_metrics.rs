//! A single Android UI pairs to one desktop at a time. Order replies by
//! request start, but measure the short cache lifetime from receipt.
use serde_json::Value;
use std::time::{Duration, Instant};

pub struct Sample {
    owner: String,
    started: Instant,
    received: Instant,
    value: Value,
}

impl Sample {
    pub fn record(
        slot: &mut Option<Self>,
        owner: String,
        started: Instant,
        received: Instant,
        value: &Value,
    ) {
        if !value.is_object()
            || value.get("error").is_some()
            || slot
                .as_ref()
                .is_some_and(|previous| previous.started > started)
        {
            return;
        }
        *slot = Some(Self {
            owner,
            started,
            received,
            value: value.clone(),
        });
    }

    pub fn recent(&self, owner: &str, now: Instant) -> Option<&Value> {
        (self.owner == owner
            && now.saturating_duration_since(self.received) < Duration::from_secs(2))
        .then_some(&self.value)
    }

    pub fn confirms_connection(&self, owner: &str, since: Instant) -> bool {
        self.owner == owner && self.received >= since && self.value["active_ids"].is_array()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn slow_handshake_does_not_expire_sample_on_arrival() {
        let mut slot = None;
        let t = Instant::now();
        let end = t + Duration::from_secs(8);
        let data = json!({"active_ids":[],"hours":987});
        Sample::record(&mut slot, "a".into(), t, end, &data);
        let sample = slot.as_ref().unwrap();
        assert_eq!(
            sample.recent("a", end + Duration::from_millis(1900)),
            Some(&data)
        );
        assert_eq!(sample.recent("a", end + Duration::from_secs(2)), None);
        assert_eq!(sample.recent("b", end), None);
        assert!(sample.confirms_connection("a", t + Duration::from_secs(1)));
        assert!(!sample.confirms_connection("a", end + Duration::from_millis(1)));
        assert!(!sample.confirms_connection("b", t));
    }

    #[test]
    fn late_response_and_errors_never_replace_newer_quota() {
        let t = Instant::now();
        let t1 = t + Duration::from_secs(1);
        let t2 = t + Duration::from_secs(2);
        let mut slot = None;
        let good = json!({"active_ids":["chat"],"hours":90});
        Sample::record(&mut slot, "a".into(), t1, t1, &good);
        for (owner, started, bad) in [
            ("a", t, json!({"hours":80})),
            ("b", t, json!({"hours":77})),
            ("a", t2, json!({"error":"timeout"})),
            ("a", t2, Value::Null),
        ] {
            Sample::record(&mut slot, owner.into(), started, t2, &bad);
            assert_eq!(slot.as_ref().unwrap().recent("a", t2), Some(&good));
        }
        assert!(!slot.unwrap().confirms_connection("a", t2));
    }
}
