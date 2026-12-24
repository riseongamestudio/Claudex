//! Native desktop integration. No network, settings migration, permission prompts, or event replay.
//! Call `Notifier::notify` and `apply_startup` on a background worker, never the UI thread.
//! The notification ledger reserves an event before OS submission; uncertain events are not retried.
use base64::{Engine as _, engine::general_purpose::STANDARD};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, String>;
const APP_ID: &str = "com.riseon.cockdex.rust";
const RUN_NAME: &str = "Cockdex Rust";
const PLIST_MARKER: &str = "<!-- Cockdex Rust managed login item v1 -->";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationKind {
    Question,
    Completed,
}
impl NotificationKind {
    fn key(self) -> &'static str {
        match self {
            Self::Question => "question",
            Self::Completed => "completed",
        }
    }
    fn windows_sound(self) -> &'static str {
        match self {
            Self::Question => "ms-winsoundevent:Notification.IM",
            Self::Completed => "ms-winsoundevent:Notification.Mail",
        }
    }
    fn mac_sound(self) -> &'static str {
        match self {
            Self::Question => "Glass",
            Self::Completed => "Pop",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub struct NotificationPreferences {
    pub enabled: bool,
    pub questions: bool,
    pub completions: bool,
    /// Silence only the audio; a permitted notification remains visible.
    pub muted: bool,
}
impl Default for NotificationPreferences {
    fn default() -> Self {
        Self {
            enabled: true,
            questions: true,
            completions: true,
            muted: false,
        }
    }
}
impl NotificationPreferences {
    fn allows(self, kind: NotificationKind) -> bool {
        self.enabled
            && match kind {
                NotificationKind::Question => self.questions,
                NotificationKind::Completed => self.completions,
            }
    }
}

#[derive(Debug, Clone)]
pub struct Notice {
    /// Stable source event identity, e.g. request UUID or completed turn UUID. Never generate on polling.
    pub id: String,
    pub thread: String,
    pub title: String,
    pub body: String,
    pub kind: NotificationKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Delivery {
    Submitted,
    Suppressed,
    Duplicate {
        previous: String,
    },
    /// The OS might have received it. Keep the same event ID; do not resend through another route.
    Uncertain {
        reason: String,
    },
    /// Process creation failed before dispatch. Retained for audit, still never automatically retried.
    Failed {
        reason: String,
    },
}

pub struct Notifier {
    ledger: Mutex<Connection>,
    executable: PathBuf,
}
impl Notifier {
    /// Only writes within the explicit application state directory. Does not register or show anything.
    pub fn open(state_dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(state_dir).map_err(|e| e.to_string())?;
        let db = Connection::open(state_dir.join("native-notifications.sqlite"))
            .map_err(|e| e.to_string())?;
        db.busy_timeout(Duration::from_secs(3))
            .map_err(|e| e.to_string())?;
        db.execute_batch("PRAGMA synchronous=FULL; CREATE TABLE IF NOT EXISTS notices(thread TEXT NOT NULL,kind TEXT NOT NULL,id TEXT NOT NULL,state TEXT NOT NULL,created INTEGER NOT NULL DEFAULT(unixepoch()),PRIMARY KEY(thread,kind,id));").map_err(|e|e.to_string())?;
        Ok(Self {
            ledger: Mutex::new(db),
            executable: std::env::current_exe().map_err(|e| e.to_string())?,
        })
    }
    pub fn notify(
        &self,
        notice: &Notice,
        preferences: &NotificationPreferences,
    ) -> Result<Delivery> {
        self.notify_with(notice, preferences, |n, p| {
            native_notification(n, p, &self.executable)
        })
    }
    fn notify_with(
        &self,
        notice: &Notice,
        preferences: &NotificationPreferences,
        submit: impl FnOnce(&Notice, &NotificationPreferences) -> Submission,
    ) -> Result<Delivery> {
        validate_notice(notice)?;
        let db = self
            .ledger
            .lock()
            .map_err(|_| "Sổ thông báo đang bận".to_string())?;
        let state = if preferences.allows(notice.kind) {
            "reserved"
        } else {
            "suppressed"
        };
        let inserted = db
            .execute(
                "INSERT OR IGNORE INTO notices(thread,kind,id,state) VALUES(?,?,?,?)",
                params![notice.thread, notice.kind.key(), notice.id, state],
            )
            .map_err(|e| e.to_string())?;
        if inserted == 0 {
            let previous = db
                .query_row(
                    "SELECT state FROM notices WHERE thread=? AND kind=? AND id=?",
                    params![notice.thread, notice.kind.key(), notice.id],
                    |r| r.get(0),
                )
                .map_err(|e| e.to_string())?;
            return Ok(Delivery::Duplicate { previous });
        }
        if state == "suppressed" {
            return Ok(Delivery::Suppressed);
        }
        // A crash from here leaves reserved. Reservation is durable before submitting to the OS.
        let result = match submit(notice, preferences) {
            Submission::Submitted => Delivery::Submitted,
            Submission::NotStarted(reason) => Delivery::Failed { reason },
            Submission::Uncertain(reason) => Delivery::Uncertain { reason },
        };
        let final_state = match result {
            Delivery::Submitted => "submitted",
            Delivery::Failed { .. } => "failed",
            _ => "uncertain",
        };
        db.execute(
            "UPDATE notices SET state=? WHERE thread=? AND kind=? AND id=?",
            params![final_state, notice.thread, notice.kind.key(), notice.id],
        )
        .map_err(|e| e.to_string())?;
        Ok(result)
    }
    /// Read-only audit. A reserved/uncertain receipt never authorizes another send.
    pub fn receipt(
        &self,
        thread: &str,
        kind: NotificationKind,
        id: &str,
    ) -> Result<Option<String>> {
        self.ledger
            .lock()
            .map_err(|_| "Sổ thông báo đang bận".to_string())?
            .query_row(
                "SELECT state FROM notices WHERE thread=? AND kind=? AND id=?",
                params![thread, kind.key(), id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())
    }
}
fn validate_notice(n: &Notice) -> Result<()> {
    if n.id.is_empty()
        || n.thread.is_empty()
        || n.id.len() > 512
        || n.thread.len() > 512
        || n.id.chars().any(char::is_control)
        || n.thread.chars().any(char::is_control)
    {
        return Err("Thiếu định danh sự kiện thông báo hợp lệ".into());
    }
    if n.title.chars().count() > 200
        || n.body.chars().count() > 1800
        || n.title.contains('\0')
        || n.body.contains('\0')
    {
        return Err("Nội dung thông báo quá dài hoặc không hợp lệ".into());
    }
    Ok(())
}

enum Submission {
    Submitted,
    NotStarted(String),
    Uncertain(String),
}
fn native_notification(n: &Notice, p: &NotificationPreferences, exe: &Path) -> Submission {
    #[cfg(windows)]
    {
        let Some(exe) = exe.to_str() else {
            return Submission::NotStarted("Đường dẫn ứng dụng không hợp lệ".into());
        };
        let payload = serde_json::json!({"app":APP_ID,"exe":exe,"thread":n.thread,"title":n.title,"body":n.body,"tag":notice_tag(n),"audio":if p.muted{""}else{n.kind.windows_sound()}});
        return hidden_powershell(&format!(
            "$p=[Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{}'))|ConvertFrom-Json;{}",
            STANDARD.encode(payload.to_string()),
            WINDOWS_NOTIFY
        ));
    }
    #[cfg(target_os = "macos")]
    {
        let _ = exe;
        let mut script = format!(
            "display notification {} with title {}",
            apple_string(&n.body),
            apple_string(&n.title)
        );
        if !p.muted {
            script.push_str(&format!(" sound name {}", apple_string(n.kind.mac_sound())))
        }
        return execute(Command::new("/usr/bin/osascript").arg("-e").arg(script));
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (n, p, exe);
        Submission::NotStarted("Thông báo hệ thống chưa hỗ trợ trên nền tảng này".into())
    }
}

// Payload is passed as base64 data; neither titles nor paths are interpolated as PowerShell code.
// Separate OS sound events preserve the user's Windows volume/sound/Focus Assist configuration.
const WINDOWS_NOTIFY: &str = r#"
$ErrorActionPreference='Stop'
Add-Type -TypeDefinition @'
using System;using System.Runtime.InteropServices;
[StructLayout(LayoutKind.Sequential)]public struct CockdexKey{public Guid fmtid;public uint pid;}
[StructLayout(LayoutKind.Explicit,Size=24)]public struct CockdexValue{[FieldOffset(0)]public ushort vt;[FieldOffset(8)]public IntPtr pointer;}
[ComImport,Guid("886d8eeb-8cf2-4446-8d02-cdba1dbdcf99"),InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]public interface CockdexStore{
 uint GetCount();CockdexKey GetAt(uint i);void GetValue(ref CockdexKey k,out CockdexValue v);void SetValue(ref CockdexKey k,ref CockdexValue v);void Commit();}
public static class CockdexIdentity{
 [DllImport("shell32.dll",CharSet=CharSet.Unicode,PreserveSig=false)]static extern void SHGetPropertyStoreFromParsingName(string path,IntPtr bind,uint flags,ref Guid iid,out CockdexStore store);
 public static void Set(string path,string id){Guid iid=typeof(CockdexStore).GUID;CockdexStore s;SHGetPropertyStoreFromParsingName(path,IntPtr.Zero,2,ref iid,out s);IntPtr text=Marshal.StringToCoTaskMemUni(id);try{var k=new CockdexKey{fmtid=new Guid("9f4c2855-9f79-4b39-a8d0-e1d42de1d5f3"),pid=5};var v=new CockdexValue{vt=31,pointer=text};s.SetValue(ref k,ref v);s.Commit();}finally{Marshal.FreeCoTaskMem(text);Marshal.ReleaseComObject(s);}}
}
'@
$link=Join-Path ([Environment]::GetFolderPath('Programs')) 'Cockdex Rust.lnk'
$shell=New-Object -ComObject WScript.Shell
$shortcut=$shell.CreateShortcut($link)
$shortcut.TargetPath=[string]$p.exe
$shortcut.Arguments=''
# Protocol activation carries the target of each individual toast.
$key=[Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Software\Classes\cockdex-rust')
try {
  $key.SetValue('','URL:Cockdex Rust')
  $key.SetValue('URL Protocol','')
  $command=$key.CreateSubKey('shell\open\command')
  try { $command.SetValue('',('"'+[string]$p.exe+'" --notice-uri "%1"')) } finally { $command.Dispose() }
} finally { $key.Dispose() }
$shortcut.WorkingDirectory=[IO.Path]::GetDirectoryName([string]$p.exe)
$shortcut.Description='Cockdex'
$shortcut.Save()
[CockdexIdentity]::Set($link,[string]$p.app)
[Windows.UI.Notifications.ToastNotificationManager,Windows.UI.Notifications,ContentType=WindowsRuntime]>$null
[Windows.Data.Xml.Dom.XmlDocument,Windows.Data.Xml.Dom.XmlDocument,ContentType=WindowsRuntime]>$null
$title=[Security.SecurityElement]::Escape([string]$p.title)
$body=[Security.SecurityElement]::Escape([string]$p.body)
$audio=if([string]::IsNullOrEmpty([string]$p.audio)){'<audio silent="true"/>'}else{'<audio src="'+[Security.SecurityElement]::Escape([string]$p.audio)+'"/>'}
$xml=New-Object Windows.Data.Xml.Dom.XmlDocument
$launch='cockdex-rust://thread/'+[Guid]::Parse([string]$p.thread).ToString('D')
$xml.LoadXml('<toast activationType="protocol" launch="'+$launch+'"><visual><binding template="ToastGeneric"><text>'+$title+'</text><text>'+$body+'</text></binding></visual>'+$audio+'</toast>')
$toast=[Windows.UI.Notifications.ToastNotification]::new($xml)
$toast.Tag=[string]$p.tag
$toast.Group='cockdex-rust'
[Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier([string]$p.app).Show($toast)
"#;

/// The OS registration is separate from saved app preferences. Apply only after an explicit setting
/// change, or the owner-authorized initial default. Merely reading settings never registers anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StartupSettings {
    pub enabled: bool,
    pub show_window: bool,
}
impl Default for StartupSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            show_window: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StartupRegistration {
    pub enabled: bool,
    pub show_window: bool,
    pub command_matches: bool,
    pub supported: bool,
}

/// Normal manual launches always open a window. Login starts may stay in the existing tray/menu bar.
/// The caller must actually create its tray and honor this result; this function never hides UI.
pub fn start_hidden(args: &[String], settings: &StartupSettings) -> bool {
    args.iter().any(|a| a == "--background") && !settings.show_window
}

/// Register the toast activation protocol before the first notification is emitted.
/// Toast delivery must not be the only place that creates this registration: a fresh
/// install can show a notification before the first settings/notification action.
#[cfg(windows)]
pub fn ensure_protocol_registration() -> Result<()> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = exe.to_str().ok_or("Đường dẫn ứng dụng không hợp lệ")?;
    let payload = serde_json::json!({"exe": exe});
    let script = format!(
        r#"$ErrorActionPreference='Stop';$p=[Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{}'))|ConvertFrom-Json;$k=[Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Software\Classes\cockdex-rust');try{{$k.SetValue('','URL:Cockdex Rust');$k.SetValue('URL Protocol','');$c=$k.CreateSubKey('shell\open\command');try{{$c.SetValue('',('"'+[string]$p.exe+'" --notice-uri "%1"'))}}finally{{$c.Dispose()}}}}finally{{$k.Dispose()}}"#,
        STANDARD.encode(payload.to_string())
    );
    submitted(hidden_powershell(&script))
}

#[cfg(not(windows))]
pub fn ensure_protocol_registration() -> Result<()> {
    Ok(())
}

pub fn apply_startup(settings: &StartupSettings) -> Result<()> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    #[cfg(windows)]
    {
        let command = windows_startup_command(&exe, *settings)?;
        let payload =
            serde_json::json!({"name":RUN_NAME,"enabled":settings.enabled,"command":command});
        return submitted(hidden_powershell(&format!(
            "$ErrorActionPreference='Stop';$p=[Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{}'))|ConvertFrom-Json;$key=[Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Software\\Microsoft\\Windows\\CurrentVersion\\Run');try{{if($p.enabled){{$key.SetValue([string]$p.name,[string]$p.command,[Microsoft.Win32.RegistryValueKind]::String)}}else{{$key.DeleteValue([string]$p.name,$false)}}}}finally{{$key.Dispose()}}",
            STANDARD.encode(payload.to_string())
        )));
    }
    #[cfg(target_os = "macos")]
    {
        let path = launch_agent_path()?;
        if path.exists() {
            let old = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
            if !owned_plist(&old) {
                return Err("Mục khởi động hiện tại không thuộc Cockdex Rust".into());
            }
        }
        if !settings.enabled {
            if path.exists() {
                std::fs::remove_file(path).map_err(|e| e.to_string())?
            }
            return Ok(());
        }
        let xml = mac_launch_agent(&exe, *settings)?;
        let parent = path.parent().ok_or("Thiếu thư mục LaunchAgents")?;
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let tmp = parent.join(format!(".cockdex-{}.tmp", uuid::Uuid::new_v4()));
        std::fs::write(&tmp, xml).map_err(|e| e.to_string())?;
        if let Err(e) = std::fs::rename(&tmp, &path) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.to_string());
        }
        return Ok(());
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (exe, settings);
        Err("Khởi động cùng hệ thống chưa hỗ trợ trên nền tảng này".into())
    }
}

