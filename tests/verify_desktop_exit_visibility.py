"""Owned in-memory windows/pipes only; no GUI, backend, registry or subprocess."""
import importlib.util
from importlib.machinery import SourceFileLoader
import multiprocessing
from pathlib import Path
from queue import Queue
import sys
import tempfile
import threading
import time
from types import SimpleNamespace
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1] / 'app'
loader = SourceFileLoader('exit_visibility_launcher', str(ROOT / 'launcher.pyw'))
launcher = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
loader.exec_module(launcher)
import desktop


def orchestration_case(ipc, outcome):
    actions, events = Queue(), []
    state = {'visible': True, 'placeholder': True, 'url': '#control=kept', 'draft': 'unsent draft'}
    tray = None
    attempts = 0

    def enqueue_exit():
        if ipc:
            actions.put(('quit', Queue()))
        else:
            tray.exit()

    class Tray:
        def __init__(self, _, show, pet, exit_callback):
            nonlocal tray
            tray = self
            self.exit = exit_callback
        def start(self): return True
        def set_tooltip(self, text): pass
        def hide_icon(self): events.append('icon hidden')
        def restore_icon(self): events.append('icon restored')
        def close(self): events.append('tray closed')

    class Renderer:
        def __init__(self):
            self.process = None
            self.saved = None
            self.suspends = 0
        def show(self, url):
            self.process = SimpleNamespace(is_alive=lambda: True)
            events.append('live renderer shown')
            enqueue_exit()
            return True
        def poll_shown(self): return False
        def suspend_for_exit(self):
            self.suspends += 1
            self.saved = dict(state)
            state.update(visible=False, placeholder=False)
            events.append('window and placeholder hidden')
            if outcome == 'hide_error' and self.suspends == 1:
                raise RuntimeError('fixture hide acknowledgement missing')
        def restore_after_exit(self):
            if self.saved is None:
                return
            state.update(self.saved)
            self.saved = None
            assert state['visible'] and state['placeholder']
            assert state['url'] == '#control=kept' and state['draft'] == 'unsent draft'
            events.append('same renderer restored')
            enqueue_exit()
        def close(self):
            events.append('renderer destroyed')
            self.process = None

    def shutdown(**kwargs):
        nonlocal attempts
        attempts += 1
        assert not state['visible'] and not state['placeholder']
        events.append('slow backend begins')
        # The ordering assertion is independent of a long wall-clock sleep.
        if attempts == 1 and outcome == 'busy':
            return False
        if attempts == 1 and outcome == 'error':
            raise RuntimeError('fixture backend failure')
        return True

    with patch.dict(sys.modules, {'desktop': SimpleNamespace(NativeTray=Tray, native_window=lambda *a: None)}), \
            patch.object(launcher, 'DesktopWindow', Renderer), \
            patch.object(launcher, 'exit_cockpit', shutdown), \
            patch.object(launcher, 'desktop_pet'), \
            patch.object(launcher.logging, 'exception'), \
            patch.object(launcher.ctypes.windll.user32, 'MessageBoxW'):
        launcher.run_desktop(actions, launcher.URL, False)
    assert events.index('window and placeholder hidden') < events.index('slow backend begins')
    assert events.index('slow backend begins') < events.index('renderer destroyed')
    if outcome != 'accepted':
        assert events.count('same renderer restored') == 1
    if outcome == 'hide_error':
        assert attempts == 1, 'Failed concealment must not issue a shutdown request'
    return events


for ipc in (False, True):
    for outcome in ('accepted', 'busy', 'error', 'hide_error'):
        orchestration_case(ipc, outcome)


