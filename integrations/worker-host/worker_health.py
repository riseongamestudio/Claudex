"""Read-only keeper health: no IPC, turn creation, owner recovery or replay.

Activity is engine work (including tool start/output/end), never status reads,
file mtimes, token counters or the health command itself. Legacy hosts may use
a bounded rollout tail for activity until their next ordinary restart.
"""
import argparse
import ctypes
from ctypes import wintypes
from datetime import datetime
import json
import math
import os
from pathlib import Path
import re
import subprocess
import sys
import time
import uuid

SILENCE_SECONDS = 45 * 60
MAX_JSON = 256 * 1024


def read_object(file):
    file = Path(file)
    if file.is_symlink() or not file.is_file() or file.stat().st_size > MAX_JSON:
        raise ValueError('Health metadata is not a bounded regular file')
    raw = file.read_bytes()
    if len(raw) > MAX_JSON:
        raise ValueError('Health metadata grew during read')
    value = json.loads(raw)
    if not isinstance(value, dict):
        raise ValueError('Health metadata must be an object')
    return value


def process_identity(pid):
    """OS creation token prevents PID reuse; access failure stays unknown."""
    if isinstance(pid, bool) or not isinstance(pid, int) or pid <= 0:
        return {'state': 'unknown', 'reason': 'invalid_pid'}
    if os.name == 'nt':
        kernel = ctypes.WinDLL('kernel32', use_last_error=True)
        kernel.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
        kernel.OpenProcess.restype = wintypes.HANDLE
        kernel.GetProcessTimes.argtypes = [wintypes.HANDLE, ctypes.POINTER(wintypes.FILETIME), ctypes.POINTER(wintypes.FILETIME), ctypes.POINTER(wintypes.FILETIME), ctypes.POINTER(wintypes.FILETIME)]
        kernel.GetExitCodeProcess.argtypes = [wintypes.HANDLE, ctypes.POINTER(wintypes.DWORD)]
        kernel.CloseHandle.argtypes = [wintypes.HANDLE]
        handle = kernel.OpenProcess(0x1000, False, pid)
        if not handle:
            return {'state': 'dead'} if ctypes.get_last_error() == 87 else {'state': 'unknown', 'reason': 'access_unverified'}
        try:
            code = wintypes.DWORD()
            if not kernel.GetExitCodeProcess(handle, ctypes.byref(code)):
                return {'state': 'unknown', 'reason': 'exit_unverified'}
            if code.value != 259:
                return {'state': 'dead'}
            created, exited, kernel_time, user_time = (wintypes.FILETIME() for _ in range(4))
            if not kernel.GetProcessTimes(handle, ctypes.byref(created), ctypes.byref(exited), ctypes.byref(kernel_time), ctypes.byref(user_time)):
                return {'state': 'unknown', 'reason': 'creation_unverified'}
            ticks = created.dwHighDateTime << 32 | created.dwLowDateTime
            return {'state': 'alive', 'token': 'windows:' + str(ticks), 'started_at': ticks / 10_000_000 - 11644473600}
        finally:
            kernel.CloseHandle(handle)
    if sys.platform.startswith('linux'):
        try:
            stat = Path('/proc', str(pid), 'stat').read_text()
            fields = stat[stat.rfind(')') + 2:].split()
            boot = Path('/proc/sys/kernel/random/boot_id').read_text().strip()
            if fields[0] == 'Z': return {'state': 'dead'}
            return {'state': 'alive', 'token': 'linux:' + boot + ':' + fields[19]}
        except FileNotFoundError:
            return {'state': 'dead'}
        except OSError:
            return {'state': 'unknown', 'reason': 'access_unverified'}
    if sys.platform == 'darwin':
        try:
            result = subprocess.run(['/bin/ps', '-p', str(pid), '-o', 'lstart='], capture_output=True, text=True, timeout=5)
            if result.returncode == 1 and not result.stdout.strip(): return {'state': 'dead'}
            if result.returncode != 0 or not result.stdout.strip(): raise ValueError()
            return {'state': 'alive', 'token': 'darwin:' + result.stdout.strip()}
        except (OSError, ValueError, subprocess.SubprocessError):
            return {'state': 'unknown', 'reason': 'access_unverified'}
    return {'state': 'unknown', 'reason': 'unsupported_os'}


