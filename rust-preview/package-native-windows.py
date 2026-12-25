"""Build and package the native Slint Claudex Windows application."""
from pathlib import Path
import hashlib
import os
import subprocess
import tempfile
import time
import zipfile

ROOT = Path(__file__).resolve().parent
NATIVE = ROOT / "native-ui"
EXE = NATIVE / "target" / "release" / "claudex-native-ui.exe"
DIST = NATIVE / "target" / "packages"

def run(*args):
    subprocess.run([str(x) for x in args], cwd=NATIVE, check=True,
                   creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))

def smoke():
    """Launch on a private, never activated Win32 desktop; require a responsive, painted HWND."""
    import ctypes as c
    from ctypes import wintypes as w
    import uuid, os
    class Startup(c.Structure):
        _fields_ = [('cb',w.DWORD),('reserved',w.LPWSTR),('desktop',w.LPWSTR),('title',w.LPWSTR),
                    ('values',w.DWORD*8),('show',w.WORD),('size',w.WORD),('bytes',c.c_void_p),
                    ('stdin',w.HANDLE),('stdout',w.HANDLE),('stderr',w.HANDLE)]
    class Process(c.Structure):
        _fields_ = [('process',w.HANDLE),('thread',w.HANDLE),('pid',w.DWORD),('tid',w.DWORD)]
    user=c.WinDLL("user32",use_last_error=True)
    kernel=c.WinDLL("kernel32",use_last_error=True)
    user.CreateDesktopW.restype=w.HANDLE
    name="ClaudexQA-"+uuid.uuid4().hex
    desk=user.CreateDesktopW(name,None,None,0,0x01ff,None)
    if not desk:
        raise c.WinError(c.get_last_error())
    user.GetThreadDesktop.restype=w.HANDLE
    home=user.GetThreadDesktop(kernel.GetCurrentThreadId())
    si,pi=Startup(),Process()
    si.cb=c.sizeof(si)
    si.desktop=name
    fixture=tempfile.TemporaryDirectory(prefix="claudex-window-")
    env=dict(os.environ,CLAUDEX_PAIRING_KEY="",CLAUDEX_TEST_HOME=fixture.name,LOCALAPPDATA=fixture.name)
    args=c.create_unicode_buffer(subprocess.list2cmdline([str(EXE),"--smoke"]))
    block=c.create_unicode_buffer("\0".join(k+"="+v for k,v in sorted(env.items()))+"\0\0")
    @c.WINFUNCTYPE(w.BOOL,w.HWND,w.LPARAM)
    def inspect(hwnd,_):
        pid=w.DWORD()
        user.GetWindowThreadProcessId(w.HWND(hwnd),c.byref(pid))
        if pid.value==pi.pid and user.IsWindowVisible(w.HWND(hwnd)) and not user.IsHungAppWindow(w.HWND(hwnd)):
            # Winit also owns a visible 14x14 event target. It is not the app.
            title=c.create_unicode_buffer(256)
            rect=w.RECT()
            user.GetWindowTextW(w.HWND(hwnd),title,256)
            user.GetWindowRect(w.HWND(hwnd),c.byref(rect))
            if title.value == "Claudex" and rect.right-rect.left >= 320 and rect.bottom-rect.top >= 480:
                window.append(hwnd)
        return True
    gdi=c.WinDLL("gdi32",use_last_error=True)
    user.GetDC.restype=gdi.CreateCompatibleDC.restype=gdi.CreateCompatibleBitmap.restype=gdi.SelectObject.restype=w.HANDLE
    def shades(hwnd):
        """Distinct colours in the window. A blank one has a frame and a fill."""
        rect=w.RECT()
        user.GetWindowRect(w.HWND(hwnd),c.byref(rect))
        wide,high=rect.right-rect.left,rect.bottom-rect.top
        screen=user.GetDC(None)
        memory=w.HANDLE(gdi.CreateCompatibleDC(w.HANDLE(screen)))
        bitmap=w.HANDLE(gdi.CreateCompatibleBitmap(w.HANDLE(screen),wide,high))
        old=gdi.SelectObject(memory,bitmap)
        user.PrintWindow(w.HWND(hwnd),memory,2)
        gdi.SelectObject(memory,w.HANDLE(old))
        head=(c.c_uint32*10)(40,wide,(-high)&0xffffffff,1|32<<16)
        pixels=(c.c_uint32*(wide*high))()
        gdi.GetDIBits(memory,bitmap,0,high,pixels,head,0)
        gdi.DeleteObject(bitmap)
        gdi.DeleteDC(memory)
        user.ReleaseDC(None,w.HANDLE(screen))
        return len({pixel&0xffffff for pixel in pixels[wide*60:]})
    try:
        # Its windows can only be drawn from a thread that lives on that desktop.
        if not user.SetThreadDesktop(w.HANDLE(desk)):
            raise c.WinError(c.get_last_error())
        painted=0
        if not kernel.CreateProcessW(str(EXE),args,None,None,False,0x08000400,block,str(EXE.parent),c.byref(si),c.byref(pi)):
            raise c.WinError(c.get_last_error())
        until=time.monotonic()+30
        while time.monotonic()<until:
            if kernel.WaitForSingleObject(w.HANDLE(pi.process),250)==0:
                raise RuntimeError("native smoke exited before showing its window")
            window=[]
            user.EnumDesktopWindows(w.HANDLE(desk),inspect,0)
            if window and user.SendMessageTimeoutW(w.HWND(window[0]),0,0,0,2,1500,None):
                painted=shades(window[0])
                if painted >= 40:
                    print("PASS isolated desktop HWND responded and is painted",pi.pid,painted)
                    return
        raise RuntimeError(f"native window did not respond or stayed blank on private desktop ({painted} colours)")
    finally:
        if pi.process:
            kernel.TerminateProcess(w.HANDLE(pi.process),0)
            kernel.WaitForSingleObject(w.HANDLE(pi.process),5000)
            kernel.CloseHandle(w.HANDLE(pi.thread))
            kernel.CloseHandle(w.HANDLE(pi.process))
        user.SetThreadDesktop(w.HANDLE(home))
        user.CloseDesktop(w.HANDLE(desk))
        fixture.cleanup()


