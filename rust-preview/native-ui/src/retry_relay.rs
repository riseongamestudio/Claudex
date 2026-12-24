//! Narrow native recovery transport, ported from src/relay.rs.
use super::history::Res;
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
    path::PathBuf,
    time::Duration,
};
use uuid::Uuid;

const OFF: &str = "Chưa kết nối được với Codex Desktop";
const UNKNOWN: &str = "Chưa rõ kết quả. Kiểm tra trong Codex trước khi thử lại.";
pub(crate) fn base() -> Res<PathBuf> {
    home(".claudex")
}
/// Codex's relay announces itself where it always has.
fn relay_home() -> Res<PathBuf> {
    home(".cockdex")
}
fn home(name: &str) -> Res<PathBuf> {
    if std::env::args().any(|a| matches!(a.as_str(), "--smoke" | "--sync-fixture")) {
        return Ok(PathBuf::from(
            std::env::var_os("CLAUDEX_TEST_HOME").ok_or(OFF)?,
        ));
    }
    Ok(PathBuf::from(std::env::home_dir().ok_or(OFF)?).join(name))
}
pub(crate) struct Prepared {
    socket: TcpStream,
    request: Vec<u8>,
    epoch: String,
}
pub(crate) struct Client {
    port: u16,
    token: String,
    pub(crate) epoch: String,
}
impl Client {
    pub(crate) fn open() -> Res<Self> {
        let path = relay_home()?.join("desktop-relay/active.json");
        let m = fs::symlink_metadata(&path).map_err(|_| OFF)?;
        if !m.is_file() || m.len() > 8192 {
            return Err(OFF.into());
        }
        let v: Value =
            serde_json::from_slice(&fs::read(path).map_err(|_| OFF)?).map_err(|_| OFF)?;
        let port = v["url"]
            .as_str()
            .and_then(|url| url.strip_prefix("http://127.0.0.1:"))
            .and_then(|p| p.parse::<u16>().ok())
            .filter(|p| *p != 0)
            .ok_or(OFF)?;
        let token = v["token"]
            .as_str()
            .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or(OFF)?;
        let epoch = v["epoch"].as_str().filter(|s| !s.is_empty()).ok_or(OFF)?;
        if v["schemaVersion"] != 1 {
            return Err(OFF.into());
        }
        Ok(Self {
            port,
            token: token.into(),
            epoch: epoch.into(),
        })
    }
    pub(crate) fn call(&self, path: &str, body: Option<Value>) -> Res<Value> {
        self.prepare(path, body)?.submit()
    }
    // Establish the loopback connection before reserving an operation. A failed
    // connect cannot have delivered a byte and must never strand the chat.
    pub(crate) fn prepare(&self, path: &str, body: Option<Value>) -> Res<Prepared> {
        let addr = SocketAddr::from(([127, 0, 0, 1], self.port));
        let socket = TcpStream::connect_timeout(&addr, Duration::from_secs(2)).map_err(|_| OFF)?;
        socket
            .set_read_timeout(Some(Duration::from_secs(if body.is_some() {
                16
            } else {
                3
            })))
            .map_err(|_| OFF)?;
        socket
            .set_write_timeout(Some(Duration::from_secs(3)))
            .map_err(|_| OFF)?;
        let current = Self::open()?;
        if current.epoch != self.epoch || current.port != self.port || current.token != self.token {
            return Err("Relay vừa kết nối lại. Thao tác chưa gửi.".into());
        }
        let method = if body.is_some() { "POST" } else { "GET" };
        let data = body.map(|b| b.to_string()).unwrap_or_default();
        let request = format!("{method} {path} HTTP/1.0\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nX-Relay-CSRF: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{data}",self.port,self.token,self.token,data.len()).into_bytes();
        Ok(Prepared {
            socket,
            request,
            epoch: self.epoch.clone(),
        })
    }
}
impl Prepared {
    pub(crate) fn submit(self) -> Res<Value> {
        let mut s = self.socket;
        s.write_all(&self.request).map_err(|_| UNKNOWN)?;
        let mut buf = Vec::new();
        s.take(2_100_001)
            .read_to_end(&mut buf)
            .map_err(|_| UNKNOWN)?;
        if buf.len() > 2_100_000 {
            return Err(UNKNOWN.into());
        }
        let raw = std::str::from_utf8(&buf).map_err(|_| UNKNOWN)?;
        let (head, payload) = raw.split_once("\r\n\r\n").ok_or(UNKNOWN)?;
        // A partial body can itself be valid JSON. Never settle an operation
        // based on that prefix, or on a response with ambiguous framing.
        let mut lines = head.lines();
        let mut first = lines.next().ok_or(UNKNOWN)?.split_whitespace();
        if !matches!(first.next(), Some("HTTP/1.0" | "HTTP/1.1")) {
            return Err(UNKNOWN.into());
        }
        let status = first.next().ok_or(UNKNOWN)?;
        let mut length = None;
        for line in lines {
            let (name, value) = line.split_once(':').ok_or(UNKNOWN)?;
            if name.eq_ignore_ascii_case("transfer-encoding") {
                return Err(UNKNOWN.into());
            }
            if name.eq_ignore_ascii_case("content-length") {
                let size = value.trim().parse::<usize>().map_err(|_| UNKNOWN)?;
                if length.replace(size).is_some() {
                    return Err(UNKNOWN.into());
                }
            }
        }
        if length.is_some_and(|size| size != payload.len()) {
            return Err(UNKNOWN.into());
        }
        if status != "200" {
            return Err(if matches!(status, "400" | "401" | "403" | "413") {
                "Codex từ chối thao tác."
            } else {
                UNKNOWN
            }
            .into());
        }
        let v: Value = serde_json::from_str(payload).map_err(|_| UNKNOWN)?;
        if v["epoch"] != self.epoch {
            return Err(UNKNOWN.into());
        }
        Ok(v)
    }
}
impl Client {
    pub(crate) fn state(&self, id: &str, models: bool) -> Res<Value> {
        Uuid::parse_str(id).map_err(|_| OFF)?;
        let body = json!({"epoch":self.epoch,"thread_id":id});
        let result = self.call(
            if models {
                "/v1/chat-controls/models"
            } else {
                "/v1/chat-controls/read"
            },
            Some(body),
        )?;
        if result["thread_id"] != id {
            return Err(OFF.into());
        }
        Ok(result)
    }
}

fn ledger() -> Res<rusqlite::Connection> {
    let dir = base()?.join("rust-preview");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let db =
        rusqlite::Connection::open(dir.join("operations.sqlite")).map_err(|e| e.to_string())?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS ops(id TEXT PRIMARY KEY,thread TEXT,kind TEXT,state TEXT,created INTEGER DEFAULT(unixepoch())); CREATE UNIQUE INDEX IF NOT EXISTS outstanding ON ops(thread) WHERE state='uncertain';").map_err(|e|e.to_string())?;
    Ok(db)
}
pub fn pending(id: &str) -> Res<Option<String>> {
    use rusqlite::OptionalExtension;
    ledger()?
        .query_row(
            "SELECT id FROM ops WHERE thread=? AND state='uncertain'",
            [id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())
}