/// Reads only; no startup migration, re-enable, daemon loading, or permission changes.
pub fn startup_registration(settings: &StartupSettings) -> Result<StartupRegistration> {
    #[cfg(windows)]
    {
        let expected = windows_startup_command(
            &std::env::current_exe().map_err(|e| e.to_string())?,
            *settings,
        )?;
        let code = format!(
            "$ErrorActionPreference='Stop';$key=[Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Software\\Microsoft\\Windows\\CurrentVersion\\Run');$value=$null;if($null -ne $key){{try{{$value=$key.GetValue('{}',$null)}}finally{{$key.Dispose()}}}};@{{value=$value}}|ConvertTo-Json -Compress",
            RUN_NAME
        );
        let output = powershell_output(&code)?;
        let value: serde_json::Value =
            serde_json::from_str(output.trim_start_matches('\u{feff}').trim())
                .map_err(|_| "Không đọc được mục khởi động")?;
        let actual = value["value"].as_str();
        let window = windows_startup_command(
            &std::env::current_exe().map_err(|e| e.to_string())?,
            StartupSettings {
                enabled: true,
                show_window: true,
            },
        )?;
        return Ok(StartupRegistration {
            enabled: actual.is_some(),
            show_window: actual == Some(window.as_str()),
            command_matches: if settings.enabled {
                actual == Some(expected.as_str())
            } else {
                actual.is_none()
            },
            supported: true,
        });
    }
    #[cfg(target_os = "macos")]
    {
        let path = launch_agent_path()?;
        if !path.exists() {
            return Ok(StartupRegistration {
                enabled: false,
                show_window: settings.show_window,
                command_matches: !settings.enabled,
                supported: true,
            });
        }
        let actual = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let expected = mac_launch_agent(
            &std::env::current_exe().map_err(|e| e.to_string())?,
            *settings,
        )?;
        return Ok(StartupRegistration {
            enabled: owned_plist(&actual),
            show_window: !actual.contains("<string>--background</string>"),
            command_matches: actual == expected,
            supported: true,
        });
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Ok(StartupRegistration {
            enabled: false,
            show_window: settings.show_window,
            command_matches: false,
            supported: false,
        })
    }
}

