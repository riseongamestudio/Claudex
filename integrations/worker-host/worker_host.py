"""Persistent, headless Codex daemon client. Never starts/restarts the daemon."""
import argparse
import hashlib
import json
import os
import re
from pathlib import Path
import secrets
import subprocess
import sys
import threading
import time
import uuid
from multiprocessing import AuthenticationError
from multiprocessing.connection import Client, Listener

# Client plugin caches must remain byte-identical to the installed package.
sys.dont_write_bytecode = True
from transport import DaemonProxy
from owner_handoff import read_ticket, verify_release
from worker_lifecycle import WorkerLifecycle, FrameworkContinuation
from worker_guard import guard_status
from worker_guard import clean_environment, thread_environment_config, validate_memory_limit
from private_server import PrivateServer
from worker_rpc import parse_request as parse_rpc_request, execute as execute_owner_rpc, MAX_RPC_BYTES
from worker_recovery import validate_proof, confirm_native_terminal
from worker_health import process_identity, activity_update

MAX_IPC = 8 * 1024 * 1024

def image_input(images):
    """Only accept inline user images. Never open a path or fetch a URL."""
    import base64
    if not isinstance(images, list) or len(images) > 6:
        raise ValueError('Invalid image list')
    total, parts = 0, []
    for url in images:
        if not isinstance(url, str):
            raise ValueError('Invalid image')
        total += len(url)
        if total > 7 * 1024 * 1024:
            raise ValueError('Image budget exceeded')
        mime, _, data = url.partition(',')
        raw = base64.b64decode(data, validate=True)
        if not ((mime == 'data:image/png;base64' and raw.startswith(b'\x89PNG\r\n\x1a\n'))
                or (mime == 'data:image/jpeg;base64' and raw.startswith(b'\xff\xd8\xff'))
                or (mime == 'data:image/gif;base64' and raw.startswith((b'GIF87a', b'GIF89a')))
                or (mime == 'data:image/webp;base64' and raw.startswith(b'RIFF') and raw[8:12] == b'WEBP')):
            raise ValueError('Invalid image format')
        parts.append({'type':'image','url':url})
    return parts


def send_json(pipe, value):
    payload = json.dumps(value, ensure_ascii=False, allow_nan=False).encode('utf-8')
    if len(payload) > MAX_IPC:
        raise ValueError('IPC message exceeds 8 MiB')
    pipe.send_bytes(payload)


def receive_json(pipe):
    try:
        value = json.loads(pipe.recv_bytes(MAX_IPC).decode('utf-8'))
    except RecursionError:
        raise ValueError('IPC JSON nesting is too deep') from None
    if not isinstance(value, dict):
        raise ValueError('IPC object required')
    return value


def atomic(path, value):
    temporary = path.with_name(path.name + '.' + uuid.uuid4().hex + '.tmp')
    try:
        with temporary.open('x', encoding='utf-8') as out:
            json.dump(value, out, ensure_ascii=False, allow_nan=False, indent=2)
            out.flush()
            os.fsync(out.fileno())
        deadline = time.monotonic() + 0.5
        while True:
            try:
                temporary.replace(path)
                break
            except OSError as error:
                if getattr(error, 'winerror', None) not in (5, 32, 33) or time.monotonic() >= deadline:
                    raise
                time.sleep(0.01)
    finally:
        try:
            temporary.unlink(missing_ok=True)
        except OSError:
            pass


class UnsupportedWorkerModel(ValueError):
    pass


class WorkerCatalogUnavailable(RuntimeError):
    pass


EFFORTS = ('low', 'medium', 'high', 'xhigh', 'max', 'ultra')


def model_rows(entries, cached=False):
    """Only send picker fields across IPC, never provider instructions or credentials."""
    for entry in entries:
        if cached and entry.get('visibility') != 'list' or entry.get('hidden') is True:
            continue
        name = entry.get('slug') if cached else entry.get('model', entry.get('id'))
        if not isinstance(name, str) or not name or len(name) > 100:
            continue
        levels = entry.get('supported_reasoning_levels' if cached else 'supportedReasoningEfforts') or []
        choices = []
        for row in levels:
            effort = row.get('effort' if cached else 'reasoningEffort')
            if effort in EFFORTS and effort not in choices:
                choices.append(effort)
        if choices:
            yield {'model': name, 'name': entry.get('display_name' if cached else 'displayName') or name,
                   'default_effort': entry.get('default_reasoning_level' if cached else 'defaultReasoningEffort'),
                   'efforts': [{'value': level} for level in choices]}


