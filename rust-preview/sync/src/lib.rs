//! One independent Noise session per operation. No automatic retry or plaintext fallback.
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use serde_json::Value;
use snow::{Builder, TransportState};
use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
    time::Duration,
};
type Res<T> = Result<T, &'static str>;
const MAX: usize = 10 * 1024 * 1024;
const IO: &str = "Mất kết nối với PC";
const AUTH: &str = "Không xác thực được thiết bị";
const INVALID: &str = "Dữ liệu không hợp lệ";
#[derive(Clone)]
pub struct Credential {
    pub id: [u8; 16],
    key: [u8; 32],
}
impl Credential {
    pub fn new() -> Res<Self> {
        let mut v = Self {
            id: [0; 16],
            key: [0; 32],
        };
        getrandom::getrandom(&mut v.id).map_err(|_| AUTH)?;
        getrandom::getrandom(&mut v.key).map_err(|_| AUTH)?;
        Ok(v)
    }
    pub fn code(&self) -> String {
        B64.encode([&self.id[..], &self.key[..]].concat())
    }
    pub fn parse(text: &str) -> Res<Self> {
        if text.len() != 64 {
            return Err(INVALID);
        }
        let data = B64.decode(text).map_err(|_| INVALID)?;
        Ok(Self {
            id: data[..16].try_into().map_err(|_| INVALID)?,
            key: data[16..].try_into().map_err(|_| INVALID)?,
        })
    }
}
fn init(s: &mut TcpStream) -> Res<()> {
    // Winsock inherits FIONBIO from the nonblocking listener. Frames below
    // use blocking read_exact/write_all with deadlines, including the handshake.
    s.set_nonblocking(false).map_err(|_| IO)?;
    s.set_nodelay(true).map_err(|_| IO)?;
    s.set_read_timeout(Some(Duration::from_secs(20)))
        .map_err(|_| IO)?;
    s.set_write_timeout(Some(Duration::from_secs(15)))
        .map_err(|_| IO)
}
fn handshake(s: &mut TcpStream, cred: &Credential, client: bool) -> Res<TransportState> {
    let p = Builder::new(
        "Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s"
            .parse()
            .map_err(|_| AUTH)?,
    )
    .psk(0, &cred.key)
    .prologue(&cred.id);
    let mut h = if client {
        p.build_initiator()
    } else {
        p.build_responder()
    }
    .map_err(|_| AUTH)?;
    for send in [client, !client] {
        let mut b = [0u8; 48];
        if send {
            if h.write_message(&[], &mut b).map_err(|_| AUTH)? != 48 {
                return Err(AUTH);
            }
            s.write_all(&b).map_err(|_| IO)?;
        } else {
            s.read_exact(&mut b).map_err(|_| AUTH)?;
            h.read_message(&b, &mut []).map_err(|_| AUTH)?;
        }
    }
    h.into_transport_mode().map_err(|_| AUTH)
}
fn send(s: &mut TcpStream, t: &mut TransportState, data: &Value) -> Res<()> {
    let plain = serde_json::to_vec(data).map_err(|_| INVALID)?;
    if plain.len() > MAX {
        return Err("Phản hồi quá lớn");
    }
    let mut out = vec![0; 65535];
    let mut input = vec![0; 60001];
    let mut parts = plain.chunks(60000).peekable();
    while let Some(chunk) = parts.next() {
        input[0] = parts.peek().is_none() as u8;
        input[1..=chunk.len()].copy_from_slice(chunk);
        let n = t
            .write_message(&input[..=chunk.len()], &mut out)
            .map_err(|_| AUTH)?;
        s.write_all(&(n as u16).to_be_bytes())
            .and_then(|_| s.write_all(&out[..n]))
            .map_err(|_| IO)?;
    }
    Ok(())
}
fn receive(s: &mut TcpStream, t: &mut TransportState) -> Res<Value> {
    let mut plain = Vec::new();
    let mut out = vec![0; 65535];
    let mut buf = vec![0; 65535];
    for _ in 0..=(MAX / 60000) {
        let mut len = [0; 2];
        s.read_exact(&mut len).map_err(|_| IO)?;
        let n = u16::from_be_bytes(len) as usize;
        if !(18..=60017).contains(&n) {
            return Err(INVALID);
        }
        s.read_exact(&mut buf[..n]).map_err(|_| IO)?;
        let used = t.read_message(&buf[..n], &mut out).map_err(|_| AUTH)?;
        if used < 2 || plain.len() + used - 1 > MAX {
            return Err(INVALID);
        }
        plain.extend_from_slice(&out[1..used]);
        if out[0] == 1 {
            return serde_json::from_slice(&plain).map_err(|_| INVALID);
        }
        if out[0] != 0 || used != 60001 {
            return Err(INVALID);
        }
    }
    Err(INVALID)
}
pub fn client(addr: SocketAddr, key: &Credential, request: &Value) -> Res<Value> {
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(4)).map_err(|_| IO)?;
    init(&mut s)?;
    s.write_all(&key.id).map_err(|_| IO)?;
    let mut t = handshake(&mut s, key, true)?;
    send(&mut s, &mut t, request).map_err(|_| "Chưa rõ kết quả gửi. Kiểm tra trên PC.")?;
    receive(&mut s, &mut t).map_err(|_| "Chưa nhận được biên nhận. Kiểm tra trên PC.")
}
pub fn serve(
    mut s: TcpStream,
    lookup: impl FnOnce([u8; 16]) -> Option<Credential>,
    handle: impl FnOnce(Value) -> Value,
) -> Res<()> {
    init(&mut s)?;
    let mut id = [0; 16];
    s.read_exact(&mut id).map_err(|_| IO)?;
    let key = lookup(id).filter(|k| k.id == id).ok_or(AUTH)?;
    let mut t = handshake(&mut s, &key, false)?;
    let req = receive(&mut s, &mut t)?;
    let response = handle(req);
    send(&mut s, &mut t, &response)
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::net::TcpListener;
    #[test]
    fn real_socket() {
        let key = Credential::new().unwrap();
        let client_key = Credential::parse(&key.code()).unwrap();
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = server.local_addr().unwrap();
        let worker = std::thread::spawn(move || {
            let (s, _) = server.accept().unwrap();
            assert!(
                serve(
                    s,
                    |_| Some(key.clone()),
                    |_| panic!("invalid peer reached handler")
                )
                .is_err()
            );
            let (s, _) = server.accept().unwrap();
            serve(s, |_| Some(key), |v| v).unwrap()
        });
        let mut wrong = client_key.clone();
        wrong.key[0] ^= 1;
        let data = json!({"text":"Đồng bộ".repeat(45000)});
        assert!(client(addr, &wrong, &data).is_err());
        assert_eq!(client(addr, &client_key, &data).unwrap(), data);
        worker.join().unwrap();
    }
}
