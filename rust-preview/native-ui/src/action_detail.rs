//! What an opened action really did: its commands, their output, the lines a
//! patch changed and the pictures it returned. Read from the rollout only when
//! a reader opens the row, so the transcript itself stays light. Values that
//! look like secrets are masked; nothing here is ever executed.
use serde_json::{Value, json};

const MAX_LINES: usize = 260;
const MAX_CHARS: usize = 24_000;
const MAX_BLOCKS: usize = 80;

fn block(kind: &str, title: &str, text: &str) -> Value {
    json!({"kind":kind,"title":title,"text":text})
}

/// Keep the start and the end of a long text; the middle rarely explains it.
pub(super) fn shorten(text: &str, lines: usize, chars: usize) -> String {
    let all: Vec<&str> = text.lines().collect();
    let mut out = if all.len() > lines {
        let (head, tail) = (lines * 2 / 3, lines / 3);
        format!(
            "{}\n… bỏ qua {} dòng …\n{}",
            all[..head].join("\n"),
            all.len() - head - tail,
            all[all.len() - tail..].join("\n")
        )
    } else {
        all.join("\n")
    };
    if out.chars().count() > chars {
        out = out.chars().take(chars).collect::<String>() + "\n… còn nữa …";
    }
    out
}

/// Hide the value and keep the name, so the line still says what it is.
pub(super) fn mask(text: &str) -> String {
    const NAMES: [&str; 11] = [
        "password",
        "passwd",
        "secret",
        "token",
        "api_key",
        "api-key",
        "apikey",
        "private_key",
        "authorization",
        "bearer",
        "credential",
    ];
    const HEADS: [&str; 8] = [
        "sk-",
        "ghp_",
        "gho_",
        "github_pat_",
        "xoxb-",
        "xoxp-",
        "AIza",
        "eyJhbGci",
    ];
    let mut key_block = false;
    let mut out = Vec::new();
    for line in text.split('\n') {
        if line.contains("-----BEGIN") && line.contains("PRIVATE KEY") {
            key_block = !line.contains("-----END");
            out.push("••• khoá riêng đã được ẩn •••".to_owned());
            continue;
        }
        if key_block {
            key_block = !line.contains("-----END");
            continue;
        }
        let mut line = line.to_owned();
        for head in HEADS {
            let mut from = 0;
            while let Some(at) = line[from..].find(head).map(|n| n + from) {
                let end = line[at..]
                    .find(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_' | '.'))
                    .map_or(line.len(), |n| at + n);
                let starts = at == 0 || !line.as_bytes()[at - 1].is_ascii_alphanumeric();
                if starts && end - at >= 20 {
                    line.replace_range(at..end, "•••");
                    from = at + "•••".len();
                } else {
                    from = at + head.len();
                }
            }
        }
        for name in NAMES {
            let mut from = 0;
            loop {
                // ASCII folding keeps every byte offset.
                let lower = line.to_ascii_lowercase();
                let Some(at) = lower[from..].find(name).map(|n| n + from + name.len()) else {
                    break;
                };
                from = at;
                let word = lower[..at - name.len()]
                    .rfind(char::is_whitespace)
                    .map_or(0, |n| n + 1);
                let flag = line[word..].starts_with('-');
                let rest = &line[at..];
                let gap = rest
                    .find(|c: char| !matches!(c, ' ' | '"' | '\'' | '\\' | ':' | '='))
                    .unwrap_or(rest.len());
                let joined =
                    rest[..gap].contains([':', '=']) || gap > 0 && (flag || name == "bearer");
                let start = at + gap;
                let mut value = &line[start..];
                let mut skip = 0;
                if value.to_ascii_lowercase().starts_with("bearer ") {
                    skip = 7;
                    value = &value[7..];
                }
                let size = value
                    .find(|c: char| {
                        c.is_whitespace() || matches!(c, '"' | '\'' | ',' | ';' | '\\' | ')' | '}')
                    })
                    .unwrap_or(value.len());
                let word = &value[..size];
                // After these a short or plain word is still the secret itself.
                let certain = flag || name.starts_with("passw");
                // A number (token counts), a variable or a path names no secret.
                let plain = word.is_empty()
                    || !certain && word.len() < 8
                    || word.bytes().all(|b| b.is_ascii_digit() || b == b'.')
                    || word.starts_with(['$', '%', '<', '/', '[', '(', '{', '•'])
                    || word.starts_with('-')
                    || !certain
                        && !word.bytes().any(|b| b.is_ascii_digit())
                        && word
                            .bytes()
                            .all(|b| b.is_ascii_alphabetic() || b == b'_' || b == b'.');
                if joined && !plain {
                    let at = start + skip;
                    line.replace_range(at..at + size, "•••");
                    from = at + "•••".len();
                }
            }
        }
        out.push(hide_keys(&line));
    }
    out.join("\n")
}

/// A long run of mixed letters and digits is a key, whatever it is called.
/// Hashes and ids are written in one case and stay.
fn hide_keys(line: &str) -> String {
    let part = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(start) = rest.find(part) {
        let end = rest[start..]
            .find(|c| !part(c))
            .map_or(rest.len(), |n| start + n);
        let word = &rest[start..end];
        let has = |test: fn(&u8) -> bool| word.as_bytes().iter().any(test);
        out.push_str(&rest[..start]);
        if word.len() >= 40
            && has(u8::is_ascii_digit)
            && has(u8::is_ascii_lowercase)
            && has(u8::is_ascii_uppercase)
        {
            out.push_str("•••");
        } else {
            out.push_str(word);
        }
        rest = &rest[end..];
    }
    out + rest
}

/// Runs of added, removed and unchanged lines, from Codex's own patch format
/// or a unified diff.
fn diff(patch: &str) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut run: Option<(&str, Vec<&str>)> = None;
    let mut counts = (None::<usize>, 0usize, 0usize);
    let mut used = 0usize;
    let mut unified = false;
    fn flush(out: &mut Vec<Value>, run: &mut Option<(&str, Vec<&str>)>) {
        if let Some((kind, lines)) = run.take() {
            out.push(block(kind, "", &lines.join("\n")));
        }
    }
    fn close(out: &mut [Value], counts: &mut (Option<usize>, usize, usize)) {
        if let Some(at) = counts.0.take()
            && counts.1 + counts.2 > 0
        {
            out[at]["text"] = json!(format!("+{}  −{}", counts.1, counts.2));
        }
        (counts.1, counts.2) = (0, 0);
    }
    for line in patch.lines() {
        let named = [
            ("*** Update File: ", "Sửa"),
            ("*** Add File: ", "Thêm"),
            ("*** Delete File: ", "Xoá"),
            ("diff --git a/", "Sửa"),
        ]
        .iter()
        .find_map(|(head, verb)| line.strip_prefix(head).map(|path| (*verb, path)));
        if let Some((verb, path)) = named {
            flush(&mut out, &mut run);
            close(&mut out, &mut counts);
            unified = line.starts_with("diff ");
            let path = if unified {
                path.split_once(" b/").map_or(path, |(_, new)| new)
            } else {
                path
            };
            counts.0 = Some(out.len());
            out.push(block("file", &format!("{verb} · {path}"), ""));
            continue;
        }
        if line.starts_with("*** ")
            || unified
                && [
                    "index ",
                    "--- ",
                    "+++ ",
                    "new file",
                    "deleted file",
                    "similarity",
                ]
                .iter()
                .any(|head| line.starts_with(head))
        {
            continue;
        }
        let (kind, text) = match line.as_bytes().first() {
            Some(b'+') => ("add", &line[1..]),
            Some(b'-') => ("del", &line[1..]),
            Some(b'@') => ("gap", line.trim_matches(['@', ' '])),
            Some(b' ') => ("same", &line[1..]),
            _ => ("same", line),
        };
        counts.1 += usize::from(kind == "add");
        counts.2 += usize::from(kind == "del");
        used += 1;
        if used > MAX_LINES * 2 {
            continue;
        }
        if run.as_ref().is_none_or(|(now, _)| *now != kind) {
            flush(&mut out, &mut run);
            run = Some((kind, Vec::new()));
        }
        if let Some((_, lines)) = run.as_mut() {
            lines.push(text);
        }
    }
    flush(&mut out, &mut run);
    close(&mut out, &mut counts);
    if used > MAX_LINES * 2 {
        out.push(block(
            "note",
            "",
            &format!("Còn {} dòng thay đổi", used - MAX_LINES * 2),
        ));
    }
    out
}