def account_models(connection):
    params, seen = {'limit': 100, 'includeHidden': False}, set()
    for _ in range(32):
        try:
            page = connection.rpc('model/list', params)
            if not isinstance(page.get('data'), list):
                raise WorkerCatalogUnavailable()
            yield from model_rows(page['data'])
            cursor = page.get('nextCursor')
            if cursor is None:
                return
            if not isinstance(cursor, str) or not cursor or len(cursor) > 8192 or cursor in seen:
                raise WorkerCatalogUnavailable()
            seen.add(cursor)
            params = {**params, 'cursor': cursor}
        except Exception as exc:
            raise WorkerCatalogUnavailable() from exc
    raise WorkerCatalogUnavailable()


def verify_model(connection, model, effort):
    """The account attached to this engine is authoritative, never a global cache."""
    if isinstance(model, str) and model and len(model) <= 100 and effort in EFFORTS:
        for row in account_models(connection):
            if row['model'] == model and any(e['value'] == effort for e in row['efforts']):
                return
    raise UnsupportedWorkerModel()


def installed_bridge_build():
    """Observe a complete Codex install, not the installer's intermediate stage."""
    name = 'bridge-claude-codex'
    root = Path.home() / 'plugins' / name
    try:
        manifest = json.loads((root / '.codex-plugin/plugin.json').read_text('utf-8'))
        version = manifest['version']
        if (manifest['name'] != name or not re.fullmatch(r'\d+\.\d+\.\d+\+codex\.\d{17}', version)
                or manifest['mcpServers'][name]['env']['CLAUDEX_BRIDGE_BUILD'] != version):
            return None
        cache = Path(os.environ.get('CODEX_HOME') or Path.home() / '.codex') / 'plugins/cache'
        for folder in cache.iterdir():
            installed = folder / name / version
            if ((installed / 'scripts/mcp.mjs').is_file()
                    and json.loads((installed / '.codex-plugin/plugin.json').read_text('utf-8')) == manifest):
                return version
    except (OSError, KeyError, ValueError, TypeError):
        pass
    return None


