"""Windows desktop window, native tray and per-user startup preference.

Importing this module changes no registry value and creates no window/thread.
Only the desktop window process loads WebView2.
"""
import base64
import ctypes
from ctypes import wintypes
import json
import logging
import mimetypes
import os
from pathlib import Path
import platform
from queue import Queue
import subprocess
import sys
import tempfile
import threading
from urllib.parse import urlsplit
from updates import CURRENT_VERSION
from app_paths import APP_ID
from external_urls import validate_external_url

RUN_KEY = r'Software\Microsoft\Windows\CurrentVersion\Run'
RUN_NAME = 'Cockdex'
LEGACY_RUN_NAME = 'CodexCockpit'


class NativeFolderPicker:
    """One explicit native chooser; no paths or commands accepted from JS."""

    def __init__(self, url):
        self._window = None
        self._origin = urlsplit(url)[:3]
        self._lock = threading.Lock()

    def pick_folder(self):
        if self._window is None:
            raise RuntimeError('Cửa sổ chưa sẵn sàng.')
        current = urlsplit(self._window.get_current_url() or '')
        if current[:3] != self._origin:
            raise RuntimeError('Chỉ chọn thư mục từ ứng dụng trên máy tính.')
        if not self._lock.acquire(blocking=False):
            return None
        try:
            import webview
            chosen = self._window.create_file_dialog(webview.FileDialog.FOLDER, allow_multiple=False)
            if not chosen:
                return None
            folder = Path(chosen[0]).resolve(strict=True)
            if not folder.is_dir():
                raise RuntimeError('Thư mục không tồn tại.')
            return {'cwd': str(folder)}
        finally:
            self._lock.release()

    def read_clipboard_files(self):
        """Explicit Paste only; accept OS clipboard files, never a JS path."""
        if self._window is None or urlsplit(self._window.get_current_url() or '')[:3] != self._origin:
            raise RuntimeError('Chỉ dán tệp trong cửa sổ Cockdex.')
        if os.name != 'nt' or not self._lock.acquire(blocking=False):
            return []
        try:
            user = ctypes.WinDLL('user32', use_last_error=True)
            shell = ctypes.WinDLL('shell32', use_last_error=True)
            user.OpenClipboard.argtypes = [wintypes.HWND]
            user.OpenClipboard.restype = wintypes.BOOL
            user.GetClipboardData.argtypes = [wintypes.UINT]
            user.GetClipboardData.restype = wintypes.HANDLE
            shell.DragQueryFileW.argtypes = [wintypes.HANDLE, wintypes.UINT, wintypes.LPWSTR, wintypes.UINT]
            shell.DragQueryFileW.restype = wintypes.UINT
            paths = []
            if not user.OpenClipboard(None):
                return []
            try:
                handle = user.GetClipboardData(15)  # CF_HDROP copied files, not arbitrary text paths.
                if handle:
                    for index in range(shell.DragQueryFileW(handle, 0xffffffff, None, 0)):
                        length = shell.DragQueryFileW(handle, index, None, 0)
                        if not 0 < length < 32768:
                            raise RuntimeError('Không đọc được đầy đủ đường dẫn tệp dán.')
                        buffer = ctypes.create_unicode_buffer(length + 1)
                        shell.DragQueryFileW(handle, index, buffer, length + 1)
                        paths.append(Path(buffer.value))
            finally:
                user.CloseClipboard()
            rows = []
            total = 0
            limit = 20 * 1024 * 1024
            for path in paths:
                if not path.is_file():
                    raise RuntimeError('Chỉ dán tệp đang tồn tại; không hỗ trợ thư mục: ' + path.name)
                if path.stat().st_size > limit - total:
                    raise RuntimeError('Tổng tệp dán vượt quá 20 MiB; chưa thêm tệp nào.')
                # Bound the actual read too: a file may grow after stat(). The
                # complete batch is returned once, never a silently shortened prefix.
                with path.open('rb') as stream:
                    raw = stream.read(limit - total + 1)
                if len(raw) > limit - total:
                    raise RuntimeError('Tổng tệp dán vượt quá 20 MiB; chưa thêm tệp nào.')
                total += len(raw)
                rows.append({'name': path.name, 'type': mimetypes.guess_type(path.name)[0] or 'application/octet-stream',
                             'data': base64.b64encode(raw).decode('ascii')})
            return rows
        finally:
            self._lock.release()

    def open_external_url(self, url):
        """Explicit reviewed link only; never navigate the privileged renderer."""
        if self._window is None or urlsplit(self._window.get_current_url() or '')[:3] != self._origin:
            raise RuntimeError('Chỉ mở liên kết từ cửa sổ Cockdex.')
        target = validate_external_url(url)
        if not self._lock.acquire(blocking=False):
            raise RuntimeError('Một thao tác gốc khác đang chạy.')
        try:
            if os.name == 'nt':
                # ShellExecute's URL association, not a shell command/string.
                os.startfile(target)
                return {'opened': True}
            import webbrowser
            if not webbrowser.open(target, new=2, autoraise=True):
                raise RuntimeError('Không mở được trình duyệt ngoài.')
            return {'opened': True}
        finally:
            self._lock.release()


