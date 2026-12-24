//! Explicit, verified package downloads for the Rust engine. Never installs or replaces a live app.
//! A generic Cockdex asset is eligible only when its release has a matching engine="rust" manifest.
use dioxus::prelude::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    cmp::Ordering,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, String>;
const REPO: &str = "https://github.com/riseongamestudio/Cockdex";
const API: &str = "https://api.github.com/repos/riseongamestudio/Cockdex/releases?per_page=100";
const MANIFEST: &str = "Cockdex-update.json";
const MAX_PACKAGE: u64 = 512 * 1024 * 1024;
const CHECK_BUDGET: Duration = Duration::from_secs(45);
const POLL_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Clone)]
pub struct CheckState {
    pub busy: bool,
    pub available: Option<Update>,
    pub verified: Option<VerifiedPackage>,
    pub message: String,
    last_attempt: Option<Instant>,
    retry_at: Option<Instant>,
    reschedule: std::sync::Arc<tokio::sync::Notify>,
}
impl Default for CheckState {
    fn default() -> Self {
        Self {
            busy: false,
            available: None,
            verified: None,
            message: "Tự kiểm tra cập nhật sau khi khởi động và mỗi 6 giờ.".into(),
            last_attempt: None,
            retry_at: None,
            reschedule: Default::default(),
        }
    }
}
impl CheckState {
    pub fn cooling_down(&self) -> bool {
        self.retry_at.is_some_and(|at| at > Instant::now())
    }
    fn due(&self, now: Instant) -> bool {
        !self.busy && self.next_check().is_none_or(|at| now >= at)
    }
    fn next_check(&self) -> Option<Instant> {
        self.retry_at
            .or_else(|| self.last_attempt.map(|at| at + POLL_INTERVAL))
    }
}
/// Root-owned state survives closing Settings. Sandbox/SSR never performs network I/O.
pub fn use_background_updates() -> Signal<CheckState> {
    let state = use_context_provider(|| Signal::new(CheckState::default()));
    use_future(move || async move {
        if crate::preferences::sandbox() {
            return;
        }
        tokio::time::sleep(Duration::from_secs(15)).await;
        loop {
            let due = state.peek().due(Instant::now());
            if due {
                refresh(state).await;
            }
            let delay = state.peek().next_check().map_or(POLL_INTERVAL, |at| {
                at.saturating_duration_since(Instant::now())
            });
            // A manual check can change the deadline during a six-hour sleep.
            let wake = state.peek().reschedule.clone();
            let _ = tokio::time::timeout(delay.max(Duration::from_secs(1)), wake.notified()).await;
        }
    });
    state
}
/// Manual and scheduled checks share a single flight; package staging remains explicit.
pub async fn refresh(mut state: Signal<CheckState>) {
    if state.peek().busy || state.peek().cooling_down() {
        return;
    }
    state.write().busy = true;
    state.write().last_attempt = Some(Instant::now());
    state.write().message = "Đang kiểm tra cập nhật…".into();
    let result = tokio::task::spawn_blocking(|| {
        let mut retry_at = None;
        let status = check_with_deadline(env!("CARGO_PKG_VERSION"), &mut retry_at);
        (status, retry_at)
    })
    .await;
    let mut next = state.write();
    next.retry_at = None;
    match result {
        Ok((Ok(status), _)) => {
            // A release can be republished under the same tag with different bytes.
            if next.available.as_ref().map(|u| &u.proof)
                != status.available.as_ref().map(|u| &u.proof)
            {
                next.verified = None;
            }
            next.available = status.available;
            next.message = status.message;
        }
        Ok((Err(reason), Some(at))) => {
            next.retry_at = Some(at);
            next.message = reason;
        }
        Ok((Err(reason), None)) => {
            next.message =
                format!("Chưa kiểm tra được cập nhật: {reason}. Có thể thử lại thủ công.")
        }
        Err(_) => next.message = "Chưa kiểm tra được cập nhật. Có thể thử lại thủ công.".into(),
    }
    next.busy = false;
    next.reschedule.notify_one();
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub current: String,
    pub available: Option<Update>,
    pub message: String,
}
#[derive(Debug, Clone, Serialize)]
pub struct Update {
    pub version: String,
    pub tag: String,
    pub target: String,
    pub asset_name: String,
    pub download_url: String,
    pub release_url: String,
    pub sha256: String,
    pub size: u64,
    #[serde(skip)]
    proof: String,
}
/// Created only by stage(); opening always rechecks the exact bytes and path.
#[derive(Debug, Clone)]
pub struct VerifiedPackage {
    path: PathBuf,
    directory: PathBuf,
    sha256: String,
    size: u64,
}
impl VerifiedPackage {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
    digest: Option<String>,
}
#[derive(Deserialize)]
struct Manifest {
    schema: u32,
    engine: String,
    version: String,
    tag: String,
    packages: Vec<Package>,
}
#[derive(Deserialize)]
struct Package {
    target: String,
    name: String,
    sha256: String,
    size: u64,
}

