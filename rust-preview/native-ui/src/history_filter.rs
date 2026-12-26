//! Presentation-only protocol recognition. Ordinary prose and fenced examples
//! are never hidden because they contain a heading or a tag-like substring.

// Compaction strips complete memory citations even from fenced snippets.
// Normalize the comparison only. Never edit examples inside ordinary messages.
fn comparison_text(input: &str) -> std::borrow::Cow<'_, str> {
    const START: &str = "<oai-mem-citation>";
    const END: &str = "</oai-mem-citation>";
    let mut output = String::new();
    let mut rest = input;
    while let Some((before, tail)) = rest.split_once(START) {
        let Some((body, after)) = tail.split_once(END) else {
            break;
        };
        if body.contains(START) {
            break;
        }
        output.push_str(before);
        rest = after;
    }
    if rest.len() == input.len() {
        return std::borrow::Cow::Borrowed(input);
    }
    output.push_str(rest);
    std::borrow::Cow::Owned(output)
}

pub fn handoff_matches(compacted: &str, previous: &str) -> bool {
    if matches_summary(compacted, previous) {
        return true;
    }
    let old = comparison_text(previous);
    let new = comparison_text(compacted);
    (old.len() != previous.len() || new.len() != compacted.len()) && matches_summary(&new, &old)
}

fn matches_summary(compacted: &str, previous: &str) -> bool {
    let previous = previous.trim_end();
    let compacted = compacted.trim_end();
    if previous.is_empty() {
        return false;
    }
    if compacted.ends_with(previous) {
        return true;
    }
    const MIN_PREFIX: usize = 256;
    let prefix = previous.chars().take(MIN_PREFIX).collect::<String>();
    let previous_len = previous.chars().count();
    if previous_len < MIN_PREFIX {
        return false;
    }
    for (start, _) in compacted.match_indices(&prefix) {
        let remainder = &compacted[start..];
        if previous.starts_with(remainder) {
            return true;
        }
        // The provider can shorten the copy in compacted.message and finish
        // its last line differently. This check is used ONLY beside an actual
        // compacted record, never as a keyword filter on a visible message.
        let common = previous
            .chars()
            .zip(remainder.chars())
            .take_while(|(a, b)| a == b)
            .count();
        let rest = remainder.chars().count().saturating_sub(common);
        if common >= 512
            && common.saturating_mul(100) >= previous_len.saturating_mul(95)
            && rest <= 32
        {
            return true;
        }
    }
    false
}

/// Only the complete app-generated scheduling envelope is unwrapped. A real
/// user quoting its tags, an incomplete example, or extra prose stays literal.
pub fn scheduled_instructions(input: &str) -> Option<String> {
    let input = input.trim();
    let within = |tag: &str| {
        let inner = input.strip_prefix(&format!("<{tag}>"))?;
        inner.strip_suffix(&format!("</{tag}>"))
    };
    let inner = within("external_automation_run").or_else(|| within("heartbeat"))?;
    let (before, rest) = inner.split_once("<instructions>")?;
    let (instructions, after) = rest.rsplit_once("</instructions>")?;
    if before.contains("<instructions>")
        || after.contains("</instructions>")
        || instructions.trim().is_empty()
    {
        return None;
    }
    Some(
        instructions
            .trim()
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&#x27;", "'")
            .replace("&#39;", "'")
            .replace("&amp;", "&"),
    )
}

