"""Portable executable entry point; --backend never opens a desktop window."""
import ctypes
import json
import multiprocessing
import os
from pathlib import Path
import runpy
import sys
import tempfile
import threading
import traceback


def smoke_discovery(arguments):
    """Verify the frozen mDNS package and native interface notifications, then close."""
    import argparse
    import ipaddress
    import socket
    import uuid
    from discovery import DiscoveryAdvertiser, get_private_ipv4s
    parser = argparse.ArgumentParser(description="Isolated native mDNS smoke test")
    parser.add_argument("report", type=Path)
    args = parser.parse_args(arguments)
    path = args.report.resolve()
    path.parent.mkdir(parents=True, exist_ok=True)
    result = {"status": "starting", "pid": os.getpid(), "frozen": bool(getattr(sys, "frozen", False))}
    advertiser = None
    try:
        addresses = get_private_ipv4s()
        lan = [value for value in addresses if ipaddress.IPv4Address(value) not in ipaddress.ip_network("100.64.0.0/10")]
        if not lan:
            result.update(status="SKIP", reason="No active private LAN interface")
            return 0
        with socket.socket() as probe:
            probe.bind(("127.0.0.1", 0))
            port = probe.getsockname()[1]
        with tempfile.TemporaryDirectory(prefix="cockdex-mdns-") as folder:
            advertiser = DiscoveryAdvertiser(folder, port, name="Packaging check", server_id=str(uuid.uuid4()))
            advertiser.start()
            ready = advertiser.ready.wait(8)
            advertiser.stop()
            if not ready or advertiser._thread.is_alive():
                raise RuntimeError(advertiser.error or "Frozen discovery responder did not start and stop")
        result.update(status="PASS", addresses=lan, registered=True, closed=True)
        return 0
    except Exception:
        result.update(status="error", error=traceback.format_exc())
        return 1
    finally:
        if advertiser:
            advertiser.stop()
        path.write_text(json.dumps(result, ensure_ascii=False, indent=2), encoding="utf-8")


def smoke_gui(arguments):
    """Exercise frozen Pythonnet and WebView2 without live user data or backend."""
    if getattr(sys, "frozen", False):
        import desktop_launcher
    import argparse
    import time
    parser = argparse.ArgumentParser(description="Isolated native GUI smoke test")
    parser.add_argument("report", type=Path)
    parser.add_argument("--seconds", type=int, default=8)
    args = parser.parse_args(arguments)
    if not 1 <= args.seconds <= 60:
        parser.error("--seconds must be between 1 and 60")
    report_path = args.report.resolve()
    report_path.parent.mkdir(parents=True, exist_ok=True)
    report = {"status": "starting", "pid": os.getpid(), "seconds": args.seconds,
              "frozen": bool(getattr(sys, "frozen", False)), "loaded": False, "closed": False}
    lock = threading.Lock()

    def record(**updates):
        with lock:
            report.update(updates)
            temporary = report_path.with_suffix(report_path.suffix + ".tmp")
            temporary.write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
            temporary.replace(report_path)

    record()
    watchdog = None
    try:
        import webview
        root = Path(__file__).resolve().parent
        icon = root / "monitor.ico"
        html = """<!doctype html><html><head><meta charset="utf-8">
<title>Cockdex - Native smoke test</title><style>
html,body{margin:0;height:100%;background:#171719;color:#eee;font:16px 'Segoe UI',sans-serif}
body{display:grid;place-items:center}.card{width:440px;padding:44px;border:1px solid #333;
border-radius:18px;background:#202023}h1{font-size:27px;font-weight:600;margin:0 0 16px}
p{color:#aaa;line-height:1.7;margin:0}.ok{margin:24px 0;color:#8dddb4;font-size:14px}
</style></head><body><main class="card"><h1>Cockdex</h1>
<p>Native Windows rendering verification</p><div class="ok">Pythonnet / .NET / WebView2 loaded</div>
<p>Isolated test window. No account or conversation data is loaded.<br>This window closes automatically.</p>
</main></body></html>"""
        with tempfile.TemporaryDirectory(prefix="cockdex-gui-") as profile:
            window = webview.create_window("Cockdex - Native smoke test", html=html,
                                           width=840, height=600, background_color="#171719",
                                           zoomable=True, text_select=True)

            def loaded():
                try:
                    state = window.evaluate_js("({title:document.title,ready:document.readyState,"
                                               "width:innerWidth,height:innerHeight,body:document.body.innerText})")
                    if state.get("ready") != "complete" or "Cockdex" not in state.get("title", ""):
                        raise RuntimeError("Native DOM readback did not match the smoke page")
                    record(status="ready", loaded=True, dom=state, renderer="edgechromium",
                           ready_at=time.time())
                except Exception:
                    record(status="error", error=traceback.format_exc())
                finally:
                    threading.Timer(args.seconds, window.destroy).start()

            def timed_out():
                record(status="error", error="Native GUI did not close before the safety timeout")
                os._exit(1)

            window.events.loaded += loaded
            watchdog = threading.Timer(args.seconds + 30, timed_out)
            watchdog.daemon = True
            watchdog.start()
            webview.start(gui="edgechromium", debug=False, private_mode=True,
                          storage_path=profile, icon=str(icon))
            record(status="PASS" if report["loaded"] and report["status"] != "error" else "error",
                   closed=True)
        return 0 if report["status"] == "PASS" else 1
    except Exception:
        record(status="error", error=traceback.format_exc())
        return 1
    finally:
        if watchdog:
            watchdog.cancel()


def webview2_installed():
    """Check Microsoft's documented Evergreen Runtime registration (both scopes)."""
    if sys.platform != "win32":
        return False
    import winreg
    client = r"SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"
    for hive in (winreg.HKEY_CURRENT_USER, winreg.HKEY_LOCAL_MACHINE):
        for view in (winreg.KEY_WOW64_32KEY, winreg.KEY_WOW64_64KEY):
            try:
                with winreg.OpenKey(hive, client, 0, winreg.KEY_READ | view) as key:
                    version = winreg.QueryValueEx(key, "pv")[0]
                    if isinstance(version, str) and version and version != "0.0.0.0":
                        return True
            except OSError:
                pass
    return False


def main():
    multiprocessing.freeze_support()
    if sys.argv[1:] == ['--pet']:
        from pet import child_main
        return child_main()
    if len(sys.argv) > 1 and sys.argv[1] == "--smoke-discovery":
        return smoke_discovery(sys.argv[2:])
    if len(sys.argv) > 1 and sys.argv[1] == "--smoke-gui":
        return smoke_gui(sys.argv[2:])
    if len(sys.argv) > 1 and sys.argv[1] == "--backend":
        del sys.argv[1]
        import server
        return server.main()
    if sys.argv[1:] != ['--quit'] and not webview2_installed():
        message = (
            "Cockdex needs Microsoft Edge WebView2 Runtime.\n\n"
            "Install the Evergreen Runtime, then open Cockdex.exe again:\n"
            "https://developer.microsoft.com/microsoft-edge/webview2/\n\n"
            "Python is included; you do not need to install it."
        )
        if sys.platform == "win32":
            ctypes.windll.user32.MessageBoxW(None, message, "Cockdex", 0x10)
        elif sys.stderr:
            print(message, file=sys.stderr)
        return 1
    root = Path(__file__).resolve().parent
    if getattr(sys, "frozen", False):
        from desktop_launcher import main as launch_desktop
        return launch_desktop()
    runpy.run_path(str(root / "launcher.pyw"), run_name="__main__")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