/// The texts a call returned, without the wrapper Codex puts before them.
fn texts(output: &Value) -> Vec<String> {
    let parts: Vec<String> = match output {
        Value::String(text) => vec![text.clone()],
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part["text"].as_str().map(str::to_owned))
            .collect(),
        Value::Null => vec![],
        other => vec![other.to_string()],
    };
    parts
        .into_iter()
        .filter_map(|text| {
            let head = text.trim_start();
            if [
                "Script completed",
                "Script running",
                "Chunk ID",
                "Wall time",
                "Exit code",
            ]
            .iter()
            .any(|name| head.starts_with(name))
                && let Some((_, body)) = text.split_once("Output:\n")
            {
                return (!body.trim().is_empty()).then(|| body.to_owned());
            }
            Some(text)
        })
        .collect()
}

/// One result: the printed text of a command, the text of an MCP reply, or
/// readable JSON. The second value is the exit code, when there is one.
fn result(text: &str) -> (String, Option<i64>) {
    let Ok(value) = serde_json::from_str::<Value>(text.trim()) else {
        return (text.to_owned(), None);
    };
    let code = value["exit_code"].as_i64();
    if let Some(output) = value["output"].as_str() {
        return (output.to_owned(), code);
    }
    if let Some(parts) = value["content"].as_array() {
        let joined = parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n");
        if !joined.is_empty() {
            return result_text(joined);
        }
    }
    match &value {
        Value::Object(map) if map.is_empty() => (String::new(), code),
        Value::Object(_) | Value::Array(_) => (
            serde_json::to_string_pretty(&value).unwrap_or_else(|_| text.to_owned()),
            code,
        ),
        _ => (text.to_owned(), None),
    }
}
fn result_text(text: String) -> (String, Option<i64>) {
    let pretty = serde_json::from_str::<Value>(text.trim())
        .ok()
        .filter(|value| value.is_object() || value.is_array())
        .and_then(|value| serde_json::to_string_pretty(&value).ok());
    (pretty.unwrap_or(text), None)
}

