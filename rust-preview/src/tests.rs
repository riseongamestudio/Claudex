use super::*;
use std::io::Write;
fn entry(role: &str, text: &str) -> String {
    format!(
        "{}\n",
        serde_json::json!({"type":"response_item","timestamp":"2026-12-15T00:00:00Z","payload":{"type":"message","role":role,"content":[{"type":if role=="assistant"{"output_text"}else{"input_text"},"text":text}]}})
    )
}
#[test]
fn accents() {
    assert_eq!(fold("  ĐƯỜNG\n Đến   Hà Nội "), "duong den ha noi");
}
#[test]
fn roles() {
    let annotated = "\r\n# Response annotations:\r\nEach item contains text selected...\n<response-annotations>\n[{\"text\":\"A\",\"annotation\":\"Một\"},{\"text\":\"B\",\"annotation\":\"Hai\"}]\n</response-annotations>\n\n## My request:\nThêm";
    assert_eq!(
        extract(entry("user", annotated).as_bytes(), 0)
            .unwrap()
            .text,
        "A\nMột\nB\nHai\nThêm"
    );
    let directive = r#":codex-annotation{index="1" id="abc-123"}"#;
    let literal = format!("{}{}{}", char::from(96), directive, char::from(96));
    assert_eq!(
        extract(
            entry("assistant", &format!("{literal} Ví dụ {directive}")).as_bytes(),
            0
        )
        .unwrap()
        .text,
        format!("{literal} Ví dụ")
    );
    let goal = entry(
        "user",
        r#"<codex_internal_context source="goal">Continue working</codex_internal_context>"#,
    );
    assert!(extract(goal.as_bytes(), 0).is_none());
    for r in ["system", "developer", "tool"] {
        assert!(extract(entry(r, "private").as_bytes(), 0).is_none())
    }
    let mut notice: Value = serde_json::from_str(&entry("assistant", "Yêu cầu thất bại.")).unwrap();
    for (role, id, label) in [
        (
            "assistant",
            "msg_cockpit_switch_0123456789abcdef0123456789abcdef",
            SWITCH_NOTICE,
        ),
        (
            "assistant",
            "msg_cockpit_switch_0123456789abcdef0123456789abcdef0",
            "Codex",
        ),
        (
            "user",
            "msg_cockpit_switch_0123456789abcdef0123456789abcdef",
            "Bạn",
        ),
    ] {
        notice["payload"]["id"] = serde_json::json!(id);
        notice["payload"]["role"] = serde_json::json!(role);
        notice["payload"]["content"][0]["type"] = serde_json::json!(if role == "user" {
            "input_text"
        } else {
            "output_text"
        });
        assert_eq!(
            extract(&serde_json::to_vec(&notice).unwrap(), 0)
                .unwrap()
                .who,
            label
        );
    }
    assert!(extract(entry("user", "<environment_context>abc").as_bytes(), 0).is_none());
    assert_eq!(
        extract(entry("assistant", "xin chào").as_bytes(), 0)
            .unwrap()
            .text,
        "xin chào"
    )
}
#[test]
fn search_append_partial_and_context() {
    let path = std::env::temp_dir().join(format!(
        "cockdex-rust-test-{}-{}.jsonl",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    let mut f = File::create_new(&path).unwrap();
    let summary = entry("assistant", "internal-only");
    f.write_all(
        summary
            .replace("\"role\"", "\"phase\":\"final_answer\",\"role\"")
            .as_bytes(),
    )
    .unwrap();
    writeln!(
        f,
        "{{\"type\":\"event_msg\",\"payload\":{{\"type\":\"token_count\"}}}}"
    )
    .unwrap();
    writeln!(
        f,
        "{{\"type\":\"compacted\",\"payload\":{{\"message\":\"summary internal-only\"}}}}"
    )
    .unwrap();
    assert!(messages(&path, "internal-only", 60).unwrap().0.is_empty());
    for i in 0..75 {
        f.write_all(entry("user", &format!("dòng {i}")).as_bytes())
            .unwrap()
    }
    // Content may precede the type tag when another writer serializes this record.
    let last = entry("assistant", "Đã **kiểm** [thử](https://example.org)").replacen(
        '{',
        &format!(r#"{{"metadata":"{}","#, "x".repeat(320)),
        1,
    );
    f.write_all(&last.as_bytes()[..27]).unwrap();
    assert!(messages(&path, "kiem thu", 60).unwrap().0.is_empty());
    let (tail, more) = messages(&path, "", 60).unwrap();
    assert!(more);
    assert_eq!(tail.len(), 60);
    assert_eq!(tail[0].text, "dòng 15");
    let (near, older, newer) = context_page(&path, tail[0].pos, 2).unwrap();
    assert!(older && newer);
    assert_eq!(near.len(), 5);
    assert_eq!(near[2].pos, tail[0].pos);
    assert_eq!(near[4].text, "dòng 17");
    f.write_all(&last.as_bytes()[27..]).unwrap();
    let (hits, more) = messages(&path, "DA KIEM thu", 60).unwrap();
    assert!(!more);
    assert_eq!(hits.len(), 1);
    assert_eq!(excerpt(&hits[0], "da kiem thu").unwrap()[1], "Đã kiểm thử");
    let (rows, more) = read_page(&path, "kiem thu", 2, Some(hits[0].pos)).unwrap();
    assert!(more);
    assert_eq!(rows[0].text, "dòng 74");
    assert_eq!(rows[1].text, "Đã **kiểm** [thử](https://example.org)");
    for term in ["", "dòng"] {
        let (older, more) = before_page(&path, term, 40, Some(tail[0].pos)).unwrap();
        assert!(!more);
        assert_eq!(older.len(), 15);
        assert_eq!(older.last().unwrap().text, "dòng 14");
    }
    let (next, more) = after_page(&path, 2, rows[0].pos).unwrap();
    assert!(!more);
    assert_eq!(next.as_slice(), &rows[1..]);
    assert_eq!(messages(&path, "dong", 100).unwrap().0.len(), 75);
    f.set_len(0).unwrap();
    assert!(messages(&path, "dong", 100).unwrap().0.is_empty());
    drop(f);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn cancellation_reuses_complete_prefix() {
    let path = std::env::temp_dir().join(format!("rust-preview-{}.jsonl", uuid::Uuid::new_v4()));
    let mut f = File::create_new(&path).unwrap();
    f.write_all(entry("user", "Đường cũ").as_bytes()).unwrap();
    let filler = vec![b' '; 8 * 1024 * 1024];
    f.write_all(&filler).unwrap();
    f.write_all(b"\n").unwrap();
    f.write_all(entry("assistant", "Đường mới").as_bytes())
        .unwrap();
    f.write_all(&filler).unwrap();
    f.write_all(b"\n").unwrap();
    f.write_all(entry("user", "Cuối").as_bytes()).unwrap();
    let result = progressive(&path, "duong", 60, None, |_, batch| {
        assert_eq!(batch.len(), 1);
        false
    });
    assert!(result.is_err());
    let (preview, more, progress) =
        search_slice(&path, "duong", 60, std::time::Duration::ZERO).unwrap();
    assert!(!more && progress.is_some());
    assert_eq!(preview.len(), 2);
    let (last, _, progress) = search_slice(&path, "cuoi", 60, std::time::Duration::ZERO).unwrap();
    assert_eq!(progress, None);
    assert_eq!(last.len(), 1);
    let rows = messages(&path, "duong", 60).unwrap().0;
    assert_eq!(rows.len(), 2);
    assert!(rows[0].pos < rows[1].pos);
    drop(f);
    std::fs::remove_file(path).unwrap()
}

#[test]
fn attachment_only_history_is_searchable() {
    let path = std::env::temp_dir().join(format!("history-{}.jsonl", uuid::Uuid::new_v4()));
    let text = "\n# Files mentioned by the user:\n\n## Ghi chú.txt: C:/fixture/Ghi chú.txt\n\n## My request:\n";
    std::fs::write(&path, entry("user", text)).unwrap();
    let hits = messages(&path, "ghi chu.txt", 60).unwrap().0;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].filenames, ["Ghi chú.txt"]);
    assert!(hits[0].text.is_empty());
    // Cross the streaming boundary inside an image, then check the original
    // bytes and the address of the following record after compaction.
    let first = std::fs::metadata(&path).unwrap().len();
    let mut writer = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    let url = format!("data:image/png;base64,{}", "AQID".repeat(70000));
    let mut parts = vec![
        serde_json::json!({"type":"input_text","text":"<image name=[Image #1] path=fixture>"}),
        serde_json::json!({"type":"input_image","image_url":url}),
        serde_json::json!({"type":"input_text","text":"</image>"}),
    ];
    parts.push(serde_json::json!({"type":"input_text","text":"Ảnh đẹp"}));
    let record = serde_json::json!({"type":"response_item","timestamp":"2026-12-16T00:00:00Z","payload":{"type":"message","role":"user","content":parts}});
    writeln!(writer, "{record}").unwrap();
    let following = writer.stream_position().unwrap();
    writer
        .write_all(entry("assistant", "Sau ảnh").as_bytes())
        .unwrap();
    drop(writer);
    let rows = messages(&path, "anh", 60).unwrap().0;
    assert_eq!(rows[0].text, "Ảnh đẹp");
    assert_eq!(
        (rows[0].pos, rows[0].images, rows[1].pos),
        (first, 1, following)
    );
    assert_eq!(
        crate::attachments::read_images(path.clone(), first, 0).unwrap(),
        (vec![url], None)
    );
    std::fs::remove_file(path).unwrap();
}
