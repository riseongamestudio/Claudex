//! Why the desktop app stopped. A windowed build has no visible stderr, so an
//! app that vanished used to leave nothing behind. One short line per event:
//! start, quit request, panic location, process end. A start that finds no end
//! line knows the previous run was stopped from outside or crashed.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicI32, Ordering};

static FILE: OnceLock<PathBuf> = OnceLock::new();
/// Seconds east of UTC, read once at start. `chrono::Local` keeps its zone in a
/// thread local, which macOS has already destroyed when exit callbacks run:
/// asking for local time there panics and aborts the process.
static OFFSET: AtomicI32 = AtomicI32::new(0);
const END: &str = "end";
const KEEP: usize = 200;

fn line(event: &str, detail: &str) -> String {
    let shift = chrono::TimeDelta::seconds(OFFSET.load(Ordering::Relaxed).into());
    let now = (chrono::Utc::now() + shift).format("%Y-%m-%d %H:%M:%S%.3f");
    format!("{now} pid={} {event} {detail}", std::process::id())
        .trim_end()
        .to_owned()
}

/// `detail` must stay free of chat text, paths and keys.
pub fn note(event: &str, detail: &str) {
    let Some(path) = FILE.get() else { return };
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(file, "{}", line(event, detail));
    }
}

/// The unfinished last run, if the log does not close with an end line.
fn unfinished(log: &str) -> Option<&str> {
    let last = log.lines().rfind(|l| !l.trim().is_empty())?;
    (last.split(' ').nth(3) != Some(END)).then_some(last)
}

fn trimmed(log: &str) -> Option<String> {
    let rows = log.lines().collect::<Vec<_>>();
    (rows.len() > KEEP * 2).then(|| rows[rows.len() - KEEP..].join("\n") + "\n")
}

extern "C" fn ended() {
    note(END, "");
}

/// Call once, after this process owns the single desktop instance.
/// `heartbeat` is a file the app writes regularly: its age dates a lost run.
pub fn start(root: &Path, heartbeat: &Path) {
    OFFSET.store(
        chrono::Local::now().offset().local_minus_utc(),
        Ordering::Relaxed,
    );
    let path = root.join("native-life.log");
    let log = std::fs::read_to_string(&path).unwrap_or_default();
    if let Some(short) = trimmed(&log) {
        let _ = std::fs::write(&path, short);
    }
    if FILE.set(path).is_err() {
        return;
    }
    if unfinished(&log).is_some() {
        let seen = std::fs::metadata(heartbeat)
            .and_then(|m| m.modified())
            .map(|t| {
                chrono::DateTime::<chrono::Local>::from(t)
                    .format("%Y-%m-%d %H:%M:%S")
                    .to_string()
            })
            .unwrap_or_else(|_| "unknown".into());
        note(
            "previous-run-lost",
            &format!("killed, crashed or system shutdown; last-write={seen}"),
        );
    }
    note("start", env!("CARGO_PKG_VERSION"));
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // The message can quote user data; the location cannot.
        let at = info
            .location()
            .map(|l| {
                let file = l.file().rsplit(['/', '\\']).next().unwrap_or("?");
                format!("{file}:{}", l.line())
            })
            .unwrap_or_default();
        note("panic", &at);
        previous(info);
    }));
    unsafe extern "C" {
        fn atexit(callback: extern "C" fn()) -> i32;
    }
    // Covers returning from main and AppKit's own terminate. On Windows
    // `process::exit` skips C exit callbacks: do not end the app that way.
    unsafe {
        atexit(ended);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_an_end_line_closes_a_run() {
        assert_eq!(unfinished(""), None);
        let open = line("start", "0.3.0");
        assert_eq!(unfinished(&format!("{open}\n\n")), Some(open.as_str()));
        assert!(unfinished(&format!("{open}\n{}\n", line("quit", "tray"))).is_some());
        assert_eq!(unfinished(&format!("{open}\n{}\n", line(END, ""))), None);
    }
    /// Runs a real process to its real exit, the only place the end line and
    /// destroyed thread locals meet.
    #[test]
    fn a_normal_exit_writes_the_end_line_and_does_not_abort() {
        const CHILD: &str = "CLAUDEX_LIFE_LOG_CHILD";
        if let Some(root) = std::env::var_os(CHILD) {
            let root = PathBuf::from(root);
            start(&root, &root.join("absent"));
            unsafe extern "C" {
                fn exit(code: i32) -> !;
            }
            // What returning from main and AppKit's terminate both reach.
            unsafe { exit(0) }
        }
        let root =
            std::env::temp_dir().join(format!("claudex-life-log-test-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let name = "life_log::tests::a_normal_exit_writes_the_end_line_and_does_not_abort";
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name])
            .env(CHILD, &root)
            .output()
            .unwrap();
        let log = std::fs::read_to_string(root.join("native-life.log")).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(child.status.success(), "{:?}\n{log}", child.status);
        assert_eq!(unfinished(&log), None, "{log}");
        assert_eq!(log.lines().count(), 2, "{log}");
    }
    #[test]
    fn the_log_stays_small() {
        assert!(trimmed(&"a\n".repeat(KEEP * 2)).is_none());
        let short = trimmed(&("a\n".repeat(KEEP * 2) + "last\n")).unwrap();
        assert_eq!(short.lines().count(), KEEP);
        assert!(short.ends_with("last\n"));
    }
}
