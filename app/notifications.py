"""Windows Action Center notifications, independent of WebView lifetime."""
import base64
import hashlib
import json
import os
from pathlib import Path
import queue
import secrets
import subprocess
import threading
import time
import uuid
from urllib.parse import urlencode
from request_notice import preview
from app_paths import APP_ID


def install_shortcut(root, executable, arguments=''):
    """Install the portable app's own shortcut without launching a shell."""
    if os.name != 'nt':
        return
    import ctypes
    import uuid
    class Guid(ctypes.Structure):
        _fields_ = [('data', ctypes.c_ubyte * 16)]
    guid = lambda value: Guid.from_buffer_copy(uuid.UUID(value).bytes_le)
    ole = ctypes.OleDLL('ole32')
    initialized = ole.CoInitializeEx(None, 2) in (0, 1)
    pointer = ctypes.c_void_p()
    persisted = ctypes.c_void_p()
    target = Path(os.environ['APPDATA']) / 'Microsoft/Windows/Start Menu/Programs/Cockdex.lnk'
    target.parent.mkdir(parents=True, exist_ok=True)
    clsid, iid = guid('00021401-0000-0000-c000-000000000046'), guid('000214f9-0000-0000-c000-000000000046')
    try:
        result = ole.CoCreateInstance(ctypes.byref(clsid), None, 1, ctypes.byref(iid), ctypes.byref(pointer))
        if result < 0:
            raise OSError('Could not create Cockdex shortcut')
        table = ctypes.cast(pointer, ctypes.POINTER(ctypes.POINTER(ctypes.c_void_p))).contents
        for slot, value in [(20, str(executable)), (11, arguments), (9, str(root)), (7, 'Cockdex')]:
            result = ctypes.WINFUNCTYPE(ctypes.c_long, ctypes.c_void_p, ctypes.c_wchar_p)(table[slot])(pointer, value)
            if result < 0:
                raise OSError('Could not configure Cockdex shortcut')
        ctypes.WINFUNCTYPE(ctypes.c_long, ctypes.c_void_p, ctypes.c_wchar_p, ctypes.c_int)(table[17])(pointer, str(Path(root) / 'monitor.ico'), 0)
        persist_iid = guid('0000010b-0000-0000-c000-000000000046')
        result = ctypes.WINFUNCTYPE(ctypes.c_long, ctypes.c_void_p, ctypes.POINTER(Guid), ctypes.POINTER(ctypes.c_void_p))(table[0])(pointer, ctypes.byref(persist_iid), ctypes.byref(persisted))
        if result < 0:
            raise OSError('Could not save Cockdex shortcut')
        persist_table = ctypes.cast(persisted, ctypes.POINTER(ctypes.POINTER(ctypes.c_void_p))).contents
        result = ctypes.WINFUNCTYPE(ctypes.c_long, ctypes.c_void_p, ctypes.c_wchar_p, ctypes.c_int)(persist_table[6])(persisted, str(target), 1)
        if result < 0:
            raise OSError('Could not save Cockdex shortcut')
        known_targets = {os.path.normcase(os.path.abspath(str(executable)))}
        programs = Path(os.environ.get('LOCALAPPDATA', Path.home() / 'AppData/Local')) / 'Programs'
        known_targets.update(os.path.normcase(os.path.abspath(str(programs / folder / name)))
                             for folder, name in [('CodexCockpit', 'CodexCockpit.exe'),
                                                  ('CodexPoolMonitor', 'CodexPoolMonitor.exe')])
        for old_name in ('Codex Cockpit.lnk', 'Codex Pool Monitor.lnk', 'CodexPoolMonitor.lnk'):
            legacy = target.with_name(old_name)
            if not legacy.is_file():
                continue
            load = ctypes.WINFUNCTYPE(ctypes.c_long, ctypes.c_void_p, ctypes.c_wchar_p, ctypes.c_ulong)(persist_table[5])
            get_path = ctypes.WINFUNCTYPE(ctypes.c_long, ctypes.c_void_p, ctypes.c_wchar_p, ctypes.c_int,
                                          ctypes.c_void_p, ctypes.c_ulong)(table[3])
            previous = ctypes.create_unicode_buffer(1024)
            if load(persisted, str(legacy), 0) == 0 and get_path(pointer, previous, len(previous), None, 4) == 0:
                try:
                    # Old branded executables can remain in their former install
                    # folder. Retire only our named links to exact known targets;
                    # unrelated/custom application shortcuts remain intact.
                    if os.path.normcase(os.path.abspath(previous.value)) in known_targets:
                        legacy.unlink()
                except OSError:
                    pass
    finally:
        if persisted:
            ctypes.WINFUNCTYPE(ctypes.c_ulong, ctypes.c_void_p)(persist_table[2])(persisted)
        if pointer:
            ctypes.WINFUNCTYPE(ctypes.c_ulong, ctypes.c_void_p)(table[2])(pointer)
        if initialized:
            ole.CoUninitialize()


