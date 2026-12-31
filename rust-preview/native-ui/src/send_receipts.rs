//! Reconcile an already reserved message with an authenticated positive relay
//! receipt. This module never submits text or treats absence as retry permission.
use super::*;

/// Read the existing operation receipt, optionally recovering a lost Desktop
/// ACK. Safe after restart and with an older/offline relay: unknown stays
/// unknown. The operation must already have a local durable message reservation.
pub fn message_receipt(thread: &str, op: &str) -> Result<Option<String>, String> {
    valid_thread(thread)?;
    let op = operation(&json!({"operation":op}))?;
    reconcile_receipt(&ledger()?, thread, &op)
}

pub(super) fn reconcile_receipt(
    db: &Connection,
    thread: &str,
    op: &str,
) -> Result<Option<String>, String> {
    reconcile_with(db, thread, op, |original_epoch| {
        // Use only the authenticated Desktop descriptor. This is a read of
        // prior evidence, never permission to route a new send to this owner.
        let relay = Relay::open().ok()?;
        let status = relay.prepare_http("/v1/status", None).ok()?.submit().ok()?;
        if status["durable_message_receipts"] != true {
            // Do not issue an unknown POST route to an older relay.
            return None;
        }
        let reply = relay
            .prepare(
                "/v1/message/receipt",
                json!({"epoch":relay.epoch,"thread_id":thread,"operation_id":op,
                    "operation_epoch":original_epoch}),
            )
            .ok()?
            .submit()
            .ok()?;
        Some((relay.epoch, reply))
    })
}

fn confirms(
    reply: &Value,
    current_epoch: &str,
    original_epoch: &str,
    thread: &str,
    op: &str,
) -> bool {
    reply["receipt_schema"] == 1
        && reply["epoch"] == current_epoch
        && reply["operation_epoch"] == original_epoch
        && reply["thread_id"] == thread
        && reply["operation_id"] == op
        && reply["receipt"] == "accepted"
        && matches!(
            reply["native_method"].as_str(),
            Some("turn/start" | "turn/steer")
        )
        && reply["turn_id"]
            .as_str()
            .is_some_and(|s| !s.is_empty() && s.len() <= 256 && !s.contains('\0'))
}

