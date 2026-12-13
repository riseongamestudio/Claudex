"""Cockdex: native Windows window hosting WebView2, never a browser tab."""
import ctypes
import json
import logging
from logging.handlers import RotatingFileHandler
import os
import multiprocessing
from pathlib import Path
from queue import Empty, Queue
from urllib.parse import urlsplit, parse_qs, urlencode
import socket
import secrets
import subprocess
import sys
import threading
import time
import urllib.request

HERE = Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))
from app_paths import app_data, migrate_app_data
URL = "http://127.0.0.1:8765/"
APP_DATA = app_data()


def listening():
    with socket.socket() as probe:
        probe.settimeout(0.3)
        return probe.connect_ex(("127.0.0.1", 8765)) == 0


def healthy():
    try:
        with urllib.request.urlopen(URL, timeout=2) as response:
            if response.status != 200:
                return False
            header = response.read(1024)
            return b"<title>Cockdex</title>" in header or b"<title>Codex Cockpit</title>" in header
    except (OSError, ValueError):
        return False


def start_server():
    if listening():
        if not healthy():
            raise RuntimeError("Cổng 8765 đang được một ứng dụng khác sử dụng.")
        return
    process = spawn_backend()
    deadline = time.monotonic() + 20
    while time.monotonic() < deadline:
        if process.poll() is not None:
            break
        if healthy():
            return process
        time.sleep(0.15)
    raise RuntimeError("Cockdex chưa khởi động được. Hãy mở lại ứng dụng.")


def spawn_backend():
    runner = Path(sys.executable)
    if runner.name.lower() == "python.exe":
        runner = runner.with_name("pythonw.exe")
    command = ([str(runner), "--backend", "--port", "8765"] if getattr(sys, 'frozen', False)
               else [str(runner), "-I", str(HERE / "server.py"), "--port", "8765"])
    return subprocess.Popen(
        command,
        cwd=str(HERE), creationflags=0x00000008 | 0x00000200 | 0x08000000,
        close_fds=True, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    )


class BackendRecovery:
    """Observe only our own server handle. Never use a network timeout as proof of exit."""

    def __init__(self, process, actions):
        self.actions = actions
        self.process = process
        self.failures = 0
        self.started = time.monotonic()
        if process is not None:
            self.watch(process)

    def watch(self, process):
        def wait_for_exit():
            if process.wait() != 0:
                self.actions.put(('backend_failed', process))
        threading.Thread(target=wait_for_exit, daemon=True, name='cockdex-backend-wait').start()

    def failed(self, process):
        if process is not self.process or process is None:
            return
        self.process = None
        if time.monotonic() - self.started >= 60:
            self.failures = 0
        self.retry()

    def retry(self):
        self.failures += 1
        delay = min(60, 2 ** min(6, self.failures - 1))
        logging.warning('Backend unavailable, retrying in %ds', delay)
        timer = threading.Timer(delay, self.actions.put, args=(('backend_retry', self.failures),))
        timer.daemon = True
        timer.start()

    def recover(self, attempt):
        if self.process is not None or attempt != self.failures:
            return
        if listening():
            # An independent owner may already have reclaimed the port.
            return
        try:
            self.process = spawn_backend()
        except OSError:
            logging.exception('Could not restart Cockdex backend')
            self.retry()
            return
        self.started = time.monotonic()
        self.watch(self.process)


def launch_url():
    if len(sys.argv) > 1:
        uri = urlsplit(sys.argv[1])
        if uri.scheme in {'cockdex', 'codexpoolmonitor'} and uri.netloc == 'settings':
            try:
                query = parse_qs(uri.query, max_num_fields=2)
            except ValueError:
                return URL
            section = query.get('section', [''])[0]
            if section not in {'pet', 'pair'}:
                return URL
            target = {'settings': section}
            request = query.get('request', [''])[0]
            if section == 'pair' and len(request) == 64 and all(char in '0123456789abcdef' for char in request):
                target['pair_request'] = request
            return URL + '#' + urlencode(target)
        if uri.scheme in {'cockdex', 'codexpoolmonitor'} and uri.netloc == 'request':
            query = parse_qs(uri.query, max_num_fields=3)
            thread = query.get('thread', [''])[0]
            import uuid
            try:
                uuid.UUID(thread)
            except ValueError:
                return URL
            if query.get('view', [''])[0] == 'session':
                return URL + '#' + urlencode({'s': thread})
            return URL + '#' + urlencode({'control': thread, 'request': query.get('request', [''])[0][:100]})
    return URL


