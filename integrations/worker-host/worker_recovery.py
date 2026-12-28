"""Read-only proof that an idle, completed private owner can be replaced.

Never kills a process, forces a lock, creates a thread or replays input. The
replacement host repeats this proof while holding the original host.lock and
checks bounded native terminal metadata before advertising readiness.
"""
from contextlib import contextmanager
import ctypes
from ctypes import wintypes
import hashlib
import json
import os
from pathlib import Path
import sys
import uuid


def digest(value):
    return hashlib.sha256(value).hexdigest()


def read_json(file, maximum=262144):
    file = Path(file)
    if file.is_symlink() or not file.is_file() or file.stat().st_size > maximum:
        raise RuntimeError('Recovery metadata is not a bounded regular file')
    raw = file.read_bytes()
    if len(raw) > maximum:
        raise RuntimeError('Recovery metadata changed during read')
    value = json.loads(raw.decode('utf-8'))
    if not isinstance(value, dict):
        raise RuntimeError('Recovery metadata must be an object')
    return value, digest(raw)


def process_absent(pid):
    if isinstance(pid, bool) or not isinstance(pid, int) or pid <= 0:
        raise RuntimeError('Invalid old owner PID')
    if os.name == 'nt':
        kernel = ctypes.WinDLL('kernel32', use_last_error=True)
        kernel.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
        kernel.OpenProcess.restype = wintypes.HANDLE
        kernel.GetExitCodeProcess.argtypes = [wintypes.HANDLE, ctypes.POINTER(wintypes.DWORD)]
        kernel.CloseHandle.argtypes = [wintypes.HANDLE]
        handle = kernel.OpenProcess(0x1000, False, pid)
        if not handle:
            if ctypes.get_last_error() == 87:  # no such process, not access denied
                return True
            raise RuntimeError('Windows could not verify the old owner process')
        try:
            code = wintypes.DWORD()
            if not kernel.GetExitCodeProcess(handle, ctypes.byref(code)):
                raise RuntimeError('Windows could not verify the old owner exit')
            return code.value != 259  # STILL_ACTIVE includes an ambiguous reused PID
        finally:
            kernel.CloseHandle(handle)
    if sys.platform.startswith('linux'):
        try:
            Path('/proc', str(pid)).stat()
            return False
        except FileNotFoundError:
            return True
    raise RuntimeError('Private owner recovery OS proof is unsupported on this platform')


