//! The workers, schedules and requests of a Claude session, read from its
//! history and from what it keeps about its agents. Pages as Codex's do.
use super::{Args, claude, date, finish, text};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::Path,
};

pub(super) type Res<T> = Result<T, &'static str>;
pub(super) const UNREAD: &str = "Chưa đọc được lịch sử phiên";
/// An agent says nothing when it is cut off; one this long silent is not at work.
const SILENT: i64 = 10 * 60_000;

pub(super) fn page(row: &claude::Listed, args: &Args<'_>) -> Res<Value> {
    let Some(path) = claude::source(&row.id).filter(|path| path.is_file()) else {
        return Ok(finish(args, vec![], None, false));
    };
    let now = chrono::Utc::now().timestamp_millis();
    if claude::of_worker(&path) {
        // It is not in the list, so whoever has it open learns of it here.
        let mut said = finish(args, vec![], None, false);
        said["at_work"] = at_it(&path, now).into();
        return Ok(said);
    }
    let live = claude::turns().contains_key(&row.id);
    match args.section {
        "workers" => Ok(workers(&path, live, now, args)),
        "schedules" => schedules(&path, live, now, args),
        "tasks" => super::claude_tasks::page(&path, claude::began(&row.id), now, args),
        _ => requests(&path, args),
    }
}

/// Whether a session that has a process has agents or commands at work.
pub(super) fn at_work(id: &str) -> bool {
    let Some(path) = claude::source(id).filter(|path| path.is_file()) else {
        return false;
    };
    let lately = |entry: &std::fs::DirEntry| {
        let at = entry.metadata().ok()?.modified().ok()?;
        Some(at.elapsed().map_or(0, |ago| ago.as_millis()) < SILENT as u128)
    };
    let mut agents = agents(&path).filter(|entry| {
        entry.path().extension().is_some_and(|kind| kind == "jsonl") && lately(entry) == Some(true)
    });
    agents.any(|entry| {
        std::fs::read(entry.path().with_extension("meta.json"))
            .ok()
            .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
            .is_some_and(|meta| meta["finished"] != true)
    }) || super::claude_tasks::any(&path, claude::began(id))
}

/// All that the agents of a session keep, given its history.
fn agents(path: &Path) -> impl Iterator<Item = std::fs::DirEntry> + use<> {
    let folders = claude::agent_folders(&path.with_extension("")).into_iter();
    let folders = folders.filter_map(|at| std::fs::read_dir(at).ok());
    folders.flatten().flatten()
}

/// Whether an agent is at work.
fn at_it(path: &Path, now: i64) -> bool {
    let written = || {
        let at = path.metadata().ok()?.modified().ok()?;
        Some(at.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64)
    };
    let meta = std::fs::read(path.with_extension("meta.json")).unwrap_or_default();
    let meta: Value = serde_json::from_slice(&meta).unwrap_or_default();
    let mut above = path.ancestors();
    above.find(|at| at.ends_with("subagents"));
    let session = above.next().and_then(|of| of.file_name()?.to_str());
    meta["finished"] != true
        && written().is_some_and(|at| now - at < SILENT)
        && session.is_some_and(|of| claude::owner(of).is_some())
}

fn workers(path: &Path, live: bool, now: i64, args: &Args<'_>) -> Value {
    let mut found = agents(path)
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let id = name.strip_suffix(".meta.json")?.to_owned();
            let said = entry.path().with_file_name(format!("{id}.jsonl"));
            let at = std::fs::metadata(&said).ok()?.modified().ok()?;
            let at = at.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64;
            Some((at, id, entry.path(), said))
        })
        .collect::<Vec<_>>();
    found.sort_by(|a, b| b.cmp(a));
    if args.reverse {
        found.reverse();
    }
    let from = if args.cursor {
        args.stamp.max(0) as usize
    } else {
        0
    };
    let more = found.len() > from.saturating_add(args.limit);
    let rows = found.into_iter().skip(from).take(args.limit);
    let rows = rows.map(|(at, id, meta, said)| {
        let meta: Value = std::fs::read(meta)
            .ok()
            .and_then(|raw| serde_json::from_slice(&raw).ok())
            .unwrap_or_default();
        let word = |key: &str| text(meta[key].as_str().unwrap_or_default(), 160);
        let ended = meta["finished"] == true;
        let active = !ended && live && now - at < SILENT;
        // Those of a workflow are never said to be finished; their last words tell.
        let flow = meta["agentType"] == "workflow-subagent";
        let ended = ended || flow && !active && claude::ending(&said).is_some();
        let mut title = word("description");
        if title.is_empty() {
            title = "Worker".into();
        }
        let model = crate::display::model_label(&word("model"));
        // An alias, such as `sonnet`, is all there may be.
        let mut letters = model.chars();
        let first = letters.next().into_iter().flat_map(char::to_uppercase);
        let model = first.chain(letters).collect::<String>();
        let subtitle = ["Agent", &model, &word("effort")]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let status = if active {
            "Đang chạy"
        } else if ended {
            "Đã xong"
        } else {
            "Đã dừng"
        };
        let name = claude::worker_name(&id);
        json!({"chat":name.is_some(),"kind":"Claude Agent","updated":at,
            "id":name.unwrap_or(id),"title":title,"subtitle":subtitle,"meta":format!("{status} · {}",date(Some(at))),
            "active":active,"failed":false,
            // The count of what runs asks for `only`, often, and shows nothing of it.
            "output":if args.only && !active {String::new()} else {told(&said,at,active)}})
    });
    // The place in the list is the whole cursor; its name only has to be one.
    let next = Some(((from + args.limit) as i64, args.thread.to_owned()));
    finish(args, rows.collect(), next, more)
}