def launch_background(settings_folder):
    """Apply saved visibility to fresh and existing ordinary app launches.

    Explicit navigation/tray Open still shows a window. A first manual launch
    with no settings remains visible so the user can configure/pair the app.
    """
    if launch_url() != URL or '--show' in sys.argv[1:]:
        return False
    if '--background' in sys.argv[1:]:
        return True
    from desktop import StartupPreference
    return not StartupPreference.read_show_window(settings_folder, default=True)


def register_protocol():
    import winreg
    runner = Path(sys.executable)
    if not getattr(sys, 'frozen', False) and runner.name.lower() == 'python.exe':
        runner = runner.with_name('pythonw.exe')
    command = ('"' + str(runner) + '" "%1"' if getattr(sys, 'frozen', False)
               else '"' + str(runner) + '" "' + str(HERE / 'launcher.pyw') + '" "%1"')
    # Keep already-delivered legacy notifications actionable during the upgrade.
    for scheme in ('cockdex', 'codexpoolmonitor'):
        with winreg.CreateKey(winreg.HKEY_CURRENT_USER, 'Software\\Classes\\' + scheme) as key:
            winreg.SetValueEx(key, '', 0, winreg.REG_SZ, 'URL:Cockdex')
            winreg.SetValueEx(key, 'URL Protocol', 0, winreg.REG_SZ, '')
        with winreg.CreateKey(winreg.HKEY_CURRENT_USER, 'Software\\Classes\\' + scheme + '\\shell\\open\\command') as key:
            winreg.SetValueEx(key, '', 0, winreg.REG_SZ, command)


def desktop_pet(resume=False):
    """Tie pet visibility to the desktop lifecycle without changing its setting."""
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    origin = URL.rstrip('/')
    def call(route, body=None, cookie='', csrf=''):
        headers = {'Origin': origin}
        if body is not None:
            headers['Content-Type'] = 'application/json'
        if cookie:
            headers['Cookie'] = cookie
        if csrf:
            headers['X-Monitor-CSRF'] = csrf
        request = urllib.request.Request(origin + '/api/control/' + route,
                                         data=None if body is None else json.dumps(body).encode(), headers=headers)
        with opener.open(request, timeout=2) as response:
            return json.load(response), response.headers
    try:
        auth, headers = call('login', {})
        cookie = headers['Set-Cookie'].split(';')[0]
        if resume:
            state, _ = call('pet', cookie=cookie)
            if state['enabled']:
                call('pet', {'show': True}, cookie, auth['csrf'])
        else:
            call('pet/runtime-stop', {}, cookie, auth['csrf'])
    except (OSError, ValueError, KeyError, TypeError):
        logging.warning('Could not update desktop pet lifecycle')


def desktop_request(route, body):
    """Private loopback command used by explicit native tray actions."""
    from http.cookiejar import CookieJar
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}), urllib.request.HTTPCookieProcessor(CookieJar()))
    origin = URL.rstrip('/')
    def call(path, value, csrf=''):
        headers = {'Origin': origin, 'Content-Type': 'application/json'}
        if csrf:
            headers['X-Monitor-CSRF'] = csrf
        request = urllib.request.Request(origin + '/api/control/' + path, json.dumps(value).encode(), headers)
        with opener.open(request, timeout=4) as response:
            return json.load(response)
    auth = call('login', {})
    return call(route, body, auth['csrf'])


def notification_tap():
    """Only a current backend-issued toast token can perform a quick choice."""
    if len(sys.argv) != 2:
        return None
    uri = urlsplit(sys.argv[1])
    if uri.scheme != 'cockdex' or uri.netloc != 'respond':
        return None
    query = parse_qs(uri.query, max_num_fields=1, keep_blank_values=True)
    token = query.get('token', [''])[0]
    if (uri.path not in ('', '/') or uri.fragment or set(query) != {'token'} or len(query['token']) != 1
            or not 32 <= len(token) <= 128 or any(not (char.isascii() and (char.isalnum() or char in '_-')) for char in token)):
        raise ValueError('Nút thông báo không hợp lệ.')
    return desktop_request('notification/respond', {'token': token})


