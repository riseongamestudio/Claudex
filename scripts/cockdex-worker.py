"""Explicit opt-in Cockdex CLI worker-event gateway. No Desktop bootstrap."""
from __future__ import annotations

import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import secrets
import stat
import sys
import threading
import time
import uuid

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'app'))
from app_paths import integration_data
from worker_gateway import (GatewayError, GatewayHTTP, WorkerGateway, WorkerRelayTransport,
                            call_gateway, identifier, parse_json, private_json, read_json_file,
                            verify_executor_evidence, verify_executor_rollout, PROTOCOL)

MAX_EXECUTOR_EVENT_BYTES = 8 * 1024 * 1024


def output(value):
    print(json.dumps(value, ensure_ascii=False, separators=(',', ':')), flush=True)


def state_directory(value):
    directory = Path(value).absolute() if value else integration_data() / 'worker-events'
    if directory.is_symlink():
        raise GatewayError('invalid_state_directory')
    directory.mkdir(parents=True, exist_ok=True, mode=0o700)
    if not directory.is_dir():
        raise GatewayError('invalid_state_directory')
    return directory


def supervisor(directory):
    saved = read_json_file(directory / 'supervisor.json')
    if not isinstance(saved, dict) or saved.get('protocol') != 1:
        raise GatewayError('invalid_supervisor_descriptor')
    return saved


def publish_descriptor(path, value):
    if path.exists():
        old = read_json_file(path, 8192)
        from desktop_relay import process_alive
        # An unknown/malformed PID is treated as alive, never replaced.
        if not isinstance(old, dict) or process_alive(old.get('pid')):
            raise GatewayError('gateway_already_running_or_unverified', 409)
        private_json(path, value, replace=True)
    else:
        private_json(path, value)


def serve(args):
    from worker_events import WorkerEvents
    directory = state_directory(args.state_dir)
    registry, admin_path = directory / 'active.json', directory / 'supervisor.json'
    stop = threading.Event()
    with WorkerEvents(directory / 'events.sqlite') as store:
        gateway = WorkerGateway(store, WorkerRelayTransport(), codex_home(args), registry)
        server = GatewayHTTP(gateway)
        public = server.descriptor()
        privileged = dict(public, credential=server.admin_token)
        published = []
        try:
            # Publish the supervisor secret before the public descriptor. No
            # listener processes requests until both files are durable.
            for path, value in ((admin_path, privileged), (registry, public)):
                publish_descriptor(path, value)
                published.append((path, value))
            def drain():
                while not stop.is_set():
                    try:
                        gateway.drain()
                    except Exception:
                        # A diagnostic code only; do not log event content or
                        # credentials. Queued/submitted durability is in SQLite.
                        print('worker_gateway_dispatch_deferred', file=sys.stderr)
                    stop.wait(3)
            runner = threading.Thread(target=drain, daemon=True)
            runner.start()
            output({'state': 'listening', 'protocol': 1, 'gateway_registry': str(registry),
                    'supervisor_descriptor': str(admin_path)})
            server.serve_forever(poll_interval=.2)
        except KeyboardInterrupt:
            pass
        finally:
            stop.set()
            gateway.begin_shutdown()
            server.server_close()
            if 'runner' in locals():
                runner.join(timeout=30)
            for path, expected in reversed(published):
                try:
                    if read_json_file(path) == expected:
                        path.unlink()
                except (GatewayError, OSError):
                    pass


def codex_home(args):
    return Path(args.codex_home).absolute() if args.codex_home else Path(os.environ.get('CODEX_HOME', Path.home() / '.codex')).absolute()


def executor_stdout_identity(source):
    """Check the named file itself, including replacement and in-place changes."""
    value = source.lstat()
    if not stat.S_ISREG(value.st_mode):
        raise GatewayError('invalid_executor_stdout')
    return (value.st_dev, value.st_ino, value.st_size, value.st_mtime_ns, value.st_ctime_ns)


class ExecutorObject(list):
    """Keep JSON object members ordered until every duplicate is checked."""


