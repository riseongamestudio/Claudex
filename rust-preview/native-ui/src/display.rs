#[path = "file_links.rs"]
pub(crate) mod file_links;
#[path = "linked_images.rs"]
pub(crate) mod linked_images;
pub fn apk_paths(author: &str, raw: &str, kind: &str) -> Vec<String> {
    if matches!(author, "Codex" | "assistant") && kind.is_empty() {
        file_links::visible_links(raw)
    } else {
        Vec::new()
    }
}
pub fn attach_apks(message: &mut crate::Message, paths: Vec<String>) {
    attach_documents(message, paths, Vec::new())
}
pub fn attach_documents(message: &mut crate::Message, paths: Vec<String>, summaries: Vec<String>) {
    if paths.is_empty() {
        return;
    }
    let rows = paths
        .into_iter()
        .enumerate()
        .map(|(index, path)| {
            let web = path.starts_with("https://");
            let base = if web {
                path.split(['?', '#']).next().unwrap_or(&path)
            } else {
                &path
            };
            let file = file_links::kind(base);
            // A page has no file name worth showing, its address says more.
            let name = if web && file != Some("apk") {
                path["https://".len()..].trim_end_matches('/')
            } else {
                base.rsplit('/').next().unwrap_or(&path)
            };
            let tag = match file {
                Some("apk") => "APK".to_owned(),
                _ if web => "WEB".to_owned(),
                _ if file_links::report(base) => "JSON".to_owned(),
                Some("jpeg") => "JPG".to_owned(),
                kind => kind.unwrap_or_default().to_uppercase(),
            };
            crate::ApkLink {
                summary: summaries
                    .get(index)
                    .map(String::as_str)
                    .unwrap_or_default()
                    .into(),
                name: name.into(),
                tag: tag.into(),
                path: path.into(),
                web,
            }
        })
        .collect::<Vec<_>>();
    message.apks = slint::ModelRc::new(slint::VecModel::from(rows));
}
use pulldown_cmark::{
    Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd, TextMergeStream,
};
#[path = "history_filter.rs"]
pub(crate) mod history_filter;
/// Send-safe presentation data; offsets refer to the unchanged rendered body.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BodyPart {
    pub text: String,
    pub copy_text: String,
    pub language: String,
    pub code: bool,
    pub offset: i32,
    /// 1 to 6 for a heading, 0 for anything else.
    pub heading: i32,
    /// A table when above zero: `cells` holds the rows one after another.
    pub columns: usize,
    pub cells: Vec<String>,
    /// Per column: 0 starts at the left, 1 is centred, 2 ends at the right.
    pub aligns: Vec<i32>,
}
/// Room each table column asks for, from its longest cell: a column of numbers
/// gives way to a column of sentences, and none is squeezed out.
fn column_widths(cells: &[String], columns: usize) -> Vec<f32> {
    /// Characters across a table in the narrowest chat, a phone held upright.
    const PHONE: usize = 40;
    let room = PHONE.saturating_sub(2 * columns).max(columns) as f32;
    let measure = |column: usize, size: fn(&str) -> usize| {
        let column = cells.iter().skip(column).step_by(columns);
        column.map(|cell| size(cell)).max().unwrap_or(0) as f32
    };
    let text: Vec<f32> = (0..columns)
        .map(|column| measure(column, |cell| cell.chars().count()).clamp(3., 32.))
        .collect();
    // A column never gets less than its longest word, or the word is cut.
    let word: Vec<f32> = (0..columns)
        .map(|column| {
            let widest = measure(column, |cell| {
                let words = cell.split_whitespace();
                words.map(|word| word.chars().count()).max().unwrap_or(0)
            });
            (widest + 1.).min(room / columns as f32)
        })
        .collect();
    let mut fixed = vec![false; columns];
    loop {
        let sum = |of: &[f32], want: bool| -> f32 {
            let both = of.iter().zip(&fixed);
            both.filter(|(_, fixed)| **fixed == want).map(|x| x.0).sum()
        };
        let share = (room - sum(&word, true)) / sum(&text, false).max(1.);
        let short = (0..columns).find(|&i| !fixed[i] && text[i] * share < word[i]);
        match short {
            Some(column) => fixed[column] = true,
            None => {
                return (0..columns)
                    .map(|i| if fixed[i] { word[i] } else { text[i] * share })
                    .collect();
            }
        }
    }
}