fn push_output(blocks: &mut Vec<Value>, text: &str) {
    let (text, code) = result(text);
    let text = text.replace("\r\n", "\n");
    let text = text.trim_matches('\n');
    if !text.trim().is_empty() {
        if text.starts_with("diff --git ") {
            blocks.extend(diff(&mask(text)));
        } else {
            blocks.push(block(
                "output",
                "Kết quả",
                &shorten(&mask(text), MAX_LINES, MAX_CHARS),
            ));
        }
    }
    if let Some(code) = code.filter(|code| *code != 0) {
        blocks.push(block("note", "", &format!("Mã thoát {code}")));
    }
}

/// Everything to show for one call. `images` are (record, index) pairs.
fn assemble(call: &Value, outputs: &[Value], images: &[(Value, usize)]) -> Vec<Value> {
    let steps = super::actions::steps(&call["payload"]);
    let texts: Vec<String> = outputs
        .iter()
        .flat_map(|record| texts(&record["payload"]["output"]))
        .collect();
    let mut blocks = Vec::new();
    // Codex prints one result per call, in order. Anything else goes last.
    let paired = steps.len() > 1 && texts.len() == steps.len();
    for (index, (kind, title, text)) in steps.iter().enumerate() {
        match *kind {
            "patch" => blocks.extend(diff(&mask(text))),
            kind if !text.trim().is_empty() => blocks.push(block(
                kind,
                title,
                &shorten(&mask(text.trim_matches('\n')), MAX_LINES, MAX_CHARS),
            )),
            _ => {}
        }
        if paired {
            push_output(&mut blocks, &texts[index]);
        }
    }
    if !paired {
        for text in &texts {
            push_output(&mut blocks, text);
        }
    }
    for (at, index) in images {
        blocks.push(json!({"kind":"image","title":"","text":"","at":at,"index":index}));
    }
    if blocks.len() > MAX_BLOCKS {
        let more = blocks.len() - MAX_BLOCKS;
        blocks.truncate(MAX_BLOCKS);
        blocks.push(block("note", "", &format!("Còn {more} phần nữa")));
    }
    blocks
}

