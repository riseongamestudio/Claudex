"""Inspect hook discovery in the installed engine without starting any model turn."""
import json
import os
import queue
import subprocess
import sys
import threading
import time
import tempfile
from pathlib import Path

engine, cwd = sys.argv[1:3]
environment = os.environ.copy()
environment['CODEX_HOME'] = os.path.expanduser('~/.codex')
scratch = tempfile.TemporaryDirectory(prefix='cockdex-hook-read-')
scratch_path = Path(scratch.name).as_posix()
process = subprocess.Popen([engine, '-c', f'log_dir="{scratch_path}/logs"', '-c', f'sqlite_home="{scratch_path}/state"', '--enable', 'hooks', 'app-server'], env=environment, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                           stderr=subprocess.PIPE, text=True, encoding='utf-8', errors='replace', creationflags=0x08000000)
messages = queue.Queue()
diagnostics = {'stderr_lines': 0, 'access_denied': False, 'config_error': False, 'lock_error': False}
diagnostics['error_components'] = []
def read_errors():
    for line in process.stderr:
        diagnostics['stderr_lines'] += 1
        lowered = line.lower()
        diagnostics['access_denied'] |= any(value in lowered for value in ('access is denied', 'permission denied', 'os error 5', 'access denied'))
        diagnostics['config_error'] |= 'config' in lowered and any(value in lowered for value in ('error', 'failed', 'invalid'))
        diagnostics['lock_error'] |= 'lock' in lowered and any(value in lowered for value in ('error', 'failed', 'held'))
        if any(value in lowered for value in ('error', 'failed', 'denied')):
            for component in ('auth', 'config', 'log', 'sqlite', 'plugin', 'hook', 'cache', 'lock', 'sandbox'):
                if component in lowered and component not in diagnostics['error_components']:
                    diagnostics['error_components'].append(component)
threading.Thread(target=read_errors, daemon=True).start()
def read():
    for line in process.stdout:
        try:
            messages.put(json.loads(line))
        except ValueError:
            pass
threading.Thread(target=read, daemon=True).start()
def send(value):
    process.stdin.write(json.dumps(value) + '\n')
    process.stdin.flush()
def result(identity):
    deadline = time.monotonic() + 150
    while True:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise TimeoutError('Native engine did not return the diagnostic response before its startup deadline')
        try:
            message = messages.get(timeout=min(10, remaining))
        except queue.Empty:
            if process.poll() is not None:
                raise RuntimeError(f'Native diagnostic engine exited with code {process.returncode}')
            continue
        if message.get('id') == identity:
            if 'error' in message:
                raise RuntimeError(json.dumps(message['error']))
            return message['result']
try:
    print('Starting read-only hook discovery; no thread or model turn will be created.', flush=True)
    send({'id': 1, 'method': 'initialize', 'params': {'clientInfo': {'name': 'cockdex_hook_diagnostic', 'version': '1'}, 'capabilities': {'experimentalApi': True}}})
    result(1)
    send({'method': 'initialized'})
    send({'id': 3, 'method': 'config/read', 'params': {'includeLayers': False, 'cwd': cwd}})
    config = result(3).get('config', {})
    print(json.dumps({'model': config.get('model'), 'features': {key: value for key, value in config.get('features', {}).items() if 'hook' in key}, 'hooks': config.get('hooks')}, ensure_ascii=False))
    send({'id': 2, 'method': 'hooks/list', 'params': {'cwds': [cwd]}})
    print(json.dumps(result(2), ensure_ascii=False))
finally:
    process.stdin.close()
    try:
        process.wait(timeout=5)
    except subprocess.TimeoutExpired:
        process.terminate()
        process.wait(timeout=5)
    print(json.dumps({'diagnostic_engine_exit': process.returncode, **diagnostics}), flush=True)
    scratch.cleanup()