/// A fenced diff as runs of added, removed and untouched lines.
fn diff_rows(language: &str, code: &str) -> Vec<(&'static str, String)> {
    if !matches!(language.to_ascii_lowercase().as_str(), "diff" | "patch") {
        return Vec::new();
    }
    let mut rows: Vec<(&'static str, String)> = Vec::new();
    for line in code.lines() {
        let head = ["+++", "---", "@@", "diff ", "index ", "*** "];
        let (kind, text) = if head.iter().any(|mark| line.starts_with(mark)) {
            ("gap", line)
        } else if let Some(text) = line.strip_prefix('+') {
            ("add", text)
        } else if let Some(text) = line.strip_prefix('-') {
            ("del", text)
        } else {
            ("same", line.strip_prefix(' ').unwrap_or(line))
        };
        match rows.last_mut() {
            Some((last, body)) if *last == kind => {
                body.push('\n');
                body.push_str(text);
            }
            _ => rows.push((kind, text.to_owned())),
        }
    }
    rows
}
/// Render prose on the native text surface. Preserve source code and user input.
pub fn body(author: &str, input: &str) -> String {
    prepare_body(author, input).0
}

pub fn prepare_body(author: &str, input: &str) -> (String, Vec<BodyPart>) {
    if author != "Codex" || input.starts_with("Chạy lệnh ·") {
        // A trailing line break only draws an empty line inside the bubble.
        return (input.trim_end().to_owned(), Vec::new());
    }
    let mut text = String::with_capacity(input.len());
    let mut fenced = None;
    let mut heading = 0;
    let mut paragraph = 0;
    let mut table = (0, BodyPart::default());
    let mut cell = 0;
    let mut lists: Vec<Option<u64>> = Vec::new();
    // Blocks drawn differently from prose: byte range and presentation.
    let mut blocks: Vec<(usize, BodyPart)> = Vec::new();
    // Merged, or a token split across text events would escape the filter.
    for event in TextMergeStream::new(Parser::new_ext(input, Options::ENABLE_TABLES)) {
        match event {
            Event::Start(Tag::CodeBlock(kind)) => {
                let language = match &kind {
                    CodeBlockKind::Fenced(info) => info
                        .split_whitespace()
                        .next()
                        .unwrap_or("")
                        .chars()
                        .take(48)
                        .collect::<String>(),
                    CodeBlockKind::Indented => continue,
                };
                fenced = Some((text.len(), language));
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some((start, language)) = fenced.take() {
                    let code = text[start..].to_owned();
                    blocks.push((
                        start,
                        BodyPart {
                            text: code.clone(),
                            copy_text: code,
                            language,
                            code: true,
                            ..Default::default()
                        },
                    ));
                }
                text.push('\n');
            }
            Event::Start(Tag::Heading { .. }) => heading = text.len(),
            Event::End(TagEnd::Heading(level)) => {
                if text.len() > heading {
                    blocks.push((
                        heading,
                        BodyPart {
                            text: text[heading..].to_owned(),
                            heading: level as i32,
                            ..Default::default()
                        },
                    ));
                    text.push('\n');
                }
            }
            Event::Start(Tag::Table(columns)) => {
                table = (
                    text.len(),
                    BodyPart {
                        columns: columns.len(),
                        aligns: columns
                            .iter()
                            .map(|align| match align {
                                Alignment::Center => 1,
                                Alignment::Right => 2,
                                _ => 0,
                            })
                            .collect(),
                        ..Default::default()
                    },
                );
            }
            Event::Start(Tag::TableCell) => cell = text.len(),
            Event::End(TagEnd::TableCell) => {
                table.1.cells.push(text[cell..].to_owned());
                text.push('\t');
            }
            Event::End(TagEnd::TableHead | TagEnd::TableRow) => {
                text.pop();
                text.push('\n');
            }
            Event::End(TagEnd::Table) => {
                let (start, mut part) = std::mem::take(&mut table);
                part.text = text[start..].to_owned();
                blocks.push((start, part));
                text.push('\n');
            }
            Event::Text(t) if fenced.is_none() => text.push_str(&history_filter::strip_markup(&t)),
            Event::Text(t) | Event::Code(t) | Event::InlineMath(t) | Event::DisplayMath(t) => {
                text.push_str(&t)
            }
            Event::Start(Tag::List(first)) => {
                if !lists.is_empty() && !text.ends_with('\n') {
                    text.push('\n');
                }
                lists.push(first);
            }
            Event::End(TagEnd::List(_)) => {
                lists.pop();
                if lists.is_empty() {
                    text.push('\n');
                }
            }
            Event::Start(Tag::Item) => {
                text.push_str(&"    ".repeat(lists.len().saturating_sub(1)));
                match lists.last_mut() {
                    Some(Some(number)) => {
                        text.push_str(&format!("{number}. "));
                        *number += 1;
                    }
                    _ => text.push_str("• "),
                }
            }
            Event::End(TagEnd::Item) => {
                if !text.ends_with('\n') {
                    text.push('\n');
                }
            }
            // Whatever was hidden (an annotation, unknown markup) must not
            // leave its line behind: an empty line or paragraph takes no room.
            Event::SoftBreak | Event::HardBreak => {
                if text.len() > paragraph && !text.ends_with('\n') {
                    text.push('\n');
                }
            }
            Event::Start(Tag::Paragraph) => paragraph = text.len(),
            Event::End(TagEnd::Paragraph) => {
                if text[paragraph..].trim().is_empty() {
                    text.truncate(paragraph);
                } else {
                    text.truncate(text.trim_end_matches('\n').len());
                    text.push_str("\n\n");
                }
            }
            Event::Rule => text.push_str("\n────\n"),
            Event::InlineHtml(t) | Event::Html(t) if t.starts_with("<br") => text.push('\n'),
            _ => {}
        }
    }
    text.truncate(text.trim_end().len());
    if blocks.is_empty() {
        return (text, Vec::new());
    }
    let prose = |from: usize, to: usize| BodyPart {
        text: text[from..to].to_owned(),
        offset: from as i32,
        ..Default::default()
    };
    let mut parts = Vec::new();
    let mut cursor = 0;
    for (start, mut part) in blocks {
        let start = start.min(text.len());
        let end = (start + part.text.len()).min(text.len());
        if start > cursor {
            parts.push(prose(cursor, start));
        }
        part.text = text[start..end].to_owned();
        part.offset = start as i32;
        parts.push(part);
        cursor = end;
    }
    if cursor < text.len() {
        parts.push(prose(cursor, text.len()));
    }
    (text, parts)
}

use crate::{ActionRow, MediaTile, Message, MessagePart, ReplyPair};
use serde_json::Value;
use slint::{Model, ModelRc, VecModel};
use std::rc::Rc;

const REPLIES_HEAD: &str = "# Response annotations:\n<response-annotations>\n";
const REPLIES_TAIL: &str = "\n</response-annotations>\n\n## My request:\n";

/// Search only what a reader can see, including each quotation and its answer.
pub fn searchable(author: &str, input: &str) -> String {
    if author != "Codex"
        && let Some((pairs, body)) = decode_replies(input)
    {
        return pairs
            .into_iter()
            .flat_map(|(q, a)| [q, a])
            .chain(std::iter::once(body))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
    }
    if author != "Codex"
        && (input.trim_start().starts_with("# Response annotations:")
            || input
                .trim_start()
                .starts_with("<send_user_message_question_reply>"))
    {
        return String::new();
    }
    body(author, input)
}

/// The original composer protocol: ordered quotation/answer pairs, then an
/// independent message. Escape '<' so quoted delimiter text stays JSON data.
pub fn encode_replies(pairs: &[(String, String)], body: &str) -> String {
    if pairs.is_empty() {
        return body.to_owned();
    }
    let rows: Vec<_> = pairs
        .iter()
        .map(|(quote, answer)| serde_json::json!({"text": quote, "annotation": answer}))
        .collect();
    let json = serde_json::to_string(&rows)
        .expect("quotation strings are JSON serializable")
        .replace('<', "\\u003c");
    format!("{REPLIES_HEAD}{json}{REPLIES_TAIL}{body}")
}

fn decode_replies(input: &str) -> Option<(Vec<(String, String)>, String)> {
    let text = input.trim_start();
    if let Some(header) = text.strip_prefix("# Response annotations:") {
        let (_, rest) = header.split_once("<response-annotations>")?;
        let (raw, rest) = rest.rsplit_once("</response-annotations>")?;
        let body = rest.trim_start().strip_prefix("## My request:")?;
        let body = body
            .strip_prefix("\r\n")
            .or_else(|| body.strip_prefix('\n'))
            .unwrap_or(body);
        let rows = serde_json::from_str::<Vec<Value>>(raw).ok()?;
        let pairs = rows
            .iter()
            .map(|row| {
                Some((
                    row["text"].as_str()?.to_owned(),
                    row["annotation"].as_str()?.to_owned(),
                ))
            })
            .collect::<Option<Vec<_>>>()?;
        return Some((pairs, body.to_owned()));
    }
    if let Some(raw) = text.strip_prefix("<send_user_message_question_reply>") {
        let raw = raw
            .trim_end()
            .strip_suffix("</send_user_message_question_reply>")?;
        let rows = serde_json::from_str::<Vec<Value>>(raw).ok()?;
        let pairs = rows
            .iter()
            .map(|row| {
                Some((
                    row["question"].as_str()?.to_owned(),
                    row["answer"].as_str()?.to_owned(),
                ))
            })
            .collect::<Option<Vec<_>>>()?;
        return Some((pairs, String::new()));
    }
    let rest = text.strip_prefix("# Quoted message\n")?;
    let (raw, body) = rest.split_once("\n\n## My request:\n")?;
    let pairs = raw
        .split("\n\n")
        .map(|block| {
            let lines = block
                .lines()
                .map(|line| line.strip_prefix("> "))
                .collect::<Option<Vec<_>>>()?;
            Some((lines.join("\n"), String::new()))
        })
        .collect::<Option<Vec<_>>>()?;
    Some((pairs, body.to_owned()))
}

/// Plain optimistic preview, without leaking the protocol wrapper into chat.
pub fn preview_text(text: &str) -> String {
    let Some((pairs, body)) = decode_replies(text) else {
        return text.to_owned();
    };
    pairs
        .into_iter()
        .flat_map(|(quote, answer)| [quote, answer])
        .chain(std::iter::once(body))
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

// Older hosts send display blocks after flattening the original envelope.
// Adjacent non-quote blocks preserve the final independent message. An omitted
// empty answer is inherently ambiguous on that older wire representation.
fn replies_from_blocks(blocks: &Value) -> Option<String> {
    let rows = blocks.as_array()?;
    let mut pairs: Vec<(String, String)> = Vec::new();
    let mut body = Vec::new();
    let mut awaiting_answer = false;
    for row in rows {
        let row = row.as_array().filter(|row| row.len() == 2)?;
        let quoted = row[0].as_bool()?;
        let text = row[1].as_str()?;
        if quoted {
            pairs.push((text.to_owned(), String::new()));
            awaiting_answer = true;
        } else if awaiting_answer {
            pairs.last_mut()?.1 = text.to_owned();
            awaiting_answer = false;
        } else {
            body.push(text);
        }
    }
    (!pairs.is_empty()).then(|| encode_replies(&pairs, &body.join("\n")))
}

fn duration(t: f64) -> String {
    if t < 0.0005 {
        String::new()
    } else if t < 1. {
        format!("{:.0} ms", t * 1000.)
    } else if t < 60. {
        format!("{t:.1} s")
    } else {
        format!("{}m {:02}s", t as u64 / 60, t as u64 % 60)
    }
}
/// Request latency, written the same way as a tool action's duration.
pub fn latency(ms: i64) -> String {
    duration(ms as f64 / 1000.)
}
pub fn time_label(t: &str) -> String {
    if let Ok(at) = chrono::DateTime::parse_from_rfc3339(t) {
        return at
            .with_timezone(&chrono::Local)
            .format("%H:%M · %d/%m")
            .to_string();
    }
    if let Some((date, clock)) = t.split_once(" · ")
        && date.contains('/')
    {
        return format!("{clock} · {date}");
    }
    t.to_owned()
}

// New hosts already send a compact display summary. Older hosts append raw
// tool syntax to a generic label; only preserve a small safe summary grammar.
/// Short plain words only: never paths, code or anything that names a secret.
fn public_subject(subject: &str) -> bool {
    let lower = subject.to_ascii_lowercase();
    !subject.is_empty()
        && subject.chars().count() <= 96
        && subject.split_whitespace().all(|word| word.len() < 32)
        && subject
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '.' | '_' | '-'))
        && ![
            "password",
            "secret",
            "token",
            "credential",
            "api_key",
            "api-key",
            "bearer",
            "private_key",
        ]
        .iter()
        .any(|word| lower.contains(word))
}

fn concrete_wire_summary(text: &str) -> Option<&str> {
    let mut parts = text.split(" · ");
    let base = parts.next()?;
    if ![
        "Build Rust",
        "Kiểm thử Rust",
        "Kiểm tra Rust",
        "Định dạng Rust",
        "Đọc",
        "Đọc tệp",
        "Đọc nhật ký",
        "Đọc dữ liệu JSON",
        "Đọc mã Rust",
        "Tìm trong",
        "Liệt kê",
        "Kiểm tra mã băm",
        "Chạy",
        "Xem ảnh",
        "Chụp màn hình",
        "Kiểm tra tiến trình",
        "Xem trạng thái Git",
    ]
    .contains(&base)
    {
        return None;
    }
    if let Some(subject) = parts.next()
        && (parts.next().is_some() || !public_subject(subject))
    {
        return None;
    }
    Some(text)
}