/// What the assistant wrote for a person to read. Drops the blocks addressed
/// to the desktop app: a trailing memory citation, a heartbeat's envelope and
/// lines that are one `::directive{...}`. Fenced examples stay as written.
pub fn assistant_prose(input: &str) -> String {
    const CITE: &str = "<oai-mem-citation>";
    const CITE_END: &str = "</oai-mem-citation>";
    if !input.contains(CITE) && !input.contains("<heartbeat>") && !input.contains("::") {
        return input.to_owned();
    }
    let mut kept = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    let mut citing = false;
    let mut changed = false;
    for line in input.lines() {
        let trimmed = line.trim();
        let mark = trimmed.chars().next().filter(|c| matches!(c, '`' | '~'));
        let run = mark.map_or(0, |m| trimmed.chars().take_while(|c| *c == m).count());
        if citing {
            if let Some((_, after)) = line.split_once(CITE_END) {
                citing = false;
                if !after.trim().is_empty() {
                    kept.push(after);
                }
            }
            continue;
        }
        if let Some((open, length)) = fence {
            if mark == Some(open) && run >= length && trimmed.len() == run {
                fence = None;
            }
        } else if run >= 3 {
            fence = mark.map(|m| (m, run));
        } else if is_directive(trimmed) {
            changed = true;
            continue;
        } else if let Some((before, after)) = line.split_once(CITE)
            && !before.contains('`')
        {
            changed = true;
            if !before.trim().is_empty() {
                kept.push(before.trim_end());
            }
            match after.split_once(CITE_END) {
                Some((_, rest)) if !rest.trim().is_empty() => kept.push(rest),
                Some(_) => {}
                None => citing = true,
            }
            continue;
        }
        kept.push(line);
    }
    let text = if changed {
        kept.join("\n").trim_end().to_owned()
    } else {
        input.to_owned()
    };
    heartbeat_message(&text).unwrap_or(text)
}

