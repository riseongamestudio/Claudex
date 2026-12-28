//! Explicit opt-in peer transport. Importing this crate starts no runtime or network activity.
//! Each request is sent once; a lost response is uncertain and must be reconciled by operation UUID.
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use iroh::{
    Endpoint, EndpointAddr, EndpointId, RelayMap, RelayMode, SecretKey,
    endpoint::{Connection, presets},
};
use serde_json::Value;
use std::{
    collections::HashMap,
    future::Future,
    io::Write,
    net::SocketAddr,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    runtime::Runtime,
    sync::{Mutex, Semaphore},
    task::JoinHandle,
};

pub type Result<T> = std::result::Result<T, String>;
pub const ALPN: &[u8] = b"peerlink/rpc/1";
pub const MAX_BODY: usize = 10 * 1024 * 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(30);
const UNCERTAIN: &str = "Chưa rõ kết quả gửi. Kiểm tra biên nhận trên PC; không gửi lại tự động.";
const AUTH: &str = "Không xác thực được thiết bị đã ghép đôi";

/// Install the JVM and a global Application Context before constructing an Android endpoint.
/// # Safety
/// Both pointers must remain valid until the process exits. Call once during app initialization.
#[cfg(target_os = "android")]
pub unsafe fn install_android_jni_context(
    vm: *mut std::ffi::c_void,
    application_context: *mut std::ffi::c_void,
) {
    unsafe {
        iroh::dns::install_android_jni_context(vm, application_context);
    }
}

/// Disabled is the default. Community requires explicit API/UI opt-in. Self-hosted relay
/// mode uses only the explicit relay URLs, without public DNS/address discovery.
#[derive(Clone, Default)]
pub enum RemoteConfig {
    #[default]
    Disabled,
    /// Automatically choose an authenticated direct path or community relay
    /// using the stable paired identity. No LAN address is persisted.
    Auto,
    Community,
    /// Community relay only, with direct IP transports disabled.
    RelayOnly,
    SelfHosted {
        relays: Vec<String>,
    },
    Direct {
        bind: SocketAddr,
        desktop: Option<SocketAddr>,
    },
    #[cfg(test)]
    LocalRelayOnly {
        url: String,
    },
}
#[derive(Clone, Copy)]
enum Role {
    Desktop,
    Phone,
}
fn shared_key(text: &str) -> Result<[u8; 32]> {
    if !matches!(text.len(), 43 | 64) {
        return Err("Mã ghép đôi không hợp lệ".into());
    }
    let bytes = URL_SAFE_NO_PAD
        .decode(text)
        .map_err(|_| "Mã ghép đôi không hợp lệ")?;
    match bytes.len() {
        32 => bytes
            .as_slice()
            .try_into()
            .map_err(|_| "Mã ghép đôi không hợp lệ".into()),
        48 => bytes[16..]
            .try_into()
            .map_err(|_| "Mã ghép đôi không hợp lệ".into()),
        _ => Err("Mã ghép đôi không hợp lệ".into()),
    }
}
/// Per-app material. Never serialize or log the derived key.
pub struct PairKey([u8; 32]);
impl PairKey {
    pub fn new(application: &str, pairing_code: &str) -> Result<Self> {
        if application.len() > 128
            || !application.contains('.')
            || !application.split('.').all(|part| {
                !part.is_empty()
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            })
        {
            return Err("Invalid application namespace".into());
        }
        let secret = shared_key(pairing_code)?;
        let context = format!("PeerLink v1 application {application}");
        Ok(Self(blake3::derive_key(&context, &secret)))
    }
}
fn identity(shared: &[u8; 32], role: Role) -> SecretKey {
    let context = match role {
        Role::Desktop => "PeerLink QUIC v1 desktop identity",
        Role::Phone => "PeerLink QUIC v1 phone identity",
    };
    SecretKey::from_bytes(&blake3::derive_key(context, shared))
}
pub fn desktop_id(key: &PairKey) -> Result<String> {
    Ok(identity(&key.0, Role::Desktop).public().to_string())
}
pub fn phone_id(key: &PairKey) -> Result<String> {
    Ok(identity(&key.0, Role::Phone).public().to_string())
}

// One runtime for the process, replaced when it is found dead. The old one is
// left behind, not dropped: dropping waits for threads that no longer answer.
type Shared = std::sync::RwLock<Option<&'static Runtime>>;
static RUNTIME: Shared = Shared::new(None);
fn runtime() -> Result<&'static Runtime> {
    const LOST: &str = "Không khởi tạo được kết nối từ xa";
    if let Some(runtime) = *RUNTIME.read().map_err(|_| LOST)? {
        return Ok(runtime);
    }
    let mut slot = RUNTIME.write().map_err(|_| LOST)?;
    if let Some(runtime) = *slot {
        return Ok(runtime);
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .thread_name("peerlink")
        .build()
        .map_err(|_| LOST)?;
    Ok(*slot.insert(Box::leak(Box::new(runtime))))
}
/// Drops `dead` from use, unless another caller already has.
fn abandon_runtime(dead: &'static Runtime) {
    if let Ok(mut slot) = RUNTIME.write()
        && slot.is_some_and(|now| std::ptr::eq(now, dead))
    {
        *slot = None;
    }
}
fn blocking<T>(future: impl Future<Output = Result<T>>) -> Result<T> {
    if tokio::runtime::Handle::try_current().is_ok() {
        return Err("Gọi API đồng bộ từ luồng nền, không gọi trong async runtime".into());
    }
    runtime()?.block_on(future)
}

pub mod guard;
pub mod stream;

async fn endpoint(shared: &[u8; 32], role: Role, config: &RemoteConfig) -> Result<Endpoint> {
    bind_protocol(shared, role, config, ALPN).await
}

async fn bind_protocol(
    shared: &[u8; 32],
    role: Role,
    config: &RemoteConfig,
    protocol: &[u8],
) -> Result<Endpoint> {
    bind_protocol_with_transport(shared, role, config, protocol, None).await
}

