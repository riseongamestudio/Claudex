"""Install the built Windows app and reopen it, from any terminal.

Codex and Claude Desktop are packaged apps: their child processes get a private
copy of AppData and HKCU. This script therefore re-runs itself through WMI,
which starts it in the signed-in user's own session, then

  smoke test -> tray "Thoát Claudex" -> install-native-windows.ps1 -> reopen

It never kills Claudex and never touches Codex, the relay or other services.
Usage: python tools/deploy_windows.py            (after cargo build --release)
       python tools/deploy_windows.py --restart  (same build, only reopen)
       add --park to open beyond the screens; finish with --restart alone
"""
import ctypes as c, ctypes.wintypes as w
import hashlib, json, os, runpy, shutil, subprocess, sys, time, uuid, zipfile
from pathlib import Path

UI = Path(__file__).resolve().parents[1]
BUILT = UI / "target/release/claudex-native-ui.exe"
user = c.WinDLL("user32", use_last_error=True)
kernel = c.WinDLL("kernel32", use_last_error=True)
kernel.CreateFileW.restype = kernel.OpenProcess.restype = w.HANDLE
HIDE = 0x08000000
PROGRAMS = Path(os.environ["LOCALAPPDATA"]) / "Programs"
EXE = PROGRAMS / "Claudex/0.3.0-native/Claudex.exe"
# Where the app lived while it was called Cockdex.
OLD = PROGRAMS / "Cockdex-Rust/0.3.0-native/Cockdex.exe"


def final_path(root):
    path = Path(root) / f".claudex-deploy-{uuid.uuid4().hex}.tmp"
    # DELETE | GENERIC_WRITE, CREATE_NEW, FILE_FLAG_DELETE_ON_CLOSE
    h = w.HANDLE(kernel.CreateFileW(str(path), 0x40010000, 7, None, 1, 0x04000000, None))
    buf = c.create_unicode_buffer(4096)
    kernel.GetFinalPathNameByHandleW(h, buf, 4096, 0)
    kernel.CloseHandle(h)
    return path, buf.value.removeprefix("\\\\?\\")


def redirected():
    path, actual = final_path(os.environ["LOCALAPPDATA"])
    return str(path).lower() != actual.lower()


def outside():
    log = UI / "target/deploy-last.json"
    log.unlink(missing_ok=True)
    line = subprocess.list2cmdline([str(Path(sys.executable).with_name("pythonw.exe")), "-X", "utf8", "-B",
                                    str(Path(__file__).resolve()), "--log", str(log), *sys.argv[1:]])
    subprocess.run(["powershell", "-NoProfile", "-NonInteractive", "-Command",
                    "$r=Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments "
                    "@{CommandLine=$env:CLAUDEX_DEPLOY}; exit [int]$r.ReturnValue"],
                   env=dict(os.environ, CLAUDEX_DEPLOY=line), check=True)
    end = time.time() + 90
    while not log.exists():
        if time.time() > end:
            sys.exit("deploy: no result after 90 s")
        time.sleep(0.3)
    result = json.loads(log.read_text("utf8"))
    print(json.dumps(result, ensure_ascii=False, indent=1))
    sys.exit(0 if result.get("ok") else 1)


def windows(pid):
    rows = []

    @c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
    def visit(hwnd, _):
        owner = w.DWORD()
        user.GetWindowThreadProcessId(w.HWND(hwnd), c.byref(owner))
        if owner.value == pid:
            title, cls, r = c.create_unicode_buffer(200), c.create_unicode_buffer(200), w.RECT()
            user.GetWindowTextW(w.HWND(hwnd), title, 200)
            user.GetClassNameW(w.HWND(hwnd), cls, 200)
            user.GetWindowRect(w.HWND(hwnd), c.byref(r))
            rows.append(dict(hwnd=hwnd, title=title.value, cls=cls.value,
                             visible=bool(user.IsWindowVisible(w.HWND(hwnd))),
                             maximized=bool(user.IsZoomed(w.HWND(hwnd))),
                             rect=[r.left, r.top, r.right - r.left, r.bottom - r.top]))
        return True

    user.EnumWindows(visit, 0)
    return rows


def named(rows):
    return {r["title"].replace("Cockdex", "Claudex"): {k: r[k] for k in ("visible", "maximized", "rect")}
            for r in rows if r["title"].replace("Cockdex", "Claudex") in ("Claudex", "Claudex Stats")}


def running(exe):
    raw = subprocess.run(["powershell", "-NoProfile", "-Command",
                          f"Get-CimInstance Win32_Process -Filter \"Name='{exe.name}'\" | "
                          "ForEach-Object { \"$($_.ProcessId)|$($_.ExecutablePath)\" }"],
                         capture_output=True, text=True, creationflags=HIDE).stdout
    return [int(p) for p, _, e in (x.partition("|") for x in raw.split("\n") if "|" in x)
            if e.strip().lower() == str(exe).lower()]


