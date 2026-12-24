"""Bounded Win32 QA for the native Stats Monitor on an isolated desktop.

This intentionally launches the existing release executable on a private
desktop and never switches the user's desktop.  It exercises only window
semantics: show, close/reopen, resize, and the input click-through toggle.
The application source is not modified by this test.

Optional quota refresh regression (Pillow required, no build performed)::

    python -B tools/qa_stats_monitor.py --quota-refresh-regression \
        --output target/qa-stats-monitor-quota

Use CLAUDEX_STATS_QA_EXE to select an already-built executable. With no
arguments the existing lifecycle/control QA is unchanged. The optional mode
also creates one synthetic account in the temporary isolated profile, updates
its 5h balance 11 -> 88 -> 11, and requires the monitor's quota text pixels to
change and return exactly within 3s per update. This measures refresh latency
and raster round-trip, not OCR or composited backdrop/blur quality. All captures
target only the owned HWNDs on the verified non-input desktop; it is never
activated. Every invocation writes to a new timestamp/UUID subdirectory.
"""
from __future__ import annotations

import argparse
import ctypes as c
import hashlib
import json
import os
import platform
import subprocess
import tempfile
import time
import uuid
from ctypes import wintypes as w
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
EXE = Path(os.environ.get("CLAUDEX_STATS_QA_EXE", ROOT / "target" / "release" / "claudex-native-ui.exe"))
OUT = ROOT / "target" / "qa-stats-monitor"

CREATE_UNICODE_ENVIRONMENT = 0x00000400
CREATE_NO_WINDOW = 0x08000000
WAIT_OBJECT_0 = 0
WAIT_TIMEOUT = 0x102
WM_CLOSE = 0x0010
WM_LBUTTONDOWN = 0x0201
WM_LBUTTONUP = 0x0202
MK_LBUTTON = 0x0001
SMTO_ABORTIFHUNG = 0x0002
GWL_EXSTYLE = -20
WS_EX_LAYERED = 0x00080000
WS_EX_TRANSPARENT = 0x00000020
WS_EX_NOACTIVATE = 0x08000000


class StartupInfo(c.Structure):
    _fields_ = [
        ("cb", w.DWORD),
        ("reserved", w.LPWSTR),
        ("desktop", w.LPWSTR),
        ("title", w.LPWSTR),
        ("values", w.DWORD * 8),
        ("show", w.WORD),
        ("size", w.WORD),
        ("bytes", c.c_void_p),
        ("stdin", w.HANDLE),
        ("stdout", w.HANDLE),
        ("stderr", w.HANDLE),
    ]


class ProcessInfo(c.Structure):
    _fields_ = [("process", w.HANDLE), ("thread", w.HANDLE), ("pid", w.DWORD), ("tid", w.DWORD)]


class MinMaxInfo(c.Structure):
    _fields_ = [(name, w.POINT) for name in ("reserved", "max_size", "max_position", "min_track", "max_track")]


def wait_until(predicate, timeout: float, label: str):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        value = predicate()
        if value:
            return value
        time.sleep(0.05)
    raise RuntimeError(f"timeout waiting for {label}")


def quota_fixture(fixture: Path):
    """Write synthetic sources only below the caller's TemporaryDirectory."""
    import sqlite3

    (fixture / ".codex").mkdir()
    (fixture / ".cockpit_tools").mkdir()
    (fixture / ".cockpit-smart-reset").mkdir()
    with sqlite3.connect(fixture / ".cockpit_tools/codex_accounts.sqlite") as db:
        db.execute("CREATE TABLE summaries(account_id TEXT)")
        db.execute("INSERT INTO summaries VALUES('safe-fixture')")
    db.close()

    def set_balance(value: int) -> None:
        path = fixture / ".cockpit-smart-reset/accounts_meta.json"
        temporary = path.with_suffix(".new")
        temporary.write_text(json.dumps({"accounts": {"safe-fixture": {
            "email": "quota@example.invalid",
            "usage_updated_at": time.time(),
            "hourly_percentage": value,
            "weekly_percentage": 92,
            "auth_checked_at": int(time.time()),
            "auth_http_status": 200,
            "auth_error": False,
        }}}), encoding="utf-8")
        temporary.replace(path)

    set_balance(11)
    return set_balance


