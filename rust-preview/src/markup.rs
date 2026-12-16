use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd, html};

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
pub fn diff(s: &str) -> String {
    let mut out = String::from("<pre class=\"diff\"><code>");
    for line in s.lines() {
        let class = if line.starts_with("*** ")
            || line.starts_with("@@")
            || line.starts_with("+++ ")
            || line.starts_with("--- ")
        {
            "file"
        } else if line.starts_with('+') {
            "add"
        } else if line.starts_with('-') {
            "del"
        } else {
            "same"
        };
        out.push_str(&format!("<span class=\"{class}\">{}</span>", escape(line)));
    }
    out.push_str("</code></pre>");
    out
}
pub fn html_text(s: &str) -> String {
    let opts = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut patch = None::<String>;
    let events = Parser::new_ext(s, opts).filter_map(|e| match e {
        Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(ref kind)))
            if matches!(kind.as_ref(), "diff" | "patch") =>
        {
            patch = Some(String::new());
            None
        }
        Event::End(TagEnd::CodeBlock) if patch.is_some() => {
            Some(Event::Html(diff(&patch.take().unwrap()).into()))
        }
        Event::Text(ref text) if patch.is_some() => {
            patch.as_mut().unwrap().push_str(text);
            None
        }
        // Never let a transcript embed active HTML or load arbitrary remote/file URLs.
        Event::Html(t) | Event::InlineHtml(t) => Some(Event::Text(t)),
        Event::Start(Tag::Link { .. } | Tag::Image { .. })
        | Event::End(TagEnd::Link | TagEnd::Image) => None,
        other => Some(other),
    });
    let mut out = String::new();
    html::push_html(&mut out, events);
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn table_and_diff() {
        let t = html_text("|A|B|\n|---|---|\n|x|y|\n\n");
        assert!(t.contains("<table>") && t.contains("<td>y</td>"));
        let d = diff("-a\n+b\n+<img src=x>");
        assert!(d.contains("class=\"add\"") && d.contains("class=\"del\"") && !d.contains("<img"));
    }
    #[test]
    fn untrusted() {
        let s = html_text("<script>abc</script>\n\n![x](https://example.com) [y](javascript:evil)");
        assert!(!s.contains("<script") && !s.contains("href=") && !s.contains("src="));
    }
}