fn reconcile_with(
    db: &Connection,
    thread: &str,
    op: &str,
    lookup: impl FnOnce(&str) -> Option<(String, Value)>,
) -> Result<Option<String>, String> {
    let prior = receipt(db, thread, op)?;
    if !matches!(prior.as_deref(), Some("uncertain" | "inspected")) {
        return Ok(prior);
    }
    let original_epoch: Option<String> = db.query_row(
        "SELECT n.epoch FROM ops o JOIN native_send_ops n ON n.id=o.id WHERE o.id=? AND o.thread=? AND o.kind='/v1/message'",
        [op,thread], |row|row.get(0),
    ).optional().map_err(|e|e.to_string())?;
    let Some(original_epoch) = original_epoch else {
        return Ok(prior);
    };
    let Some((current_epoch, reply)) = lookup(&original_epoch) else {
        // Old relays do not have this endpoint. A failed probe changes neither
        // the local receipt nor the send/retry disposition.
        return Ok(prior);
    };
    if !confirms(&reply, &current_epoch, &original_epoch, thread, op) {
        return Ok(prior);
    }
    db.execute(
        "UPDATE ops SET state='accepted' WHERE id=? AND thread=? AND kind='/v1/message' AND state IN ('uncertain','inspected') AND EXISTS(SELECT 1 FROM native_send_ops WHERE id=ops.id AND epoch=?)",
        [op,thread,&original_epoch],
    ).map_err(|e|e.to_string())?;
    receipt(db, thread, op)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (Connection, String, String) {
        let mut db = Connection::open_in_memory().unwrap();
        init_ledger(&db).unwrap();
        let thread = uuid::Uuid::new_v4().to_string();
        let op = uuid::Uuid::new_v4().to_string();
        reserve_action(
            &mut db,
            &thread,
            &op,
            "old-relay",
            "/v1/message",
            "identical input",
        )
        .unwrap();
        (db, thread, op)
    }

    fn proof(thread: &str, op: &str) -> Value {
        json!({"receipt_schema":1,"epoch":"new-relay","operation_epoch":"old-relay",
            "thread_id":thread,"operation_id":op,"receipt":"accepted","native_method":"turn/start","turn_id":"native-turn"})
    }

    #[test]
    fn lost_ack_is_recovered_without_a_second_submission_even_after_a_new_epoch() {
        let (db, thread, op) = fixture();
        let state = reconcile_with(&db, &thread, &op, |epoch| {
            assert_eq!(epoch, "old-relay");
            Some(("new-relay".into(), proof(&thread, &op)))
        })
        .unwrap();
        assert_eq!(state.as_deref(), Some("accepted"));
        assert_eq!(
            reconcile_with(&db, &thread, &op, |_| panic!("already accepted is local")).unwrap(),
            state
        );
    }

    #[test]
    fn old_offline_and_missing_receipts_leave_the_original_operation_unknown() {
        let (db, thread, op) = fixture();
        assert_eq!(
            reconcile_with(&db, &thread, &op, |_| None)
                .unwrap()
                .as_deref(),
            Some("uncertain")
        );
        let mut missing = proof(&thread, &op);
        missing["receipt"] = Value::Null;
        assert_eq!(
            reconcile_with(&db, &thread, &op, |_| Some(("new-relay".into(), missing)))
                .unwrap()
                .as_deref(),
            Some("uncertain")
        );
        let absent = uuid::Uuid::new_v4().to_string();
        assert!(
            reconcile_with(&db, &thread, &absent, |_| panic!("no local reservation"))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn wrong_owner_epoch_operation_thread_and_nonpositive_evidence_never_settle() {
        for (key, value) in [
            ("epoch", json!("wrong-relay")),
            ("operation_epoch", json!("other-original-relay")),
            ("thread_id", json!(uuid::Uuid::new_v4().to_string())),
            ("operation_id", json!(uuid::Uuid::new_v4().to_string())),
            ("receipt", json!("uncertain")),
            ("receipt_schema", Value::Null),
            ("native_method", json!("thread/goal/set")),
            ("turn_id", Value::Null),
        ] {
            let (db, thread, op) = fixture();
            let mut reply = proof(&thread, &op);
            reply[key] = value;
            assert_eq!(
                reconcile_with(&db, &thread, &op, |_| Some(("new-relay".into(), reply)))
                    .unwrap()
                    .as_deref(),
                Some("uncertain"),
                "{key}"
            );
        }
    }

    #[test]
    fn identical_input_with_different_operations_retains_the_second_intent() {
        let (mut db, thread, first) = fixture();
        let second = uuid::Uuid::new_v4().to_string();
        reserve_action(
            &mut db,
            &thread,
            &second,
            "old-relay",
            "/v1/message",
            "identical input",
        )
        .unwrap();
        assert_eq!(
            receipt(&db, &thread, &first).unwrap().as_deref(),
            Some("inspected")
        );
        assert_eq!(
            reconcile_with(&db, &thread, &first, |_| Some((
                "new-relay".into(),
                proof(&thread, &first)
            )))
            .unwrap()
            .as_deref(),
            Some("accepted")
        );
        assert_eq!(
            receipt(&db, &thread, &second).unwrap().as_deref(),
            Some("uncertain")
        );
    }

    #[test]
    fn other_action_reservations_do_not_query_or_recover_message_receipts() {
        let (db, thread, op) = fixture();
        db.execute("UPDATE ops SET kind='/v1/interrupt' WHERE id=?", [&op])
            .unwrap();
        assert_eq!(
            reconcile_with(&db, &thread, &op, |_| panic!("not a message"))
                .unwrap()
                .as_deref(),
            Some("uncertain")
        );
    }

    #[test]
    fn a_definite_local_rejection_is_not_overridden_by_a_receipt_probe() {
        let (db, thread, op) = fixture();
        db.execute("UPDATE ops SET state='rejected' WHERE id=?", [&op])
            .unwrap();
        assert_eq!(
            reconcile_with(&db, &thread, &op, |_| panic!("definite result is local"))
                .unwrap()
                .as_deref(),
            Some("rejected")
        );
    }
}