def executor_event(raw):
    """Strict capture JSON plus one observed opaque native web-search shape."""
    def finite(number):
        value = float(number)
        if not math.isfinite(value):
            raise GatewayError('invalid_executor_jsonl')
        return value
    try:
        value = json.loads(raw.decode('utf-8'), object_pairs_hook=ExecutorObject, parse_float=finite,
                           parse_constant=lambda _: (_ for _ in ()).throw(GatewayError('invalid_executor_jsonl')))
        def field(obj, name):
            values = [child for key, child in obj if key == name] if isinstance(obj, ExecutorObject) else []
            return values[0] if len(values) == 1 else None
        event_type, native_item = field(value, 'type'), field(value, 'item')
        web_search = (event_type in ('item.started', 'item.completed')
                      and field(native_item, 'type') == 'web_search')
        opaque = False
        def validate(obj, path=()):
            nonlocal opaque
            if isinstance(obj, ExecutorObject):
                members = {}
                for key, child in obj:
                    members.setdefault(key, []).append(child)
                for key, children in members.items():
                    if len(children) > 1:
                        if (web_search and path == ('item',) and key == 'id' and len(children) == 2
                                and all(isinstance(child, str) and child for child in children)):
                            opaque = True
                        else:
                            raise GatewayError('duplicate_json_key')
                for key, child in obj:
                    validate(child, (*path, key))
            elif isinstance(obj, list):
                for child in obj:
                    validate(child, (*path, '[]'))
        validate(value)
        # Never choose either duplicated tool-item ID. This event is irrelevant
        # to executor identity; its exact original bytes remain in the hash.
        if opaque:
            return None
        return dict(value) if isinstance(value, ExecutorObject) else value
    except (ValueError, UnicodeError, RecursionError):
        raise GatewayError('invalid_executor_jsonl') from None


def scan_executor_stdout(source):
    """Read every original byte with bounded per-event memory, never truncate."""
    before = executor_stdout_identity(source)
    started, digest, total, first = None, hashlib.sha256(), 0, True
    with source.open('rb') as stream:
        opened = os.fstat(stream.fileno())
        if before != (opened.st_dev, opened.st_ino, opened.st_size, opened.st_mtime_ns, opened.st_ctime_ns):
            raise GatewayError('executor_stdout_changed', 409)
        while True:
            raw = stream.readline(MAX_EXECUTOR_EVENT_BYTES + 1)
            if not raw:
                break
            if len(raw) > MAX_EXECUTOR_EVENT_BYTES:
                raise GatewayError('executor_stdout_event_too_large', 413)
            digest.update(raw)
            total += len(raw)
            if first:
                raw = raw.removeprefix(b'\xef\xbb\xbf')
                first = False
            if not raw.strip():
                continue
            item = executor_event(raw)
            if isinstance(item, dict) and item.get('type') == 'thread.started':
                if started is not None:
                    raise GatewayError('ambiguous_executor_started_event')
                started = {'type': 'thread.started', 'thread_id': identifier(item.get('thread_id'))}
        ended = os.fstat(stream.fileno())
        if before != (ended.st_dev, ended.st_ino, ended.st_size, ended.st_mtime_ns, ended.st_ctime_ns):
            raise GatewayError('executor_stdout_changed', 409)
    if total != before[2] or executor_stdout_identity(source) != before:
        raise GatewayError('executor_stdout_changed', 409)
    if started is None:
        raise GatewayError('executor_started_event_required')
    return started, {'path': str(source), 'bytes': total, 'sha256': digest.hexdigest()}, before


