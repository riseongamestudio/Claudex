"""Proof for completed idle recovery or explicit terminal owner replacement.

Never kills a process, forces a lock, creates a thread or replays input. The
replacement host repeats this proof while holding the original host.lock and
checks bounded native terminal metadata before advertising readiness.
"""
from contextlib import contextmanager
import ctypes
from ctypes import wintypes
import hashlib
import json
import math
import os
from pathlib import Path
import subprocess
import sys
import uuid


def digest(value):
    return hashlib.sha256(value).hexdigest()


def object_hash(value):
    return digest(json.dumps(value, sort_keys=True, separators=(',', ':'), allow_nan=False).encode('utf-8'))


def process_tree(owner_pid):
    """Metadata-only OS snapshot, including descendants whose parent exited."""
    if os.name == 'nt':
        result = subprocess.run(['powershell.exe', '-NoProfile', '-NonInteractive', '-Command',
            '[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false);'
            'Get-CimInstance Win32_Process | Select-Object ProcessId,ParentProcessId | ConvertTo-Json -Compress'],
            capture_output=True, encoding='utf-8', timeout=10, creationflags=0x08000000)
        if result.returncode or len(result.stdout) > 2_000_000:
            raise RuntimeError('Could not verify the old owner process tree')
        rows = json.loads(result.stdout.lstrip('\ufeff'))
        if not isinstance(rows, list): raise RuntimeError('Invalid process tree snapshot')
        pairs = [(row['ProcessId'], row['ParentProcessId']) for row in rows]
    elif sys.platform.startswith('linux'):
        pairs = []
        for folder in Path('/proc').iterdir():
            if not folder.name.isdigit(): continue
            try:
                text = (folder / 'stat').read_text()
                fields = text[text.rfind(')') + 2:].split()
                pairs.append((int(folder.name), int(fields[1])))
            except FileNotFoundError: continue
    else:
        raise RuntimeError('Owner replacement process tree proof is unsupported')
    descendants, roots = set(), set(owner_pid if isinstance(owner_pid, list) else [owner_pid])
    for _ in range(len(pairs) + 1):
        found = {pid for pid, parent in pairs if parent in roots and pid not in roots}
        if not found: break
        descendants.update(found); roots.update(found)
    return sorted(descendants)


def rollout_file(codex_home, thread_id):
    root = Path(codex_home) / 'sessions'
    matches, visited = [], 0
    for folder, dirs, files in os.walk(root, followlinks=False):
        dirs[:] = sorted(name for name in dirs if not (Path(folder) / name).is_symlink()
                         and not getattr(os.path, 'isjunction', lambda _: False)(Path(folder) / name))
        if len(Path(folder).relative_to(root).parts) >= 3: dirs[:] = []
        visited += len(files) + len(dirs)
        if visited > 50000: raise RuntimeError('Rollout lookup exceeded its bound')
        matches.extend(Path(folder) / name for name in files if name.endswith('-' + thread_id + '.jsonl'))
    if len(matches) != 1 or matches[0].is_symlink():
        raise RuntimeError('No unique exact worker rollout')
    return matches[0]


def require_runner_origin(codex_home, thread_id):
    """Only existing runner sessions may be handed off. Never resume a Desktop chat."""
    with rollout_file(codex_home, thread_id).open('rb') as stream:
        header = stream.readline(2_097_153)
    if not header.endswith(b'\n'):
        raise RuntimeError('Unverified thread origin')
    row = json.loads(header)
    meta = row.get('payload', {})
    if row.get('type') != 'session_meta' or meta.get('id') != thread_id:
        raise RuntimeError('Unverified thread origin')
    origin = str(meta.get('originator') or '').strip().lower()
    source = meta.get('source')
    if (not isinstance(source, str) or source not in ('exec', 'cli', 'vscode', 'appServer', 'app_server')
            or 'desktop' in origin or (source == 'vscode' and not origin)):
        raise RuntimeError('Desktop or unknown session origin: use the original Desktop owner, never worker handoff')