def failed_restore_receipt(outcome, hide_error=False):
    actions, receipts, events = Queue(), [], []
    count = 0
    hides = 0
    class Tray:
        def __init__(self, *args): pass
        def start(self): return True
        def set_tooltip(self, text): pass
        def hide_icon(self):
            nonlocal hides
            hides += 1
            if hide_error and hides == 1:
                raise RuntimeError('fixture tray hide failure')
        def close(self): pass
        def restore_icon(self):
            events.append('icon restored despite window failure')
            reply = Queue()
            receipts.append(reply)
            actions.put(('quit', reply))
    class Renderer:
        process = None
        def poll_shown(self): return False
        def suspend_for_exit(self): pass
        def restore_after_exit(self): raise RuntimeError('fixture restore failure')
        def close(self): pass
    def shutdown(**kwargs):
        nonlocal count
        count += 1
        if count == 1 and not hide_error:
            if outcome == 'error': raise RuntimeError('fixture shutdown failure')
            return False
        return True
    reply = Queue()
    receipts.append(reply)
    actions.put(('quit', reply))
    with patch.dict(sys.modules, {'desktop': SimpleNamespace(NativeTray=Tray, native_window=lambda *a: None)}), \
            patch.object(launcher, 'DesktopWindow', Renderer), \
            patch.object(launcher, 'exit_cockpit', shutdown), \
            patch.object(launcher.logging, 'exception'), \
            patch.object(launcher.ctypes.windll.user32, 'MessageBoxW', side_effect=AssertionError('IPC quit must not open a modal')):
        launcher.run_desktop(actions, launcher.URL, True)
    first = receipts[0].get_nowait()
    assert first['status'] == outcome and first['visibility_restored'] is False
    assert receipts[0].empty(), 'Exactly one definite receipt, including restoration failure'
    assert receipts[1].get_nowait()['status'] == 'accepted'
    assert events == ['icon restored despite window failure']
    if hide_error:
        assert count == 1, 'Tray hide failure must not dispatch backend shutdown'


for outcome in ('busy', 'error'):
    failed_restore_receipt(outcome)
failed_restore_receipt('error', hide_error=True)


class Event:
    def __init__(self):
        self.event = threading.Event()
        self.handlers = []
        self.waiting = threading.Event()
    def __iadd__(self, callback):
        self.handlers.append(callback)
        return self
    def is_set(self): return self.event.is_set()
    def wait(self, timeout):
        self.waiting.set()
        return self.event.wait(timeout)
    def fire(self):
        self.event.set()
        for callback in self.handlers: callback()


def child_case(initially_visible, window_state):
    events = []
    class Window:
        def __init__(self):
            self.events = SimpleNamespace(**{name: Event() for name in ('shown', 'loaded', 'closing')})
            self.native = SimpleNamespace(Visible=initially_visible, WindowState=window_state)
            self.url, self.draft = '#control=original', 'draft must survive'
        def hide(self):
            events.append('hide')
            self.native.Visible = False
        def show(self):
            events.append('show')
            self.native.Visible = True
        def restore(self):
            events.append('restore')
            self.native.WindowState = 'normal'
        def evaluate_js(self, text): events.append(('evaluate', text))
        def destroy(self): events.append('destroy')
    window = Window()
    parent_pipe, child_pipe = multiprocessing.Pipe()
    closing = threading.Event()
    fake_webview = SimpleNamespace(create_window=lambda *a, **kw: window, settings={})
    def start(receive, **kwargs):
        window.events.shown.fire()
        receive()
    fake_webview.start = start
    with tempfile.TemporaryDirectory(prefix='cockdex-exit-visibility-') as directory, \
            patch.dict(sys.modules, {'webview': fake_webview}), \
            patch.object(desktop.ctypes.windll.shell32, 'SetCurrentProcessExplicitAppUserModelID'), \
            patch.object(desktop, '_native_window_visible', lambda value: value.native.Visible):
        worker = threading.Thread(target=desktop.native_window,
                                  args=(launcher.URL, Path(directory), ROOT, child_pipe, closing))
        worker.start()
        try:
            assert parent_pipe.poll(1) and parent_pipe.recv() == {'event': 'shown'}
            parent_pipe.send(launcher.URL + '#control=pending')
            assert window.events.loaded.waiting.wait(1), 'Fixture must enter pending page load'
            parent_pipe.send({'command': 'suspend', 'token': 'owned-token'})
            assert parent_pipe.poll(1), 'A never-loaded fragment must not block concealment'
            assert parent_pipe.recv() == {'event': 'suspended', 'token': 'owned-token'}
            assert not window.native.Visible
            assert 'destroy' not in events and not any(isinstance(e, tuple) for e in events)
            parent_pipe.send({'command': 'resume', 'token': 'different-token'})
            assert parent_pipe.poll(1) and parent_pipe.recv() == {'event': 'visibility_error', 'token': 'different-token'}
            assert not window.native.Visible, 'An unmatched restore must not acknowledge or reveal the window'
            parent_pipe.send({'command': 'resume', 'token': 'owned-token'})
            assert parent_pipe.poll(1) and parent_pipe.recv() == {'event': 'resumed', 'token': 'owned-token'}
            assert window.native.Visible is initially_visible
            assert window.native.WindowState == window_state
            assert window.url == '#control=original' and window.draft == 'draft must survive'
            assert events == ['hide', *(['show'] if initially_visible else [])]
        finally:
            parent_pipe.send(None)
            worker.join(1)
            assert not worker.is_alive(), 'Owned fake window must terminate'
            parent_pipe.close()
            child_pipe.close()
    assert closing.is_set()