class DesktopWindow:
    """Manage the optional renderer without tying it to the backend or tray."""

    def __init__(self):
        self.process = self.connection = self.closing = None
        self.context = multiprocessing.get_context('spawn')
        from desktop import NativeLoadingWindow
        self.opening = NativeLoadingWindow()
        self.started_at = None
        self.exit_visibility = None

    def acknowledge_open(self):
        if self.process is None or not self.process.is_alive():
            self.opening.start()

    def poll_shown(self):
        if self.connection is None:
            return False
        try:
            if self.connection.poll() and self.connection.recv() == {'event': 'shown'}:
                self.opening.close()
                if self.started_at is not None:
                    logging.info('Window visible in %.0f ms', (time.monotonic()-self.started_at)*1000)
                return True
        except (OSError, EOFError):
            self.opening.close()
        return False

    def show(self, url):
        if self.process is not None:
            if self.process.is_alive() and not self.closing.is_set():
                try:
                    self.connection.send(url)
                    return False
                except (EOFError, OSError):
                    pass
            self.close()
        from desktop import native_window
        self.started_at = time.monotonic()
        self.opening.start()
        connection, child = self.context.Pipe()
        closing = self.context.Event()
        process = self.context.Process(target=native_window, args=(url, APP_DATA, HERE, child, closing),
                                       name='CockpitWebView', daemon=True)
        try:
            process.start()
        except Exception:
            self.opening.close()
            connection.close()
            raise
        finally:
            child.close()
        self.process, self.connection, self.closing = process, connection, closing
        return True

    def close(self):
        self.opening.close()
        process = self.process
        if process is None:
            return
        if process.is_alive() and not self.closing.is_set():
            try:
                self.connection.send(None)
            except (EOFError, OSError):
                pass
        process.join(4)
        if process.is_alive():
            process.terminate()
            process.join()
        self.connection.close()
        process.close()
        self.process = self.connection = self.closing = None

    def _visibility_reply(self, token, event, timeout=2):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if self.process is None or not self.process.is_alive():
                return
            if not self.connection.poll(min(.05, max(0, deadline-time.monotonic()))):
                continue
            reply = self.connection.recv()
            if reply == {'event': 'shown'}:
                self.opening.close()
            elif isinstance(reply, dict) and reply.get('token') == token:
                if reply.get('event') == event:
                    return
                if reply.get('event') == 'visibility_error':
                    raise RuntimeError('Không đổi được trạng thái cửa sổ Cockdex.')
        raise RuntimeError('Cửa sổ Cockdex chưa xác nhận thay đổi hiển thị.')

    def suspend_for_exit(self):
        """Conceal, but retain, the renderer before any shutdown request."""
        if self.exit_visibility is not None:
            self.restore_after_exit()  # Resolve an earlier uncertain restore first.
        token = secrets.token_hex(16)
        self.exit_visibility = {'token': token, 'opening': self.opening.suspend(),
                                'process': self.process}
        if self.process is not None and self.process.is_alive():
            self.connection.send({'command': 'suspend', 'token': token})
            self._visibility_reply(token, 'suspended')

    def restore_after_exit(self):
        snapshot = self.exit_visibility
        if snapshot is None:
            return
        # Restore on the same child, without sending a URL or recreating WebView.
        try:
            if self.process is snapshot['process'] and self.process is not None and self.process.is_alive():
                self.connection.send({'command': 'resume', 'token': snapshot['token']})
                self._visibility_reply(snapshot['token'], 'resumed')
        finally:
            self.opening.resume(snapshot['opening'])
        self.exit_visibility = None


