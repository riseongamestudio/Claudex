"""Staged, opt-in stdio relay. Never attaches to or reconfigures a running Desktop.

The console entry must inherit Desktop's stdio. A reviewed activation plan is
required; the shipped plan is disabled until Windows runtime parity is verified.
"""
from collections import OrderedDict
import copy
import hashlib
import http.client
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import re
import secrets
import sqlite3
import subprocess
import sys
import threading
import time
import uuid
from contextlib import contextmanager

from control import ControlError, identifier, text, _input_images, validate_form, elicitation_metadata, validate_approval_decision, validate_permission_response
from app_paths import app_data, integration_data
from external_urls import validate_external_url

MAX_FRAME = 8 * 1024 * 1024
METHODS = {'item/commandExecution/requestApproval', 'item/fileChange/requestApproval',
           'item/permissions/requestApproval', 'item/tool/requestUserInput',
           'mcpServer/elicitation/request'}
GATES = ('engine_identity', 'sandbox_service', 'cua', 'mcp_parent_binding', 'desktop_metadata')
CHAT_CONTROL_PATHS = {'/v1/chat-controls/read': 'read', '/v1/chat-controls/models': 'models',
                      '/v1/chat-controls/commands': 'commands', '/v1/chat-controls/query': 'query',
                      '/v1/chat-controls/action': 'mutate'}
CHAT_CONTROL_REQUEST_LIMIT = 32 * 1024
CHAT_CONTROL_RESPONSE_LIMIT = 256 * 1024


def chat_controls_protocol_support(plan):
    """Optional structural support never disables a healthy core Relay."""
    from engine_compatibility import chat_controls_contract, verify_bundled_upgrade
    try:
        baseline, digest = chat_controls_contract()
        if plan.get('engineSha256') == baseline.get('engineSha256'):
            return True, None  # Exact initial reviewed schema provenance only.
        evidence = plan.get('validation', {}).get('automaticBundledUpgrade', {})
        if (evidence.get('engineSha256') != plan.get('engineSha256')
                or evidence.get('nativeChatControlsContractSha256') != digest):
            # Same model-free checker as automatic upgrades; never a chat
            # recipient, turn, inference call or relaxation of the core guard.
            evidence = verify_bundled_upgrade(Path(plan['engine']))
        return (True, None) if evidence.get('nativeChatControlsCompatible') is True else (
            False, evidence.get('nativeChatControlsUnavailable', 'optional_protocol_incompatible'))
    except Exception:
        return False, 'optional_protocol_unavailable'


def process_alive(pid):
    """Unknown/access-denied means alive. Never signal a Windows process."""
    if isinstance(pid, bool) or not isinstance(pid, int) or not 0 < pid <= 0xFFFFFFFF:
        return True
    if os.name != 'nt':
        try: os.kill(pid, 0)
        except ProcessLookupError: return False
        except PermissionError: return True
        return True
    import ctypes
    from ctypes import wintypes
    kernel = ctypes.WinDLL('kernel32', use_last_error=True)
    kernel.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
    kernel.OpenProcess.restype = wintypes.HANDLE
    kernel.WaitForSingleObject.argtypes = [wintypes.HANDLE, wintypes.DWORD]
    kernel.CloseHandle.argtypes = [wintypes.HANDLE]
    handle = kernel.OpenProcess(0x00100000, False, pid)
    if not handle:
        return ctypes.get_last_error() != 87
    try: return kernel.WaitForSingleObject(handle, 0) != 0
    finally: kernel.CloseHandle(handle)


@contextmanager
def registry_claim(path):
    """Serialize stale-owner replacement, including simultaneous launches."""
    if os.name != 'nt':
        import fcntl
        with path.with_suffix('.claim.lock').open('a+b') as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            try: yield
            finally: fcntl.flock(lock, fcntl.LOCK_UN)
        return
    import ctypes
    from ctypes import wintypes
    kernel = ctypes.WinDLL('kernel32', use_last_error=True)
    kernel.CreateMutexW.argtypes = [ctypes.c_void_p, wintypes.BOOL, wintypes.LPCWSTR]
    kernel.CreateMutexW.restype = wintypes.HANDLE
    kernel.WaitForSingleObject.argtypes = [wintypes.HANDLE, wintypes.DWORD]
    kernel.ReleaseMutex.argtypes = [wintypes.HANDLE]
    kernel.CloseHandle.argtypes = [wintypes.HANDLE]
    name = 'Local\\CockdexRelayRegistry-' + hashlib.sha256(os.path.normcase(str(path.absolute())).encode()).hexdigest()
    handle = kernel.CreateMutexW(None, False, name)
    if not handle:
        raise OSError('Cannot lock Desktop relay registration')
    acquired = False
    try:
        acquired = kernel.WaitForSingleObject(handle, 3000) in (0, 0x80)
        if not acquired:
            raise OSError('Desktop relay registration is busy')
        yield
    finally:
        if acquired: kernel.ReleaseMutex(handle)
        kernel.CloseHandle(handle)


class RegistryConflictError(OSError):
    """A live or unverifiable registration may never be displaced."""


def publish_registry(path, value):
    with registry_claim(path):
        if path.exists():
            if path.is_symlink() or path.stat().st_size > 8192:
                raise RegistryConflictError('Invalid existing relay registration')
            try: old = json.loads(path.read_bytes())
            except (ValueError, OSError): raise RegistryConflictError('Cannot verify existing relay owner') from None
            if (not isinstance(old, dict) or old.get('schemaVersion') != 1
                    or not _runtime_matches_owner(old, old)):
                raise RegistryConflictError('Cannot verify existing relay owner identity')
            # The wrapper can outlive its native engine when a descendant keeps
            # inherited stdout open. Only an OS-proven dead wrapper OR engine
            # permits replacement; access-denied/unknown liveness stays protected.
            wrapper_dead = process_alive(old['pid']) is False
            engine_dead = process_alive(old['enginePid']) is False
            if not wrapper_dead and not engine_dead:
                raise RegistryConflictError('Existing Desktop relay owner is still alive or unverified')
            path.unlink()  # Only a verified obsolete owner, under the claim lock.
        fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        with os.fdopen(fd, 'wb') as output:
            output.write(_json(value))


def release_registry(path, owner):
    """A delayed shutdown must never unlink a subsequent owner's registry."""
    try:
        with registry_claim(path):
            if path.is_symlink() or path.stat().st_size > 8192:
                return False
            current = json.loads(path.read_bytes())
            if current.get('schemaVersion') != 1 or not _runtime_matches_owner(current, owner):
                return False
            path.unlink()
            return True
    except (OSError, ValueError, TypeError, AttributeError):
        return False


def publish_instance_status(registry, owner, state):
    """Credential-free diagnostics for this launch, separate from canonical owner."""
    if state not in {'active', 'unavailable', 'incompatible', 'registration_conflict', 'desktop_exited', 'engine_exited'}:
        return False
    path = Path(registry).parent / ('instance-' + str(owner['pid']) + '.json')
    temporary = path.with_suffix('.' + secrets.token_hex(8) + '.tmp')
    try:
        path.parent.mkdir(parents=True, exist_ok=True)
        with temporary.open('x', encoding='utf-8') as output:
            json.dump({key: owner[key] for key in ('pid', 'enginePid', 'epoch')}
                      | {'version': 1, 'state': state, 'at': time.time()}, output)
        temporary.replace(path)
        return True
    except (OSError, ValueError, KeyError):
        return False
    finally:
        try: temporary.unlink(missing_ok=True)
        except OSError: pass


def _runtime_matches_owner(status, owner):
    return (isinstance(status, dict) and isinstance(owner, dict)
            and isinstance(owner.get('pid'), int) and not isinstance(owner.get('pid'), bool) and 0 < owner['pid'] <= 0xFFFFFFFF
            and isinstance(owner.get('enginePid'), int) and not isinstance(owner.get('enginePid'), bool) and 0 < owner['enginePid'] <= 0xFFFFFFFF
            and isinstance(owner.get('epoch'), str) and bool(owner['epoch'])
            and status.get('pid') == owner.get('pid')
            and status.get('enginePid') == owner.get('enginePid')
            and status.get('epoch') == owner.get('epoch'))


def publish_runtime_status(registry, value):
    """An auxiliary launch must not replace the live conversation owner's status."""
    registry = Path(registry)
    path = registry.parent / 'runtime-status.json'
    temporary = path.with_name('runtime-' + secrets.token_hex(8) + '.tmp')
    try:
        registry.parent.mkdir(parents=True, exist_ok=True)
        with registry_claim(registry):
            if registry.exists():
                if registry.is_symlink() or registry.stat().st_size > 8192:
                    return False
                owner = json.loads(registry.read_text(encoding='utf-8'))
                if not isinstance(owner, dict) or owner.get('schemaVersion') != 1:
                    return False
                if process_alive(owner.get('pid')) and not _runtime_matches_owner(value, owner):
                    return False
            elif path.exists():
                # Failed activation has no registry. Preserve another live
                # launch's failure status rather than letting a probe relabel it.
                if path.is_symlink() or path.stat().st_size > 8192:
                    return False
                previous = json.loads(path.read_text(encoding='utf-8'))
                if (not isinstance(previous, dict)
                        or process_alive(previous.get('pid')) and not _runtime_matches_owner(value, previous)):
                    return False
            with temporary.open('x', encoding='utf-8') as output:
                json.dump(value, output)
            temporary.replace(path)
        return True
    except (OSError, ValueError, TypeError):
        return False
    finally:
        try: temporary.unlink(missing_ok=True)
        except OSError: pass


class RelayError(Exception):
    def __init__(self, message, status=409):
        super().__init__(message)
        self.status = status


def _key(value):
    if isinstance(value, bool) or not isinstance(value, (str, int)):
        raise RelayError('Invalid native request id', 400)
    if isinstance(value, str) and (not value or len(value) > 256):
        raise RelayError('Invalid native request id', 400)
    return (type(value).__name__, value)


def _json(value):
    return json.dumps(value, ensure_ascii=False, separators=(',', ':'), allow_nan=False).encode('utf-8')


def _form_schema(value, depth=0):
    """Native typed MCP schemas encode absent optional constraints as null."""
    if depth > 16:
        raise RelayError('Form schema exceeds the supported depth', 400)
    if isinstance(value, list):
        return [_form_schema(entry, depth + 1) for entry in value]
    if isinstance(value, dict):
        optional = {'required', 'minLength', 'maxLength', 'minimum', 'maximum', 'minItems', 'maxItems'}
        return {key: _form_schema(entry, depth + 1) for key, entry in value.items()
                if entry is not None or key not in optional}
    return value


def extended_forms_available():
    try:
        from form_schema import validation_runtime_available
        return validation_runtime_available()
    except ImportError:
        return False