def rollout_terminal(codex_home, thread_id, *, active_turn=None):
    """Exact thread header and bounded immutable tail, never full hydration."""
    file = rollout_file(codex_home, thread_id)
    with file.open('rb') as stream:
        before = os.fstat(stream.fileno())
        header = stream.readline(65537)
        if len(header) > 65536: raise RuntimeError('Invalid rollout identity header')
        meta = json.loads(header)
        if meta.get('type') != 'session_meta' or meta.get('payload', {}).get('id') != thread_id:
            raise RuntimeError('Rollout belongs to another thread')
        start = max(0, before.st_size - 2_000_000)
        stream.seek(start); raw = stream.read(2_000_001)
        after = os.fstat(stream.fileno())
    if (len(raw) > 2_000_000 or before.st_size != after.st_size or before.st_mtime_ns != after.st_mtime_ns
            or not raw.endswith(b'\n')):
        raise RuntimeError('Rollout is still changing or incomplete')
    lines = raw.splitlines()[1:] if start else raw.splitlines()
    latest = None
    active = None
    for line in lines:
        row = json.loads(line)
        payload = row.get('payload', {})
        if not isinstance(payload, dict): raise RuntimeError('Invalid rollout event')
        kind = payload.get('type')
        if row.get('type') == 'event_msg':
            if kind == 'task_started':
                active = payload.get('turn_id')
            elif (kind == 'turn_aborted' and active_turn and active == active_turn
                  and payload.get('turn_id') == active_turn and payload.get('reason') == 'interrupted'):
                # Private app-server observes EOF when its parent crashes and
                # emits an interrupt. A deliberate stop persists hold first.
                pass
            elif kind in ('turn_aborted', 'task_complete', 'shutdown_complete'):
                active = None
        if active and payload.get('turn_id') not in (None, active):
            active = None
        if (latest and latest.get('type') == 'event_msg' and latest['payload'].get('type') == 'task_complete'
                and row.get('type') == 'event_msg' and kind == 'item_completed'):
            ended, started = latest['payload'].get('completed_at'), payload.get('started_at_ms')
            # A delayed completion of work started before the terminal is not
            # a new turn. Reject unknown timing, another thread/turn or a new
            # item begun afterwards, even if its caller reused the turn ID.
            if (payload.get('thread_id') == thread_id and payload.get('turn_id') == latest['payload'].get('turn_id')
                    and isinstance(ended, (int, float)) and not isinstance(ended, bool) and math.isfinite(ended)
                    and isinstance(started, (int, float)) and not isinstance(started, bool) and math.isfinite(started)
                    and 0 < started <= ended * 1000):
                continue
        if row.get('type') in ('response_item', 'turn_context') or (
                row.get('type') == 'event_msg' and kind not in ('token_count', 'thread_settings_applied')):
            latest = row
    if active_turn and active == active_turn:
        return {'path': str(file.resolve()), 'size': after.st_size, 'mtime_ns': str(after.st_mtime_ns),
                'tail_sha256': digest(raw), 'turn_id': active_turn, 'terminal_status': 'interrupted'}
    if (not latest or latest.get('type') != 'event_msg' or latest['payload'].get('type') != 'task_complete'
            or not isinstance(latest['payload'].get('turn_id'), str) or not latest['payload']['turn_id']):
        raise RuntimeError('Newest rollout work is not an exact task_complete')
    error = latest['payload'].get('error')
    from worker_lifecycle import failure_policy
    code = failure_policy(error, 0)['error_code']
    if error is None: terminal_status = 'completed'
    elif (isinstance(error, dict) and code in ('server_overloaded', 'stream_disconnected', 'empty_response')
          and latest['payload'].get('last_agent_message') is None): terminal_status = 'failed'
    else: raise RuntimeError('Rollout terminal error does not qualify for explicit owner replacement')
    return {'path': str(file.resolve()), 'size': after.st_size, 'mtime_ns': str(after.st_mtime_ns),
            'tail_sha256': digest(raw), 'turn_id': latest['payload']['turn_id'], 'terminal_status': terminal_status,
            **({'error_code': code} if terminal_status == 'failed' else {})}