def capture(args):
    """Extract evidence from actual saved exec stdout; never invent an identity."""
    source = Path(args.exec_jsonl).absolute()
    started, stdout_evidence, source_identity = scan_executor_stdout(source)
    started_path = Path(args.thread_started_file).absolute()
    evidence_path = Path(args.evidence_file).absolute()
    if (os.path.normcase(str(started_path.resolve())) == os.path.normcase(str(evidence_path.resolve()))
            or any(path.is_symlink() or not path.parent.is_dir() or (path.exists() and not path.is_file())
                   for path in (started_path, evidence_path))):
        raise GatewayError('invalid_output_path')
    if started_path.exists():
        if read_json_file(started_path) != started:
            raise GatewayError('executor_evidence_conflict', 409)
    matches, rejected_candidates = [], []
    home = codex_home(args)
    for subfolder in ('sessions', 'archived_sessions'):
        root = home / subfolder
        if not root.exists():
            continue
        for candidate in root.rglob('*' + started['thread_id'] + '*.jsonl'):
            if len(matches) >= 16:
                raise GatewayError('ambiguous_worker_rollout')
            try:
                metadata = verify_executor_rollout(home, started, candidate.absolute(), with_metadata=True)
                matches.append((candidate.absolute(), metadata))
            except GatewayError as error:
                rejected_candidates.append(error)
    if len(matches) != 1:
        if not matches and len(rejected_candidates) == 1:
            raise rejected_candidates[0]
        raise GatewayError('worker_rollout_not_unique' if matches else
                           'worker_rollout_verification_failed' if rejected_candidates else 'worker_rollout_not_found', 409)
    evidence = {'worker_thread_id': started['thread_id'], 'thread_started_file': str(started_path),
                'worker_rollout_file': str(matches[0][0]), 'codex_home': str(home),
                'executor_launch_metadata': matches[0][1]['executor_launch_metadata'],
                'executor_stdout': stdout_evidence}
    evidence_exists = evidence_path.exists()
    if evidence_exists:
        previous = read_json_file(evidence_path)
        compatible = [{key: value for key, value in evidence.items() if key not in omitted}
                      for omitted in ((), ('executor_stdout',), ('executor_stdout', 'executor_launch_metadata'))]
        if previous not in compatible:
            raise GatewayError('executor_evidence_conflict', 409)
    # All parsing, provenance, conflicts and source stability checks precede
    # publication. A failed capture never leaves a newly minted started record.
    if executor_stdout_identity(source) != source_identity:
        raise GatewayError('executor_stdout_changed', 409)
    started_created = False
    try:
        if not started_path.exists():
            private_json(started_path, started)
            started_created = True
        if evidence_exists:
            if previous != evidence:
                # Upgrade only identical immutable evidence bindings. Preserve
                # the observed launch label; never rewrite executor source.
                private_json(evidence_path, evidence, replace=True)
        else:
            private_json(evidence_path, evidence)
    except Exception:
        if started_created:
            # Undo only this invocation's newly published exact record if the
            # evidence publication failed. Existing caller files stay intact.
            try:
                if read_json_file(started_path) == started:
                    started_path.unlink()
            except (GatewayError, OSError):
                pass
        raise
    output(evidence)


def register(args):
    directory = state_directory(args.state_dir)
    admin = supervisor(directory)
    credentials = Path(args.credentials).absolute()
    # A durable local registration plan exists before remote registration. Its
    # immutable key and credential make a lost admin response safe to retry.
    evidence = verify_executor_evidence(codex_home(args), args.thread_started_file, args.worker_rollout_file, with_metadata=True)
    worker = evidence['worker_thread_id']
    target = identifier(args.main_thread_id)
    if credentials.exists():
        plan = read_json_file(credentials)
        if (not isinstance(plan, dict) or plan.get('protocol') != 1
                or plan.get('worker_thread_id') != worker or plan.get('main_thread_id') != target
                or plan.get('name') != args.name
                or plan.get('executor_launch_metadata', evidence['executor_launch_metadata']) != evidence['executor_launch_metadata']
                or plan.get('gateway_registry') != str(directory / 'active.json')):
            raise GatewayError('registration_plan_conflict', 409)
    else:
        plan = {'protocol': 1, 'registration_id': str(uuid.uuid4()), 'credential': secrets.token_urlsafe(32),
                'worker_thread_id': worker, 'main_thread_id': target,
                'name': args.name, 'executor_launch_metadata': evidence['executor_launch_metadata'],
                'gateway_registry': str(directory / 'active.json')}
        private_json(credentials, plan)
    body = {'thread_started_file': str(Path(args.thread_started_file).absolute()),
            'worker_rollout_file': str(Path(args.worker_rollout_file).absolute()),
            'main_thread_id': target, 'name': args.name,
            'registration_id': plan['registration_id'], 'credential': plan['credential']}
    result = call_gateway(admin, '/v1/admin/register', body=body, credential=admin['credential'])
    if any(result.get(key) != plan[key] for key in ('registration_id', 'worker_thread_id', 'main_thread_id')):
        raise GatewayError('registration_receipt_mismatch', 409)
    if result.get('executor_launch_metadata') != evidence['executor_launch_metadata']:
        raise GatewayError('registration_launch_metadata_mismatch', 409)
    output({key: result[key] for key in ('registration_id', 'worker_thread_id', 'main_thread_id', 'executor_launch_metadata')})