def validate_response(request, answer):
    """Allow a small typed protocol subset, without broadening native grants."""
    if not isinstance(answer, dict):
        raise RelayError('A typed response is required', 400)
    method, params = request['method'], request['params']
    if method in {'item/commandExecution/requestApproval', 'item/fileChange/requestApproval'}:
        if set(answer) != {'decision'}:
            raise RelayError('Unsupported approval decision', 400)
        validate_approval_decision(params, answer['decision'], method == 'item/fileChange/requestApproval')
        if method == 'item/fileChange/requestApproval' and answer['decision'] in ('accept', 'acceptForSession') and not request.get('item', {}).get('changes'):
            raise RelayError('File changes are unavailable for review')
    elif method == 'item/tool/requestUserInput':
        questions, answers = params.get('questions'), answer.get('answers')
        if (set(answer) != {'answers'} or not isinstance(questions, list) or not questions
                or not isinstance(answers, dict) or (answers and set(answers) != {q['id'] for q in questions})):
            raise RelayError('Answer every exact question id', 400)
        for value in answers.values():
            if not isinstance(value, dict) or set(value) != {'answers'} or not isinstance(value['answers'], list) or not 1 <= len(value['answers']) <= 16:
                raise RelayError('Invalid question answer', 400)
            for entry in value['answers']:
                text(entry, 16000)
    elif method == 'item/permissions/requestApproval':
        validate_permission_response(params, answer)
    elif method == 'mcpServer/elicitation/request':
        if params.get('mode', 'form') not in {'form', 'openai/form', 'openaiForm', 'url'}:
            raise RelayError('Unsupported elicitation mode', 400)
        action = answer.get('action')
        if action not in {'accept', 'decline', 'cancel'}:
            raise RelayError('Invalid elicitation action', 400)
        if params.get('mode') == 'url':
            # URL acceptance acknowledges the user's consent to an external
            # browser interaction. It never claims provider authentication.
            validate_url_elicitation(params)
            if set(answer) != {'action'}:
                raise RelayError('URL elicitation responses contain only an action', 400)
            return copy.deepcopy(answer)
        if action == 'accept':
            # URL acknowledgements were handled above. Validate form content
            # against its exact declared typed or extended schema here.
            if set(answer) - {'action', 'content', '_meta'} or 'content' not in answer:
                raise RelayError('This elicitation requires Desktop', 400)
            try:
                elicitation_metadata(params, answer)
                validate_form(_form_schema(params.get('requestedSchema')), answer.get('content'),
                              extended=params.get('mode') in {'openai/form', 'openaiForm'})
            except (TypeError, KeyError, ValueError, RecursionError):
                raise RelayError('Form schema requires Desktop', 400) from None
        elif set(answer) != {'action'}:
            raise RelayError('Unexpected elicitation response fields', 400)
    else:
        raise RelayError('Request requires Desktop')
    return copy.deepcopy(answer)


def validate_url_elicitation(params):
    if (params.get('mode') != 'url'
            or any(key in params for key in ('attestation', 'verificationId', 'challenge'))
            or not isinstance(params.get('serverName'), str) or not params['serverName']
            or not isinstance(params.get('elicitationId'), str) or not params['elicitationId']
            or not isinstance(params.get('message'), str)):
        raise RelayError('This request is not a generic URL elicitation', 400)
    try: validate_external_url(params.get('url'))
    except ValueError:
        raise RelayError('Unsafe or unsupported elicitation URL', 400) from None


