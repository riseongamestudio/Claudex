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
fn options() -> Options {
    Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS
}

/// Index the words displayed together even when formatting spans split a phrase.
pub fn visible_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for event in Parser::new_ext(s, options()) {
        match event {
            Event::Text(t) | Event::Code(t) | Event::Html(t) | Event::InlineHtml(t) => {
                out.push_str(&t)
            }
            Event::SoftBreak
            | Event::HardBreak
            | Event::Rule
            | Event::End(
                TagEnd::Paragraph
                | TagEnd::Heading(_)
                | TagEnd::CodeBlock
                | TagEnd::Item
                | TagEnd::TableCell
                | TagEnd::TableRow
                | TagEnd::TableHead,
            ) => out.push(' '),
            _ => {}
        }
    }
    out
}

pub fn html_text(s: &str) -> String {
    render(s, false)
}

#[allow(dead_code)]
pub fn phone_html(s: &str) -> String {
    render(s, true)
}

fn render(s: &str, phone: bool) -> String {
    let mut link = false;
    let opts = options();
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
        Event::Start(Tag::Link { dest_url, .. }) if phone => {
            link = dest_url.starts_with("https://") || dest_url.starts_with("http://");
            link.then(|| Event::Html(format!(r#"<a data-url="{}">"#, escape(&dest_url)).into()))
        }
        Event::End(TagEnd::Link) if phone && std::mem::take(&mut link) => {
            Some(Event::Html("</a>".into()))
        }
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
        let mobile = phone_html(r#"[web](https://example.com/) [bad](javascript:evil) <img src=x>"#);
        assert!(mobile.contains(r#"<a data-url="https://example.com/">web</a>"#));
        assert!(!mobile.contains("<img") && !mobile.contains("javascript:"));
    }
}
