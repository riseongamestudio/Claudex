use super::*;
#[cfg(any(not(target_os = "macos"), feature="fixture"))]
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
};
pub struct Plan {
    pub engine: PathBuf,
    pub args: Vec<OsString>,
    pub registry: Option<PathBuf>,
    #[cfg(windows)]
    owner: Option<win::Handle>,
}
impl Plan {
    pub fn alive(&self) -> bool {
        #[cfg(windows)]
        if let Some(h) = &self.owner {
            return h.alive();
        }
        true
    }
}
fn deny() -> io::Error {
    io::Error::other("unverified relay owner")
}
fn read(path: &Path) -> io::Result<Value> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.len() > 16384 {
        return Err(deny());
    }
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}
#[cfg(any(not(target_os = "macos"), feature="fixture"))]
pub fn launch() -> io::Result<Plan> {
    let home = std::env::home_dir().ok_or_else(deny)?;
    let base = home.join(".cockdex/desktop-relay");
    let mut args: Vec<_> = std::env::args_os().skip(1).collect();
    let mut path = base.join("review.json");
    if args.len() >= 2 && args[0] == "--plan" {
        path = PathBuf::from(&args[1]);
        args.drain(..2);
    }
    if args.first().is_some_and(|s| s == "--") {
        args.remove(0);
    }
    let plan = read(&path).unwrap_or_default();
    let reviewed = plan["schemaVersion"] == 1
        && plan["enabled"] == true
        && plan["reviewed"] == true
        && [
            "engine_identity",
            "sandbox_service",
            "cua",
            "mcp_parent_binding",
            "desktop_metadata",
        ]
        .iter()
        .all(|k| plan["gates"][*k] == true);
    let expected = PathBuf::from(plan["engine"].as_str().unwrap_or_default());
    let registry = PathBuf::from(plan["registry"].as_str().unwrap_or_default());
    #[cfg(feature = "fixture")]
    let fixture = plan["fixture"] == true
        && path.is_absolute()
        && path.parent() == registry.parent()
        && registry.file_name() == Some("fixture-active.json".as_ref())
        && !path.starts_with(&base);
    #[cfg(not(feature = "fixture"))]
    let fixture = false;
    #[cfg(windows)]
    let (engine, owner) = if fixture {
        (expected.clone(), None)
    } else {
        let (p, h) = win::owner().ok_or_else(deny)?;
        (p, Some(h))
    };
    #[cfg(not(windows))]
    let engine = expected.clone();
    if !engine.is_absolute()
        || !engine.is_file()
        || engine.canonicalize()? == std::env::current_exe()?.canonicalize()?
    {
        return Err(deny());
    }
    let server = args.iter().filter(|a| *a == "app-server").count() == 1
        && !args
            .iter()
            .any(|a| a == "--listen" || a.to_string_lossy().starts_with("--listen="));
    let mut valid = false;
    if (server || !cfg!(windows)) && reviewed && (fixture || registry == base.join("active.json")) {
        let mut hash = Sha256::new();
        io::copy(&mut File::open(&engine)?, &mut hash)?;
        let digest = format!("{:x}", hash.finalize());
        valid = expected == engine && plan["engineSha256"] == digest;
        #[cfg(windows)]
        if !valid
            && !fixture
            && plan["autoUpdateBundledEngine"] == true
            && plan["workerEventsEnabled"] != true
            && plan["nativeContextRecoveryEnabled"] != true
        {
            let launch_home = std::env::var_os("CODEX_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(".codex"));
            let node = engine
                .parent()
                .ok_or_else(deny)?
                .join("cua_node/bin/node_repl.exe");
            let receipt = base.join("rust-compat.json");
            let binding = json!({
                "version":2, "home":launch_home, "engine":engine, "digest":digest,
                "protocol":include_str!("../protocol.sha256").trim(),
                "review":format!("{:x}", Sha256::digest(serde_json::to_vec(&plan)?))
            });
            // Only cache the check for this exact signed-package path, binary and policy.
            // Parent ownership and a fresh file digest are always required.
            let cached = read(&receipt).is_ok_and(|v| v == binding);
            valid = node.is_file()
                && launch_home.is_dir()
                && (cached
                    || (crate::setup::validate_launch(&engine, &launch_home, &node).is_ok()
                        && crate::compat::verify(&engine, &digest).is_ok()))
                && read(&path).is_ok_and(|v| v == plan);
            if valid && !cached {
                let _ = (|| -> io::Result<()> {
                    let mut tmp = tempfile::NamedTempFile::new_in(&base)?;
                    tmp.write_all(&serde_json::to_vec(&binding)?)?;
                    tmp.as_file().sync_all()?;
                    tmp.persist(&receipt)?;
                    Ok(())
                })();
            }
        }
    }
    #[cfg(not(windows))]
    if !valid {
        return Err(deny());
    }
    // A rejected upgrade must leave the original Desktop command untouched.
    if server && valid && !fixture {
        #[cfg(windows)]
        if !args.iter().any(|a| {
            a.to_string_lossy()
                .contains("features.windows_sandbox_service")
        }) {
            args.splice(
                0..0,
                ["-c".into(), "features.windows_sandbox_service=true".into()],
            );
        }
        let dir = engine.parent().ok_or_else(deny)?;
        let home = std::env::var_os("CODEX_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".codex"));
        if home.is_absolute()
            && let Some(node) = [
                "cua_node/bin/node_repl.exe",
                "node_repl.exe",
                "cua_node/bin/node_repl",
                "node_repl",
            ]
            .iter()
            .map(|n| dir.join(n))
            .find(|p| p.is_file())
        {
            let plugin = "unified-computer-use@openai-bundled";
            if !args
                .windows(3)
                .any(|a| a[0] == "--plugin-mcp-launch-cwd" && a[1] == plugin && a[2] == "cua_repl")
            {
                args.extend([
                    "--plugin-mcp-launch-cwd".into(),
                    plugin.into(),
                    "cua_repl".into(),
                    home.clone().into_os_string(),
                ]);
            }
            for name in ["node_repl", "artifact_session"] {
                if !args
                    .windows(2)
                    .any(|a| a[0] == "--mcp-launch-cwd" && a[1] == name)
                {
                    args.extend([
                        "--mcp-launch-cwd".into(),
                        name.into(),
                        node.clone().into_os_string(),
                        home.clone().into_os_string(),
                    ]);
                }
            }
        }
    }
    Ok(Plan {
        engine,
        args,
        registry: (server && valid).then_some(registry),
        #[cfg(windows)]
        owner,
    })
}
pub struct Guard {
    path: PathBuf,
    owner: Value,
    _file: File,
}
impl Drop for Guard {
    fn drop(&mut self) {
        #[cfg(windows)]
        let Ok(_claim) = win::lock(&self.path) else {
            return;
        };
        if read(&self.path).is_ok_and(|v| v == self.owner) {
            let _ = fs::remove_file(&self.path);
        }
    }
}
fn dead(pid: u32) -> bool {
    #[cfg(windows)]
    {
        win::dead(pid)
    }
    #[cfg(unix)]
    {
        pid > 1
            && pid < i32::MAX as u32
            && unsafe { libc::kill(pid as i32, 0) } == -1
            && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
    }
}
pub fn claim(path: PathBuf, owner: Value) -> io::Result<Guard> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let file = options.open(path.with_extension("claim.lock"))?;
    file.try_lock().map_err(|_| deny())?;
    #[cfg(windows)]
    let _claim = win::lock(&path)?;
    if path.try_exists()? {
        let prior = read(&path)?;
        if prior["schemaVersion"] != 1
            || !["pid", "enginePid"].iter().any(|k| {
                prior[*k]
                    .as_u64()
                    .and_then(|p| u32::try_from(p).ok())
                    .is_some_and(dead)
            })
        {
            return Err(deny());
        }
        fs::remove_file(&path)?;
    }
    let tmp = path.with_extension(format!("{}.tmp", Uuid::new_v4()));
    options.create_new(true);
    let result = (|| {
        let mut f = options.open(&tmp)?;
        f.write_all(&serde_json::to_vec(&owner)?)?;
        f.sync_all()?;
        drop(f);
        fs::hard_link(&tmp, &path)
    })();
    let _ = fs::remove_file(tmp);
    result?;
    Ok(Guard {
        path,
        owner,
        _file: file,
    })
}
#[cfg(windows)]
pub fn installed_desktop() -> io::Result<PathBuf> {
    win::installed_desktop()
}
#[cfg(windows)]
mod win {
    use super::*;
    use windows_sys::Win32::{
        Foundation::*,
        Storage::Packaging::Appx::*,
        System::{Diagnostics::ToolHelp::*, Threading::*},
    };
    pub struct Handle(HANDLE);
    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
    impl Handle {
        pub fn alive(&self) -> bool {
            unsafe { WaitForSingleObject(self.0, 0) == WAIT_TIMEOUT }
        }
    }
    pub fn dead(pid: u32) -> bool {
        unsafe {
            if pid < 5 {
                return false;
            }
            let h = OpenProcess(0x100000, 0, pid);
            if h.is_null() {
                return GetLastError() == ERROR_INVALID_PARAMETER;
            }
            let h = Handle(h);
            WaitForSingleObject(h.0, 0) == WAIT_OBJECT_0
        }
    }
    pub struct Lock(Handle);
    impl Drop for Lock {
        fn drop(&mut self) {
            unsafe {
                ReleaseMutex(self.0.0);
            }
        }
    }
    pub fn lock(path: &Path) -> io::Result<Lock> {
        let norm = path.to_string_lossy().replace('/', "\\").to_lowercase();
        let name: Vec<_> = format!(
            "Local\\CockdexRelayRegistry-{:x}\0",
            Sha256::digest(norm.as_bytes())
        )
        .encode_utf16()
        .collect();
        unsafe {
            let h = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
            if h.is_null() {
                return Err(deny());
            }
            let h = Handle(h);
            if !matches!(
                WaitForSingleObject(h.0, 3000),
                WAIT_OBJECT_0 | WAIT_ABANDONED
            ) {
                return Err(deny());
            }
            Ok(Lock(h))
        }
    }
    fn package(h: &Handle) -> Option<PathBuf> {
        unsafe {
            let mut image = vec![0u16; 32768];
            let mut count = image.len() as u32;
            if QueryFullProcessImageNameW(h.0, 0, image.as_mut_ptr(), &mut count) == 0 {
                return None;
            }
            let image = PathBuf::from(String::from_utf16(&image[..count as usize]).ok()?);
            let mut len = 0;
            if GetPackageFullName(h.0, &mut len, std::ptr::null_mut()) != 122
                || !(2..32768).contains(&len)
            {
                return None;
            }
            let mut name = vec![0; len as usize];
            if GetPackageFullName(h.0, &mut len, name.as_mut_ptr()) != 0 {
                return None;
            }
            let n = String::from_utf16(&name[..len as usize - 1]).ok()?;
            if !n.starts_with("OpenAI.Codex_") || !n.ends_with("__2p2nqsd0c76g0") {
                return None;
            }
            len = 0;
            if GetPackagePathByFullName(name.as_ptr(), &mut len, std::ptr::null_mut()) != 122
                || !(2..32768).contains(&len)
            {
                return None;
            }
            let mut root = vec![0; len as usize];
            if GetPackagePathByFullName(name.as_ptr(), &mut len, root.as_mut_ptr()) != 0 {
                return None;
            }
            let app =
                PathBuf::from(String::from_utf16(&root[..len as usize - 1]).ok()?).join("app");
            if !app
                .join("ChatGPT.exe")
                .as_os_str()
                .eq_ignore_ascii_case(image.as_os_str())
            {
                return None;
            }
            Some(app.join("resources/codex.exe"))
        }
    }
    pub fn installed_desktop() -> io::Result<PathBuf> {
        unsafe {
            let raw = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if raw == INVALID_HANDLE_VALUE {
                return Err(deny());
            }
            let snap = Handle(raw);
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = std::mem::size_of_val(&entry) as u32;
            let mut found = None;
            let mut ok = Process32FirstW(snap.0, &mut entry);
            while ok != 0 {
                let end = entry
                    .szExeFile
                    .iter()
                    .position(|c| *c == 0)
                    .unwrap_or(entry.szExeFile.len());
                if String::from_utf16_lossy(&entry.szExeFile[..end])
                    .eq_ignore_ascii_case("ChatGPT.exe")
                {
                    let raw = OpenProcess(0x101000, 0, entry.th32ProcessID);
                    if !raw.is_null() {
                        let h = Handle(raw);
                        if h.alive()
                            && let Some(engine) = package(&h)
                        {
                            if found.as_ref().is_some_and(|prior| prior != &engine) {
                                return Err(io::Error::other(
                                    "multiple installed Desktop packages are running",
                                ));
                            }
                            found = Some(engine);
                        }
                    }
                }
                ok = Process32NextW(snap.0, &mut entry);
            }
            found.ok_or_else(|| io::Error::other("no live OS-verified Codex Desktop package"))
        }
    }
    pub fn owner() -> Option<(PathBuf, Handle)> {
        unsafe {
            let raw = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if raw == INVALID_HANDLE_VALUE {
                return None;
            }
            let snap = Handle(raw);
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = std::mem::size_of_val(&entry) as u32;
            let mut parents = HashMap::new();
            let mut ok = Process32FirstW(snap.0, &mut entry);
            while ok != 0 {
                parents.insert(entry.th32ProcessID, entry.th32ParentProcessID);
                ok = Process32NextW(snap.0, &mut entry)
            }
            let mut pid = std::process::id();
            let mut last = u64::MAX;
            let mut best = None;
            for _ in 0..16 {
                let h = OpenProcess(0x101000, 0, pid);
                if h.is_null() {
                    break;
                }
                let h = Handle(h);
                let mut times = [FILETIME::default(); 4];
                let [a, b, c, d] = &mut times;
                if GetProcessTimes(h.0, a, b, c, d) == 0 || !h.alive() {
                    break;
                }
                let born = (u64::from(a.dwHighDateTime) << 32) | u64::from(a.dwLowDateTime);
                if born > last {
                    break;
                }
                last = born;
                if pid != std::process::id() {
                    if let Some(p) = package(&h) {
                        best = Some((p, h))
                    } else if best.is_some() {
                        break;
                    }
                }
                let Some(next) = parents.remove(&pid) else {
                    break;
                };
                pid = next;
            }
            best
        }
    }
}