pub fn wire(row: &Value) -> Option<(String, String, String, String, String)> {
    let mut who = row["who"].as_str().unwrap_or("Codex").to_owned();
    let mut text = row["text"].as_str()?.to_owned();
    if who == "Bạn"
        && let Some(instructions) = history_filter::scheduled_instructions(&text)
    {
        who = "Hẹn giờ".into();
        text = instructions;
    }
    let at = row["at"]
        .as_str()
        .or_else(|| row["time"].as_str())
        .unwrap_or_default()
        .to_owned();
    if row["communication"].is_object() {
        return Some((
            who,
            text,
            if row["communication_update"] == true {
                "communication_update"
            } else {
                "communication"
            }
            .into(),
            row["communication"].to_string(),
            at,
        ));
    }
    // Compatibility with the older Rust host, whose peer messages already
    // carry public routing metadata. Keep their actual body out of tool groups.
    // A tool that merely deals with messages has no such data and is an action.
    if row["peer"].is_object() {
        let peer = &row["peer"];
        let outbound = peer["out"] == true;
        let endpoint = peer["thread"]
            .as_str()
            .or_else(|| peer["agent_ref"].as_str())
            .or_else(|| peer["name"].as_str())
            .unwrap_or(if outbound {
                "Người nhận chưa được host cung cấp"
            } else {
                "Người gửi chưa được host cung cấp"
            });
        let status = if who == "Gửi lỗi" {
            "failed"
        } else if outbound {
            "unconfirmed"
        } else {
            "received"
        };
        let metadata = serde_json::json!({"sender":if outbound {""} else {endpoint},"recipient":if outbound {endpoint} else {""},"direction":if outbound {"outbound"} else {"inbound"},"status":status});
        return Some((who, text, "communication".into(), metadata.to_string(), at));
    }
    if let Some(kind) = row["tool"].as_str().filter(|s| !s.is_empty()) {
        let meta = serde_json::json!({"id":row["call_id"].as_str().map(str::to_owned).or_else(||row["pos"].as_u64().map(|n|format!("pos-{n}"))),"kind":kind,"seconds":row["seconds"],"status":row["status"],"detail":row["detail"],"images":row["shots"],"image_pos":row["shots"].as_u64().and(media_place(row)),
            "brief":row["brief"],"source":row["pos"].as_u64().filter(|_|row["inspect"]==true)});
        let title = if let Some((name, desc)) = text.split_once(" · ")
            && (name == "Chạy mã" || name == "Chạy lệnh")
        {
            let desc = desc.trim();
            let task = if let Some(summary) = concrete_wire_summary(desc) {
                summary
            } else if desc.contains("write_stdin") || desc.contains("load('poll')") {
                "Theo dõi tiến trình"
            } else if desc.contains("cargo build") {
                "Build Rust"
            } else if desc.contains("cargo test") {
                "Kiểm thử Rust"
            } else if desc.contains("apply_patch") {
                "Sửa tệp"
            } else if desc.contains("view_image") || desc.contains("load('shot") {
                "Xem ảnh"
            } else if desc.contains("input tap") {
                "Chạm trên thiết bị"
            } else if desc.contains("input swipe") {
                "Cuộn trên thiết bị"
            } else if desc.contains("Get-Content") {
                "Đọc tệp"
            } else if desc.contains("rg ") {
                "Tìm trong tệp"
            } else if desc.contains("load('run')") {
                "Chạy lệnh trên máy tính"
            } else if name == "Chạy mã" && desc.contains(' ') && public_subject(desc) {
                // The title that the agent gave this piece of code.
                text.as_str()
            } else {
                name
            };
            task.to_owned()
        } else {
            text
        };
        return Some((who, title, "action".into(), meta.to_string(), at));
    }
    if who != "Codex"
        && decode_replies(&text).is_none()
        && let Some(encoded) = replies_from_blocks(&row["blocks"])
    {
        text = encoded;
    }
    let label = if who == "Bạn"
        && row["history_source"].is_u64()
        && row["media_kind"].as_str().unwrap_or_default().is_empty()
    {
        serde_json::json!({"source_pos":row["history_source"],"at":row["history_at"],
            "message_id":row["history_id"],"images":row["images"],"files":row["files"]})
        .to_string()
    } else {
        row["media_label"].as_str().unwrap_or_default().to_owned()
    };
    Some((
        who,
        text,
        row["media_kind"].as_str().unwrap_or_default().to_owned(),
        label,
        at,
    ))
}

/// Older paired desktops sent both a generated nickname and a task. New
/// desktops already resolve explicit renames and send just the title.
pub fn agent_wire_title<'a>(kind: &str, title: &'a str, task: &'a str) -> &'a str {
    if kind == "Agent" && !task.trim().is_empty() {
        task.trim()
    } else {
        title
    }
}

#[cfg(test)]
#[test]
fn a_paired_agent_has_one_name_even_with_an_old_desktop() {
    assert_eq!(
        agent_wire_title("Agent", "Zeno the 2nd", "Đối chiếu chuyển giao"),
        "Đối chiếu chuyển giao"
    );
    assert_eq!(agent_wire_title("Agent", "Tên đã đổi", ""), "Tên đã đổi");
    assert_eq!(agent_wire_title("CLI", "Tên phiên", "Việc"), "Tên phiên");
}

/// The model name to show, the one formatter for every surface that names one.
/// Reads and writes keep the catalog id, for example `gpt-6.1-sol`; some catalogs
/// also advertise that id as the name.
pub fn model_label(name: &str) -> String {
    let name = name.trim();
    if let Some(rest) = name.strip_prefix("claude-") {
        return claude_label(rest);
    }
    let Some(rest) = name
        .get(..4)
        .filter(|head| head.eq_ignore_ascii_case("gpt-") || head.eq_ignore_ascii_case("gpt "))
        .map(|_| &name[4..])
    else {
        return name.to_owned();
    };
    // Both raw IDs and advertised names reach the composer and picker.
    // Keep the catalog ID untouched and present named families like "Opus 5.6".
    let mut words = rest.split(['-', ' ']).filter(|word| !word.is_empty());
    if let (Some(version), Some(family)) = (words.next(), words.next())
        && version
            .split('.')
            .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        && let Some(family) = ["Astra", "Sol", "Terra", "Luna", "Codex"]
            .into_iter()
            .find(|known| family.eq_ignore_ascii_case(known))
    {
        let mut label = format!("{family} {version}");
        for word in words {
            label.push(' ');
            label.push_str(word);
        }
        return label;
    }
    if name.as_bytes()[3] == b' ' {
        return name.to_owned();
    }
    let mut label = String::from("GPT");
    for word in rest.split('-') {
        label.push(' ');
        let mut letters = word.chars();
        label.extend(letters.next().into_iter().flat_map(char::to_uppercase));
        label.push_str(letters.as_str());
    }
    label
}

/// `haiku-5-5` is Haiku 5.5; the release date some names end in says nothing.
fn claude_label(rest: &str) -> String {
    let (rest, long) = match rest.strip_suffix("[1m]") {
        Some(rest) => (rest, " 1M"),
        None => (rest, ""),
    };
    let mut label = String::new();
    let mut after_number = false;
    for word in rest.split('-') {
        let number = word.bytes().all(|b| b.is_ascii_digit());
        if word.is_empty() || number && word.len() == 8 {
            continue;
        }
        if !label.is_empty() {
            label.push(if number && after_number { '.' } else { ' ' });
        }
        let mut letters = word.chars();
        label.extend(letters.next().into_iter().flat_map(char::to_uppercase));
        label.push_str(letters.as_str());
        after_number = number;
    }
    label + long
}

/// Why a logged request failed, in words. A code not known yet stays readable
/// as it is rather than being hidden.
pub fn request_error(code: &str) -> String {
    match code {
        "client_cancelled" => "Đã huỷ",
        "network_recovery_exhausted" => "Mất mạng quá lâu",
        "upstream_error" | "upstream_http_error" | "server_error" => "Máy chủ báo lỗi",
        "upstream_stream_error" => "Đứt giữa chừng",
        "server_is_overloaded" => "Máy chủ quá tải",
        "model_not_found" => "Không có model này",
        "upstream_connect_timeout" | "upstream_idle_timeout" | "blocking_operation_timeout" => {
            "Quá thời gian chờ"
        }
        "usage_limit_reached" => "Hết hạn mức",
        "route_rate_limit_exceeded" => "Gửi quá nhanh",
        "upstream_unavailable" => "Không nối được máy chủ",
        "service_stopping" => "Dịch vụ đang dừng",
        "deactivated_workspace" => "Workspace đã bị khoá",
        "cyber_policy" => "Bị chặn theo chính sách",
        "invalid_request_error" | "invalid_value" | "unsupported_value" => "Yêu cầu không hợp lệ",
        "empty_response_output" => "Phản hồi rỗng",
        other => return other.replace('_', " "),
    }
    .into()
}

#[cfg(test)]
#[test]
fn a_request_error_reads_as_words() {
    assert_eq!(request_error("client_cancelled"), "Đã huỷ");
    assert_eq!(request_error("brand_new_code"), "brand new code");
}

pub fn message(row: (String, String, String, String, String)) -> Message {
    message_with_media(row, Vec::new())
}

/// What a phone asks for the pictures of a row by: the place of its record,
/// or the number of the row where a computer does not tell more.
fn media_place(row: &Value) -> Option<String> {
    let fixed = row["media_at"].as_u64().map(|at| format!("@{at}"));
    fixed.or_else(|| row["pos"].as_u64().map(|pos| pos.to_string()))
}

