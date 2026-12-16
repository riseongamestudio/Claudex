#![allow(dead_code)]
// Tests may not bind an actual interface or read/write a real OS credential.
extern crate self as peerlink;
pub struct PairKey; impl PairKey {pub fn new(_: &str, _: &str)->Result<Self,String>{Ok(Self)}}
pub struct RemoteHost;
impl RemoteHost{pub fn start(_: &PairKey,_:impl Fn(())->())->Result<Self,String>{panic!("test must not open WAN")}}
mod sync_host {
    pub fn answer(_: &()){}

    pub struct Host {
        pub addr: std::net::SocketAddr,
        pub code: String,
    }
    pub fn start(_: std::net::SocketAddr, _: cockdex_sync::Credential) -> Result<Host, String> {
        panic!("isolated pairing tests must not bind a listener")
    }
}
#[path = "../../src/pairing_backend.rs"]
mod backend;