def main() -> int:
    global OUT
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--quota-refresh-regression", action="store_true", help="Also assert synthetic 11/88/11 monitor quota pixel refreshes within 3s each")
    parser.add_argument("--output", type=Path, default=OUT, help="Output parent; a fresh timestamp/UUID directory is always created")
    args = parser.parse_args()
    OUT = args.output
    OUT = OUT / (time.strftime("%Y%m%d-%H%M%S") + "-" + uuid.uuid4().hex[:6])
    OUT.mkdir(parents=True, exist_ok=False)
    if not EXE.is_file():
        raise FileNotFoundError(EXE)
    user = c.WinDLL("user32", use_last_error=True)
    kernel = c.WinDLL("kernel32", use_last_error=True)
    dwm = c.WinDLL("dwmapi", use_last_error=True)
    dwm.DwmGetWindowAttribute.argtypes = [w.HWND, w.DWORD, c.c_void_p, w.DWORD]
    # Use physical Win32 pixels consistently with Slint's per-monitor HWND.
    # Without this, caller-side DPI virtualization can disguise clipping.
    user.SetProcessDpiAwarenessContext.argtypes = [w.HANDLE]
    user.SetProcessDpiAwarenessContext(w.HANDLE(-4))
    user.CreateDesktopW.restype = w.HANDLE
    user.EnumDesktopWindows.argtypes = [w.HANDLE, c.c_void_p, w.LPARAM]
    user.GetWindowTextLengthW.argtypes = [w.HWND]
    user.GetClassNameW.argtypes = [w.HWND, w.LPWSTR, c.c_int]
    user.ClientToScreen.argtypes = [w.HWND, c.POINTER(w.POINT)]
    user.GetWindowTextW.argtypes = [w.HWND, w.LPWSTR, c.c_int]
    user.GetWindowThreadProcessId.argtypes = [w.HWND, c.POINTER(w.DWORD)]
    user.GetClientRect.argtypes = [w.HWND, c.POINTER(w.RECT)]
    user.GetWindowRect.argtypes = [w.HWND, c.POINTER(w.RECT)]
    user.GetWindowLongPtrW.argtypes = [w.HWND, c.c_int]
    user.GetWindowLongPtrW.restype = c.c_longlong
    user.SetWindowPos.argtypes = [w.HWND, w.HWND, c.c_int, c.c_int, c.c_int, c.c_int, w.UINT]
    user.PostMessageW.argtypes = [w.HWND, w.UINT, w.WPARAM, w.LPARAM]
    user.SendMessageTimeoutW.argtypes = [w.HWND, w.UINT, w.WPARAM, w.LPARAM, w.UINT, w.UINT, c.POINTER(w.DWORD)]
    kernel.CreateProcessW.argtypes = [w.LPCWSTR, w.LPWSTR, c.c_void_p, c.c_void_p, w.BOOL, w.DWORD, c.c_void_p, w.LPCWSTR, c.POINTER(StartupInfo), c.POINTER(ProcessInfo)]
    kernel.WaitForSingleObject.argtypes = [w.HANDLE, w.DWORD]
    kernel.TerminateProcess.argtypes = [w.HANDLE, w.UINT]
    kernel.CloseHandle.argtypes = [w.HANDLE]
    user.CloseDesktop.argtypes = [w.HANDLE]

    result: dict[str, object] = {
        "exe": str(EXE),
        "exe_sha256": hashlib.sha256(EXE.read_bytes()).hexdigest(),
        "checks": [],
        "pass_scope": "Native monitor lifecycle, controls and mandatory no-sampling on a non-input desktop. Run monitor_probe separately for real composited pixels.",
        "quota_refresh_regression_enabled": args.quota_refresh_regression,
    }
    composition_enabled = w.BOOL()
    composition_hr = dwm.DwmIsCompositionEnabled(c.byref(composition_enabled))
    import winreg
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize") as personalize:
            transparency_enabled = winreg.QueryValueEx(personalize, "EnableTransparency")[0]
    except OSError:
        transparency_enabled = None
    result["compositor_environment"] = {
        "windows_version": platform.version(),
        "dwm_composition_enabled": bool(composition_enabled.value) if composition_hr == 0 else None,
        "dwm_query_hresult": composition_hr,
        "user_transparency_preference": transparency_enabled,
        "remote_session": bool(user.GetSystemMetrics(0x1000)),
    }
    desktop_name = "ClaudexQA-Stats-" + uuid.uuid4().hex
    desktop = user.CreateDesktopW(desktop_name, None, None, 0, 0x01FF, None)
    if not desktop:
        raise c.WinError(c.get_last_error())
    input_desktop = w.BOOL()
    if not user.GetUserObjectInformationW(w.HANDLE(desktop), 6, c.byref(input_desktop), 4, None) or input_desktop.value:
        user.CloseDesktop(desktop)
        raise RuntimeError("QA requires a verified non-input desktop")
    info = StartupInfo()
    proc = ProcessInfo()
    info.cb = c.sizeof(info)
    info.desktop = desktop_name
    with tempfile.TemporaryDirectory(prefix="claudex-stats-monitor-") as fixture:
        set_balance = quota_fixture(Path(fixture)) if args.quota_refresh_regression else None
        probe = Path(fixture) / "blur-probe.json"
        env = dict(os.environ)
        env.update(
            CODEX_HOME=str(Path(fixture) / ".codex"),
            CLAUDEX_PAIRING_KEY="",
            CLAUDEX_TEST_HOME=fixture,
            LOCALAPPDATA=fixture,
            CLAUDEX_NATIVE_FIXTURE="1",
            CLAUDEX_BLUR_PROBE_PATH=str(probe),
        )
        env_block = c.create_unicode_buffer("\0".join(f"{k}={v}" for k, v in sorted(env.items())) + "\0\0")
        cmd = c.create_unicode_buffer(f'"{EXE}" --smoke')

        def windows() -> dict[str, w.HWND]:
            found: dict[str, w.HWND] = {}

            @c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
            def callback(hwnd, _):
                pid = w.DWORD()
                user.GetWindowThreadProcessId(hwnd, c.byref(pid))
                if pid.value != proc.pid:
                    return True
                n = user.GetWindowTextLengthW(hwnd)
                title = c.create_unicode_buffer(max(1, n + 1))
                user.GetWindowTextW(hwnd, title, n + 1)
                if title.value in {"Claudex", "Claudex Stats"}:
                    found[title.value] = hwnd
                return True

            user.EnumDesktopWindows(desktop, callback, 0)
            return found

        def describe(hwnd: w.HWND) -> dict[str, object]:
            rect = w.RECT()
            client = w.RECT()
            user.GetWindowRect(hwnd, c.byref(rect))
            user.GetClientRect(hwnd, c.byref(client))
            origin = w.POINT()
            user.ClientToScreen(hwnd, c.byref(origin))
            nc = w.BOOL()
            nc_hr = dwm.DwmGetWindowAttribute(hwnd, 1, c.byref(nc), c.sizeof(nc))
            return {
                "hwnd": int(hwnd),
                "visible": bool(user.IsWindowVisible(hwnd)),
                "hung": bool(user.IsHungAppWindow(hwnd)),
                "outer": [rect.right - rect.left, rect.bottom - rect.top],
                "client": [client.right - client.left, client.bottom - client.top],
                "origin": [origin.x, origin.y],
                "exstyle": int(user.GetWindowLongPtrW(hwnd, GWL_EXSTYLE)),
                "style": int(user.GetWindowLongPtrW(hwnd, -16)),
                "dpi": int(user.GetDpiForWindow(hwnd)),
                "nc_rendering_enabled": bool(nc.value) if nc_hr == 0 else None,
            }

        def min_track(hwnd: w.HWND):
            data = MinMaxInfo()
            unused = w.DWORD()
            if not user.SendMessageTimeoutW(hwnd, 0x0024, 0, c.addressof(data), SMTO_ABORTIFHUNG, 1500, c.byref(unused)):
                raise c.WinError(c.get_last_error())
            return [data.min_track.x, data.min_track.y]

        def capture(hwnd: w.HWND, name: str):
            # PrintWindow targets our own off-desktop HWND; it never captures
            # the user's input desktop or switches a desktop.
            from PIL import Image
            gdi = c.WinDLL("gdi32", use_last_error=True)
            user.GetWindowDC.argtypes = [w.HWND]
            user.GetWindowDC.restype = w.HDC
            gdi.CreateCompatibleDC.argtypes = [w.HDC]
            gdi.CreateCompatibleDC.restype = w.HDC
            gdi.CreateCompatibleBitmap.argtypes = [w.HDC, c.c_int, c.c_int]
            gdi.CreateCompatibleBitmap.restype = w.HBITMAP
            gdi.SelectObject.argtypes = [w.HDC, w.HANDLE]
            gdi.SelectObject.restype = w.HANDLE
            user.PrintWindow.argtypes = [w.HWND, w.HDC, w.UINT]
            gdi.GetDIBits.argtypes = [w.HDC, w.HBITMAP, w.UINT, w.UINT, c.c_void_p, c.c_void_p, w.UINT]
            gdi.DeleteObject.argtypes = [w.HANDLE]
            gdi.DeleteDC.argtypes = [w.HDC]
            user.ReleaseDC.argtypes = [w.HWND, w.HDC]
            class Header(c.Structure):
                _fields_ = [("size", w.DWORD), ("width", w.LONG), ("height", w.LONG), ("planes", w.WORD), ("bpp", w.WORD), ("compression", w.DWORD), ("image_size", w.DWORD), ("xppm", w.LONG), ("yppm", w.LONG), ("used", w.DWORD), ("important", w.DWORD)]
            width, height = describe(hwnd)["outer"]
            dc = user.GetWindowDC(hwnd)
            mem = gdi.CreateCompatibleDC(dc)
            bmp = gdi.CreateCompatibleBitmap(dc, width, height)
            old = gdi.SelectObject(mem, bmp)
            try:
                ok = bool(user.PrintWindow(hwnd, mem, 2))
                header = Header(c.sizeof(Header), width, -height, 1, 32, 0, width * height * 4, 0, 0, 0, 0)
                pixels = c.create_string_buffer(width * height * 4)
                gdi.GetDIBits(mem, bmp, 0, height, pixels, c.byref(header), 0)
                img = Image.frombuffer("RGB", (width, height), pixels.raw, "raw", "BGRX", 0, 1)
                path = OUT / (name + ".png")
                img.save(path)
                return {"path": str(path), "printwindow": ok, "extrema": img.getextrema()}
            finally:
                gdi.SelectObject(mem, old)
                gdi.DeleteObject(bmp)
                gdi.DeleteDC(mem)
                user.ReleaseDC(hwnd, dc)

        def add_check(name: str, ok: bool, details: object) -> None:
            result["checks"].append({"name": name, "ok": bool(ok), "details": details})
            if not ok:
                raise AssertionError(f"{name}: {details}")

        def exercise_quota_refresh(main_hwnd: w.HWND, monitor_hwnd: w.HWND) -> None:
            from PIL import Image

            assert set_balance is not None

            def field(path):
                # Same first quota-value crop as monitor-refresh.py: relative
                # physical coordinates scale with the initial monitor/DPI.
                with Image.open(path) as image:
                    width, height = image.size
                    bounds = (round(width * .035), round(height * .19),
                              round(width * .24), round(height * .25))
                    return image.convert("RGB").crop(bounds).copy(), bounds

            baseline, bounds = field(OUT / "monitor-initial.png")
            current = baseline
            result["quota_refresh_regression"] = {
                "balances": [11, 88, 11],
                "deadline_ms": 3000,
                "crop_bounds_physical": bounds,
                "baseline_sha256": hashlib.sha256(baseline.tobytes()).hexdigest(),
                "interpretation": "First quota text pixels change and return exactly; no OCR or backdrop sampling",
            }
            add_check("quota-baseline-capture", bool(result["screenshots"][0]["printwindow"])
                      and any(low != high for low, high in baseline.getextrema()),
                      {"bounds": bounds, "extrema": baseline.getextrema()})
            result["screenshots"].append(capture(main_hwnd, "sidebar-before"))
            for amount in (88, 11):
                start = time.monotonic()
                set_balance(amount)
                last_capture = None

                def refreshed():
                    nonlocal last_capture
                    last_capture = capture(monitor_hwnd, f"balance-{amount}")
                    if not last_capture["printwindow"]:
                        raise RuntimeError("PrintWindow failed for the owned fixture monitor")
                    crop, next_bounds = field(last_capture["path"])
                    if next_bounds != bounds:
                        raise RuntimeError("Fixture monitor geometry changed during quota sampling")
                    if (current.tobytes() != crop.tobytes()
                            and (amount == 88 or baseline.tobytes() == crop.tobytes())):
                        return crop
                    return None

                try:
                    updated = wait_until(refreshed, 3, f"fixture balance {amount}")
                except Exception as error:
                    add_check(f"balance-{amount}", False,
                              {"elapsed_ms": round(1000 * (time.monotonic() - start)),
                               "error": str(error), "last_capture": last_capture})
                    raise
                elapsed = round(1000 * (time.monotonic() - start))
                current = updated
                result["screenshots"].append(last_capture)
                result["screenshots"].append(capture(main_hwnd, f"sidebar-{amount}"))
                add_check(f"balance-{amount}", elapsed < 3000,
                          {"elapsed_ms": elapsed,
                           "roundtrip_match": current.tobytes() == baseline.tobytes(),
                           "quota_pixels_sha256": hashlib.sha256(current.tobytes()).hexdigest()})

        def backdrop_hosts():
            found = []
            @c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
            def callback(hwnd, _):
                pid = w.DWORD()
                user.GetWindowThreadProcessId(hwnd, c.byref(pid))
                if pid.value == proc.pid:
                    cls = c.create_unicode_buffer(96)
                    user.GetClassNameW(hwnd, cls, len(cls))
                    if cls.value == "ClaudexPhysicalPixelBackdrop":
                        found.append(describe(hwnd))
                return True
            user.EnumDesktopWindows(desktop, callback, 0)
            return found

        def read_probe():
            try:
                return json.loads(probe.read_text("utf-8"))
            except (OSError, ValueError):
                return None

        def exercise_blur():
            initial = wait_until(read_probe, 4, "initial compositor response")
            samples = [initial]
            result["blur_pixel_ab"] = {
                "samples": samples,
                "backdrop_spatial_blur_verified": False,
                "status": "COMPOSED_PIXELS_NOT_MEASURED",
                "limitation": "PrintWindow does not include the desktop composition behind this private window."
            }
            add_check("gaussian-backend", initial["result"] == "windows-region-finite-gaussian-approximation", initial)
            for x in (138, 212):
                previous = samples[-1]["radius"]
                click(monitor_hwnd, round(x * scale), round(171 * scale))
                sample = wait_until(lambda: (p if (p := read_probe()) and
                    abs(p["radius"] - previous) > 5 else None), 3, f"blur slider at {x}")
                samples.append(sample)
            add_check("radius-independent-of-opacity", all(
                p["result"] == "windows-region-finite-gaussian-approximation" and p["alpha_percent"] == initial["alpha_percent"]
                for p in samples) and samples[1]["radius"] < samples[2]["radius"], samples)
            hosts = backdrop_hosts()
            add_check("inactive-desktop-no-exposed-backdrop", len(hosts) == 1 and not hosts[0]["visible"]
                      and all(p["deferred_inactive_desktop"] for p in samples), hosts)

        try:
            if not kernel.CreateProcessW(str(EXE), cmd, None, None, False, CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT, env_block, str(EXE.parent), c.byref(info), c.byref(proc)):
                raise c.WinError(c.get_last_error())
            result["pid"] = int(proc.pid)
            ws = wait_until(lambda: (wmap if {"Claudex", "Claudex Stats"} <= (wmap := windows()).keys()
                and all(user.IsWindowVisible(h) for h in wmap.values()) else None), 30, "visible main and Stats Monitor windows")
            add_check("windows-visible", all(describe(v)["visible"] for v in ws.values()), {k: describe(v) for k, v in ws.items()})
            main_hwnd = ws["Claudex"]
            monitor_hwnd = ws["Claudex Stats"]
            add_check("monitor-initially-visible", True, describe(monitor_hwnd))
            time.sleep(0.6)
            result["screenshots"] = [capture(monitor_hwnd, "monitor-initial")]
            if args.quota_refresh_regression:
                exercise_quota_refresh(main_hwnd, monitor_hwnd)

            # Win32 SetWindowPos takes the outer frame while Slint's preferred
            # size is the client area. Preserve the observed frame delta so the
            # assertions exercise the actual Slint content dimensions.
            initial = describe(monitor_hwnd)
            frame_w = initial["outer"][0] - initial["client"][0]
            frame_h = initial["outer"][1] - initial["client"][1]
            add_check("frameless-client", frame_w == 0 and frame_h == 0 and not initial["style"] & 0x00C00000, initial)
            scale = user.GetDpiForWindow(monitor_hwnd) / 96.0
            preferred = [round(360 * scale), round(336 * scale)]
            user.SetWindowPos(monitor_hwnd, None, 0, 0, preferred[0] + frame_w, preferred[1] + frame_h, 0x0010 | 0x0004 | 0x0002)
            time.sleep(0.25)
            resized = describe(monitor_hwnd)
            add_check("resize-preferred-360x336-logical", resized["client"] == preferred, resized)
            logical_min = [round(320 * scale), round(266 * scale)]
            user.SetWindowPos(monitor_hwnd, None, 0, 0, logical_min[0] + frame_w, logical_min[1] + frame_h, 0x0010 | 0x0004 | 0x0002)
            time.sleep(0.25)
            minimum = describe(monitor_hwnd)
            add_check("resize-minimum-input-320x266-logical", minimum["client"] == logical_min, minimum)
            result["screenshots"].append(capture(monitor_hwnd, "monitor-minimum"))

            first = wait_until(read_probe, 4, "first-show compositor response")
            result["first_show_probe"] = first
            print("first_show_probe", first, flush=True)
            first_hosts = wait_until(backdrop_hosts, 4, "first-show backdrop before any close")
            add_check("first-show-backdrop-deferred", first["result"] == "windows-region-finite-gaussian-approximation"
                      and first["deferred_inactive_desktop"] and len(first_hosts) == 1 and not first_hosts[0]["visible"], first)
            # WM_CLOSE is handled by the app as HideWindow; this must not destroy
            # the monitor object because the main toolbar reopens the same HWND.
            sent = w.DWORD()
            user.SendMessageTimeoutW(monitor_hwnd, WM_CLOSE, 0, 0, SMTO_ABORTIFHUNG, 1500, c.byref(sent))
            wait_until(lambda: not user.IsWindowVisible(monitor_hwnd), 5, "monitor hide after close")
            add_check("close-hides-monitor", True, describe(monitor_hwnd))

            def click(hwnd: w.HWND, x: int, y: int) -> None:
                lp = (y << 16) | (x & 0xFFFF)
                user.PostMessageW(hwnd, 0x0200, 0, lp)
                time.sleep(0.05)
                user.PostMessageW(hwnd, WM_LBUTTONDOWN, MK_LBUTTON, lp)
                user.PostMessageW(hwnd, WM_LBUTTONUP, 0, lp)

            client = w.RECT()
            user.GetClientRect(main_hwnd, c.byref(client))
            width = client.right - client.left
            # Desktop header has 14px right padding, 6px spacing and two 38px
            # monitor/pointer tools; monitor center is width-77, y=31.
            click(main_hwnd, int(width - 77 * scale), int(31 * scale))
            wait_until(lambda: user.IsWindowVisible(monitor_hwnd), 5, "monitor reopen")
            add_check("reopen-same-monitor-window", True, describe(monitor_hwnd))

            # Opening the monitor settings increases the native minimum track
            # size. Closing must return the compact minimum without clipping.
            mon_client = describe(monitor_hwnd)["client"]
            scale = user.GetDpiForWindow(monitor_hwnd) / 96.0
            click(monitor_hwnd, int(mon_client[0] - 88 * scale), int(24 * scale))
            expanded_min = wait_until(lambda: (v if (v := min_track(monitor_hwnd))[1] >= 346 * scale else None), 5, "expanded settings native minimum")
            add_check("settings-expanded-min-height", expanded_min[1] >= 346 * scale, expanded_min)
            time.sleep(0.25)
            result["screenshots"].append(capture(monitor_hwnd, "monitor-settings-expanded"))
            exercise_blur()
            mon_client = describe(monitor_hwnd)["client"]
            click(monitor_hwnd, int(mon_client[0] - 88 * scale), int(24 * scale))
            compact_min = wait_until(lambda: (v if (v := min_track(monitor_hwnd))[1] < expanded_min[1] else None), 5, "collapsed settings native minimum")
            add_check("settings-collapsed-min-height", compact_min[1] < expanded_min[1], compact_min)

            # Toggle input off through the main toolbar's pointer tool and verify
            # native click-through styles, then restore input for cleanup.
            before_off = describe(monitor_hwnd)
            click(main_hwnd, int(width - 33 * scale), int(31 * scale))
            wait_until(lambda: bool(describe(monitor_hwnd)["exstyle"] & (WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_NOACTIVATE)), 5, "input-disabled monitor styles")
            off = describe(monitor_hwnd)
            mask = WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_NOACTIVATE
            add_check("input-disabled-click-through", (off["exstyle"] & mask) == mask, {"window": off, "mask": mask})
            add_check("input-disabled-no-native-chrome", off["style"] & (0x00C00000 | 0x00040000) == 0 and off["nc_rendering_enabled"] is False and off["outer"] == off["client"], off)
            add_check("input-disabled-height-compact", before_off["client"][1] - off["client"][1] == round(34 * scale), {"before": before_off, "after": off})
            disabled_min = min_track(monitor_hwnd)
            add_check("input-disabled-native-min-height", disabled_min[1] < compact_min[1], {"input_enabled": compact_min, "input_disabled": disabled_min})
            result["screenshots"].append(capture(monitor_hwnd, "monitor-input-disabled"))
            click(main_hwnd, int(width - 33 * scale), int(31 * scale))
            wait_until(lambda: (describe(monitor_hwnd)["exstyle"] & mask) == 0, 5, "input-enabled monitor styles")
            add_check("input-enabled-restored", (describe(monitor_hwnd)["exstyle"] & mask) == 0, describe(monitor_hwnd))
            restored = describe(monitor_hwnd)
            add_check("input-enabled-size-restored", restored["client"] == before_off["client"] and not (restored["style"] & 0x00C00000) and restored["client"] == restored["outer"], {"before": before_off, "restored": restored})

            # Expanded settings disappear together with the toolbar on lock.
            # Restore only the toolbar: the list viewport must not jump or gain
            # the drawer's old blank space.
            mon_width = describe(monitor_hwnd)["client"][0]
            click(monitor_hwnd, int(mon_width - 88 * scale), int(24 * scale))
            wait_until(lambda: min_track(monitor_hwnd)[1] >= 346 * scale, 3, "settings expanded for lock")
            time.sleep(0.25)
            before_expanded = describe(monitor_hwnd)
            click(monitor_hwnd, int(mon_width - 56 * scale), int(24 * scale))
            wait_until(lambda: bool(describe(monitor_hwnd)["exstyle"] & WS_EX_TRANSPARENT), 3, "lock expanded monitor")
            expanded_off = describe(monitor_hwnd)
            add_check("input-disabled-height-expanded", before_expanded["client"][1] - expanded_off["client"][1] == round(114 * scale), {"before": before_expanded, "after": expanded_off})
            # The drawer has a real 180ms close animation. Capture the settled
            # frame, not the intentional intermediate collapsed viewport.
            time.sleep(0.3)
            result["screenshots"].append(capture(monitor_hwnd, "monitor-input-disabled-expanded"))
            for cycle in range(3):
                click(main_hwnd, int(width - 77 * scale), int(31 * scale))
                wait_until(lambda: not user.IsWindowVisible(monitor_hwnd), 3, "locked toolbar close")
                click(main_hwnd, int(width - 77 * scale), int(31 * scale))
                wait_until(lambda: user.IsWindowVisible(monitor_hwnd), 3, "locked toolbar reopen")
                time.sleep(0.1)
                cycle_window = describe(monitor_hwnd)
                add_check(f"locked-reopen-size-stable-{cycle + 1}", cycle_window["client"] == expanded_off["client"] and cycle_window["outer"] == cycle_window["client"], cycle_window)
            click(main_hwnd, int(width - 33 * scale), int(31 * scale))
            wait_until(lambda: not (describe(monitor_hwnd)["exstyle"] & WS_EX_TRANSPARENT), 3, "restore expanded monitor")
            time.sleep(0.35)
            expanded_restore = describe(monitor_hwnd)
            add_check("expanded-lock-restore-preserves-list", expanded_restore["client"][1] == expanded_off["client"][1] + round(34 * scale), {"locked": expanded_off, "restored": expanded_restore})

            for cycle in range(5):
                click(main_hwnd, int(width - 77 * scale), int(31 * scale))
                wait_until(lambda: not user.IsWindowVisible(monitor_hwnd), 3, "toolbar close")
                click(main_hwnd, int(width - 77 * scale), int(31 * scale))
                wait_until(lambda: user.IsWindowVisible(monitor_hwnd), 3, "toolbar reopen")
                add_check(f"toolbar-close-reopen-{cycle + 1}", not user.IsHungAppWindow(monitor_hwnd), describe(monitor_hwnd))

            mon_width = describe(monitor_hwnd)["client"][0]
            click(monitor_hwnd, int(mon_width - 24 * scale), int(24 * scale))
            wait_until(lambda: not user.IsWindowVisible(monitor_hwnd), 3, "in-content close control")
            add_check("content-close-hides-monitor", True, describe(monitor_hwnd))
            wait_until(lambda: not backdrop_hosts(), 3, "backdrop released after close")
            click(main_hwnd, int(width - 77 * scale), int(31 * scale))
            wait_until(lambda: user.IsWindowVisible(monitor_hwnd), 3, "reopen after content close")
            add_check("reopen-after-content-close", True, describe(monitor_hwnd))

            hosts = wait_until(backdrop_hosts, 3, "backdrop after reopen")
            add_check("one-deferred-backdrop-after-reopen", len(hosts) == 1 and not hosts[0]["visible"], hosts)

            result["native_chrome_while_input_disabled"] = {
                "caption_present": bool(off["style"] & 0x00C00000),
                "resize_frame_present": bool(off["style"] & 0x00040000),
                "note": "Pointer-routing evidence is native style flags; native chrome/shadow removal is verified by window style, equal outer/client geometry, DWM NC-rendering state, and settled own-HWND pixels. No physical input is injected onto the user's desktop.",
            }

            result["status"] = "PASS"
        except Exception as error:
            result["status"] = "FAIL"
            result["error"] = str(error)
            raise
        finally:
            if proc.process:
                kernel.TerminateProcess(proc.process, 0)
                result["process_terminal"] = kernel.WaitForSingleObject(proc.process, 5000) == WAIT_OBJECT_0
                kernel.CloseHandle(proc.thread)
                kernel.CloseHandle(proc.process)
            user.CloseDesktop(desktop)
            result["private_desktop_never_activated"] = True
            stamp = time.strftime("%Y%m%d-%H%M%S")
            out = OUT / f"stats-monitor-{stamp}.json"
            out.write_text(json.dumps(result, ensure_ascii=False, indent=2), encoding="utf-8")
            print(out)
            print(json.dumps(result, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except Exception as exc:
        print(f"FAIL: {exc}")
        raise