/// Build the attachment tiles advertised by the host's compact history wire.
/// The host intentionally sends only counts/names; the opaque reference is
/// resolved by `android_media` after the user opens a tile.
pub fn media_tiles(row: &Value, thread: &str) -> Vec<MediaTile> {
    let Some(pos) = media_place(row) else {
        return Vec::new();
    };
    if uuid::Uuid::parse_str(thread).is_err() {
        return Vec::new();
    }
    let mut out = Vec::new();
    if row["who"] == "Codex" && row.get("tool").is_none() && row.get("communication").is_none() {
        for path in file_links::links(row["text"].as_str().unwrap_or_default())
            .into_iter()
            .take(32)
        {
            if let Some(reference) = linked_images::reference(thread, &path) {
                out.push(MediaTile {
                    kind: "image".into(),
                    ref_id: reference.into(),
                    preview: Default::default(),
                    label: path.rsplit('/').next().unwrap_or("Ảnh").into(),
                });
            }
        }
    }
    let images = row["images"].as_u64().unwrap_or(0).min(256) as usize;
    for index in 0..images {
        out.push(MediaTile {
            kind: "image".into(),
            ref_id: format!("photo:{thread}:{pos}:{index}").into(),
            preview: slint::Image::default(),
            label: if images == 1 {
                "Ảnh".into()
            } else {
                format!("Ảnh {}", index + 1).into()
            },
        });
    }
    if let Some(files) = row["files"].as_array() {
        for (index, item) in files.iter().enumerate().take(256) {
            let Some(name) = item.as_str() else { continue };
            let ext = std::path::Path::new(name)
                .extension()
                .and_then(|v| v.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            if matches!(ext.as_str(), "mp4" | "m4v" | "webm" | "ogv") {
                out.push(MediaTile {
                    kind: "video".into(),
                    ref_id: format!("video:{thread}:{pos}:{index}").into(),
                    preview: slint::Image::default(),
                    label: name.chars().take(160).collect::<String>().into(),
                });
            }
        }
    }
    out
}

pub fn message_with_media(
    mut row: (String, String, String, String, String),
    media: Vec<MediaTile>,
) -> Message {
    let paths = apk_paths(&row.0, &row.1, &row.2);
    let parts = if !row.2.starts_with("action") && !row.2.starts_with("communication") {
        let (text, parts) = prepare_body(&row.0, &row.1);
        row.1 = text;
        parts
    } else {
        Vec::new()
    };
    let mut message = formatted_message(row);
    attach_parts(&mut message, parts);
    attach_apks(&mut message, paths);
    message.media = slint::ModelRc::from(std::rc::Rc::new(slint::VecModel::from(media)));
    message
}
pub fn attach_parts(message: &mut Message, parts: Vec<BodyPart>) {
    if parts.is_empty() {
        return;
    }
    message.parts = ModelRc::from(Rc::new(VecModel::from(
        parts
            .into_iter()
            .filter_map(|part| {
                // The layout supplies inter-block gaps. Keep these separators
                // in the canonical selection string, not as empty visual lines.
                let display = if part.code {
                    part.text.strip_suffix('\n').unwrap_or(&part.text)
                } else {
                    part.text.trim_matches('\n')
                };
                if display.is_empty() && !part.code {
                    return None;
                }
                let leading = if part.code {
                    0
                } else {
                    part.text.len() - part.text.trim_start_matches('\n').len()
                };
                let widths = column_widths(&part.cells, part.columns);
                let rows = diff_rows(&part.language, display).into_iter();
                let rows: Vec<_> = rows
                    .map(|(kind, body)| crate::ToolBlock {
                        kind: kind.into(),
                        body: body.into(),
                        ..Default::default()
                    })
                    .collect();
                Some(MessagePart {
                    rows: ModelRc::from(Rc::new(VecModel::from(rows))),
                    widths: ModelRc::from(Rc::new(VecModel::from(widths))),
                    aligns: ModelRc::from(Rc::new(VecModel::from(part.aligns))),
                    text: display.into(),
                    copy_text: part.copy_text.into(),
                    language: part.language.into(),
                    code: part.code,
                    heading: part.heading,
                    columns: part.columns as i32,
                    cells: ModelRc::from(Rc::new(VecModel::from(
                        part.cells.into_iter().map(Into::into).collect::<Vec<_>>(),
                    ))),
                    offset: part.offset + leading as i32,
                    family: code_family().into(),
                })
            })
            .collect::<Vec<_>>(),
    )));
}
/// The fixed-width font every system already has.
pub fn code_family() -> &'static str {
    if cfg!(windows) {
        "Consolas"
    } else if cfg!(target_os = "macos") {
        "Menlo"
    } else {
        "monospace"
    }
}

/// Beside the title only what the title does not already say.
fn brief(text: &str, title: &str) -> String {
    let text = text.trim();
    let said = title.split_once(" · ").map_or(title, |(_, said)| said);
    // A long question is cut in either place.
    let same = said == text || title == text;
    if same || (text.ends_with('…') && title.starts_with(text.trim_end_matches('…'))) {
        return String::new();
    }
    text.to_owned()
}

/// How to ask for an opened action: byte places here, a row number on a phone.
fn source(meta: &Value) -> String {
    if let Some(call) = meta["call_pos"].as_u64() {
        let outs = meta["outs"].as_array().into_iter().flatten();
        let outs = outs.filter_map(Value::as_u64).map(|at| at.to_string());
        return format!("{call}:{}", outs.collect::<Vec<_>>().join(","));
    }
    meta["source"]
        .as_u64()
        .map(|at| at.to_string())
        .unwrap_or_default()
}

// Startup context can precede the actual notice. Keep the full expanded
// text and preview the last non-empty paragraph on a collapsed event.
fn event_preview(text: &str) -> &str {
    let text = text.trim_end();
    let start = text
        .rfind("\n\n")
        .map(|i| i + 2)
        .into_iter()
        .chain(text.rfind("\r\n\r\n").map(|i| i + 4))
        .max()
        .unwrap_or(0);
    text[start..].trim_start()
}

pub fn formatted_message(
    (mut who, mut text, kind, label, at): (String, String, String, String, String),
) -> Message {
    if kind == "history_remove" {
        return Message {
            media_kind: kind.into(),
            media_label: label.into(),
            update: true,
            ..Default::default()
        };
    }
    if matches!(kind.as_str(), "communication" | "communication_update") {
        let metadata = serde_json::from_str::<Value>(&label).unwrap_or_default();
        let outbound = metadata["direction"] == "outbound";
        let endpoint = |field: &str| {
            metadata[format!("{field}_thread_id")]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| metadata[field].as_str())
                .unwrap_or("")
                .to_owned()
        };
        let automatic = !outbound && metadata["transport"] == "service";
        let related = metadata["related_thread_id"].as_str().filter(|id| {
            automatic
                && metadata["related_label"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty())
                && Some(*id) != metadata["recipient"].as_str()
                && uuid::Uuid::parse_str(id).is_ok()
        });
        let peer = if outbound {
            "recipient_label"
        } else {
            "sender_label"
        };
        let peer_name = metadata[peer]
            .as_str()
            .filter(|s| {
                !s.is_empty() && !s.starts_with("/root") && uuid::Uuid::parse_str(s).is_err()
            })
            .unwrap_or(if metadata["transport"] == "desktop" {
                "Phiên trò chuyện"
            } else if metadata["transport"] == "claude" {
                "Claude"
            } else {
                "Agent"
            });
        return Message {
            communication: true,
            automatic,
            peer_label: if automatic {
                related
                    .and_then(|_| metadata["related_label"].as_str())
                    .unwrap_or("")
                    .into()
            } else {
                peer_name.into()
            },
            // Only the host's resolved thread may open outside the sidebar.
            // Never treat a task path, display name or tool argument as a thread.
            peer_thread: related
                .or_else(|| {
                    metadata[if outbound {
                        "recipient_thread_id"
                    } else {
                        "sender_thread_id"
                    }]
                    .as_str()
                    .filter(|id| {
                        !id.is_empty()
                            && metadata["transport"] == "agent"
                            && uuid::Uuid::parse_str(id).is_ok()
                    })
                })
                .unwrap_or_default()
                .into(),
            // The bridge is a route, not the app that owns the other end.
            app: if automatic {
                i32::from(related.is_some())
            } else {
                match metadata[if outbound {
                    "recipient_app"
                } else {
                    "sender_app"
                }]
                .as_str()
                {
                    Some("claude") => 2,
                    Some("codex") => 1,
                    _ if metadata["transport"] == "claude" => 2,
                    _ if matches!(metadata["transport"].as_str(), Some("desktop" | "bridge"))
                        && !endpoint(if outbound { "recipient" } else { "sender" }).is_empty() =>
                    {
                        1
                    }
                    _ => 0,
                }
            },
            sender: if automatic {
                "".into()
            } else {
                endpoint("sender").into()
            },
            recipient: endpoint("recipient").into(),
            direction: metadata["direction"].as_str().unwrap_or("inbound").into(),
            status: metadata["status"].as_str().unwrap_or("unconfirmed").into(),
            author: who.into(),
            // The folded row has one line for it.
            brief: (if automatic {
                event_preview(&text)
            } else {
                &text
            })
            .split_whitespace()
            .take(40)
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(180)
            .collect::<String>()
            .into(),
            body: text.clone().into(),
            wire_body: text.into(),
            time: time_label(if at.is_empty() {
                metadata["at"].as_str().unwrap_or_default()
            } else {
                &at
            })
            .into(),
            media_kind: "communication".into(),
            media_label: label.into(),
            update: kind == "communication_update",
            ..Default::default()
        };
    }
    if who == "Bạn"
        && let Some(instructions) = history_filter::scheduled_instructions(&text)
    {
        who = "Hẹn giờ".into();
        text = instructions;
    }
    let meta = if matches!(kind.as_str(), "action" | "action_update" | "") && label.starts_with('{')
    {
        serde_json::from_str::<Value>(&label).unwrap_or_default()
    } else {
        Value::Null
    };
    let when = time_label(if at.is_empty() {
        meta["at"].as_str().unwrap_or_default()
    } else {
        &at
    });
    if kind == "action" || kind == "action_update" {
        let key = meta["kind"].as_str().unwrap_or("other");
        let seconds = meta["seconds"]
            .as_f64()
            .filter(|t| t.is_finite() && *t >= 0.)
            .unwrap_or(-1.);
        let detail = meta["detail"].as_str().unwrap_or_default().trim();
        let row = ActionRow {
            id: meta["id"].as_str().unwrap_or_default().into(),
            kind: key.into(),
            title: text.trim().into(),
            detail: if matches!(key, "sleep" | "wait") || detail == text.trim() {
                ""
            } else {
                detail
            }
            .into(),
            elapsed: seconds as f32,
            duration: duration(seconds).into(),
            status: meta["status"].as_str().unwrap_or("unknown").into(),
            failure: meta["failure"].as_str().unwrap_or_default().into(),
            images: Some(&meta["image_pos"])
                .filter(|place| !place.is_null())
                .and(meta["images"].as_u64())
                .unwrap_or(0)
                .min(256) as i32,
            brief: brief(meta["brief"].as_str().unwrap_or_default(), text.trim()).into(),
            source: source(&meta).into(),
            image_pos: match &meta["image_pos"] {
                Value::String(place) => place.into(),
                place => place
                    .as_u64()
                    .map(|at| at.to_string())
                    .unwrap_or_default()
                    .into(),
            },
        };
        let mut m = group(vec![row]);
        m.time = when.into();
        m.update = kind == "action_update";
        return m;
    }
    let wire_body = text.clone();
    let (replies, text) = if who != "Codex" {
        decode_replies(&text).unwrap_or_else(|| (Vec::new(), text))
    } else {
        (Vec::new(), text)
    };
    let replies: Vec<_> = replies
        .into_iter()
        .map(|(quote, answer)| ReplyPair {
            // Quoted from a reply, which shows without its Markdown marks.
            quote: body("Codex", &quote).into(),
            answer: answer.into(),
        })
        .collect();
    // Folded, a scheduled prompt still shows how it starts.
    let peer_label = if who == "Hẹn giờ" {
        let first = text.lines().map(str::trim).find(|line| !line.is_empty());
        first.unwrap_or_default().chars().take(160).collect()
    } else {
        String::new()
    };
    Message {
        peer_label: peer_label.into(),
        author: who.clone().into(),
        body: text.into(),
        wire_body: wire_body.into(),
        replies: ModelRc::from(Rc::new(VecModel::from(replies))),
        time: when.into(),
        media_label: if kind.is_empty() && !label.starts_with('{') {
            String::new()
        } else {
            label
        }
        .into(),
        media_kind: kind.into(),
        media: slint::ModelRc::default(),
        ..Default::default()
    }
}

