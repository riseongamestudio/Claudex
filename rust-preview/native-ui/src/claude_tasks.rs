//! The commands a Claude session runs in the background, told from its history,
//! with the end of what each has said.
use super::{Args, claude, claude_inspector::*, date, finish, text};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::Mutex,
};

#[derive(Clone, Copy, PartialEq)]
enum End {
    Done,
    Failed(Option<i32>),
    Stopped,
}
struct Task {
    id: String,
    title: String,
    command: String,
    output: PathBuf,
    at: i64,
    end: Option<(End, i64)>,
}
/// What has been read of one history. It only grows, so the next look reads on.
#[derive(Default)]
struct History {
    path: PathBuf,
    upto: u64,
    /// The last calls, in case one turns out to stay behind.
    calls: VecDeque<Vec<u8>>,
    tasks: Vec<Task>,
}
static READ: Mutex<Vec<History>> = Mutex::new(Vec::new());
/// How many histories are kept in mind; the one longest left alone goes first.
const KEPT: usize = 16;

fn between<'a>(said: &'a str, tag: &str) -> impl Iterator<Item = &'a str> {
    let close = format!("</{tag}>");
    let parts = said.split(&format!("<{tag}>")).skip(1).collect::<Vec<_>>();
    parts
        .into_iter()
        .filter_map(move |part| Some(part.split_once(&close)?.0.trim()))
}

impl History {
    fn on(&mut self) -> Res<()> {
        let mut file = File::open(&self.path).map_err(|_| UNREAD)?;
        let size = file.metadata().map_err(|_| UNREAD)?.len();
        if size < self.upto {
            self.upto = claude::start(&self.path);
            self.tasks.clear();
        }
        let marks = [
            r#""tool_use""#,
            r#""backgroundTaskId":""#,
            r#""taskId":""#,
            "<task-notification>",
        ]
        .map(|mark| memchr::memmem::Finder::new(mark.as_bytes()).into_owned());
        let mut upto = self.upto;
        forwards(&mut file, self.upto, |at, line| {
            upto = at + line.len() as u64 + 1;
            // What each request was made of repeats all of it.
            let head = &line[..line.len().min(64)];
            if memchr::memmem::find(head, b"\"api-request").is_some() {
                return true;
            }
            let [call, shell, monitor, note] = &marks;
            if shell.find(line).is_some() || monitor.find(line).is_some() {
                self.begun(line);
            } else if note.find(line).is_some() {
                self.ended(line);
            } else if call.find(line).is_some() && line.len() < 1 << 20 {
                self.stopped(line);
                self.calls.push_back(line.to_vec());
                if self.calls.len() > 64 {
                    self.calls.pop_front();
                }
            }
            true
        })
        .ok_or(UNREAD)?;
        self.upto = upto;
        Ok(())
    }

    fn begun(&mut self, line: &[u8]) {
        let Ok(said) = serde_json::from_slice::<Value>(line) else {
            return;
        };
        let made = &said["toolUseResult"];
        let id = made["backgroundTaskId"].as_str();
        let Some(id) = id.or_else(|| {
            made["timeoutMs"]
                .is_number()
                .then(|| made["taskId"].as_str())?
        }) else {
            return;
        };
        let mut parts = said["message"]["content"].as_array().into_iter().flatten();
        let asked = parts.find_map(|part| part["tool_use_id"].as_str());
        let input = asked.and_then(|asked| {
            let near = memchr::memmem::Finder::new(asked.as_bytes());
            let mut calls = self.calls.iter().rev();
            calls.find_map(|line| {
                near.find(line)?;
                let said = serde_json::from_slice::<Value>(line).ok()?;
                let mut parts = said["message"]["content"].as_array()?.iter();
                Some(parts.find(|part| part["id"] == asked)?["input"].clone())
            })
        });
        let word = |key: &str, most| {
            let input = input.as_ref().and_then(|input| input[key].as_str());
            text(input.unwrap_or_default(), most)
        };
        self.tasks.push(Task {
            id: id.to_owned(),
            title: word("description", 160),
            command: word("command", 400),
            output: made["backgroundOutputPath"]
                .as_str()
                .map_or_else(PathBuf::new, PathBuf::from),
            at: moment(&said).unwrap_or(0),
            end: None,
        });
    }