def settled_for_replacement(life, end):
    # Only an operator-authorized replacement. Never schedule historic input.
    if life.get('state') in ('completed', 'disconnected'):
        return life.get('retry', {}).get('state') == 'none'
    retry = life.get('retry') or {}
    terminal = life.get('last_terminal') or {}
    return (life.get('state') == 'failed' and retry.get('state') == 'blocked'
            and retry.get('reason') == 'nontransient_or_unclassified'
            and terminal.get('status') == 'failed' and terminal.get('turn_id') == end.get('turn_id')
            and end.get('terminal_status') == 'failed'
            and end.get('error_code') in ('stream_disconnected', 'empty_response'))


def replacement_projection(status, life):
    # CLI stop may record only these state changes. Inputs, activity, retry,
    # pending requests, terminal receipts and current turn remain immutable.
    projected_status = {key: value for key, value in status.items()
                        if key not in ('status', 'turn_id', 'host_closed', 'lifecycle')}
    projected_life = {key: value for key, value in life.items() if key not in ('hold', 'host_closed')}
    return object_hash(projected_status), object_hash(projected_life)


def operations_metadata(state):
    file = Path(state) / 'operations.json'
    try: file.lstat()
    except FileNotFoundError: return {}, digest(b'claudex-operations-absent-v1')
    return read_json(file, 1048576)


def registered(status):
    return status.get('registration', status)


def effective_settings(status):
    pair = status.get('turn_settings', {key: status.get(key) for key in ('model', 'effort')})
    if (not isinstance(pair, dict) or set(pair) != {'model', 'effort'}
            or not isinstance(pair['model'], str) or not 0 < len(pair['model']) <= 100
            or pair['effort'] not in ('low', 'medium', 'high', 'xhigh', 'max', 'ultra')
            or ('registration' in status and any(status.get(k) != v for k, v in pair.items()))):
        raise RuntimeError('Saved effective turn configuration is inconsistent')
    return pair