pub(crate) async fn bind_protocol_with_transport(
    shared: &[u8; 32],
    role: Role,
    config: &RemoteConfig,
    protocol: &[u8],
    transport: Option<iroh::endpoint::QuicTransportConfig>,
) -> Result<Endpoint> {
    let builder = match config {
        RemoteConfig::Disabled => return Err("Kết nối từ xa chưa được bật".into()),
        RemoteConfig::Auto | RemoteConfig::Community => Endpoint::builder(presets::N0),
        RemoteConfig::RelayOnly => Endpoint::builder(presets::N0)
            .clear_ip_transports()
            .transport_config(
                iroh::endpoint::QuicTransportConfig::builder()
                    .send_window(131072)
                    .keep_alive_interval(std::time::Duration::from_secs(3))
                    .build(),
            ),
        RemoteConfig::SelfHosted { relays } => {
            if relays.is_empty() {
                return Err("Cần ít nhất một relay HTTPS".into());
            }
            let urls: std::result::Result<Vec<iroh::RelayUrl>, _> =
                relays.iter().map(|s| s.parse()).collect();
            let urls = urls.map_err(|_| "Địa chỉ relay không hợp lệ")?;
            if urls.iter().any(|u| {
                u.scheme() != "https"
                    || u.host().is_none()
                    || !u.username().is_empty()
                    || u.password().is_some()
                    || u.query().is_some()
                    || u.fragment().is_some()
            }) {
                return Err("Relay phải là URL HTTPS không chứa thông tin đăng nhập".into());
            }
            Endpoint::builder(presets::Minimal)
                .clear_address_lookup()
                .relay_mode(RelayMode::Custom(RelayMap::from_iter(urls)))
        }
        RemoteConfig::Direct { bind, .. } => Endpoint::builder(presets::Minimal)
            .relay_mode(RelayMode::Disabled)
            .clear_address_lookup()
            .clear_ip_transports()
            .bind_addr(*bind)
            .map_err(|_| "Địa chỉ bind không hợp lệ")?,
        #[cfg(test)]
        RemoteConfig::LocalRelayOnly { url } => {
            let relay: iroh::RelayUrl = url.parse().map_err(|_| "invalid local relay")?;
            if relay.host_str() != Some("127.0.0.1") {
                return Err("test relay must be loopback".into());
            }
            Endpoint::builder(presets::Minimal)
                .clear_address_lookup()
                .clear_ip_transports()
                .relay_mode(RelayMode::Custom(RelayMap::from_iter([relay])))
        }
    };
    let builder = if let Some(transport) = transport {
        builder.transport_config(transport)
    } else {
        builder
    };
    builder
        .secret_key(identity(shared, role))
        .alpns(vec![protocol.to_vec()])
        .bind()
        .await
        .map_err(|_| "Không mở được kết nối từ xa".into())
}
fn peer_address(expected: EndpointId, config: &RemoteConfig) -> EndpointAddr {
    match config {
        RemoteConfig::Direct {
            desktop: Some(addr),
            ..
        } => EndpointAddr::new(expected).with_ip_addr(*addr),
        RemoteConfig::Direct { desktop: None, .. } => EndpointAddr::new(expected),
        RemoteConfig::SelfHosted { relays } => relays
            .iter()
            .filter_map(|s| s.parse().ok())
            .fold(EndpointAddr::new(expected), |addr, relay| {
                addr.with_relay_url(relay)
            }),
        #[cfg(test)]
        RemoteConfig::LocalRelayOnly { url } => {
            EndpointAddr::new(expected).with_relay_url(url.parse().unwrap())
        }
        RemoteConfig::Auto
        | RemoteConfig::Community
        | RemoteConfig::RelayOnly
        | RemoteConfig::Disabled => EndpointAddr::new(expected),
    }
}

// Claudex: where a computer was last reached. Looking it up takes seconds; the
// lookup still runs beside these, so an old address costs nothing.
type Known = std::sync::Mutex<HashMap<EndpointId, Vec<iroh::TransportAddr>>>;
fn known() -> &'static Known {
    static KNOWN: OnceLock<Known> = OnceLock::new();
    KNOWN.get_or_init(Default::default)
}
fn with_known(mut address: EndpointAddr) -> EndpointAddr {
    if let Ok(known) = known().lock() {
        for at in known.get(&address.id).into_iter().flatten() {
            address = match at {
                iroh::TransportAddr::Ip(at) => address.with_ip_addr(*at),
                iroh::TransportAddr::Relay(url) => address.with_relay_url(url.clone()),
                _ => address,
            };
        }
    }
    address
}
/// Addresses from an earlier run, as [`addresses`] told them.
pub fn remember_addresses(key: &PairKey, addresses: &[String]) {
    let parsed: Vec<_> = addresses
        .iter()
        .take(8)
        .filter_map(|text| {
            if let Ok(at) = text.parse::<SocketAddr>() {
                return Some(iroh::TransportAddr::Ip(at));
            }
            let url = text.parse::<iroh::RelayUrl>().ok()?;
            (url.scheme() == "https").then_some(iroh::TransportAddr::Relay(url))
        })
        .collect();
    if let Ok(mut known) = known().lock() {
        known.insert(identity(&key.0, Role::Desktop).public(), parsed);
    }
}
/// Where the live connection to this computer goes, the path in use first.
/// Private: for the application's own storage, never for a log.
pub fn addresses(key: &PairKey) -> Vec<String> {
    let cache_key = blake3::derive_key("PeerLink QUIC v1 local client cache", &key.0);
    let client = match clients().try_lock() {
        Ok(clients) => clients.get(&cache_key).cloned(),
        Err(_) => None,
    };
    let Some(client) = client else {
        return Vec::new();
    };
    let Some(connection) = client.connection.try_lock().ok().and_then(|c| c.clone()) else {
        return Vec::new();
    };
    let paths = connection.paths();
    let mut found: Vec<_> = paths
        .iter()
        .filter_map(|path| {
            let at = match path.remote_addr() {
                iroh::TransportAddr::Ip(at) => at.to_string(),
                iroh::TransportAddr::Relay(url) => url.to_string(),
                _ => return None,
            };
            Some((!path.is_selected(), at))
        })
        .collect();
    found.sort();
    found.dedup();
    found.into_iter().map(|(_, at)| at).take(8).collect()
}

/// How long the path in use takes there and back.
pub fn round_trip(key: &PairKey) -> Option<Duration> {
    let cache_key = blake3::derive_key("PeerLink QUIC v1 local client cache", &key.0);
    let client = clients().try_lock().ok()?.get(&cache_key).cloned()?;
    let connection = client.connection.try_lock().ok()?.clone()?;
    let paths = connection.paths();
    paths
        .iter()
        .find(|path| path.is_selected())
        .map(|path| path.stats().rtt)
}

