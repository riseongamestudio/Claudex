"""Bounded notification-routing smoke on a never-activated private Win32 desktop.

No toast is sent and no physical input is synthesized. The fixture trigger calls
the application's real activation handler. Only a newly launched fixture process
and a dummy HWND on our private desktop are inspected/manipulated.
"""
from __future__ import annotations

import argparse
import ctypes as c
from ctypes import wintypes as w
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import time
import uuid

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "target" / "review330" / "notice"
CREATE_SUSPENDED = 0x4
CREATE_UNICODE_ENVIRONMENT = 0x400
CREATE_NO_WINDOW = 0x08000000
WAIT_OBJECT_0 = 0
STILL_ACTIVE = 259


class StartupInfo(c.Structure):
    _fields_ = [
        ("cb", w.DWORD), ("reserved", w.LPWSTR), ("desktop", w.LPWSTR),
        ("title", w.LPWSTR), ("values", w.DWORD * 8), ("show", w.WORD),
        ("size", w.WORD), ("bytes", c.c_void_p), ("stdin", w.HANDLE),
        ("stdout", w.HANDLE), ("stderr", w.HANDLE),
    ]


class ProcessInfo(c.Structure):
    _fields_ = [("process", w.HANDLE), ("thread", w.HANDLE), ("pid", w.DWORD), ("tid", w.DWORD)]


class BasicLimit(c.Structure):
    _fields_ = [
        ("process_time", c.c_longlong), ("job_time", c.c_longlong),
        ("flags", w.DWORD), ("min_working_set", c.c_size_t),
        ("max_working_set", c.c_size_t), ("active_processes", w.DWORD),
        ("affinity", c.c_size_t), ("priority", w.DWORD), ("scheduling", w.DWORD),
    ]


class ExtendedLimit(c.Structure):
    _fields_ = [
        ("basic", BasicLimit), ("io", c.c_ulonglong * 6),
        ("process_memory", c.c_size_t), ("job_memory", c.c_size_t),
        ("peak_process_memory", c.c_size_t), ("peak_job_memory", c.c_size_t),
    ]


def api():
    user = c.WinDLL("user32", use_last_error=True)
    kernel = c.WinDLL("kernel32", use_last_error=True)
    declarations = [
        (user, "CreateDesktopW", [w.LPCWSTR, w.LPCWSTR, c.c_void_p, w.DWORD, w.DWORD, c.c_void_p], w.HANDLE),
        (user, "CloseDesktop", [w.HANDLE], w.BOOL),
        (user, "GetThreadDesktop", [w.DWORD], w.HANDLE),
        (user, "GetUserObjectInformationW", [w.HANDLE, c.c_int, c.c_void_p, w.DWORD, c.POINTER(w.DWORD)], w.BOOL),
        (user, "EnumDesktopWindows", [w.HANDLE, c.c_void_p, w.LPARAM], w.BOOL),
        (user, "GetWindowThreadProcessId", [w.HWND, c.POINTER(w.DWORD)], w.DWORD),
        (user, "GetWindowTextW", [w.HWND, w.LPWSTR, c.c_int], c.c_int),
        (user, "IsWindowVisible", [w.HWND], w.BOOL),
        (user, "IsIconic", [w.HWND], w.BOOL),
        (user, "GetWindow", [w.HWND, w.UINT], w.HWND),
        (user, "GetForegroundWindow", [], w.HWND),
        (user, "CreateWindowExW", [w.DWORD, w.LPCWSTR, w.LPCWSTR, w.DWORD, c.c_int, c.c_int, c.c_int, c.c_int, w.HWND, w.HMENU, w.HINSTANCE, c.c_void_p], w.HWND),
        (user, "SetWindowPos", [w.HWND, w.HWND, c.c_int, c.c_int, c.c_int, c.c_int, w.UINT], w.BOOL),
        (user, "SetForegroundWindow", [w.HWND], w.BOOL),
        (user, "DestroyWindow", [w.HWND], w.BOOL),
        (user, "PeekMessageW", [c.POINTER(w.MSG), w.HWND, w.UINT, w.UINT, w.UINT], w.BOOL),
        (user, "TranslateMessage", [c.POINTER(w.MSG)], w.BOOL),
        (user, "DispatchMessageW", [c.POINTER(w.MSG)], c.c_ssize_t),
        (user, "PostMessageW", [w.HWND, w.UINT, w.WPARAM, w.LPARAM], w.BOOL),
        (kernel, "GetCurrentThreadId", [], w.DWORD),
        (kernel, "CreateProcessW", [w.LPCWSTR, w.LPWSTR, c.c_void_p, c.c_void_p, w.BOOL, w.DWORD, c.c_void_p, w.LPCWSTR, c.POINTER(StartupInfo), c.POINTER(ProcessInfo)], w.BOOL),
        (kernel, "WaitForSingleObject", [w.HANDLE, w.DWORD], w.DWORD),
        (kernel, "GetExitCodeProcess", [w.HANDLE, c.POINTER(w.DWORD)], w.BOOL),
        (kernel, "TerminateProcess", [w.HANDLE, w.UINT], w.BOOL),
        (kernel, "CloseHandle", [w.HANDLE], w.BOOL),
        (kernel, "CreateJobObjectW", [c.c_void_p, w.LPCWSTR], w.HANDLE),
        (kernel, "SetInformationJobObject", [w.HANDLE, c.c_int, c.c_void_p, w.DWORD], w.BOOL),
        (kernel, "AssignProcessToJobObject", [w.HANDLE, w.HANDLE], w.BOOL),
        (kernel, "ResumeThread", [w.HANDLE], w.DWORD),
        (kernel, "TerminateJobObject", [w.HANDLE, w.UINT], w.BOOL),
    ]
    for dll, name, args, result in declarations:
        function = getattr(dll, name)
        function.argtypes, function.restype = args, result
    return user, kernel


