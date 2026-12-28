//! Display-only file and web references. Does not open, read, resolve or
//! execute anything. Only finished documents count: a path to source code, a
//! key or a config file stays plain text and can never be fetched by a phone.

fn decode(raw: &str) -> Option<String> {
    let mut out = Vec::with_capacity(raw.len());
    let mut bytes = raw.bytes();
    while let Some(byte) = bytes.next() {
        out.push(if byte == b'%' {
            ((bytes.next()? as char).to_digit(16)? * 16 + (bytes.next()? as char).to_digit(16)?)
                as u8
        } else {
            byte
        });
    }
    String::from_utf8(out).ok()
}
const OPENABLE: [&str; 15] = [
    "apk", "png", "jpg", "jpeg", "webp", "gif", "pdf", "docx", "xlsx", "pptx", "csv", "zip",
    "html", "md", "mp4",
];
/// Lower-case type of a file that can be opened or downloaded, if any.
pub fn kind(path: &str) -> Option<&'static str> {
    let (stem, ext) = path.rsplit(['/', '\\']).next()?.rsplit_once('.')?;
    OPENABLE
        .into_iter()
        .find(|known| !stem.is_empty() && ext.eq_ignore_ascii_case(known))
}
/// Codex points at a line as `file.md:12`, `file.md:12:3` or `file.md#L12`.
fn without_line(path: &str) -> &str {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let mut path = path;
    if let Some((file, line)) = path.rsplit_once("#L")
        && line.split("-L").all(digits)
    {
        path = file;
    }
    while let Some((file, line)) = path.rsplit_once(':')
        && digits(line)
        && file.len() > 1
    {
        path = file;
    }
    path
}
/// Local display only. Configs and arbitrary JSON never join the downloadable
/// document list. Only an explicit Markdown link may name a report.
pub fn report(path: &str) -> bool {
    !path.starts_with("https://")
        && path.rsplit('/').next().is_some_and(|name| {
            matches!(
                name.to_ascii_lowercase().as_str(),
                "receipt.json" | "report.json" | "results.json"
            )
        })
}
fn normalize(raw: &str) -> Option<String> {
    normalized(raw, false)
}
fn normalized(raw: &str, allow_report: bool) -> Option<String> {
    let raw = raw.trim().trim_matches(['`', '\'', '"']);
    if raw.is_empty() || raw.len() > 4096 || raw.chars().any(char::is_control) {
        return None;
    }
    if let Some(url) = raw.strip_prefix("https://") {
        if decode(raw)?.chars().any(char::is_control) {
            return None;
        }
        let authority = url.split(['/', '?', '#']).next()?;
        let (host, port) = authority
            .rsplit_once(':')
            .map_or((authority, None), |(h, p)| (h, Some(p)));
        if !host.contains('.')
            || host.starts_with(['.', '-'])
            || host.ends_with(['.', '-'])
            || !host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
            || host
                .split('.')
                .any(|p| p.is_empty() || p.starts_with('-') || p.ends_with('-'))
            || port.is_some_and(|p| p.parse::<u16>().ok().is_none_or(|n| n == 0))
            || raw
                .chars()
                .any(|c| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | '`' | '\\'))
        {
            return None;
        }
        return Some(raw.to_owned());
    }
    let mut path = without_line(&decode(raw)?).replace('\\', "/");
    if path.starts_with('/')
        && path.as_bytes().get(2) == Some(&b':')
        && path.as_bytes().get(1).is_some_and(u8::is_ascii_alphabetic)
    {
        path.remove(0);
    }
    let drive = path.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && path.as_bytes().get(1..3) == Some(b":/");
    let unix = path.starts_with('/') && !path.starts_with("//");
    if !(drive || unix)
        || match kind(&path).or_else(|| (allow_report && report(&path)).then_some("json")) {
            None => true,
            // `/docs/page.html` is far more often a web route than a file.
            Some(kind) => {
                unix && kind != "apk"
                    && ![
                        "Users", "home", "private", "tmp", "Volumes", "var", "opt", "mnt",
                    ]
                    .contains(&path.split('/').nth(1).unwrap_or_default())
            }
        }
        || path.contains("://")
        || path
            .chars()
            .any(|c| c.is_control() || matches!(c, '<' | '>' | '"' | '|' | '?' | '*' | '`'))
        || path.split('/').any(|p| matches!(p, "." | ".."))
    {
        return None;
    }
    Some(path)
}
fn command(line: &str) -> bool {
    let line = line
        .trim_start()
        .trim_start_matches("- ")
        .trim_start_matches("* ");
    let line = line
        .trim_start()
        .trim_start_matches(['$', '>'])
        .trim_start();
    let verb = line
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    verb.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    }) || matches!(
        verb.as_str(),
        "adb"
            | "adb.exe"
            | "cargo"
            | "rustc"
            | "python"
            | "python3"
            | "python.exe"
            | "powershell"
            | "pwsh"
            | "cmd"
            | "bash"
            | "sh"
            | "curl"
            | "wget"
            | "cp"
            | "mv"
            | "rm"
            | "chmod"
            | "install"
            | "start-process"
            | "copy-item"
            | "move-item"
            | "remove-item"
            | "get-filehash"
            | "get-item"
            | "test-path"
            | "&"
            | "let"
            | "const"
            | "var"
            | "import"
            | "from"
            | "echo"
            | "printf"
            | "cat"
            | "ls"
            | "dir"
            | "open"
            | "explorer"
            | "java"
            | "gradlew"
            | "./gradlew"
            | "npm"
    ) || line.contains("subprocess.")
        || line.contains("tools.exec_command(")
}
fn push(out: &mut Vec<String>, raw: &str) {
    if let Some(path) = normalize(raw)
        && !out.contains(&path)
    {
        out.push(path);
    }
}
/// The same text with every relative link to a finished document made absolute.
/// `locate` names the file such a link stands for, or nothing when there is none.
pub fn with_absolute_links(raw: &str, locate: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut fenced = false;
    for line in raw.split_inclusive('\n') {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        let mut rest = line;
        while !fenced && let Some(at) = rest.find("](") {
            let (before, target) = rest.split_at(at + 2);
            out.push_str(before);
            rest = target;
            let Some(end) = target.find(')') else {
                break;
            };
            let link = &target[..end];
            let found = decode(link)
                .map(|link| without_line(&link).replace('\\', "/"))
                .filter(|path| {
                    kind(path).is_some()
                        && !path.starts_with('/')
                        && !path.contains(':')
                        && !path.split('/').any(|part| part == "..")
                })
                .and_then(|path| locate(path.trim_start_matches("./")));
            if let Some(path) = found {
                for ch in path.replace('\\', "/").chars() {
                    match ch {
                        ' ' => out.push_str("%20"),
                        '%' => out.push_str("%25"),
                        '(' => out.push_str("%28"),
                        ')' => out.push_str("%29"),
                        ch => out.push(ch),
                    }
                }
                rest = &target[end..];
            }
        }
        out.push_str(rest);
    }
    out
}
/// Ordered, deduplicated absolute file paths / HTTPS URLs from assistant prose.
/// Omit fenced/indented code and command snippets rather than inventing links.
pub fn links(raw: &str) -> Vec<String> {
    collect(raw, false)
}
pub fn visible_links(raw: &str) -> Vec<String> {
    collect(raw, !cfg!(target_os = "android"))
}
fn collect(raw: &str, allow_report: bool) -> Vec<String> {
    let mut out = Vec::new();
    // Most messages name no place at all, so do not walk them by character.
    if ![
        "://",
        ":/",
        ":\\",
        "/Users/",
        "/home/",
        "/private/",
        "/tmp/",
        "/Volumes/",
    ]
    .iter()
    .any(|sign| raw.contains(sign))
    {
        return out;
    }
    let mut fence = None;
    for line in raw.lines() {
        let trimmed = line.trim_start();
        let marker = if trimmed.starts_with("```") {
            Some(('`', trimmed.chars().take_while(|c| *c == '`').count()))
        } else if trimmed.starts_with("~~~") {
            Some(('~', trimmed.chars().take_while(|c| *c == '~').count()))
        } else {
            None
        };
        if let Some(marker) = marker {
            if fence.is_some_and(|(ch, count)| ch == marker.0 && marker.1 >= count)
                && trimmed[marker.1..].trim().is_empty()
            {
                fence = None;
            } else if fence.is_none() {
                fence = Some(marker);
            }
            continue;
        }
        if fence.is_some() || line.starts_with("    ") || line.starts_with('\t') || command(line) {
            continue;
        }
        let mut at = 0;
        while at < line.len() {
            let tail = &line[at..];
            if let Some(target) = tail.strip_prefix("](") {
                let explicit = if let Some(target) = target.strip_prefix('<') {
                    target.find('>').map(|n| (&target[..n], n + 2))
                } else {
                    let mut depth = 1;
                    let mut end = None;
                    for (i, ch) in target.char_indices() {
                        if ch == '(' {
                            depth += 1;
                        } else if ch == ')' {
                            depth -= 1;
                            if depth == 0 {
                                end = Some(i);
                                break;
                            }
                        }
                    }
                    end.map(|n| (&target[..n], n))
                };
                if let Some((candidate, n)) = explicit {
                    if let Some(path) = normalized(candidate, allow_report)
                        && !out.contains(&path)
                    {
                        out.push(path);
                    }
                    at += n + 2;
                    continue;
                }
            }
            if let Some(code) = tail.strip_prefix('`') {
                if let Some(n) = code.find('`') {
                    push(&mut out, &code[..n]);
                    at += n + 2;
                    continue;
                }
            }
            let starts = tail.starts_with("https://")
                || tail.starts_with('/')
                || tail.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
                    && tail.as_bytes().get(1) == Some(&b':')
                    && tail
                        .as_bytes()
                        .get(2)
                        .is_some_and(|b| matches!(b, b'/' | b'\\'));
            let boundary = at == 0
                || line[..at].chars().next_back().is_some_and(|c| {
                    c.is_whitespace() || matches!(c, '(' | '[' | '<' | '"' | '\'')
                });
            if starts && boundary {
                let end = tail
                    .find(|c: char| {
                        c.is_whitespace()
                            || matches!(c, ')' | ']' | '<' | '>' | '"' | '\'' | '`' | '*')
                    })
                    .unwrap_or(tail.len());
                let word = tail[..end].trim_end_matches(['.', ',', ';', ':', '!', '?']);
                if normalize(word).is_some() {
                    push(&mut out, word);
                    at += word.len();
                    continue;
                }
                if let Some(n) = tail.to_ascii_lowercase().find(".apk") {
                    let mut end = n + 4;
                    if tail.starts_with("https://") {
                        while end < tail.len()
                            && !tail[end..].starts_with(|c: char| {
                                c.is_whitespace() || matches!(c, ')' | ']' | '>' | '"' | '\'' | '`')
                            })
                        {
                            end += tail[end..].chars().next().unwrap().len_utf8();
                        }
                        while end > 4
                            && matches!(tail.as_bytes()[end - 1], b'.' | b',' | b';' | b'!')
                        {
                            end -= 1;
                        }
                    }
                    let disguised_extension = tail[end..]
                        .strip_prefix('.')
                        .and_then(|rest| rest.chars().next())
                        .is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '-'));
                    if !disguised_extension
                        && tail[end..].chars().next().is_none_or(|c| {
                            c.is_whitespace()
                                || matches!(
                                    c,
                                    ')' | ']'
                                        | '>'
                                        | '.'
                                        | ','
                                        | ';'
                                        | ':'
                                        | '!'
                                        | '?'
                                        | '"'
                                        | '\''
                                        | '`'
                                )
                        })
                    {
                        push(&mut out, &tail[..end]);
                        at += end;
                        continue;
                    }
                }
            }
            at += tail.chars().next().unwrap().len_utf8();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{links, with_absolute_links};
    #[test]
    fn relative_links_to_documents_that_exist_become_absolute() {
        let raw = "Xem [bàn giao](docs/BAN%20GIAO.md:3), [mã](src/main.rs), [mất](docs/x.md),\n\
            [ngoài](../a.md) [web](https://a.vn/b.md) [cũ](C:/w/c.md)\n```\n[k](docs/BAN%20GIAO.md)\n```\n";
        let done = with_absolute_links(raw, |path| {
            (path == "docs/BAN GIAO.md").then(|| format!("C:\\My (work)\\{path}"))
        });
        assert_eq!(
            done,
            raw.replacen(
                "docs/BAN%20GIAO.md:3",
                "C:/My%20%28work%29/docs/BAN%20GIAO.md",
                1
            )
        );
        assert_eq!(links(&done)[0], "C:/My (work)/docs/BAN GIAO.md");
    }
    #[test]
    fn finished_documents_and_pages_become_links_but_source_and_secrets_do_not() {
        let raw = "Báo cáo ở [report.md](C:/work/my%20docs/report.md:12) và `/Users/a/out/chart.png`.\n\
            Ảnh: C:\\shots\\one.png, bản cài /Users/a/My Builds/App.apk.\n\
            Xem https://example.com/pull/12 nhé, mã ở [main.rs](C:/work/main.rs:4).\n\
            Khoá `C:/work/.env`, `C:/work/key.json`, trang `/docs/page.html`, tệp report.pdf.\n\
            ```\nC:/work/hidden.png\n```";
        assert_eq!(
            links(raw),
            [
                "C:/work/my docs/report.md",
                "/Users/a/out/chart.png",
                "C:/shots/one.png",
                "/Users/a/My Builds/App.apk",
                "https://example.com/pull/12",
            ]
        );
        assert!(
            links("C:/a/x.apk.exe C:/a/../b.png //srv/share/c.png https://bad_host/x").is_empty()
        );
    }
}