def prepare_replacement(state, expected, *, authorize=False, tree=process_tree, terminal=rollout_terminal,
                        probe=None, owner=None):
    """Explicit maintenance intent before CLI stop, never a terminal receipt."""
    if authorize is not True: raise RuntimeError('Explicit owner replacement authorization is required')
    from worker_health import process_identity, legacy_owner
    probe, owner = probe or process_identity, owner or legacy_owner
    status, _ = read_json(Path(state) / 'status.json')
    life, _ = read_json(Path(state) / 'worker-status.json')
    operations, operations_hash = operations_metadata(state)
    if (status.get('pid') != expected['old_pid'] or status.get('thread_id') != expected['thread_id']
            or status.get('execution_route') != 'private' or status.get('name') != expected['name']
            or registered(status).get('model') != expected['model'] or registered(status).get('effort') != expected['effort']
            or status.get('execution_guard', {}).get('process_memory_bytes') != expected['process_memory_bytes']
            or status.get('execution_guard', {}).get('process_memory_limit') != 'windows-private-job-per-process-commit'
            or status.get('status') not in ('idle', 'disconnected') or status.get('pending_requests') != []
            or life.get('v') != 1 or life.get('thread_id') != expected['thread_id'] or life.get('hold') is not None
            or life.get('state') not in ('completed', 'disconnected', 'failed')):
        raise RuntimeError('Owner is active, held or has unresolved work; no replacement intent created')
    if any(not isinstance(record, dict) or record.get('status') != 'accepted' or record.get('queue_id')
           for record in operations.values()):
        raise RuntimeError('Input receipt or queue remains unresolved before replacement')
    end = terminal(expected['codex_home'], expected['thread_id'])
    turn = life.get('current_turn') or {}
    if (not settled_for_replacement(life, end) or status.get('turn_id') not in (None, end['turn_id'])
            or turn.get('id') != end['turn_id']):
        raise RuntimeError('Rollout completion does not match the saved current turn')
    pids = [expected['old_pid'], *tree(expected['old_pid'])]
    identities = []
    for pid in pids:
        identity = probe(pid)
        if identity.get('state') != 'alive' or not identity.get('token'):
            raise RuntimeError('Replacement process identity is unverified')
        identities.append({'pid': pid, 'token': identity['token']})
    saved_identity = status.get('process_identity') or {}
    if (saved_identity.get('token') and saved_identity['token'] != identities[0]['token']) or (
            not saved_identity.get('token') and owner(expected['old_pid'], state) is not True):
        raise RuntimeError('The current process is not the exact old worker host')
    status_hash, life_hash = replacement_projection(status, life)
    status_after, _ = read_json(Path(state) / 'status.json')
    life_after, _ = read_json(Path(state) / 'worker-status.json')
    if (status_after != status or life_after != life or operations_metadata(state)[1] != operations_hash
            or terminal(expected['codex_home'], expected['thread_id']) != end
            or sorted(tree(expected['old_pid'])) != sorted(pids[1:])
            or any(probe(row['pid']).get('token') != row['token'] for row in identities)):
        raise RuntimeError('Owner changed while preparing replacement; no intent created')
    return {'v': 1, 'kind': 'explicit-terminal-owner-replacement', **expected,
            'terminal_turn_id': end['turn_id'], 'terminal_status': end['terminal_status'],
            'rollout_terminal': end, 'processes': identities,
            'status_before_sha256': status_hash, 'lifecycle_before_sha256': life_hash,
            'operations_before_sha256': operations_hash,
            'hold_before': None, 'authorization': 'replace-owner-only-no-input', 'input_replayed': False}


def replacement_metadata(state, expected, status, life, operations_hash, *, absent, tree, terminal):
    ticket = expected.get('replacement_ticket')
    if (not isinstance(ticket, dict) or ticket.get('v') != 1
            or ticket.get('kind') != 'explicit-terminal-owner-replacement'
            or ticket.get('authorization') != 'replace-owner-only-no-input' or ticket.get('hold_before') is not None
            or ticket.get('input_replayed') is not False):
        raise RuntimeError('No explicit pre-stop owner replacement ticket')
    for key in ('thread_id', 'old_pid', 'recovery_id', 'state_dir', 'codex_home', 'name', 'model', 'effort', 'process_memory_bytes'):
        if ticket.get(key) != expected.get(key): raise RuntimeError('Replacement ticket identity/configuration changed')
    turn = ticket.get('terminal_turn_id')
    if (not isinstance(turn, str) or not turn or status.get('status') not in ('idle', 'disconnected', 'closed')
            or status.get('turn_id') not in (None, turn) or status.get('pending_requests') != []
            or life.get('hold') not in (None, 'stop') or life.get('current_turn', {}).get('id') != turn
            or not settled_for_replacement(life, ticket.get('rollout_terminal', {}))):
        raise RuntimeError('Replacement found active/held/newer or unresolved work')
    before_status, before_life = replacement_projection(status, life)
    if (before_status != ticket.get('status_before_sha256') or before_life != ticket.get('lifecycle_before_sha256')
            or operations_hash != ticket.get('operations_before_sha256')):
        raise RuntimeError('Owner state changed beyond the authorized stop/close')
    if terminal(expected['codex_home'], expected['thread_id']) != ticket.get('rollout_terminal'):
        raise RuntimeError('Rollout changed after the authorized exact completion')
    if ticket['rollout_terminal'].get('turn_id') != turn:
        raise RuntimeError('Replacement completion turn changed')
    if (ticket.get('terminal_status') not in ('completed', 'failed')
            or ticket['rollout_terminal'].get('terminal_status') != ticket['terminal_status']
            or ticket['terminal_status'] == 'failed' and ticket['rollout_terminal'].get('error_code') not in ('server_overloaded', 'stream_disconnected', 'empty_response')):
        raise RuntimeError('Replacement terminal classification changed')
    processes = ticket.get('processes')
    if (not isinstance(processes, list) or not processes or processes[0].get('pid') != expected['old_pid']
            or len(processes) > 10000 or any(not isinstance(row, dict) or not row.get('token') for row in processes)):
        raise RuntimeError('Replacement process tree evidence is missing')
    for row in processes:
        if absent(row.get('pid')) is not True: raise RuntimeError('The old owner or a recorded child still exists')
    # A grandchild can outlive its recorded parent. Root the final OS check at
    # every recorded PID, including parents already absent from the process list.
    if tree([row['pid'] for row in processes]): raise RuntimeError('An old owner descendant still exists')
    return turn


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