@contextmanager
def available_host_lock(state):
    file = Path(state) / 'host.lock'
    if file.is_symlink() or not file.is_file() or file.stat().st_size < 1:
        raise RuntimeError('The existing host lock is unavailable')
    with file.open('r+b') as guard:
        if os.name == 'nt':
            import msvcrt
            guard.seek(0)
            msvcrt.locking(guard.fileno(), msvcrt.LK_NBLCK, 1)
            try:
                yield
            finally:
                guard.seek(0)
                msvcrt.locking(guard.fileno(), msvcrt.LK_UNLCK, 1)
        else:
            import fcntl
            fcntl.flock(guard.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
            try:
                yield
            finally:
                fcntl.flock(guard.fileno(), fcntl.LOCK_UN)


def recovery_metadata(state, expected, absent=process_absent):
    state = Path(state)
    status, status_hash = read_json(state / 'status.json')
    life, life_hash = read_json(state / 'worker-status.json')
    operations_file = state / 'operations.json'
    try:
        operations_file.lstat()
    except FileNotFoundError:
        # Host.send creates this file lazily. A worker that has received only
        # framework owner RPCs legitimately has no local-send ledger yet. Bind
        # that exact absence into the proof; appearance before replacement is
        # a change, never an empty-ledger fallback for unreadable/corrupt data.
        operations, operations_hash = {}, digest(b'claudex-operations-absent-v1')
    else:
        operations, operations_hash = read_json(operations_file, 1048576)
    if (status.get('pid') != expected['old_pid'] or status.get('thread_id') != expected['thread_id']
            or status.get('execution_route') != 'private'
            or status.get('name') != expected['name'] or status.get('model') != expected['model']
            or status.get('effort') != expected['effort']
            or status.get('status') not in ('idle', 'disconnected') or status.get('turn_id') is not None
            or status.get('pending_requests') != []):
        raise RuntimeError('Saved owner was not verifiably idle with the same identity/configuration')
    guard = status.get('execution_guard', {})
    if (guard.get('process_memory_bytes') != expected['process_memory_bytes']
            or guard.get('process_memory_limit') != 'windows-private-job-per-process-commit'):
        raise RuntimeError('Saved private execution guard changed')
    terminal, current = life.get('last_terminal', {}), life.get('current_turn', {})
    turn_id = terminal.get('turn_id')
    if (life.get('v') != 1 or life.get('thread_id') != expected['thread_id'] or life.get('hold') is not None
            or life.get('state') not in ('completed', 'disconnected')
            or terminal.get('status') != 'completed' or terminal.get('thread_id') != expected['thread_id']
            or not isinstance(turn_id, str) or not turn_id or len(turn_id) > 256
            or not isinstance(current, dict) or current.get('id') != turn_id
            or life.get('retry', {}).get('state') != 'none'):
        raise RuntimeError('No exact completed terminal, or stop/pause/cancel/retry remains unresolved')
    if any(not isinstance(record, dict) or record.get('status') != 'accepted' or record.get('queue_id')
           for record in operations.values()):
        raise RuntimeError('An input receipt or queued input remains unresolved; recovery cannot replay it')
    if absent(expected['old_pid']) is not True:
        raise RuntimeError('The old private owner still exists; no replacement was started')
    return {'status_sha256': status_hash, 'lifecycle_sha256': life_hash,
            'operations_sha256': operations_hash, 'completed_turn_id': turn_id}


def verify_recovery(state, expected, *, absent=process_absent, lock=available_host_lock):
    with lock(state):
        return {'v': 1, 'kind': 'completed-private-recovery', **expected,
                **recovery_metadata(state, expected, absent), 'verified': True}


def validate_proof(state, file, *, thread_id, name, model, effort, process_memory_bytes, absent=process_absent):
    proof, _ = read_json(file)
    if (proof.get('v') != 1 or proof.get('kind') != 'completed-private-recovery' or proof.get('verified') is not True
            or proof.get('thread_id') != thread_id or proof.get('name') != name
            or proof.get('model') != model or proof.get('effort') != effort
            or proof.get('process_memory_bytes') != process_memory_bytes
            or proof.get('state_dir') != str(Path(state).resolve())
            or proof.get('codex_home') != str(Path(os.environ.get('CODEX_HOME') or Path.home() / '.codex').resolve())):
        raise RuntimeError('Private recovery proof identity/configuration changed')
    uuid.UUID(proof['recovery_id'])
    current = recovery_metadata(state, proof, absent)
    if any(proof.get(key) != value for key, value in current.items()):
        raise RuntimeError('Private recovery metadata changed after verification')
    return proof


def confirm_native_terminal(connection, proof, response):
    if (response.get('thread', {}).get('id') != proof['thread_id']
            or response.get('model') != proof['model'] or response.get('reasoningEffort') != proof['effort']):
        raise RuntimeError('Native recovered model/effort/UUID changed; no input was sent')
    # Current CLI schema: metadata-only newest turn, no history hydration.
    page = connection.rpc('thread/turns/list', {'threadId': proof['thread_id'], 'limit': 1,
                                              'sortDirection': 'desc', 'itemsView': 'notLoaded'})
    rows = page.get('data')
    native_status = rows[0].get('status') if isinstance(rows, list) and len(rows) == 1 and isinstance(rows[0], dict) else None
    if isinstance(native_status, dict):
        native_status = native_status.get('type')
    if (not isinstance(rows, list) or len(rows) != 1 or not isinstance(rows[0], dict)
            or rows[0].get('id') != proof['completed_turn_id'] or native_status != 'completed'):
        raise RuntimeError('Newest native turn is not the confirmed completed terminal; no input was replayed')
    return {'id': proof['recovery_id'], 'previous_pid': proof['old_pid'],
            'completed_turn_id': proof['completed_turn_id'], 'input_replayed': False}


def main():
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('command', choices=['verify'])
    parser.add_argument('--state', required=True)
    parser.add_argument('--thread-id', required=True)
    parser.add_argument('--old-pid', type=int, required=True)
    parser.add_argument('--recovery-id', required=True)
    parser.add_argument('--name', required=True)
    parser.add_argument('--model', required=True)
    parser.add_argument('--effort', required=True)
    parser.add_argument('--process-memory-bytes', type=int, required=True)
    args = parser.parse_args()
    uuid.UUID(args.thread_id)
    uuid.UUID(args.recovery_id)
    expected = {'thread_id': args.thread_id, 'old_pid': args.old_pid, 'recovery_id': args.recovery_id,
                'state_dir': str(Path(args.state).resolve()), 'name': args.name, 'model': args.model,
                'effort': args.effort, 'process_memory_bytes': args.process_memory_bytes,
                'codex_home': str(Path(os.environ.get('CODEX_HOME') or Path.home() / '.codex').resolve())}
    print(json.dumps(verify_recovery(args.state, expected)))


if __name__ == '__main__':
    try:
        main()
    except Exception as error:
        print(json.dumps({'verified': False, 'error': str(error) if isinstance(error, RuntimeError) else type(error).__name__}))