pub fn current_target() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some("windows-x64"),
        ("macos", "aarch64") => Some("macos-arm64"),
        ("macos", "x86_64") => Some("macos-x64"),
        _ => None,
    }
}
fn asset_name(target: &str) -> Option<&'static str> {
    match target {
        "windows-x64" => Some("Cockdex-windows-x64.zip"),
        "macos-arm64" => Some("Cockdex-macos-arm64.zip"),
        "macos-x64" => Some("Cockdex-macos-x64.zip"),
        _ => None,
    }
}

/// Read-only network check; call on a background thread after explicit user action or bounded polling.
pub fn check(current: &str) -> Result<Status> {
    check_with_deadline(current, &mut None)
}
fn check_with_deadline(current: &str, retry_at: &mut Option<Instant>) -> Result<Status> {
    let version = Version::parse(current).ok_or("Phiên bản hiện tại không hợp lệ")?;
    let target = current_target().ok_or("Nền tảng này chưa có gói cập nhật")?;
    let deadline = Instant::now() + CHECK_BUDGET;
    let mut releases: Vec<Release> =
        serde_json::from_slice(&fetch(API, 4 * 1024 * 1024, deadline, retry_at)?)
            .map_err(|_| "Phản hồi GitHub không hợp lệ")?;
    // The shipped APK, PE and plist have numeric versions even for GitHub
    // prereleases. Unknown builds stay on the stable channel.
    let preview = !version.pre.is_empty()
        || releases
            .iter()
            .any(|r| !r.draft && r.prerelease && r.tag_name.strip_prefix('v') == Some(current));
    releases.sort_by(|a, b| {
        b.tag_name
            .strip_prefix('v')
            .and_then(Version::parse)
            .cmp(&a.tag_name.strip_prefix('v').and_then(Version::parse))
    });
    let mut available: Option<Update> = None;
    let mut manifests = 0;
    for release in releases {
        if release.draft || release.prerelease && !preview {
            continue;
        }
        let Some(next) = release.tag_name.strip_prefix('v').and_then(Version::parse) else {
            continue;
        };
        if next <= version || (!preview && !next.pre.is_empty()) {
            continue;
        }
        if !release
            .assets
            .iter()
            .any(|a| Some(a.name.as_str()) == asset_name(target))
        {
            continue;
        }
        let Some(manifest) = release.assets.iter().find(|a| a.name == MANIFEST) else {
            continue;
        };
        if manifests == 8 {
            return Err("Chưa kiểm tra hết danh sách gói tương thích".into());
        }
        manifests += 1;
        validate_asset(&release.tag_name, manifest, 128 * 1024)?;
        let bytes = fetch(
            &manifest.browser_download_url,
            128 * 1024,
            deadline,
            &mut None,
        )?;
        verify_bytes(&bytes, manifest.size, &asset_digest(manifest)?)?;
        if let Some(candidate) = select(&release, &bytes, target)? {
            if available
                .as_ref()
                .is_none_or(|a| Version::parse(&candidate.version) > Version::parse(&a.version))
            {
                available = Some(candidate)
            }
            // Descending semantic versions: the first eligible Rust package is the newest.
            break;
        }
    }
    let channel = if preview {
        "thử nghiệm"
    } else {
        "ổn định"
    };
    let message = if available.is_some() {
        format!("Có bản Cockdex mới · Kênh {channel}")
    } else {
        format!("Chưa có bản mới cho nền tảng này · Kênh {channel}")
    };
    Ok(Status {
        current: current.into(),
        available,
        message,
    })
}
fn select(release: &Release, bytes: &[u8], target: &str) -> Result<Option<Update>> {
    let raw: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|_| "Manifest cập nhật không hợp lệ")?;
    // Old Python releases, including similarly named ZIP files, are never offered by this updater.
    if raw["engine"] != "rust" {
        return Ok(None);
    }
    let m: Manifest =
        serde_json::from_value(raw).map_err(|_| "Manifest Cockdex thiếu thông tin")?;
    if m.schema != 1
        || m.engine != "rust"
        || m.tag != release.tag_name
        || m.tag != format!("v{}", m.version)
        || Version::parse(&m.version).is_none()
    {
        return Err("Manifest không khớp phiên bản phát hành".into());
    }
    let expected = asset_name(target).ok_or("Nền tảng gói cập nhật không hợp lệ")?;
    let mut candidates = m.packages.iter().filter(|p| p.target == target);
    let Some(p) = candidates.next() else {
        return Ok(None);
    };
    if candidates.next().is_some() || p.name != expected || !valid_digest(&p.sha256) {
        return Err("Manifest có gói cập nhật không hợp lệ".into());
    }
    let mut assets = release.assets.iter().filter(|a| a.name == p.name);
    let a = assets
        .next()
        .ok_or("Gói cập nhật chưa được tải lên bản phát hành")?;
    if assets.next().is_some() {
        return Err("Bản phát hành có gói trùng tên".into());
    }
    validate_asset(&m.tag, a, MAX_PACKAGE)?;
    if a.size != p.size || !asset_digest(a)?.eq_ignore_ascii_case(&p.sha256) {
        return Err("Checksum hoặc kích thước trong manifest không khớp GitHub".into());
    }
    let mut update = Update {
        version: m.version,
        tag: m.tag.clone(),
        target: target.into(),
        asset_name: p.name.clone(),
        download_url: a.browser_download_url.clone(),
        release_url: format!("{REPO}/releases/tag/{}", m.tag),
        sha256: p.sha256.to_ascii_lowercase(),
        size: p.size,
        proof: String::new(),
    };
    update.proof = descriptor(&update);
    Ok(Some(update))
}
// Only checked Rust manifests can construct an update. Public display fields cannot be edited into
// a different package between check and stage, and deserialized/UI-supplied descriptors are rejected.
fn descriptor(u: &Update) -> String {
    let value = serde_json::json!([
        u.version,
        u.tag,
        u.target,
        u.asset_name,
        u.download_url,
        u.release_url,
        u.sha256,
        u.size
    ]);
    format!("{:x}", Sha256::digest(value.to_string().as_bytes()))
}
fn valid_digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}
fn valid_tag(tag: &str) -> bool {
    tag.starts_with('v')
        && tag.len() < 128
        && tag
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".-+".contains(&c))
}
fn asset_digest(a: &Asset) -> Result<String> {
    let digest = a
        .digest
        .as_deref()
        .and_then(|s| s.strip_prefix("sha256:"))
        .filter(|s| valid_digest(s))
        .ok_or("GitHub chưa cung cấp SHA-256 cho gói cập nhật")?;
    Ok(digest.to_ascii_lowercase())
}
fn validate_asset(tag: &str, a: &Asset, max: u64) -> Result<()> {
    if !valid_tag(tag)
        || a.size == 0
        || a.size > max
        || a.name.is_empty()
        || a.name
            .bytes()
            .any(|c| !(c.is_ascii_alphanumeric() || b".-_".contains(&c)))
        || a.browser_download_url != format!("{REPO}/releases/download/{tag}/{}", a.name)
    {
        return Err("Nguồn tải cập nhật không hợp lệ".into());
    }
    asset_digest(a)?;
    Ok(())
}
fn verify_bytes(bytes: &[u8], size: u64, expected: &str) -> Result<()> {
    if bytes.len() as u64 != size
        || !valid_digest(expected)
        || format!("{:x}", Sha256::digest(bytes)) != expected.to_ascii_lowercase()
    {
        return Err("Checksum tải về không khớp. Chưa mở gói cập nhật.".into());
    }
    Ok(())
}
fn verify_file(path: &Path, size: u64, expected: &str) -> Result<()> {
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file()
        || file.metadata().map_err(|e| e.to_string())?.len() != size
        || !valid_digest(expected)
    {
        return Err("Kích thước gói cập nhật không khớp".into());
    }
    let mut hash = Sha256::new();
    let mut buf = [0; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n])
    }
    if format!("{:x}", hash.finalize()) != expected.to_ascii_lowercase() {
        return Err("Checksum tải về không khớp. Chưa mở gói cập nhật.".into());
    }
    Ok(())
}