def legacy_owner(pid, state):
    """Read-only identity proof for a host started before creation tokens existed."""
    try:
        if os.name == 'nt':
            result = subprocess.run(['powershell.exe', '-NoProfile', '-NonInteractive', '-Command',
                '[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false);'
                f'$p=Get-CimInstance Win32_Process -Filter "ProcessId={int(pid)}";if($p){{$p.CommandLine|ConvertTo-Json -Compress}}'],
                capture_output=True, text=True, encoding='utf-8', timeout=8, creationflags=0x08000000)
            if result.returncode != 0 or len(result.stdout) > 16384: return False
            command = json.loads(result.stdout.lstrip('\ufeff'))
            if not isinstance(command, str): return False
            shell = ctypes.WinDLL('shell32', use_last_error=True)
            shell.CommandLineToArgvW.argtypes = [wintypes.LPCWSTR, ctypes.POINTER(ctypes.c_int)]
            shell.CommandLineToArgvW.restype = ctypes.POINTER(wintypes.LPWSTR)
            count = ctypes.c_int()
            values = shell.CommandLineToArgvW(command, ctypes.byref(count))
            if not values: return False
            try: argv = [values[i] for i in range(count.value)]
            finally:
                kernel = ctypes.WinDLL('kernel32'); kernel.LocalFree.argtypes = [ctypes.c_void_p]; kernel.LocalFree(values)
        elif sys.platform.startswith('linux'):
            argv = [os.fsdecode(arg) for arg in Path('/proc', str(pid), 'cmdline').read_bytes().split(b'\0') if arg]
        else:
            return False
        script = next((i for i, arg in enumerate(argv) if Path(arg).name.lower() == 'worker_host.py'), None)
        if script is None or argv[script + 1:script + 2] != ['run'] or argv.count('--state') != 1:
            return False
        return Path(argv[argv.index('--state') + 1]).resolve() == Path(state).resolve()
    except (OSError, ValueError, IndexError, subprocess.SubprocessError):
        return False


def is_work_event(method):
    return isinstance(method, str) and (method in ('turn/started', 'turn/completed', 'error', 'serverRequest/resolved')
        or method.startswith('item/'))


def activity_update(prior, event, thread_id, now):
    """Metadata only; output/argument/approval text is never retained."""
    params = event.get('params', {})
    method = event.get('method')
    if not isinstance(params, dict) or params.get('threadId') != thread_id or not is_work_event(method):
        return prior
    turn = params.get('turn') if isinstance(params.get('turn'), dict) else {}
    tool_active = prior.get('tool_active', False) if isinstance(prior, dict) else False
    if method == 'item/started' and isinstance(params.get('item'), dict):
        tool_active = params['item'].get('type') in ('commandExecution', 'mcpToolCall', 'dynamicToolCall')
    elif method in ('item/completed', 'turn/completed'):
        tool_active = False
    return {'at': now, 'source': 'engine_event', 'method': method[:160],
            'turn_id': params.get('turnId') or turn.get('id'),
            'tool_active': tool_active}


def _timestamp(value):
    if isinstance(value, (int, float)) and not isinstance(value, bool) and math.isfinite(value) and value >= 0:
        return float(value)
    if isinstance(value, str):
        try:
            at = datetime.fromisoformat(value.replace('Z', '+00:00'))
            if at.tzinfo is not None: return at.timestamp()
        except ValueError: pass
    return None