fn windows_startup_command(exe: &Path, s: StartupSettings) -> Result<String> {
    let path = exe.to_str().ok_or("Đường dẫn ứng dụng không hợp lệ")?;
    if path.is_empty() || path.contains(['"', '\0', '\r', '\n']) {
        return Err("Đường dẫn khởi động không hợp lệ".into());
    }
    Ok(format!(
        "\"{}\"{}",
        path,
        if s.show_window { "" } else { " --background" }
    ))
}
fn xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}
fn mac_launch_agent(exe: &Path, s: StartupSettings) -> Result<String> {
    let path = exe.to_str().ok_or("Đường dẫn ứng dụng không hợp lệ")?;
    // Parse the target platform's path syntax, including in Windows-hosted pure-plan tests.
    if !path.starts_with('/') || path.chars().any(char::is_control) {
        return Err("Đường dẫn khởi động không hợp lệ".into());
    }
    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n{}\n<plist version=\"1.0\"><dict><key>Label</key><string>{}</string><key>ProgramArguments</key><array><string>{}</string>{}</array><key>RunAtLoad</key><true/><key>KeepAlive</key><false/></dict></plist>\n",
        PLIST_MARKER,
        APP_ID,
        xml(path),
        if s.show_window {
            ""
        } else {
            "<string>--background</string>"
        }
    ))
}
fn owned_plist(text: &str) -> bool {
    text.contains(PLIST_MARKER)
        && text.contains(&format!("<key>Label</key><string>{APP_ID}</string>"))
}
#[cfg(target_os = "macos")]
fn launch_agent_path() -> Result<PathBuf> {
    Ok(std::env::home_dir()
        .ok_or("Thiếu thư mục người dùng")?
        .join("Library/LaunchAgents")
        .join(format!("{APP_ID}.plist")))
}
fn apple_string(text: &str) -> String {
    format!(
        "\"{}\"",
        text.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace(['\r', '\n'], " ")
    )
}
// A deterministic compact presentation tag, not an authorization or deduplication primitive.
// The full source identity remains in SQLite; Windows toast tags are limited to 16 characters.
fn notice_tag(n: &Notice) -> String {
    let mut h = 0xcbf29ce484222325u64;
    for part in [
        n.thread.as_bytes(),
        n.kind.key().as_bytes(),
        n.id.as_bytes(),
    ] {
        for b in part.iter().chain(std::iter::once(&0)) {
            h = (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
        }
    }
    format!("{h:016x}")
}
fn submitted(s: Submission) -> Result<()> {
    match s {
        Submission::Submitted => Ok(()),
        Submission::NotStarted(e) | Submission::Uncertain(e) => Err(e),
    }
}

fn powershell(code: &str) -> Command {
    let encoded = STANDARD.encode(
        code.encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>(),
    );
    let mut c = Command::new("powershell.exe");
    c.args([
        "-NoLogo",
        "-NoProfile",
        "-NonInteractive",
        "-WindowStyle",
        "Hidden",
        "-EncodedCommand",
        &encoded,
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x08000000);
    }
    c
}
fn hidden_powershell(code: &str) -> Submission {
    execute(&mut powershell(code))
}
fn execute(c: &mut Command) -> Submission {
    match capture(c) {
        Ok(_) => Submission::Submitted,
        Err((started, e)) => {
            if started {
                Submission::Uncertain(e)
            } else {
                Submission::NotStarted(e)
            }
        }
    }
}
pub(crate) fn powershell_output(code: &str) -> Result<String> {
    capture(&mut powershell(code)).map_err(|(_, e)| e)
}
fn capture(c: &mut Command) -> std::result::Result<String, (bool, String)> {
    use std::io::Read;
    c.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c
        .spawn()
        .map_err(|_| (false, "Không khởi chạy được tích hợp hệ thống".into()))?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let (send_out, out) = std::sync::mpsc::channel();
    let (send_err, err) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(p) = stdout {
            let _ = p.take(32 * 1024).read_to_end(&mut buf);
        }
        let _ = send_out.send(String::from_utf8_lossy(&buf).to_string());
    });
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(p) = stderr {
            let _ = p.take(32 * 1024).read_to_end(&mut buf);
        }
        let _ = send_err.send(());
    });
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let output = out
                    .recv_timeout(Duration::from_millis(500))
                    .map_err(|_| (true, "Chưa xác nhận được đầu ra hệ thống".into()))?;
                let _ = err.recv_timeout(Duration::from_millis(500));
                return if status.success() {
                    Ok(output)
                } else {
                    Err((true, "Hệ thống chưa xác nhận thao tác".into()))
                };
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(25)),
            _ => {
                let _ = child.kill();
                let reap = Instant::now() + Duration::from_secs(1);
                while matches!(child.try_wait(), Ok(None)) && Instant::now() < reap {
                    std::thread::sleep(Duration::from_millis(20));
                }
                return Err((true, "Tích hợp hệ thống quá hạn; không tự gửi lại".into()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn notice(kind: NotificationKind) -> Notice {
        Notice {
            id: "event-1".into(),
            thread: "thread-1".into(),
            title: "Phiên thử".into(),
            body: "Nội dung <&> \" an toàn".into(),
            kind,
        }
    }
    fn test_notifier() -> Notifier {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE notices(thread TEXT,kind TEXT,id TEXT,state TEXT,created INTEGER DEFAULT(unixepoch()),PRIMARY KEY(thread,kind,id));").unwrap();
        Notifier {
            ledger: Mutex::new(db),
            executable: PathBuf::from("test"),
        }
    }
    #[test]
    fn different_sounds_and_silent_preference() {
        assert_ne!(
            NotificationKind::Question.windows_sound(),
            NotificationKind::Completed.windows_sound()
        );
        assert_ne!(
            NotificationKind::Question.mac_sound(),
            NotificationKind::Completed.mac_sound()
        );
        let n = test_notifier();
        let mut p = NotificationPreferences::default();
        p.muted = true;
        assert_eq!(
            n.notify_with(&notice(NotificationKind::Question), &p, |_, p| {
                assert!(p.muted);
                Submission::Submitted
            })
            .unwrap(),
            Delivery::Submitted
        );
        assert!(WINDOWS_NOTIFY.contains("<audio silent=\"true\"/>"));
    }
    #[test]
    fn reservation_prevents_duplicate_after_lost_reply() {
        let n = test_notifier();
        let e = notice(NotificationKind::Completed);
        assert!(matches!(
            n.notify_with(&e, &NotificationPreferences::default(), |_, _| {
                Submission::Uncertain("lost".into())
            })
            .unwrap(),
            Delivery::Uncertain { .. }
        ));
        assert_eq!(
            n.notify_with(&e, &NotificationPreferences::default(), |_, _| panic!(
                "duplicate OS dispatch"
            ))
            .unwrap(),
            Delivery::Duplicate {
                previous: "uncertain".into()
            }
        );
    }
    #[test]
    fn reserved_after_crash_is_never_replayed() {
        let n = test_notifier();
        n.ledger.lock().unwrap().execute("INSERT INTO notices(thread,kind,id,state) VALUES('thread-1','completed','event-1','reserved')",[]).unwrap();
        assert_eq!(
            n.notify_with(
                &notice(NotificationKind::Completed),
                &NotificationPreferences::default(),
                |_, _| panic!()
            )
            .unwrap(),
            Delivery::Duplicate {
                previous: "reserved".into()
            }
        );
    }
    #[test]
    fn disabled_event_is_consumed_without_native_call() {
        let n = test_notifier();
        let mut p = NotificationPreferences::default();
        p.completions = false;
        let e = notice(NotificationKind::Completed);
        assert_eq!(
            n.notify_with(&e, &p, |_, _| panic!()).unwrap(),
            Delivery::Suppressed
        );
        assert!(matches!(
            n.notify_with(&e, &NotificationPreferences::default(), |_, _| panic!())
                .unwrap(),
            Delivery::Duplicate { .. }
        ));
        assert_eq!(
            n.notify_with(&notice(NotificationKind::Question), &p, |_, _| {
                Submission::Submitted
            })
            .unwrap(),
            Delivery::Submitted
        );
    }
    #[test]
    fn question_and_completion_are_independent() {
        let n = test_notifier();
        for kind in [NotificationKind::Question, NotificationKind::Completed] {
            assert_eq!(
                n.notify_with(
                    &notice(kind),
                    &NotificationPreferences::default(),
                    |_, _| Submission::Submitted
                )
                .unwrap(),
                Delivery::Submitted
            )
        }
    }
    #[test]
    fn validates_before_reservation() {
        let n = test_notifier();
        let mut e = notice(NotificationKind::Question);
        e.id = "bad\nidentity".into();
        assert!(
            n.notify_with(&e, &NotificationPreferences::default(), |_, _| panic!())
                .is_err()
        );
    }
    #[test]
    fn manual_launch_is_not_hidden() {
        let p = StartupSettings::default();
        assert!(!start_hidden(&["app".into()], &p));
        assert!(start_hidden(&["app".into(), "--background".into()], &p));
        assert!(!start_hidden(
            &["--background".into()],
            &StartupSettings {
                enabled: true,
                show_window: true
            }
        ));
    }
    #[test]
    fn platform_startup_payloads_are_quoted_and_owned() {
        let p = StartupSettings::default();
        assert_eq!(
            windows_startup_command(Path::new("C:\\Program Files\\Cockdex\\Cockdex.exe"), p)
                .unwrap(),
            "\"C:\\Program Files\\Cockdex\\Cockdex.exe\" --background"
        );
        assert!(windows_startup_command(Path::new("bad\"path"), p).is_err());
        let s = mac_launch_agent(
            Path::new("/Applications/Cockdex & One.app/Contents/MacOS/Cockdex"),
            p,
        )
        .unwrap();
        assert!(s.contains("Cockdex &amp; One"));
        assert!(s.contains("--background"));
        assert!(s.contains("<key>KeepAlive</key><false/>"));
        assert!(owned_plist(&s));
        assert!(!owned_plist("<plist><string>foreign app</string></plist>"));
    }
    #[test]
    fn applescript_text_is_data() {
        assert_eq!(
            apple_string("x\" & do shell script \"bad\"\ny"),
            "\"x\\\" & do shell script \\\"bad\\\" y\""
        );
        assert_eq!(xml("<&\"'>"), "&lt;&amp;&quot;&apos;&gt;");
    }
}