def exit_cockpit(*, confirm_busy=True, result=None):
    try:
        response = desktop_request('desktop/shutdown', {'force': False})
        if result is not None and isinstance(response, dict):
            result['backend_pid'] = response.get('pid')
    except urllib.error.HTTPError as error:
        if error.code != 409:
            raise
        if not confirm_busy:
            return False
        choice = ctypes.windll.user32.MessageBoxW(None,
            'Có tác vụ hoặc câu hỏi đang chờ. Thoát sẽ dừng các tác vụ do Cockdex quản lý.\n\nBạn muốn thoát?',
            'Cockdex', 0x24)
        if choice != 6:
            return False
        desktop_request('desktop/shutdown', {'force': True})
    except urllib.error.URLError:
        if listening():
            raise
        if result is not None:
            result['backend_absent'] = True
        return True
    return True


def run_desktop(actions, initial_url, background, backend=None):
    from desktop import NativeTray, native_window

    tray = None
    def request_show():
        tray.set_tooltip('Cockdex · Đang mở…')
        renderer.acknowledge_open()
        actions.put(('show', URL))
    def request_exit():
        tray.hide_icon()
        actions.put(('exit', None))
    tray = NativeTray(HERE / 'monitor.ico', request_show,
                     lambda: actions.put(('pet', None)), request_exit)
    renderer = DesktopWindow()
    def restore_exit_visibility():
        restored = True
        try:
            renderer.restore_after_exit()
        except Exception:
            restored = False
            logging.exception('Could not restore the Cockdex window')
        try:
            if tray.restore_icon() is False:
                restored = False
                logging.warning('Could not restore the Cockdex tray icon')
        except Exception:
            restored = False
            logging.exception('Could not restore the Cockdex tray icon')
        return restored

    try:
        if not tray.start():
            # Keep a way to open the application if Explorer has no tray.
            desktop_pet(resume=True)
            native_window(initial_url, APP_DATA, HERE)
            return
        recovery = BackendRecovery(backend, actions)
        if not background:
            actions.put(('show', initial_url))
        while True:
            if renderer.poll_shown():
                tray.set_tooltip('Cockdex')
            if renderer.process is not None and not renderer.process.is_alive():
                if renderer.process.exitcode:
                    logging.warning('Cockdex window exited with code %s', renderer.process.exitcode)
                renderer.close()
                desktop_pet(resume=False)
            try:
                action, value = actions.get(timeout=.25 if renderer.process is not None else None)
            except Empty:
                continue
            try:
                if action == 'backend_failed':
                    recovery.failed(value)
                elif action == 'backend_retry':
                    recovery.recover(value)
                elif action == 'show':
                    if renderer.show(value):
                        desktop_pet(resume=True)
                    else:
                        tray.set_tooltip('Cockdex')
                elif action == 'pet':
                    desktop_request('pet', {'enabled': True, 'show': True})
                elif action == 'quit':
                    # The authenticated updater command never opens a modal or
                    # silently stops tasks; a busy caller can retry later.
                    shutdown = {}
                    try:
                        tray.hide_icon()
                        renderer.suspend_for_exit()
                        accepted = exit_cockpit(confirm_busy=False, result=shutdown)
                    except Exception:
                        restored = restore_exit_visibility()
                        value.put({'status': 'error', 'visibility_restored': restored})
                        logging.exception('Desktop shutdown command failed')
                        continue
                    if accepted:
                        value.put({'status': 'accepted', 'pid': os.getpid(), **shutdown})
                        return
                    restored = restore_exit_visibility()
                    value.put({'status': 'busy', 'pid': os.getpid(), 'visibility_restored': restored, **shutdown})
                elif action == 'exit':
                    renderer.suspend_for_exit()
                    if exit_cockpit():
                        return
                    restore_exit_visibility()
            except Exception as error:
                restore_exit_visibility()
                tray.set_tooltip('Cockdex')
                logging.exception('Desktop action failed')
                ctypes.windll.user32.MessageBoxW(None, str(error), 'Cockdex', 0x10)
    finally:
        renderer.close()
        tray.close()