def _native_window_visible(window):
    """Read WinForms visibility on its UI thread, not the IPC reader thread."""
    from System import Boolean, Func
    return bool(window.native.Invoke(Func[Boolean](lambda: window.native.Visible)))


def native_window(url, data_folder, asset_folder, connection=None, closing=None):
    """Own one renderer lifetime so closing the window releases WebView2."""
    sys.path.insert(0, str(asset_folder / 'runtime'))
    import webview

    ctypes.windll.shell32.SetCurrentProcessExplicitAppUserModelID(APP_ID)
    bounds = data_folder / 'window.json'
    dimensions = (1280, 820)
    try:
        saved = json.loads(bounds.read_text(encoding='utf-8'))
        dimensions = (max(760, min(2560, int(saved['width']))), max(540, min(1600, int(saved['height']))))
    except (OSError, ValueError, KeyError, TypeError):
        pass
    picker = NativeFolderPicker(url)
    window = webview.create_window('Cockdex', url, width=dimensions[0], height=dimensions[1],
                                   min_size=(760, 540), background_color='#202020',
                                   text_select=True, zoomable=True, js_api=picker)
    picker._window = window
    send_lock = threading.Lock()

    def send_event(value):
        with send_lock:
            connection.send(value)

    def announce_shown():
        if connection is not None:
            try:
                send_event({'event': 'shown'})
            except (OSError, EOFError):
                pass

    window.events.shown += announce_shown

    def save_bounds():
        if closing is not None:
            closing.set()
        try:
            bounds.write_text(json.dumps({'width': window.width, 'height': window.height}), encoding='utf-8')
        except (OSError, TypeError):
            logging.exception('Could not save window size')

    navigation = Queue()
    visibility_lock = threading.RLock()
    suspended = None

    def navigate():
        # Page readiness belongs to navigation, never to lifecycle commands.
        # A slow load must not prevent hiding the already-created native window.
        while not closing.is_set():
            target = navigation.get()
            if target is None or closing.is_set():
                return
            fragment = urlsplit(target).fragment
            if fragment:
                while not window.events.loaded.wait(.1):
                    if closing.is_set():
                        return
                if closing.is_set():
                    return
                window.evaluate_js('location.hash = ' + json.dumps(fragment))
            with visibility_lock:
                if closing.is_set():
                    return
                if suspended is None:
                    window.restore()
                    window.show()

    def receive():
        nonlocal suspended
        threading.Thread(target=navigate, daemon=True, name='cockdex-window-navigation').start()
        try:
            while not closing.is_set():
                if not connection.poll(.25):
                    continue
                target = connection.recv()
                if target is None:
                    closing.set()
                    window.destroy()
                    return
                if isinstance(target, dict):
                    command, token = target.get('command'), target.get('token')
                    if command not in ('suspend', 'resume') or not isinstance(token, str):
                        continue
                    try:
                        with visibility_lock:
                            if command == 'suspend':
                                if suspended is None:
                                    # Hide/Show retain native window state (including
                                    # minimized/maximized), URL and unsent draft.
                                    was_visible = _native_window_visible(window)
                                    suspended = (token, was_visible)
                                    window.hide()
                                elif suspended[0] != token:
                                    raise RuntimeError('Window visibility request is already pending')
                            elif suspended is not None:
                                if suspended[0] != token:
                                    raise RuntimeError('Window visibility request does not match')
                                if suspended[1]:
                                    window.show()
                                suspended = None
                        send_event({'event': 'suspended' if command == 'suspend' else 'resumed', 'token': token})
                    except Exception:
                        send_event({'event': 'visibility_error', 'token': token})
                    continue
                if isinstance(target, str):
                    navigation.put(target)
        except (EOFError, OSError):
            if not closing.is_set():
                window.destroy()
        finally:
            navigation.put(None)

    window.events.closing += save_bounds
    webview.settings['OPEN_DEVTOOLS_IN_DEBUG'] = False
    device = base64.urlsafe_b64encode(platform.node().encode('utf-8')).decode('ascii').rstrip('=')
    # The IPC reader runs only inside the window process and stops on close.
    try:
        webview.start(receive if connection is not None else None,
                      gui='edgechromium', debug=False, private_mode=False,
                      user_agent=f'Cockdex/{CURRENT_VERSION} CockdexDevice/{device}',
                      storage_path=str(data_folder / 'WebView2'), icon=str(asset_folder / 'monitor.ico'))
    finally:
        if closing is not None:
            closing.set()