    /// The notice of an end; one may be for several.
    fn ended(&mut self, line: &[u8]) {
        let Ok(said) = serde_json::from_slice::<Value>(line) else {
            return;
        };
        let words = match said["type"].as_str() {
            Some("queue-operation") => &said["content"],
            Some("user") if said["origin"]["kind"] == "task-notification" => {
                &said["message"]["content"]
            }
            Some("attachment") if said["attachment"]["commandMode"] == "task-notification" => {
                &said["attachment"]["prompt"]
            }
            _ => return,
        };
        let Some(words) = words.as_str() else { return };
        // What a monitor tells on its way has no status.
        let how = match between(words, "status").next() {
            Some("completed") => End::Done,
            Some("failed") => End::Failed(
                words
                    .split_once("exit code ")
                    .and_then(|(_, code)| code.split(|c: char| !c.is_ascii_digit()).next())
                    .and_then(|code| code.parse().ok()),
            ),
            Some("stopped" | "killed") => End::Stopped,
            _ => return,
        };
        let at = moment(&said).unwrap_or(0);
        for id in between(words, "task-id") {
            self.end(id, how, at);
        }
    }

    fn stopped(&mut self, line: &[u8]) {
        if memchr::memmem::find(line, br#""TaskStop""#).is_none() {
            return;
        }
        let Ok(said) = serde_json::from_slice::<Value>(line) else {
            return;
        };
        for part in said["message"]["content"].as_array().into_iter().flatten() {
            if part["name"] == "TaskStop"
                && let Some(id) = part["input"]["task_id"].as_str()
            {
                self.end(id, End::Stopped, moment(&said).unwrap_or(0));
            }
        }
    }

    fn end(&mut self, id: &str, how: End, at: i64) {
        let mut tasks = self.tasks.iter_mut().rev();
        if let Some(task) = tasks.find(|task| task.id == id && task.end.is_none()) {
            task.end = Some((how, at));
        }
    }
}

/// The last lines of what a command has said, as a terminal would show them.
fn tail(task: &Task) -> Option<String> {
    const MOST: u64 = 6 * 1024;
    let named = format!("{}.output", task.id);
    if task.output.file_name().and_then(|name| name.to_str()) != Some(&named) {
        return None;
    }
    let read = || -> std::io::Result<Vec<u8>> {
        let mut file = File::open(&task.output)?;
        let size = file.metadata()?.len();
        file.seek(SeekFrom::Start(size.saturating_sub(MOST)))?;
        let mut bytes = vec![];
        file.take(MOST).read_to_end(&mut bytes)?;
        if size > MOST {
            // The first line of these is not whole.
            let cut = bytes.iter().position(|b| *b == b'\n').map_or(0, |i| i + 1);
            bytes.drain(..cut);
        }
        Ok(bytes)
    };
    Some(plain(&String::from_utf8_lossy(&read().ok()?)))
}
fn plain(said: &str) -> String {
    let mut clean = String::with_capacity(said.len());
    let mut letters = said.chars().peekable();
    while let Some(letter) = letters.next() {
        if letter == '\u{1b}' {
            // Colours and the like: ESC [ … a letter.
            if letters.next_if_eq(&'[').is_some() {
                while letters.next().is_some_and(|c| !('@'..='~').contains(&c)) {}
            } else {
                letters.next();
            }
        } else if letter == '\t' {
            clean.push_str("  ");
        } else if matches!(letter, '\n' | '\r') || !letter.is_control() {
            clean.push(letter);
        }
    }
    let lines = clean.split('\n').map(|line| {
        // A line written over shows only what came last.
        let line = line
            .trim_end_matches('\r')
            .rsplit('\r')
            .next()
            .unwrap_or_default();
        line.trim_end().chars().take(240).collect::<String>()
    });
    let lines = lines.filter(|line| !line.is_empty()).collect::<Vec<_>>();
    lines[lines.len().saturating_sub(14)..].join("\n")
}

fn lasted(from: i64, to: i64) -> String {
    let seconds = (to - from).max(0) / 1000;
    match (seconds / 3600, seconds / 60 % 60, seconds % 60) {
        (0, 0, s) => format!("{s} giây"),
        (0, m, s) => format!("{m} phút {s} giây"),
        (h, m, _) => format!("{h} giờ {m} phút"),
    }
}