def rollout_activity(root, thread_id):
    """Bounded metadata-only legacy fallback; never use mtime as activity."""
    root = Path(root)
    matches, visited = [], 0
    if not root.is_dir(): return None
    for folder, dirs, files in os.walk(root, followlinks=False):
        relative = Path(folder).relative_to(root)
        dirs[:] = sorted(name for name in dirs if not (Path(folder) / name).is_symlink()) if len(relative.parts) < 3 else []
        visited += len(files) + len(dirs)
        if visited > 50000: return None
        matches.extend(Path(folder) / name for name in files if name.endswith('-' + thread_id + '.jsonl'))
        if len(matches) > 1: return None
    if len(matches) != 1 or matches[0].is_symlink(): return None
    with matches[0].open('rb') as stream:
        size = os.fstat(stream.fileno()).st_size
        start = max(0, size - MAX_JSON)
        stream.seek(start)
        raw = stream.read(MAX_JSON)
    lines = raw.splitlines()
    if start: lines = lines[1:]
    latest = None
    ended_turns = set()
    for line in lines:
        try: row = json.loads(line)
        except (ValueError, UnicodeError, RecursionError): continue
        if not isinstance(row, dict): continue
        payload = row.get('payload', {})
        if not isinstance(payload, dict): continue
        kind = payload.get('type')
        turn = payload.get('turn_id')
        if not isinstance(turn, str):
            turn = None
        if turn and turn in ended_turns:
            continue
        if latest and latest['method'] in ('task_complete', 'turn_aborted') and not turn:
            continue
        work = row.get('type') == 'response_item' and kind in ('message', 'function_call', 'function_call_output',
            'custom_tool_call', 'custom_tool_call_output', 'reasoning')
        work |= row.get('type') == 'event_msg' and kind in ('item_started', 'item_completed', 'task_started', 'task_complete', 'turn_aborted',
            'agent_message', 'agent_reasoning', 'exec_command_begin', 'exec_command_end', 'terminal_interaction')
        at = _timestamp(row.get('timestamp')) if work else None
        if at is not None and (latest is None or at >= latest['at']):
            latest = {'at': at, 'source': 'rollout_tail', 'method': str(kind)[:160], 'turn_id': payload.get('turn_id')}
            if turn and kind in ('task_complete', 'turn_aborted'):
                ended_turns.add(turn)
            if kind == 'task_complete':
                error = payload.get('error')
                latest['failed'] = error is not None
                latest['final_answer_available'] = bool(isinstance(payload.get('last_agent_message'), str)
                                                        and payload['last_agent_message'].strip())
                if error is not None:
                    from worker_lifecycle import failure_policy
                    latest['error_code'] = failure_policy(error, at).get('error_code') or 'other'
                    latest['final_answer_available'] = False
    return latest


def find_worker(thread_id, root):
    uuid.UUID(thread_id)
    directory = Path(root) / 'worker-starts'
    if directory.is_symlink() or not directory.is_dir(): raise ValueError('Worker catalog is unavailable')
    matches = []
    entries = list(directory.iterdir())
    if len(entries) > 10000: raise ValueError('Worker catalog exceeds read bound')
    for entry in entries:
        if not re.fullmatch('[a-f0-9]{64}', entry.name) or entry.is_symlink() or not entry.is_dir(): continue
        try:
            life = read_object(entry / 'lifecycle.json')
            if life.get('thread_id') != thread_id or life.get('status') not in ('created', 'adopted'): continue
            status = read_object(entry / 'status.json')
            if status.get('thread_id') == thread_id: matches.append(entry)
        except (OSError, ValueError): continue
    if len(matches) != 1: raise ValueError('Worker thread identity is missing or ambiguous')
    return matches[0]


