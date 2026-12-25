//! Per-launch binding for the signed macOS Desktop bundle. No launchd edits.
use super::registry::Plan;
use std::{
    fs, io,
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, MetadataExt},
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

fn deny() -> io::Error {
    io::Error::other("unverified macOS Desktop")
}
fn verify(path: &Path, id: &str) -> io::Result<()> {
    let requirement = format!(
        r#"=anchor apple generic and identifier "{id}" and certificate leaf[subject.OU] = "2DC432GLL2""#
    );
    if !Command::new("/usr/bin/codesign")
        .args(["--verify", "--strict", "-R"])
        .arg(requirement)
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?
        .success()
    {
        return Err(deny());
    }
    Ok(())
}
pub fn installed() -> io::Result<(PathBuf, PathBuf)> {
    for name in ["ChatGPT", "Codex"] {
        let bundle = PathBuf::from(format!("/Applications/{name}.app"));
        if !bundle.is_dir()
            || bundle.canonicalize()? != bundle
            || verify(&bundle, "com.openai.codex").is_err()
        {
            continue;
        }
        let resources = bundle.join("Contents/Resources");
        for rel in ["codex-cli/CodexCLI.app/Contents/MacOS/codex", "codex"] {
            let engine = resources.join(rel);
            if engine.is_file()
                && engine.canonicalize()? == engine
                && verify(&engine, "codex").is_ok()
            {
                return Ok((bundle, engine));
            }
        }
    }
    Err(deny())
}

fn parent_path(pid: i32) -> io::Result<PathBuf> {
    let mut buf = [0u8; 4096];
    let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    if n <= 0 || n as usize >= buf.len() {
        return Err(deny());
    }
    Ok(PathBuf::from(std::ffi::OsStr::from_bytes(
        &buf[..n as usize],
    )))
}
fn parent_of(pid: i32) -> Option<i32> {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
    let got =
        unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) };
    (got == size).then_some(info.pbi_ppid as i32)
}
/// Whether Desktop itself asks, or a process of its own from inside the same
/// verified bundle: later versions leave the engine to one of those.
fn from_desktop(pid: i32, bundle: &Path) -> bool {
    let main = |pid: i32| {
        pid > 1
            && parent_path(pid).is_ok_and(|p| {
                ["ChatGPT", "Codex"]
                    .iter()
                    .any(|name| p == bundle.join("Contents/MacOS").join(name))
            })
    };
    let helper = |pid: i32| {
        pid > 1 && parent_path(pid).is_ok_and(|p| p.starts_with(bundle.join("Contents/Frameworks")))
    };
    main(pid) || helper(pid) && parent_of(pid).is_some_and(main)
}
fn private_directory() -> io::Result<PathBuf> {
    let mut root = std::env::home_dir().ok_or_else(deny)?;
    for part in [".cockdex", "desktop-relay"] {
        root.push(part);
        match fs::DirBuilder::new().mode(0o700).create(&root) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
        let meta = root.symlink_metadata()?;
        if !meta.is_dir() || meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o022 != 0 {
            return Err(deny());
        }
    }
    Ok(root)
}
pub fn launch() -> io::Result<Plan> {
    let parent = unsafe { libc::getppid() };
    let (bundle, engine) = installed()?;
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let server = args.iter().filter(|a| *a == "app-server").count() == 1
        && !args
            .iter()
            .any(|a| a == "--listen" || a.to_string_lossy().starts_with("--listen="));
    let current = std::env::current_exe()?.canonicalize()?;
    let ours =
        std::env::var_os("CODEX_CLI_PATH").and_then(|p| fs::canonicalize(p).ok()) == Some(current);
    let desktop = from_desktop(parent, &bundle);
    // Leave the original engine usable even when only relay registration fails.
    let registry = if server && ours && desktop && unsafe { libc::getppid() } == parent {
        private_directory().ok().map(|dir| dir.join("active.json"))
    } else {
        None
    };
    Ok(Plan {
        engine,
        args,
        registry,
    })
}