fn load(path: &std::path::Path, offset: u64) -> Result<Value, String> {
    use crate::transport::media_host;
    let mut input = media_host::reader(path, offset)?;
    let mut spans = media_host::Spans::default();
    let mut line = Vec::new();
    let (_, complete) = media_host::record(&mut input, &mut line, Some(&mut spans))
        .map_err(|error| error.to_string())?;
    if !complete {
        return Err("Thao tác chưa ghi xong".into());
    }
    let record = serde_json::from_slice(&line).map_err(|_| "Không đọc được thao tác")?;
    let record = super::claude::native(record);
    Ok(super::imported::single(&record).unwrap_or(record))
}

/// `picture` names the only record a phone can ask pictures of; a desktop
/// reads any of them by its place in the file.
fn read_at(
    thread: &str,
    path: &std::path::Path,
    call: u64,
    outs: &[u64],
    phone: Option<(usize, Option<u64>)>,
) -> Result<Value, String> {
    uuid::Uuid::parse_str(thread).map_err(|_| "Sai phiên")?;
    let first = load(path, call)?;
    if !matches!(
        first["payload"]["type"].as_str(),
        Some("function_call" | "custom_tool_call")
    ) {
        return Err("Vị trí thao tác không hợp lệ".into());
    }
    let mut records = Vec::new();
    let mut images = Vec::new();
    for at in outs.iter().take(6) {
        let record = load(path, *at)?;
        let count = crate::transport::media_host::pictures(&record).map_or(0, |parts| {
            parts
                .iter()
                .filter_map(crate::transport::media_host::inline_url)
                .count()
        });
        for index in 0..count.min(12) {
            match phone {
                None => images.push((json!(at), index)),
                Some((row, Some(place))) if place == *at => images.push((json!(row), index)),
                Some(_) => {}
            }
        }
        records.push(record);
    }
    Ok(json!({"thread":thread,"blocks":assemble(&first,&records,&images)}))
}

/// Desktop: `source` is `call:out,out`, byte positions kept with the row.
pub fn read(thread: &str, source: &str) -> Result<Value, String> {
    let (call, outs) = source.split_once(':').ok_or("Thiếu vị trí thao tác")?;
    let call = call.parse().map_err(|_| "Sai vị trí thao tác")?;
    let outs: Vec<u64> = outs.split(',').filter_map(|at| at.parse().ok()).collect();
    let path = super::Rollout::source_path(thread).ok_or("Không tìm thấy phiên")?;
    read_at(thread, &path, call, &outs, None)
}