def read_health(state, *, now=time.time, probe=process_identity, verify_legacy=legacy_owner,
                sessions_root=None, silence_seconds=SILENCE_SECONDS):
    clock = now()
    if _timestamp(clock) is None or not isinstance(silence_seconds, (int, float)) or isinstance(silence_seconds, bool) or not 0 < silence_seconds <= 7 * 86400:
        raise ValueError('Invalid health clock or silence limit')
    status = read_object(Path(state) / 'status.json')
    thread_id = status.get('thread_id'); uuid.UUID(thread_id)
    life = read_object(Path(state) / 'worker-status.json')
    if life.get('thread_id') != thread_id: raise ValueError('Lifecycle thread identity mismatch')
    process = probe(status.get('pid'))
    live, identity = None, 'unverified'
    if process.get('state') == 'dead': live, identity = False, 'absent'
    elif process.get('state') == 'alive':
        saved = status.get('process_identity')
        if isinstance(saved, dict) and saved.get('token'):
            live = saved['token'] == process.get('token')
            identity = 'creation_token' if live else 'pid_reused'
        elif verify_legacy(status.get('pid'), state):
            after = probe(status.get('pid'))
            if after.get('state') == 'alive' and process.get('token') and after.get('token') == process['token']:
                live, identity = True, 'legacy_exact_argv'
    activity = status.get('activity') if isinstance(status.get('activity'), dict) else None
    if not activity or _timestamp(activity.get('at')) is None: activity = None
    legacy = None
    if sessions_root is not None:
        try: legacy = rollout_activity(sessions_root, thread_id)
        except OSError: legacy = None
        if legacy and (activity is None or legacy['at'] > activity['at']): activity = legacy
    terminal = life.get('last_terminal') if isinstance(life.get('last_terminal'), dict) else {}
    ended = _timestamp(terminal.get('ended_at'))
    if ended is not None and (activity is None or ended > activity['at']):
        activity = {'at': ended, 'source': 'terminal_receipt', 'method': 'turn/completed', 'turn_id': terminal.get('turn_id')}
    age = clock - activity['at'] if activity else None
    if (activity and activity['source'] == 'rollout_tail' and activity['method'] == 'task_complete'
            and isinstance(activity.get('turn_id'), str) and 0 < len(activity['turn_id']) <= 256
            and (ended is None or activity['at'] > ended)):
        # Only this exact thread's rollout may supply a legacy terminal. A
        # daemon or auxiliary-client disconnected/interrupted read is no proof.
        terminal = {'status': 'failed' if activity.get('failed') else 'completed',
                    'turn_id': activity['turn_id'], 'ended_at': activity['at'],
                    'final_answer_available': activity.get('final_answer_available', False),
                    'error_code': activity.get('error_code')}
        ended = activity['at']
    # Older hosts can report an unknown failure milliseconds after the
    # rollout recorded the same turn's error. Enrich only its display fields.
    if (terminal.get('status') == 'failed' and legacy and legacy.get('failed')
            and legacy.get('turn_id') and legacy['turn_id'] == terminal.get('turn_id')
            and not terminal.get('error_code') and legacy.get('error_code') in ('stream_disconnected', 'empty_response')):
        terminal = dict(terminal, error_code=legacy['error_code'], error_kind='network',
                        final_answer_available=False)
    terminal_status = terminal.get('status')
    turn = status.get('turn_id')
    completed = (terminal_status == 'completed' and ended is not None and (not turn or turn == terminal.get('turn_id'))
                 and (life.get('state') in ('completed', 'disconnected') or (activity and activity['source'] == 'rollout_tail'))
                 and (not activity or activity['at'] <= ended))
    failed = (terminal_status == 'failed' and ended is not None and (not turn or turn == terminal.get('turn_id'))
              and (not activity or activity['at'] <= ended))
    aborted = (activity and activity['source'] == 'rollout_tail' and activity['method'] == 'turn_aborted'
               and turn and activity.get('turn_id') == turn)
    rollout_work = (activity and activity['source'] == 'rollout_tail' and turn
                    and activity['method'] not in ('task_complete', 'turn_aborted')
                    and activity.get('turn_id') in (None, turn))
    working = status.get('status') == 'active' or life.get('state') == 'active' or rollout_work
    waiting = bool(status.get('pending_requests') or life.get('hold'))
    # An idle worker, a finished turn and a pending user decision do not owe
    # progress. Polling any of them must not cause a false inactivity alert.
    watching = bool(working and not (completed or failed or waiting or aborted))
    silent = watching and age > silence_seconds if age is not None and age >= 0 else None
    retry = life.get('retry') if isinstance(life.get('retry'), dict) else {}
    retry_pending = (failed and retry.get('failed_turn_id') == terminal.get('turn_id')
                     and retry.get('state') in ('waiting', 'dispatching', 'submitted')
                     and not life.get('hold') and not status.get('host_closed'))
    if live is False: classification = 'host_dead'
    elif live is None: classification = 'unknown'
    elif retry_pending: classification = 'retrying'
    elif failed: classification = 'failed'
    elif completed: classification = 'completed'
    elif aborted: classification = 'interrupted'
    elif waiting: classification = 'waiting'
    elif silent is True: classification = 'silent'
    elif working: classification = 'working'
    elif status.get('status') == 'disconnected': classification = 'disconnected'
    else: classification = 'idle'
    return {'v': 1, 'thread_id': thread_id, 'name': status.get('name'), 'classification': classification,
            'host': {'pid': status.get('pid'), 'alive': live, 'identity': identity, 'closed': status.get('host_closed', False)},
            'status': status.get('status'), 'lifecycle_state': life.get('state'), 'turn_id': turn,
            'work_evidence': 'rollout_tail' if activity and activity['source'] == 'rollout_tail' else 'owner_status',
            'retry': {key: retry.get(key) for key in ('state', 'attempts', 'due_at', 'failed_turn_id')},
            'last_terminal': {key: terminal.get(key) for key in ('turn_id', 'status', 'ended_at', 'final_answer_available', 'error_code', 'error_kind')},
            'activity': activity, 'quiet_seconds': age if age is not None and age >= 0 else None,
            'silent_over_45m': silent, 'silence_threshold_seconds': silence_seconds,
            'clock_skew': age is not None and age < 0, 'checked_at': clock,
            'action_taken': 'none', 'read_only': True}