fn is_directive(line: &str) -> bool {
    line.strip_prefix("::")
        .and_then(|rest| rest.strip_suffix('}')?.split_once('{'))
        .is_some_and(|(name, _)| {
            name.starts_with(|c: char| c.is_ascii_lowercase())
                && name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}

/// A scheduled check that decided its outcome is no news: nothing is to announce it.
pub fn asks_silence(input: &str) -> bool {
    heartbeat(input).is_some_and(|(_, inner, _)| {
        inner
            .split_once("<decision>")
            .is_some_and(|(_, said)| said.trim_start().starts_with("DONT_NOTIFY"))
    })
}

fn heartbeat_message(input: &str) -> Option<String> {
    let (before, inner, after) = heartbeat(input)?;
    let message = inner.split_once("<message>").map_or("", |(_, rest)| {
        rest.rsplit_once("</message>")
            .map_or(rest, |(message, _)| message)
    });
    let parts = [before, message, after].map(str::trim);
    let parts = parts.into_iter().filter(|part| !part.is_empty());
    Some(parts.collect::<Vec<_>>().join("\n\n"))
}

/// The envelope with what stands before and after it. It begins a line of its own, often after words written before it. One cut short
/// is an envelope still.
fn heartbeat(input: &str) -> Option<(&str, &str, &str)> {
    let (at, open) = input.match_indices("<heartbeat>").find(|(at, _)| {
        let before = &input[..*at];
        let fences = before.lines().filter(|line| {
            let line = line.trim_start();
            line.starts_with("```") || line.starts_with("~~~")
        });
        before
            .rsplit('\n')
            .next()
            .is_none_or(|start| start.trim().is_empty())
            && fences.count() % 2 == 0
    })?;
    let rest = &input[at + open.len()..];
    let (inner, after) = match rest.rsplit_once("</heartbeat>") {
        Some((inner, _)) if !inner.contains("<decision>") => return None,
        Some(parts) => parts,
        None if rest.trim_start().starts_with("<automation_id>") => (rest, ""),
        None => return None,
    };
    Some((&input[..at], inner, after))
}

/// Strip only the runtime's own tokens from assistant prose: annotations and
/// web citations. Callers retain inline/fenced code and all user input.
pub fn strip_markup(input: &str) -> String {
    let text = strip_annotations(input);
    if text.contains(CITE_OPEN) {
        strip_citations(&text)
    } else {
        text
    }
}

const CITE_OPEN: char = '\u{e200}';
/// A web citation is `\u{e200}cite\u{e202}turn1view0\u{e201}`: private-use
/// delimiters around references only the original app can resolve.
fn strip_citations(input: &str) -> String {
    const CLOSE: char = '\u{e201}';
    let mut output = String::with_capacity(input.len());
    let mut rest = input;
    while let Some((before, after)) = rest.split_once(CITE_OPEN) {
        output.push_str(before.trim_end_matches(' '));
        // An unfinished token still streaming in never reaches the next line.
        rest = match after.split_once(CLOSE) {
            Some((inner, tail)) if !inner.contains('\n') => tail,
            _ => after.find('\n').map_or("", |at| &after[at..]),
        };
    }
    output.push_str(rest);
    output
}

fn strip_annotations(input: &str) -> String {
    const START: &str = ":codex-annotation{index=\"";
    let mut output = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(at) = rest.find(START) {
        output.push_str(&rest[..at]);
        let candidate = &rest[at..];
        let Some(end) = candidate.find('}') else {
            output.push_str(candidate);
            return output;
        };
        let fields = &candidate[START.len()..end];
        let Some(quote) = fields.find('"') else {
            output.push_str(&candidate[..START.len()]);
            rest = &candidate[START.len()..];
            continue;
        };
        let index = &fields[..quote];
        let tail = &fields[quote + 1..];
        let valid_id = tail
            .strip_prefix(" id=\"")
            // The model sometimes forgets the closing quote.
            .map(|v| v.strip_suffix('"').unwrap_or(v))
            .is_some_and(|v| {
                !v.is_empty()
                    && v.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            });
        if !index.is_empty()
            && index.bytes().all(|b| b.is_ascii_digit())
            && (tail.is_empty() || valid_id)
        {
            rest = &candidate[end + 1..];
        } else {
            output.push_str(&candidate[..START.len()]);
            rest = &candidate[START.len()..];
        }
    }
    output.push_str(rest);
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn adjacent_shortened_summary_copy_matches_without_english_heading() {
        let prefix = "Nội dung nội bộ 🐈 theo dòng.\n".repeat(60);
        let original = format!("{prefix}{}", "tail ".repeat(3));
        let shortened = format!("Transport summary:\n{prefix}done");
        assert!(handoff_matches(&shortened, &original));
        assert!(!handoff_matches("Other content", &original));
    }
    #[test]
    fn similar_opening_is_not_enough_to_hide_a_real_answer() {
        let opening = "same introduction ".repeat(20);
        assert!(!handoff_matches(
            &format!("{opening}summary"),
            &format!("{opening}{}", "actual answer ".repeat(100))
        ));
        assert!(!handoff_matches(
            "Active task\n- anything",
            "Active task\n- real user text"
        ));
    }
    #[test]
    fn compaction_can_strip_citations_in_the_middle_of_fenced_examples() {
        let body = "## Nội dung\n~~~\n<oai-mem-citation>\n<citation_entries>note</citation_entries>\n</oai-mem-citation>\n~~~\nPhần cuối";
        assert!(handoff_matches(
            "Context:\n## Nội dung\n~~~\n\n~~~\nPhần cuối",
            body
        ));
        assert!(!handoff_matches(
            "Context:\n## Nội dung\n~~~\n\n~~~\nTrả lời khác",
            body
        ));
        assert!(!handoff_matches(
            "Context:\n",
            "<oai-mem-citation>x</oai-mem-citation>"
        ));
        assert!(!handoff_matches("Context:\ntext", "text<oai-mem-citation>"));
    }
    #[test]
    fn assistant_prose_drops_app_blocks_but_keeps_examples() {
        assert_eq!(
            assistant_prose(
                "Xong.\n\n<oai-mem-citation>\n<citation_entries>x</citation_entries>\n</oai-mem-citation>"
            ),
            "Xong."
        );
        assert_eq!(assistant_prose("::browser-complete{title=\"A\"}\n"), "");
        assert_eq!(assistant_prose("A\n::git-commit{cwd=\"x\"}\nB"), "A\nB");
        assert_eq!(
            assistant_prose(
                "<heartbeat>\n<automation_id>a</automation_id>\n<decision>DONT_NOTIFY</decision>\n<message>Vẫn chạy.</message>\n</heartbeat>\n<oai-mem-citation>x</oai-mem-citation>"
            ),
            "Vẫn chạy."
        );
        let beat = "<heartbeat>\n<automation_id>a</automation_id>\n<decision>NOTIFY</decision>\n<message>Bị dừng.</message>\n</heartbeat>";
        assert_eq!(
            assistant_prose(&format!("Chưa mở trang nào.\n\n{beat}")),
            "Chưa mở trang nào.\n\nBị dừng."
        );
        assert_eq!(assistant_prose(&beat[..beat.len() - 23]), "Bị dừng.");
        assert!(!asks_silence(beat));
        assert!(asks_silence(&beat.replace("NOTIFY", "DONT_NOTIFY")));
        assert!(!asks_silence("Dùng <decision>DONT_NOTIFY</decision> nhé"));
        assert_eq!(assistant_prose(&beat[..40]), "");
        let shown = format!("Mẫu:\n```xml\n{beat}\n```");
        assert_eq!(assistant_prose(&shown), shown);
        for raw in [
            "~~~\n<oai-mem-citation>x</oai-mem-citation>\n::a{b}\n~~~\nEnd\n",
            "Dùng `<oai-mem-citation>` nhé",
            "std::fs::read và ::ffff:1.2.3.4",
            "Thẻ <heartbeat> nằm giữa câu",
        ] {
            assert_eq!(assistant_prose(raw), raw);
        }
    }
    #[test]
    fn schedules_keep_instructions_and_drop_transport_only() {
        let raw = "<external_automation_run><automation_id>fixture</automation_id><instructions>Việc thật\n&lt;code&gt; &amp;lt;</instructions><metadata>private</metadata></external_automation_run>";
        assert_eq!(
            scheduled_instructions(raw).unwrap(),
            "Việc thật\n<code> &lt;"
        );
        assert_eq!(
            scheduled_instructions("<heartbeat>\r\n  <automation_id>a</automation_id>\r\n  <instructions>\r\nKiểm tra\r\n  </instructions>\r\n</heartbeat>").unwrap(),
            "Kiểm tra"
        );
        assert!(scheduled_instructions(&format!("```xml\n{raw}\n```")).is_none());
        assert!(scheduled_instructions(&format!("{raw}\nExplain this example")).is_none());
        assert!(
            scheduled_instructions(
                "<external_automation_run>literal user example</external_automation_run>"
            )
            .is_none()
        );
    }
    #[test]
    fn web_citations_are_removed_even_while_streaming() {
        let cite = "\u{e200}cite\u{e202}turn1search3\u{e202}turn2view1\u{e201}";
        assert_eq!(strip_markup(&format!("Xong. {cite}")), "Xong.");
        assert_eq!(strip_markup(&format!("A {cite}, B{cite}\nC")), "A, B\nC");
        assert_eq!(strip_markup("A \u{e200}cite\u{e202}tu"), "A");
        assert_eq!(strip_markup("A \u{e200}cite\nB"), "A\nB");
    }
    #[test]
    fn exact_annotations_are_removed_but_unknown_markup_is_literal() {
        assert_eq!(
            strip_markup("a:codex-annotation{index=\"2\" id=\"x-y\"}b"),
            "ab"
        );
        assert_eq!(
            strip_markup("a:codex-annotation{index=\"2\" id=\"x-y}b"),
            "ab"
        );
        for raw in [
            ":codex-annotation{index=\"bad\"}",
            ":codex-annotation{index=\"2\" path=\"private\"}",
            "<user-code>keep</user-code>",
        ] {
            assert_eq!(strip_markup(raw), raw);
        }
    }
}
