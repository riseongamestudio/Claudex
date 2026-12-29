"""Local runner consent and OS process proof for an existing worker handoff.

No Codex RPC, signals, environment dump or user messages. Run release from the
runner at its terminal-turn boundary, before closing its private app-server.
"""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import uuid

sys.dont_write_bytecode = True


def snapshot():
    """Return only process identity, ancestry and standalone-server classification."""
    if os.name == 'nt':
        script = r'''$ErrorActionPreference='Stop';$me=[Security.Principal.WindowsIdentity]::GetCurrent().User.Value;$rows=@(Get-CimInstance Win32_Process | ForEach-Object { $p=$_;$server=$p.Name -ieq 'codex.exe' -and $p.CommandLine -match '(?i)(?:^|[\s"])app-server(?:[\s"]|$)' -and $p.CommandLine -notmatch '(?i)app-server[\s"]+(?:proxy|daemon)(?:[\s"]|$)';$same=$null;if($server){$o=Invoke-CimMethod -InputObject $p -MethodName GetOwnerSid;if($o.ReturnValue -ne 0){throw 'Owner unavailable'};$same=$o.Sid -eq $me};[pscustomobject]@{pid=[int]$p.ProcessId;parent=[int]$p.ParentProcessId;start=$p.CreationDate.ToFileTimeUtc().ToString();server=[bool]$server;same_user=$same}});ConvertTo-Json -Compress -InputObject $rows'''
        result = subprocess.run(['powershell.exe', '-NoLogo', '-NoProfile', '-NonInteractive', '-Command', script],
                                capture_output=True, text=True, timeout=15, creationflags=0x08000000)
        if result.returncode:
            raise RuntimeError('OS process identity check failed')
        rows = json.loads(result.stdout)
    elif sys.platform.startswith('linux'):
        rows = []
        for entry in Path('/proc').iterdir():
            if not entry.name.isdecimal():
                continue
            try:
                stat = (entry / 'stat').read_text()
                fields = stat[stat.rfind(')') + 2:].split()
                args = (entry / 'cmdline').read_bytes().split(b'\0')
                server = len(args) > 1 and Path(os.fsdecode(args[0])).name == 'codex' and args[1] == b'app-server' and (len(args) < 3 or args[2] not in (b'proxy', b'daemon'))
                rows.append({'pid': int(entry.name), 'parent': int(fields[1]), 'start': fields[19],
                             'server': server, 'same_user': entry.stat().st_uid == os.getuid()})
            except FileNotFoundError:
                continue  # process exited during this read; never infer absence from access denial
    else:
        raise RuntimeError('Owner handoff process proof is currently supported on Windows and Linux only')
    if not isinstance(rows, list) or not rows:
        raise RuntimeError('OS returned no process identities')
    return {row['pid']: row for row in rows}


def release_owner(owner_pid, caller_pid, rows):
    owner = rows.get(owner_pid)
    if not owner or not owner.get('server') or owner.get('same_user') is not True or not owner.get('start'):
        raise RuntimeError('The selected same-user standalone app-server was not verified')
    ancestors, current = set(), caller_pid
    for _ in range(128):
        if current in ancestors:
            raise RuntimeError('Process ancestry is cyclic')
        ancestors.add(current)
        item = rows.get(current)
        if not item or item['parent'] in (0, current):
            break
        current = item['parent']
    # A tool running inside the model/server cannot act as its runner. The
    # runner invokes this as a sibling of its app-server, before closing it.
    if any(rows.get(pid, {}).get('server') for pid in ancestors) or owner['parent'] not in ancestors:
        raise RuntimeError('Release must be called by the owning runner, outside its app-server child')
    runner = rows.get(owner['parent'])
    if not runner or not runner.get('start'):
        raise RuntimeError('Owning runner identity is unavailable')
    return {'pid': owner_pid, 'start': owner['start'], 'runner_pid': runner['pid'], 'runner_start': runner['start']}