struct Bounded(Vec<u8>);
impl Write for Bounded {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.0.len().saturating_add(bytes.len()) > MAX_BODY {
            return Err(std::io::Error::other("message too large"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
fn encode(value: &Value) -> Result<Vec<u8>> {
    let mut out = Bounded(Vec::new());
    serde_json::to_writer(&mut out, value).map_err(|_| "Dữ liệu vượt giới hạn 10 MiB")?;
    Ok(out.0)
}
// Claudex: a caller says with this field that it takes a packed reply, and with
// the other that the reply may wait for those of requests that do not say so.
// Neither reaches the handler; a host that knows neither ignores both.
const PACKED_FIELD: &str = "_z";
const LATER_FIELD: &str = "_later";
const PACKED: u32 = 1 << 31;
const WORTH_PACKING: usize = 1024;

fn pack(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut out = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
    out.write_all(bytes).ok()?;
    out.finish().ok().filter(|packed| packed.len() < bytes.len())
}
fn unpack(bytes: &[u8]) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut out = Vec::new();
    flate2::read::DeflateDecoder::new(bytes)
        .take(MAX_BODY as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|_| "Dữ liệu nén không hợp lệ")?;
    if out.len() > MAX_BODY {
        return Err("Dữ liệu vượt giới hạn 10 MiB".into());
    }
    Ok(out)
}

async fn receive(recv: &mut iroh::endpoint::RecvStream) -> Result<Value> {
    let mut size = [0; 4];
    recv.read_exact(&mut size)
        .await
        .map_err(|_| "Thiếu dữ liệu")?;
    let size = u32::from_be_bytes(size);
    let packed = size & PACKED != 0;
    let size = (size & !PACKED) as usize;
    if size > MAX_BODY {
        return Err("Dữ liệu vượt giới hạn 10 MiB".into());
    }
    let mut bytes = vec![0; size];
    recv.read_exact(&mut bytes)
        .await
        .map_err(|_| "Thiếu dữ liệu")?;
    let mut trailing = [0; 1];
    if recv
        .read(&mut trailing)
        .await
        .map_err(|_| "Luồng dữ liệu không hợp lệ")?
        .is_some()
    {
        return Err("Luồng dữ liệu có phần thừa".into());
    }
    if packed {
        bytes = unpack(&bytes)?;
    }
    serde_json::from_slice(&bytes).map_err(|_| "Dữ liệu JSON không hợp lệ".into())
}
async fn transmit(send: &mut iroh::endpoint::SendStream, bytes: &[u8]) -> Result<()> {
    transmit_marked(send, bytes, 0).await
}
async fn transmit_marked(
    send: &mut iroh::endpoint::SendStream,
    bytes: &[u8],
    mark: u32,
) -> Result<()> {
    send.write_all(&(bytes.len() as u32 | mark).to_be_bytes())
        .await
        .map_err(|_| UNCERTAIN)?;
    send.write_all(bytes).await.map_err(|_| UNCERTAIN)?;
    send.finish().map_err(|_| UNCERTAIN)?;
    Ok(())
}
fn authenticated(connection: &Connection, expected: EndpointId) -> bool {
    connection.remote_id() == expected && connection.alpn() == ALPN
}

type Handler = Arc<dyn Fn(Value) -> Value + Send + Sync + 'static>;
pub struct RemoteHost(Arc<Host>);
struct Host {
    shared: [u8; 32],
    config: RemoteConfig,
    handler: Handler,
    active: Arc<AtomicBool>,
    live: std::sync::Mutex<Live>,
}
struct Live {
    runtime: &'static Runtime,
    endpoint: Endpoint,
    accept: JoinHandle<()>,
}
impl Host {
    fn bind(
        shared: [u8; 32],
        config: &RemoteConfig,
        handler: Handler,
        active: Arc<AtomicBool>,
    ) -> Result<Live> {
        let runtime = runtime()?;
        let config = config.clone();
        blocking(async move {
            let endpoint = endpoint(&shared, Role::Desktop, &config).await?;
            let expected = identity(&shared, Role::Phone).public();
            let accept = tokio::spawn(accept_loop(endpoint.clone(), expected, handler, active));
            Ok(Live {
                runtime,
                endpoint,
                accept,
            })
        })
    }
    fn live(&self) -> std::sync::MutexGuard<'_, Live> {
        self.live.lock().unwrap_or_else(|held| held.into_inner())
    }
    fn stop(&self) -> Endpoint {
        self.active.store(false, Ordering::Release);
        let live = self.live();
        live.accept.abort();
        live.endpoint.clone()
    }
    /// Binds again where the runtime or the endpoint is gone. The pairing and
    /// the handler stay; requests under way are lost, as on any disconnect.
    fn renew(&self, dead: Option<&'static Runtime>) -> Result<()> {
        if let Some(dead) = dead {
            abandon_runtime(dead);
        }
        let fresh = Self::bind(
            self.shared,
            &self.config,
            self.handler.clone(),
            self.active.clone(),
        )?;
        let mut live = self.live();
        if !self.active.load(Ordering::Acquire) {
            fresh.accept.abort();
            return Ok(());
        }
        live.accept.abort();
        *live = fresh;
        Ok(())
    }
}
/// A host lives inside an application that must not end with its transport, so
/// this looks after it from a plain thread and leaves once the host is dropped.
fn look_after(host: std::sync::Weak<Host>, patience: guard::Patience) {
    let mut silent = 0;
    loop {
        std::thread::sleep(patience.every);
        let Some(host) = host.upgrade() else { return };
        if !host.active.load(Ordering::Acquire) {
            return;
        }
        let (runtime, ended) = {
            let live = host.live();
            (
                live.runtime,
                live.accept.is_finished() || live.endpoint.is_closed(),
            )
        };
        silent = match guard::beat(runtime.handle(), patience.answer) {
            guard::Beat::Silent => silent + 1,
            _ => 0,
        };
        let dead = silent >= patience.silent;
        if (dead || ended) && host.renew(dead.then_some(runtime)).is_ok() {
            silent = 0;
        }
    }
}
impl RemoteHost {
    /// Explicit opt-in to public community relays and n0 address lookup.
    pub fn start(
        key: &PairKey,
        handler: impl Fn(Value) -> Value + Send + Sync + 'static,
    ) -> Result<Self> {
        Self::start_with_config(key, handler, RemoteConfig::Community)
    }
    pub fn start_with_config(
        key: &PairKey,
        handler: impl Fn(Value) -> Value + Send + Sync + 'static,
        config: RemoteConfig,
    ) -> Result<Self> {
        Self::start_with_patience(key, handler, config, guard::Patience::default())
    }
    fn start_with_patience(
        key: &PairKey,
        handler: impl Fn(Value) -> Value + Send + Sync + 'static,
        config: RemoteConfig,
        patience: guard::Patience,
    ) -> Result<Self> {
        let handler: Handler = Arc::new(handler);
        let active = Arc::new(AtomicBool::new(true));
        let live = Host::bind(key.0, &config, handler.clone(), active.clone())?;
        let host = Arc::new(Host {
            shared: key.0,
            config,
            handler,
            active,
            live: std::sync::Mutex::new(live),
        });
        let weak = Arc::downgrade(&host);
        std::thread::Builder::new()
            .name("peerlink-guard".into())
            .spawn(move || look_after(weak, patience))
            .map_err(|_| "Không khởi tạo được kết nối từ xa")?;
        Ok(Self(host))
    }
    pub fn endpoint_id(&self) -> String {
        self.0.live().endpoint.id().to_string()
    }
    pub fn direct_addresses(&self) -> Vec<SocketAddr> {
        self.0.live().endpoint.addr().ip_addrs().copied().collect()
    }
    pub fn network_change(&self) -> Result<()> {
        let endpoint = self.0.live().endpoint.clone();
        blocking(async move {
            endpoint.network_change().await;
            Ok(())
        })
    }
    /// Durable pairing revocation is the caller's job; this closes every current connection.
    pub fn close(&self) -> Result<()> {
        let endpoint = self.0.stop();
        blocking(async move {
            endpoint.close().await;
            Ok(())
        })
    }
}
impl Drop for RemoteHost {
    fn drop(&mut self) {
        let endpoint = self.0.stop();
        if let Ok(runtime) = runtime() {
            runtime.spawn(async move {
                endpoint.close().await;
            });
        }
    }
}
async fn accept_loop(
    endpoint: Endpoint,
    expected: EndpointId,
    handler: Handler,
    active: Arc<AtomicBool>,
) {
    let connections = Arc::new(Semaphore::new(8));
    let operations = Arc::new(Semaphore::new(16));
    while let Some(incoming) = endpoint.accept().await {
        let Ok(slot) = connections.clone().try_acquire_owned() else {
            incoming.refuse();
            continue;
        };
        let handler = handler.clone();
        let active = active.clone();
        let operations = operations.clone();
        tokio::spawn(async move {
            let _slot = slot;
            let Ok(Ok(connection)) = tokio::time::timeout(IO_TIMEOUT, incoming).await else {
                return;
            };
            if !authenticated(&connection, expected) || !active.load(Ordering::Acquire) {
                connection.close(1u32.into(), b"unauthorized");
                return;
            }
            while let Ok((mut send, mut recv)) = connection.accept_bi().await {
                let Ok(slot) = operations.clone().try_acquire_owned() else {
                    connection.close(2u32.into(), b"busy");
                    break;
                };
                let handler = handler.clone();
                let active = active.clone();
                tokio::spawn(async move {
                    let slot = Arc::new(slot);
                    let handler_slot = slot.clone();
                    let _slot = slot;
                    let operation = async {
                        let mut request = receive(&mut recv).await?;
                        let mut told = |field: &str| {
                            request
                                .as_object_mut()
                                .and_then(|fields| fields.remove(field))
                                .is_some_and(|value| value == true)
                        };
                        let packs = told(PACKED_FIELD);
                        if told(LATER_FIELD) {
                            let _ = send.set_priority(-1);
                        }
                        let output = tokio::task::spawn_blocking(move || -> Result<(Vec<u8>, u32)> {
                            // A timed-out stream cannot release admission while its synchronous
                            // handler is still running. Keep the same permit in both lifetimes.
                            let _slot = handler_slot;
                            if !active.load(Ordering::Acquire) {
                                return Err("Đã thu hồi kết nối".into());
                            }
                            let bytes = encode(&handler(request))?;
                            let packed = (packs && bytes.len() >= WORTH_PACKING)
                                .then(|| pack(&bytes))
                                .flatten();
                            Ok(packed.map_or((bytes, 0), |packed| (packed, PACKED)))
                        })
                        .await
                        .map_err(|_| "Không xử lý được yêu cầu")??;
                        transmit_marked(&mut send, &output.0, output.1).await
                    };
                    let _ = tokio::time::timeout(IO_TIMEOUT, operation).await;
                });
            }
        });
    }
}

/// A retained mobile endpoint and multiplexed connection. Construct only after opt-in.
pub struct RemoteClient {
    endpoint: Endpoint,
    expected: EndpointId,
    config: RemoteConfig,
    connection: Mutex<Option<Connection>>,
}
/// Coarse path information only. A public-looking address does not prove
/// that a route is independent of an overlay, VPN, NAT, or tunnel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Unknown,
    Loopback,
    PrivateIp,
    SharedIp,
    OtherIp,
    Relay,
}

fn ip_route(ip: std::net::IpAddr) -> Route {
    use std::net::IpAddr;
    match ip.to_canonical() {
        a if a.is_loopback() => Route::Loopback,
        IpAddr::V4(v) if v.octets()[0] == 100 && (64..=127).contains(&v.octets()[1]) => {
            Route::SharedIp
        }
        IpAddr::V4(v) if v.is_private() || v.is_link_local() => Route::PrivateIp,
        IpAddr::V6(v) if v.is_unique_local() || v.is_unicast_link_local() => Route::PrivateIp,
        _ => Route::OtherIp,
    }
}

/// Snapshot of the selected application path. No peer address or identity leaves this API.
pub fn selected_route(connection: &Connection) -> Route {
    let paths = connection.paths();
    let mut chosen = paths.iter().filter(|p| p.is_selected());
    let Some(p) = chosen.next() else {
        return Route::Unknown;
    };
    if chosen.next().is_some() {
        return Route::Unknown;
    }
    if p.is_relay() {
        return Route::Relay;
    }
    match p.remote_addr() {
        iroh::TransportAddr::Ip(addr) => ip_route(addr.ip()),
        _ => Route::Unknown,
    }
}

/// Observations at the two boundaries of one successful RPC. A path can
/// also change between the samples. Neither sample represents every packet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RouteObservation {
    pub opened: Route,
    pub received: Route,
}

