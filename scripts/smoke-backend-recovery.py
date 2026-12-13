"""Exercise the launcher with an isolated frozen server and a disposable profile."""
import argparse
from importlib.machinery import SourceFileLoader
from importlib.util import module_from_spec, spec_from_loader
import os
from pathlib import Path
from queue import Queue, Empty
import socket
import subprocess
import tempfile
import time
from unittest.mock import patch

parser = argparse.ArgumentParser()
parser.add_argument('executable', type=Path)
exe = parser.parse_args().executable.resolve(strict=True)
loader = SourceFileLoader('launch_test', str(Path(__file__).resolve().parents[1] / 'app/launcher.pyw'))
app = module_from_spec(spec_from_loader(loader.name, loader))
loader.exec_module(app)
with socket.socket() as probe:
    probe.bind(('127.0.0.1', 0))
    port = probe.getsockname()[1]
assert port != 8765
app.URL = f'http://127.0.0.1:{port}/'
with tempfile.TemporaryDirectory(prefix='cockdex-recovery-') as temp:
    env = os.environ.copy()
    for key in ('USERPROFILE', 'HOME', 'LOCALAPPDATA', 'APPDATA', 'CODEX_HOME'):
        env[key] = str(Path(temp) / key.lower())
        Path(env[key]).mkdir()
    env['HOMEDRIVE'], env['HOMEPATH'] = os.path.splitdrive(env['USERPROFILE'])
    children = []
    def launch():
        child = subprocess.Popen([str(exe), '--backend', '--host', '127.0.0.1', '--no-discovery',
                                  '--port', str(port)], cwd=temp, env=env, creationflags=subprocess.CREATE_NO_WINDOW)
        children.append(child)
        return child
    def listening():
        with socket.socket() as probe:
            probe.settimeout(.3)
            return probe.connect_ex(('127.0.0.1', port)) == 0
    with patch.object(app, 'listening', listening), patch.object(app, 'spawn_backend', launch):
        try:
            assert not listening()
            queue = Queue()
            original = app.start_server()
            observer = app.BackendRecovery(original, queue)
            identity = Path(env['LOCALAPPDATA']) / 'Cockdex/connection-identity.json'
            assert identity.is_file()
            before = identity.read_bytes()
            started = time.monotonic()
            original.terminate()  # Only the disposable server we just started.
            assert queue.get(timeout=10) == ('backend_failed', original)
            observer.failed(original)
            assert queue.get(timeout=5) == ('backend_retry', 1)
            observer.recover(1)
            deadline = started + 25
            while not app.healthy():
                assert time.monotonic() < deadline and observer.process.poll() is None
                time.sleep(.1)
            assert len(children) == 2 and observer.process is children[1]
            assert identity.read_bytes() == before
            elapsed = time.monotonic() - started
            assert app.desktop_request('desktop/shutdown', {'force': False})['pid'] == observer.process.pid
            assert observer.process.wait(timeout=10) == 0
            try:
                raise AssertionError(queue.get(timeout=1.25))
            except Empty:
                pass
            assert not listening()
            print(f'PASS isolated crash to HTTP 200 in {elapsed:.2f}s, identity unchanged, explicit exit stays closed')
        finally:
            for child in children:
                if child.poll() is None:
                    child.terminate()
                    child.wait(timeout=10)