/// Downloads to a new application-owned staging directory. No execution, extraction, or installation.
pub fn stage(update: &Update, state_dir: &Path) -> Result<VerifiedPackage> {
    if update.proof != descriptor(update) {
        return Err("Thông tin gói cập nhật đã thay đổi; hãy kiểm tra lại".into());
    }
    if current_target() != Some(update.target.as_str())
        || asset_name(&update.target) != Some(update.asset_name.as_str())
        || update.tag != format!("v{}", update.version)
        || Version::parse(&update.version).is_none()
    {
        return Err("Gói cập nhật không khớp nền tảng hoặc phiên bản".into());
    }
    validate_asset(
        &update.tag,
        &Asset {
            name: update.asset_name.clone(),
            browser_download_url: update.download_url.clone(),
            size: update.size,
            digest: Some(format!("sha256:{}", update.sha256)),
        },
        MAX_PACKAGE,
    )?;
    let directory = state_dir
        .join("updates")
        .join(uuid::Uuid::new_v4().to_string());
    fs::create_dir_all(directory.parent().ok_or("Thiếu thư mục staging")?)
        .map_err(|e| e.to_string())?;
    fs::create_dir(&directory).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))
            .map_err(|e| e.to_string())?;
    }
    let part = directory.join("package.part");
    let final_path = directory.join(&update.asset_name);
    let result = (|| {
        let mut c = curl(&update.download_url, update.size, 180);
        c.arg("--output").arg(&part).stdout(Stdio::null());
        run(&mut c, Duration::from_secs(185))?;
        verify_file(&part, update.size, &update.sha256)?;
        fs::rename(&part, &final_path).map_err(|e| e.to_string())?;
        let directory = directory.canonicalize().map_err(|e| e.to_string())?;
        let path = final_path.canonicalize().map_err(|e| e.to_string())?;
        Ok(VerifiedPackage {
            path,
            directory,
            sha256: update.sha256.clone(),
            size: update.size,
        })
    })();
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}
/// Only invoke from an explicit user click. Opens the verified ZIP in the system archive UI.
pub fn open_verified(package: &VerifiedPackage) -> Result<()> {
    let actual = package.path.canonicalize().map_err(|e| e.to_string())?;
    if actual != package.path
        || actual.parent() != Some(package.directory.as_path())
        || actual.extension().and_then(|s| s.to_str()) != Some("zip")
    {
        return Err("Đường dẫn gói cập nhật đã thay đổi".into());
    }
    verify_file(&actual, package.size, &package.sha256)?;
    #[cfg(windows)]
    {
        let mut c = Command::new(
            std::env::var_os("SystemRoot")
                .map(PathBuf::from)
                .ok_or("Thiếu thư mục Windows")?
                .join("explorer.exe"),
        );
        c.arg(actual);
        hide(&mut c);
        c.spawn().map_err(|e| e.to_string())?;
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("/usr/bin/open")
            .arg(actual)
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Err("Chưa hỗ trợ mở gói trên nền tảng này".into())
    }
}
fn curl(url: &str, max: u64, seconds: u64) -> Command {
    #[cfg(windows)]
    let binary =
        PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()))
            .join("System32/curl.exe");
    #[cfg(not(windows))]
    let binary = "/usr/bin/curl";
    let mut c = Command::new(binary);
    c.args([
        "--disable", // Ignore user curlrc options on scheduled background requests.
        "--fail",
        "--silent",
        "--show-error",
        "--location",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--tlsv1.2",
        "--max-redirs",
        "3",
        "--connect-timeout",
        "10",
        "--user-agent",
        "Cockdex-Rust-Updater",
        "--header",
        "Accept: application/vnd.github+json",
        "--max-time",
        &seconds.to_string(),
        "--max-filesize",
        &max.to_string(),
        "--url",
        url,
    ]);
    hide(&mut c);
    c
}
fn hide(c: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x08000000);
    }
    c.stdin(Stdio::null()).stderr(Stdio::null());
}
fn run(c: &mut Command, timeout: Duration) -> Result<()> {
    let mut child = c
        .spawn()
        .map_err(|_| "Không khởi chạy được trình tải HTTPS")?;
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(s)) => {
                return if s.success() {
                    Ok(())
                } else {
                    Err("Không tải được cập nhật từ GitHub".into())
                };
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(30)),
            _ => {
                let _ = child.kill();
                let _ = child.try_wait();
                return Err("Tải cập nhật quá hạn".into());
            }
        }
    }
}
fn quota_delay(response: &[u8], now: i64) -> Option<Duration> {
    let mut fields = std::str::from_utf8(response).ok()?.trim().split('|');
    if !matches!(fields.next()?, "403" | "429") || fields.next()? != "0" {
        return None;
    }
    let seconds = fields.next()?.parse::<i64>().ok()?.checked_sub(now)?;
    if fields.next().is_some() || !(-60..=21600).contains(&seconds) {
        return None;
    }
    Some(Duration::from_secs(seconds.max(0) as u64 + 5))
}
fn fetch(
    url: &str,
    max: usize,
    check_deadline: Instant,
    retry_at: &mut Option<Instant>,
) -> Result<Vec<u8>> {
    let remaining = check_deadline.saturating_duration_since(Instant::now());
    if remaining < Duration::from_secs(1) {
        return Err("Kiểm tra cập nhật quá hạn".into());
    }
    let seconds = remaining.as_secs().min(25);
    let mut c = curl(url, max as u64, seconds);
    if url == API {
        // --fail suppresses the error body. Successful JSON remains byte-exact.
        c.args([
            "--write-out",
            "%{onerror}%{http_code}|%header{x-ratelimit-remaining}|%header{x-ratelimit-reset}",
        ]);
    }
    c.stdout(Stdio::piped());
    let mut child = c
        .spawn()
        .map_err(|_| "Không khởi chạy được trình tải HTTPS")?;
    let stdout = child.stdout.take().ok_or("Không đọc được phản hồi HTTPS")?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let result = stdout
            .take(max as u64 + 1)
            .read_to_end(&mut bytes)
            .map(|_| bytes);
        let _ = tx.send(result);
    });
    let deadline = check_deadline.min(Instant::now() + Duration::from_secs(seconds + 1));
    loop {
        match child.try_wait() {
            Ok(Some(s)) => {
                if !s.success() {
                    if url == API
                        && s.code() == Some(22)
                        && let Ok(Ok(bytes)) = rx.recv_timeout(Duration::from_secs(1))
                        && let Some(delay) = quota_delay(&bytes, chrono::Utc::now().timestamp())
                    {
                        *retry_at = Some(Instant::now() + delay);
                        let local = chrono::Local::now() + delay;
                        return Err(format!(
                            "GitHub đã hết hạn mức kiểm tra cập nhật. Tự thử lại lúc {}.",
                            local.format("%H:%M:%S")
                        ));
                    }
                    return Err("Không đọc được thông tin cập nhật từ GitHub".into());
                }
                let bytes = rx
                    .recv_timeout(Duration::from_secs(1))
                    .map_err(|_| "Phản hồi GitHub quá hạn")?
                    .map_err(|_| "Không đọc được phản hồi GitHub")?;
                if bytes.len() > max {
                    return Err("Phản hồi GitHub vượt giới hạn".into());
                }
                return Ok(bytes);
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(30)),
            _ => {
                let _ = child.kill();
                let _ = child.try_wait();
                return Err("Kiểm tra cập nhật quá hạn".into());
            }
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Version {
    numbers: [u64; 3],
    pre: Vec<String>,
}
impl Version {
    fn parse(s: &str) -> Option<Self> {
        if let Some((_, build)) = s.split_once('+') {
            if build.is_empty()
                || build.split('.').any(|p| {
                    p.is_empty() || !p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                })
            {
                return None;
            }
        }
        let core = s.split_once('+').map_or(s, |p| p.0);
        if core.ends_with('-') {
            return None;
        }
        let (base, pre) = core.split_once('-').map_or((core, ""), |p| p);
        let parts = base.split('.').collect::<Vec<_>>();
        if parts.len() != 3 {
            return None;
        }
        let mut numbers = [0; 3];
        for (i, p) in parts.into_iter().enumerate() {
            if p.is_empty()
                || p.len() > 1 && p.starts_with('0')
                || !p.bytes().all(|b| b.is_ascii_digit())
            {
                return None;
            }
            numbers[i] = p.parse().ok()?
        }
        let pre: Vec<String> = if pre.is_empty() {
            Vec::new()
        } else {
            pre.split('.').map(str::to_owned).collect()
        };
        if pre.iter().any(|p| {
            p.is_empty()
                || !p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                || p.bytes().all(|b| b.is_ascii_digit()) && p.len() > 1 && p.starts_with('0')
        }) {
            return None;
        }
        Some(Self { numbers, pre })
    }
}
impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        let n = self.numbers.cmp(&other.numbers);
        if n != Ordering::Equal {
            return n;
        }
        if self.pre.is_empty() != other.pre.is_empty() {
            return if self.pre.is_empty() {
                Ordering::Greater
            } else {
                Ordering::Less
            };
        }
        for (a, b) in self.pre.iter().zip(&other.pre) {
            let order = match (
                a.bytes().all(|b| b.is_ascii_digit()),
                b.bytes().all(|b| b.is_ascii_digit()),
            ) {
                (true, true) => a.len().cmp(&b.len()).then_with(|| a.cmp(b)),
                (true, false) => Ordering::Less,
                (false, true) => Ordering::Greater,
                _ => a.cmp(b),
            };
            if order != Ordering::Equal {
                return order;
            }
        }
        self.pre.len().cmp(&other.pre.len())
    }
}
impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scheduled_check_respects_shared_manual_attempt_and_interval() {
        let now = Instant::now();
        let mut state = CheckState::default();
        assert!(state.due(now));
        state.last_attempt = Some(now);
        assert!(!state.due(now + Duration::from_secs(15)));
        assert!(!state.due(now + POLL_INTERVAL - Duration::from_secs(1)));
        assert!(state.due(now + POLL_INTERVAL));
        assert_eq!(
            quota_delay(b"403|0|1200", 1000),
            Some(Duration::from_secs(205))
        );
        assert_eq!(quota_delay(b"403|1|1200", 1000), None);
        state.retry_at = Some(now + Duration::from_secs(205));
        assert!(!state.due(now + Duration::from_secs(204)));
        assert!(state.due(now + Duration::from_secs(205)));
        state.busy = true;
        assert!(!state.due(now + POLL_INTERVAL));
    }
    #[test]
    fn expired_check_budget_never_starts_a_request() {
        let result = fetch("not-a-network-url", 128, Instant::now(), &mut None);
        assert_eq!(result.unwrap_err(), "Kiểm tra cập nhật quá hạn");
    }
    #[test]
    fn old_python_asset_is_never_eligible() {
        let r = Release {
            tag_name: "v0.1.44".into(),
            draft: false,
            prerelease: false,
            assets: vec![],
        };
        assert!(
            select(
                &r,
                br#"{"schema":1,"engine":"python","version":"0.1.44"}"#,
                "windows-x64"
            )
            .unwrap()
            .is_none()
        );
        let bad =
            br#"{"schema":1,"engine":"rust","version":"0.1.45","tag":"v0.1.45","packages":[]}"#;
        assert!(select(&r, bad, "windows-x64").is_err())
    }
    #[test]
    fn wrong_checksum_fails_closed() {
        let bytes = b"fixture";
        assert!(verify_bytes(bytes, bytes.len() as u64, &"0".repeat(64)).is_err());
        let correct = format!("{:x}", Sha256::digest(bytes));
        assert!(verify_bytes(bytes, bytes.len() as u64, &correct).is_ok());
        assert!(verify_bytes(bytes, 99, &correct).is_err())
    }
}