/// A closed group still says what was done, and an open run what is going on.
fn group_label(rows: &[ActionRow]) -> String {
    let current = rows.iter().rev().find(|row| row.status == "running");
    let mut titles: Vec<&str> = Vec::new();
    let waits = |row: &&ActionRow| matches!(row.kind.as_str(), "wait" | "sleep");
    for row in current.into_iter().chain(
        rows.iter()
            .filter(|row| current.is_none() && !waits(row))
            .chain(rows.iter().filter(|row| current.is_none() && waits(row))),
    ) {
        let title = row.title.as_str();
        if !title.is_empty() && !titles.contains(&title) {
            titles.push(title);
        }
        if titles.len() == 3 {
            break;
        }
    }
    let count = format!("{} thao tác", rows.len());
    if titles.is_empty() {
        count
    } else {
        format!("{count} · {}", titles.join(", "))
    }
}

fn group(rows: Vec<ActionRow>) -> Message {
    let known = rows.iter().filter(|x| x.elapsed >= 0.).count();
    let total = rows.iter().map(|x| x.elapsed.max(0.) as f64).sum();
    let elapsed = if known == 0 {
        String::new()
    } else {
        duration(total)
    };
    let status = if rows.iter().any(|r| r.status == "failed") {
        "failed"
    } else if rows.iter().any(|r| r.status == "running") {
        "running"
    } else if rows.iter().any(|r| r.status == "ok") {
        // Some tools return no success marker. With nothing running and
        // nothing failed, one such result must not hide that the group ended.
        "ok"
    } else {
        "unknown"
    };
    Message {
        body: group_label(&rows).into(),
        duration: elapsed.into(),
        status: status.into(),
        actions: ModelRc::from(Rc::new(VecModel::from(rows))),
        ..Default::default()
    }
}

/// Two action groups with nothing visible between them are one group.
fn join(left: &Message, right: &Message) -> Option<Message> {
    (left.actions.row_count() > 0 && right.actions.row_count() > 0).then(|| {
        let mut joined = group(left.actions.iter().chain(right.actions.iter()).collect());
        joined.time = left.time.clone();
        joined
    })
}

/// A page can start in the middle of one run of actions. Join its two halves
/// before counting the inserted rows. A closed group keeps its height; one the
/// reader has unfolded would push the text being read, so it stays separate.
#[allow(dead_code)]
pub fn seam(ui: &crate::App, page: &mut Vec<Message>) {
    let unfolded = slint::ComponentHandle::global::<crate::Motion>(ui).get_unfolded();
    join_seam(&ui.get_messages(), page, &unfolded);
}

#[allow(dead_code)]
fn join_seam(model: &slint::ModelRc<Message>, page: &mut Vec<Message>, unfolded: &str) {
    if let Some(first) = model.row_data(0)
        && !first
            .actions
            .iter()
            .any(|action| !action.id.is_empty() && unfolded.contains(action.id.as_str()))
        && let Some(joined) = page.last().and_then(|last| join(last, &first))
    {
        page.pop();
        model.set_row_data(0, joined);
    }
}

/// Closes the open run of actions, continuing a group that is already last.
fn close(result: &mut Vec<Message>, pending: &mut Vec<ActionRow>) {
    if pending.is_empty() {
        return;
    }
    let next = group(std::mem::take(pending));
    match result.last().and_then(|last| join(last, &next)) {
        Some(joined) => *result.last_mut().unwrap() = joined,
        None => result.push(next),
    }
}

pub fn grouped(rows: impl IntoIterator<Item = Message>) -> Vec<Message> {
    let mut result = Vec::new();
    let mut pending = Vec::new();
    for row in rows {
        if row.media_kind == "history_remove" {
            close(&mut result, &mut pending);
            if let Some(index) = result
                .iter()
                .rposition(|old: &Message| same_source(&old.media_label, &row.media_label))
            {
                result.remove(index);
                if index > 0
                    && index < result.len()
                    && let Some(joined) = join(&result[index - 1], &result[index])
                {
                    result[index - 1] = joined;
                    result.remove(index);
                }
            } else {
                result.push(row);
            }
            continue;
        }
        if row.actions.row_count() > 0 && !row.update {
            pending.extend(row.actions.iter());
            continue;
        }
        close(&mut result, &mut pending);
        result.push(row);
    }
    close(&mut result, &mut pending);
    result
}

pub fn append(model: &ModelRc<Message>, row: &Message) -> bool {
    if row.media_kind == "history_remove" {
        for index in (0..model.row_count()).rev() {
            if model
                .row_data(index)
                .is_some_and(|old| same_source(&old.media_label, &row.media_label))
            {
                let _ = model.remove_row(index);
                if let Some(before) = index.checked_sub(1)
                    && let (Some(left), Some(right)) =
                        (model.row_data(before), model.row_data(index))
                    && let Some(joined) = join(&left, &right)
                {
                    model.set_row_data(before, joined);
                    let _ = model.remove_row(index);
                }
                break;
            }
        }
        return true;
    }
    if row.communication && row.update {
        let id = serde_json::from_str::<Value>(row.media_label.as_str())
            .ok()
            .and_then(|v| {
                v["id"]
                    .as_str()
                    .filter(|id| !id.is_empty())
                    .map(str::to_owned)
            });
        if let Some(id) = id {
            for index in (0..model.row_count()).rev() {
                if let Some(previous) = model.row_data(index)
                    && previous.communication
                    && serde_json::from_str::<Value>(previous.media_label.as_str())
                        .ok()
                        .is_some_and(|v| v["id"] == id)
                {
                    let mut updated = row.clone();
                    updated.update = false;
                    model.set_row_data(index, updated);
                    return true;
                }
            }
        }
        return true;
    }
    if row.update {
        for i in (0..model.row_count()).rev() {
            let Some(m) = model.row_data(i) else { continue };
            if m.actions.row_count() == 0 {
                continue;
            }
            let mut group_rows = m.actions.iter().collect::<Vec<_>>();
            let mut changed = false;
            for patch in row.actions.iter().filter(|p| !p.id.is_empty()) {
                if let Some(item) = group_rows.iter_mut().find(|x| x.id == patch.id)
                    && *item != patch
                {
                    // Late results can refine the icon, title and detail even
                    // when a previous snapshot already had the final duration.
                    *item = patch;
                    changed = true;
                }
            }
            if changed {
                let mut updated = group(group_rows);
                updated.time = m.time;
                model.set_row_data(i, updated);
                break;
            }
        }
        return true;
    }
    if row.actions.row_count() > 0
        && let Some(i) = settled(model).checked_sub(1)
        && let Some(last) = model.row_data(i)
        && last.actions.row_count() > 0
    {
        model.set_row_data(
            i,
            group(last.actions.iter().chain(row.actions.iter()).collect()),
        );
        return true;
    }
    false
}