def revoke(args):
    admin = supervisor(state_directory(args.state_dir))
    output(call_gateway(admin, '/v1/admin/revoke', body={'registration_id': identifier(args.registration_id)},
                        credential=admin['credential']))


def lifecycle(args, shutdown=False):
    admin = supervisor(state_directory(args.state_dir))
    if type(admin.get('pid')) is not int or admin['pid'] <= 0 or not isinstance(admin.get('owner_id'), str):
        raise GatewayError('gateway_lifecycle_unavailable_use_foreground_ctrl_c', 409)
    owner = {'protocol': PROTOCOL, 'pid': admin['pid'], 'owner_id': identifier(admin['owner_id'])}
    status = call_gateway(admin, '/v1/admin/status', credential=admin['credential'], timeout=3)
    if any(status.get(key) != value for key, value in owner.items()) or status.get('lifecycle_protocol') != 1:
        raise GatewayError('gateway_owner_mismatch', 409)
    if not shutdown:
        output({key: status[key] for key in ('protocol', 'pid', 'owner_id', 'lifecycle_protocol',
            'state', 'ready', 'accepting_events', 'in_flight_dispatches') if key in status})
        return
    result = call_gateway(admin, '/v1/admin/shutdown', body=owner, credential=admin['credential'], timeout=3)
    if result.get('shutdown_accepted') is not True or any(result.get(key) != value for key, value in owner.items()):
        raise GatewayError('gateway_shutdown_receipt_mismatch', 409)
    # Read-only OS liveness. Reused/access-denied PID stays unverified; no
    # process signalling, descriptor deletion or replacement gateway occurs.
    from desktop_relay import process_alive
    deadline = time.monotonic() + args.wait_seconds
    while process_alive(owner['pid']) and time.monotonic() < deadline:
        time.sleep(.1)
    verified = not process_alive(owner['pid'])
    output({**owner, 'shutdown_accepted': True, 'process_exit_verified': verified,
            'state': 'exited' if verified else 'shutdown_accepted_exit_unverified'})


def reconcile(args):
    admin = supervisor(state_directory(args.state_dir))
    event = read_json_file(args.event_file)
    if not isinstance(event, dict) or set(event) != {'event_id', 'kind', 'text'}:
        raise GatewayError('invalid_event_file')
    event_id = identifier(event['event_id'])
    result = call_gateway(admin, '/v1/admin/reconcile', body={'event_id': event_id}, credential=admin['credential'])
    if result.get('event_id') != event_id:
        raise GatewayError('event_receipt_mismatch', 409)
    receipt = Path(args.receipt_file).absolute() if args.receipt_file else Path(str(Path(args.event_file).absolute()) + '.receipt.json')
    private_json(receipt, result, replace=True)
    output(result)


def prepare(args):
    path = Path(args.text_file)
    if path.is_symlink() or not path.is_file() or path.stat().st_size > 64000:
        raise GatewayError('invalid_text_file')
    text = path.read_text(encoding='utf-8')
    if not text.strip() or '\x00' in text:
        raise GatewayError('invalid_event_text')
    event = {'event_id': identifier(args.event_id) if args.event_id else str(uuid.uuid4()),
             'kind': args.kind, 'text': text}
    private_json(Path(args.event_file).absolute(), event)
    output({'event_id': event['event_id'], 'state': 'prepared', 'event_file': str(Path(args.event_file).absolute())})