class Relay:
    """One child's transport; mirrored requests live only in bounded RAM."""
    def __init__(self, write_child, epoch=None, *, worker_events=False, recovery_plan=None,
                 recovery_plan_sha256=None, write_desktop=None, native_chat_controls=False,
                 native_chat_controls_unavailable=None, worker_provider_reader=None):
        self.write_child = write_child
        self.epoch = epoch or str(uuid.uuid4())
        self.lock = threading.RLock()
        self.pending = {}
        self.items = OrderedDict()
        self.external_answers = set()
        self.resolved_answers = set()
        self.alive = True
        self.internal_calls = {}
        self._desktop_target_requests = {}
        self._maintenance_tracking_unavailable = False
        self.question_answers = set()
        self.message_operations = {}
        self.interrupt_operations = {}
        self.suppressing_private_frame = False
        self.worker_event_relay = None
        self.context_recovery = None
        self.context_recovery_unavailable = None
        self._maintenance_target = None
        self._maintenance_thread = None
        self._write_desktop = write_desktop
        self.chat_controls = None
        self.commands_verified = native_chat_controls is True
        self.chat_controls_unavailable = native_chat_controls_unavailable
        if native_chat_controls is True:
            try:
                from native_thread_controls import NativeThreadControls
                self.chat_controls = NativeThreadControls(self, RelayError)
            except ImportError:
                self.chat_controls_unavailable = 'optional_module_unavailable'
        if worker_events is True:
            from worker_relay import WorkerRelay
            self.worker_event_relay = WorkerRelay(self, RelayError, provider_reader=worker_provider_reader)
        self.configure_context_recovery(recovery_plan, recovery_plan_sha256)

    def configure_context_recovery(self, recovery_plan, recovery_plan_sha256):
        if recovery_plan is not None:
            try:
                from native_context_recovery import NativeContextRecovery
                self.context_recovery = NativeContextRecovery(
                    self, RelayError, plan_path=recovery_plan, plan_sha256=recovery_plan_sha256)
            except (ImportError, OSError, ValueError, KeyError, TypeError, sqlite3.Error, RelayError):
                # Optional maintenance never prevents the original native startup.
                self.context_recovery_unavailable = 'reviewed_recovery_plan_unavailable'

    def chat_controls_request(self, path, body):
        method = CHAT_CONTROL_PATHS.get(path)
        if method is None or self.chat_controls is None:
            raise RelayError('Native chat controls are unavailable on this owner', 404)
        if not isinstance(body, dict) or len(_json(body)) > CHAT_CONTROL_REQUEST_LIMIT:
            raise RelayError('Invalid or oversized native chat-control request', 400)
        if method in {'read', 'models', 'commands'} and set(body) != {'epoch', 'thread_id'}:
            raise RelayError('Invalid native chat-control query fields', 400)
        result = getattr(self.chat_controls, method)(body)
        if len(_json(result)) > CHAT_CONTROL_RESPONSE_LIMIT:
            raise RelayError('Native chat-control result exceeds its safe limit', 504)
        return result

    @contextmanager
    def maintenance_lock(self, thread_id):
        """Reserve one reviewed target; other threads keep their native transport."""
        with self.lock:
            if self._maintenance_target is not None:
                raise RelayError('Another native context maintenance operation is active', 409)
            if self._maintenance_tracking_unavailable:
                raise RelayError('Native request tracking is incomplete for maintenance', 409)
            if any(item.get('thread_id') == thread_id for item in self.pending.values()):
                raise RelayError('Target has a pending native request', 409)
            if (any(item.get('target') == thread_id and not item.get('finished')
                    for item in self.internal_calls.values())
                    or thread_id in self._desktop_target_requests.values()):
                raise RelayError('Target still has an admitted native operation', 409)
            self._maintenance_target = thread_id
            self._maintenance_thread = threading.get_ident()
        try:
            yield
        finally:
            with self.lock:
                self._maintenance_target = None
                self._maintenance_thread = None

    def _target_maintenance_blocks(self, method, params):
        if (not isinstance(params, dict)
                or method in {'thread/read', 'thread/items/list', 'thread/turns/list'}
                or self._maintenance_thread == threading.get_ident()):
            return False
        target = params.get('threadId')
        return ((self._maintenance_target is not None and target == self._maintenance_target)
                or self.context_recovery is not None and self.context_recovery.target_is_blocked(target))

    def maintenance_transport_valid(self):
        with self.lock:
            return not self._maintenance_tracking_unavailable

    def unparsed_desktop_frame(self):
        # Preserve native bytes, but never infer exclusive target admission from
        # a frame whose routing metadata was not parsed completely.
        with self.lock:
            self._maintenance_tracking_unavailable = True

    def suppress_internal_chunk(self, raw, parse):
        """Suppress even oversized private replies without buffering their body."""
        if self.suppressing_private_frame:
            self.suppressing_private_frame = not raw.endswith(b'\n')
            return True
        if parse:
            return False
        # The native JSON-RPC response serializer emits id before result. Only
        # exact IDs generated by this owner may be suppressed.
        match = re.match(rb'\s*\{\s*(?:"jsonrpc"\s*:\s*"2\.0"\s*,\s*)?"id"\s*:\s*"([^"\\]+)"', raw[:512])
        if match:
            rpc_id = match[1].decode('ascii', errors='replace')
            with self.lock:
                waiter = self.internal_calls.get(rpc_id)
                if waiter is not None:
                    if not waiter.get('expired'):
                        waiter['value'] = {'error': {'message': 'Native reply exceeds the safe size limit'},
                                           '_cockdex_local_uncertain': True}
                        waiter['event'].set()
                    self.suppressing_private_frame = not raw.endswith(b'\n')
                    return True
        return False

    def call_owner(self, method, params, timeout=2):
        """Private correlation only; engine replies never leak to Desktop IDs."""
        rpc_id = 'cockdex-native-' + str(uuid.uuid4())
        waiter = {'event': threading.Event()}
        with self.lock:
            if self._target_maintenance_blocks(method, params):
                error = RelayError('Target is undergoing native context maintenance', 409)
                error.no_dispatch = True
                error.delivery_rejected = True
                raise error
            if (not self.alive or len(self.internal_calls) >= 4096
                    or sum(not call.get('expired') for call in self.internal_calls.values()) >= 8):
                raise RelayError('Native owner is unavailable', 503)
            self.internal_calls[rpc_id] = waiter
            if (isinstance(params, dict) and isinstance(params.get('threadId'), str)
                    and method not in {'thread/read', 'thread/items/list', 'thread/turns/list'}):
                waiter['target'] = params['threadId']
        try:
            try:
                self.write_child(_json({'jsonrpc': '2.0', 'id': rpc_id, 'method': method, 'params': params}) + b'\n')
            except (OSError, ValueError):
                raise RelayError('Native transport closed during write; operation outcome is uncertain', 504) from None
            if not waiter['event'].wait(timeout):
                raise RelayError('Native owner has not confirmed the operation', 504)
            value = waiter['value']
            if value.get('_cockdex_transport_closed') is True:
                raise RelayError('Native transport closed before confirmation; operation outcome is uncertain', 504)
            if 'error' in value:
                if value.get('_cockdex_local_uncertain') is True:
                    raise RelayError('Native reply exceeds the safe size limit; operation outcome is uncertain', 504)
                error = RelayError('Native owner rejected the operation: ' + str(value['error'].get('message', 'unknown error')), 409)
                error.native_rejected = True
                raise error
            return value.get('result', {})
        finally:
            # Keep a bounded tombstone for late replies so native request IDs
            # never receive an unrelated result after an HTTP timeout.
            with self.lock:
                waiter['expired'] = True
                waiter.pop('value', None)

    def transport_closed(self):
        """Desktop input EOF makes a surviving orphan ineligible for new work."""
        with self.lock:
            self.alive = False
            for waiter in self.internal_calls.values():
                if not waiter.get('expired') and not waiter['event'].is_set():
                    waiter['value'] = {'_cockdex_transport_closed': True}
                    waiter['event'].set()

    def send_message(self, body):
        """Submit authenticated human input on this Desktop owner's connection.

        No carrier conversation, delegation envelope or thread configuration
        override is used. Record before dispatch; uncertain writes never retry.
        """
        if not isinstance(body, dict) or body.get('epoch') != self.epoch:
            raise RelayError('Native owner has changed')
        try:
            thread_id, operation = identifier(body.get('thread_id')), identifier(body.get('operation_id'))
            images = _input_images(body.get('images'))
            value = body.get('text', '')
            resume_goal = body.get('resume_goal', False)
            if type(resume_goal) is not bool:
                raise ControlError('Cờ khôi phục goal không hợp lệ.')
            if value != '' or not images:
                value = text(value)
        except ControlError as error:
            raise RelayError(str(error), error.status) from None
        fingerprint = hashlib.sha256(_json([thread_id, value, images, resume_goal])).hexdigest()
        with self.lock:
            previous = self.message_operations.get(operation)
            if previous:
                if previous['fingerprint'] != fingerprint:
                    raise RelayError('Message operation already names different input')
                if 'result' in previous:
                    return copy.deepcopy(previous['result'])
                raise RelayError('Message already submitted; inspect the original thread')
            if len(self.message_operations) >= 4096:
                raise RelayError('Message operation limit reached; use Desktop')
            self.message_operations[operation] = {'fingerprint': fingerprint}
        dispatched = False
        try:
            metadata = self.call_owner('thread/read', {'threadId': thread_id, 'includeTurns': False}).get('thread', {})
            if metadata.get('id') != thread_id:
                raise RelayError('Original Desktop thread identity mismatch')
            # A provider failure leaves an otherwise recoverable thread in
            # systemError/error/failed. Rehydrate it through the native
            # thread/resume route before retrying; treating that state as a
            # permanent rejection strands error-stopped goals forever.
            if metadata.get('status', {}).get('type') in {'notLoaded', 'systemError', 'error', 'failed'}:
                metadata = self.call_owner('thread/resume', {'threadId': thread_id, 'excludeTurns': True}).get('thread', {})
            status = metadata.get('status', {}).get('type')
            if metadata.get('id') != thread_id or status not in ('idle', 'active'):
                raise RelayError('Original Desktop thread is not ready')
            if resume_goal:
                goal_result = self.call_owner('thread/goal/get', {'threadId': thread_id})
                goal = goal_result.get('goal') if isinstance(goal_result, dict) else None
                if not isinstance(goal, dict) or goal.get('threadId') != thread_id:
                    raise RelayError('Native goal không còn thuộc chat đang khôi phục', 409)
                goal_status = goal.get('status')
                if goal_status == 'paused':
                    raise RelayError('Goal đã được người dùng tạm dừng; không tự tiếp tục', 409)
                if goal_status not in ('active', 'complete'):
                    # Keep the original objective/budget. Only clear an error-
                    # stopped state back to active; this is the native goal
                    # mutation, never a synthetic prompt or history rewrite.
                    self.call_owner('thread/goal/set', {
                        'threadId': thread_id, 'status': 'active', 'origin': 'automatic'})
            parts = ([{'type': 'text', 'text': value, 'text_elements': []}] if value else [])
            parts.extend({'type': 'image', 'url': image} for image in images)
            params = {'threadId': thread_id, 'input': parts, 'clientUserMessageId': operation}
            method = 'turn/start'
            if status == 'active':
                turns = self.call_owner('thread/turns/list', {'threadId': thread_id, 'limit': 1, 'sortDirection': 'desc'}).get('data', [])
                if not turns or turns[0].get('status') != 'inProgress' or not turns[0].get('id'):
                    raise RelayError('Active turn changed; refresh before sending')
                params['expectedTurnId'] = turns[0]['id']
                method = 'turn/steer'
            # The input array has no count cap. Check the entire native frame,
            # including per-item wrappers and steer identity, before submission.
            # call_owner uses this fixed-width UUID request-id shape.
            frame = {'jsonrpc': '2.0', 'id': 'cockdex-native-' + '0' * 36,
                     'method': method, 'params': params}
            if len(_json(frame)) + 1 > MAX_FRAME:
                raise RelayError('Combined input exceeds the native transport byte limit; no user input was submitted', 413)
            dispatched = True
            native = self.call_owner(method, params, timeout=6)
            result = {'accepted': True, 'epoch': self.epoch, 'thread_id': thread_id,
                      'operation_id': operation, 'transport': 'desktop-native', 'native_method': method,
                      'turn_id': native.get('turnId') or native.get('turn', {}).get('id')}
            with self.lock:
                self.message_operations[operation]['result'] = result
            return result
        except RelayError as error:
            if getattr(error, 'native_rejected', False) or getattr(error, 'no_dispatch', False):
                dispatched = False
            if dispatched:
                raise RelayError('Native message delivery uncertain; inspect the original thread before sending again', 504) from error
            raise
        finally:
            if not dispatched:
                with self.lock:
                    self.message_operations.pop(operation, None)

    def interrupt(self, body):
        """Interrupt only the exact active native turn, without resuming a thread."""
        if not isinstance(body, dict) or body.get('epoch') != self.epoch:
            raise RelayError('Native owner has changed')
        try:
            thread_id, operation = identifier(body.get('thread_id')), identifier(body.get('operation_id'))
        except ControlError as error:
            raise RelayError(str(error), error.status) from None
        fingerprint = hashlib.sha256(_json([self.epoch, thread_id])).hexdigest()
        with self.lock:
            previous = self.interrupt_operations.get(operation)
            if previous:
                if previous['fingerprint'] != fingerprint:
                    raise RelayError('Interrupt operation already names another thread')
                if 'result' in previous:
                    return copy.deepcopy(previous['result'])
                raise RelayError('Interrupt already attempted; inspect the original turn before trying again',
                                 504 if previous.get('uncertain') else 409)
            if len(self.interrupt_operations) >= 4096:
                raise RelayError('Interrupt operation limit reached; use Desktop')
            self.interrupt_operations[operation] = {'fingerprint': fingerprint}
        dispatched = False
        try:
            metadata = self.call_owner('thread/read', {'threadId': thread_id, 'includeTurns': False}).get('thread', {})
            if metadata.get('id') != thread_id or metadata.get('status', {}).get('type') != 'active':
                raise RelayError('Original Desktop thread has no active turn')
            turns = self.call_owner('thread/turns/list', {'threadId': thread_id, 'limit': 1, 'sortDirection': 'desc'}).get('data', [])
            if (not isinstance(turns, list) or not turns or not isinstance(turns[0], dict)
                    or turns[0].get('status') != 'inProgress' or not isinstance(turns[0].get('id'), str)
                    or not turns[0]['id']):
                raise RelayError('Active turn changed; refresh before stopping')
            turn_id = turns[0]['id']
            dispatched = True
            self.call_owner('turn/interrupt', {'threadId': thread_id, 'turnId': turn_id}, timeout=6)
            result = {'accepted': True, 'epoch': self.epoch, 'thread_id': thread_id,
                      'operation_id': operation, 'transport': 'desktop-native',
                      'native_method': 'turn/interrupt', 'turn_id': turn_id}
            with self.lock:
                self.interrupt_operations[operation]['result'] = result
            return result
        except RelayError as error:
            if dispatched and not (getattr(error, 'native_rejected', False) or getattr(error, 'no_dispatch', False)):
                with self.lock:
                    self.interrupt_operations[operation]['uncertain'] = True
                raise RelayError('Native interrupt delivery uncertain; inspect the original turn before trying again', 504) from error
            with self.lock:
                self.interrupt_operations.pop(operation, None)
            raise

    def _verify_question_history(self, request, answer_ids):
        from desktop_async import native_question_item_id, validate_native_question
        from desktop_questions import question_replies
        item_id = native_question_item_id(request)
        cursor, seen = None, set()
        deadline = time.monotonic() + 8
        for _ in range(100):
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                break
            query = {'threadId': request['thread_id'], 'turnId': request['turn_id'],
                     'limit': 100, 'sortDirection': 'desc', 'deferOutput': {}}
            if cursor is not None:
                query['cursor'] = cursor
            try:
                page = self.call_owner('thread/items/list', query, timeout=min(2, remaining))
            except RelayError:
                raise RelayError('Native question verification incomplete; history page unavailable', 503) from None
            if time.monotonic() >= deadline or not isinstance(page.get('data'), list):
                break
            for entry in page['data']:
                if not isinstance(entry, dict):
                    raise RelayError('Native question verification incomplete; invalid history page', 503)
                item = entry.get('item', entry)
                if not isinstance(item, dict):
                    raise RelayError('Native question verification incomplete; invalid history item', 503)
                if item.get('type') in ('userMessage', 'steeringUserMessage'):
                    if item.get('type') == 'steeringUserMessage' and item.get('status') != 'accepted' and not item.get('steerAcknowledged'):
                        continue
                    parts = item.get('content', item.get('input', []))
                    value = '\n'.join(part.get('text', '') for part in parts if isinstance(part, dict)
                                      and part.get('type') in ('text', 'input_text') and isinstance(part.get('text'), str))
                    answered = {reply['questionItemId'] for reply in question_replies(value, include_identity=True) or []}
                    if answer_ids & answered:
                        raise ControlError('Câu hỏi đã được trả lời hoặc không còn trong phiên gốc', 409)
                if item.get('id') == item_id:
                    if not isinstance(item.get('questions'), list):
                        raise RelayError('Native question verification incomplete; original question metadata unavailable', 503)
                    validate_native_question(request, [entry], answer_ids)
                    return
            cursor = page.get('nextCursor')
            if not cursor:
                raise ControlError('Câu hỏi đã được trả lời hoặc không còn trong phiên gốc', 409)
            if not isinstance(cursor, str) or cursor in seen:
                raise RelayError('Native question verification incomplete; invalid history cursor', 503)
            seen.add(cursor)
        raise RelayError('Native question verification incomplete; history budget exhausted', 503)

    def respond_question(self, body):
        from desktop_async import question_json, reply_envelope, validate_native_question
        try:
            question_json(body)
        except ControlError as error:
            raise RelayError(str(error), error.status) from None
        if not isinstance(body, dict) or body.get('epoch') != self.epoch:
            raise RelayError('Native owner has changed')
        request = body.get('request')
        try:
            envelope = reply_envelope(request, body.get('response'))
        except ControlError as error:
            raise RelayError(str(error), error.status) from None
        except (AttributeError, KeyError, TypeError) as error:
            raise RelayError(str(error), 400) from None
        thread_id, turn_id = request['thread_id'], request.get('turn_id')
        answer_ids = set(body['response']['answers'])
        identities = {(thread_id, turn_id, key) for key in answer_ids}
        with self.lock:
            if identities & self.question_answers or len(self.question_answers) >= 4096:
                raise RelayError('Question already submitted; inspect the original thread')
            self.question_answers.update(identities)
        submitted = False
        try:
            # Native history is authoritative. Restrict the reply to an exact
            # original question, and reject stale/previously answered cards.
            metadata = self.call_owner('thread/read', {'threadId': thread_id, 'includeTurns': False}).get('thread', {})
            if metadata.get('id') == thread_id and metadata.get('status', {}).get('type') == 'notLoaded':
                metadata = self.call_owner('thread/resume', {'threadId': thread_id, 'excludeTurns': True}).get('thread', {})
            status = metadata.get('status', {}).get('type')
            if metadata.get('id') != thread_id or status not in ('idle', 'active'):
                raise RelayError('Original Desktop thread is not ready')
            self._verify_question_history(request, answer_ids)
            params = {'threadId': thread_id, 'input': [{'type': 'text', 'text': envelope, 'text_elements': []}]}
            method = 'turn/steer' if status == 'active' else 'turn/start'
            if method == 'turn/steer':
                params['expectedTurnId'] = turn_id
            submitted = True
            result = self.call_owner(method, params)
            return {'submitted': True, 'epoch': self.epoch, 'native_method': method,
                    'thread_id': thread_id, 'turn_id': result.get('turnId') or result.get('turn', {}).get('id')}
        except ControlError as error:
            raise RelayError(str(error), error.status) from None
        except RelayError as error:
            if getattr(error, 'native_rejected', False) or getattr(error, 'no_dispatch', False):
                submitted = False
            raise
        finally:
            if not submitted:
                with self.lock:
                    self.question_answers.difference_update(identities)

    def observe(self, value):
        if not isinstance(value, dict):
            return
        if self.context_recovery is not None and 'method' in value:
            self.context_recovery.observe_notifications(value)
        if (self.chat_controls is not None and 'id' not in value
                and value.get('method') in {'thread/tokenUsage/updated', 'thread/settings/updated',
                                          'thread/goal/updated', 'thread/goal/cleared', 'thread/compacted'}
                and isinstance(value.get('params'), dict)):
            self.chat_controls.observe(value['method'], value['params'])
        if 'id' in value and 'method' not in value:
            with self.lock:
                try:
                    self._desktop_target_requests.pop(_key(value['id']), None)
                except RelayError:
                    pass
                waiter = self.internal_calls.get(value['id']) if isinstance(value['id'], str) else None
                if waiter is not None:
                    waiter['finished'] = True
                    if not waiter.get('expired'):
                        waiter['value'] = value
                        waiter['event'].set()
                    return False
        method, params = value.get('method'), value.get('params', {})
        if not isinstance(params, dict):
            return
        with self.lock:
            if 'id' in value and isinstance(method, str):
                try:
                    native_key = _key(value['id'])
                    if native_key in self.resolved_answers:
                        # JSON-RPC ids may be reused after resolution. A newly
                        # observed native request begins a new lifecycle.
                        self.external_answers.discard(native_key)
                        self.resolved_answers.discard(native_key)
                except RelayError:
                    pass
            if method in {'item/started', 'item/completed'}:
                item = params.get('item', {})
                if isinstance(item, dict) and item.get('type') == 'fileChange' and len(_json(item)) <= 256 * 1024:
                    key = (params.get('threadId'), params.get('turnId'), item.get('id'))
                    self.items[key] = copy.deepcopy(item)
                    for request in self.pending.values():
                        if (request['thread_id'], request['turn_id'], request['params'].get('itemId')) == key:
                            request['item'] = self.items[key]
                    while len(self.items) > 16 or sum(len(_json(v)) for v in self.items.values()) > 1024 * 1024:
                        self.items.popitem(last=False)
            elif method in METHODS and 'id' in value:
                try:
                    key = _key(value['id'])
                except RelayError:
                    return
                thread_id, turn_id = params.get('threadId'), params.get('turnId')
                # MCP elicitation is identified by its native request id. The
                # engine's turn correlation may legitimately be absent/null;
                # preserve that value rather than inventing an active turn.
                valid_turn = (isinstance(turn_id, str) and bool(turn_id)
                              or method == 'mcpServer/elicitation/request' and turn_id is None)
                previous = self.pending.get(key)
                if previous:
                    if previous['method'] != method or previous['params'] != params:
                        # Conflicting reuse while unresolved is not safe to
                        # expose externally. Native protocol still passes.
                        self.pending.pop(key, None)
                    return
                if (not isinstance(thread_id, str) or not thread_id or not valid_turn or len(self.pending) >= 256
                        or len(_json(value)) > 256 * 1024 or key in self.external_answers
                        or sum(len(_json(v)) for v in self.pending.values()) > 768 * 1024):
                    return
                # Unknown/identity-based requests remain Desktop-only.
                if any(k in params for k in ('attestation', 'verificationId', 'challenge')):
                    return
                if method == 'mcpServer/elicitation/request' and params.get('mode', 'form') not in {'form', 'openai/form', 'openaiForm', 'url'}:
                    return
                if params.get('mode') == 'url':
                    try: validate_url_elicitation(params)
                    except RelayError: return
                self.pending[key] = {'epoch': self.epoch, 'request_id': value['id'],
                    'request_instance': str(uuid.uuid4()),
                    'thread_id': thread_id, 'turn_id': turn_id, 'method': method,
                    'supports_url_elicitation': True,
                    'supports_extended_forms': extended_forms_available(),
                    'supports_strict_auto_review': True,
                    'params': copy.deepcopy(params), 'state': 'pending',
                    'item': self.items.get((thread_id, turn_id, params.get('itemId')), {})}
            elif method == 'serverRequest/resolved':
                try:
                    key = _key(params.get('requestId'))
                    self.pending.pop(key, None)
                    if key in self.external_answers:
                        self.resolved_answers.add(key)
                except RelayError:
                    pass
            elif method in {'turn/completed', 'thread/closed', 'thread/archived'}:
                thread_id = params.get('threadId')
                turn = params.get('turn', {})
                turn_id = params.get('turnId') or (turn.get('id') if isinstance(turn, dict) else None)
                for key, request in self.pending.items():
                    if (request['thread_id'] == thread_id and (turn_id is None or request['turn_id'] == turn_id)
                            and key in self.external_answers):
                        self.resolved_answers.add(key)
                self.pending = {k: v for k, v in self.pending.items() if not
                    (v['thread_id'] == thread_id and (turn_id is None or v['turn_id'] == turn_id))}
                self.items = OrderedDict((k, v) for k, v in self.items.items() if k[0] != thread_id)

    def desktop_message(self, raw):
        """Reserve native responses under the state lock; never block IO on it."""
        try:
            value = json.loads(raw)
        except (ValueError, UnicodeError, RecursionError):
            value = None
            self.unparsed_desktop_frame()
        with self.lock:
            blocked = (isinstance(value, dict) and isinstance(value.get('method'), str)
                       and self._target_maintenance_blocks(value['method'], value.get('params')))
            if (not blocked and isinstance(value, dict) and 'id' not in value
                    and isinstance(value.get('method'), str) and isinstance(value.get('params'), dict)
                    and isinstance(value['params'].get('threadId'), str)
                    and value['method'] not in {'thread/read', 'thread/items/list', 'thread/turns/list'}):
                self._maintenance_tracking_unavailable = True
            if (not blocked and isinstance(value, dict) and 'id' in value
                    and isinstance(value.get('method'), str) and isinstance(value.get('params'), dict)
                    and isinstance(value['params'].get('threadId'), str)
                    and value['method'] not in {'thread/read', 'thread/items/list', 'thread/turns/list'}):
                try:
                    if len(self._desktop_target_requests) >= 4096:
                        self._maintenance_tracking_unavailable = True
                    else:
                        key = _key(value['id'])
                        if key in self._desktop_target_requests:
                            self._maintenance_tracking_unavailable = True
                        else:
                            self._desktop_target_requests[key] = value['params']['threadId']
                except RelayError:
                    self._maintenance_tracking_unavailable = True
        if blocked:
            if 'id' in value and self._write_desktop is not None:
                self._write_desktop(_json({'jsonrpc': '2.0', 'id': value['id'], 'error': {
                    'code': -32000, 'message': 'Target is undergoing native context maintenance'}}) + b'\n')
            return False
        with self.lock:
            if isinstance(value, dict) and 'id' in value and 'method' not in value:
                try:
                    key = _key(value['id'])
                except RelayError:
                    key = None
                if key in self.external_answers:
                    return False
                self.pending.pop(key, None)
        self.write_child(raw)
        return True

    def snapshot(self, thread_id=None):
        with self.lock:
            return {'epoch': self.epoch, 'alive': self.alive, 'async_questions': True,
                    'supports_lossless_async_questions': True,
                    'human_messages': True, 'image_input': True,
                    'native_interrupt': True,
                    'native_chat_controls': self.chat_controls is not None,
                    'native_chat_controls_protocol': 1 if self.chat_controls is not None else None,
                    'native_chat_commands': self.chat_controls is not None and self.commands_verified,
                    'native_chat_commands_protocol': 1 if self.chat_controls is not None and self.commands_verified else None,
                    **({'native_chat_controls_unavailable': self.chat_controls_unavailable}
                       if self.chat_controls_unavailable else {}),
                    'elicitation_persistence': True, 'extended_approvals': True,
                    'supports_titled_multi_select': True,
                    'supports_url_elicitation': True,
                    'supports_extended_forms': extended_forms_available(),
                    'supports_strict_auto_review': True,
                    **(self.worker_event_relay.capabilities() if self.worker_event_relay else {}),
                    'pending': [copy.deepcopy(v) for v in self.pending.values()
                                if thread_id is None or v['thread_id'] == thread_id]}

    def respond(self, body):
        if not isinstance(body, dict):
            raise RelayError('Invalid response', 400)
        with self.lock:
            key = _key(body.get('request_id'))
            request = self.pending.get(key)
            if not self.alive or not request or request['state'] != 'pending':
                raise RelayError('Request resolved or unavailable')
            if any(body.get(field) != request[field] for field in ('epoch', 'thread_id', 'turn_id', 'request_instance')):
                raise RelayError('Wrong engine, thread or turn')
            if len(self.external_answers) >= 4096:
                raise RelayError('Relay response limit reached; use Desktop')
            try:
                answer = validate_response(request, body.get('response'))
            except ControlError as error:
                raise RelayError(str(error), error.status) from None
            # Record before writing. Uncertain writes must never be retried.
            self.external_answers.add(key)
            request['state'] = 'sending'
            payload = _json({'jsonrpc': '2.0', 'id': request['request_id'], 'result': answer}) + b'\n'
        # The core may emit output before reading the remaining stdin bytes.
        # Output observation must stay runnable while a full pipe blocks here.
        try:
            self.write_child(payload)
        except (OSError, ValueError):
            with self.lock:
                request['state'] = 'uncertain'
            raise RelayError('Delivery uncertain; inspect Desktop before continuing', 504) from None
        return {'submitted': True, 'request_id': request['request_id'], 'epoch': self.epoch,
                'request_instance': request['request_instance']}