def prior_process_gone(pid, identity, absent=process_absent):
    if absent(pid) is True:
        return True
    from worker_health import process_identity
    saved = (identity or {}).get('token')
    live = process_identity(pid)
    return bool(saved and live.get('state') == 'alive' and live.get('token')
                and live['token'] != saved)


def recovery_metadata(state, expected, absent=process_absent, *, tree=process_tree, terminal_reader=rollout_terminal):
    state = Path(state)
    status, status_hash = read_json(state / 'status.json')
    life, life_hash = read_json(state / 'worker-status.json')
    operations, operations_hash = operations_metadata(state)
    replacing = 'replacement_ticket' in expected
    active = (not replacing and status.get('status') == 'active' and life.get('state') == 'active'
              and status.get('turn_id') and status['turn_id'] == (life.get('current_turn') or {}).get('id'))
    if not replacing and (status.get('host_closed') or life.get('host_closed') or life.get('hold') is not None):
        raise RuntimeError('User stopped, held or closed this worker')
    extra = {}
    if (status.get('pid') != expected['old_pid'] or status.get('thread_id') != expected['thread_id']
            or status.get('execution_route') != 'private'
            or status.get('name') != expected['name'] or registered(status).get('model') != expected['model']
            or registered(status).get('effort') != expected['effort']
            or status.get('status') not in (('idle', 'disconnected', 'closed') if replacing else ('idle', 'disconnected', 'active'))
            or not replacing and not active and (status.get('turn_id') is not None or status.get('status') == 'active')
            or status.get('pending_requests') != []):
        raise RuntimeError('Saved owner was not verifiably idle with the same identity/configuration')
    guard = status.get('execution_guard', {})
    if (guard.get('process_memory_bytes') != expected['process_memory_bytes']
            or guard.get('process_memory_limit') != 'windows-private-job-per-process-commit'):
        raise RuntimeError('Saved private execution guard changed')
    terminal, current = life.get('last_terminal') or {}, life.get('current_turn') or {}
    turn_id = terminal.get('turn_id')
    if replacing:
        turn_id = replacement_metadata(state, expected, status, life, operations_hash,
                                       absent=absent, tree=tree, terminal=terminal_reader)
    elif active or (life.get('state') == 'idle' and not current and not terminal):
        if (life.get('v') != 1 or life.get('thread_id') != expected['thread_id']
                or life.get('retry', {}).get('state') != 'none'
                or not (status.get('process_identity') or {}).get('token')
                or active and current.get('final_answer_available')):
            raise RuntimeError('Unverified interrupted or adopted worker')
        evidence = terminal_reader(expected['codex_home'], expected['thread_id'],
                                   **({'active_turn': current['id']} if active else {}))
        turn_id = evidence['turn_id']
        if active and current['id'] != turn_id:
            raise RuntimeError('Latest rollout belongs to another turn')
        if active and evidence['terminal_status'] == 'interrupted':
            extra['interrupted_turn_id'] = turn_id
        elif evidence['terminal_status'] != 'completed':
            raise RuntimeError('Unverified rollout outcome')
        extra['rollout_evidence'] = evidence
    elif (life.get('v') != 1 or life.get('thread_id') != expected['thread_id'] or life.get('hold') is not None
            or life.get('state') not in ('completed', 'disconnected')
            or terminal.get('status') != 'completed' or terminal.get('thread_id') != expected['thread_id']
            or not isinstance(turn_id, str) or not turn_id or len(turn_id) > 256
            or not isinstance(current, dict) or current.get('id') != turn_id
            or life.get('retry', {}).get('state') != 'none'):
        raise RuntimeError('No exact completed terminal, or stop/pause/cancel/retry remains unresolved')
    if any(not isinstance(record, dict) or record.get('status') != 'accepted' or record.get('queue_id')
           for record in operations.values()):
        raise RuntimeError('An input receipt or queued input remains unresolved; recovery cannot replay it')
    if not prior_process_gone(expected['old_pid'], status.get('process_identity'), absent):
        raise RuntimeError('The old private owner still exists; no replacement was started')
    if not replacing:
        engine = status.get('engine_identity')
        if engine:
            if not prior_process_gone(engine['pid'], engine, absent):
                raise RuntimeError('Previous engine still owns this thread')
        elif status.get('process_identity') and tree(expected['old_pid']):
            raise RuntimeError('Cannot exclude surviving children of legacy worker')
    return {'turn_settings': effective_settings(status),
            'status_sha256': status_hash, 'lifecycle_sha256': life_hash, 'operations_sha256': operations_hash,
            **({'terminal_turn_id': turn_id, 'terminal_status': expected['replacement_ticket']['terminal_status'],
                'prior_hold': life.get('hold')} if replacing else {**extra, **({} if 'interrupted_turn_id' in extra else {'completed_turn_id': turn_id})})}