class WindowGate:
    """One tray owner; only an explicit visible launch activates its window."""
    def __init__(self, activate, *, activate_window=True, quit_action=None):
        from multiprocessing.connection import Client, Listener
        self.handle = None
        self.listener = None
        self.kernel = ctypes.WinDLL('kernel32', use_last_error=True)
        self.kernel.CreateMutexW.argtypes = [ctypes.c_void_p, ctypes.c_bool, ctypes.c_wchar_p]
        self.kernel.CreateMutexW.restype = ctypes.c_void_p
        self.kernel.CloseHandle.argtypes = [ctypes.c_void_p]
        ctypes.set_last_error(0)
        # Keep one canonical IPC identity across Cockdex launches and upgrades.
        self.handle = self.kernel.CreateMutexW(None, False, 'Local\\Cockdex.NativeWindow')
        if not self.handle:
            raise OSError('Không tạo được khoá cửa sổ Cockdex')
        existed = ctypes.get_last_error() == 183
        key_file = APP_DATA / 'window-ipc.key'
        pipe = r'\\.\pipe\Cockdex.NativeWindow'
        if existed:
            self.primary = False
            if not activate_window:
                return
            for _ in range(30):
                try:
                    key = key_file.read_bytes()
                    with Client(pipe, family='AF_PIPE', authkey=key) as client:
                        client.send(launch_url())
                    return
                except (OSError, EOFError):
                    time.sleep(.1)
            logging.warning('Existing Cockdex window did not answer activation')
            return
        self.primary = True
        # Exclusive native-instance mutex makes replacing this per-launch key safe.
        key = secrets.token_bytes(32)
        key_file.write_bytes(key)
        self.listener = Listener(pipe, family='AF_PIPE', authkey=key)
        def receive():
            while self.listener:
                try:
                    with self.listener.accept() as client:
                        if not client.poll(2):
                            continue
                        url = client.recv()
                        if url == {'command': 'quit', 'version': 1}:
                            if quit_action is None:
                                client.send({'status': 'unsupported'})
                            else:
                                result = Queue(maxsize=1)
                                quit_action(result)
                                try:
                                    # Conceal/restore acknowledgements add at most
                                    # four seconds to the bounded backend request.
                                    client.send(result.get(timeout=16))
                                except Empty:
                                    client.send({'status': 'timeout'})
                            continue
                    if not isinstance(url, str) or len(url) > 1000 or not url.startswith(URL):
                        continue
                    activate(url)
                except Exception:
                    if not self.listener:
                        return
                    logging.exception('Could not activate Monitor window')
        threading.Thread(target=receive, daemon=True, name='monitor-window-ipc').start()

    def close(self):
        if self.listener:
            listener = self.listener
            self.listener = None
            listener.close()
        if self.handle:
            self.kernel.CloseHandle(self.handle)
            self.handle = None