def write_all(stream, raw):
    """Raw pipe writes may be short; preserve every original protocol byte."""
    remaining = memoryview(raw)
    try:
        while remaining:
            written = stream.write(remaining)
            if not isinstance(written, int) or written <= 0 or written > len(remaining):
                raise OSError('Native protocol write made no progress')
            remaining = remaining[written:]
        stream.flush()
    except ValueError:
        # Python closed FileIO raises ValueError, not BrokenPipeError. Preserve
        # transport uncertainty; this is never a malformed HTTP JSON body.
        raise OSError('Native protocol stream is closed') from None


def pump(source, consume, frame_lock=None):
    """Forward oversized lines too; only the bounded copies are parsed."""
    partial = bytearray()
    overflow = False
    locked = False
    try:
        while True:
            chunk = source.read1(65536) if hasattr(source, 'read1') else source.read(65536)
            if not chunk:
                if partial:
                    consume(bytes(partial), not overflow)
                return
            for fragment in chunk.splitlines(keepends=True):
                if frame_lock is not None and not locked:
                    frame_lock.acquire()
                    locked = True
                partial.extend(fragment)
                end = fragment.endswith(b'\n')
                if len(partial) > MAX_FRAME:
                    consume(bytes(partial), False)
                    partial.clear()
                    overflow = True
                elif end:
                    consume(bytes(partial), not overflow)
                    partial.clear()
                if end:
                    overflow = False
                    if locked:
                        frame_lock.release()
                        locked = False
    finally:
        if locked:
            frame_lock.release()


