"""Verify crash-only tray recovery without using the installed server or touching user data."""
from importlib.machinery import SourceFileLoader
from importlib.util import module_from_spec, spec_from_loader
from pathlib import Path
from queue import Queue
from unittest.mock import patch, Mock
import subprocess
import sys

loader = SourceFileLoader('recovery_launcher', str(Path(__file__).resolve().parents[1] / 'app/launcher.pyw'))
launcher = module_from_spec(spec_from_loader(loader.name, loader))
loader.exec_module(launcher)
actions = Queue()

with patch.object(launcher, 'listening', return_value=True), patch.object(launcher, 'healthy', return_value=True), \
        patch.object(launcher, 'spawn_backend') as spawn:
    assert launcher.start_server() is None
    observer = launcher.BackendRecovery(None, actions)
    observer.failed(None)
    spawn.assert_not_called()
    assert actions.empty()

def child(code):
    return subprocess.Popen([sys.executable, '-I', '-c', f'raise SystemExit({code})'],
                            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

with patch.object(launcher, 'listening', return_value=False), patch.object(launcher, 'spawn_backend', side_effect=lambda: child(0)) as spawn:
    original = child(17)
    observer = launcher.BackendRecovery(original, actions)
    assert actions.get(timeout=8) == ('backend_failed', original)
    assert original.returncode == 17
    observer.failed(original)
    observer.failed(original)
    assert observer.failures == 1
    assert actions.get(timeout=5) == ('backend_retry', 1)
    observer.recover(1)
    observer.recover(1)
    observer.failed(original)
    spawn.assert_called_once()
    assert observer.process.wait(timeout=8) == 0
    assert actions.empty()

with patch.object(launcher.threading, 'Timer') as timer, patch.object(launcher, 'spawn_backend', side_effect=OSError('transient')) as spawn:
    with patch.object(launcher, 'listening', return_value=True):
        observer = launcher.BackendRecovery(None, actions)
        observer.retry()
        observer.recover(1)
        spawn.assert_not_called()
    with patch.object(launcher, 'listening', return_value=False):
        for index in range(1, 9):
            observer.recover(index)
        assert [call.args[0] for call in timer.call_args_list] == [1, 2, 4, 8, 16, 32, 60, 60, 60]
        observer.recover(1)
        assert spawn.call_count == 8
with patch.object(launcher, 'listening', return_value=False), patch.object(launcher, 'healthy', return_value=True), \
        patch.object(launcher, 'spawn_backend') as spawn:
    process = Mock()
    process.poll.return_value = None
    spawn.return_value = process
    assert launcher.start_server() is process
print('PASS owned child failure, clean exit, duplicate and stale events, port ownership, bounded retries')