def verify_recovery(state, expected, *, absent=process_absent, lock=available_host_lock,
                    tree=process_tree, terminal_reader=rollout_terminal):
    with lock(state):
        return {'v': 1, 'kind': 'terminal-private-owner-replacement' if 'replacement_ticket' in expected else 'completed-private-recovery', **expected,
                **recovery_metadata(state, expected, absent, tree=tree, terminal_reader=terminal_reader), 'verified': True}


def validate_proof(state, file, *, thread_id, name, model, effort, process_memory_bytes, absent=process_absent,
                   tree=process_tree, terminal_reader=rollout_terminal):
    proof, _ = read_json(file)
    if (proof.get('v') != 1 or proof.get('kind') != ('terminal-private-owner-replacement' if 'replacement_ticket' in proof else 'completed-private-recovery') or proof.get('verified') is not True
            or proof.get('thread_id') != thread_id or proof.get('name') != name
            or proof.get('model') != model or proof.get('effort') != effort
            or proof.get('process_memory_bytes') != process_memory_bytes
            or proof.get('state_dir') != str(Path(state).resolve())
            or proof.get('codex_home') != str(Path(os.environ.get('CODEX_HOME') or Path.home() / '.codex').resolve())):
        raise RuntimeError('Private recovery proof identity/configuration changed')
    uuid.UUID(proof['recovery_id'])
    current = recovery_metadata(state, proof, absent, tree=tree, terminal_reader=terminal_reader)
    if (any(proof.get(key) != value for key, value in current.items())
            or any(proof.get(key) != current.get(key) for key in
                   ('terminal_turn_id', 'completed_turn_id', 'interrupted_turn_id', 'terminal_status', 'rollout_evidence'))):
        raise RuntimeError('Private recovery metadata changed after verification')
    return proof


