use super::*;
use std::{
    net::{TcpListener, TcpStream},
    path::PathBuf,
    sync::atomic::AtomicUsize,
};
use subtle::ConstantTimeEq;
fn request(s: &mut TcpStream, token: &str) -> io::Result<(String, Option<Value>)> {
    let deny = || io::Error::other("bad request");
    let mut data = [0u8; 16384];
    let mut n = 0;
    let (offset, path, len) = loop {
        let count = s.read(&mut data[n..])?;
        if count == 0 {
            return Err(deny());
        }
        n += count;
        let mut fields = [httparse::EMPTY_HEADER; 48];
        let mut req = httparse::Request::new(&mut fields);
        let httparse::Status::Complete(end) = req.parse(&data[..n]).map_err(|_| deny())? else {
            continue;
        };
        let mut headers = HashMap::new();
        for h in req.headers.iter() {
            if headers
                .insert(
                    h.name.to_ascii_lowercase(),
                    std::str::from_utf8(h.value).map_err(|_| deny())?,
                )
                .is_some()
            {
                return Err(deny());
            }
        }
        let addr = s.local_addr()?.to_string();
        let same = |key: &str, value: &str| {
            headers
                .get(key)
                .is_some_and(|h| bool::from(h.as_bytes().ct_eq(value.as_bytes())))
        };
        if !same("host", &addr)
            || !same("authorization", &format!("Bearer {token}"))
            || headers.contains_key("transfer-encoding")
            || headers.contains_key("origin") && !same("origin", &format!("http://{addr}"))
            || !matches!(
                headers.get("sec-fetch-site").copied(),
                None | Some("same-origin" | "none")
            )
        {
            return Err(deny());
        }
        let path = req.path.ok_or_else(deny)?;
        let len = headers
            .get("content-length")
            .unwrap_or(&"0")
            .parse::<usize>()
            .map_err(|_| deny())?;
        match req.method {
            Some("GET") if len == 0 => {}
            Some("POST")
                if len > 0
                    && len
                        <= if path == "/v1/message" {
                            MAX - 4096
                        } else {
                            256 * 1024
                        }
                    && same("content-type", "application/json")
                    && same("x-relay-csrf", token) => {}
            _ => return Err(deny()),
        }
        break (end, path.to_owned(), len);
    };
    if n - offset > len {
        return Err(deny());
    }
    let mut bytes = vec![0; len];
    bytes[..n - offset].copy_from_slice(&data[offset..n]);
    s.read_exact(&mut bytes[n - offset..])?;
    Ok((
        path,
        if len == 0 {
            None
        } else {
            Some(serde_json::from_slice(&bytes).map_err(|_| deny())?)
        },
    ))
}
fn connection(mut s: TcpStream, host: Arc<Host>, token: &str) -> io::Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(4)))?;
    s.set_write_timeout(Some(Duration::from_secs(4)))?;
    let (status, payload) = match request(&mut s, token) {
        Ok((p, b)) => match host.api(&p, b) {
            Ok(v) => ("200 OK", v),
            Err(_) => ("409 Conflict", json!({"error":"unconfirmed"})),
        },
        Err(_) => ("403 Forbidden", json!({"error":"denied"})),
    };
    let bytes = serde_json::to_vec(&payload)?;
    write!(
        s,
        "HTTP/1.0 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        bytes.len()
    )?;
    s.write_all(&bytes)
}
pub fn listen(host: Arc<Host>, file: PathBuf, pid: u32) -> io::Result<registry::Guard> {
    let server = TcpListener::bind(("127.0.0.1", 0))?;
    let mut random = [0u8; 32];
    getrandom::fill(&mut random).map_err(|_| io::Error::other("nonce"))?;
    let token: String = random.iter().map(|v| format!("{v:02x}")).collect();
    let guard = registry::claim(
        file,
        json!({"schemaVersion":1,"pid":std::process::id(),"enginePid":pid,"url":format!("http://{}",server.local_addr()?),"epoch":host.epoch,"token":token}),
    )?;
    let host = Arc::downgrade(&host);
    thread::spawn(move || {
        let count = Arc::new(AtomicUsize::new(0));
        for socket in server.incoming().flatten() {
            let Some(h) = host.upgrade() else { break };
            if count.load(Ordering::Acquire) >= 12 {
                continue;
            }
            let token = token.clone();
            let c = count.clone();
            c.fetch_add(1, Ordering::AcqRel);
            thread::spawn(move || {
                let _ = connection(socket, h, &token);
                c.fetch_sub(1, Ordering::AcqRel);
            });
        }
    });
    Ok(guard)
}