class RelayHTTP(ThreadingHTTPServer):
    daemon_threads = True
    request_queue_size = 8
    def __init__(self, relay, token):
        self.relay, self.token = relay, token
        super().__init__(('127.0.0.1', 0), RelayHandler)
        self.origin = 'http://127.0.0.1:' + str(self.server_address[1])
        self.slots = threading.BoundedSemaphore(8)

    def get_request(self):
        connection, address = super().get_request()
        connection.settimeout(3)
        return connection, address

    def process_request(self, request, address):
        if not self.slots.acquire(blocking=False):
            self.shutdown_request(request)
            return
        try:
            super().process_request(request, address)
        except Exception:
            self.slots.release()
            raise

    def process_request_thread(self, request, address):
        try:
            super().process_request_thread(request, address)
        finally:
            self.slots.release()


class RelayHandler(BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.0'
    def log_message(self, *args):
        pass

    def _reply(self, status, value):
        data = _json(value)
        self.send_response(status)
        self.send_header('Content-Type', 'application/json')
        self.send_header('Content-Length', str(len(data)))
        self.send_header('Cache-Control', 'no-store')
        self.end_headers()
        self.wfile.write(data)

    def _authorize(self):
        origin = self.server.origin
        if (self.headers.get('Host') != origin.removeprefix('http://')
                or self.headers.get('Origin') not in (None, origin)
                or self.headers.get('Sec-Fetch-Site') not in (None, 'same-origin', 'none')
                or not secrets.compare_digest(self.headers.get('Authorization', ''), 'Bearer ' + self.server.token)):
            raise RelayError('Unauthorized relay request', 403)
        if self.command == 'POST' and self.headers.get('X-Relay-CSRF') != self.server.token:
            raise RelayError('Missing relay CSRF proof', 403)

    def do_GET(self):
        try:
            self._authorize()
            if self.path == '/v1/status':
                snapshot = self.server.relay.snapshot()
                value = {'epoch': snapshot['epoch'], 'alive': snapshot['alive'],
                         'thread_ids': list({v['thread_id'] for v in snapshot['pending']}),
                         'transport': 'desktop-relay'}
                value['async_questions'] = True
                value['supports_lossless_async_questions'] = snapshot.get('supports_lossless_async_questions') is True
                value['human_messages'] = True
                value['image_input'] = True
                value['native_interrupt'] = True
                value['native_chat_controls'] = snapshot.get('native_chat_controls') is True
                value['native_chat_controls_protocol'] = snapshot.get('native_chat_controls_protocol')
                value['native_chat_commands'] = snapshot.get('native_chat_commands') is True
                value['native_chat_commands_protocol'] = snapshot.get('native_chat_commands_protocol')
                if snapshot.get('native_chat_controls_unavailable'):
                    value['native_chat_controls_unavailable'] = snapshot['native_chat_controls_unavailable']
                value['elicitation_persistence'] = True
                value['supports_titled_multi_select'] = True
                value['supports_url_elicitation'] = True
                value['supports_extended_forms'] = extended_forms_available()
                value['supports_strict_auto_review'] = True
                value['native_context_recovery'] = self.server.relay.context_recovery is not None
                if self.server.relay.context_recovery_unavailable:
                    value['native_context_recovery_unavailable'] = self.server.relay.context_recovery_unavailable
                if self.server.relay.worker_event_relay:
                    value.update(self.server.relay.worker_event_relay.capabilities())
            elif self.path == '/v1/pending':
                value = self.server.relay.snapshot()
            else:
                raise RelayError('Unknown endpoint', 404)
            self._reply(200, value)
        except RelayError as error:
            self._reply(error.status, {'error': str(error)})

    def do_POST(self):
        worker_path = self.path in {'/v1/worker/event', '/v1/worker/target', '/v1/worker/history'}
        recovery_path = self.path == '/v1/context-recovery'
        chat_controls_path = self.path in CHAT_CONTROL_PATHS
        worker_called = False
        handler_entered = False
        try:
            self._authorize()
            if (self.path not in {'/v1/respond', '/v1/question/respond', '/v1/message', '/v1/interrupt'}
                    and not (worker_path and self.server.relay.worker_event_relay)
                    and not (chat_controls_path and self.server.relay.chat_controls is not None)
                    and not (recovery_path and self.server.relay.context_recovery is not None)):
                raise RelayError('Unknown endpoint', 404)
            if self.headers.get('Transfer-Encoding') or self.headers.get('Content-Type') != 'application/json':
                raise RelayError('JSON with explicit length required', 400)
            length = int(self.headers.get('Content-Length', '0'))
            if not 0 < length <= (CHAT_CONTROL_REQUEST_LIMIT if chat_controls_path else MAX_FRAME - 4096 if self.path == '/v1/message' else 256 * 1024):
                raise RelayError('Response too large', 413)
            value = json.loads(self.rfile.read(length))
            if chat_controls_path:
                handler = lambda body: self.server.relay.chat_controls_request(self.path, body)
            elif recovery_path:
                handler = self.server.relay.context_recovery.handle
            elif worker_path:
                worker_called = True
                worker = self.server.relay.worker_event_relay
                handler = worker.submit if self.path == '/v1/worker/event' else worker.history if self.path == '/v1/worker/history' else worker.validate_target
            else:
                handler = self.server.relay.send_message if self.path == '/v1/message' else self.server.relay.interrupt if self.path == '/v1/interrupt' else self.server.relay.respond_question if self.path == '/v1/question/respond' else self.server.relay.respond
            handler_entered = True
            result = handler(value)
            self._reply(200, result)
        except RelayError as error:
            flags = {key: True for key in ('no_dispatch', 'native_rejected', 'delivery_rejected') if getattr(error, key, False) is True} if worker_path else {}
            if worker_path and not worker_called:
                flags.update(no_dispatch=True, delivery_rejected=True)
            self._reply(error.status, {'error': str(error), **flags})
        except (ValueError, UnicodeError, RecursionError):
            if handler_entered:
                self._reply(504, {'error': 'Operation outcome is uncertain; inspect the original thread before retrying'})
            else:
                self._reply(400, {'error': 'Invalid JSON or length', **({'no_dispatch': True, 'delivery_rejected': True} if worker_path and not worker_called else {})})
        except OSError:
            self._reply(504 if handler_entered else 503, {'error':
                'Operation outcome is uncertain; inspect the original thread before retrying' if handler_entered
                else 'Relay request transport unavailable'})


class RelayAdapter:
    """Backend-only gateway; its own metadata/key must never reach the browser."""
    def __init__(self, registry=None):
        self.configured_plan = None if registry else integration_data() / 'desktop-relay' / 'review.json'
        self.registry = Path(registry) if registry else integration_data() / 'desktop-relay' / 'active.json'
        self.previous_registry = None if registry else app_data() / 'desktop-relay' / 'active.json'
        # An already-running pre-upgrade Desktop retains its own registry until
        # it exits. This is read-only compatibility, never a new legacy writer.
        self.legacy_registry = None if registry else Path(os.environ.get('LOCALAPPDATA', Path.home())) / 'CodexCockpit' / 'desktop-relay' / 'active.json'

    def _call(self, path, body=None):
        from urllib.parse import urlsplit
        question_body = None
        if path == '/v1/question/respond' and body is not None:
            from desktop_async import question_json
            try:
                question_body = question_json(body)
            except ControlError as error:
                raise RelayError(str(error), error.status) from None
        submitted = False
        try:
            registry = self.registry
            if not registry.exists() and self.previous_registry and self.previous_registry.exists():
                registry = self.previous_registry
            if not registry.exists() and self.legacy_registry and self.legacy_registry.exists():
                registry = self.legacy_registry
            if registry.is_symlink() or registry.stat().st_size > 8192:
                raise RelayError('Invalid relay registry')
            saved = json.loads(registry.read_text(encoding='utf-8'))
            url, token = urlsplit(saved['url']), saved['token']
            if (saved.get('schemaVersion') != 1 or url.scheme != 'http' or url.hostname != '127.0.0.1'
                    or not url.port or url.path or url.query or url.fragment or url.username
                    or not isinstance(token, str) or len(token) != 64):
                raise RelayError('Invalid relay registry')
            connection = http.client.HTTPConnection('127.0.0.1', url.port, timeout=15 if path in CHAT_CONTROL_PATHS or path in {'/v1/message', '/v1/interrupt', '/v1/worker/event', '/v1/worker/target', '/v1/worker/history', '/v1/question/respond'} else 3)
            headers = {'Authorization': 'Bearer ' + token, 'X-Relay-CSRF': token,
                       'Content-Type': 'application/json'}
            try:
                submitted = body is not None
                connection.request('POST' if body is not None else 'GET', path,
                                   question_body if question_body is not None else _json(body) if body is not None else None, headers)
                response = connection.getresponse()
                data = response.read(2 * 1024 * 1024 + 1)
                if len(data) > 2 * 1024 * 1024:
                    raise RelayError('Relay response too large')
                value = json.loads(data)
                if response.status != 200:
                    error = RelayError(value.get('error', 'Relay request failed'), response.status)
                    if path in {'/v1/worker/event', '/v1/worker/target', '/v1/worker/history'}:
                        for key in ('no_dispatch', 'native_rejected', 'delivery_rejected'):
                            if value.get(key) is True:
                                setattr(error, key, True)
                    raise error
                if value.get('epoch') != saved['epoch']:
                    raise RelayError('Relay engine has changed')
                return value
            finally:
                connection.close()
        except RelayError:
            raise
        except (OSError, ValueError, KeyError, TypeError, http.client.HTTPException):
            if submitted:
                raise RelayError('Desktop operation delivery uncertain; inspect the original thread before retrying', 504) from None
            raise RelayError('Desktop relay is not active') from None

    def capabilities(self, thread_id):
        try:
            value = self._call('/v1/status')
            return {'thread_id': thread_id, 'can_respond': bool(value.get('alive')) and thread_id in value.get('thread_ids', []),
                    'transport': 'desktop-relay', 'epoch': value['epoch']}
        except RelayError as error:
            return {'thread_id': thread_id, 'can_respond': False, 'transport': 'desktop-relay', 'reason': str(error)}

    def pending(self, thread_id=None):
        value = self._call('/v1/pending')
        if thread_id is not None:
            value['pending'] = [v for v in value['pending'] if v['thread_id'] == thread_id]
        return value

    def respond(self, body):
        return self._call('/v1/respond', body)

    def features(self):
        return self._call('/v1/status')

    def readiness(self):
        """Public, credential-free reason a configured native integration is offline."""
        if self.configured_plan is None or not self.configured_plan.is_file():
            return None
        try:
            status_path = self.configured_plan.parent / 'runtime-status.json'
            if status_path.stat().st_size <= 8192:
                status = json.loads(status_path.read_text(encoding='utf-8'))
                # Registry ownership wins over a stale singleton status left by
                # older probes/helpers. Never project another process's failure.
                for registry in (self.registry, self.previous_registry, self.legacy_registry):
                    if registry is None or not registry.exists():
                        continue
                    if registry.is_symlink() or registry.stat().st_size > 8192:
                        status = {}
                        break
                    owner = json.loads(registry.read_text(encoding='utf-8'))
                    if (isinstance(owner, dict) and owner.get('schemaVersion') == 1
                            and process_alive(owner.get('pid')) and not _runtime_matches_owner(status, owner)):
                        status = {}
                    break
                if status.get('state') == 'incompatible' and process_alive(status.get('pid')):
                    return {'code': 'desktop_protocol_incompatible',
                            'reason': 'Bản Codex mới chưa qua kiểm tra tương thích giao thức. Hội thoại gốc vẫn hoạt động; Cockdex chưa thể gửi hoặc trả lời từ xa.'}
        except (OSError, ValueError, TypeError, AttributeError):
            pass
        try:
            load_plan(self.configured_plan)
        except (RelayError, OSError, ValueError, KeyError, TypeError):
            return {'code': 'desktop_engine_review_required',
                    'reason': 'Codex đã cập nhật hoặc cấu hình Relay không còn hợp lệ. Cần kiểm tra engine mới trước khi bật lại kết nối.'}
        return {'code': 'desktop_reload_required',
                'reason': 'Relay đã cấu hình nhưng chưa kết nối với Codex đang chạy. Cần khởi động lại Codex để nhận bản Relay đã cài.'}

    def respond_question(self, request, response):
        from desktop_async import legacy_question_compatible, reply_envelope
        try:
            reply_envelope(request, response)
        except ControlError as error:
            raise RelayError(str(error), error.status) from None
        features = self.features()
        if not features.get('async_questions'):
            raise RelayError('Desktop must reopen to load native question support')
        if (features.get('supports_lossless_async_questions') is not True
                and not legacy_question_compatible(request, response)):
            raise RelayError('Relay đang chạy chưa hỗ trợ đầy đủ câu hỏi này; cần nạp bản Relay mới', 409)
        return self._call('/v1/question/respond', {'epoch': features['epoch'], 'request': request, 'response': response})

    def send_message(self, thread_id, value, operation_id, images=None, resume_goal=False):
        features = self.features()
        if not features.get('alive') or not features.get('human_messages'):
            raise RelayError('Desktop must reopen to load human message support')
        return self._call('/v1/message', {'epoch': features['epoch'], 'thread_id': thread_id,
                                       'operation_id': operation_id, 'text': value, 'images': images or [],
                                       'resume_goal': bool(resume_goal)})

    def interrupt(self, thread_id, operation_id, epoch=None):
        features = self.features()
        if not features.get('alive') or features.get('native_interrupt') is not True:
            raise RelayError('Desktop must reopen to load native interrupt support')
        if epoch is not None and features.get('epoch') != epoch:
            raise RelayError('Native owner has changed')
        return self._call('/v1/interrupt', {'epoch': features['epoch'], 'thread_id': thread_id,
                                         'operation_id': operation_id})

    def _chat_controls(self, path, body):
        body = copy.deepcopy(body)
        features = self.features()
        if (not features.get('alive') or features.get('native_chat_controls') is not True
                or features.get('native_chat_controls_protocol') != 1):
            raise RelayError('Desktop owner has not loaded native chat controls', 409)
        if not isinstance(body, dict) or body.get('epoch') != features.get('epoch'):
            raise RelayError('Native chat-control owner has changed', 409)
        if (path.endswith(('/commands', '/query')) or body.get('action') not in {None, 'compact', 'configure', 'goal_set', 'goal_clear'}):
            if features.get('native_chat_commands') is not True or features.get('native_chat_commands_protocol') != 1:
                raise RelayError('Desktop owner has not loaded verified command registry support', 409)
        return self._call(path, body)

    def chat_controls_read(self, thread_id, epoch):
        return self._chat_controls('/v1/chat-controls/read', {'epoch': epoch, 'thread_id': thread_id})

    def chat_controls_models(self, thread_id, epoch):
        return self._chat_controls('/v1/chat-controls/models', {'epoch': epoch, 'thread_id': thread_id})

    def chat_controls_commands(self, thread_id, epoch):
        return self._chat_controls('/v1/chat-controls/commands', {'epoch': epoch, 'thread_id': thread_id})

    def chat_controls_query(self, body):
        return self._chat_controls('/v1/chat-controls/query', body)

    def chat_controls_action(self, body):
        return self._chat_controls('/v1/chat-controls/action', body)


def reviewed_plan_document(path):
    """Review gates cannot be bypassed by environment-variable activation."""
    path = Path(path)
    if path.is_symlink() or path.stat().st_size > 16384:
        raise RelayError('Invalid activation plan')
    plan = json.loads(path.read_text(encoding='utf-8'))
    if (not isinstance(plan, dict) or plan.get('schemaVersion') != 1 or plan.get('enabled') is not True
            or plan.get('reviewed') is not True
            or any(plan.get('gates', {}).get(gate) is not True for gate in GATES)):
        raise RelayError('Desktop relay activation has not passed runtime review')
    if 'workerEventsEnabled' in plan and type(plan['workerEventsEnabled']) is not bool:
        raise RelayError('workerEventsEnabled must be an explicit boolean')
    return plan


def load_plan(path):
    plan = reviewed_plan_document(path)
    engine = Path(plan['engine'])
    if (not engine.is_absolute() or not engine.is_file()
            or (getattr(sys, 'frozen', False) and engine.resolve() == Path(sys.executable).resolve())):
        raise RelayError('Invalid original engine')
    with engine.open('rb') as source:
        digest = hashlib.file_digest(source, 'sha256').hexdigest()
    if not secrets.compare_digest(digest, plan.get('engineSha256', '')):
        raise RelayError('Original engine changed; review again')
    return plan


def native_recovery_configuration(plan):
    """An optional one-operation plan never follows an automatic engine upgrade."""
    recovery = plan.get('nativeContextRecovery')
    if (not isinstance(recovery, dict)
            or set(recovery) != {'plan', 'sha256', 'engineSha256'}
            or not isinstance(plan.get('engineSha256'), str)
            or not re.fullmatch(r'[0-9a-f]{64}', plan['engineSha256'])
            or recovery.get('engineSha256') != plan.get('engineSha256')
            or not isinstance(recovery.get('plan'), str)
            or not Path(recovery['plan']).is_absolute()
            or not isinstance(recovery.get('sha256'), str)
            or not re.fullmatch(r'[0-9a-f]{64}', recovery['sha256'])):
        return None, None
    return recovery['plan'], recovery['sha256']


def load_current_plan(path, current):
    """Keep reviewed settings across compatible updates of the OS-owned package."""
    try:
        plan = load_plan(path)
        if current is None or Path(plan['engine']).resolve() == current.resolve():
            return plan
    except (RelayError, OSError, ValueError, KeyError):
        plan = reviewed_plan_document(path)
    if current is None or plan.get('autoUpdateBundledEngine') is not True:
        raise RelayError('Bundled engine changed; automatic compatibility checks are not enabled')
    from engine_compatibility import verify_bundled_upgrade, CompatibilityError
    try:
        evidence = verify_bundled_upgrade(current)
    except (CompatibilityError, OSError, ValueError, KeyError, TypeError, AttributeError, subprocess.TimeoutExpired) as error:
        raise RelayError('Bundled engine compatibility check failed: ' + str(error)) from None
    if reviewed_plan_document(path) != plan:
        raise RelayError('Relay settings changed during the engine compatibility check')
    plan = copy.deepcopy(plan)
    plan.update(engine=evidence['engine'], engineSha256=evidence['engineSha256'])
    plan.setdefault('validation', {})['automaticBundledUpgrade'] = evidence
    # Atomic best-effort persistence is a startup optimization. Read-only
    # profiles still use this verified plan for the current child, never fall
    # back to an unverified executable or turn gates on by themselves.
    path = Path(path)
    temporary = path.with_name('review-' + secrets.token_hex(8) + '.tmp')
    try:
        with temporary.open('x', encoding='utf-8') as output:
            json.dump(plan, output, indent=2)
        temporary.replace(path)
    except OSError:
        pass
    finally:
        try: temporary.unlink(missing_ok=True)
        except OSError: pass
    return plan


def _package_engine_for_handle(kernel, handle):
    """Resolve package identity from the same retained process handle."""
    import ctypes
    from ctypes import wintypes
    kernel.GetPackageFullName.argtypes = [wintypes.HANDLE, ctypes.POINTER(wintypes.UINT), wintypes.LPWSTR]
    kernel.GetPackagePathByFullName.argtypes = [wintypes.LPCWSTR, ctypes.POINTER(wintypes.UINT), wintypes.LPWSTR]
    size = wintypes.UINT(0)
    if kernel.GetPackageFullName(handle, ctypes.byref(size), None) != 122 or not 1 < size.value < 32768:
        return None
    name = ctypes.create_unicode_buffer(size.value)
    if kernel.GetPackageFullName(handle, ctypes.byref(size), name) != 0:
        return None
    if not name.value.startswith('OpenAI.Codex_') or not name.value.endswith('__2p2nqsd0c76g0'):
        return None
    size = wintypes.UINT(0)
    if kernel.GetPackagePathByFullName(name.value, ctypes.byref(size), None) != 122 or not 1 < size.value < 32768:
        return None
    root = ctypes.create_unicode_buffer(size.value)
    if kernel.GetPackagePathByFullName(name.value, ctypes.byref(size), root) != 0:
        return None
    engine = Path(root.value) / 'app' / 'resources' / 'codex.exe'
    return engine if engine.is_file() else None


def package_engine_for_process(pid):
    """Resolve an OS-assigned Codex package; never infer identity from env text."""
    if os.name != 'nt':
        return None
    import ctypes
    from ctypes import wintypes
    kernel = ctypes.WinDLL('kernel32', use_last_error=True)
    kernel.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
    kernel.OpenProcess.restype = wintypes.HANDLE
    kernel.CloseHandle.argtypes = [wintypes.HANDLE]
    handle = kernel.OpenProcess(0x1000, False, pid)
    if not handle:
        return None
    try:
        return _package_engine_for_handle(kernel, handle)
    finally:
        kernel.CloseHandle(handle)


def _windows_parent_map():
    """Read an OS process snapshot; no executable arguments or private context."""
    if os.name != 'nt':
        return {}
    import ctypes
    from ctypes import wintypes
    class Entry(ctypes.Structure):
        _fields_ = [('dwSize', wintypes.DWORD), ('cntUsage', wintypes.DWORD),
                    ('th32ProcessID', wintypes.DWORD), ('th32DefaultHeapID', ctypes.c_size_t),
                    ('th32ModuleID', wintypes.DWORD), ('cntThreads', wintypes.DWORD),
                    ('th32ParentProcessID', wintypes.DWORD), ('pcPriClassBase', wintypes.LONG),
                    ('dwFlags', wintypes.DWORD), ('szExeFile', wintypes.WCHAR * 260)]
    kernel = ctypes.WinDLL('kernel32', use_last_error=True)
    kernel.CreateToolhelp32Snapshot.argtypes = [wintypes.DWORD, wintypes.DWORD]
    kernel.CreateToolhelp32Snapshot.restype = wintypes.HANDLE
    kernel.Process32FirstW.argtypes = [wintypes.HANDLE, ctypes.POINTER(Entry)]
    kernel.Process32NextW.argtypes = [wintypes.HANDLE, ctypes.POINTER(Entry)]
    kernel.CloseHandle.argtypes = [wintypes.HANDLE]
    snapshot = kernel.CreateToolhelp32Snapshot(2, 0)
    if snapshot == ctypes.c_void_p(-1).value:
        return {}
    parents = {}
    try:
        entry = Entry()
        entry.dwSize = ctypes.sizeof(entry)
        more = kernel.Process32FirstW(snapshot, ctypes.byref(entry))
        while more:
            parents[entry.th32ProcessID] = entry.th32ParentProcessID
            more = kernel.Process32NextW(snapshot, ctypes.byref(entry))
    finally:
        kernel.CloseHandle(snapshot)
    return parents


def resolve_parent_engine():
    """Handle a frozen bootloader ancestor without changing any process identity."""
    parents = _windows_parent_map()
    pid = os.getpid()
    # Frozen bootloaders, Python venv launchers and a shell can add several
    # legitimate ancestors. Still resolve only an OS-assigned signed package.
    for _ in range(12):
        pid = parents.get(pid)
        if not pid:
            return None
        engine = package_engine_for_process(pid)
        if engine:
            return engine
    return None


class DesktopLifetimeOwner:
    """Retained OS handle identifies one creation, even after PID reuse.

    Only a verified Desktop ancestor constructs this in production. Tests may
    inject an isolated probe; unknown results always preserve the same child.
    """
    def __init__(self, pid, created, path, probe, close):
        self.pid, self.created, self.path = pid, created, str(path)
        self._probe, self._close = probe, close

    def alive(self):
        try:
            value = self._probe()
            return value if value is True or value is False else None
        except (OSError, ValueError):
            return None

    def close(self):
        close, self._close = self._close, lambda: None
        close()


def _desktop_ancestor(parents, start_pid, inspect):
    """Use outermost verified Desktop, beyond bootloader/packaged utility hosts."""
    pid, previous_creation, visited, selected = start_pid, None, set(), None
    for _ in range(16):
        if not pid:
            return selected
        if pid in visited:
            if selected:
                selected.close()
            return None
        visited.add(pid)
        # Each inspected record owns a retained handle until closed/returned.
        try:
            record = inspect(pid)
        except (OSError, ValueError, TypeError, AttributeError):
            record = None
        if record is None:
            if selected:
                selected.close()
            return None  # Do not mistake an unverified utility for Desktop.
        keep = False
        try:
            if previous_creation is not None and record.created > previous_creation:
                if selected:
                    selected.close()
                return None  # Unverifiable ancestry: do not monitor or kill.
            if pid != start_pid and getattr(record, 'desktop_verified', False):
                if selected:
                    if os.path.normcase(record.path) != os.path.normcase(selected.path):
                        selected.close()
                        return None
                    selected.close()
                selected, keep = record, True
            elif selected:
                if Path(record.path).name.lower() == 'chatgpt.exe':
                    selected.close()
                    return None  # Package verification failed on a possible main host.
                return selected  # Verified outermost package host reached its external launcher.
            previous_creation = record.created
        finally:
            if not keep:
                record.close()
        pid = parents.get(pid)
    if selected:
        selected.close()
    return None  # Traversal bound exhausted; no verified root relationship.


def capture_desktop_owner():
    """Capture true packaged ChatGPT.exe ancestor; no PID-only liveness test."""
    if os.name != 'nt':
        return None
    import ctypes
    from ctypes import wintypes
    kernel = ctypes.WinDLL('kernel32', use_last_error=True)
    kernel.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
    kernel.OpenProcess.restype = wintypes.HANDLE
    kernel.CloseHandle.argtypes = [wintypes.HANDLE]
    kernel.GetProcessTimes.argtypes = [wintypes.HANDLE, ctypes.POINTER(wintypes.FILETIME),
                                     ctypes.POINTER(wintypes.FILETIME), ctypes.POINTER(wintypes.FILETIME), ctypes.POINTER(wintypes.FILETIME)]
    kernel.QueryFullProcessImageNameW.argtypes = [wintypes.HANDLE, wintypes.DWORD, wintypes.LPWSTR, ctypes.POINTER(wintypes.DWORD)]
    kernel.WaitForSingleObject.argtypes = [wintypes.HANDLE, wintypes.DWORD]

    def inspect(pid):
        handle = kernel.OpenProcess(0x00101000, False, pid)  # query-limited + synchronize
        if not handle:
            return None
        retained = False
        try:
            times = [wintypes.FILETIME() for _ in range(4)]
            if not kernel.GetProcessTimes(handle, *(ctypes.byref(value) for value in times)):
                return None
            created = (times[0].dwHighDateTime << 32) | times[0].dwLowDateTime
            length = wintypes.DWORD(32768)
            path = ctypes.create_unicode_buffer(length.value)
            if not kernel.QueryFullProcessImageNameW(handle, 0, path, ctypes.byref(length)):
                return None
            engine = _package_engine_for_handle(kernel, handle) if Path(path.value).name.lower() == 'chatgpt.exe' else None
            def probe():
                wait = kernel.WaitForSingleObject(handle, 0)
                return False if wait == 0 else True if wait == 258 else None
            record = DesktopLifetimeOwner(pid, created, path.value, probe, lambda: kernel.CloseHandle(handle))
            record.desktop_verified = (engine is not None and
                os.path.normcase(os.path.abspath(path.value)) == os.path.normcase(str(engine.parent.parent / 'ChatGPT.exe')))
            retained = True
            return record
        finally:
            if not retained:
                kernel.CloseHandle(handle)
    try:
        return _desktop_ancestor(_windows_parent_map(), os.getpid(), inspect)
    except (OSError, ValueError, TypeError, AttributeError):
        return None  # Optional cleanup must never prevent original launch.


def monitor_desktop_owner(owner, child, stop, *, interval=1.0, grace=5.0, exited=None):
    """After confirmed Desktop death, stop only this run_relay's own child."""
    try:
        while not stop.wait(interval):
            if child.poll() is not None:
                return
            if owner.alive() is not False:
                continue
            if exited:
                try: exited()
                except (OSError, ValueError): pass
            try: child.stdin.close()
            except (OSError, ValueError): pass
            try:
                child.wait(timeout=grace)
            except subprocess.TimeoutExpired:
                # Popen retains its own Windows process handle; never reopen a
                # numeric PID or terminate the owner/bootloader/another engine.
                if child.poll() is None:
                    try: child.terminate()
                    except OSError: pass
            return
    finally:
        owner.close()


def desktop_mcp_launch_args(arguments, engine, codex_home):
    """Restore public launch options omitted by Desktop's custom-CLI branch.

    The packaged Desktop only emits these options when its executable is the
    bundled CLI, so a transparent wrapper must supply the equivalent options.
    No private package identity, parent binding or CUA pipe is manufactured.
    Existing per-tool launch overrides remain authoritative.
    """
    result = list(arguments)
    engine, codex_home = Path(engine), Path(codex_home)
    node_repl = next((path for path in (engine.parent / 'cua_node' / 'bin' / 'node_repl.exe',
                                       engine.parent / 'node_repl.exe') if path.is_file()), None)
    if not codex_home.is_absolute() or node_repl is None:
        return result

    plugin_overrides, server_overrides = set(), set()
    for index, argument in enumerate(arguments):
        if argument == '--plugin-mcp-launch-cwd' and index + 3 < len(arguments):
            plugin_overrides.add((arguments[index + 1], arguments[index + 2]))
        elif argument == '--mcp-launch-cwd' and index + 3 < len(arguments):
            server_overrides.add(arguments[index + 1])
    plugin = ('unified-computer-use@openai-bundled', 'cua_repl')
    if plugin not in plugin_overrides:
        result.extend(['--plugin-mcp-launch-cwd', *plugin, str(codex_home)])
    for server in ('node_repl', 'artifact_session'):
        if server not in server_overrides:
            result.extend(['--mcp-launch-cwd', server, str(node_repl), str(codex_home)])
    return result


def run_relay(command, registry, stdin=None, stdout=None, env=None, mirror=True, activation_reason=None, *, worker_events=False, desktop_owner=None,
              recovery_plan=None, recovery_plan_sha256=None, native_chat_controls=False,
              native_chat_controls_unavailable=None):
    """Launch exactly one provided engine; caller has already checked the plan."""
    # A blocked BufferedReader daemon can abort Python finalization if the core
    # exits before Desktop closes stdin. Raw IO has no such buffered-reader lock.
    stdin = stdin or getattr(sys.stdin.buffer, 'raw', sys.stdin.buffer)
    stdout = stdout or getattr(sys.stdout.buffer, 'raw', sys.stdout.buffer)
    try:
        child = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                 stderr=None, env=env, bufsize=0,
                                 creationflags=subprocess.CREATE_NO_WINDOW if os.name == 'nt' else 0)
    except BaseException:
        if desktop_owner:
            desktop_owner.close()
        raise
    write_lock = threading.RLock()

    def write(raw):
        with write_lock:
            write_all(child.stdin, raw)

    desktop_write_lock = threading.RLock()
    def write_desktop(raw):
        with desktop_write_lock:
            write_all(stdout, raw)

    relay = Relay(write, worker_events=worker_events, write_desktop=write_desktop,
                  native_chat_controls=native_chat_controls,
                  native_chat_controls_unavailable=native_chat_controls_unavailable)
    token = secrets.token_hex(32)
    server = None
    serving = None
    registered = False
    registry = Path(registry) if registry else None
    owner = {'schemaVersion': 1, 'epoch': relay.epoch, 'pid': os.getpid(), 'enginePid': child.pid}
    owner_stop = threading.Event()
    owner_monitor = None
    output_done = threading.Event()
    output_errors = []
    output_thread = None
    retirement_lock = threading.Lock()
    retired = False
    def runtime_status(state):
        if not getattr(sys, 'frozen', False) or registry is None:
            return
        publish_instance_status(registry, owner, state)
        publish_runtime_status(registry, {'version': 1, 'pid': os.getpid(), 'enginePid': child.pid,
                               'engine': str(command[0]), 'epoch': relay.epoch, 'state': state, 'at': time.time()})
    def retire(state):
        nonlocal retired
        with retirement_lock:
            if retired:
                return
            retired = True
            relay.transport_closed()
            if registered:
                runtime_status(state)
                release_registry(registry, owner)
    # Sidecar failures degrade the SAME child's native transport, never start a
    # replacement engine and never prevent Desktop's original process launch.
    try:
        if not mirror:
            raise OSError('Native passthrough selected')
        server = RelayHTTP(relay, token)
        registry.parent.mkdir(parents=True, exist_ok=True)
        publish_registry(registry, {**owner, 'url': server.origin, 'token': token})
        registered = True
        # Only the successfully registered native owner may open the recovery
        # operation WAL; a competing/auxiliary process must not alter its state.
        relay.configure_context_recovery(recovery_plan, recovery_plan_sha256)
        serving = threading.Thread(target=server.serve_forever, daemon=True)
        serving.start()
        runtime_status('active')
    except OSError as error:
        if isinstance(error, RegistryConflictError):
            activation_reason = 'registration_conflict'
        mirror = False
        if server:
            server.server_close()
        server = None
        if registered:
            release_registry(registry, owner)
            registered = False
    if not mirror:
        runtime_status(activation_reason if activation_reason in {'incompatible', 'registration_conflict'} else 'unavailable')

    if desktop_owner is not None:
        owner_monitor = threading.Thread(target=monitor_desktop_owner,
            args=(desktop_owner, child, owner_stop),
            kwargs={'exited': lambda: retire('desktop_exited')}, daemon=True)
        owner_monitor.start()

    def inbound():
        try:
            def consume(raw, parse):
                if parse and mirror:
                    relay.desktop_message(raw)
                else:
                    if mirror and not parse:
                        relay.unparsed_desktop_frame()
                    write(raw)
            # One native line can be streamed in bounded fragments. Keep its
            # independent writer lock until newline so remote replies cannot
            # splice into a large image/request frame. Never hold relay.lock.
            pump(stdin, consume, frame_lock=write_lock)
        except (OSError, ValueError):
            pass
        finally:
            relay.transport_closed()
            try:
                child.stdin.close()
            except OSError:
                pass

    threading.Thread(target=inbound, daemon=True).start()
    try:
        def outgoing(raw, parse):
            if mirror and relay.suppress_internal_chunk(raw, parse):
                return
            if parse and mirror:
                try:
                    if relay.observe(json.loads(raw)) is False:
                        return
                except (ValueError, UnicodeError, TypeError, KeyError, RecursionError):
                    pass
            write_desktop(raw)
        def output_pump():
            try:
                pump(child.stdout, outgoing, frame_lock=desktop_write_lock)
            except (OSError, ValueError) as error:
                output_errors.append(error)
            finally:
                relay.transport_closed()
                output_done.set()
        output_thread = threading.Thread(target=output_pump, daemon=True,
                                         name='relay-native-stdout')
        output_thread.start()
        # Popen's retained native process handle, not inherited-pipe EOF, owns
        # this relay's lifetime. EOF before child exit keeps the old bounded wait.
        while child.poll() is None:
            if output_done.wait(.05):
                child.wait(timeout=5)
                break
        code = child.wait(timeout=5)
        retire('engine_exited')
        # Preserve ordinary final output, but a descendant's inherited stdout
        # must not keep registry/HTTP ownership alive indefinitely.
        output_done.wait(1.0)
        if output_errors:
            raise output_errors[0]
        return code
    finally:
        owner_stop.set()
        with relay.lock:
            relay.alive = False
            relay.pending.clear()
            relay.items.clear()
        if server:
            server.shutdown()
            server.server_close()
            serving.join(timeout=4)
        if child.poll() is None:
            child.terminate()
            child.wait(timeout=5)
        if output_thread is None or not output_thread.is_alive():
            child.stdout.close()
        if registered:
            release_registry(registry, owner)
        if owner_monitor:
            owner_monitor.join(timeout=7)