impl RemoteClient {
    pub fn new(key: &PairKey, config: RemoteConfig) -> Result<Self> {
        let shared = key.0;
        blocking(async move { Self::create(shared, config).await })
    }
    async fn create(shared: [u8; 32], config: RemoteConfig) -> Result<Self> {
        Ok(Self {
            endpoint: endpoint(&shared, Role::Phone, &config).await?,
            expected: identity(&shared, Role::Desktop).public(),
            config,
            connection: Mutex::new(None),
        })
    }
    pub fn request(&self, body: &Value) -> Result<Value> {
        self.request_observed(body).map(|(value, _)| value)
    }
    pub fn request_observed(&self, body: &Value) -> Result<(Value, RouteObservation)> {
        let bytes = encode(body)?;
        blocking(self.exchange(bytes))
    }
    async fn exchange(&self, bytes: Vec<u8>) -> Result<(Value, RouteObservation)> {
        let connection = {
            let mut cached = self.connection.lock().await;
            if cached.as_ref().is_some_and(|c| c.close_reason().is_some()) {
                *cached = None;
            }
            if cached.is_none() {
                let c = tokio::time::timeout(
                    IO_TIMEOUT,
                    self.endpoint
                        .connect(with_known(peer_address(self.expected, &self.config)), ALPN),
                )
                .await
                .map_err(|_| "Không kết nối được với PC")?
                .map_err(|_| "Không kết nối được với PC")?;
                if !authenticated(&c, self.expected) {
                    c.close(1u32.into(), b"unauthorized");
                    return Err(AUTH.into());
                }
                *cached = Some(c);
            }
            cached.as_ref().unwrap().clone()
        };
        let operation = async {
            let (mut send, mut recv) = connection
                .open_bi()
                .await
                .map_err(|_| "Chưa gửi được yêu cầu")?;
            let opened = selected_route(&connection);
            transmit(&mut send, &bytes).await?;
            let value = receive(&mut recv)
                .await
                .map_err(|_| UNCERTAIN.to_string())?;
            let received = selected_route(&connection);
            Ok((value, RouteObservation { opened, received }))
        };
        tokio::time::timeout(IO_TIMEOUT, operation)
            .await
            .map_err(|_| UNCERTAIN.to_string())?
    }
    pub fn close(&self) -> Result<()> {
        blocking(async {
            self.endpoint.close().await;
            Ok(())
        })
    }
    pub fn network_change(&self) -> Result<()> {
        blocking(async {
            self.endpoint.network_change().await;
            Ok(())
        })
    }
}
impl Drop for RemoteClient {
    fn drop(&mut self) {
        let endpoint = self.endpoint.clone();
        if let Ok(runtime) = runtime() {
            runtime.spawn(async move {
                endpoint.close().await;
            });
        }
    }
}
type Clients = Mutex<HashMap<[u8; 32], Arc<RemoteClient>>>;
fn clients() -> &'static Clients {
    static CLIENTS: OnceLock<Clients> = OnceLock::new();
    CLIENTS.get_or_init(Mutex::default)
}
/// Explicit opt-in request using public community services. A single retained endpoint per key.
/// No request replay, including after a stream/write/response error.
pub fn request(key: &PairKey, body: &Value) -> Result<Value> {
    request_observed(key, body).map(|(value, _)| value)
}
/// The same cached, single-send RPC with local route observations.
pub fn request_observed(key: &PairKey, body: &Value) -> Result<(Value, RouteObservation)> {
    cached_request(key, body, None)
}

/// Single-send RPC with one deadline across client creation, the shared
/// connection queue, discovery, handshake and response. An expired request
/// may already have reached the peer. Only retry idempotent reads.
pub fn request_observed_with_timeout(
    key: &PairKey,
    body: &Value,
    budget: Duration,
) -> Result<(Value, RouteObservation)> {
    cached_request(key, body, Some(budget))
}