def quit_app(pid):
    h = w.HANDLE(kernel.OpenProcess(0x101000, False, pid))
    tray = [r["hwnd"] for r in windows(pid) if r["cls"] == "tray_icon_app"]
    if len(tray) != 1:
        raise RuntimeError(f"expected one tray owner, found {len(tray)}")
    user.PostMessageW(w.HWND(tray[0]), 0x0111, 1002, 0)  # tray menu: Thoát Claudex
    if kernel.WaitForSingleObject(h, 12000) != 0:
        raise RuntimeError("Claudex did not exit; nothing was changed")
    kernel.CloseHandle(h)


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest().upper()


def leave_old_name():
    """The renamed app runs: move the shortcut, drop the old program folder."""
    script = r"""
$p="$env:APPDATA\Microsoft\Windows\Start Menu\Programs"
if (Test-Path "$p\Cockdex.lnk") {
  # Moved, not made anew: it carries the id that gives notifications their name.
  Move-Item "$p\Cockdex.lnk" "$p\Claudex.lnk" -Force
  $l=(New-Object -ComObject WScript.Shell).CreateShortcut("$p\Claudex.lnk")
  $l.TargetPath=$env:CLAUDEX_EXE; $l.IconLocation="$env:CLAUDEX_EXE,0"
  $l.WorkingDirectory=Split-Path $env:CLAUDEX_EXE; $l.Save()
}
Remove-Item "$p\Cockdex Rust.lnk" -ErrorAction SilentlyContinue
"""
    subprocess.run(["powershell", "-NoProfile", "-Command", script], check=True, creationflags=HIDE,
                   env=dict(os.environ, CLAUDEX_EXE=str(EXE)))
    shutil.rmtree(OLD.parent, ignore_errors=True)
    if OLD.parent.parent.is_dir() and not any(OLD.parent.parent.iterdir()):
        OLD.parent.parent.rmdir()


def work(restart):
    if redirected():
        raise RuntimeError("AppData is still redirected")
    exe = EXE
    out = {}
    if not restart:
        runpy.run_path(str(UI.parent / "package-native-windows.py"))["smoke"]()
        package = UI / "target/packages/Claudex-native-windows-x64.zip"
        package.parent.mkdir(parents=True, exist_ok=True)
        with zipfile.ZipFile(package, "w", zipfile.ZIP_DEFLATED) as z:
            z.write(BUILT, "Claudex.exe")
            z.write(UI / "README.md", "README.md")
            z.write(UI.parents[1] / "LICENSE", "LICENSE")
    pids = running(exe) + running(OLD)
    if len(pids) > 1:
        raise RuntimeError(f"several Claudex processes: {pids}")
    before = named(windows(pids[0])) if pids else {}
    out["before"] = before
    if pids:
        quit_app(pids[0])
    try:
        if not restart:
            done = subprocess.run(["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File",
                                   str(UI / "tools/install-native-windows.ps1"), "-Package", str(package),
                                   "-ExpectedPackageSha256", sha(package), "-ExpectedExeSha256", sha(BUILT), "-Apply"],
                                  capture_output=True, text=True, errors="replace", creationflags=HIDE)
            if done.returncode or sha(exe) != sha(BUILT):
                raise RuntimeError("install failed: " + (done.stderr or done.stdout)[-1500:])
    finally:
        # Whatever happened, the installed build (new or old) goes back up.
        # --park: open beyond the screens to look at it without disturbing anyone.
        park = "--park" in sys.argv
        # A parked window counts as visible, so the state the user left the
        # window in is kept aside until the app is reopened without --park.
        kept = UI / "target/window-before-park.txt"
        visible = before.get("Claudex", {}).get("visible", True)
        if kept.exists():
            visible = kept.read_text() == "True"
        if park:
            kept.write_text(str(visible))
        else:
            kept.unlink(missing_ok=True)
        shown = park or visible
        out["started"] = time.time()
        flags = [] if shown else ["--background"]
        if before.get("Claudex Stats", {}).get("visible"):
            flags.append("--show-monitor")
        if not exe.exists():
            exe = OLD
        child = subprocess.Popen([str(exe), *flags], cwd=str(exe.parent),
                                 env={**os.environ, **({"CLAUDEX_PARK": "1"} if park else {})},
                                 close_fds=True, creationflags=0x00000208)
    time.sleep(6)
    out.update(pid=child.pid, alive=child.poll() is None, sha256=sha(exe), after=named(windows(child.pid)))
    if not out["alive"]:
        raise RuntimeError(f"Claudex exited with {child.returncode}: {out}")
    if exe == EXE and OLD.exists():
        leave_old_name()
        out["old_removed"] = not OLD.exists()
    return out


if __name__ == "__main__":
    if "--log" not in sys.argv:
        outside()
    log = Path(sys.argv[sys.argv.index("--log") + 1])
    user.SetProcessDPIAware()
    try:
        result = dict(ok=True, **work("--restart" in sys.argv))
    except BaseException as error:
        result = dict(ok=False, error=f"{type(error).__name__}: {error}")
    part = log.with_suffix(".part")
    part.write_text(json.dumps(result, ensure_ascii=False), "utf8")
    part.replace(log)