/// How many rows are part of the history. After them stands what was just sent and is not in the
/// history yet.
pub fn settled(model: &ModelRc<Message>) -> usize {
    (0..model.row_count())
        .rev()
        .find(|&i| model.row_data(i).is_some_and(|m| !m.local_echo))
        .map_or(0, |i| i + 1)
}

/// A message of the person's as the chat shows it.
pub fn sent(text: &str) -> Message {
    let none = String::new;
    formatted_message(("Bạn".into(), text.to_owned(), none(), none(), none()))
}

/// Whether a row of the history is what was sent. On its way a message gains a list of its files
/// and whole paths for its links, and loses blank ends: only what the person wrote is compared.
pub fn same_message(sent: &Message, row: &Message) -> bool {
    fn words(m: &Message) -> String {
        let mut said = m.wire_body.as_str();
        if said
            .trim_start()
            .starts_with("# Files mentioned by the user:")
            && let Some((_, asked)) = said.split_once("## My request:")
        {
            said = asked;
        }
        let mut all = String::new();
        let mut add = |part: &str| {
            let mut rest = part;
            while let Some((before, link)) = rest.split_once("](") {
                all.push_str(before);
                rest = link.split_once(')').map_or("", |(_, after)| after);
            }
            all.push_str(rest);
        };
        match decode_replies(said) {
            Some((pairs, body)) => {
                for (quote, answer) in &pairs {
                    add(quote);
                    add(answer);
                }
                add(&body);
            }
            None => add(said),
        }
        all.retain(|c| !c.is_whitespace() && c != '`');
        all
    }
    sent.author == row.author && words(sent) == words(row)
}

/// Puts a new row of the history in its place; true when the list grew by it. What the chat does
/// while a message waits comes before that message, and the message itself, once it is part of the
/// history, takes the place of what was shown for it.
pub fn arrive(model: &ModelRc<Message>, row: Message) -> bool {
    if append(model, &row) {
        return false;
    }
    let end = settled(model);
    let mut echo = None;
    if end < model.row_count()
        && row.author == "Bạn"
        && !row.communication
        && !row.automatic
        && !row.local_echo
        && let Ok(meta) = serde_json::from_str::<Value>(&row.media_label)
        && let Some(op) = meta["message_id"].as_str().filter(|op| !op.is_empty())
    {
        echo = (end..model.row_count()).find(|&i| {
            model
                .row_data(i)
                .is_some_and(|m| m.local_echo && m.queue_id == op)
        });
    }
    let echo = echo.or_else(|| {
        (end..model.row_count()).find(|&i| {
            model
                .row_data(i)
                .is_some_and(|m| crate::composer::matches_echo(&m, &row))
        })
    });
    match echo {
        Some(i) if i == end => model.set_row_data(i, row),
        _ => {
            if let Some(i) = echo {
                let _ = model.remove_row(i);
            }
            let _ = model.insert_row(end, row);
        }
    }
    echo.is_none()
}

fn same_source(left: &str, right: &str) -> bool {
    let parse = |raw: &str| {
        serde_json::from_str::<Value>(raw)
            .ok()
            .and_then(|v| v["source_pos"].as_u64())
    };
    parse(left).is_some_and(|offset| parse(right) == Some(offset))
}

