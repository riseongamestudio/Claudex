//! Claude accounts as Cockpit Tools keeps them. Adding, removing and signing in
//! stay in Cockpit; this asks Cockpit's own command line for the list, for what
//! is left of each, and to change to another. No sign-in data comes through here.
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{Mutex, mpsc},
    time::{Duration, Instant},
};

const PLATFORM: &str = "claude_manager";
const MISSING: &str = "Chưa cài Cockpit Tools trên máy này";
const SILENT: &str = "Cockpit Tools không trả lời";

/// Cockpit's command line, when it is installed.
pub fn program() -> Option<PathBuf> {
    let found = folder()?.join(if cfg!(windows) {
        "cockpit-cli-bundled.exe"
    } else {
        "cockpit-cli-bundled"
    });
    found.is_file().then_some(found)
}
fn folder() -> Option<PathBuf> {
    Some(if cfg!(windows) {
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Cockpit Tools")
    } else {
        "/Applications/Cockpit Tools.app/Contents/MacOS".into()
    })
}
/// Cockpit is there, from before it had anything to ask.
pub fn outdated() -> bool {
    program().is_none() && folder().is_some_and(|folder| folder.is_dir())
}

struct Cockpit {
    child: Child,
    input: ChildStdin,
    lines: mpsc::Receiver<String>,
    calls: u64,
}
impl Drop for Cockpit {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Cockpit {
    fn open() -> Result<Self, String> {
        let mut command = Command::new(program().ok_or(MISSING)?);
        command
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = command.spawn().map_err(|_| SILENT)?;
        let input = child.stdin.take().ok_or(SILENT)?;
        let output = child.stdout.take().ok_or(SILENT)?;
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let mut this = Self {
            child,
            input,
            lines,
            calls: 0,
        };
        this.ask(
            "initialize",
            json!({"protocolVersion":"2024-11-05","capabilities":{},
                "clientInfo":{"name":"claudex","version":env!("CARGO_PKG_VERSION")}}),
            Duration::from_secs(8),
        )?;
        this.write(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}))?;
        Ok(this)
    }
    fn write(&mut self, body: &Value) -> Result<(), String> {
        writeln!(self.input, "{body}")
            .and_then(|()| self.input.flush())
            .map_err(|_| SILENT.into())
    }
    fn ask(&mut self, method: &str, params: Value, patience: Duration) -> Result<Value, String> {
        self.calls += 1;
        let id = self.calls;
        self.write(&json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))?;
        let end = Instant::now() + patience;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let line = self.lines.recv_timeout(left).map_err(|_| SILENT)?;
            let Ok(mut reply) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if reply["id"] == id {
                return match reply["error"]["message"].as_str() {
                    Some(error) => Err(brief(error)),
                    None => Ok(reply["result"].take()),
                };
            }
        }
    }
    fn tool(&mut self, name: &str, arguments: Value, patience: Duration) -> Result<Value, String> {
        let reply = self.ask(
            "tools/call",
            json!({"name":name,"arguments":arguments}),
            patience,
        )?;
        let text = reply["content"][0]["text"].as_str().unwrap_or_default();
        if reply["isError"] == true {
            return Err(brief(text));
        }
        Ok(serde_json::from_str(text).unwrap_or(Value::Null))
    }
}

fn brief(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default().trim();
    if line.is_empty() {
        SILENT.into()
    } else {
        line.chars().take(200).collect()
    }
}

/// The account Claude Desktop is signed in to, by the id Claude gives it.
fn in_use() -> Option<String> {
    let mut places = Vec::new();
    if cfg!(windows) {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            places.extend(
                std::fs::read_dir(PathBuf::from(local).join("Claude-Data"))
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|entry| entry.path()),
            );
        }
        if let Some(roaming) = std::env::var_os("APPDATA") {
            places.push(PathBuf::from(roaming).join("Claude"));
        }
    } else if let Some(home) = std::env::home_dir() {
        places.push(home.join("Library/Application Support/Claude"));
    }
    places
        .into_iter()
        .map(|place| place.join("config.json"))
        .filter_map(|path| Some((std::fs::metadata(&path).ok()?.modified().ok()?, path)))
        .max()
        .and_then(|(_, path)| {
            let config: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
            Some(config["lastKnownAccountUuid"].as_str()?.to_owned())
        })
}

/// Cockpit's id for each account, against the id Claude gives it.
fn owners() -> Vec<(String, String)> {
    let read = || -> rusqlite::Result<Vec<(String, String)>> {
        let path = std::env::home_dir()
            .unwrap_or_default()
            .join(".cockpit_tools/claude_accounts.sqlite");
        let db = rusqlite::Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        db.prepare(
            "SELECT account_id,provider_user_id FROM summaries WHERE provider_user_id IS NOT NULL",
        )?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect()
    };
    read().unwrap_or_default()
}

/// One account the way the account list draws it.
fn row(account: &Value, quota: &Value, current: bool) -> Option<Value> {
    let name = account["email"].as_str().filter(|name| !name.is_empty())?;
    let part = |key: &str| {
        let part = &quota["quota"]["data"][key];
        (
            part["usedPercent"]
                .as_f64()
                .map(|used| (100. - used).clamp(0., 100.)),
            part["resetAt"].as_i64(),
        )
    };
    let (short, week) = (part("fiveHour"), part("sevenDay"));
    Some(
        json!({"id":account["id"],"name":name,"workspace":account["plan"].as_str().unwrap_or("Claude"),
        "quota_units":crate::pools::quota_units(account,true),
        "quota":[short.0,week.0],"reset":[short.1,week.1],"current":current,
        "at":quota["quota"]["updatedAt"].as_i64().or(quota["updatedAt"].as_i64()).map(|ms| ms / 1000)}),
    )
}