def confirm_native_terminal(connection, proof, response):
    settings = proof.get('turn_settings', proof)
    if (response.get('thread', {}).get('id') != proof['thread_id']
            or response.get('model') != settings['model'] or response.get('reasoningEffort') != settings['effort']):
        raise RuntimeError('Native recovered model/effort/UUID changed; no input was sent')
    # Current CLI schema: metadata-only newest turn, no history hydration.
    page = connection.rpc('thread/turns/list', {'threadId': proof['thread_id'], 'limit': 1,
                                              'sortDirection': 'desc', 'itemsView': 'notLoaded'})
    rows = page.get('data')
    native_status = rows[0].get('status') if isinstance(rows, list) and len(rows) == 1 and isinstance(rows[0], dict) else None
    if isinstance(native_status, dict):
        native_status = native_status.get('type')
    interrupted = proof.get('interrupted_turn_id')
    turn_id = interrupted or proof.get('terminal_turn_id', proof.get('completed_turn_id'))
    terminal_status = 'interrupted' if interrupted else proof.get('terminal_status', 'completed')
    if (not isinstance(rows, list) or len(rows) != 1 or not isinstance(rows[0], dict)
            or rows[0].get('id') != turn_id or native_status != terminal_status):
        raise RuntimeError('Newest native turn is not the confirmed completed terminal; no input was replayed')
    return {'id': proof['recovery_id'], 'previous_pid': proof['old_pid'],
            'input_replayed': False,
            **({'owner_replacement': True, 'terminal_turn_id': turn_id, 'terminal_status': terminal_status,
                'prior_hold': proof['prior_hold'], 'hold_source': 'authorized_owner_replacement'}
               if 'replacement_ticket' in proof else {'interrupted_turn_id' if interrupted else 'completed_turn_id': turn_id})}


def main():
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('command', choices=['verify', 'prepare-replacement'])
    parser.add_argument('--state', required=True)
    parser.add_argument('--thread-id', required=True)
    parser.add_argument('--old-pid', type=int, required=True)
    parser.add_argument('--recovery-id', required=True)
    parser.add_argument('--name', required=True)
    parser.add_argument('--model', required=True)
    parser.add_argument('--effort', required=True)
    parser.add_argument('--process-memory-bytes', type=int, required=True)
    parser.add_argument('--authorize-owner-replacement', action='store_true',
                        help='Explicitly authorize replacing only this completed owner; never input or clearing a user hold')
    parser.add_argument('--replacement-ticket', help='Pre-stop prepare-replacement output; preserves hold=stop')
    parser.add_argument('--output', help='Create a new proof/ticket file exclusively, never overwrite worker metadata')
    args = parser.parse_args()
    uuid.UUID(args.thread_id)
    uuid.UUID(args.recovery_id)
    expected = {'thread_id': args.thread_id, 'old_pid': args.old_pid, 'recovery_id': args.recovery_id,
                'state_dir': str(Path(args.state).resolve()), 'name': args.name, 'model': args.model,
                'effort': args.effort, 'process_memory_bytes': args.process_memory_bytes,
                'codex_home': str(Path(os.environ.get('CODEX_HOME') or Path.home() / '.codex').resolve())}
    if args.command == 'prepare-replacement':
        if args.replacement_ticket: parser.error('prepare-replacement cannot consume another replacement ticket')
        result = prepare_replacement(args.state, expected, authorize=args.authorize_owner_replacement)
    else:
        if args.authorize_owner_replacement: parser.error('authorization belongs to the pre-stop prepare-replacement step')
        if args.replacement_ticket:
            expected['replacement_ticket'] = read_json(args.replacement_ticket)[0]
        result = verify_recovery(args.state, expected)
    if args.output:
        output = Path(args.output).resolve()
        protected = {'status.json', 'worker-status.json', 'operations.json', 'lifecycle.json', 'host.lock', 'ipc.key'}
        if output.parent == Path(args.state).resolve() and output.name in protected:
            raise RuntimeError('Proof output cannot replace worker metadata')
        with output.open('x', encoding='utf-8') as stream:
            if os.name != 'nt': os.chmod(output, 0o600)
            json.dump(result, stream, ensure_ascii=False, allow_nan=False)
    print(json.dumps(result))


if __name__ == '__main__':
    try:
        main()
    except Exception as error:
        print(json.dumps({'verified': False, 'error': str(error) if isinstance(error, RuntimeError) else type(error).__name__}))