def read_ticket(filename):
    file = Path(filename)
    if file.is_symlink() or not file.is_file() or file.stat().st_size > 32768:
        raise RuntimeError('Handoff ticket is not a bounded regular file')
    value = json.loads(file.read_text('utf-8'))
    if value.get('v') != 1 or value.get('kind') != 'runner-release' or not isinstance(value.get('owner'), dict):
        raise RuntimeError('Invalid runner-release ticket')
    for name in ('operation_id', 'thread_id'):
        if str(uuid.UUID(value[name])) != value[name]:
            raise RuntimeError('Invalid handoff identity')
    if not isinstance(value.get('cwd'), str) or not Path(value['cwd']).is_absolute():
        raise RuntimeError('Invalid handoff directory')
    if not isinstance(value.get('model'), str) or not re.fullmatch(r'[A-Za-z0-9._-]{1,100}', value['model']):
        raise RuntimeError('Invalid handoff model')
    if value.get('effort') not in ('low', 'medium', 'high', 'xhigh', 'max', 'ultra'):
        raise RuntimeError('Invalid handoff effort')
    if (not isinstance(value['owner'].get('pid'), int) or value['owner']['pid'] <= 0
            or not isinstance(value['owner'].get('start'), str) or not value['owner']['start']
            or not isinstance(value['owner'].get('runner_pid'), int) or value['owner']['runner_pid'] <= 0
            or not isinstance(value['owner'].get('runner_start'), str) or not value['owner']['runner_start']):
        raise RuntimeError('Invalid old owner identity')
    return value


def verify_release(ticket, rows=None):
    if 'codex_home' in ticket:
        from worker_recovery import require_runner_origin
        require_runner_origin(ticket['codex_home'], ticket['thread_id'])
    owner = ticket['owner']
    rows = snapshot() if rows is None else rows
    live = rows.get(owner['pid'])
    if live and live.get('start') == owner['start']:
        raise RuntimeError('Old app-server is still alive; its runner has not relinquished ownership')
    runner = rows.get(owner['runner_pid'])
    if runner and runner.get('start') == owner['runner_start']:
        raise RuntimeError('Old runner is still alive and could restart its app-server; wait for its terminal exit')
    # A changed OS creation token proves the original process exited, even if
    # Windows has reused its PID. This does not replace Codex's writer lock.
    return {'released': True, 'thread_id': ticket['thread_id'], 'operation_id': ticket['operation_id']}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('command', choices=['release', 'verify'])
    parser.add_argument('--ticket', required=True)
    parser.add_argument('--owner-pid', type=int)
    for name in ('operation-id', 'thread-id', 'cwd', 'name', 'model', 'effort', 'codex-home'):
        parser.add_argument('--' + name)
    args = parser.parse_args()
    if args.command == 'verify':
        answer = verify_release(read_ticket(args.ticket))
    else:
        expected = {'v': 1, 'kind': 'runner-release', 'operation_id': str(uuid.UUID(args.operation_id)),
                    'thread_id': str(uuid.UUID(args.thread_id)), 'cwd': str(Path(args.cwd).resolve()),
                    'name': args.name, 'model': args.model, 'effort': args.effort,
                    'codex_home': str(Path(args.codex_home).resolve())}
        from worker_recovery import require_runner_origin
        require_runner_origin(expected['codex_home'], expected['thread_id'])
        owner = release_owner(args.owner_pid, os.getpid(), snapshot())
        expected['owner'] = owner
        ticket = Path(args.ticket)
        # Exclusive creation. Never replace the consent/fingerprint for an ID.
        try:
            with ticket.open('x', encoding='utf-8') as out:
                json.dump(expected, out, ensure_ascii=False)
                out.flush()
                os.fsync(out.fileno())
        except FileExistsError:
            if read_ticket(ticket) != expected:
                raise RuntimeError('Handoff operation already belongs to another owner or configuration')
        answer = {'status': 'release-recorded', 'thread_id': expected['thread_id'], 'operation_id': expected['operation_id']}
    print(json.dumps(answer))


if __name__ == '__main__':
    try:
        main()
    except Exception as error:
        # Never copy command output, environment or arbitrary exception text.
        print(json.dumps({'error': str(error) if isinstance(error, RuntimeError) else type(error).__name__,
                          'status': 'handoff-refused'}))