for visible, window_state in ((True, 'normal'), (True, 'minimized'), (True, 'maximized'), (False, 'normal')):
    child_case(visible, window_state)


# A late suspend acknowledgement may precede the resume acknowledgement after
# a bounded concealment timeout. It is not a resume failure or a new request.
replies = iter([{'event': 'suspended', 'token': 'late'}, {'event': 'resumed', 'token': 'late'}])
owner = launcher.DesktopWindow()
owner.process = SimpleNamespace(is_alive=lambda: True)
owner.connection = SimpleNamespace(poll=lambda timeout: True, recv=lambda: next(replies))
owner._visibility_reply('late', 'resumed', timeout=.1)
owner.connection = SimpleNamespace(poll=lambda timeout: False)
started = time.monotonic()
try:
    owner._visibility_reply('missing', 'suspended', timeout=.02)
except RuntimeError:
    pass
else:
    raise AssertionError('A missing hide acknowledgement must fail, not authorize shutdown')
assert time.monotonic() - started < .5


# The real helper marshals property access through WinForms Invoke. This fake
# checks that source contract only; it is not native UI-thread/runtime proof.
class Native:
    inside_invoke = False
    @property
    def Visible(self):
        assert self.inside_invoke
        return True
    def Invoke(self, callback):
        self.inside_invoke = True
        try: return callback()
        finally: self.inside_invoke = False
class Func:
    def __class_getitem__(cls, kind): return lambda callback: callback
with patch.dict(sys.modules, {'System': SimpleNamespace(Boolean=bool, Func=Func)}):
    assert desktop._native_window_visible(SimpleNamespace(native=Native()))


# Loading feedback is concealed synchronously and restored only if it was open.
loading = desktop.NativeLoadingWindow()
calls = []
loading.thread = SimpleNamespace(is_alive=lambda: True)
loading.hwnd = 42
loading.user = SimpleNamespace(ShowWindow=lambda hwnd, cmd: calls.append((hwnd, cmd)))
snapshot = loading.suspend()
assert snapshot and loading.suspended and calls == [(42, 0)]
loading.resume(snapshot)
assert not loading.suspended and calls[-1] == (42, 5)
loading.suspend()
loading.done.set()  # Renderer announced shown while shutdown was pending.
before = len(calls)
loading.resume(True)
assert len(calls) == before, 'Do not resurrect a completed loading placeholder'

print('PASS exit visibility: live renderer/placeholder hidden before shutdown; tray+IPC accepted/busy/error/hide-failure; failed restoration still replies; same draft/URL/state restored; never-loaded fragment does not block hide; UI Invoke contract; bounded missing/late ack and loading races')
