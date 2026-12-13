"""Saved launch visibility, isolated preferences and mocked native orchestration."""
import importlib.util
from importlib.machinery import SourceFileLoader
import json
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1] / 'app'
loader = SourceFileLoader('launch_visibility_fixture', str(ROOT / 'launcher.pyw'))
module = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
loader.exec_module(module)
from desktop import StartupPreference

with tempfile.TemporaryDirectory(prefix='cockdex-launch-visibility-') as directory:
    folder = Path(directory)
    path = folder / 'desktop-settings.json'
    def decision(args):
        with patch.object(sys, 'argv', ['Cockdex.exe', *args]):
            return module.launch_background(folder)
    assert decision([]) is False, 'First manual launch must remain reachable'
    assert decision(['--background']) is True
    for enabled in (False, True):
        for show in (False, True):
            path.write_text(json.dumps({'startup_enabled': enabled, 'show_window': show}))
            original = path.read_bytes()
            assert decision([]) is (not show), 'Ordinary launch ignored saved visibility'
            assert decision(['--background']) is True, 'Explicit background launch showed window'
            assert decision(['--show']) is False
            assert decision(['cockdex://settings?section=pair']) is False
            assert decision(['cockdex://request?thread=00000000-0000-0000-0000-000000000001&request=test']) is False
            assert path.read_bytes() == original, 'Read-only launch policy rewrote preferences'
    # The same computed decision must drive both existing-instance activation
    # and a fresh process renderer, not only the Windows Run command.
    for show, primary in ((False, True), (True, True), (False, False), (True, False)):
        path.write_text(json.dumps({'startup_enabled': True, 'show_window': show}))
        events = []
        class Gate:
            def __init__(self, activate, *, activate_window=True, quit_action=None):
                self.primary = primary
                events.append(('gate', activate_window))
            def close(self): events.append('closed')
        with patch.object(sys, 'argv', ['Cockdex.exe']), \
             patch.object(module, 'notification_tap', return_value=None), \
             patch.object(module, 'migrate_app_data', return_value=folder), \
             patch.object(module, 'WindowGate', Gate), \
             patch.object(module, 'register_protocol'), \
             patch.object(module, 'start_server'), \
             patch.object(module, 'listening', return_value=False), \
             patch.object(module.logging, 'basicConfig'), \
             patch.object(module, 'RotatingFileHandler', return_value=None), \
             patch.dict(sys.modules, {'notifications': SimpleNamespace(install_shortcut=lambda *a: None,
                                register_shortcut_app_id=lambda: None)}), \
             patch.object(module, 'run_desktop', side_effect=lambda actions, url, background, backend: events.append(('fresh', background))):
            assert module.main() == 0
        assert events == [('gate', show), *([('fresh', not show)] if primary else []), 'closed']
print('PASS launch visibility: saved tray/window mode on fresh and existing process, first launch, explicit background/show/deep-link, startup opt-out independence, no settings/registry writes')