fn up_to_date<'a>(kept: &'a mut Vec<History>, path: &Path) -> Res<&'a mut History> {
    let read = match kept.iter().position(|read| read.path == path) {
        Some(at) => kept.remove(at),
        None => History {
            path: path.to_owned(),
            upto: claude::start(path),
            ..History::default()
        },
    };
    if kept.len() >= KEPT {
        kept.remove(0);
    }
    kept.push(read);
    let read = kept.last_mut().ok_or(UNREAD)?;
    read.on()?;
    Ok(read)
}
fn runs(task: &Task, began: Option<i64>) -> bool {
    task.end.is_none() && began.is_some_and(|began| task.at >= began)
}
/// Whether the session has a command at work in the background.
pub(super) fn any(path: &Path, began: Option<i64>) -> bool {
    let mut kept = READ.lock().unwrap_or_else(|e| e.into_inner());
    up_to_date(&mut kept, path).is_ok_and(|read| read.tasks.iter().any(|task| runs(task, began)))
}

/// `began` is when the process of the session started: what it runs ends with it.
pub(super) fn page(path: &Path, began: Option<i64>, now: i64, args: &Args<'_>) -> Res<Value> {
    let mut kept = READ.lock().unwrap_or_else(|e| e.into_inner());
    let read = up_to_date(&mut kept, path)?;
    let runs = |task: &Task| runs(task, began);
    let mut found = read
        .tasks
        .iter()
        .rev()
        .filter(|task| !args.only || runs(task))
        .collect::<Vec<_>>();
    if args.reverse {
        found.reverse();
    }
    // Those at work come first, whatever the order.
    found.sort_by_key(|task| !runs(task));
    let from = if args.cursor {
        args.stamp.max(0) as usize
    } else {
        0
    };
    let more = found.len() > from.saturating_add(args.limit);
    let rows = found.into_iter().skip(from).take(args.limit).map(|task| {
        let active = runs(task);
        let (status, until) = match task.end {
            None if active => ("Đang chạy".to_owned(), Some(now)),
            None => ("Đã tắt cùng phiên".into(), None),
            Some((End::Done, at)) => ("Đã xong".into(), Some(at)),
            Some((End::Failed(Some(code)), at)) => (format!("Lỗi mã {code}"), Some(at)),
            Some((End::Failed(None), at)) => ("Lỗi".into(), Some(at)),
            Some((End::Stopped, at)) => ("Đã dừng".into(), Some(at)),
        };
        let took = until.map(|until| format!(" · {}", lasted(task.at, until)));
        let said = match tail(task) {
            Some(said) if !said.is_empty() => said,
            Some(_) if active => "Chưa in ra gì".into(),
            Some(_) => "Không in ra gì".into(),
            None => "Kết quả không còn được giữ".into(),
        };
        let title = [&task.title, &task.command]
            .into_iter()
            .find(|words| !words.is_empty());
        json!({"id":task.id,"title":title.map_or("Tác vụ nền", |t| t),"subtitle":task.command,
            "meta":format!("{status}{} · {}",took.unwrap_or_default(),date(Some(task.at))),
            // While it runs the reader counts on from here, second by second.
            "began":active.then_some(task.at),"when":date(Some(task.at)),
            "active":active,"failed":matches!(task.end,Some((End::Failed(_),_))),"output":said})
    });
    let next = Some(((from + args.limit) as i64, args.thread.to_owned()));
    Ok(finish(args, rows.collect(), next, more))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_task_is_told_by_its_start_its_notice_and_its_session() {
        let dir = std::env::temp_dir().join(format!("claudex-tasks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("s.jsonl");
        let stamp = |second: i64| {
            chrono::DateTime::from_timestamp(second, 0)
                .unwrap()
                .to_rfc3339()
        };
        let begin = |id: &str, second| {
            let output = dir.join(format!("{id}.output"));
            std::fs::write(&output, "một\r\n\u{1b}[32mhai\u{1b}[0m\n10%\r90%\n").unwrap();
            format!(
                "{}\n{}\n",
                json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":format!("t{id}"),
                    "name":"Bash","input":{"command":"cargo  test","description":format!("Chạy {id}")}}]}}),
                json!({"type":"user","timestamp":stamp(second),"toolUseResult":{"backgroundTaskId":id,"backgroundOutputPath":output},
                    "message":{"content":[{"type":"tool_result","tool_use_id":format!("t{id}")}]}})
            )
        };
        let note = |ids: &[&str], status: &str, summary: &str, second| {
            let ids = ids
                .iter()
                .map(|id| format!("<task-id>{id}</task-id>"))
                .collect::<String>();
            let words = format!(
                "<task-notification>{ids}<status>{status}</status><summary>{summary}</summary></task-notification>"
            );
            format!(
                "{}\n",
                json!({"type":"queue-operation","timestamp":stamp(second),"content":words})
            )
        };
        let stop = json!({"type":"assistant","timestamp":stamp(150),"message":{"content":[
            {"type":"tool_use","name":"TaskStop","input":{"task_id":"stop"}}]}});
        let first = [
            begin("lost", 10),
            begin("done", 100),
            begin("bad", 101),
            begin("stop", 102),
            begin("run", 103),
            note(&["done"], "completed", "xong (exit code 0)", 165),
            note(&["bad"], "failed", "hỏng with exit code 101", 111),
            format!("{stop}\n"),
        ]
        .concat();
        std::fs::write(&path, &first).unwrap();
        let mut args = Args {
            thread: "00000000-0000-4000-8000-000000000001",
            section: "tasks",
            limit: 40,
            cursor: false,
            stamp: 0,
            id: String::new(),
            reverse: false,
            only: false,
        };
        let look = |args: &Args<'_>, began| {
            let page = page(&path, began, 200_000, args).unwrap();
            let rows = page["rows"].as_array().unwrap().clone();
            let tell = |r: &Value| {
                let meta = r["meta"]
                    .as_str()
                    .unwrap()
                    .split(" · ")
                    .next()
                    .unwrap()
                    .to_owned();
                format!("{} {meta}", r["id"].as_str().unwrap())
            };
            (rows.iter().map(tell).collect::<Vec<_>>(), rows)
        };
        let (told, rows) = look(&args, Some(50_000));
        assert_eq!(
            told,
            [
                "run Đang chạy",
                "stop Đã dừng",
                "bad Lỗi mã 101",
                "done Đã xong",
                "lost Đã tắt cùng phiên"
            ]
        );
        assert_eq!(rows[0]["title"], "Chạy run");
        assert_eq!(rows[0]["subtitle"], "cargo test");
        assert_eq!(rows[0]["began"], 103_000);
        assert!(rows[3]["began"].is_null());
        assert_eq!(rows[0]["output"], "một\nhai\n90%");
        assert!(rows[3]["meta"].as_str().unwrap().contains("1 phút 5 giây"));
        args.only = true;
        assert_eq!(look(&args, Some(50_000)).0, ["run Đang chạy"]);
        assert!(look(&args, None).0.is_empty());
        // The next look reads on from where the last one ended.
        let more = note(&["run", "lost"], "stopped", "", 180);
        std::fs::write(&path, first + &more).unwrap();
        assert!(look(&args, Some(50_000)).0.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The tasks of a real history: INSPECT=path, BEGAN=when its process started.
    #[test]
    #[ignore]
    fn this_history() {
        let path = PathBuf::from(std::env::var("INSPECT").unwrap());
        let began = std::env::var("BEGAN").unwrap().parse().ok();
        let args = Args {
            thread: "00000000-0000-4000-8000-000000000001",
            section: "tasks",
            limit: 8,
            cursor: false,
            stamp: 0,
            id: String::new(),
            reverse: false,
            only: false,
        };
        for _ in 0..2 {
            let at = std::time::Instant::now();
            let now = chrono::Utc::now().timestamp_millis();
            let page = page(&path, began, now, &args).unwrap();
            println!("{:?} more={}", at.elapsed(), page["more"]);
            for row in page["rows"].as_array().unwrap() {
                let said = row["output"].as_str().unwrap().len();
                println!("{} | {} | {said}", row["title"], row["meta"]);
            }
        }
    }
}