def main():
    # The program is given to others: it does not carry where it was built.
    os.environ["CARGO_ENCODED_RUSTFLAGS"] = f"--remap-path-prefix={Path.home()}=/build"
    run("cargo", "fmt", "--manifest-path", NATIVE / "Cargo.toml", "--", "--check")
    run("cargo", "test", "--manifest-path", NATIVE / "Cargo.toml", "--locked")
    # Carried inside the app, which puts it in place when asked to.
    relay = NATIVE / "target" / "relay"
    for step in ("test", "build"):
        run("cargo", step, "--release", "--manifest-path", ROOT / "relay-host/Cargo.toml", "--locked", "--target-dir", relay)
    os.environ["CLAUDEX_RELAY"] = str(relay / "release/cockdex-desktop-relay.exe")
    run("cargo", "build", "--release", "--manifest-path", NATIVE / "Cargo.toml", "--locked")
    smoke()
    DIST.mkdir(parents=True, exist_ok=True)
    package_name = "Claudex-windows-x64.zip"
    with tempfile.TemporaryDirectory(dir=DIST) as tmp:
        path = Path(tmp) / package_name
        with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as archive:
            archive.write(EXE, "Claudex.exe")
            archive.write(ROOT.parent / "README.md", "README.md")
            if (ROOT.parent / "LICENSE").is_file():
                archive.write(ROOT.parent / "LICENSE", "LICENSE")
        digest = hashlib.sha256(path.read_bytes()).hexdigest()
        target = DIST / package_name
        path.replace(target)
        (DIST / f"{package_name}.sha256").write_text(
            f"{digest}  {package_name}\n", encoding="ascii"
        )
        print(f"{target} {digest}")

if __name__ == "__main__":
    main()