class StartupPreference:
    def __init__(self, settings_folder, launch_command=None, *, _registry_key=RUN_KEY):
        self.path = Path(settings_folder) / 'desktop-settings.json'
        self.registry_key = _registry_key
        self.lock = threading.RLock()
        self.error = ''
        if launch_command is None:
            executable = Path(sys.executable).resolve()
            launch_command = ([str(executable), '--background'] if getattr(sys, 'frozen', False)
                              else [str(executable.with_name('pythonw.exe')),
                                    str(Path(__file__).resolve().parent / 'launcher.pyw'), '--background'])
        self.command = self._validate_command(launch_command)
        self.window_command = self.command.removesuffix(' --background')
        self._migrate_startup_name()

    def _migrate_startup_name(self):
        """Rename our existing Run entry without enabling an opted-out startup."""
        if os.name != 'nt':
            return
        import winreg
        try:
            with winreg.OpenKey(winreg.HKEY_CURRENT_USER, self.registry_key, 0,
                                winreg.KEY_READ | winreg.KEY_SET_VALUE) as key:
                try:
                    old, kind = winreg.QueryValueEx(key, LEGACY_RUN_NAME)
                except FileNotFoundError:
                    return
                legacy_command = subprocess.list2cmdline([str(Path(os.environ.get('LOCALAPPDATA', '')) /
                    'Programs' / 'CodexCockpit' / 'Cockdex.exe'), '--background'])
                if kind != winreg.REG_SZ or old not in {self.command, legacy_command}:
                    return
                try:
                    winreg.QueryValueEx(key, RUN_NAME)
                except FileNotFoundError:
                    winreg.SetValueEx(key, RUN_NAME, 0, winreg.REG_SZ, self.command)
                winreg.DeleteValue(key, LEGACY_RUN_NAME)
        except FileNotFoundError:
            pass
        except OSError as error:
            self.error = str(error)

    @staticmethod
    def _validate_command(command):
        if (not isinstance(command, (list, tuple)) or len(command) not in (2, 3)
                or any(not isinstance(part, str) or not part or any(c in part for c in '\0\r\n') for part in command)
                or command[-1] != '--background'):
            raise ValueError('Startup requires the app background launch command')
        executable = Path(command[0])
        if not executable.is_absolute() or not executable.is_file() or executable.suffix.lower() != '.exe':
            raise ValueError('Startup executable must be an existing absolute EXE path')
        if len(command) == 2:
            if executable.resolve() != Path(sys.executable).resolve() or not getattr(sys, 'frozen', False):
                raise ValueError('Frozen startup must launch this executable')
        else:
            launcher = Path(command[1])
            if (executable.name.lower() != 'pythonw.exe' or not launcher.is_absolute()
                    or launcher.name.lower() != 'launcher.pyw' or not launcher.is_file()):
                raise ValueError('Source startup requires pythonw and launcher.pyw')
        return subprocess.list2cmdline(list(command))

    def _requested(self):
        try:
            if self.path.stat().st_size <= 8192:
                data = json.loads(self.path.read_text(encoding='utf-8'))
                return isinstance(data, dict) and data.get('startup_enabled') is True
        except (OSError, ValueError, TypeError):
            pass
        return False

    def snapshot(self):
        with self.lock:
            actual = None
            error = self.error
            supported = os.name == 'nt'
            if supported:
                import winreg
                try:
                    with winreg.OpenKey(winreg.HKEY_CURRENT_USER, self.registry_key, 0, winreg.KEY_READ) as key:
                        value, kind = winreg.QueryValueEx(key, RUN_NAME)
                        actual = value if kind == winreg.REG_SZ and isinstance(value, str) else None
                except FileNotFoundError:
                    pass
                except OSError as failure:
                    error = str(failure)
            show_window = self.show_window()
            matches = actual is not None and actual == (self.window_command if show_window else self.command)
            return {'enabled': matches, 'requested': self._requested(), 'registered': actual is not None,
                    'command_matches': matches, 'supported': supported, 'error': error, 'show_window': show_window}

    def show_window(self):
        return self.read_show_window(self.path.parent)

    @staticmethod
    def read_show_window(settings_folder, default=False):
        """Read launch visibility without registry migration or startup writes."""
        path = Path(settings_folder) / 'desktop-settings.json'
        try:
            if path.stat().st_size <= 8192:
                return json.loads(path.read_text(encoding='utf-8')).get('show_window') is True
        except (OSError, ValueError, TypeError, AttributeError):
            pass
        return default

    def ensure_default(self):
        if os.name == 'nt' and not self.path.exists():
            return self.update(True)
        return self.snapshot()

    def update(self, enabled, show_window=None):
        if not isinstance(enabled, bool):
            raise ValueError('Startup enabled must be a boolean')
        if show_window is not None and not isinstance(show_window, bool):
            raise ValueError('Startup window mode must be a boolean')
        if show_window is None:
            show_window = self.show_window()
        if os.name != 'nt':
            raise OSError('Windows startup is unavailable')
        import winreg
        with self.lock:
            self.error = ''
            try:
                if enabled:
                    with winreg.CreateKeyEx(winreg.HKEY_CURRENT_USER, self.registry_key, 0, winreg.KEY_SET_VALUE) as key:
                        winreg.SetValueEx(key, RUN_NAME, 0, winreg.REG_SZ, self.window_command if show_window else self.command)
                else:
                    try:
                        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, self.registry_key, 0, winreg.KEY_SET_VALUE) as key:
                            winreg.DeleteValue(key, RUN_NAME)
                    except FileNotFoundError:
                        pass
                self._save(enabled, show_window)
            except OSError as failure:
                self.error = str(failure)
                raise
            return self.snapshot()

    def _save(self, enabled, show_window=False):
        data = {}
        try:
            if self.path.stat().st_size <= 8192:
                current = json.loads(self.path.read_text(encoding='utf-8'))
                if isinstance(current, dict):
                    data.update(current)
        except (OSError, ValueError, TypeError):
            pass
        data.update(version=1, startup_enabled=enabled, show_window=show_window)
        self.path.parent.mkdir(parents=True, exist_ok=True)
        temporary = None
        try:
            with tempfile.NamedTemporaryFile(mode='w', encoding='utf-8', dir=self.path.parent,
                                             suffix='.tmp', delete=False) as output:
                temporary = output.name
                json.dump(data, output, ensure_ascii=False, separators=(',', ':'))
            os.replace(temporary, self.path)
        finally:
            if temporary and os.path.exists(temporary):
                os.unlink(temporary)


