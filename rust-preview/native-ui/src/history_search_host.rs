//! Search only display prose from the validated parsed-history snapshot.
use crate::data::Row;
use serde_json::{Value, json};

const RESPONSE_BYTES: usize = 750_000;
const MAX_HITS: usize = 12;

fn arguments(request: &Value) -> Result<(&str, String, u64), String> {
    let thread = request["thread"].as_str().ok_or("Thiếu phiên")?;
    super::valid_thread(thread)?;
    let query = request["query"].as_str().ok_or("Thiếu nội dung tìm")?;
    if query.is_empty() || query.len() > 4096 {
        return Err("Nội dung tìm cần từ 1 đến 4096 byte".into());
    }
    let before = match request.get("before") {
        None => u64::MAX,
        Some(value) => value.as_u64().ok_or("Vị trí tìm không hợp lệ")?,
    };
    Ok((thread, query.to_lowercase(), before))
}

pub(super) fn search(request: &Value) -> Value {
    let result = (|| {
        if request["standing"] == true {
            let thread = request["thread"].as_str().ok_or("Thiếu phiên")?;
            super::valid_thread(thread)?;
            let id = crate::data::claude::standing(thread)
                .ok_or("Phiên không còn câu hỏi bằng lời đang chờ trả lời")?;
            let rows = super::remote_history::try_rows(thread)?;
            return standing_rows(thread, &id, &rows);
        }
        let (thread, _, _) = arguments(request)?;
        let rows = super::remote_history::try_rows(thread)?;
        let mut found = search_rows(request, &rows);
        let path = super::remote_history::source(thread)?;
        // Finding nothing must not read as "never said" when the start of a
        // very long history was not looked at.
        if crate::data::Rollout::only_recent(&path) {
            found["only_recent"] = json!(true);
        }
        Ok::<_, String>(found)
    })();
    result.unwrap_or_else(|error| json!({"thread":request["thread"],"error":error}))
}

/// The card identifies one exact assistant message, not a phrase that might
/// occur again. Use the same parsed snapshot as the chat, never scan a second
/// multi-gigabyte transcript or choose a similarly worded message.
fn standing_rows(thread: &str, id: &str, rows: &[Row]) -> Result<Value, String> {
    let found = rows.iter().enumerate().find(|(_, row)| {
        row.0 == "Codex"
            && row.2.is_empty()
            && serde_json::from_str::<Value>(&row.3).is_ok_and(|meta| meta["message_id"] == id)
    });
    let (pos, source) = found.ok_or(
        "Câu hỏi đang chờ nằm ngoài phần lịch sử đã đọc. Mở phiên trong Claude Desktop để xem đúng tin.",
    )?;
    let text = crate::display::searchable(&source.0, &source.1);
    if text.trim().is_empty() {
        return Err("Câu hỏi đang chờ không có nội dung hiển thị".into());
    }
    let prose = Prose { pos, source, text };
    let row = wire(&prose, &prose.text, true);
    let hit = json!({"pos":pos,"who":source.0,"at":row["at"],
        "snippet":excerpt(&prose.text,(0,0),80),"rows":[row]});
    let reply = json!({"thread":thread,"hits":[hit],"more":false,"before":pos});
    if serde_json::to_vec(&reply).map_or(true, |bytes| bytes.len() > RESPONSE_BYTES) {
        return Err("Câu hỏi quá dài để xem tại đây. Mở phiên trong Claude Desktop.".into());
    }
    Ok(reply)
}

struct Prose<'a> {
    pos: usize,
    source: &'a Row,
    text: String,
}

/// Byte range in original UTF-8, including Unicode lowercase expansions (İ).
fn matched_range(text: &str, query: &str) -> Option<(usize, usize)> {
    let folded = text.to_lowercase();
    let start = folded.find(query)?;
    let end = start + query.len();
    let mut folded_at = 0;
    let mut original_start = None;
    let mut original_end = text.len();
    for (at, ch) in text.char_indices() {
        let next = folded_at + ch.to_lowercase().map(char::len_utf8).sum::<usize>();
        if original_start.is_none() && next > start {
            original_start = Some(at);
        }
        if next >= end {
            original_end = at + ch.len_utf8();
            break;
        }
        folded_at = next;
    }
    Some((original_start.unwrap_or(0), original_end))
}