def save(path: Path, data):
    temporary = path.with_suffix(".tmp")
    temporary.write_text(json.dumps(data, ensure_ascii=False, indent=2), encoding="utf-8")
    temporary.replace(path)


def spawn(kernel, executable, args, desktop, env, cwd, suspended=False):
    startup, process = StartupInfo(), ProcessInfo()
    startup.cb, startup.desktop = c.sizeof(startup), desktop
    command = c.create_unicode_buffer(subprocess.list2cmdline([str(executable), *args]))
    block = c.create_unicode_buffer("\0".join(f"{key}={value}" for key, value in sorted(env.items())) + "\0\0")
    flags = CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT | (CREATE_SUSPENDED if suspended else 0)
    if not kernel.CreateProcessW(str(executable), command, None, None, False, flags, block, str(cwd), c.byref(startup), c.byref(process)):
        raise c.WinError(c.get_last_error())
    return process


def worker(args):
    user, kernel = api()
    run = Path(args.run)
    result = {"status": "FAIL", "checks": [], "desktop": args.desktop,
              "private_desktop_never_activated": True, "notification_sent": False,
              "scope": "Fixture selection and native window raising only; no live toast or live desktop interaction."}
    process, dummy = ProcessInfo(), None
    deadline = time.monotonic() + args.timeout
    main_hwnd = None

    def check(name, condition, details):
        result["checks"].append({"name": name, "ok": bool(condition), "details": details})
        if not condition:
            raise AssertionError(f"{name}: {details}")

    def pump():
        message = w.MSG()
        while user.PeekMessageW(c.byref(message), None, 0, 0, 1):
            user.TranslateMessage(c.byref(message))
            user.DispatchMessageW(c.byref(message))

    def wait(predicate, label):
        while time.monotonic() < deadline:
            pump()
            value = predicate()
            if value:
                return value
            time.sleep(0.04)
        raise TimeoutError(f"global {args.timeout}s bound reached waiting for {label}")

    def windows():
        found = []

        @c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
        def visit(hwnd, _):
            pid = w.DWORD()
            user.GetWindowThreadProcessId(hwnd, c.byref(pid))
            title = c.create_unicode_buffer(256)
            user.GetWindowTextW(hwnd, title, len(title))
            found.append({"hwnd": int(hwnd), "pid": pid.value, "title": title.value,
                          "visible": bool(user.IsWindowVisible(hwnd)), "iconic": bool(user.IsIconic(hwnd))})
            return True

        # The first poll can precede winit creating any windows. An empty
        # desktop returns FALSE without setting an error in this case.
        c.set_last_error(0)
        if not user.EnumDesktopWindows(desktop, visit, 0) and c.get_last_error():
            raise c.WinError(c.get_last_error())
        return found

    def above(first, second):
        # GW_HWNDPREV walks toward the top of the same desktop's z-order.
        seen, current = set(), user.GetWindow(second, 3)
        while current and int(current) not in seen:
            if int(current) == int(first):
                return True
            seen.add(int(current))
            current = user.GetWindow(current, 3)
        return False

    def snapshot():
        private = windows()
        foreground = int(user.GetForegroundWindow() or 0)
        return {"private_windows": private, "foreground_hwnd": foreground,
                "foreground_on_private_desktop": foreground in {row["hwnd"] for row in private},
                "main_above_dummy": bool(main_hwnd and dummy and above(main_hwnd, dummy)),
                "dummy_above_main": bool(main_hwnd and dummy and above(dummy, main_hwnd))}

    try:
        desktop = user.GetThreadDesktop(kernel.GetCurrentThreadId())
        name, needed = c.create_unicode_buffer(256), w.DWORD()
        if not user.GetUserObjectInformationW(desktop, 2, name, c.sizeof(name), c.byref(needed)):
            raise c.WinError(c.get_last_error())
        check("worker-bound-to-private-desktop", name.value == args.desktop and name.value.startswith("ClaudexQA-Notice-"), name.value)
        fixture = run / "fixture"
        fixture.mkdir()
        env = dict(os.environ)
        env.update(CODEX_HOME=str(fixture / ".codex"), CLAUDEX_PAIRING_KEY="",
                   CLAUDEX_TEST_HOME=str(fixture), LOCALAPPDATA=str(fixture), APPDATA=str(fixture),
                   CLAUDEX_NATIVE_FIXTURE="1", CLAUDEX_NOTICE_PROBE_PATH=str(run / "activation.json"),
                   CLAUDEX_NOTICE_TRIGGER_PATH=str(run / "activate.trigger"))
        result["exe"] = str(args.exe)
        result["exe_sha256"] = hashlib.sha256(Path(args.exe).read_bytes()).hexdigest()
        result["command"] = [args.exe, "--smoke", "--notice-activation-smoke"]
        process = spawn(kernel, args.exe, result["command"][1:], args.desktop, env, fixture)
        result["app_pid"] = process.pid

        def find_main():
            return next((row["hwnd"] for row in windows() if row["pid"] == process.pid
                         and row["title"] == "Claudex" and row["visible"] and not row["iconic"]), None)

        main_hwnd = wait(find_main, "shown fixture main window")
        # Give initial Slint show/focus work a chance to settle before obscuring.
        for _ in range(10):
            pump()
            time.sleep(0.04)
        dummy = user.CreateWindowExW(0, "STATIC", "Claudex private notice foreground", 0x10CF0000,
                                     80, 80, 500, 300, None, None, None, None)
        if not dummy:
            raise c.WinError(c.get_last_error())
        if not user.SetWindowPos(dummy, None, 0, 0, 0, 0, 0x0001 | 0x0002 | 0x0040):
            raise c.WinError(c.get_last_error())
        result["dummy_set_foreground_return"] = bool(user.SetForegroundWindow(dummy))
        wait(lambda: above(dummy, main_hwnd), "dummy above shown main window")
        result["before_trigger"] = snapshot()
        check("main-initially-behind-private-dummy", result["before_trigger"]["dummy_above_main"], result["before_trigger"])
        (run / "activate.trigger").write_text("abook-lead\n", encoding="utf-8")

        def activated():
            try:
                receipt = json.loads((run / "activation.json").read_text(encoding="utf-8-sig"))
            except (OSError, ValueError):
                return None
            result["application_receipt"] = receipt
            return receipt if receipt.get("selected_id") == "abook-lead" and above(main_hwnd, dummy) else None

        wait(activated, "activation selects abook-lead and raises main above dummy")
        result["after_trigger"] = snapshot()
        check("notice-selects-exact-fixture", result["application_receipt"]["selected_id"] == "abook-lead", result["application_receipt"])
        check("notice-raises-main-native-z-order", result["after_trigger"]["main_above_dummy"] and user.IsWindowVisible(main_hwnd)
              and not user.IsIconic(main_hwnd), result["after_trigger"])
        before, after = result["before_trigger"], result["after_trigger"]
        result["foreground_assertion_usable"] = before["foreground_hwnd"] == int(dummy)
        if result["foreground_assertion_usable"]:
            check("notice-foreground-on-private-desktop", after["foreground_hwnd"] == int(main_hwnd), after["foreground_hwnd"])
        else:
            result["foreground_limitation"] = "GetForegroundWindow did not identify our private dummy on the non-input desktop. Native z-order transition is asserted; input-desktop focus is not claimed."
        result["status"] = "PASS"
    except BaseException as error:
        import traceback
        result["traceback"] = traceback.format_exc()
        result["error"] = f"{type(error).__name__}: {error}"
        if main_hwnd:
            result["failure_windows"] = snapshot()
    finally:
        if process.process:
            if main_hwnd:
                user.PostMessageW(main_hwnd, 0x0010, 0, 0)
            if kernel.WaitForSingleObject(process.process, 1200) != WAIT_OBJECT_0:
                result["fixture_process_terminated_for_cleanup"] = bool(kernel.TerminateProcess(process.process, 0))
            result["fixture_process_terminal"] = kernel.WaitForSingleObject(process.process, 3000) == WAIT_OBJECT_0
            kernel.CloseHandle(process.thread)
            kernel.CloseHandle(process.process)
        if dummy:
            user.DestroyWindow(dummy)
        save(run / "receipt.json", result)
    return 0 if result["status"] == "PASS" and result.get("fixture_process_terminal") else 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", type=lambda value: str(Path(value).resolve()), default=str(ROOT / "target" / "release" / "claudex-native-ui.exe"))
    parser.add_argument("--timeout", type=float, default=35)
    parser.add_argument("--private-worker", action="store_true", help=argparse.SUPPRESS)
    parser.add_argument("--desktop", help=argparse.SUPPRESS)
    parser.add_argument("--run", help=argparse.SUPPRESS)
    args = parser.parse_args()
    if os.name != "nt":
        parser.error("Windows only")
    if not 5 <= args.timeout <= 90:
        parser.error("--timeout must be between 5 and 90 seconds")
    if args.private_worker:
        return worker(args)
    user, kernel = api()
    run = OUT / (time.strftime("%Y%m%d-%H%M%S") + "-" + uuid.uuid4().hex[:6])
    run.mkdir(parents=True)
    desktop_name = "ClaudexQA-Notice-" + uuid.uuid4().hex
    desktop, job, process = None, None, ProcessInfo()
    outer = {"desktop": desktop_name, "never_switched_desktop": True, "status": "FAIL"}
    try:
        if not Path(args.exe).is_file():
            raise FileNotFoundError(args.exe)
        desktop = user.CreateDesktopW(desktop_name, None, None, 0, 0x01FF, None)
        if not desktop:
            raise c.WinError(c.get_last_error())
        job = kernel.CreateJobObjectW(None, None)
        limits = ExtendedLimit()
        limits.basic.flags = 0x2000  # KILL_ON_JOB_CLOSE, for this new fixture tree only.
        if not job or not kernel.SetInformationJobObject(job, 9, c.byref(limits), c.sizeof(limits)):
            raise c.WinError(c.get_last_error())
        process = spawn(kernel, sys.executable, [str(Path(__file__).resolve()), "--private-worker", "--desktop", desktop_name,
                        "--run", str(run), "--exe", args.exe, "--timeout", str(args.timeout)], desktop_name, os.environ, ROOT, suspended=True)
        outer["worker_pid"] = process.pid
        if not kernel.AssignProcessToJobObject(job, process.process):
            raise c.WinError(c.get_last_error())
        if kernel.ResumeThread(process.thread) == 0xFFFFFFFF:
            raise c.WinError(c.get_last_error())
        if kernel.WaitForSingleObject(process.process, int((args.timeout + 8) * 1000)) != WAIT_OBJECT_0:
            raise TimeoutError("private worker exceeded outer hard bound")
        code = w.DWORD(STILL_ACTIVE)
        kernel.GetExitCodeProcess(process.process, c.byref(code))
        outer["worker_exit_code"] = code.value
        outer["status"] = "PASS" if code.value == 0 else "FAIL"
    except BaseException as error:
        outer["error"] = f"{type(error).__name__}: {error}"
    finally:
        if job:
            outer["fixture_job_cleanup_requested"] = bool(kernel.TerminateJobObject(job, 0))
        if process.process:
            if kernel.WaitForSingleObject(process.process, 0) != WAIT_OBJECT_0:
                kernel.TerminateProcess(process.process, 1)
            outer["worker_terminal"] = kernel.WaitForSingleObject(process.process, 3000) == WAIT_OBJECT_0
            kernel.CloseHandle(process.thread)
            kernel.CloseHandle(process.process)
        if job:
            kernel.CloseHandle(job)
        if desktop:
            outer["private_desktop_closed"] = bool(user.CloseDesktop(desktop))
        if not (run / "receipt.json").exists():
            save(run / "receipt.json", {"status": "FAIL", "error": outer.get("error", "private worker failed before receipt"), "outer": outer})
        save(run / "controller.json", outer)
        print(run / "receipt.json")
        print(json.dumps(outer))
    return 0 if outer["status"] == "PASS" else 1


if __name__ == "__main__":
    raise SystemExit(main())