class _GUID(ctypes.Structure):
    _fields_ = [('Data1', wintypes.DWORD), ('Data2', wintypes.WORD), ('Data3', wintypes.WORD),
                ('Data4', wintypes.BYTE * 8)]


class _NOTIFYICONDATA(ctypes.Structure):
    _fields_ = [('cbSize', wintypes.DWORD), ('hWnd', wintypes.HWND), ('uID', wintypes.UINT),
                ('uFlags', wintypes.UINT), ('uCallbackMessage', wintypes.UINT), ('hIcon', wintypes.HANDLE),
                ('szTip', wintypes.WCHAR * 128), ('dwState', wintypes.DWORD), ('dwStateMask', wintypes.DWORD),
                ('szInfo', wintypes.WCHAR * 256), ('uVersion', wintypes.UINT),
                ('szInfoTitle', wintypes.WCHAR * 64), ('dwInfoFlags', wintypes.DWORD),
                ('guidItem', _GUID), ('hBalloonIcon', wintypes.HANDLE)]


_LRESULT = ctypes.c_ssize_t
_WNDPROC = getattr(ctypes, 'WINFUNCTYPE', ctypes.CFUNCTYPE)(
    _LRESULT, wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM)


class _WNDCLASS(ctypes.Structure):
    _fields_ = [('style', wintypes.UINT), ('lpfnWndProc', _WNDPROC), ('cbClsExtra', ctypes.c_int),
                ('cbWndExtra', ctypes.c_int), ('hInstance', wintypes.HINSTANCE), ('hIcon', wintypes.HANDLE),
                ('hCursor', wintypes.HANDLE), ('hbrBackground', wintypes.HBRUSH),
                ('lpszMenuName', wintypes.LPCWSTR), ('lpszClassName', wintypes.LPCWSTR)]