def main(arguments=None):
    original = list(sys.argv[1:] if arguments is None else arguments)
    folder = integration_data() / 'desktop-relay'
    plan_path = folder / 'review.json'
    explicit_plan = original[:1] == ['--plan']
    if original[:1] == ['--plan']:
        if len(original) < 2:
            return 2
        plan_path = Path(original[1])
        original = original[2:]
    if original[:1] == ['--']:
        original = original[1:]
    try:
        # Source fixtures may explicitly review a Python fake engine; production
        # frozen helpers always resolve their launching Desktop's OS package.
        current = resolve_parent_engine() if getattr(sys, 'frozen', False) or not explicit_plan else None
        explicit_transport = any(value == '--listen' or value.startswith('--listen=') for value in original)
        if 'app-server' not in original or explicit_transport:
            # Auxiliary browser/CLI processes are not the conversation owner.
            # They need no Relay activation or compatibility probe on their path.
            engine = current or Path(load_plan(plan_path)['engine'])
            return subprocess.call([str(engine), *original],
                                   stdin=sys.stdin, stdout=sys.stdout, stderr=sys.stderr,
                                   creationflags=subprocess.CREATE_NO_WINDOW if os.name == 'nt' else 0)
        try:
            activation_reason = None
            worker_events = False
            plan = load_current_plan(plan_path, current)
            engine = Path(plan['engine'])
            mirror = current is None or current.resolve() == engine.resolve()
            if not mirror:
                engine = current
            if plan.get('workerEventsEnabled') is True and mirror:
                from worker_relay import verify_worker_engine
                from engine_compatibility import CompatibilityError
                try:
                    verify_worker_engine(engine)
                except (CompatibilityError, OSError, ValueError, KeyError, TypeError, AttributeError, subprocess.TimeoutExpired) as error:
                    raise RelayError('Worker event protocol compatibility check failed: ' + str(error)) from None
                worker_events = True
        except (RelayError, OSError, ValueError, KeyError) as error:
            if current is None:
                raise RelayError('No reviewed engine or OS-assigned Desktop package is available') from None
            engine, mirror, plan = current, False, {}
            worker_events = False
            activation_reason = 'incompatible' if 'compatibility check failed' in str(error) else 'unavailable'
            if explicit_plan and sys.stderr and activation_reason == 'incompatible':
                print('Desktop Relay compatibility probe:', str(error)[:300], file=sys.stderr, flush=True)
        if original.count('app-server') != 1:
            raise RelayError('Only the original stdio app-server invocation is supported')
        if sys.stdin is None or sys.stdout is None:
            raise RelayError('Console packaging with inherited stdio is required')
        # This ordinary config flag restores the service feature Desktop omits
        # for custom CLIs. Explicit original config decisions always take priority.
        if (os.name == 'nt' and engine.name.lower() == 'codex.exe'
                and plan.get('preserveWindowsSandboxService', True) is True
                and not any('features.windows_sandbox_service' in value for value in original)):
            original = ['-c', 'features.windows_sandbox_service=true', *original]
        if (current is not None and current.resolve() == engine.resolve()
                and plan.get('preserveBundledMcpLaunchContext', True) is True):
            original = desktop_mcp_launch_args(
                original, engine, os.environ.get('CODEX_HOME') or Path.home() / '.codex')
        recovery_plan, recovery_sha256 = native_recovery_configuration(plan)
        chat_controls, chat_controls_reason = chat_controls_protocol_support(plan) if mirror else (False, 'owner_protocol_unavailable')
        return run_relay([str(engine), *original], plan.get('registry', folder / 'active.json'),
                         mirror=mirror, activation_reason=activation_reason, worker_events=worker_events,
                         recovery_plan=recovery_plan if mirror else None,
                         recovery_plan_sha256=recovery_sha256 if mirror else None,
                         native_chat_controls=chat_controls,
                         native_chat_controls_unavailable=chat_controls_reason,
                         desktop_owner=capture_desktop_owner() if getattr(sys, 'frozen', False) else None)
    except (RelayError, OSError, ValueError, KeyError) as error:
        if sys.stderr:
            print('Desktop relay: ' + str(error), file=sys.stderr)
        return 2


if __name__ == '__main__':
    raise SystemExit(main())