// Claudex: a request the computer answers only once something changed. It must
// not stand in the way of finding a new route, so it is let go for that.
struct Holding(tokio::sync::Notify, std::sync::atomic::AtomicUsize);
static HOLDING: Holding = Holding(
    tokio::sync::Notify::const_new(),
    std::sync::atomic::AtomicUsize::new(0),
);
struct Held;
impl Drop for Held {
    fn drop(&mut self) {
        HOLDING.1.fetch_sub(1, Ordering::AcqRel);
    }
}
pub fn request_held(key: &PairKey, body: &Value, budget: Duration) -> Result<Value> {
    HOLDING.1.fetch_add(1, Ordering::AcqRel);
    let _held = Held;
    let shared = key.0;
    let bytes = encode(body)?;
    let cache_key = blake3::derive_key("PeerLink QUIC v1 local client cache", &shared);
    blocking(async move {
        // Only over a connection that is there: dialing is for a read that
        // someone waits for.
        let Some(client) = clients().lock().await.get(&cache_key).cloned() else {
            return Err("Chưa có kết nối".into());
        };
        if client.connection.lock().await.is_none() {
            return Err("Chưa có kết nối".into());
        }
        tokio::select! {
            biased;
            () = HOLDING.0.notified() => Err("Đã thôi chờ".into()),
            reply = within_budget(Some(budget), client.exchange(bytes)) => {
                reply.map(|(value, _)| value)
            }
        }
    })
}
/// Let every held request go and wait until none borrows the connection.
pub fn release_held() {
    for _ in 0..40 {
        if HOLDING.1.load(Ordering::Acquire) == 0 {
            return;
        }
        HOLDING.0.notify_waiters();
        std::thread::sleep(Duration::from_millis(5));
    }
}

async fn within_budget<T>(
    budget: Option<Duration>,
    operation: impl Future<Output = Result<T>>,
) -> Result<T> {
    match budget {
        None => operation.await,
        Some(limit) if limit.is_zero() => Err(UNCERTAIN.into()),
        Some(limit) => tokio::time::timeout(limit, operation)
            .await
            .map_err(|_| UNCERTAIN.to_owned())?,
    }
}

fn cached_request(
    key: &PairKey,
    body: &Value,
    budget: Option<Duration>,
) -> Result<(Value, RouteObservation)> {
    let shared = key.0;
    let bytes = encode(body)?;
    let cache_key = blake3::derive_key("PeerLink QUIC v1 local client cache", &shared);
    blocking(within_budget(budget, async move {
        let client = {
            let mut clients = clients().lock().await;
            if let Some(c) = clients.get(&cache_key) {
                c.clone()
            } else {
                if clients.len() >= 8 {
                    return Err("Cần ngắt bớt các PC đã ghép đôi".into());
                }
                let c = Arc::new(RemoteClient::create(shared, RemoteConfig::Community).await?);
                clients.insert(cache_key, c.clone());
                c
            }
        };
        client.exchange(bytes).await
    }))
}
/// Retire an unused, disconnected RPC endpoint before a fresh discovery.
/// A closed QUIC connection can leave stale path state in the endpoint after
/// a peer changes its address. Never remove a borrowed client, an active
/// connection or a dial. This is cache eviction, not an unpairing barrier:
/// Drop schedules the old endpoint's shutdown outside the admission lock.
pub fn retire_disconnected(key: &PairKey) -> bool {
    let cache_key = blake3::derive_key("PeerLink QUIC v1 local client cache", &key.0);
    let retired = {
        let Ok(mut clients) = clients().try_lock() else {
            return false;
        };
        let Some(client) = clients.get_mut(&cache_key).and_then(Arc::get_mut) else {
            return false;
        };
        // Exclusive access to this exact cache generation proves that no
        // exchange, connection attempt or network callback is borrowing it.
        if client
            .connection
            .get_mut()
            .as_ref()
            .is_some_and(|c| c.close_reason().is_none())
        {
            return false;
        }
        clients.remove(&cache_key)
    };
    drop(retired);
    true
}

/// Remove a cached mobile endpoint when unpairing; never send anything to the application handler.
pub fn forget(key: &PairKey) -> Result<()> {
    let cache_key = blake3::derive_key("PeerLink QUIC v1 local client cache", &key.0);
    blocking(async move {
        // Endpoint shutdown can take seconds. Retire the entry atomically, but
        // do not block another host's cache admission while waiting for it.
        let client = { clients().lock().await.remove(&cache_key) };
        if let Some(c) = client {
            c.endpoint.close().await;
        }
        Ok(())
    })
}