class _MSG(ctypes.Structure):
    _fields_ = [('hwnd', wintypes.HWND), ('message', wintypes.UINT), ('wParam', wintypes.WPARAM),
                ('lParam', wintypes.LPARAM), ('time', wintypes.DWORD), ('pt', wintypes.POINT),
                ('lPrivate', wintypes.DWORD)]


class NativeLoadingWindow:
    """A tiny native acknowledgement while the optional WebView starts cold."""
    def __init__(self):
        self.hwnd = None
        self.thread = None
        self.ready = threading.Event()
        self.done = threading.Event()
        self.visibility_lock = threading.RLock()
        self.suspended = False

    def start(self):
        if self.thread and self.thread.is_alive():
            return
        self.done.clear()
        self.suspended = False
        self.ready.clear()
        self.thread = threading.Thread(target=self._run, daemon=True, name='CockdexOpening')
        self.thread.start()
        self.ready.wait(.15)

    def close(self):
        self.done.set()
        if self.hwnd:
            self.user.PostMessageW(self.hwnd, 0x10, 0, 0)

    def suspend(self):
        with self.visibility_lock:
            was_open = bool(self.thread and self.thread.is_alive() and not self.done.is_set())
            self.suspended = True
            if self.hwnd:
                self.user.ShowWindow(self.hwnd, 0)
            return was_open

    def resume(self, was_open):
        with self.visibility_lock:
            self.suspended = False
            if was_open and self.hwnd and not self.done.is_set():
                self.user.ShowWindow(self.hwnd, 5)

    def _run(self):
        if os.name != 'nt':
            return
        try:
            self.user = ctypes.WinDLL('user32', use_last_error=True)
            self.kernel = ctypes.WinDLL('kernel32', use_last_error=True)
            self.gdi = ctypes.WinDLL('gdi32', use_last_error=True)
            for dll, name, args, result in [
                (self.kernel, 'GetModuleHandleW', [wintypes.LPCWSTR], wintypes.HMODULE),
                (self.user, 'RegisterClassW', [ctypes.POINTER(_WNDCLASS)], wintypes.WORD),
                (self.user, 'UnregisterClassW', [wintypes.LPCWSTR, wintypes.HINSTANCE], wintypes.BOOL),
                (self.user, 'CreateWindowExW', [wintypes.DWORD, wintypes.LPCWSTR, wintypes.LPCWSTR, wintypes.DWORD,
                    ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_int, wintypes.HWND, wintypes.HMENU,
                    wintypes.HINSTANCE, wintypes.LPVOID], wintypes.HWND),
                (self.user, 'DefWindowProcW', [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM], _LRESULT),
                (self.user, 'DestroyWindow', [wintypes.HWND], wintypes.BOOL),
                (self.user, 'PostQuitMessage', [ctypes.c_int], None),
                (self.user, 'PostMessageW', [wintypes.HWND,wintypes.UINT,wintypes.WPARAM,wintypes.LPARAM],wintypes.BOOL),
                (self.user, 'GetMessageW', [ctypes.POINTER(_MSG),wintypes.HWND,wintypes.UINT,wintypes.UINT],ctypes.c_int),
                (self.user, 'TranslateMessage', [ctypes.POINTER(_MSG)],wintypes.BOOL),
                (self.user, 'DispatchMessageW', [ctypes.POINTER(_MSG)],_LRESULT),
                (self.user, 'ShowWindow', [wintypes.HWND,ctypes.c_int],wintypes.BOOL),
                (self.user, 'SetWindowTextW', [wintypes.HWND,wintypes.LPCWSTR],wintypes.BOOL),
                (self.user, 'SetTimer', [wintypes.HWND,ctypes.c_size_t,wintypes.UINT,ctypes.c_void_p],ctypes.c_size_t),
                (self.gdi, 'CreateSolidBrush', [wintypes.DWORD],wintypes.HBRUSH),
                (self.gdi, 'DeleteObject', [wintypes.HGDIOBJ],wintypes.BOOL),
                (self.gdi, 'SetTextColor', [wintypes.HDC,wintypes.DWORD],wintypes.DWORD),
                (self.gdi, 'SetBkColor', [wintypes.HDC,wintypes.DWORD],wintypes.DWORD),
            ]:
                fn=getattr(dll,name);fn.argtypes=args;fn.restype=result
            brush=self.gdi.CreateSolidBrush(0x202020)
            instance=self.kernel.GetModuleHandleW(None)
            name='CockdexOpening_%d_%x' % (os.getpid(),id(self))
            label=None
            tick=0
            def dispatch(hwnd,message,wparam,lparam):
                nonlocal tick
                if message == 0x113 and label:
                    tick=(tick+1)%4
                    self.user.SetWindowTextW(label,'Đang mở Cockdex' + '…' * (1 if tick else 0))
                    return 0
                if message == 0x138:
                    self.gdi.SetTextColor(wparam,0xEDE7E5)
                    self.gdi.SetBkColor(wparam,0x202020)
                    return brush
                if message == 0x10:
                    self.user.DestroyWindow(hwnd);return 0
                if message == 2:
                    self.user.PostQuitMessage(0);return 0
                return self.user.DefWindowProcW(hwnd,message,wparam,lparam)
            procedure=_WNDPROC(dispatch)
            klass=_WNDCLASS(lpfnWndProc=procedure,hInstance=instance,hbrBackground=brush,lpszClassName=name)
            if not self.user.RegisterClassW(ctypes.byref(klass)):
                return
            try:
                x=max(0,(self.user.GetSystemMetrics(0)-360)//2)
                y=max(0,(self.user.GetSystemMetrics(1)-150)//2)
                self.hwnd=self.user.CreateWindowExW(0x80,name,'Cockdex',0x00C00000|0x00080000,
                    x,y,360,150,None,None,instance,None)
                if not self.hwnd or self.done.is_set():
                    if self.hwnd:self.user.DestroyWindow(self.hwnd)
                    return
                label=self.user.CreateWindowExW(0,'STATIC','Đang mở Cockdex…',0x50000000|1,
                    12,42,330,35,self.hwnd,None,instance,None)
                self.user.SetTimer(self.hwnd,1,400,None)
                with self.visibility_lock:
                    if not self.suspended and not self.done.is_set():
                        self.user.ShowWindow(self.hwnd,5)
                self.ready.set()
                message=_MSG()
                while self.user.GetMessageW(ctypes.byref(message),None,0,0)>0:
                    self.user.TranslateMessage(ctypes.byref(message));self.user.DispatchMessageW(ctypes.byref(message))
            finally:
                self.hwnd=None
                self.user.UnregisterClassW(name,instance)
                self.gdi.DeleteObject(brush)
        except Exception:
            logging.exception('Could not show opening feedback')
        finally:
            self.ready.set()


class NativeTray:
    CALLBACK = 0x8000 + 77

    def __init__(self, icon_path, on_show, on_pet, on_exit, on_error=None):
        self.icon_path = Path(icon_path).resolve()
        self.callbacks = {1001: on_show, 1002: on_pet, 1003: on_exit}
        self.on_error = on_error
        self.available = False
        self.error = ''
        self.hwnd = None
        self.thread = None
        self.ready = threading.Event()
        self.stopping = threading.Event()

    def start(self):
        if os.name != 'nt':
            self.error = 'Windows system tray is unavailable'
            return False
        if self.thread and self.thread.is_alive():
            return self.available
        self.ready.clear()
        self.stopping.clear()
        self.thread = threading.Thread(target=self._run, name='CockpitNativeTray', daemon=True)
        self.thread.start()
        if not self.ready.wait(3):
            self.error = 'System tray did not become ready'
            self.close()
            return False
        return self.available

    def close(self):
        self.stopping.set()
        if self.hwnd:
            self.user.PostMessageW(self.hwnd, 0x0010, 0, 0)
        if self.thread and self.thread is not threading.current_thread():
            self.thread.join(2)

    def set_tooltip(self, text):
        """Update the visible tray state without waiting for renderer work."""
        if not self.hwnd or not getattr(self, 'icon_data', None):
            return
        self.icon_data.szTip = str(text)[:127]
        try:
            self.shell.Shell_NotifyIconW(1, ctypes.byref(self.icon_data))
        except (AttributeError, OSError):
            pass

    def hide_icon(self):
        """Remove the icon immediately; backend shutdown can finish asynchronously."""
        if not self.hwnd or not getattr(self, 'icon_data', None):
            return
        try:
            self.shell.Shell_NotifyIconW(2, ctypes.byref(self.icon_data))
        except (AttributeError, OSError):
            pass

    def restore_icon(self):
        if not self.hwnd or not getattr(self, 'icon_data', None):
            return False
        try:
            self.icon_data.szTip = 'Cockdex'
            self.available = self._install_icon()
            return self.available
        except (AttributeError, OSError):
            return False

    def _apis(self):
        self.user = ctypes.WinDLL('user32', use_last_error=True)
        self.shell = ctypes.WinDLL('shell32', use_last_error=True)
        self.kernel = ctypes.WinDLL('kernel32', use_last_error=True)
        signatures = [
            (self.kernel, 'GetModuleHandleW', [wintypes.LPCWSTR], wintypes.HMODULE),
            (self.user, 'RegisterClassW', [ctypes.POINTER(_WNDCLASS)], wintypes.WORD),
            (self.user, 'UnregisterClassW', [wintypes.LPCWSTR, wintypes.HINSTANCE], wintypes.BOOL),
            (self.user, 'CreateWindowExW', [wintypes.DWORD, wintypes.LPCWSTR, wintypes.LPCWSTR, wintypes.DWORD,
                ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_int, wintypes.HWND, wintypes.HMENU,
                wintypes.HINSTANCE, wintypes.LPVOID], wintypes.HWND),
            (self.user, 'DefWindowProcW', [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM], _LRESULT),
            (self.user, 'DestroyWindow', [wintypes.HWND], wintypes.BOOL),
            (self.user, 'PostMessageW', [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM], wintypes.BOOL),
            (self.user, 'PostQuitMessage', [ctypes.c_int], None),
            (self.user, 'GetMessageW', [ctypes.POINTER(_MSG), wintypes.HWND, wintypes.UINT, wintypes.UINT], ctypes.c_int),
            (self.user, 'TranslateMessage', [ctypes.POINTER(_MSG)], wintypes.BOOL),
            (self.user, 'DispatchMessageW', [ctypes.POINTER(_MSG)], _LRESULT),
            (self.user, 'RegisterWindowMessageW', [wintypes.LPCWSTR], wintypes.UINT),
            (self.user, 'LoadImageW', [wintypes.HINSTANCE, wintypes.LPCWSTR, wintypes.UINT,
                                     ctypes.c_int, ctypes.c_int, wintypes.UINT], wintypes.HANDLE),
            (self.user, 'DestroyIcon', [wintypes.HANDLE], wintypes.BOOL),
            (self.shell, 'Shell_NotifyIconW', [wintypes.DWORD, ctypes.POINTER(_NOTIFYICONDATA)], wintypes.BOOL),
            (self.user, 'CreatePopupMenu', [], wintypes.HMENU),
            (self.user, 'AppendMenuW', [wintypes.HMENU, wintypes.UINT, ctypes.c_size_t, wintypes.LPCWSTR], wintypes.BOOL),
            (self.user, 'DestroyMenu', [wintypes.HMENU], wintypes.BOOL),
            (self.user, 'GetCursorPos', [ctypes.POINTER(wintypes.POINT)], wintypes.BOOL),
            (self.user, 'SetForegroundWindow', [wintypes.HWND], wintypes.BOOL),
            (self.user, 'TrackPopupMenu', [wintypes.HMENU, wintypes.UINT, ctypes.c_int, ctypes.c_int,
                                        ctypes.c_int, wintypes.HWND, wintypes.LPVOID], wintypes.UINT),
        ]
        for library, name, arguments, result in signatures:
            function = getattr(library, name)
            function.argtypes, function.restype = arguments, result

    def _install_icon(self):
        self.icon_data.uFlags = 1 | 2 | 4  # callback, icon, tooltip
        if not self.shell.Shell_NotifyIconW(0, ctypes.byref(self.icon_data)):
            # Explorer may broadcast more than once while retaining the icon.
            if not self.shell.Shell_NotifyIconW(1, ctypes.byref(self.icon_data)):
                return False
        self.icon_data.uVersion = 4
        self.shell.Shell_NotifyIconW(4, ctypes.byref(self.icon_data))
        return True

    def _invoke(self, command):
        callback = self.callbacks.get(command)
        if callback:
            try:
                callback()
            except Exception as failure:
                self.error = str(failure)
                if self.on_error:
                    try:
                        self.on_error(self.error)
                    except Exception:
                        pass

    def _menu(self):
        menu = self.user.CreatePopupMenu()
        if not menu:
            return
        try:
            for command, label in [(1001, 'Mở Cockdex'), (1002, 'Hiện pet'), (0, ''), (1003, 'Thoát')]:
                self.user.AppendMenuW(menu, 0x800 if not command else 0, command, label)
            point = wintypes.POINT()
            self.user.GetCursorPos(ctypes.byref(point))
            self.user.SetForegroundWindow(self.hwnd)
            command = self.user.TrackPopupMenu(menu, 0x100 | 0x80 | 2, point.x, point.y, 0, self.hwnd, None)
            self.user.PostMessageW(self.hwnd, 0, 0, 0)
            if command:
                self._invoke(command)
        finally:
            self.user.DestroyMenu(menu)

    def _dispatch(self, hwnd, message, wparam, lparam):
        if message == self.taskbar_created:
            self.available = self._install_icon()
            if not self.available:
                self.error = 'Could not restore the system tray icon'
                if self.on_error:
                    try:
                        self.on_error(self.error)
                    except Exception:
                        pass
                self._invoke(1001)  # A hidden app must become reachable after tray loss.
            return 0
        if message == self.CALLBACK:
            event = lparam & 0xffff
            if event in (0x400, 0x401, 0x203):
                self._invoke(1001)
            elif event in (0x7b, 0x205):
                self._menu()
            return 0
        if message == 0x10:
            self.user.DestroyWindow(hwnd)
            return 0
        if message == 2:
            self.available = False
            self.shell.Shell_NotifyIconW(2, ctypes.byref(self.icon_data))
            self.user.PostQuitMessage(0)
            return 0
        return self.user.DefWindowProcW(hwnd, message, wparam, lparam)

    def _run(self):
        icon = None
        registered = False
        try:
            self._apis()
            self.taskbar_created = self.user.RegisterWindowMessageW('TaskbarCreated')
            self.instance = self.kernel.GetModuleHandleW(None)
            self.class_name = 'CockdexTray_%d_%x' % (os.getpid(), id(self))
            self.procedure = _WNDPROC(self._dispatch)
            window_class = _WNDCLASS(lpfnWndProc=self.procedure, hInstance=self.instance,
                                     lpszClassName=self.class_name)
            if not self.user.RegisterClassW(ctypes.byref(window_class)):
                raise ctypes.WinError(ctypes.get_last_error())
            registered = True
            icon = self.user.LoadImageW(None, str(self.icon_path), 1, 0, 0, 0x10 | 0x40)
            if not icon:
                raise OSError('Could not load the tray icon')
            self.icon_data = _NOTIFYICONDATA(cbSize=ctypes.sizeof(_NOTIFYICONDATA), uID=1,
                                             uCallbackMessage=self.CALLBACK, hIcon=icon, szTip='Cockdex')
            self.hwnd = self.user.CreateWindowExW(0, self.class_name, 'Cockdex', 0,
                                                  0, 0, 0, 0, None, None, self.instance, None)
            if not self.hwnd:
                raise ctypes.WinError(ctypes.get_last_error())
            self.icon_data.hWnd = self.hwnd
            if self.stopping.is_set():
                return
            if not self._install_icon():
                raise OSError('Could not create the system tray icon')
            self.available = True
            self.ready.set()
            message = _MSG()
            while True:
                result = self.user.GetMessageW(ctypes.byref(message), None, 0, 0)
                if result <= 0:
                    break
                self.user.TranslateMessage(ctypes.byref(message))
                self.user.DispatchMessageW(ctypes.byref(message))
        except Exception as failure:
            self.error = str(failure)
            if self.available:
                if self.on_error:
                    try:
                        self.on_error(self.error)
                    except Exception:
                        pass
                self._invoke(1001)
        finally:
            self.available = False
            if self.hwnd:
                self.shell.Shell_NotifyIconW(2, ctypes.byref(self.icon_data))
                self.user.DestroyWindow(self.hwnd)
                self.hwnd = None
            if icon:
                self.user.DestroyIcon(icon)
            if registered:
                self.user.UnregisterClassW(self.class_name, self.instance)
            self.ready.set()