#[cfg(test)]
mod reply_tests {
    use super::*;
    #[test]
    fn linked_image_tiles_preserve_file_actions_and_only_use_assistant_prose() {
        let thread = "00000000-0000-4000-8000-000000000071";
        let text = "[Ảnh gameplay](/D:/Temp/sample-output/screen.png)";
        let row = serde_json::json!({"who":"Codex","text":text,"pos":5});
        let tiles = media_tiles(&row, thread);
        assert_eq!(tiles.len(), 1);
        assert_eq!(tiles[0].kind, "image");
        assert!(linked_images::parse(tiles[0].ref_id.as_str()).is_some());
        let message = message_with_media(
            (
                "Codex".into(),
                text.into(),
                String::new(),
                String::new(),
                String::new(),
            ),
            tiles,
        );
        assert_eq!(message.media.row_count(), 1);
        assert_eq!(
            message.apks.row_count(),
            1,
            "keep Open location/download fallback"
        );
        for row in [
            serde_json::json!({"who":"Bạn","text":text,"pos":5}),
            serde_json::json!({"who":"Codex","text":text,"pos":5,"tool":{}}),
            serde_json::json!({"who":"Codex","text":text,"pos":5,"communication":{}}),
            serde_json::json!({"who":"Codex","text":text}),
            serde_json::json!({"who":"Codex","text":"[web](https://example.com/a.png)","pos":5}),
            serde_json::json!({"who":"Codex","text":format!("```\n{text}\n```"),"pos":5}),
        ] {
            assert!(media_tiles(&row, thread).is_empty(), "{row}");
        }
    }
    #[test]
    fn a_message_is_known_again_after_what_sending_does_to_it() {
        let quoted = encode_replies(&[("• [a](b.md)".into(), "sai".into())], "");
        let files = "# Files mentioned by the user:\n\n## a.png: C:\\a.png\n\n## My request:\n";
        for (said, kept) in [
            (quoted.clone(), quoted.trim().to_owned()),
            (quoted.clone(), quoted.replace("b.md", "/x/b.md")),
            ("xem đi".into(), format!("{files}xem đi")),
            (quoted.clone(), format!("{files}{quoted}")),
            ("/tmp/a là gì\n".into(), "`/tmp/a` là gì".into()),
        ] {
            assert!(same_message(&sent(&said), &sent(&kept)), "{kept}");
            let model = crate::history_model::new(vec![]);
            let mut echo = sent(&said);
            echo.local_echo = true;
            model.insert_row(0, echo).unwrap();
            assert!(!arrive(&model, sent(&kept)));
            assert_eq!(model.row_count(), 1);
        }
        assert!(!same_message(&sent("một"), &sent("hai")));
        assert!(!same_message(&sent(&quoted), &sent("sai")));
        assert_eq!(sent(&quoted).replies.row_count(), 1);
    }
    #[test]
    fn what_was_sent_waits_below_what_the_chat_does_and_shows_once() {
        let row = |author: &str, body: &str, kind: &str| {
            message((
                author.into(),
                body.into(),
                kind.into(),
                serde_json::json!({"id":body,"kind":"read","status":"ok"}).to_string(),
                String::new(),
            ))
        };
        let sent = |body: &str| {
            let mut m = message((
                "Bạn".into(),
                body.into(),
                String::new(),
                String::new(),
                String::new(),
            ));
            m.local_echo = true;
            m
        };
        let real = |body: &str| {
            let mut m = sent(body);
            m.local_echo = false;
            m
        };
        let model = crate::history_model::new(grouped([row("Codex", "a", "action")]));
        let shown = || {
            model
                .iter()
                .map(|m| {
                    let actions: String = m.actions.iter().map(|a| a.id.to_string()).collect();
                    let echo = if m.local_echo { "?" } else { "" };
                    format!(
                        "{actions}{}{echo}",
                        if actions.is_empty() { &m.body } else { "" }
                    )
                })
                .collect::<Vec<_>>()
        };
        for body in ["one", "two"] {
            let end = model.row_count();
            model.insert_row(end, sent(body)).unwrap();
        }
        let action = |id| grouped([row("Codex", id, "action")]).remove(0);
        assert!(!arrive(&model, action("b")));
        assert_eq!(shown(), ["ab", "one?", "two?"]);
        assert!(arrive(&model, row("Codex", "text", "")));
        assert!(arrive(&model, action("c")));
        assert_eq!(shown(), ["ab", "text", "c", "one?", "two?"]);
        assert!(!arrive(&model, real("two")));
        assert_eq!(shown(), ["ab", "text", "c", "two", "one?"]);
        assert!(!arrive(&model, real("one")));
        assert!(arrive(&model, real("one")));
        assert_eq!(shown(), ["ab", "text", "c", "two", "one", "one"]);
    }
    #[test]
    fn a_run_split_by_a_page_edge_is_one_group_unless_it_is_unfolded() {
        let row = |id: &str, kind: &str| {
            message((
                "Codex".into(),
                id.into(),
                kind.into(),
                serde_json::json!({"id":id,"kind":"read","status":"ok"}).to_string(),
                String::new(),
            ))
        };
        let load = |unfolded: &str| {
            let model =
                crate::history_model::new(grouped([row("c", "action"), row("d", "action")]));
            let mut page = grouped([row("text", ""), row("a", "action"), row("b", "action")]);
            join_seam(&model, &mut page, unfolded);
            crate::history_model::prepend(&model, page)
                .iter()
                .map(|m| {
                    m.actions
                        .iter()
                        .map(|a| a.id.to_string())
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(load(""), ["", "abcd"]);
        assert_eq!(load("|c"), ["", "ab", "cd"]);
    }
    #[test]
    fn action_result_refreshes_details_even_if_duration_and_status_are_unchanged() {
        let action = |id: &str, label: &str, kind: &str, detail: &str, update: bool| {
            message((
                "Codex".into(),
                label.into(),
                if update { "action_update" } else { "action" }.into(),
                serde_json::json!({"id":id,"kind":kind,"detail":detail,"seconds":1.2,"status":"ok"}).to_string(),
                String::new(),
            ))
        };
        let model = crate::history_model::new(grouped([
            action("one", "Đọc tệp", "read", "", false),
            action("two", "Chạy mã", "code", "", false),
        ]));
        let update = action("two", "Đã nhận 1 ảnh", "image", "Hoàn tất", true);
        for _ in 0..2 {
            assert!(append(&model, &update));
            assert_eq!(model.row_count(), 1);
            let row = model.row_data(0).unwrap();
            assert_eq!(row.actions.row_count(), 2);
            assert_eq!(row.actions.row_data(0).unwrap().title, "Đọc tệp");
            let changed = row.actions.row_data(1).unwrap();
            assert_eq!(changed.title, "Đã nhận 1 ảnh");
            assert_eq!(changed.detail, "Hoàn tất");
            assert_eq!(changed.kind, "image");
            assert_eq!(row.status, "ok");
        }
    }

    #[test]
    fn a_closed_group_names_its_work_and_an_open_one_the_current_step() {
        let rows = |list: &[(&str, &str, &str)]| {
            list.iter()
                .map(|(title, kind, status)| ActionRow {
                    title: (*title).into(),
                    kind: (*kind).into(),
                    status: (*status).into(),
                    ..Default::default()
                })
                .collect::<Vec<_>>()
        };
        let mut list = vec![
            ("Chờ phiên 22590", "wait", "ok"),
            ("Chạy mã Python", "code", "ok"),
            ("Chạy mã Python", "code", "ok"),
            ("Đọc · config.rs", "read", "ok"),
        ];
        assert_eq!(
            group_label(&rows(&list)),
            "4 thao tác · Chạy mã Python, Đọc · config.rs, Chờ phiên 22590"
        );
        list.push(("Build Rust", "build", "running"));
        assert_eq!(group_label(&rows(&list)), "5 thao tác · Build Rust");
        assert_eq!(duration(0.), "");
        assert_eq!(duration(0.27), "270 ms");
        assert_eq!(latency(33_044), "33.0 s");
    }

    #[test]
    fn removing_the_only_row_between_two_action_groups_joins_them() {
        let action = |id: &str, status: &str| {
            message((
                "Codex".into(),
                id.into(),
                "action".into(),
                serde_json::json!({"id":id,"kind":"read","seconds":1.,"status":status}).to_string(),
                String::new(),
            ))
        };
        let text = |kind: &str| {
            message((
                "Codex".into(),
                "internal summary".into(),
                kind.into(),
                "{\"source_pos\":100}".into(),
                String::new(),
            ))
        };
        // The same when the whole history, removal included, loads at once.
        for tail in [vec![], vec![action("three", "ok")]] {
            let count = 2 + tail.len();
            let mut rows = vec![
                action("one", "ok"),
                text(""),
                action("two", "unknown"),
                text("history_remove"),
            ];
            rows.extend(tail);
            let rows = grouped(rows);
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].actions.row_count(), count);
        }
        let model = crate::history_model::new(grouped([
            action("one", "ok"),
            text(""),
            action("two", "unknown"),
        ]));
        assert_eq!(model.row_count(), 3);
        assert!(append(&model, &text("history_remove")));
        assert_eq!(model.row_count(), 1);
        let row = model.row_data(0).unwrap();
        assert_eq!(row.actions.row_count(), 2);
        assert_eq!(row.status, "ok");
    }

    #[test]
    fn compaction_arriving_in_next_batch_removes_only_the_matching_desktop_row() {
        let initial = message((
            "Codex".into(),
            "internal summary".into(),
            "".into(),
            "{\"source_pos\":100}".into(),
            "".into(),
        ));
        let real = message((
            "Bạn".into(),
            "real text".into(),
            "".into(),
            "{\"source_pos\":200}".into(),
            "".into(),
        ));
        let model = crate::history_model::new(vec![initial, real]);
        let deletion = formatted_message((
            "".into(),
            "".into(),
            "history_remove".into(),
            "{\"source_pos\":100}".into(),
            "".into(),
        ));
        assert!(append(&model, &deletion));
        assert_eq!(model.row_count(), 1);
        assert_eq!(model.row_data(0).unwrap().body, "real text");
    }
    #[test]
    fn runtime_annotations_disappear_only_from_assistant_prose_not_user_or_code() {
        let raw = ":codex-annotation{index=\"2\" id=\"check\"}";
        assert_eq!(prepare_body("Bạn", raw).0, raw);
        assert_eq!(prepare_body("Codex", &format!("A{raw}B")).0, "AB");
        assert!(prepare_body("Codex", &format!("`{raw}`")).0.contains(raw));
        assert!(
            prepare_body("Codex", &format!("```text\n{raw}\n```"))
                .0
                .contains(raw)
        );
    }
    #[test]
    fn hidden_markup_leaves_no_empty_lines() {
        let mark = ":codex-annotation{index=\"1\" id=\"c2-a\"}";
        for raw in [
            format!("{mark}\n\n**A** b\n\nC"),
            format!("{mark}\nA b\n\nC"),
            format!("A b\n\n{mark}\n\nC"),
            format!("A b\n{mark}\n\nC\n\n{mark}"),
            format!("# {mark}\n\nA b\n\nC"),
            "<x-hidden>\n\nA b\n\nC".into(),
        ] {
            assert_eq!(prepare_body("Codex", &raw).0, "A b\n\nC", "{raw}");
        }
        assert_eq!(prepare_body("Codex", "A\nB  \nC").0, "A\nB\nC");
        let (text, parts) = prepare_body("Codex", &format!("{mark}\n\n```sh\nls\n```\nB"));
        assert!(text.starts_with("ls"));
        assert!(parts[0].code);
    }
    #[test]
    fn concrete_wire_tool_summaries_survive_legacy_generic_wrappers() {
        for summary in [
            "Build Rust · claudex-native-ui",
            "Chạy · search.py",
            "Đọc nhật ký · 8 dòng cuối",
            "Đọc · config.rs",
        ] {
            let row = serde_json::json!({"text":format!("Chạy lệnh · {summary}"),"tool":"shell","status":"ok"});
            assert_eq!(wire(&row).unwrap().1, summary);
        }
        let already_safe = "Đọc nhật ký · 8 dòng cuối";
        assert_eq!(
            wire(&serde_json::json!({"text":already_safe,"tool":"read"}))
                .unwrap()
                .1,
            already_safe
        );
        for description in [
            "Chạy · C:/private/script.py",
            "Đọc · access_token.json",
            "Build Rust · abcdefghijklmnopqrstuvwx1234567890ABCDEFG",
            "await eval(load('run'))(`$d='C:/private'; python -B script.py --token private-value`)",
        ] {
            let title = wire(
                &serde_json::json!({"text":format!("Chạy lệnh · {description}"),"tool":"shell"}),
            )
            .unwrap()
            .1;
            for hidden in [
                "C:/private",
                "script.py",
                "access_token",
                "abcdefghijklmnopqrstuvwx1234567890ABCDEFG",
                "eval(",
                "private-value",
            ] {
                assert!(
                    !title.contains(hidden),
                    "unsafe legacy description leaked: {title}"
                );
            }
        }
    }

    #[test]
    fn real_scheduled_instructions_render_without_transport_wrapper() {
        let raw = "<external_automation_run><id>private</id><instructions>Đọc và kiểm\nsecond line</instructions></external_automation_run>";
        let row = serde_json::json!({"who":"Bạn","text":raw});
        let message = message(wire(&row).unwrap());
        assert_eq!(message.author, "Hẹn giờ");
        assert_eq!(message.body, "Đọc và kiểm\nsecond line");
        let literal = format!("Example:\n{raw}");
        assert_eq!(
            message_with_media(
                (
                    "Bạn".into(),
                    literal.clone(),
                    "".into(),
                    "".into(),
                    "".into()
                ),
                vec![]
            )
            .body,
            literal
        );
    }
    #[test]
    fn automation_is_not_a_chat_and_only_a_resolved_reference_can_open() {
        let target = "00000000-0000-4000-8000-000000000003";
        let mut meta = serde_json::json!({"transport":"service","direction":"inbound",
            "sender_label":"Claudex","sender":"borrowed","sender_app":"codex","recipient":"here"});
        let render = |meta: &serde_json::Value| {
            let row = serde_json::json!({"who":"Tin nhận","text":"Context\r\n\r\nFinished checking","communication":meta});
            message(wire(&row).unwrap())
        };
        let plain = render(&meta);
        assert!(plain.automatic && plain.sender.is_empty() && plain.peer_thread.is_empty());
        assert_eq!(plain.app, 0);
        assert_eq!(plain.peer_label, "");
        assert_eq!(plain.brief, "Finished checking");
        assert!(plain.body.contains("Context"));
        meta["related_thread_id"] = serde_json::json!(target);
        meta["related_label"] = serde_json::json!("Worker title");
        let linked = render(&meta);
        assert!(linked.automatic && linked.sender.is_empty());
        assert_eq!(linked.app, 1);
        assert_eq!(linked.peer_thread, target);
        assert_eq!(linked.peer_label, "Worker title");
        meta["recipient"] = serde_json::json!(target);
        assert!(render(&meta).peer_thread.is_empty());
    }

    #[test]
    fn peer_badge_uses_the_other_end_in_both_directions() {
        for (direction, app, expected) in [
            ("inbound", "codex", 1),
            ("outbound", "codex", 1),
            ("inbound", "claude", 2),
            ("outbound", "claude", 2),
        ] {
            let mut meta = serde_json::json!({"transport":"bridge","direction":direction,"sender":"a","recipient":"b"});
            meta[if direction == "inbound" {
                "sender_app"
            } else {
                "recipient_app"
            }] = serde_json::json!(app);
            let row = serde_json::json!({"who":"Chat","text":"hello","communication":meta});
            assert_eq!(message(wire(&row).unwrap()).app, expected);
        }
        let unknown = serde_json::json!({"who":"Chat","text":"hello","communication":{"transport":"bridge","direction":"inbound","sender":""}});
        assert_eq!(message(wire(&unknown).unwrap()).app, 0);
    }
    #[test]
    fn communication_wire_preserves_body_metadata_and_never_groups_as_action() {
        let metadata = serde_json::json!({"id":"peer-1","sender":"root","recipient":"worker","direction":"outbound","status":"unconfirmed"});
        let input = serde_json::json!({"who":"Codex","text":"  # raw\n\nsecond  ","communication":metadata});
        let first = message(wire(&input).unwrap());
        assert!(first.communication);
        assert_eq!(first.sender, "root");
        assert_eq!(first.recipient, "worker");
        assert_eq!(first.body, "  # raw\n\nsecond  ");
        assert_eq!(first.actions.row_count(), 0);
        assert_eq!(grouped([first.clone(), first]).len(), 2);
    }
    #[test]
    fn communication_failure_update_keeps_one_independent_message() {
        let initial = serde_json::json!({"who":"Chưa xác nhận gửi","text":"payload","communication":{"id":"call-2","sender":"a","recipient":"b","direction":"outbound","status":"unconfirmed"}});
        let model = crate::history_model::new(vec![message(wire(&initial).unwrap())]);
        let mut failed = initial.clone();
        failed["communication"]["status"] = serde_json::json!("failed");
        failed["communication_update"] = serde_json::json!(true);
        assert!(append(&model, &message(wire(&failed).unwrap())));
        assert_eq!(model.row_count(), 1);
        assert_eq!(model.row_data(0).unwrap().status, "failed");
        assert_eq!(model.row_data(0).unwrap().actions.row_count(), 0);
    }

    #[test]
    fn unfenced_messages_keep_the_existing_plain_surface() {
        assert_eq!(
            prepare_body("Codex", "A **bold** word.\n"),
            ("A bold word.".into(), Vec::new())
        );
        let input = "```rust\nlet untouched = true;\n```";
        assert_eq!(prepare_body("Bạn", input), (input.into(), Vec::new()));
        assert_eq!(prepare_body("Bạn", "  xin chào à?\n\n").0, "  xin chào à?");
    }

    #[test]
    fn fenced_parts_preserve_prose_unicode_offsets_and_full_code_copy() {
        let (text, parts) = prepare_body(
            "Codex",
            "Tiếng Việt 🐈\n\n```rust\nlet x = \"đẹp\";\n```\n\nAfter `code`.\n\n~~~text\n  last  \n~~~",
        );
        assert_eq!(
            text,
            "Tiếng Việt 🐈\n\nlet x = \"đẹp\";\n\nAfter code.\n\n  last"
        );
        assert_eq!(
            parts.iter().map(|p| p.text.as_str()).collect::<String>(),
            text
        );
        for part in &parts {
            let offset = part.offset as usize;
            assert_eq!(
                text.get(offset..offset + part.text.len()),
                Some(part.text.as_str())
            );
        }
        let code: Vec<_> = parts.iter().filter(|part| part.code).collect();
        assert_eq!(code.len(), 2);
        assert_eq!(code[0].language, "rust");
        assert_eq!(code[0].copy_text, "let x = \"đẹp\";\n");
        assert_eq!(code[1].copy_text, "  last  \n");
        assert_eq!(code[1].text, "  last");
    }

    #[test]
    fn diffs_and_table_columns_are_laid_out() {
        let rows = diff_rows("diff", "--- a\n+++ b\n@@ -1 +1 @@\n one\n-two\n+2\n+3");
        let kinds: Vec<_> = rows.iter().map(|row| row.0).collect();
        assert_eq!(kinds, ["gap", "same", "del", "add"]);
        assert_eq!(rows[3].1, "2\n3");
        assert!(diff_rows("rust", "+1").is_empty());
        let (_, parts) = prepare_body("Codex", "|Tên|Số|\n|---|--:|\n|Một tên khá dài|4|");
        let table = parts.iter().find(|part| part.columns > 0).unwrap();
        assert_eq!(table.aligns, [0, 2]);
        let widths = column_widths(&table.cells, 2);
        assert!(widths[0] > 3. * widths[1], "{widths:?}");
        // The long note leaves the short column room for its whole word.
        let cells = [
            "Máy",
            "Ghi chú",
            "Windows",
            "chạy hai giây trên máy đang rất bận",
        ];
        let widths = column_widths(&cells.map(String::from), 2);
        assert_eq!(widths, [8., 28.]);
        assert!(column_widths(&[], 0).is_empty());
    }
    #[test]
    fn headings_tables_and_numbered_lists_keep_their_structure() {
        let (text, parts) = prepare_body(
            "Codex",
            "# Kết quả\n\nXong.\n\n| Máy | Test |\n|---|---|\n| Win | **42** |\n\n3. Một\n4. Hai\n   - Con",
        );
        assert_eq!(
            text,
            "Kết quả\nXong.\n\nMáy\tTest\nWin\t42\n\n3. Một\n4. Hai\n    • Con"
        );
        assert_eq!((parts[0].heading, parts[0].text.as_str()), (1, "Kết quả"));
        let table = parts.iter().find(|part| part.columns > 0).unwrap();
        assert_eq!(table.columns, 2);
        assert_eq!(table.cells, ["Máy", "Test", "Win", "42"]);
        for part in &parts {
            let offset = part.offset as usize;
            assert_eq!(&text[offset..offset + part.text.len()], part.text);
        }
    }

    #[test]
    fn unclosed_and_empty_fences_remain_code_blocks() {
        let (_, parts) = prepare_body("Codex", "```js\nconst x = 1;\n");
        assert_eq!(parts[0].copy_text, "const x = 1;\n");
        let (text, parts) = prepare_body("Codex", "```\n```\n");
        assert!(text.is_empty());
        assert!(parts[0].code);
        assert!(parts[0].copy_text.is_empty());
    }

    #[test]
    fn composer_pairs_round_trip_without_changing_text() {
        let pairs = vec![
            (
                "Tiếng Việt 🐈\n</response-annotations>".into(),
                "  Đáp án\n".into(),
            ),
            ("Câu hai".into(), String::new()),
        ];
        let body = "\n  Tin nhắn riêng\n";
        let wire = encode_replies(&pairs, body);
        assert!(wire.contains("\\u003c/response-annotations>"));
        assert_eq!(decode_replies(&wire), Some((pairs, body.into())));
        assert_eq!(encode_replies(&[], body), body);
    }

    #[test]
    fn malformed_and_ordinary_messages_stay_literal() {
        for text in [
            "A quotation, then an answer",
            "# Response annotations:\n<response-annotations>\n[]",
            "# Response annotations:\n<response-annotations>\n[{\"text\":42,\"annotation\":\"x\"}]\n</response-annotations>\n\n## My request:\nx",
        ] {
            assert!(decode_replies(text).is_none());
            assert_eq!(preview_text(text), text);
        }
    }

    #[test]
    fn older_display_blocks_keep_pairs_and_independent_body() {
        let blocks = serde_json::json!([
            [true, "Quote one"],
            [false, "Answer one"],
            [true, "Quote two"],
            [false, "Answer two"],
            [false, "Independent message"]
        ]);
        let wire = replies_from_blocks(&blocks).unwrap();
        assert_eq!(
            decode_replies(&wire),
            Some((
                vec![
                    ("Quote one".into(), "Answer one".into()),
                    ("Quote two".into(), "Answer two".into()),
                ],
                "Independent message".into(),
            ))
        );
        assert_eq!(
            preview_text(&wire),
            "Quote one\nAnswer one\nQuote two\nAnswer two\nIndependent message"
        );
    }

    #[test]
    fn model_ids_read_as_names() {
        for (id, name) in [
            ("claude-haiku-5-5", "Haiku 5.5"),
            ("claude-opus-5", "Opus 5"),
            ("claude-haiku-4-5-20251001", "Haiku 4.5"),
            ("claude-sonnet-5-6[1m]", "Sonnet 5.6 1M"),
            ("claude-3-5-sonnet-20241022", "3.5 Sonnet"),
            ("Haiku 5.5", "Haiku 5.5"),
            ("gpt-6.1-sol", "Sol 6.1"),
            ("gpt-6.3-astra", "Astra 6.3"),
            ("GPT 6.3 Astra", "Astra 6.3"),
            ("GPT-6.3 Astra", "Astra 6.3"),
            ("Astra 6.3", "Astra 6.3"),
            ("gpt-6.2-terra", "Terra 6.2"),
            ("gpt-6-luna", "Luna 6"),
            ("gpt-5.5-codex", "Codex 5.5"),
            ("gpt-6.1", "GPT 6.1"),
            ("gpt-5-mini", "GPT 5 Mini"),
        ] {
            assert_eq!(super::model_label(id), name);
        }
    }
}