fn read() -> Result<Vec<Value>, String> {
    let mut cockpit = Cockpit::open()?;
    let list = cockpit.tool(
        "list_accounts",
        json!({"platform":PLATFORM}),
        Duration::from_secs(8),
    )?;
    let using = in_use();
    let owners = owners();
    Ok(list["accounts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|account| {
            let id = account["id"].as_str()?;
            let quota = cockpit
                .tool(
                    "get_account_quota",
                    json!({"platform":PLATFORM,"accountId":id}),
                    Duration::from_secs(8),
                )
                .unwrap_or_default();
            let current = using.is_some()
                && owners
                    .iter()
                    .any(|(own, user)| own == id && Some(user) == using.as_ref());
            row(account, &quota, current)
        })
        .collect())
}

struct Known {
    at: Option<Instant>,
    rows: Result<Vec<Value>, String>,
    switching: bool,
    failure: String,
}
static KNOWN: Mutex<Known> = Mutex::new(Known {
    at: None,
    rows: Ok(Vec::new()),
    switching: false,
    failure: String::new(),
});

/// What to show, asking Cockpit again once the last answer is old. Null where
/// Cockpit is not installed.
pub fn reply() -> Value {
    if program().is_none() {
        return Value::Null;
    }
    // Held while asking, so that two readers start Cockpit once.
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if known
        .at
        .is_none_or(|at| at.elapsed() > Duration::from_secs(20))
    {
        known.rows = read();
        known.at = Some(Instant::now());
    }
    let mut reply = json!({"busy":known.switching,"failure":known.failure});
    match &known.rows {
        Ok(rows) => reply["accounts"] = rows.clone().into(),
        Err(error) => reply["error"] = error.as_str().into(),
    }
    reply
}

/// What Cockpit last said of the accounts, at once. Old news is asked for again
/// behind the caller's back. Nothing where Cockpit is not installed.
pub fn known_rows() -> Option<Vec<Value>> {
    use std::sync::atomic::{AtomicBool, Ordering};
    static ASKING: AtomicBool = AtomicBool::new(false);
    static LAST: Mutex<(Option<Instant>, Option<Vec<Value>>)> = Mutex::new((None, None));
    program()?;
    let last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let old = last
        .0
        .is_none_or(|at| at.elapsed() > Duration::from_secs(60));
    if old && !ASKING.swap(true, Ordering::AcqRel) {
        std::thread::spawn(|| {
            let rows = reply()["accounts"].as_array().cloned();
            let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
            last.0 = Some(Instant::now());
            if rows.is_some() {
                last.1 = rows;
            }
            drop(last);
            ASKING.store(false, Ordering::Release);
        });
    }
    last.1.clone().filter(|rows| !rows.is_empty())
}

/// Hand Claude Desktop to another account. Cockpit closes it and opens it again;
/// the reply says that it began, and `reply` how it ended.
pub fn switch(id: &str) -> Value {
    let known = |rows: &Known| {
        rows.rows.as_ref().is_ok_and(|rows| {
            rows.iter()
                .any(|row| row["id"] == id && row["current"] != true)
        })
    };
    {
        let mut state = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
        if state.switching {
            return json!({"error":"Đang đổi tài khoản"});
        }
        if !known(&state) {
            return json!({"error":"Tài khoản này không còn trong danh sách"});
        }
        state.switching = true;
        state.failure.clear();
    }
    let id = id.to_owned();
    std::thread::spawn(move || {
        let result = Cockpit::open().and_then(|mut cockpit| {
            cockpit.tool(
                "switch_account",
                json!({"platform":PLATFORM,"accountId":id}),
                Duration::from_secs(120),
            )
        });
        let mut state = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
        state.switching = false;
        state.at = None;
        state.failure = result.err().unwrap_or_default();
    });
    json!({"started":true})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn used_becomes_what_is_left() {
        let account = json!({"id":"a","email":"a@b.c","plan":"Pro"});
        let quota =
            json!({"quota":{"data":{"fiveHour":{"usedPercent":62,"resetAt":5},"sevenDay":{}}}});
        let row = row(&account, &quota, true).unwrap();
        assert_eq!(row["quota"], json!([38.0, null]));
        assert_eq!(row["reset"], json!([5, null]));
        assert_eq!(row["current"], true);
        assert!(super::row(&json!({"id":"a"}), &quota, false).is_none());
    }

    #[test]
    fn an_unknown_account_is_never_switched_to() {
        assert!(switch("not-there")["error"].is_string());
    }

    /// Reads the accounts of this computer; changes nothing.
    #[test]
    #[ignore]
    fn this_pc() {
        let at = Instant::now();
        let rows = read().unwrap();
        println!(
            "{} accounts, {} in use, {:?}",
            rows.len(),
            rows.iter().filter(|row| row["current"] == true).count(),
            at.elapsed()
        );
        assert!(rows.iter().all(|row| row["quota"][0].is_number()));
    }
}