/// Keep the actual match in the body as well as in the compact snippet.
fn excerpt(text: &str, range: (usize, usize), flank: usize) -> String {
    let start = text[..range.0]
        .char_indices()
        .rev()
        .nth(flank.saturating_sub(1))
        .map_or(0, |(at, _)| at);
    let end = text[range.1..]
        .char_indices()
        .nth(flank)
        .map_or(text.len(), |(at, _)| range.1 + at);
    format!(
        "{}{}{}",
        if start > 0 { "…" } else { "" },
        &text[start..end],
        if end < text.len() { "…" } else { "" }
    )
}

fn wire(prose: &Prose<'_>, text: &str, hit: bool) -> Value {
    // The plain display text is deliberate: clipping a reply envelope could
    // otherwise expose its JSON wrapper or drop the matched answer entirely.
    let mut row = super::history_row(
        prose.pos,
        &prose.source.0,
        text,
        if prose.source.2 == "communication" {
            "communication"
        } else {
            ""
        },
        &prose.source.3,
    );
    row["at"] = json!(
        row["at"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .take(128)
            .collect::<String>()
    );
    // The search view renders text only. Do not duplicate attachment names
    // or other metadata in each context.
    row["files"] = json!([]);
    row["hit"] = json!(hit);
    row
}

pub(super) fn search_rows<'a>(request: &Value, all: &'a [Row]) -> Value {
    let (thread, query, before) = match arguments(request) {
        Ok(args) => args,
        Err(error) => return json!({"thread":request["thread"],"error":error}),
    };
    // Render only the portion scanned by this page. A common term should
    // stop after its thirteenth hit, even for a very long conversation.
    let prose = |(pos, source): (usize, &'a Row)| {
        if (!matches!(source.0.as_str(), "Bạn" | "Codex") && source.2 != "communication")
            || matches!(
                source.2.as_str(),
                "action" | "action_update" | "communication_update"
            )
        {
            return None;
        }
        let text = if source.2 == "communication" {
            source.1.clone()
        } else {
            crate::display::searchable(&source.0, &source.1)
        };
        (!text.trim().is_empty()).then_some(Prose { pos, source, text })
    };
    let mut hits = Vec::new();
    let mut budget = 256 + thread.len();
    let mut cursor = 0;
    let mut more = false;
    let end = usize::try_from(before).unwrap_or(usize::MAX).min(all.len());
    for hit_row in all[..end].iter().enumerate().rev().filter_map(prose) {
        let Some(range) = matched_range(&hit_row.text, &query) else {
            continue;
        };
        if hits.len() >= MAX_HITS {
            more = true;
            break;
        }
        let mut previous: Vec<_> = all[..hit_row.pos]
            .iter()
            .enumerate()
            .rev()
            .filter_map(prose)
            .take(2)
            .collect();
        previous.reverse();
        let next = all
            .iter()
            .enumerate()
            .skip(hit_row.pos + 1)
            .filter_map(prose)
            .take(2);
        let mut rows: Vec<_> = previous
            .iter()
            .map(|near| wire(near, &excerpt(&near.text, (0, 0), 512), false))
            .collect();
        rows.push(wire(&hit_row, &excerpt(&hit_row.text, range, 750), true));
        rows.extend(next.map(|near| wire(&near, &excerpt(&near.text, (0, 0), 512), false)));
        let hit = json!({
            "pos":hit_row.pos,"who":hit_row.source.0,
            "at":rows.iter().find(|row| row["hit"] == true)
                .and_then(|row| row["at"].as_str()).unwrap_or_default(),
            "snippet":excerpt(&hit_row.text, range, 50).split_whitespace().collect::<Vec<_>>().join(" "),"rows":rows
        });
        let bytes = serde_json::to_vec(&hit).map_or(RESPONSE_BYTES, |bytes| bytes.len()) + 1;
        if budget + bytes > RESPONSE_BYTES {
            more = true;
            break;
        }
        budget += bytes;
        cursor = hit_row.pos as u64;
        hits.push(hit);
    }
    json!({"thread":thread,"hits":hits,"more":more,"before":cursor})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standing_question_uses_uuid_not_repeated_words_and_never_an_action() {
        let row = |who: &str, kind: &str, id: &str| {
            (
                who.into(),
                "Bạn quyết giúp?".into(),
                kind.into(),
                json!({"message_id":id}).to_string(),
            )
        };
        let rows = vec![
            row("Codex", "", "old"),
            row("Codex", "", "wanted"),
            row("Codex", "", "new"),
            row("Codex", "action", "wanted"),
        ];
        let found = standing_rows("thread", "wanted", &rows).unwrap();
        assert_eq!(found["hits"][0]["pos"], 1);
        assert_eq!(found["hits"][0]["rows"].as_array().unwrap().len(), 1);
        assert!(standing_rows("thread", "missing", &rows).is_err());
        assert!(standing_rows("thread", "wanted", &[row("Bạn", "", "wanted")]).is_err());
    }

    #[test]
    fn literal_unicode_paging_context_and_long_match() {
        let thread = "00000000-0000-4000-8000-000000000332";
        // Optional paired transport exercise with a dedicated temporary catalog.
        if std::env::var_os("CLAUDEX_SEARCH_LOOPBACK").is_some() {
            use base64::Engine;
            use peerlink::{PairKey, RemoteClient, RemoteConfig, RemoteHost};
            let config = |desktop| RemoteConfig::Direct {
                bind: ([127, 0, 0, 1], 0).into(),
                desktop,
            };
            let key = PairKey::new(
                "com.riseon.cockdex",
                &base64::engine::general_purpose::URL_SAFE_NO_PAD.encode([42; 32]),
            )
            .unwrap();
            let host =
                RemoteHost::start_with_config(&key, |r| super::super::answer(&r), config(None))
                    .unwrap();
            let addr = host
                .direct_addresses()
                .into_iter()
                .find(|a| a.is_ipv4() && a.ip().is_loopback())
                .unwrap();
            let client = RemoteClient::new(&key, config(Some(addr))).unwrap();
            let tail = client
                .request(&json!({"action":"history","thread":thread,"limit":32}))
                .unwrap();
            assert_eq!(tail["messages"].as_array().unwrap().len(), 32);
            assert!(!tail.to_string().contains("Hải Đăng"));
            let now = std::time::Instant::now();
            let found = client
                .request(&json!({"action":"search_history","thread":thread,"query":"hẢi ĐĂNG"}))
                .unwrap();
            // Fixture record 1 is private and does not consume a visible position.
            assert_eq!(found["hits"][0]["pos"], 6, "{}", found["error"]);
            assert_eq!(found["hits"][0]["rows"][2]["text"], "Hải Đăng");
            assert_eq!(found["hits"].as_array().unwrap().len(), 1);
            println!(
                "PeerLink loopback search: last 32 miss, pos=6 matched in {:?}, context=5",
                now.elapsed()
            );
            for query in ["handoff-only-marker", "only-in-private-record"] {
                let hidden = client
                    .request(&json!({"action":"search_history","thread":thread,"query":query}))
                    .unwrap();
                assert_eq!(hidden["hits"], json!([]));
            }
            assert!(
                client
                    .request(&json!({"action":"search_history","thread":"invalid","query":"x"}))
                    .unwrap()["error"]
                    .is_string()
            );
        }
        let mut rows: Vec<Row> = (0..16)
            .map(|n| {
                (
                    "Codex".into(),
                    format!("Nội dung {n}: İ ORCHID .*"),
                    "".into(),
                    "".into(),
                )
            })
            .collect();
        rows.insert(
            3,
            (
                "Codex".into(),
                "ORCHID .* secret".into(),
                "action".into(),
                "{}".into(),
            ),
        );
        rows.push((
            "Bạn".into(),
            crate::display::encode_replies(
                &[("trích dẫn".into(), "Orchid .* trả lời".into())],
                "xong",
            ),
            "".into(),
            "".into(),
        ));
        rows.push((
            "Codex".into(),
            format!("{}Orchid .*{}", "x".repeat(100_000), "z".repeat(100_000)),
            "".into(),
            "".into(),
        ));
        let request = json!({"thread":thread,"query":"oRCHID .*"});
        let first = search_rows(&request, &rows);
        assert_eq!(first["hits"].as_array().unwrap().len(), 12);
        assert_eq!(first["more"], true);
        assert!(
            first["hits"][0]["snippet"]
                .as_str()
                .unwrap()
                .contains("Orchid .*")
        );
        assert!(
            first["hits"][0]["rows"].as_array().unwrap().iter().any(
                |row| row["hit"] == true && row["text"].as_str().unwrap().contains("Orchid .*")
            )
        );
        assert!(!first.to_string().contains("response-annotations"));
        assert!(!first.to_string().contains("secret"));
        assert!(serde_json::to_vec(&first).unwrap().len() <= RESPONSE_BYTES);
        let mut next_request = request.clone();
        next_request["before"] = first["before"].clone();
        let next = search_rows(&next_request, &rows);
        assert_eq!(next["more"], false);
        assert!(next["before"].as_u64().unwrap() < first["before"].as_u64().unwrap());
        assert_eq!(matched_range("aİb", "i\u{307}"), Some((1, 3)));
    }
}