def quit_existing(timeout=20):
    """Request graceful exit only; never create a mutex, key, backend or window.

    Exit codes: 0 stopped/absent, 2 busy, 3 timeout/error, 4 old protocol.
    The daemon worker bounds even a stuck pipe connection/authentication.
    """
    from multiprocessing.connection import Client
    completed = threading.Event()
    outcome = {'code': 3}
    deadline = time.monotonic() + timeout

    def request():
        try:
            kernel = ctypes.WinDLL('kernel32', use_last_error=True)
            kernel.OpenMutexW.argtypes = [ctypes.c_uint32, ctypes.c_bool, ctypes.c_wchar_p]
            kernel.OpenMutexW.restype = ctypes.c_void_p
            kernel.OpenProcess.argtypes = [ctypes.c_uint32, ctypes.c_bool, ctypes.c_uint32]
            kernel.OpenProcess.restype = ctypes.c_void_p
            kernel.WaitForSingleObject.argtypes = [ctypes.c_void_p, ctypes.c_uint32]
            kernel.CloseHandle.argtypes = [ctypes.c_void_p]
            handle = kernel.OpenMutexW(0x100000, False, 'Local\\Cockdex.NativeWindow')
            if not handle:
                # Do not report success for an orphaned live backend.
                outcome['code'] = 0 if ctypes.get_last_error() == 2 and not listening() else 3
                return
            kernel.CloseHandle(handle)
            key = (APP_DATA / 'window-ipc.key').read_bytes()
            with Client(r'\\.\pipe\Cockdex.NativeWindow', family='AF_PIPE', authkey=key) as client:
                client.send({'command': 'quit', 'version': 1})
                if not client.poll(max(0, deadline - time.monotonic())):
                    return
                try:
                    reply = client.recv()
                except EOFError:
                    outcome['code'] = 4  # Old launcher ignores non-URL commands.
                    return
            if not isinstance(reply, dict):
                return
            status = reply.get('status')
            if status != 'accepted':
                outcome['code'] = {'busy': 2, 'unsupported': 4}.get(status, 3)
                return
            pid = reply.get('pid')
            if not isinstance(pid, int) or isinstance(pid, bool) or pid <= 0 or pid == os.getpid():
                return
            backend_pid = reply.get('backend_pid')
            if backend_pid is None and reply.get('backend_absent') is not True:
                return
            if backend_pid is not None and (not isinstance(backend_pid, int) or isinstance(backend_pid, bool)
                                            or backend_pid <= 0 or backend_pid in (pid, os.getpid())):
                return
            for process_id in [pid, *([backend_pid] if backend_pid is not None else [])]:
                handle = kernel.OpenProcess(0x100000, False, process_id)
                if handle:
                    try:
                        remaining = max(0, int((deadline - time.monotonic()) * 1000))
                        if kernel.WaitForSingleObject(handle, remaining) != 0:
                            return
                    finally:
                        kernel.CloseHandle(handle)
                elif ctypes.get_last_error() != 87:  # Already exited is fine.
                    return
            while listening():
                if time.monotonic() >= deadline:
                    return
                time.sleep(.1)
            outcome['code'] = 0
        except Exception:
            logging.exception('Could not confirm Cockdex shutdown')
        finally:
            completed.set()

    threading.Thread(target=request, daemon=True, name='cockdex-quit').start()
    completed.wait(timeout)
    return outcome['code'] if completed.is_set() else 3



def main():
    if sys.argv[1:] == ['--quit']:
        return quit_existing()
    try:
        if notification_tap() is not None:
            return 0
    except Exception:
        ctypes.windll.user32.MessageBoxW(None,
            'Chưa xác nhận được lựa chọn. Mở Cockdex để kiểm tra yêu cầu trước khi gửi lại.', 'Cockdex', 0x30)
        return 1
    from installation import migrate_desktop_integration
    global APP_DATA
    if sys.argv[1:] == ['--pet']:
        from pet import child_main
        return child_main()
    APP_DATA = migrate_app_data()
    APP_DATA.mkdir(parents=True, exist_ok=True)
    if getattr(sys, 'frozen', False):
        migrate_desktop_integration(sys.executable)
    logging.basicConfig(
        level=logging.WARNING,
        handlers=[RotatingFileHandler(APP_DATA / "launcher.log", maxBytes=100_000, backupCount=1, encoding="utf-8")],
    )
    gate = None
    actions = Queue()
    try:
        background = launch_background(APP_DATA)
        gate = WindowGate(lambda url: actions.put(('show', url)), activate_window=not background,
                          quit_action=lambda reply: actions.put(('quit', reply)))
        if not gate.primary:
            return 0
        register_protocol()
        if getattr(sys, 'frozen', False):
            from desktop import StartupPreference
            StartupPreference(APP_DATA).ensure_default()
        try:
            from notifications import install_shortcut, register_shortcut_app_id
            runner = Path(sys.executable)
            if runner.name.lower() == 'python.exe':
                runner = runner.with_name('pythonw.exe')
            arguments = '' if getattr(sys, 'frozen', False) else '"' + str(HERE / 'launcher.pyw') + '"'
            install_shortcut(HERE, runner, arguments)
            register_shortcut_app_id()
        except OSError:
            logging.exception('Could not register Monitor notification identity')
        backend = start_server()
        run_desktop(actions, launch_url(), background, backend)
        return 0
    except Exception as error:
        logging.exception("Desktop startup failed")
        ctypes.windll.user32.MessageBoxW(
            None, "Không mở được Cockdex.\n\n" + str(error), "Cockdex", 0x10,
        )
        return 1
    finally:
        if gate:
            if gate.primary and listening():
                desktop_pet(resume=False)
            gate.close()


if __name__ == "__main__":
    raise SystemExit(main())