def register_shortcut_app_id():
    """Set the AUMID on the existing Start Menu shortcut via IPropertyStore."""
    if os.name != 'nt':
        return
    import ctypes
    import uuid
    shortcut = Path(os.environ['APPDATA']) / 'Microsoft/Windows/Start Menu/Programs/Cockdex.lnk'
    if not shortcut.exists():
        raise OSError('Missing Cockdex Start Menu shortcut')
    class Guid(ctypes.Structure):
        _fields_ = [('data', ctypes.c_ubyte * 16)]
    class PropertyKey(ctypes.Structure):
        _fields_ = [('fmtid', Guid), ('pid', ctypes.c_ulong)]
    class VariantData(ctypes.Union):
        _fields_ = [('pointer', ctypes.c_void_p), ('padding', ctypes.c_ulonglong * 2)]
    class Variant(ctypes.Structure):
        _fields_ = [('vt', ctypes.c_ushort), ('reserved', ctypes.c_ushort * 3), ('data', VariantData)]
    guid = lambda value: Guid.from_buffer_copy(uuid.UUID(value).bytes_le)
    ole = ctypes.OleDLL('ole32')
    initialized = ole.CoInitializeEx(None, 2) in (0, 1)
    pointer = ctypes.c_void_p()
    shell = ctypes.OleDLL('shell32')
    get_store = shell.SHGetPropertyStoreFromParsingName
    get_store.argtypes = [ctypes.c_wchar_p, ctypes.c_void_p, ctypes.c_ulong, ctypes.POINTER(Guid), ctypes.POINTER(ctypes.c_void_p)]
    get_store.restype = ctypes.c_long
    iid = guid('886d8eeb-8cf2-4446-8d02-cdba1dbdcf99')
    try:
        get_store(str(shortcut), None, 2, ctypes.byref(iid), ctypes.byref(pointer))
        table = ctypes.cast(pointer, ctypes.POINTER(ctypes.POINTER(ctypes.c_void_p))).contents
        set_value = ctypes.WINFUNCTYPE(ctypes.c_long, ctypes.c_void_p, ctypes.POINTER(PropertyKey), ctypes.POINTER(Variant))(table[6])
        commit = ctypes.WINFUNCTYPE(ctypes.c_long, ctypes.c_void_p)(table[7])
        key = PropertyKey(guid('9f4c2855-9f79-4b39-a8d0-e1d42de1d5f3'), 5)
        buffer = ctypes.create_unicode_buffer(APP_ID)
        value = Variant()
        value.vt, value.data.pointer = 31, ctypes.cast(buffer, ctypes.c_void_p).value
        for result in (set_value(pointer, ctypes.byref(key), ctypes.byref(value)), commit(pointer)):
            if result < 0:
                raise OSError('Could not register toast shortcut')
    finally:
        if pointer:
            ctypes.WINFUNCTYPE(ctypes.c_ulong, ctypes.c_void_p)(table[2])(pointer)
        if initialized:
            ole.CoUninitialize()