/// A paired phone names a history row; the positions come from this PC.
pub fn dispatch(request: &Value) -> Result<Value, String> {
    let thread = request["thread"].as_str().ok_or("Thiếu phiên")?;
    let pos = request["pos"]
        .as_u64()
        .and_then(|value| usize::try_from(value).ok())
        .ok_or("Thiếu vị trí thao tác")?;
    let (path, label) = crate::transport::action_source(thread, pos)?;
    let call = label["call_pos"].as_u64().ok_or("Không có chi tiết")?;
    let outs: Vec<u64> = label["outs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
        .collect();
    let mut reply = read_at(
        thread,
        &path,
        call,
        &outs,
        Some((pos, label["image_pos"].as_u64())),
    )?;
    reply["pos"] = json!(pos);
    for block in reply["blocks"].as_array_mut().into_iter().flatten() {
        if block["kind"] == "image" {
            block["media_at"] = label["image_pos"].clone();
        }
    }
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(blocks: &[Value]) -> Vec<(&str, &str)> {
        blocks
            .iter()
            .map(|b| (b["kind"].as_str().unwrap(), b["text"].as_str().unwrap()))
            .collect()
    }

    #[test]
    fn each_command_is_followed_by_its_own_result() {
        let call = json!({"payload":{"type":"custom_tool_call","name":"exec","input":
            "text(await tools.exec_command({cmd:\"git status\"}));\ntext(await tools.exec_command({cmd:'ls src',yield_time_ms:1000}));"}});
        let out = json!({"payload":{"output":[
            {"type":"input_text","text":"Script completed\nWall time 0.2 seconds\nOutput:\n"},
            {"type":"input_text","text":"{\"exit_code\":0,\"output\":\"clean\\r\\n\"}"},
            {"type":"input_text","text":"{\"exit_code\":2,\"output\":\"\"}"}]}});
        assert_eq!(
            kinds(&assemble(&call, &[out], &[])),
            [
                ("command", "git status"),
                ("output", "clean"),
                ("command", "ls src"),
                ("note", "Mã thoát 2")
            ]
        );
    }

    #[test]
    fn a_patch_becomes_coloured_runs_with_counts() {
        let patch = "*** Begin Patch\n*** Update File: src/a.rs\n@@ fn main\n same\n-old\n+new\n+more\n*** End Patch";
        let call =
            json!({"payload":{"type":"custom_tool_call","name":"apply_patch","input":patch}});
        let blocks = assemble(&call, &[], &[]);
        assert_eq!(blocks[0]["title"], "Sửa · src/a.rs");
        assert_eq!(
            kinds(&blocks),
            [
                ("file", "+2  −1"),
                ("gap", "fn main"),
                ("same", "same"),
                ("del", "old"),
                ("add", "new\nmore")
            ]
        );
        let mut blocks = Vec::new();
        push_output(
            &mut blocks,
            "diff --git a/x.txt b/x.txt\nindex 1..2 100644\n--- a/x.txt\n+++ b/x.txt\n@@ -1 +1 @@\n-a\n+b\n",
        );
        assert_eq!(
            kinds(&blocks),
            [
                ("file", "+1  −1"),
                ("gap", "-1 +1"),
                ("del", "a"),
                ("add", "b")
            ]
        );
    }

    #[test]
    fn secrets_are_masked_but_ordinary_words_stay() {
        for (raw, shown) in [
            ("PASSWORD=hunter2abc x", "PASSWORD=••• x"),
            (
                "Authorization: Bearer abc.def123456",
                "Authorization: Bearer •••",
            ),
            (r#"{"api_key":"a1b2c3d4e5"}"#, r#"{"api_key":"•••"}"#),
            ("max_output_tokens:2600", "max_output_tokens:2600"),
            ("let token = request.token;", "let token = request.token;"),
            ("token: $env:TOKEN", "token: $env:TOKEN"),
            ("password=secret", "password=•••"),
            ("deploy --token abc --force", "deploy --token ••• --force"),
            ("deploy --token $T", "deploy --token $T"),
            ("x abcdefghijklmnopqrstuvwx1234567890ABCDEFG", "x •••"),
            (
                "commit 6b390a1c5932da84903237100d406bd9c56c5112",
                "commit 6b390a1c5932da84903237100d406bd9c56c5112",
            ),
            ("khoá sk-abcdefghijklmnopqrstu1", "khoá •••"),
        ] {
            assert_eq!(mask(raw), shown);
        }
        assert_eq!(
            mask("a\n-----BEGIN PRIVATE KEY-----\nxx\n-----END PRIVATE KEY-----\nb"),
            "a\n••• khoá riêng đã được ẩn •••\nb"
        );
    }

    #[test]
    fn long_output_keeps_both_ends() {
        let text = (0..100)
            .map(|n| n.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        let short = shorten(&text, 30, 9999);
        assert!(short.starts_with("0\n") && short.ends_with("\n99"));
        assert!(short.contains("bỏ qua 70 dòng"));
    }
}