def health_by_thread(thread_id, state_root=None, **options):
    root = state_root or os.environ.get('CLAUDE_CODEX_BRIDGE_STATE_DIR') or Path.home() / '.local/share/claude-codex-bridge'
    options.setdefault('sessions_root', Path(os.environ.get('CODEX_HOME') or Path.home() / '.codex') / 'sessions')
    return read_health(find_worker(thread_id, root), **options)


def main(argv=None):
    if sys.stdout is not None and hasattr(sys.stdout, 'reconfigure'):
        sys.stdout.reconfigure(encoding='utf-8')
    parser = argparse.ArgumentParser(description=__doc__)
    target = parser.add_mutually_exclusive_group(required=True)
    target.add_argument('--state')
    target.add_argument('--thread-id')
    parser.add_argument('--state-root', default=os.environ.get('CLAUDE_CODEX_BRIDGE_STATE_DIR') or str(Path.home() / '.local/share/claude-codex-bridge'))
    parser.add_argument('--sessions-root', default=str(Path(os.environ.get('CODEX_HOME') or Path.home() / '.codex') / 'sessions'))
    args = parser.parse_args(argv)
    try:
        state = args.state or find_worker(args.thread_id, args.state_root)
        result = read_health(state, sessions_root=args.sessions_root)
    except (OSError, ValueError, TypeError, RuntimeError):
        result = {'v': 1, 'classification': 'unknown', 'error': 'health_evidence_unavailable', 'action_taken': 'none', 'read_only': True}
    print(json.dumps(result, ensure_ascii=False, allow_nan=False))


if __name__ == '__main__':
    main()