def worker_call(args, send):
    credentials = read_json_file(args.credentials)
    if not isinstance(credentials, dict) or credentials.get('protocol') != 1:
        raise GatewayError('invalid_worker_credentials')
    registry = credentials.get('gateway_registry')
    if not isinstance(registry, str) or not Path(registry).is_absolute():
        raise GatewayError('invalid_gateway_registry')
    descriptor = read_json_file(registry)
    event = read_json_file(args.event_file)
    if not isinstance(event, dict) or set(event) != {'event_id', 'kind', 'text'}:
        raise GatewayError('invalid_event_file')
    event_id = identifier(event['event_id'])
    result = call_gateway(descriptor, '/v1/events' if send else '/v1/events/' + event_id,
                          body=event if send else None, registration=credentials.get('registration_id'),
                          credential=credentials.get('credential'))
    if (result.get('event_id') != event_id or result.get('registration_id') != credentials.get('registration_id')
            or result.get('worker_thread_id') != credentials.get('worker_thread_id')
            or result.get('main_thread_id') != credentials.get('main_thread_id')):
        raise GatewayError('event_receipt_mismatch', 409)
    receipt = Path(args.receipt_file).absolute() if args.receipt_file else Path(str(Path(args.event_file).absolute()) + '.receipt.json')
    private_json(receipt, result, replace=True)
    output(result)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--state-dir', help='Explicit private gateway directory (default ~/.cockdex/worker-events)')
    parser.add_argument('--codex-home', help='Supervisor session evidence root (default CODEX_HOME or ~/.codex)')
    commands = parser.add_subparsers(dest='command', required=True)
    commands.add_parser('serve', help='Start opt-in local gateway; does not launch/restart Desktop')
    commands.add_parser('status', help='Supervisor: read exact gateway identity/readiness without native work')
    shutdown = commands.add_parser('shutdown', help='Supervisor: stop admission and gracefully drain this exact gateway; never signals a process')
    shutdown.add_argument('--wait-seconds', type=float, default=5, help='Bounded OS-exit observation, 0 to 30 seconds')
    extraction = commands.add_parser('capture', help='Supervisor: extract real thread.started from saved codex exec JSONL and match its rollout')
    extraction.add_argument('--exec-jsonl', required=True)
    extraction.add_argument('--thread-started-file', required=True)
    extraction.add_argument('--evidence-file', required=True)
    registration = commands.add_parser('register', help='Privileged supervisor: bind actual executor to an existing Desktop chat')
    registration.add_argument('--thread-started-file', required=True)
    registration.add_argument('--worker-rollout-file', required=True)
    registration.add_argument('--main-thread-id', required=True)
    registration.add_argument('--name', default='')
    registration.add_argument('--credentials', required=True, help='Private file written before dispatch; never print its contents')
    revocation = commands.add_parser('revoke', help='Privileged supervisor: revoke one registration')
    revocation.add_argument('--registration-id', required=True)
    recovery = commands.add_parser('reconcile', help='Privileged supervisor: read exact native history for an uncertain event; never resend')
    recovery.add_argument('--event-file', required=True)
    recovery.add_argument('--receipt-file')
    preparation = commands.add_parser('prepare', help='Durably create an immutable event and UUID before any network request')
    preparation.add_argument('--event-file', required=True)
    preparation.add_argument('--event-id', help='Optional caller-owned stable UUID')
    preparation.add_argument('--kind', required=True, choices=('completed', 'blocked', 'failed'))
    preparation.add_argument('--text-file', required=True)
    for name in ('send', 'receipt'):
        command = commands.add_parser(name, help='Send/read the SAME prepared event; never regenerates its UUID')
        command.add_argument('--credentials', required=True)
        command.add_argument('--event-file', required=True)
        command.add_argument('--receipt-file')
    args = parser.parse_args(argv)
    if args.command == 'shutdown' and not 0 <= args.wait_seconds <= 30:
        parser.error('--wait-seconds must be between 0 and 30')
    try:
        {'serve': serve, 'capture': capture, 'register': register, 'revoke': revoke, 'reconcile': reconcile, 'prepare': prepare,
         'status': lambda value: lifecycle(value), 'shutdown': lambda value: lifecycle(value, True),
         'send': lambda value: worker_call(value, True),
         'receipt': lambda value: worker_call(value, False)}[args.command](args)
        return 0
    except Exception as error:
        code = getattr(error, 'code', 'worker_command_failed')
        output({'error': code if isinstance(code, str) and code.replace('_', '').isalnum() else 'worker_command_failed',
                'retry': 'Use the same registration/event files; never generate a replacement UUID after uncertain delivery.'})
        return 2


if __name__ == '__main__':
    sys.stdout.reconfigure(encoding='utf-8')
    raise SystemExit(main())
