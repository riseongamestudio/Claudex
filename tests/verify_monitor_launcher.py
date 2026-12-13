"""Native tray orchestration without launching the live backend or desktop."""
import importlib.util
from importlib.machinery import SourceFileLoader
from pathlib import Path
from queue import Queue
import sys
from types import SimpleNamespace
from unittest.mock import patch
from urllib.error import HTTPError, URLError

ROOT = Path(__file__).resolve().parents[1] / 'app'
loader = SourceFileLoader('launcher_contract', str(ROOT / 'launcher.pyw'))
module = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
loader.exec_module(module)


def run_case(background, tray_ready=True, exit_decisions=None, open_from_tray=False, ipc_quit=False, ipc_failure=False):
    actions, events = Queue(), []
    tray = None

    class Tray:
        def __init__(self, _, show, pet, exit_callback):
            self.show = show
            self.pet = pet
            self.exit = exit_callback

        def start(self):
            nonlocal tray
            tray = self
            if background and tray_ready:
                if ipc_quit:
                    actions.put(('quit', Queue()))
                else:
                    self.show() if open_from_tray else self.exit()
            return tray_ready

        def close(self):
            events.append('tray closed')

        def set_tooltip(self, value):
            events.append(('tooltip', value))

        def hide_icon(self):
            events.append('tray hidden')

        def restore_icon(self):
            events.append('tray restored')
            self.exit()

    class Renderer:
        def __init__(self):
            self.process = None

        def show(self, url):
            events.append(('renderer started', url))
            self.process = SimpleNamespace(is_alive=lambda: False, exitcode=0)
            tray.pet()
            tray.exit()
            return True

        def poll_shown(self):
            return False

        def acknowledge_open(self):
            events.append('opening acknowledged')

        def suspend_for_exit(self):
            pass  # These legacy cases have no live visible renderer at exit.

        def restore_after_exit(self):
            pass

        def close(self):
            if self.process:
                events.append('renderer closed')
                self.process = None

    def request(route, body):
        events.append((route, body))
        if ipc_failure and route == 'desktop/shutdown' and events.count((route, body)) == 1:
            raise URLError('fixture unavailable')

    fake_desktop = SimpleNamespace(NativeTray=Tray,
                                  native_window=lambda url, *_: events.append(('fallback window', url)))
    original_exit = module.exit_cockpit
    decisions = iter(exit_decisions) if exit_decisions else None
    with patch.dict(sys.modules, {'desktop': fake_desktop}), patch.object(module, 'DesktopWindow', Renderer), \
            patch.object(module, 'desktop_request', request), \
            patch.object(module, 'exit_cockpit', lambda **kwargs: next(decisions) if decisions else original_exit(**kwargs)), \
            patch.object(module, 'desktop_pet', lambda resume: events.append(('pet lifecycle', resume))):
        module.run_desktop(actions, module.URL + '#settings=pet', background)
    return events


assert run_case(background=True) == ['tray hidden', ('desktop/shutdown', {'force': False}), 'tray closed']
assert run_case(background=True, ipc_quit=True) == ['tray hidden', ('desktop/shutdown', {'force': False}), 'tray closed']
assert run_case(background=True, ipc_quit=True, exit_decisions=[False, True]) == ['tray hidden','tray restored','tray hidden','tray closed']
with patch.object(module, 'listening', return_value=True):
    failed_quit = run_case(background=True, ipc_quit=True, ipc_failure=True)
assert failed_quit == ['tray hidden', ('desktop/shutdown', {'force': False}), 'tray restored', 'tray hidden', ('desktop/shutdown', {'force': False}), 'tray closed']
assert run_case(background=True, exit_decisions=[False, True]) == ['tray hidden','tray restored','tray hidden','tray closed']
opened = run_case(background=True, open_from_tray=True)
assert opened.index('opening acknowledged') < opened.index(('renderer started',module.URL)), 'Visible acknowledgement must precede renderer startup'
assert opened.index('tray hidden') < opened.index(('desktop/shutdown',{'force':False})), 'Hide tray before waiting on backend'
assert run_case(background=True, tray_ready=False) == [
    ('pet lifecycle', True), ('fallback window', module.URL + '#settings=pet'), 'tray closed']
normal = run_case(background=False)
assert normal == [('renderer started', module.URL + '#settings=pet'), ('tray hidden'),
                  ('pet lifecycle', True), 'renderer closed', ('pet lifecycle', False),
                  ('pet', {'enabled': True, 'show': True}),
                  ('desktop/shutdown', {'force': False}), 'tray closed']
requests = []


def busy_request(route, body):
    requests.append((route, body))
    if not body['force']:
        raise HTTPError('http://fixture', 409, 'busy', {}, None)


with patch.object(module, 'desktop_request', busy_request):
    with patch.object(module.ctypes.windll.user32, 'MessageBoxW', side_effect=AssertionError('Updater must not show modal')):
        assert not module.exit_cockpit(confirm_busy=False)
    requests.clear()
    with patch.object(module.ctypes.windll.user32, 'MessageBoxW', lambda *args: 7):
        assert not module.exit_cockpit()
        assert requests == [('desktop/shutdown', {'force': False})]
    with patch.object(module.ctypes.windll.user32, 'MessageBoxW', lambda *args: 6):
        assert module.exit_cockpit()
        assert requests[-2:] == [('desktop/shutdown', {'force': False}), ('desktop/shutdown', {'force': True})]

with patch.object(module, 'desktop_request', side_effect=URLError('Connection refused')):
    with patch.object(module, 'listening', return_value=False):
        assert module.exit_cockpit()
    with patch.object(module, 'listening', return_value=True):
        try:
            module.exit_cockpit()
        except URLError:
            pass
        else:
            raise AssertionError('An active backend connection error must remain visible')

print('PASS background starts no renderer, closing renderer keeps backend, tray actions, busy exit and offline exit remain available.')

# Windows ShellExecute canonicalizes an authority-only URI by adding '/'.
for path in ('', '/'):
    with patch.object(sys, 'argv', ['Cockdex.exe', 'cockdex://respond' + path + '?token=' + 'a' * 43]), patch.object(module, 'desktop_request', return_value={'accepted': True}) as response:
        assert module.notification_tap() == {'accepted': True}
        response.assert_called_once_with('notification/respond', {'token': 'a' * 43})
for suffix in ('/extra?token=' + 'a' * 43, '/?token=' + 'a' * 43 + '#bad', '/?token=' + 'a' * 43 + '&token=' + 'b' * 43):
    with patch.object(sys, 'argv', ['Cockdex.exe', 'cockdex://respond' + suffix]), patch.object(module, 'desktop_request') as response:
        try: module.notification_tap()
        except ValueError: pass
        else: raise AssertionError('Invalid notification URI accepted')
        response.assert_not_called()
print('PASS Windows notification protocol: canonical root slash accepted, paths/fragments/duplicate tokens rejected')