class Host:
    def __init__(self, state, name, model, effort, cwd, factory, thread_id=None, claim_unowned=False, handoff_file=None,
                 process_memory_bytes=None, recovery_file=None, clock=time.time, process_probe=process_identity):
        if process_memory_bytes is not None:
            validate_memory_limit(process_memory_bytes)
        self.process_memory_bytes = process_memory_bytes
        self.execution_route = 'private' if process_memory_bytes else 'daemon'
        execution_config = thread_environment_config(include_values=not process_memory_bytes)
        self.path = Path(state)
        self.path.mkdir(parents=True, exist_ok=True)
        if os.name != 'nt':
            self.path.chmod(0o700)
        self.guard = threading.RLock()
        self.reconciling = False
        self.reader_diagnostic = None
        self.bridge_build = installed_bridge_build() if process_memory_bytes else None
        self.bridge_check_at = 0
        self.connection = None
        self.closed = False
        self.pending = {}
        self.monitor = None
        self.publishing = not recovery_file
        self.recovery = None
        self.last_error = None
        self.clock = clock
        self.activity = None
        self.process_identity = process_probe(os.getpid())
        self.engine_identity = None
        self.lock_file = (self.path / 'host.lock').open('a+b')
        if os.name == 'nt':
            import msvcrt
            self.lock_file.seek(0)
            self.lock_file.write(b'0')
            self.lock_file.flush()
            self.lock_file.seek(0)
            msvcrt.locking(self.lock_file.fileno(), msvcrt.LK_NBLCK, 1)
        else:
            import fcntl
            fcntl.flock(self.lock_file.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
        self.operations_file = self.path / 'operations.json'
        self.operations = json.loads(self.operations_file.read_text('utf-8')) if self.operations_file.exists() else {}
        self.name, self.model, self.effort = name, model, effort
        self.registration = {'model': model, 'effort': effort}
        self.turn_settings = dict(self.registration)
        saved = self.path / 'status.json'
        saved_id = None
        if saved.exists():
            prior_status = json.loads(saved.read_text('utf-8'))
            if isinstance(prior_status.get('activity'), dict):
                self.activity = prior_status['activity']
            if prior_status.get('execution_route') == 'private' and not process_memory_bytes:
                self.lock_file.close()
                raise RuntimeError('Private worker restart requires its explicit process-memory guard; no daemon fallback')
            saved_id = prior_status.get('thread_id')
            if saved_id and thread_id and saved_id != thread_id:
                raise RuntimeError('State belongs to a different thread')
            thread_id = thread_id or saved_id
        self.thread_id, self.turn_id, self.status = thread_id, None, 'starting'
        self.log = (self.path / 'events.jsonl').open('a', encoding='utf-8', buffering=1)
        self.lifecycle = self.path / 'lifecycle.json'
        try:
            handoff = read_ticket(handoff_file) if handoff_file else None
            recovery = None
            if recovery_file:
                if not saved_id or handoff or self.execution_route != 'private':
                    raise RuntimeError('Recovery requires this saved private owner, not an external thread or another route')
                recovery = validate_proof(self.path, recovery_file, thread_id=saved_id, name=name,
                                          model=model, effort=effort, process_memory_bytes=process_memory_bytes)
            if thread_id and not saved_id and not handoff:
                raise RuntimeError('An external existing thread requires its owning runner release ticket')
            if handoff:
                if not claim_unowned or (thread_id, name, model, effort, str(Path(cwd).resolve())) != (
                        handoff['thread_id'], handoff['name'], handoff['model'], handoff['effort'], handoff['cwd']):
                    raise RuntimeError('Handoff identity or configuration mismatch')
                codex_home = str(Path(os.environ.get('CODEX_HOME') or Path.home() / '.codex').resolve())
                if codex_home != handoff['codex_home']:
                    raise RuntimeError('Handoff belongs to another CODEX_HOME')
                verify_release(handoff)
            if saved_id and not handoff:
                # A fresh worker can inherit its launcher's Desktop originator.
                # Only the local creation receipt exempts it from the external-session check.
                registration = json.loads(self.lifecycle.read_bytes()) if self.lifecycle.exists() else {}
                if registration != {'status': 'created', 'thread_id': saved_id}:
                    from worker_recovery import require_runner_origin
                    require_runner_origin(os.environ.get('CODEX_HOME') or Path.home() / '.codex', saved_id)
            if not thread_id and self.lifecycle.exists():
                raise RuntimeError('Previous thread creation is uncertain; inspect daemon before retry')
            self.connection = factory(self.event)
            if process_memory_bytes and (getattr(self.connection, 'process_memory_bytes', None) != process_memory_bytes
                                         or getattr(self.connection, 'memory_guard_verified', False) is not True):
                raise RuntimeError('Requested process-memory cap was not verified on a private app-server; no thread initialized')
            engine_pid = getattr(getattr(self.connection, 'process', None), 'pid', None)
            if engine_pid and self.execution_route == 'private':
                self.engine_identity = dict(process_probe(engine_pid), pid=engine_pid)
            self.connection.rpc('initialize', {'clientInfo': {'name': 'claudex-worker-host', 'version': '1'},
                                               'capabilities': {'experimentalApi': True}})
            self.connection.send({'method': 'initialized', 'params': {}})
            if thread_id:
                uuid.UUID(thread_id)
                if not claim_unowned:
                    raise RuntimeError('Resume requires explicit --claim-unowned after owner handoff')
                try:
                    found = self.connection.rpc('thread/read', {'threadId': thread_id, 'includeTurns': False})['thread']
                except Exception as error:
                    if getattr(error, 'rpc_code', None) == -32600 and str(error) == 'thread not loaded: ' + thread_id:
                        found = {'id': thread_id, 'status': {'type': 'notLoaded'}}
                    else:
                        raise
                if found.get('id') != thread_id or found.get('status', {}).get('type') != 'notLoaded':
                    raise RuntimeError('Refusing resume: target is loaded, unavailable, or has another owner')
                resume = {'threadId': thread_id, 'excludeTurns': True, 'config': execution_config}
                if recovery and prior_status.get('turn_settings'):
                    # The signed-off registration is immutable. The validated
                    # snapshot contains the live settings, also for 1.2.16.
                    self.turn_settings = dict(recovery['turn_settings'])
                    self.model, self.effort = self.turn_settings['model'], self.turn_settings['effort']
                    if self.turn_settings != self.registration:
                        verify_model(self.connection, self.model, self.effort)
                    resume.update(model=self.model, config={**execution_config, 'model_reasoning_effort': self.effort})
                response = self.connection.rpc('thread/resume', resume)
                resumed = response['thread']
                if resumed.get('id') != thread_id:
                    raise RuntimeError('Resume returned a different thread')
                if recovery:
                    self.recovery = confirm_native_terminal(self.connection, recovery, response)
                if handoff:
                    if (response.get('model'), response.get('reasoningEffort')) != (model, effort):
                        raise RuntimeError('Resumed model/effort differ from runner release; no input sent')
                    atomic(self.lifecycle, {'status': 'adopted', 'thread_id': thread_id,
                                           'handoff_id': handoff['operation_id']})
            else:
                verify_model(self.connection, model, effort)
                atomic(self.lifecycle, {'status': 'unknown'})
                self.thread_id = self.connection.rpc('thread/start', {'cwd': str(cwd), 'model': model,
                                                                     'config': {**execution_config, 'model_reasoning_effort': effort}})['thread']['id']
                atomic(self.lifecycle, {'status': 'created', 'thread_id': self.thread_id})
            self.save()
            # A native title may have been renamed after initial registration.
            if not recovery and not handoff:
                self.connection.rpc('thread/name/set', {'threadId': self.thread_id, 'name': name})
            self.status = 'idle'
            self.monitor = WorkerLifecycle(self.path, self.thread_id, dispatch=FrameworkContinuation(),
                ready=lambda: not self.closed and self.status == 'idle' and not self.pending)
            if self.recovery and self.recovery.get('interrupted_turn_id'):
                self.monitor.recover_crash(self.recovery['interrupted_turn_id'])
            if self.recovery and self.recovery.get('owner_replacement'):
                # The proof binds hold=None before the authorized owner-only
                # stop. Consume only that maintenance stop after native terminal
                # verification, never a pre-existing user hold or a retry.
                hold = self.monitor.snapshot().get('hold')
                if hold != self.recovery['prior_hold'] or hold not in (None, 'stop'):
                    raise RuntimeError('Replacement hold changed after terminal verification')
                if hold == 'stop': self.monitor.control('resume')
                self.recovery['maintenance_stop_consumed'] = hold == 'stop'
            self.publishing = True
            self.save()
        except BaseException:
            self.close()
            raise

    def save(self):
        with self.guard:
            # A rejected recovery must leave the last owner receipt intact.
            if self.publishing:
                atomic(self.path / 'status.json', self.snapshot())

    def snapshot(self):
        with self.guard:
            return {'name': self.name, 'thread_id': self.thread_id, 'turn_id': self.turn_id,
                'status': self.status, 'model': self.model, 'effort': self.effort, 'pid': os.getpid(),
                'pending_requests': list(self.pending.values()), 'turn_settings': dict(self.turn_settings),
                'registration': dict(self.registration), 'configuration_version': 2,
                'execution_route': self.execution_route, 'bridge_build': self.bridge_build,
                'bridge_reload_version': 1, 'models_version': 1, 'image_input_version': 1,
                'execution_guard': guard_status(self.process_memory_bytes),
                'process_identity': self.process_identity, 'engine_identity': self.engine_identity, 'activity': self.activity,
                'reader_diagnostic': self.reader_diagnostic,
                'recovery': self.recovery,
                'lifecycle': self.monitor.snapshot() if self.monitor else None,
                'host_closed': self.closed, 'health_error': self.last_error}

    def report_error(self, phase, error):
        # Never save exception text, request bodies, prompts, paths or a stack.
        self.last_error = {'phase': phase, 'type': type(error).__name__}
        for name in ('errno', 'winerror'):
            value = getattr(error, name, None)
            if isinstance(value, int) and not isinstance(value, bool):
                self.last_error[name] = value
        try:
            atomic(self.path / 'host-error.json', {**self.last_error, 'pid': os.getpid()})
        except (OSError, ValueError):
            pass  # Failure to write a diagnostic must not close the listener.

    def control(self, command):
        with self.guard:
            self.monitor.control(command)
            self.save()
            return self.snapshot()

    def _check_lost_frame(self, connection, turn_id):
        """Read from the same engine off the stdio reader. Never resume or replay."""
        try:
            current = connection.rpc('thread/read', {'threadId': self.thread_id, 'includeTurns': False})
            thread = current.get('thread', {})
            if thread.get('id') != self.thread_id or not turn_id:
                return
            # Idle alone is insufficient. Require an exact terminal for this
            # turn from its own engine, not an observer's reconstructed state.
            page = connection.rpc('thread/turns/list', {'threadId': self.thread_id,
                'itemsView': 'notLoaded', 'sortDirection': 'desc', 'limit': 8})
            candidates = [t for t in page.get('data', []) if isinstance(t, dict) and t.get('id') == turn_id]
            if len(candidates) != 1 or candidates[0].get('status') not in ('completed', 'failed', 'interrupted'):
                return
            with self.guard:
                if not self.closed and self.turn_id == turn_id and self.connection is connection:
                    self.event(connection, {'method': 'turn/completed', 'params': {'threadId': self.thread_id,
                        'turn': {'id': turn_id, 'status': candidates[0]['status']}}})
        except Exception as error:
            self.report_error('oversized_frame_probe', error)
        finally:
            with self.guard:
                self.reconciling = False

    def event(self, connection, event):
        # Never reject another client's approval. Expose own requests for the caller to handle.
        with self.guard:
            if self.closed:
                return
            if not isinstance(event, dict) or not isinstance(event.get('params', {}), dict):
                self.report_error('event_shape', ValueError())
                return
            params = event.get('params', {})
            if event.get('method') in ('_oversized', '_disconnected'):
                reason = params.get('reason')
                self.reader_diagnostic = {
                    'type': 'oversized' if event['method'] == '_oversized' else
                            (reason if reason in ('eof', 'ValueError', 'JSONDecodeError', 'OSError',
                                'UnicodeDecodeError', 'BrokenPipeError', 'RecursionError') else 'reader_closed'),
                    'bytes': params.get('bytes') if type(params.get('bytes')) is int else None,
                    'engine_alive': params.get('engine_alive') if type(params.get('engine_alive')) is bool else None,
                }
            if event.get('method') == '_oversized':
                if not self.reconciling and self.turn_id:
                    self.reconciling = True
                    threading.Thread(target=self._check_lost_frame, args=(connection, self.turn_id),
                                     name='claudex-frame-check', daemon=True).start()
            elif event.get('method') == '_disconnected':
                self.status = 'disconnected'
            elif params.get('threadId') != self.thread_id:
                return
            elif (self.monitor and event.get('method', '').startswith('item/')
                  and params.get('turnId') and params.get('turnId') != self.turn_id
                  and any(t['turn_id'] == params['turnId'] for t in self.monitor.events()['events'])):
                return  # A background tool may finish well after the turn has ended.
            elif event.get('method') == 'serverRequest/resolved' and params.get('requestId') is not None:
                self.pending.pop(str(params['requestId']), None)
            elif 'id' in event:
                key = str(event['id'])
                self.pending[key] = {'id': event['id'], 'method': event['method']}
            elif event.get('method') == 'turn/started':
                turn = params.get('turn')
                if not isinstance(turn, dict) or not isinstance(turn.get('id'), str) or not 0 < len(turn['id']) <= 256:
                    self.report_error('turn_started_shape', ValueError())
                    return
                if self.monitor and any(row['turn_id'] == turn['id'] for row in self.monitor.events()['events']):
                    return  # A late start must not reopen an already terminal turn.
                self.turn_id = turn['id']
                self.status = 'active'
            elif event.get('method') == 'turn/completed':
                turn = params.get('turn')
                if (not isinstance(turn, dict) or not isinstance(turn.get('id'), str)
                        or turn.get('status') not in ('completed', 'failed', 'interrupted', 'cancelled', 'canceled',
                                                      'aborted', 'stopped', 'paused', 'blocked')):
                    self.report_error('turn_completed_shape', ValueError())
                    return
                if turn['id'] != self.turn_id:
                    return  # duplicate/stale terminal, never the current turn
                self.status = 'idle'
                self.turn_id = None
            self.activity = activity_update(self.activity, event, self.thread_id, self.clock())
            if self.monitor:
                try:
                    # Commit the terminal receipt before publishing a status
                    # snapshot or exposing idle to a concurrent IPC reader.
                    self.monitor.observe(event, pending_requests=bool(self.pending))
                except Exception as error:
                    self.report_error('lifecycle_event', error)
                    if self.status != 'disconnected':
                        self.status = 'degraded'
            # Never retain message, prompt, tool output, arguments, or approval contents.
            try:
                self.log.write(json.dumps({'method': event.get('method'), 'status': self.status}) + '\n')
            except (OSError, ValueError) as error:
                self.report_error('event_log', error)
            try:
                self.save()
            except (OSError, ValueError) as error:
                self.report_error('event_snapshot', error)

    def refresh_bridge(self, *, before_turn=False):
        # Called only by the serial IPC owner. Never block the event reader,
        # touch a shared daemon, change a turn or replay user input.
        if self.execution_route != 'private' or (not before_turn and time.monotonic() < self.bridge_check_at):
            return
        def idle():
            return (not self.closed and self.status == 'idle' and not self.turn_id and not self.pending
                    and not self.reconciling and not self.monitor.snapshot().get('hold'))
        with self.guard:
            if not idle():
                return
        self.bridge_check_at = time.monotonic() + 15
        version = installed_bridge_build()
        if not version or self.bridge_build == version:
            return
        try:
            thread = self.connection.rpc('thread/read', {'threadId': self.thread_id, 'includeTurns': False},
                                         timeout=3)['thread']
            with self.guard:
                if (not idle() or thread.get('id') != self.thread_id
                        or thread.get('status', {}).get('type') != 'idle' or installed_bridge_build() != version):
                    return
            self.connection.rpc('config/mcpServer/reload', {}, timeout=5)
            with self.guard:
                self.bridge_build = version
                self.save()
        except Exception as error:
            # Recheck the build on the next idle probe. The user's operation
            # still has exactly one path through the existing app-server.
            self.report_error('bridge_reload', error)

    def configure(self, body):
        # The sole IPC listener serializes configuration with every write.
        # Never block the event reader while performing engine RPC.
        if (self.execution_route != 'private' or body.get('thread_id') != self.thread_id
                or body.get('expected_pid', os.getpid()) != os.getpid()):
            return {'error': 'wrong_owner'}
        pair = {'model': body.get('model'), 'effort': body.get('effort')}
        def idle():
            lifecycle = self.monitor.snapshot()
            return (not self.closed and self.status == 'idle' and not self.turn_id and not self.pending
                    and not self.reconciling and not lifecycle.get('hold')
                    and lifecycle['retry']['state'] in ('none', 'blocked', 'exhausted'))
        with self.guard:
            if not idle():
                return {'error': 'not_idle'}
        try:
            verify_model(self.connection, **pair)
            thread = self.connection.rpc('thread/read', {'threadId': self.thread_id, 'includeTurns': False})['thread']
            if thread.get('id') != self.thread_id or thread.get('status', {}).get('type') != 'idle':
                return {'error': 'not_idle'}
        except UnsupportedWorkerModel:
            return {'error': 'unsupported_model_effort'}
        except Exception:
            return {'error': 'owner_or_catalog_unverified'}
        with self.guard:
            if not idle():
                return {'error': 'not_idle'}
            previous, self.turn_settings = self.turn_settings, pair
            self.model, self.effort = pair['model'], pair['effort']
            try:
                self.save()
            except Exception:
                self.turn_settings = previous
                self.model, self.effort = previous['model'], previous['effort']
                return {'error': 'configuration_not_saved'}
            return {'configured': True, 'thread_id': self.thread_id, 'pid': os.getpid(), **pair}

    def send(self, operation_id, text, images=None):
        uuid.UUID(operation_id)
        parts = image_input([] if images is None else images)
        if not isinstance(text, str) or (not text.strip() and not parts):
            raise ValueError('Nonempty input required')
        if text.strip():
            parts.insert(0, {'type': 'text', 'text': text})
        # Preserve existing text-only operation receipts.
        payload = b'images-v1\0' + json.dumps(parts, ensure_ascii=False).encode() if images else text.encode()
        digest = hashlib.sha256(payload).hexdigest()
        with self.guard:
            prior = self.operations.get(operation_id)
            if prior:
                if prior['digest'] != digest:
                    raise ValueError('Operation ID reused with different input')
                return prior  # pending/unknown is never resent, including after host restart
        self.refresh_bridge(before_turn=True)
        with self.guard:
            prior = self.operations.get(operation_id)
            if prior:
                if prior['digest'] != digest:
                    raise ValueError('Operation ID reused with different input')
                return prior
            self.before_input(operation_id, refreshed=True)
            record = {'digest': digest, 'status': 'unknown', 'thread_id': self.thread_id}
            self.operations[operation_id] = record
            atomic(self.operations_file, self.operations)
        params = {'threadId': self.thread_id, 'input': parts,
                  **self.turn_settings, 'clientUserMessageId': operation_id}
        try:
            try:
                result = self.connection.rpc('turn/start', params)
            except Exception as error:
                refused = str(error) in {
                    'failed to submit turn input: ActiveTurnNotSteerable { turn_kind: Review }',
                    'failed to submit turn input: ActiveTurnNotSteerable { turn_kind: Compact }'}
                if not (refused and getattr(error, 'rpc_code', None) == -32603
                        and getattr(error, 'rpc_data', None) is None):
                    raise
                queued = self.connection.rpc('thread/queue/add', params)['queuedSubmission']
                if (not queued.get('id') or queued.get('clientUserMessageId') != operation_id
                        or queued.get('input') != params['input']):
                    raise ValueError('Queue receipt mismatch')
                record.update(status='accepted', queue_id=queued['id'])
            else:
                turn = result['turn']['id']
                if not isinstance(turn, str) or not turn:
                    raise ValueError('Missing turn receipt')
                record.update(status='accepted', turn_id=turn)
        except Exception as error:
            # Even a timeout may have delivered. No fallback route or automatic second mutation.
            record.update(error=type(error).__name__, rpc_code=getattr(error, 'rpc_code', None))
        with self.guard:
            atomic(self.operations_file, self.operations)
        return record

    def before_input(self, operation_id, *, refreshed=False):
        if not refreshed:
            self.refresh_bridge(before_turn=True)
        with self.guard:
            if self.monitor and not self.monitor.before_input(operation_id):
                error = RuntimeError('Framework continuation was superseded; no input submitted')
                error.rpc_code, error.rpc_data = -32600, None
                raise error
            self.save()

    def close(self):
        with self.guard:
            if self.closed:
                return
            self.closed = True
            self.status = 'closed'
            if self.monitor:
                try:
                    self.monitor.close()
                except Exception as error:
                    self.report_error('lifecycle_close', error)
            try:
                self.save()
            except (OSError, ValueError) as error:
                self.report_error('close_snapshot', error)
        try:
            if self.connection:
                self.connection.close()  # closes only this framework-owned connection
        except Exception as error:
            self.report_error('connection_close', error)
        finally:
            try:
                self.log.close()
            finally:
                self.lock_file.close()


def address(state):
    if os.name != 'nt':
        # macOS sun_path is only 104 bytes. The normal private registration
        # directory includes a full origin hash and can exceed that limit.
        private = Path('/tmp') / ('claudex-ipc-' + str(os.getuid()))
        private.mkdir(mode=0o700, exist_ok=True)
        info = private.lstat()
        if private.is_symlink() or not private.is_dir() or info.st_uid != os.getuid() or info.st_mode & 0o077:
            raise PermissionError('Untrusted worker socket directory')
        key = hashlib.sha256(os.fsencode(Path(state).resolve())).hexdigest()[:40]
        return str(private / (key + '.sock'))
    key = hashlib.sha256(str(Path(state).resolve()).casefold().encode()).hexdigest()[:24]
    return r'\\.\pipe\claudex-worker-' + key


def request(state, body):
    token = bytes.fromhex((Path(state) / 'ipc.key').read_text().strip())
    with Client(address(state), family='AF_PIPE' if os.name == 'nt' else 'AF_UNIX', authkey=token) as pipe:
        send_json(pipe, body)
        if not pipe.poll(30):
            raise TimeoutError('Host receipt missing; inspect same operation ID, do not resend with a new ID')
        return receive_json(pipe)


def serve_listener(host, listener):
    """A bad or disappearing IPC client does not own the persistent host."""
    while True:
        phase = 'ipc_accept'
        try:
            with listener.accept() as pipe:
                phase = 'ipc_client'
                if not pipe.poll(5):
                    continue
                body = receive_json(pipe)
                command = body.get('command')
                if command == 'send':
                    response = host.send(body['operation_id'], body['text'], body.get('images'))
                elif command == 'models':
                    if (body.get('expected_pid') != os.getpid() or body.get('thread_id') != host.thread_id
                            or host.execution_route != 'private' or host.closed):
                        response = {'error': 'wrong_owner'}
                    else:
                        try:
                            response = {'thread_id': host.thread_id, 'pid': os.getpid(),
                                        'models': list(account_models(host.connection))}
                        except WorkerCatalogUnavailable:
                            response = {'error': 'owner_or_catalog_unverified'}
                elif command == 'configure':
                    response = host.configure(body)
                elif command == 'rpc':
                    response = execute_owner_rpc(host, body.get('request'))
                elif command == 'events':
                    try:
                        response = host.monitor.events(body.get('after_sequence', 0))
                    except ValueError:
                        response = {'error': {'code': -32602, 'message': 'Invalid lifecycle event cursor'}}
                elif command in ('pause-retries', 'resume-retries', 'cancel-retries', 'stop'):
                    control = {'pause-retries': 'pause', 'resume-retries': 'resume',
                               'cancel-retries': 'cancel', 'stop': 'stop'}[command]
                    response = host.control(control)
                else:
                    if command == 'status' and hasattr(host, 'refresh_bridge'):
                        host.refresh_bridge()
                    response = host.snapshot()
                    # Before v2, bridge clients validate top-level fields against
                    # immutable registration. Their UI uses turn_settings.
                    if command == 'status' and body.get('configuration_version') != 2:
                        response.update(host.registration)
                send_json(pipe, response)
                if command == 'stop':
                    return
        except (EOFError, OSError, ValueError, KeyError, TypeError, AttributeError, AuthenticationError) as error:
            host.report_error(phase, error)
            # A genuinely closed listener cannot accept another client. All
            # client EOF, authentication and malformed-input failures continue.
            if getattr(error, 'winerror', None) == 6 or getattr(error, 'errno', None) == 9:
                return


def main():
    # The parent launcher should scrub before spawn too. This additionally
    # removes sensitive values when a user invokes `run` directly.
    for name in set(os.environ) - set(clean_environment()):
        del os.environ[name]
    if sys.stdout is not None and hasattr(sys.stdout, 'reconfigure'):
        sys.stdout.reconfigure(encoding='utf-8')
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('command', choices=['run', 'launch', 'send', 'status', 'events', 'stop', 'rpc', 'configure',
                                          'pause-retries', 'resume-retries', 'cancel-retries'])
    parser.add_argument('--state', required=True)
    parser.add_argument('--codex')
    parser.add_argument('--cwd', default=os.getcwd())
    parser.add_argument('--name')
    parser.add_argument('--model', default='gpt-6.1-sol')
    parser.add_argument('--effort', default='high')
    parser.add_argument('--thread-id')
    parser.add_argument('--expected-pid', type=int)
    parser.add_argument('--json-result', action='store_true')
    parser.add_argument('--claim-unowned', action='store_true')
    parser.add_argument('--handoff-file')
    parser.add_argument('--recovery-file')
    parser.add_argument('--operation-id')
    parser.add_argument('--text-file')
    parser.add_argument('--after-sequence', type=int, default=0)
    parser.add_argument('--process-memory-bytes', type=int,
                        help='Use a private framework app-server with a Windows per-process Job memory cap')
    args = parser.parse_args()
    if args.command == 'events' and args.after_sequence < 0:
        parser.error('after-sequence must be nonnegative')
    state = Path(args.state).resolve()
    if args.command == 'launch':
        if not args.name or not args.codex:
            parser.error('launch requires --name and --codex')
        original = sys.argv[1:]
        original[0] = 'run'
        options = {'creationflags': 0x00000008 | 0x00000200 | 0x01000000} if os.name == 'nt' else {'start_new_session': True}
        child = subprocess.Popen([sys.executable, str(Path(__file__).resolve()), *original], stdin=subprocess.DEVNULL,
                                 stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=clean_environment(), **options)
        print(json.dumps({'pid': child.pid, 'status': 'spawned-not-ready'}))
        return
    if args.command == 'configure':
        if not args.thread_id or any(not any(t == flag or t.startswith(flag + '=') for t in sys.argv[2:])
                                     for flag in ('--model', '--effort')):
            parser.error('configure requires --thread-id, --model and --effort')
        uuid.UUID(args.thread_id)
        reply = request(state, {'command': 'configure', 'thread_id': args.thread_id,
                                'model': args.model, 'effort': args.effort,
                                **({'expected_pid': args.expected_pid} if args.expected_pid else {})})
        if not (reply.get('configured') is True and reply.get('thread_id') == args.thread_id
                and reply.get('model') == args.model and reply.get('effort') == args.effort):
            print(json.dumps({'error': reply.get('error', 'owner_upgrade_required')}))
            raise SystemExit(0 if args.json_result else 1)
        print(json.dumps(reply))
        return
    if args.command in ('send', 'status', 'events', 'stop', 'rpc', 'pause-retries', 'resume-retries', 'cancel-retries'):
        body = {'command': args.command}
        if args.command == 'status':
            body['configuration_version'] = 2
        if args.command == 'rpc':
            try:
                body['request'] = parse_rpc_request(sys.stdin.buffer.read(MAX_RPC_BYTES + 1))
            except (ValueError, UnicodeError):
                print(json.dumps({'error': {'code': -32602, 'message': 'Invalid or oversized worker RPC JSON', 'data': None}}))
                return
        if args.command == 'events':
            body['after_sequence'] = args.after_sequence
        if args.command == 'send':
            if not args.operation_id or not args.text_file:
                parser.error('send requires --operation-id and --text-file')
            body.update(operation_id=args.operation_id, text=Path(args.text_file).read_text('utf-8'))
        try:
            reply = request(state, body)
        except (EOFError, OSError, TimeoutError, ValueError):
            if args.command != 'rpc':
                raise
            reply = {'error': {'code': -32000, 'message': 'Private worker IPC receipt is unconfirmed; inspect the same operation ID', 'data': None}}
        print(json.dumps(reply, ensure_ascii=False))
        return
    if not args.name or not args.codex:
        parser.error('run/launch requires --name and absolute --codex path')
    state.mkdir(parents=True, exist_ok=True)
    try:
        connection = (lambda callback: PrivateServer(args.codex, callback, args.cwd, args.process_memory_bytes)) if args.process_memory_bytes else (
                     lambda callback: DaemonProxy(args.codex, callback, args.cwd))
        host = Host(state, args.name, args.model, args.effort, args.cwd,
                    connection, args.thread_id, args.claim_unowned,
                    args.handoff_file, process_memory_bytes=args.process_memory_bytes, recovery_file=args.recovery_file)
        (state / 'startup-error.json').unlink(missing_ok=True)
        token_file = state / 'ipc.key'
        if not token_file.exists():
            token_file.write_text(secrets.token_hex(32))
        if os.name != 'nt':
            token_file.chmod(0o600)
            socket_path = Path(address(state))
            if socket_path.exists():
                socket_path.unlink()  # state lock already acquired; only this host's private endpoint
        with Listener(address(state), family='AF_PIPE' if os.name == 'nt' else 'AF_UNIX', authkey=bytes.fromhex(token_file.read_text().strip())) as listener:
            if os.name != 'nt':
                Path(address(state)).chmod(0o600)
            try:
                serve_listener(host, listener)
            finally:
                host.close()
    except BaseException as error:
        atomic(state / 'startup-error.json', {'type': type(error).__name__, 'rpc_code': getattr(error, 'rpc_code', None)})
        raise


if __name__ == '__main__':
    main()