class WindowsNotifier:
    def __init__(self, root, push=None, preferences=None):
        self.root = Path(root)
        self.jobs = queue.Queue()
        self.seen = set()
        self.action_lock = threading.Lock()
        self.actions = {}
        self.error = ''
        self.push = push
        self.preferences = preferences
        self.worker = threading.Thread(target=self._run, daemon=True, name='monitor-notifications')
        self.worker.start()

    def show(self, key, thread_id, title, request=None):
        if key in self.seen:
            return
        self.seen.add(key)
        notice = preview(title, request)
        if self.push is not None:
            self.push.show(key, thread_id, notice)
        if not self.enabled('questions'):
            return
        url = 'cockdex://request?' + urlencode({'thread': thread_id, 'request': key})
        buttons = []
        if (request or {}).get('transport') != 'desktop-permission-hook':
            with self.action_lock:
                now = time.time()
                self.actions = {token: value for token, value in self.actions.items() if value['expires'] > now}
                for choice in notice['actions']:
                    if choice.get('reply'):
                        buttons.append({'label': choice['label'], 'url': url})
                        continue
                    token = secrets.token_urlsafe(32)
                    self.actions[token] = {'request_key': key, 'thread_id': thread_id, 'choice': choice['id'],
                                          'operation_id': str(uuid.uuid4()), 'expires': now + 86400}
                    buttons.append({'label': choice['label'], 'url': 'cockdex://respond?' + urlencode({'token': token})})
                if len(self.actions) > 2048:
                    self.actions = dict(list(self.actions.items())[-2048:])
        self.jobs.put({'action': 'show', 'category': 'questions', 'tag': hashlib.sha256(key.encode()).hexdigest()[:16],
                       'title': notice['title'], 'body': notice['body'], 'actions': buttons, 'url': url})

    def notification_action(self, token):
        from control import ControlError
        if not isinstance(token, str) or not 32 <= len(token) <= 128:
            raise ControlError('Nút thông báo không hợp lệ', 403)
        with self.action_lock:
            row = self.actions.get(token)
            if not row or row['expires'] <= time.time():
                raise ControlError('Thông báo đã hết hiệu lực; mở lại yêu cầu trong Cockdex', 409)
            return {key: value for key, value in row.items() if key != 'expires'}

    def show_completed(self, key, thread_id, title, detail=''):
        if key in self.seen:
            return
        self.seen.add(key)
        notice = {'type': 'task_completed', 'title': str(title)[:110] + ' · Đã xong',
                  'body': ' '.join(str(detail or 'Codex đã hoàn thành lượt làm việc.').split())[:450]}
        if self.push is not None:
            self.push.show(key, thread_id, notice)
        if not self.enabled('completions'):
            return
        self.jobs.put({'action': 'show', 'category': 'completions', 'tag': hashlib.sha256(key.encode()).hexdigest()[:16],
                       **notice, 'url': 'cockdex://request?' + urlencode({'thread': thread_id, 'view': 'session'})})

    def remove(self, key):
        with self.action_lock:
            self.actions = {token: value for token, value in self.actions.items() if value['request_key'] != key}
        if self.push is not None and hasattr(self.push, 'remove'):
            self.push.remove(key)
        self.jobs.put({'action': 'remove', 'tag': hashlib.sha256(key.encode()).hexdigest()[:16]})

    def withdraw_completed(self, key, thread_id):
        """Retract an exact failed turn even after the previous sender restarted."""
        self.seen.add(key)
        if self.push is not None and hasattr(self.push, 'resolve'):
            self.push.resolve(key, thread_id)
        self.jobs.put({'action': 'remove', 'tag': hashlib.sha256(key.encode()).hexdigest()[:16]})

    def show_pair(self, request):
        if request['request_id'] in self.seen:
            return
        self.seen.add(request['request_id'])
        tag = hashlib.sha256(request['request_id'].encode()).hexdigest()[:16]
        url = 'cockdex://settings?' + urlencode({'section': 'pair', 'request': request['request_id']})
        buttons = []
        with self.action_lock:
            for decision, label in [('approve', 'Chấp thuận'), ('reject', 'Từ chối')]:
                token = secrets.token_urlsafe(32)
                self.actions[token] = {'request_key': request['request_id'], 'pair_request_id': request['request_id'],
                                       'decision': decision, 'expires': min(request.get('expires_at', time.time()+600), time.time()+600)}
                buttons.append({'label': label, 'url': 'cockdex://respond?' + urlencode({'token': token})})
        self.jobs.put({'action': 'show', 'tag': tag, 'title': 'Yêu cầu ghép điện thoại',
                       'body': request['label'], 'url': url, 'actions': buttons})

    def enabled(self, category):
        preferences = getattr(self, 'preferences', None)
        return bool(preferences and preferences().get(category) is True)

    def _run(self):
        while True:
            payload = self.jobs.get()
            if payload is None:
                return
            if payload.get('category') and not self.enabled(payload['category']):
                continue
            if os.name != 'nt':
                continue
            try:
                encoded = base64.b64encode(json.dumps(payload).encode('utf-8')).decode('ascii')
                result = subprocess.run(['powershell.exe', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass',
                                         '-File', str(self.root / 'toast.ps1'), '-Payload', encoded],
                                        capture_output=True, timeout=15, creationflags=0x08000000)
                if result.returncode:
                    self.error = 'Windows chưa cho phép thông báo của Cockdex.'
                else:
                    self.error = ''
            except (OSError, subprocess.TimeoutExpired):
                self.error = 'Không gửi được thông báo Windows.'

    def close(self):
        self.jobs.put(None)
        if self.push is not None:
            self.push.close()