/// Opt-in recovery for a previously cached mobile endpoint. Detach only its
/// cached QUIC connection; preserve the endpoint, identity and discovery state.
/// The next request dials again. Existing requests keep their own connection
/// clones: this does not explicitly close them, dispatch a request, or replay
/// an uncertain operation. Use [`forget`] when endpoint shutdown is required.
///
/// Returns `true` when a cached connection was detached, `false` when no client
/// or connection was cached. Returns an error immediately if cache admission
/// or a concurrent connection attempt currently owns the required lock. The
/// caller may retry this local recovery later, never an uncertain mutation.
pub fn reset_connection(key: &PairKey) -> Result<bool> {
    let cache_key = blake3::derive_key("PeerLink QUIC v1 local client cache", &key.0);
    let client = {
        let clients = clients().try_lock().map_err(|_| "Kết nối đang bận")?;
        clients.get(&cache_key).cloned()
    };
    let Some(client) = client else {
        return Ok(false);
    };
    let detached = {
        let mut cached = client
            .connection
            .try_lock()
            .map_err(|_| "Kết nối đang bận")?;
        cached.take()
    };
    // Drop outside both locks. Do not call Connection::close: outstanding
    // streams/writes must be allowed to finish on their retained connection.
    Ok(detached.is_some())
}
/// ConnectivityManager callback for a previously created cached mobile endpoint.
/// Does not create an endpoint, send an application operation, or replay an uncertain request.
pub fn network_change(key: &PairKey) -> Result<()> {
    let cache_key = blake3::derive_key("PeerLink QUIC v1 local client cache", &key.0);
    blocking(async move {
        let client = clients().lock().await.get(&cache_key).cloned();
        if let Some(c) = client {
            c.endpoint.network_change().await;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::net::Ipv4Addr;
    use std::sync::atomic::AtomicUsize;
    fn scoped(code: String) -> PairKey {
        PairKey::new("com.riseon.cockdex", &code).unwrap()
    }
    fn key() -> PairKey {
        scoped(URL_SAFE_NO_PAD.encode([42u8; 32]))
    }
    fn direct(desktop: Option<SocketAddr>) -> RemoteConfig {
        RemoteConfig::Direct {
            bind: (Ipv4Addr::LOCALHOST, 0).into(),
            desktop,
        }
    }
    #[test]
    fn identities_are_stable_role_separated_and_legacy_compatible() {
        let key = key();
        let mut legacy = vec![7u8; 16];
        legacy.extend_from_slice(&[42u8; 32]);
        assert_ne!(desktop_id(&key).unwrap(), phone_id(&key).unwrap());
        assert_eq!(
            desktop_id(&key).unwrap(),
            desktop_id(&scoped(URL_SAFE_NO_PAD.encode(legacy))).unwrap()
        );
        assert!(PairKey::new("com.riseon.abook", "invalid").is_err());
    }
    /// Runs in a process of its own: it kills the runtime every test shares.
    #[test]
    fn a_host_comes_back_after_its_runtime_dies() {
        const CHILD: &str = "PEERLINK_HOST_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let done = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "tests::a_host_comes_back_after_its_runtime_dies",
                    "--nocapture",
                ])
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(
                done.status.success(),
                "{}",
                String::from_utf8_lossy(&done.stderr)
            );
            return;
        }
        let quick = guard::Patience {
            every: Duration::from_millis(50),
            answer: Duration::from_millis(300),
            silent: 2,
            starved: 2,
        };
        let host =
            RemoteHost::start_with_patience(&key(), |v| json!({"reply":v}), direct(None), quick)
                .unwrap();
        let ask = |n: i32| {
            let at = host.direct_addresses().into_iter().find(|a| a.is_ipv4());
            let client = RemoteClient::new(&key(), direct(at)).unwrap();
            assert_eq!(
                client.request(&json!(n)).unwrap(),
                json!({ "reply": n })
            );
        };
        ask(1);
        let dead = runtime().unwrap();
        for _ in 0..2 {
            dead.spawn(async {
                loop {
                    std::thread::park();
                }
            });
        }
        let until = std::time::Instant::now() + Duration::from_secs(20);
        while std::ptr::eq(host.0.live().runtime, dead) {
            assert!(std::time::Instant::now() < until, "never bound again");
            std::thread::sleep(Duration::from_millis(50));
        }
        ask(2);
        // An endpoint that closed by itself is replaced as well.
        let gone = host.0.live().endpoint.clone();
        blocking(async {
            gone.close().await;
            Ok(())
        })
        .unwrap();
        while host.0.live().endpoint.is_closed() {
            assert!(std::time::Instant::now() < until, "never bound again");
            std::thread::sleep(Duration::from_millis(50));
        }
        ask(3);
        std::process::exit(0);
    }
    #[test]
    fn default_is_disabled_and_does_not_bind() {
        assert!(RemoteHost::start_with_config(&key(), |v| v, RemoteConfig::default()).is_err());
        assert!(RemoteClient::new(&key(), RemoteConfig::default()).is_err());
    }
    #[test]
    fn a_packed_reply_comes_out_whole_and_only_for_who_asked() {
        let long = "một dòng lặp lại ".repeat(4000);
        let answer = json!({"text":long});
        let raw = encode(&answer).unwrap();
        let packed = pack(&raw).unwrap();
        assert!(packed.len() * 10 < raw.len());
        assert_eq!(unpack(&packed).unwrap(), raw);
        assert!(unpack(b"not packed").is_err());
        // What would come out larger than any message is refused.
        assert!(unpack(&pack(&vec![0; MAX_BODY + 1]).unwrap()).is_err());

        let host = RemoteHost::start_with_config(
            &key(),
            move |v| json!({"asked":v,"text":long}),
            direct(None),
        )
        .unwrap();
        let mut at = host.direct_addresses().into_iter();
        let client = RemoteClient::new(&key(), direct(at.find(|a| a.is_ipv4()))).unwrap();
        for request in [
            json!({"n":1}),
            json!({"n":1,"_z":true}),
            json!({"n":1,"_z":true,"_later":true}),
        ] {
            let reply = client.request(&request).unwrap();
            assert_eq!(reply["asked"], json!({"n":1}));
            assert_eq!(reply["text"], answer["text"]);
        }
        client.close().unwrap();
        host.close().unwrap();
    }
    #[test]
    fn addresses_of_an_earlier_run_are_dialed_beside_the_lookup() {
        let key = key();
        let told = ["192.0.2.7:4433", "https://relay.example./", "http://plain.example/", "?"];
        remember_addresses(&key, &told.map(str::to_owned));
        let peer = identity(&key.0, Role::Desktop).public();
        let address = with_known(EndpointAddr::new(peer));
        assert_eq!(address.addrs.len(), 2);
        let other = identity(&[9; 32], Role::Desktop).public();
        assert!(with_known(EndpointAddr::new(other)).addrs.is_empty());
        remember_addresses(&key, &[]);
        assert!(with_known(EndpointAddr::new(peer)).addrs.is_empty());
    }
    #[test]
    fn bounds_are_enforced_before_any_connection() {
        let value = Value::String("a".repeat(MAX_BODY));
        assert!(encode(&value).is_err());
    }
    #[test]
    fn actual_loopback_roundtrip_reuses_connection_and_closes() {
        for (ip, expected) in [
            ("100.63.255.255", Route::OtherIp),
            ("100.64.0.0", Route::SharedIp),
            ("::ffff:100.127.255.255", Route::SharedIp),
            ("100.128.0.0", Route::OtherIp),
            ("fd00::1", Route::PrivateIp),
        ] {
            assert_eq!(ip_route(ip.parse().unwrap()), expected);
        }
        let count = Arc::new(AtomicUsize::new(0));
        let seen = count.clone();
        let host = RemoteHost::start_with_config(
            &key(),
            move |v| {
                seen.fetch_add(1, Ordering::SeqCst);
                json!({"reply":v})
            },
            direct(None),
        )
        .unwrap();
        let addr = host
            .direct_addresses()
            .into_iter()
            .find(|a| a.is_ipv4())
            .unwrap();
        assert!(addr.ip().is_loopback());
        let client = RemoteClient::new(&key(), direct(Some(addr))).unwrap();
        // Exercise an actual queued caller without starting another dial.
        blocking(async {
            let _busy = client.connection.lock().await;
            let blocked = client.exchange(encode(&json!("queued"))?);
            assert_eq!(
                within_budget(Some(Duration::from_millis(20)), blocked)
                    .await
                    .unwrap_err(),
                UNCERTAIN
            );
            Ok(())
        })
        .unwrap();
        assert_eq!(count.load(Ordering::SeqCst), 0);
        for i in 0..3 {
            assert_eq!(
                client.request(&json!({"n":i})).unwrap(),
                json!({"reply":{"n":i}})
            );
        }
        let first =
            blocking(async { Ok(client.connection.lock().await.as_ref().unwrap().stable_id()) })
                .unwrap();
        assert!(client.request(&json!("again")).is_ok());
        let second =
            blocking(async { Ok(client.connection.lock().await.as_ref().unwrap().stable_id()) })
                .unwrap();
        assert_eq!(first, second);
        assert_eq!(count.load(Ordering::SeqCst), 4);
        host.close().unwrap();
        client.close().unwrap();
    }

    static CACHE_TEST_GATE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn cached_loopback_client(key: &PairKey, host: &RemoteHost) -> Arc<RemoteClient> {
        let addr = host
            .direct_addresses()
            .into_iter()
            .find(|a| a.is_ipv4())
            .unwrap();
        let client = Arc::new(RemoteClient::new(key, direct(Some(addr))).unwrap());
        let cache_key = blake3::derive_key("PeerLink QUIC v1 local client cache", &key.0);
        blocking(async {
            assert!(
                clients()
                    .lock()
                    .await
                    .insert(cache_key, client.clone())
                    .is_none()
            );
            Ok(())
        })
        .unwrap();
        client
    }

    #[test]
    fn retire_only_idle_disconnected_generation_without_replaying_writes() {
        let _serial = CACHE_TEST_GATE.lock().unwrap();
        let key = PairKey::new("test.retire", &URL_SAFE_NO_PAD.encode([51u8; 32])).unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let calls = hits.clone();
        let host = RemoteHost::start_with_config(
            &key,
            move |v| {
                calls.fetch_add(1, Ordering::SeqCst);
                v
            },
            direct(None),
        )
        .unwrap();
        let client = cached_loopback_client(&key, &host);
        let endpoint = client.endpoint.clone();
        assert!(!retire_disconnected(&key));
        drop(client);
        let held = clients().try_lock().unwrap();
        assert!(!retire_disconnected(&key));
        drop(held);
        assert!(retire_disconnected(&key));
        assert!(!retire_disconnected(&key));
        let next = cached_loopback_client(&key, &host);
        let next_endpoint = next.endpoint.clone();
        drop(next);
        assert_eq!(
            request(&key, &json!("one write")).unwrap(),
            json!("one write")
        );
        assert!(!retire_disconnected(&key));
        blocking(async {
            tokio::time::timeout(Duration::from_secs(5), endpoint.closed())
                .await
                .unwrap();
            Ok(())
        })
        .unwrap();
        assert!(!next_endpoint.is_closed());
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        host.close().unwrap();
        let until = std::time::Instant::now() + Duration::from_secs(3);
        while !retire_disconnected(&key) {
            assert!(std::time::Instant::now() < until);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!retire_disconnected(&key));
        assert_eq!(hits.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn reset_connection_redials_without_disrupting_or_replaying_an_inflight_write() {
        let _serial = CACHE_TEST_GATE.lock().unwrap();
        let key = PairKey::new("test.reset-write", &URL_SAFE_NO_PAD.encode([42u8; 32])).unwrap();
        let writes = Arc::new(AtomicUsize::new(0));
        let seen = writes.clone();
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let release_rx = std::sync::Mutex::new(release_rx);
        let host = RemoteHost::start_with_config(
            &key,
            move |v| {
                if v["action"] == "write" {
                    seen.fetch_add(1, Ordering::SeqCst);
                    started_tx.send(()).unwrap();
                    release_rx
                        .lock()
                        .unwrap()
                        .recv_timeout(Duration::from_secs(5))
                        .unwrap();
                }
                if v["action"] == "uncertain-write" {
                    seen.fetch_add(1, Ordering::SeqCst);
                    return Value::String("x".repeat(MAX_BODY));
                }
                v
            },
            direct(None),
        )
        .unwrap();
        let client = cached_loopback_client(&key, &host);
        let endpoint_id = client.endpoint.id();
        let endpoint_addr = client.endpoint.addr();
        assert!(!reset_connection(&key).unwrap());
        assert_eq!(request(&key, &json!("warmup")).unwrap(), json!("warmup"));
        let old = blocking(async { Ok(client.connection.lock().await.as_ref().unwrap().clone()) })
            .unwrap();
        let write_key = PairKey(key.0);
        let write = std::thread::spawn(move || request(&write_key, &json!({"action":"write"})));
        started_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert!(reset_connection(&key).unwrap());
        assert!(!retire_disconnected(&key));
        assert_eq!(writes.load(Ordering::SeqCst), 1);
        assert!(old.close_reason().is_none());
        assert_eq!(client.endpoint.id(), endpoint_id);
        assert_eq!(client.endpoint.addr(), endpoint_addr);
        assert_eq!(request(&key, &json!("fresh")).unwrap(), json!("fresh"));
        let fresh =
            blocking(async { Ok(client.connection.lock().await.as_ref().unwrap().stable_id()) })
                .unwrap();
        assert_ne!(old.stable_id(), fresh);
        assert!(old.close_reason().is_none());
        release_tx.send(()).unwrap();
        assert_eq!(write.join().unwrap().unwrap(), json!({"action":"write"}));
        assert_eq!(writes.load(Ordering::SeqCst), 1);
        // A lost/invalid response remains uncertain. Local recovery must not
        // resend it, even when the next independent read establishes a route.
        assert_eq!(
            request(&key, &json!({"action":"uncertain-write"})).unwrap_err(),
            UNCERTAIN
        );
        assert!(reset_connection(&key).unwrap());
        assert_eq!(
            request(&key, &json!("read-after-loss")).unwrap(),
            json!("read-after-loss")
        );
        assert_eq!(writes.load(Ordering::SeqCst), 2);
        forget(&key).unwrap();
        assert!(client.endpoint.is_closed());
        assert!(!reset_connection(&key).unwrap());
        host.close().unwrap();
    }

    #[test]
    fn reset_connection_busy_dial_is_immediate_and_does_not_block_another_host() {
        let _serial = CACHE_TEST_GATE.lock().unwrap();
        let a = PairKey::new("test.reset-busy-a", &URL_SAFE_NO_PAD.encode([42u8; 32])).unwrap();
        let b = PairKey::new("test.reset-busy-b", &URL_SAFE_NO_PAD.encode([42u8; 32])).unwrap();
        let host_a = RemoteHost::start_with_config(&a, |v| v, direct(None)).unwrap();
        let host_b = RemoteHost::start_with_config(&b, |v| v, direct(None)).unwrap();
        let client_a = cached_loopback_client(&a, &host_a);
        let client_b = cached_loopback_client(&b, &host_b);
        assert_eq!(request(&b, &json!("before")).unwrap(), json!("before"));
        // Dial owns this same lock. Recovery must fail fast, not queue behind
        // it, and must release global cache admission before touching it.
        let held = client_a.connection.try_lock().unwrap();
        assert_eq!(reset_connection(&a).unwrap_err(), "Kết nối đang bận");
        assert_eq!(request(&b, &json!("during")).unwrap(), json!("during"));
        assert!(client_b.connection.try_lock().unwrap().is_some());
        drop(held);
        let cache = clients().try_lock().unwrap();
        assert_eq!(reset_connection(&a).unwrap_err(), "Kết nối đang bận");
        drop(cache);
        assert!(!reset_connection(&a).unwrap());
        forget(&a).unwrap();
        assert!(client_a.endpoint.is_closed());
        assert_eq!(request(&b, &json!("after")).unwrap(), json!("after"));
        forget(&b).unwrap();
        host_a.close().unwrap();
        host_b.close().unwrap();
    }

    #[test]
    fn reset_connection_reuses_endpoint_after_actual_loopback_host_restart() {
        let _serial = CACHE_TEST_GATE.lock().unwrap();
        let key = PairKey::new("test.reset-restart", &URL_SAFE_NO_PAD.encode([42u8; 32])).unwrap();
        let host = RemoteHost::start_with_config(&key, |_| json!("before"), direct(None)).unwrap();
        let addr = host
            .direct_addresses()
            .into_iter()
            .find(|a| a.is_ipv4())
            .unwrap();
        let client = cached_loopback_client(&key, &host);
        let endpoint_id = client.endpoint.id();
        let endpoint_addr = client.endpoint.addr();
        assert_eq!(request(&key, &json!("read")).unwrap(), json!("before"));
        let first =
            blocking(async { Ok(client.connection.lock().await.as_ref().unwrap().stable_id()) })
                .unwrap();
        host.close().unwrap();
        drop(host);
        let seen = Arc::new(AtomicUsize::new(0));
        let count = seen.clone();
        let restarted = RemoteHost::start_with_config(
            &key,
            move |_| {
                count.fetch_add(1, Ordering::SeqCst);
                json!("after")
            },
            RemoteConfig::Direct {
                bind: addr,
                desktop: None,
            },
        )
        .unwrap();
        assert!(reset_connection(&key).unwrap());
        assert_eq!(seen.load(Ordering::SeqCst), 0);
        assert_eq!(request(&key, &json!("read")).unwrap(), json!("after"));
        assert_eq!(seen.load(Ordering::SeqCst), 1);
        assert_eq!(client.endpoint.id(), endpoint_id);
        assert_eq!(client.endpoint.addr(), endpoint_addr);
        let second =
            blocking(async { Ok(client.connection.lock().await.as_ref().unwrap().stable_id()) })
                .unwrap();
        assert_ne!(first, second);
        forget(&key).unwrap();
        restarted.close().unwrap();
    }
    #[test]
    fn wrong_key_cannot_dispatch() {
        let count = Arc::new(AtomicUsize::new(0));
        let seen = count.clone();
        let host = RemoteHost::start_with_config(
            &key(),
            move |_| {
                seen.fetch_add(1, Ordering::SeqCst);
                json!(true)
            },
            direct(None),
        )
        .unwrap();
        let addr = host
            .direct_addresses()
            .into_iter()
            .find(|a| a.is_ipv4())
            .unwrap();
        let wrong = RemoteClient::new(
            &scoped(URL_SAFE_NO_PAD.encode([43u8; 32])),
            direct(Some(addr)),
        )
        .unwrap();
        assert!(wrong.request(&json!("forbidden")).is_err());
        assert_eq!(count.load(Ordering::SeqCst), 0);
        host.close().unwrap();
        wrong.close().unwrap();
    }
    #[test]
    fn two_pairs_are_independent_and_cross_pair_cannot_dispatch() {
        let key_a = key();
        let key_b = PairKey::new("com.riseon.abook", &URL_SAFE_NO_PAD.encode([42u8; 32])).unwrap();
        assert_ne!(desktop_id(&key_a).unwrap(), desktop_id(&key_b).unwrap());
        let host_a = RemoteHost::start_with_config(&key_a, |_| json!("A"), direct(None)).unwrap();
        let host_b = RemoteHost::start_with_config(&key_b, |_| json!("B"), direct(None)).unwrap();
        let addr_a = host_a
            .direct_addresses()
            .into_iter()
            .find(|a| a.is_ipv4())
            .unwrap();
        let addr_b = host_b
            .direct_addresses()
            .into_iter()
            .find(|a| a.is_ipv4())
            .unwrap();
        assert_ne!(addr_a, addr_b);
        assert_ne!(host_a.endpoint_id(), host_b.endpoint_id());
        let a = RemoteClient::new(&key_a, direct(Some(addr_a))).unwrap();
        let b = RemoteClient::new(&key_b, direct(Some(addr_b))).unwrap();
        assert_eq!(a.request(&json!(1)).unwrap(), json!("A"));
        assert_eq!(b.request(&json!(1)).unwrap(), json!("B"));
        let cross = RemoteClient::new(&key_a, direct(Some(addr_b))).unwrap();
        assert!(cross.request(&json!("cross-pair")).is_err());
        cross.close().unwrap();
        host_a.close().unwrap();
        drop(host_a);
        a.close().unwrap();
        assert_eq!(b.request(&json!(2)).unwrap(), json!("B"));
        host_b.close().unwrap();
        b.close().unwrap();
    }
    #[test]
    fn oversized_response_is_uncertain_and_never_replays_handler() {
        let count = Arc::new(AtomicUsize::new(0));
        let seen = count.clone();
        let host = RemoteHost::start_with_config(
            &key(),
            move |_| {
                seen.fetch_add(1, Ordering::SeqCst);
                Value::String("x".repeat(MAX_BODY))
            },
            direct(None),
        )
        .unwrap();
        let addr = host
            .direct_addresses()
            .into_iter()
            .find(|a| a.is_ipv4())
            .unwrap();
        let client = RemoteClient::new(&key(), direct(Some(addr))).unwrap();
        assert_eq!(
            client.request(&json!("one operation")).unwrap_err(),
            UNCERTAIN
        );
        assert_eq!(count.load(Ordering::SeqCst), 1);
        host.close().unwrap();
        client.close().unwrap();
    }
    #[test]
    fn impostor_phone_and_wrong_alpn_cannot_dispatch() {
        let count = Arc::new(AtomicUsize::new(0));
        let seen = count.clone();
        let host = RemoteHost::start_with_config(
            &key(),
            move |_| {
                seen.fetch_add(1, Ordering::SeqCst);
                json!(true)
            },
            direct(None),
        )
        .unwrap();
        let address = host.0.live().endpoint.addr();
        blocking(async {
            let rogue = endpoint(&[99u8; 32], Role::Phone, &direct(None)).await?;
            let conn = rogue
                .connect(address.clone(), ALPN)
                .await
                .map_err(|_| "test connection")?;
            let attempt = async {
                let (mut tx, mut rx) = conn.open_bi().await.map_err(|_| "closed")?;
                transmit(&mut tx, b"true").await?;
                receive(&mut rx).await
            };
            assert!(
                tokio::time::timeout(Duration::from_secs(3), attempt)
                    .await
                    .is_ok_and(|v| v.is_err())
            );
            rogue.close().await;
            let good = endpoint(&key().0, Role::Phone, &direct(None)).await?;
            assert!(good.connect(address, b"wrong-alpn/1").await.is_err());
            good.close().await;
            Ok(())
        })
        .unwrap();
        assert_eq!(count.load(Ordering::SeqCst), 0);
        host.close().unwrap();
    }
    fn measurements(name: &str, host: &RemoteHost, client: &RemoteClient) {
        let _ = host;
        client.request(&json!("warmup")).unwrap();
        let mut rtt = Vec::new();
        for _ in 0..32 {
            let t = std::time::Instant::now();
            let (_, route) = client.request_observed(&json!("ping")).unwrap();
            let expected = if name == "direct_loopback" {
                Route::Loopback
            } else {
                Route::Relay
            };
            assert_eq!(route.opened, expected);
            assert_eq!(route.received, expected);
            rtt.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        rtt.sort_by(f64::total_cmp);
        let body = Value::String("x".repeat(1024 * 1024));
        let bytes = encode(&body).unwrap().len();
        let start = std::time::Instant::now();
        for _ in 0..8 {
            assert_eq!(client.request(&body).unwrap(), body);
        }
        let secs = start.elapsed().as_secs_f64();
        println!(
            "{name}: small_json_rtt_p50_ms={:.3} p95_ms={:.3} bidirectional_payload_mib_s={:.3} operations=8 payload_bytes={} elapsed_s={:.3}",
            rtt[16],
            rtt[30],
            bytes as f64 * 16.0 / (1024.0 * 1024.0) / secs,
            bytes,
            secs
        );
    }
    #[test]
    #[ignore = "explicit isolated benchmark; binds only loopback, no public relays"]
    fn benchmark_direct_and_local_relay() {
        let host = RemoteHost::start_with_config(&key(), |v| v, direct(None)).unwrap();
        let addr = host
            .direct_addresses()
            .into_iter()
            .find(|a| a.is_ipv4())
            .unwrap();
        let client = RemoteClient::new(&key(), direct(Some(addr))).unwrap();
        measurements("direct_loopback", &host, &client);
        host.close().unwrap();
        client.close().unwrap();

        let server = blocking(async {
            let mut config = iroh_relay::server::ServerConfig::default();
            config.relay = Some(iroh_relay::server::RelayConfig::new((
                Ipv4Addr::LOCALHOST,
                0,
            )));
            iroh_relay::server::Server::spawn(config)
                .await
                .map_err(|_| "local relay spawn".into())
        })
        .unwrap();
        let config = RemoteConfig::LocalRelayOnly {
            url: format!("http://{}", server.http_addr().unwrap()),
        };
        let host = RemoteHost::start_with_config(&key(), |v| v, config.clone()).unwrap();
        let client = RemoteClient::new(&key(), config).unwrap();
        assert!(host.direct_addresses().is_empty());
        blocking(async {
            tokio::time::timeout(Duration::from_secs(5), host.0.live().endpoint.online())
                .await
                .map_err(|_| "host not online")?;
            tokio::time::timeout(Duration::from_secs(5), client.endpoint.online())
                .await
                .map_err(|_| "client not online")?;
            Ok(())
        })
        .unwrap();
        measurements("local_relay_only", &host, &client);
        host.close().unwrap();
        client.close().unwrap();
        blocking(async {
            server
                .shutdown()
                .await
                .map_err(|_| "local relay shutdown".into())
        })
        .unwrap();
    }
}