/// What an agent was asked, did last and said last. Kept until its history grows.
fn told(path: &Path, at: i64, active: bool) -> String {
    type Kept = HashMap<std::path::PathBuf, (i64, bool, String)>;
    static KEPT: std::sync::LazyLock<std::sync::Mutex<Kept>> =
        std::sync::LazyLock::new(Default::default);
    let lock = || KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((then, was, words)) = lock().get(path)
        && (*then, *was) == (at, active)
    {
        return words.clone();
    }
    let words = tell(path, active).unwrap_or_default();
    let mut kept = lock();
    if kept.len() > 400 {
        kept.clear();
    }
    kept.insert(path.to_owned(), (at, active, words.clone()));
    words
}
/// The beginning of what was written, its lines as they are.
fn cut(words: &str, most: usize) -> String {
    let words = words.trim();
    match words.char_indices().nth(most) {
        Some((end, _)) => format!("{}…", words[..end].trim_end()),
        None => words.to_owned(),
    }
}
fn tell(path: &Path, active: bool) -> Option<String> {
    const STEPS: usize = 6;
    /// Requests kept beside the talk are long; further back than this is not worth the wait.
    const BACK: u64 = 6 << 20;
    let mut file = File::open(path).ok()?;
    let end = file.metadata().ok()?.len();
    let mut asked = String::new();
    let mut seen = 0;
    forwards(&mut file, 0, |_, line| {
        seen += 1;
        let line: Value = serde_json::from_slice(line).unwrap_or_default();
        if line["type"] == "user" {
            let said = &line["message"]["content"];
            let said = said.as_str().or_else(|| said[0]["text"].as_str());
            asked = cut(said.unwrap_or_default(), 700);
        }
        asked.is_empty() && seen < 8
    });
    let (mut steps, mut said) = (vec![], String::new());
    backwards(&mut file, end, |at, line| {
        if memchr::memmem::find(line, br#""role":"assistant""#).is_some()
            && let Ok(line) = serde_json::from_slice::<Value>(line)
            && line["type"] == "assistant"
        {
            let parts = line["message"]["content"].as_array();
            for part in parts.into_iter().flatten().rev() {
                match part["type"].as_str() {
                    Some("text") if said.is_empty() => {
                        said = cut(part["text"].as_str().unwrap_or_default(), 1200);
                    }
                    Some("tool_use") if steps.len() < STEPS => steps.push(step(part)),
                    _ => {}
                }
            }
        }
        (steps.len() < STEPS || said.is_empty()) && end - at < BACK
    })?;
    steps.reverse();
    let part = |name: &str, words: String| (!words.is_empty()).then(|| format!("{name}\n{words}"));
    let steps = part("Vừa làm", steps.join("\n"));
    let said = part(
        if active {
            "Nói gần nhất"
        } else {
            "Báo cáo"
        },
        said,
    );
    let all = if active { [steps, said] } else { [said, steps] };
    let all = all.into_iter().chain([part("Được giao", asked)]);
    Some(all.flatten().collect::<Vec<_>>().join("\n\n"))
}
/// One step of an agent in a line: what it said of it, or else what it was done to.
fn step(part: &Value) -> String {
    let input = &part["input"];
    let word = |key: &str| input[key].as_str().filter(|word| !word.is_empty());
    let file = || word("file_path").map(|path| path.rsplit(['/', '\\']).next().unwrap_or(path));
    let what = word("description")
        .or_else(file)
        .or_else(|| word("pattern"))
        .or_else(|| word("command"))
        .or_else(|| word("query"));
    let name = part["name"].as_str().unwrap_or_default();
    let what = what
        .and_then(|what| what.lines().next())
        .unwrap_or_default();
    let line = if what.is_empty() {
        name.to_owned()
    } else {
        format!("{name}: {what}")
    };
    format!("• {}", text(&line, 110))
}

struct Timer {
    title: String,
    how: String,
    at: Option<i64>,
    again: bool,
    dropped: bool,
}

pub(super) fn moment(line: &Value) -> Option<i64> {
    let at = chrono::DateTime::parse_from_rfc3339(line["timestamp"].as_str()?).ok()?;
    Some(at.timestamp_millis())
}

fn schedules(path: &Path, live: bool, now: i64, args: &Args<'_>) -> Res<Value> {
    let mut file = BufReader::with_capacity(1 << 20, File::open(path).map_err(|_| UNREAD)?);
    file.seek(SeekFrom::Start(claude::start(path)))
        .map_err(|_| UNREAD)?;
    let marks = ["CronCreate", "CronDelete", "ScheduleWakeup", "nextFireAt"]
        .map(|mark| memchr::memmem::Finder::new(mark.as_bytes()).into_owned());
    let mut asked: HashMap<String, Value> = HashMap::new();
    let mut timers: Vec<(String, Timer)> = vec![];
    let mut line = vec![];
    loop {
        line.clear();
        if file.read_until(b'\n', &mut line).map_err(|_| UNREAD)? == 0 {
            break;
        }
        // What each request was made of names every tool, at great length.
        let shape = memchr::memmem::find(&line[..line.len().min(64)], b"api-request-shape");
        if shape.is_some() || !marks.iter().any(|mark| mark.find(&line).is_some()) {
            continue;
        }
        let Ok(said) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        let parts = said["message"]["content"].as_array();
        for part in parts.into_iter().flatten() {
            let input = &part["input"];
            match (part["type"].as_str(), part["name"].as_str()) {
                (Some("tool_use"), Some("CronCreate")) => {
                    if let Some(id) = part["id"].as_str() {
                        asked.insert(id.to_owned(), input.clone());
                    }
                }
                (Some("tool_use"), Some("CronDelete")) => {
                    let gone = timers.iter_mut().rev();
                    if let Some((_, timer)) = gone
                        .into_iter()
                        .find(|(id, _)| Some(id.as_str()) == input["id"].as_str())
                    {
                        timer.dropped = true;
                    }
                }
                (Some("tool_use"), Some("ScheduleWakeup")) => {
                    // Each one takes the place of the last.
                    for (_, timer) in timers.iter_mut().filter(|(id, _)| id == "wakeup") {
                        timer.dropped |= timer
                            .at
                            .is_some_and(|at| moment(&said).is_some_and(|asked| asked < at));
                    }
                    let wait = input["delaySeconds"].as_f64();
                    let (Some(wait), Some(from)) = (wait, moment(&said)) else {
                        continue; // One that only stops the loop.
                    };
                    timers.push((
                        "wakeup".into(),
                        Timer {
                            title: text(input["reason"].as_str().unwrap_or_default(), 160),
                            how: "Tự thức dậy".into(),
                            at: Some(from + (wait.clamp(60.0, 3600.0) * 1000.0) as i64),
                            again: false,
                            dropped: false,
                        },
                    ));
                }
                (Some("tool_result"), _) => {
                    let made = &said["toolUseResult"];
                    let asked = part["tool_use_id"].as_str().and_then(|id| asked.remove(id));
                    let (Some(asked), Some(id)) = (asked, made["id"].as_str()) else {
                        continue;
                    };
                    let again = made["recurring"] == true;
                    let when = made["humanSchedule"].as_str().unwrap_or_default();
                    timers.push((
                        id.to_owned(),
                        Timer {
                            title: text(asked["prompt"].as_str().unwrap_or_default(), 160),
                            how: if again {
                                format!("Lặp lại · {}", text(when, 64))
                            } else {
                                "Một lần".into()
                            },
                            at: made["nextFireAt"].as_i64(),
                            again,
                            dropped: false,
                        },
                    ));
                }
                _ => {}
            }
        }
    }
    let mut rows = timers
        .into_iter()
        .map(|(id, timer)| {
            let ahead = timer.at.is_some_and(|at| at > now);
            // They live in the session's process and end with it.
            let active = live && !timer.dropped && (ahead || timer.again);
            (active, timer.at.unwrap_or(0), id, timer)
        })
        .filter(|(active, ..)| *active || !args.only)
        .collect::<Vec<_>>();
    // What is still to come, the nearest first; then what is past, the latest first.
    rows.sort_by_key(|(active, at, ..)| (!active, if *active { *at } else { -at }));
    if args.reverse {
        rows.reverse();
    }
    rows.truncate(100);
    let rows = rows.into_iter().map(|(active, at, id, timer)| {
        let status = if active {
            "Đang bật"
        } else if timer.dropped {
            "Đã huỷ"
        } else if at <= now && !timer.again {
            "Đã qua giờ hẹn"
        } else {
            "Đã tắt cùng phiên"
        };
        let title = if timer.title.is_empty() {
            "Lịch hẹn".into()
        } else {
            timer.title
        };
        // Only the first time of a repeated one is on record.
        let label = if at > now && active {
            "Lần tới"
        } else {
            "Đã hẹn"
        };
        json!({"id":id,"title":title,"subtitle":format!("{status} · {}",timer.how),
            "meta":format!("{label}: {}",date(timer.at)),"active":active,"failed":false})
    });
    Ok(
        json!({"thread":args.thread,"section":args.section,"rows":rows.collect::<Vec<_>>(),
        "more":false,"next_cursor":null}),
    )
}

/// Every whole line before `end`, the last one first, until told to stop.
fn backwards(file: &mut File, end: u64, mut each: impl FnMut(u64, &[u8]) -> bool) -> Option<()> {
    const PART: u64 = 4 << 20;
    let mut at = end;
    let mut held: Vec<u8> = vec![];
    while at > 0 {
        let size = at.min(PART);
        at -= size;
        file.seek(SeekFrom::Start(at)).ok()?;
        let mut part = vec![0; size as usize];
        file.read_exact(&mut part).ok()?;
        part.append(&mut held);
        held = part;
        // Without the newline that ends it, the last line is still being written.
        while let Some(last) = memchr::memrchr(b'\n', &held) {
            let begin = memchr::memrchr(b'\n', &held[..last]);
            let Some(begin) = begin.map(|i| i + 1).or((at == 0).then_some(0)) else {
                held.truncate(last + 1);
                break;
            };
            if !each(at + last as u64 + 1, &held[begin..last]) {
                return Some(());
            }
            held.truncate(begin);
        }
    }
    Some(())
}
/// The same from `at` on, the first one first. Tells where each line begins.
pub(super) fn forwards(
    file: &mut File,
    at: u64,
    mut each: impl FnMut(u64, &[u8]) -> bool,
) -> Option<()> {
    let mut at = at;
    file.seek(SeekFrom::Start(at)).ok()?;
    let mut input = BufReader::with_capacity(1 << 20, file);
    let mut line = vec![];
    loop {
        line.clear();
        let count = input.read_until(b'\n', &mut line).ok()?;
        if line.pop() != Some(b'\n') || !each(at, &line) {
            return Some(());
        }
        at += count as u64;
    }
}

/// 12.345 tokens are 12,3K.
fn tokens(count: i64) -> String {
    let (value, unit) = match count {
        ..1_000 => return count.to_string(),
        ..1_000_000 => (count as f64 / 1e3, "K"),
        _ => (count as f64 / 1e6, "M"),
    };
    let said = format!("{value:.1}");
    format!("{}{unit}", said.trim_end_matches(".0").replace('.', ","))
}

fn requests(path: &Path, args: &Args<'_>) -> Res<Value> {
    let mut file = File::open(path).map_err(|_| UNREAD)?;
    let size = file.metadata().map_err(|_| UNREAD)?.len();
    let from = match (args.cursor, args.reverse) {
        (true, _) => (args.stamp.max(0) as u64).min(size),
        (false, true) => 0,
        (false, false) => size,
    };
    let wanted = memchr::memmem::Finder::new(if args.only {
        br#""isApiErrorMessage":true"#.as_slice()
    } else {
        br#""type":"assistant""#.as_slice()
    });
    let mut seen = HashSet::new();
    let mut rows: Vec<Value> = vec![];
    let mut next = None;
    let each = |place: u64, line: &[u8]| {
        if wanted.find(line).is_none() {
            return true;
        }
        let Ok(said) = serde_json::from_slice::<Value>(line) else {
            return true;
        };
        let failed = said["isApiErrorMessage"] == true;
        let model = said["message"]["model"].as_str().unwrap_or_default();
        if said["type"] != "assistant" || (model.starts_with('<') && !failed) {
            return true;
        }
        // One reply is written in parts, each with its id.
        let id = if failed {
            &said["uuid"]
        } else {
            &said["message"]["id"]
        };
        let Some(id) = id.as_str() else { return true };
        if seen.contains(id) {
            return true;
        }
        if rows.len() == args.limit {
            next = Some((place as i64, "0".to_owned()));
            return false;
        }
        seen.insert(id.to_owned());
        let title = match (model.starts_with('<'), failed) {
            (true, _) => "Yêu cầu hỏng".into(),
            (_, true) => format!("{} · Lỗi", crate::display::model_label(model)),
            _ => crate::display::model_label(model),
        };
        let usage = &said["message"]["usage"];
        let count = |key: &str| usage[key].as_i64().unwrap_or(0);
        let read = count("input_tokens")
            + count("cache_read_input_tokens")
            + count("cache_creation_input_tokens");
        let subtitle = if failed {
            text(&claude::failed_last(line).unwrap_or_default(), 180)
        } else {
            format!(
                "Đọc {} · viết {} token",
                tokens(read),
                tokens(count("output_tokens"))
            )
        };
        rows.push(
            json!({"id":id,"title":title,"subtitle":subtitle,"meta":date(moment(&said)),
            "active":false,"failed":failed}),
        );
        true
    };
    if args.reverse {
        forwards(&mut file, from, each)
    } else {
        backwards(&mut file, from, each)
    }
    .ok_or(UNREAD)?;
    let more = next.is_some();
    Ok(finish(args, rows, next, more))
}

#[cfg(test)]
mod tests {
    use super::*;
    const ID: &str = "00000000-0000-4000-8000-000000000001";

    fn args(section: &'static str, limit: usize) -> Args<'static> {
        Args {
            thread: ID,
            section,
            limit,
            cursor: false,
            stamp: 0,
            id: String::new(),
            reverse: false,
            only: false,
        }
    }
    fn folder() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("claudex-inspect-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("s/subagents")).unwrap();
        dir
    }
    fn titles(page: &Value) -> Vec<String> {
        let rows = page["rows"].as_array().unwrap().iter();
        rows.map(|r| r["title"].as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn requests_page_both_ways_without_splitting_a_reply() {
        let dir = folder();
        let path = dir.join("s.jsonl");
        let say = |id: &str, out: i64| {
            format!(
                r#"{{"type":"assistant","timestamp":"2026-12-24T01:00:00Z","message":{{"id":"{id}","model":"claude-{id}","usage":{{"input_tokens":2,"cache_read_input_tokens":12300,"output_tokens":{out}}}}}}}"#
            ) + "\n"
        };
        let user = "{\"type\":\"user\"}\n".to_owned();
        let bad = r#"{"type":"assistant","uuid":"f","isApiErrorMessage":true,"message":{"id":"x","model":"<synthetic>","content":[]}}"#.to_owned() + "\n";
        let whole = [
            say("a", 1),
            say("a", 7),
            user,
            say("b", 5),
            bad,
            say("c", 3),
        ]
        .concat();
        std::fs::write(&path, whole + r#"{"type":"assistant","#).unwrap();
        for (reverse, expected) in [(false, "C,!,B,A"), (true, "A,B,!,C")] {
            let mut args = args("requests", 1);
            args.reverse = reverse;
            let mut got = vec![];
            loop {
                let page = requests(&path, &args).unwrap();
                got.extend(titles(&page));
                if page["more"] != true {
                    break;
                }
                args.cursor = true;
                args.stamp = page["next_cursor"]["stamp"].as_i64().unwrap();
            }
            let got = got.join(",").replace("Yêu cầu hỏng", "!");
            assert_eq!(got, expected);
        }
        let page = requests(&path, &args("requests", 9)).unwrap();
        assert_eq!(page["rows"][3]["subtitle"], "Đọc 12,3K · viết 7 token");
        let mut only = args("requests", 9);
        only.only = true;
        assert_eq!(titles(&requests(&path, &only).unwrap()).len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_schedule_ends_when_dropped_past_or_left_by_its_process() {
        let dir = folder();
        let path = dir.join("s.jsonl");
        let make = |id: &str, at: i64, again: bool| {
            format!(
                "{}\n{}\n",
                json!({"message":{"content":[{"type":"tool_use","id":format!("t{id}"),"name":"CronCreate","input":{"prompt":id}}]}}),
                json!({"toolUseResult":{"id":id,"humanSchedule":"5 3 * * *","recurring":again,"nextFireAt":at},
                    "message":{"content":[{"type":"tool_result","tool_use_id":format!("t{id}")}]}})
            )
        };
        let drop = json!({"message":{"content":[{"type":"tool_use","name":"CronDelete","input":{"id":"gone"}}]}});
        let text = [
            make("past", 50, false),
            make("later", 900, false),
            make("gone", 800, false),
            make("daily", 60, true),
            make("soon", 200, false),
        ]
        .concat();
        std::fs::write(&path, format!("{text}{drop}\n")).unwrap();
        let mut args = args("schedules", 40);
        let page = schedules(&path, true, 100, &args).unwrap();
        assert_eq!(titles(&page), ["daily", "soon", "later", "gone", "past"]);
        args.only = true;
        let live = schedules(&path, true, 100, &args).unwrap();
        assert_eq!(titles(&live).len(), 3);
        let left = schedules(&path, false, 100, &args).unwrap();
        assert!(titles(&left).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_worker_tells_what_it_was_asked_did_and_said() {
        let dir = folder();
        let path = dir.join("s/subagents/agent-a.jsonl");
        let said = |part: Value| json!({"type":"assistant","message":{"role":"assistant","content":[part]}});
        let lines = [
            json!({"type":"user","message":{"role":"user","content":"Sửa màn\nDự án"}}),
            said(json!({"type":"tool_use","name":"Read","input":{"file_path":"D:/a/b.rs"}})),
            json!({"type":"api-request","x":"\"role\":\"assistant\""}),
            said(json!({"type":"text","text":"Đã đọc xong"})),
            said(
                json!({"type":"tool_use","name":"Bash","input":{"command":"ls","description":"Chạy thử"}}),
            ),
        ];
        let lines = lines.map(|line| line.to_string() + "\n").concat();
        std::fs::write(&path, lines).unwrap();
        let running = "Vừa làm\n• Read: b.rs\n• Bash: Chạy thử\n\nNói gần nhất\nĐã đọc xong\n\nĐược giao\nSửa màn\nDự án";
        assert_eq!(told(&path, 1, true), running);
        assert!(told(&path, 2, false).starts_with("Báo cáo\nĐã đọc xong\n\nVừa làm\n"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_worker_runs_until_it_is_finished_silent_or_alone() {
        let dir = folder();
        let path = dir.join("s.jsonl");
        for (id, meta) in [
            ("a", json!({"description":"Xong","finished":true})),
            (
                "b",
                json!({"description":"Đang làm","model":"sonnet","effort":"low"}),
            ),
        ] {
            let name = |end: &str| dir.join(format!("s/subagents/agent-{id}{end}"));
            std::fs::write(name(".meta.json"), meta.to_string()).unwrap();
            std::fs::write(name(".jsonl"), "").unwrap();
        }
        let now = chrono::Utc::now().timestamp_millis();
        let args = args("workers", 40);
        let running = |live, now| {
            let page = workers(&path, live, now, &args);
            let rows = page["rows"].as_array().unwrap().clone();
            assert_eq!(rows.len(), 2);
            let rows = rows.into_iter().filter(|r| r["active"] == true);
            rows.map(|r| r["title"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(running(true, now), ["Đang làm"]);
        assert!(running(false, now).is_empty());
        assert!(running(true, now + 2 * SILENT).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The pages of a real history: INSPECT=path.
    #[test]
    #[ignore]
    fn this_history() {
        let path = std::path::PathBuf::from(std::env::var("INSPECT").unwrap());
        let now = chrono::Utc::now().timestamp_millis();
        let at = std::time::Instant::now();
        let shown = |page: Value| {
            for row in page["rows"].as_array().unwrap() {
                println!("{} | {} | {}", row["title"], row["subtitle"], row["meta"]);
                println!("{}", row["output"].as_str().unwrap_or_default());
            }
            println!("more={} {:?}\n", page["more"], at.elapsed());
        };
        shown(workers(&path, true, now, &args("workers", 5)));
        shown(schedules(&path, true, now, &args("schedules", 40)).unwrap());
        shown(requests(&path, &args("requests", 5)).unwrap());
        let mut only = args("requests", 5);
        only.only = true;
        shown(requests(&path, &only).unwrap());
    }
}
