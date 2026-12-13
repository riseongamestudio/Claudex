"""Opt-in local CLI-worker gateway; never starts or reconfigures Codex Desktop.

Registration is a privileged supervisor operation. A worker gets a credential
for exactly one verified executor session and one supervisor-approved recipient.
The HTTP API never accepts a worker-selected source or recipient.
"""
from __future__ import annotations

import http.client
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import secrets
import threading
import uuid
from urllib.parse import urlsplit
from worker_provider_compat import assess as assess_provider_history, CompatibilityReceipts

MAX_JSON = 96 * 1024
MAX_TEXT = 64000
PROTOCOL = 1
EXECUTOR_ORIGINATORS = frozenset({'codex_exec', 'Codex Desktop'})


class GatewayError(Exception):
    def __init__(self, code, status=400):
        super().__init__(code)
        self.code, self.status = code, status


def canonical_json(value):
    return json.dumps(value, ensure_ascii=False, separators=(',', ':'), allow_nan=False).encode('utf-8')


def identifier(value):
    if not isinstance(value, str):
        raise GatewayError('invalid_uuid')
    try:
        parsed = str(uuid.UUID(value))
    except (ValueError, AttributeError):
        raise GatewayError('invalid_uuid') from None
    if parsed != value.lower():
        raise GatewayError('invalid_uuid')
    return parsed


def parse_json(raw):
    def unique(pairs):
        result = {}
        for key, value in pairs:
            if key in result:
                raise GatewayError('duplicate_json_key')
            result[key] = value
        return result
    if len(raw) > MAX_JSON:
        raise GatewayError('json_too_large', 413)
    try:
        return json.loads(raw, object_pairs_hook=unique,
                          parse_constant=lambda _: (_ for _ in ()).throw(GatewayError('invalid_json')))
    except (ValueError, UnicodeError, RecursionError):
        raise GatewayError('invalid_json') from None


def read_json_file(path, maximum=MAX_JSON):
    path = Path(path)
    if path.is_symlink() or not path.is_file() or path.stat().st_size > maximum:
        raise GatewayError('invalid_local_file')
    try:
        return parse_json(path.read_bytes())
    except OSError:
        raise GatewayError('local_file_unavailable') from None


def private_json(path, value, *, replace=False):
    """Explicit private per-user file; no credentials are printed to stdout."""
    path = Path(path).absolute()
    if path.is_symlink() or not path.parent.is_dir():
        raise GatewayError('invalid_output_path')
    raw = canonical_json(value)
    temporary = path.with_name(path.name + '.' + secrets.token_hex(8) + '.tmp')
    try:
        fd = os.open(temporary, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        with os.fdopen(fd, 'wb') as stream:
            stream.write(raw)
            stream.flush()
            os.fsync(stream.fileno())
        if replace:
            if path.exists() and not path.is_file():
                raise GatewayError('invalid_output_path')
            os.replace(temporary, path)
        else:
            # Hard-link creation is atomic and refuses to overwrite an event or
            # credential file even if another caller wins a concurrent race.
            os.link(temporary, path)
        return path
    except FileExistsError:
        raise GatewayError('output_already_exists', 409) from None
    finally:
        temporary.unlink(missing_ok=True)


def verify_executor_evidence(codex_home, started_path, rollout_path, *, with_metadata=False):
    """Check supervisor-provided executor evidence, never an HTTP worker claim.

    This is a local supervisor trust boundary, not cryptographic attestation of
    another process. Same-user software can alter the Codex session store.
    """
    started = read_json_file(started_path, 16384)
    return verify_executor_rollout(codex_home, started, rollout_path, with_metadata=with_metadata)


def verify_executor_rollout(codex_home, started, rollout_path, *, with_metadata=False):
    """Apply the same provenance gates before capture publishes output files."""
    home = Path(codex_home).resolve()
    if not isinstance(started, dict) or started.get('type') != 'thread.started':
        raise GatewayError('executor_started_event_required')
    worker_id = identifier(started.get('thread_id'))
    rollout = Path(rollout_path)
    if not rollout.is_absolute() or rollout.is_symlink() or not rollout.is_file():
        raise GatewayError('invalid_worker_rollout')
    actual = rollout.resolve()
    allowed = [home / 'sessions', home / 'archived_sessions']
    if not any(actual.is_relative_to(root.resolve()) for root in allowed):
        raise GatewayError('worker_rollout_outside_codex_home')
    try:
        with actual.open('rb') as stream:
            line = stream.readline(MAX_JSON + 1)
        meta = parse_json(line)
    except OSError:
        raise GatewayError('worker_rollout_unavailable') from None
    payload = meta.get('payload') if isinstance(meta, dict) else None
    if (not isinstance(payload, dict) or meta.get('type') != 'session_meta'
            or payload.get('id') != worker_id or payload.get('source') != 'exec'
            or not isinstance(payload.get('originator'), str)
            or payload['originator'] not in EXECUTOR_ORIGINATORS):
        raise GatewayError('worker_executor_identity_mismatch')
    # source=exec is the executor role. Originator is inherited launch metadata,
    # not the worker's authority or proof that a human/another chat sent it.
    metadata = {'source': 'exec', 'originator': payload['originator']}
    version = payload.get('cli_version')
    if isinstance(version, str) and 0 < len(version) <= 80 and '\0' not in version:
        metadata['cli_version'] = version
    return {'worker_thread_id': worker_id, 'executor_launch_metadata': metadata} if with_metadata else worker_id


class WorkerGateway:
    def __init__(self, store, relay, codex_home, registry_path):
        self.store, self.relay = store, relay
        self.codex_home, self.registry_path = Path(codex_home), Path(registry_path)
        self.lifecycle = threading.Condition()
        self.draining = False
        self.in_flight = 0
        self.provider_receipts = CompatibilityReceipts(store.path)

    def begin_shutdown(self):
        with self.lifecycle:
            self.draining = True

    def wait_dispatches(self):
        with self.lifecycle:
            self.lifecycle.wait_for(lambda: self.in_flight == 0)

    def _accepting(self):
        if self.draining:
            raise GatewayError('gateway_draining', 503)

    def register(self, body):
        with self.lifecycle:
            self._accepting()
        required = {'thread_started_file', 'worker_rollout_file', 'main_thread_id', 'name',
                    'registration_id', 'credential'}
        if not isinstance(body, dict) or set(body) != required:
            raise GatewayError('invalid_registration')
        main = identifier(body['main_thread_id'])
        if not isinstance(body['name'], str) or len(body['name']) > 120:
            raise GatewayError('invalid_worker_name')
        evidence = verify_executor_evidence(self.codex_home, body['thread_started_file'], body['worker_rollout_file'], with_metadata=True)
        worker = evidence['worker_thread_id']
        if worker == main:
            raise GatewayError('worker_cannot_be_recipient')
        ready = self.relay.target(main)
        if (not isinstance(ready, dict) or ready.get('ready') is not True
                or ready.get('main_thread_id') != main or ready.get('status') not in {'idle', 'active'}):
            raise GatewayError('desktop_target_unverified', 409)
        # The privileged supervisor approves this exact recipient here. Neither
        # worker-submitted events nor bearer credentials can change the binding.
        with self.lifecycle:
            self._accepting()
            value = self.store.register_worker(worker, main, body['name'],
                                               registration_id=body['registration_id'], credential=body['credential'])
        return dict(value, protocol=PROTOCOL, gateway_registry=str(self.registry_path.absolute()),
                    executor_launch_metadata=evidence['executor_launch_metadata'])

    def submit(self, registration, credential, body):
        if not isinstance(body, dict) or set(body) != {'event_id', 'kind', 'text'}:
            raise GatewayError('invalid_event_fields')
        event_id = identifier(body['event_id'])
        if not isinstance(body['kind'], str) or body['kind'] not in {'completed', 'blocked', 'failed'}:
            raise GatewayError('invalid_event_kind')
        if not isinstance(body['text'], str) or not body['text'].strip() or len(body['text']) > MAX_TEXT:
            raise GatewayError('invalid_event_text')
        with self.lifecycle:
            self._accepting()
            receipt = self.store.enqueue(registration, credential, event_id, body['kind'], body['text'])
        if receipt.get('state') == 'queued':
            self.dispatch(event_id)
        return self.receipt(registration, credential, event_id)

    def receipt(self, registration, credential, event_id):
        # Authenticate through the existing immutable event-store contract first.
        return self.provider_receipts.decorate(self.store.receipt(registration, credential, event_id))

    def dispatch(self, event_id):
        with self.lifecycle:
            if self.draining:
                return False
            self.in_flight += 1
        try:
            return self._dispatch(event_id)
        finally:
            with self.lifecycle:
                self.in_flight -= 1
                self.lifecycle.notify_all()

    def _dispatch(self, event_id):
        try:
            features = self.relay.features()
        except Exception:
            # No native write has happened. A capability/offline failure leaves
            # the committed event queued and safe to claim after recovery.
            return False
        main = self.provider_receipts.queued_target(event_id)
        if main is None:
            return False
        try:
            # This is a fresh read of this exact recipient, never the global
            # model-provider default or a provider asserted in worker input.
            target = self.relay.target(main)
            compatibility = assess_provider_history(target, main, features.get('epoch'))
        except Exception:
            compatibility = {'allowed': False, 'reason': 'provider_history_preflight_unavailable'}
        if not compatibility['allowed']:
            # No claim or native write happened. Keep the original event queued
            # and durably explain why the same UUID can be retried after recovery.
            self.provider_receipts.hold(event_id, compatibility['reason'])
            return False
        self.provider_receipts.clear(event_id)
        try:
            claim = self.store.claim_event(event_id, features)
        except Exception as error:
            if getattr(error, 'code', None) == 'capability_missing':
                return False
            raise
        if not claim.get('claimed'):
            return False
        request = claim['request']
        epoch = features['epoch']
        try:
            receipt = self.relay.worker_event(request)
        except Exception as error:
            # Only an explicitly classified pre-dispatch/native rejection can
            # become error. Every ambiguous transport failure stays uncertain.
            definite = getattr(error, 'delivery_rejected', False) is True
            self.store.settle(event_id, epoch, 'error' if definite else 'uncertain',
                              error_code='native_rejected' if definite else 'delivery_unknown')
            return False
        accepted = (isinstance(receipt, dict) and receipt.get('accepted') is True
                    and all(receipt.get(key) == request[key] for key in
                            ('epoch', 'event_id', 'worker_thread_id', 'main_thread_id'))
                    and receipt.get('native_method') == 'turn/start'
                    and receipt.get('transport') == 'desktop-tool-output')
        safe_receipt = {}
        if isinstance(receipt, dict):
            for key in ('turn_id', 'item_id'):
                value = receipt.get(key)
                if value is None:
                    continue
                try:
                    valid = (isinstance(value, str) and bool(value.strip()) and '\x00' not in value
                             and len(value.encode('utf-8')) <= 200)
                except UnicodeEncodeError:
                    valid = False
                if not valid:
                    accepted = False
                    safe_receipt = {}
                    break
                safe_receipt[key] = value
        outcome = 'accepted' if accepted else 'uncertain'
        self.store.settle(event_id, epoch, outcome, receipt=safe_receipt or None,
                          error_code=None if accepted else 'delivery_unknown')
        return outcome == 'accepted'

    def drain(self):
        for entry in self.store.queued(limit=100):
            self.dispatch(entry['event_id'] if isinstance(entry, dict) else entry)

    def reconcile(self, event_id):
        """Supervisor-only observation. Never claims or re-dispatches an event."""
        stored = self.store.reconciliation_request(identifier(event_id))
        receipt = stored['event']
        if receipt['state'] != 'uncertain':
            # Do not race an active dispatcher while submitted. A crashed
            # dispatcher becomes uncertain through the exclusive WAL recovery.
            return dict(receipt, reconciliation={'state': 'not_required'})
        def observation(state, **details):
            # A concurrent supervisor may have resolved the same immutable
            # event while this read was pending. Never publish a stale state
            # regression back into its durable CLI receipt file.
            current = self.store.reconciliation_request(event_id)['event']
            return dict(current, reconciliation={'state': state, **details})
        try:
            features = self.relay.features()
            if (features.get('alive') is not True or features.get('worker_events') is not True
                    or features.get('worker_tool_output') is not True
                    or type(features.get('worker_events_protocol')) is not int
                    or features['worker_events_protocol'] != PROTOCOL):
                return observation('unavailable')
            request = dict(stored['request'], epoch=features['epoch'])
            evidence = self.relay.history(request)
            bound = (isinstance(evidence, dict)
                     and all(evidence.get(key) == request[key] for key in
                             ('epoch', 'event_id', 'worker_thread_id', 'main_thread_id', 'payload_hash')))
            if not bound:
                return observation('invalid_evidence')
            if evidence.get('found') is not True:
                # Bounded native history is not a nondelivery proof. Never
                # interpret absent/partial history as permission to resend.
                return observation('not_observed', complete=False)
            accepted = self.store.reconcile_accepted(event_id, evidence.get('native_item'))
            return dict(accepted, reconciliation={'state': 'matched_native_output'})
        except Exception:
            # Read-only failure does not change the original uncertain receipt.
            return observation('unavailable')


class WorkerRelayTransport:
    """Use only Cockdex's reviewed owner registry through its existing adapter."""
    def __init__(self, relay=None):
        if relay is None:
            from desktop_relay import RelayAdapter
            relay = RelayAdapter()
        self.relay = relay

    def features(self):
        return self.relay.features()

    def target(self, main_thread_id):
        features = self.features()
        if (features.get('alive') is not True or features.get('worker_events') is not True
                or features.get('worker_tool_output') is not True
                or type(features.get('worker_events_protocol')) is not int
                or features['worker_events_protocol'] != PROTOCOL):
            raise GatewayError('relay_worker_capability_unavailable', 409)
        return self.relay._call('/v1/worker/target',
                                {'epoch': features['epoch'], 'main_thread_id': identifier(main_thread_id)})

    def worker_event(self, request):
        return self.relay._call('/v1/worker/event', request)

    def history(self, request):
        return self.relay._call('/v1/worker/history', request)


class GatewayHTTP(ThreadingHTTPServer):
    daemon_threads = False
    allow_reuse_address = False

    def __init__(self, gateway):
        self.gateway = gateway
        self.admin_token = secrets.token_hex(32)
        self.owner_id = str(uuid.uuid4())
        self.shutdown_started = False
        super().__init__(('127.0.0.1', 0), GatewayHandler)
        self.origin = 'http://127.0.0.1:' + str(self.server_address[1])

    def descriptor(self):
        return {'protocol': PROTOCOL, 'url': self.origin, 'pid': os.getpid(), 'owner_id': self.owner_id}

    def status(self):
        with self.gateway.lifecycle:
            return {'protocol': PROTOCOL, 'pid': os.getpid(), 'owner_id': self.owner_id,
                    'lifecycle_protocol': 1, 'state': 'draining' if self.gateway.draining else 'listening',
                    'ready': not self.gateway.draining, 'accepting_events': not self.gateway.draining,
                    'in_flight_dispatches': self.gateway.in_flight}

    def request_shutdown(self, body):
        expected = {'protocol': PROTOCOL, 'pid': os.getpid(), 'owner_id': self.owner_id}
        if (not isinstance(body, dict) or set(body) != set(expected)
                or type(body.get('protocol')) is not int or type(body.get('pid')) is not int
                or body != expected):
            raise GatewayError('gateway_owner_mismatch', 409)
        with self.gateway.lifecycle:
            self.gateway.begin_shutdown()
            if not self.shutdown_started:
                self.shutdown_started = True
                def finish():
                    self.gateway.wait_dispatches()
                    self.shutdown()
                threading.Thread(target=finish, daemon=True, name='worker-gateway-graceful-shutdown').start()
        return {**expected, 'shutdown_accepted': True, 'process_exit_verified': False, 'state': 'draining'}


class GatewayHandler(BaseHTTPRequestHandler):
    def setup(self):
        super().setup()
        self.connection.settimeout(5)

    def log_message(self, *_args):
        pass  # Never log bearer credentials, text, local paths or payloads.

    def _guard(self):
        if (len(self.headers.get_all('Host', [])) != 1
                or len(self.headers.get_all('Authorization', [])) != 1
                or self.headers.get('Host') != self.server.origin.removeprefix('http://')
                or self.headers.get('Origin') is not None
                or self.headers.get('Sec-Fetch-Site') not in (None, 'none')):
            raise GatewayError('local_client_required', 403)

    def _credential(self):
        value = self.headers.get('Authorization', '')
        if (len(self.headers.get_all('X-Cockdex-Registration', [])) != 1
                or not value.startswith('Bearer ') or not 32 <= len(value[7:]) <= 256):
            raise GatewayError('credential_required', 403)
        registration = identifier(self.headers.get('X-Cockdex-Registration'))
        return registration, value[7:]

    def _admin(self):
        expected = 'Bearer ' + self.server.admin_token
        if not secrets.compare_digest(self.headers.get('Authorization', ''), expected):
            raise GatewayError('supervisor_credential_required', 403)

    def _body(self):
        if (self.headers.get('Transfer-Encoding')
                or len(self.headers.get_all('Content-Length', [])) != 1
                or self.headers.get('Content-Type') != 'application/json'):
            raise GatewayError('json_length_required')
        try:
            length = int(self.headers.get('Content-Length', '0'))
        except ValueError:
            raise GatewayError('json_length_required') from None
        if not 0 < length <= MAX_JSON:
            raise GatewayError('json_too_large', 413)
        return parse_json(self.rfile.read(length))

    def _reply(self, status, value):
        raw = canonical_json(value)
        try:
            self.send_response(status)
            self.send_header('Content-Type', 'application/json; charset=utf-8')
            self.send_header('Content-Length', str(len(raw)))
            self.send_header('Cache-Control', 'no-store')
            self.send_header('Connection', 'close')
            self.end_headers()
            self.wfile.write(raw)
        except OSError:
            pass  # Client retries the SAME event key to retrieve its receipt.

    def _handle(self):
        try:
            self._guard()
            if self.command == 'GET' and self.path == '/v1/admin/status':
                self._admin()
                value = self.server.status()
            elif self.command == 'POST' and self.path.startswith('/v1/admin/'):
                self._admin()
                body = self._body()
                if self.path == '/v1/admin/shutdown':
                    value = self.server.request_shutdown(body)
                elif self.path == '/v1/admin/register':
                    value = self.server.gateway.register(body)
                elif self.path == '/v1/admin/revoke' and isinstance(body, dict) and set(body) == {'registration_id'}:
                    self.server.gateway.store.revoke_worker(identifier(body['registration_id']))
                    value = {'status': 'revoked'}
                elif self.path == '/v1/admin/reconcile' and isinstance(body, dict) and set(body) == {'event_id'}:
                    value = self.server.gateway.reconcile(identifier(body['event_id']))
                else:
                    raise GatewayError('unknown_endpoint', 404)
            elif self.command == 'POST' and self.path == '/v1/events':
                registration, credential = self._credential()
                value = self.server.gateway.submit(registration, credential, self._body())
            elif self.command == 'GET' and self.path.startswith('/v1/events/'):
                registration, credential = self._credential()
                event_id = identifier(self.path.removeprefix('/v1/events/'))
                value = self.server.gateway.receipt(registration, credential, event_id)
            else:
                raise GatewayError('unknown_endpoint', 404)
            self._reply(200, value)
        except GatewayError as error:
            self._reply(error.status, {'error': error.code})
        except Exception as error:
            # Store errors expose stable codes only; no exception message can
            # accidentally echo worker text, credentials or supervisor paths.
            code = getattr(error, 'code', 'gateway_unavailable')
            mapped = {'unauthorized': 403, 'not_found': 404, 'event_conflict': 409,
                      'already_registered': 409, 'registration_conflict': 409,
                      'invalid_transition': 409,
                      'invalid_registration': 400, 'invalid_id': 400, 'invalid_kind': 400,
                      'invalid_payload': 400, 'payload_too_large': 413, 'store_full': 503,
                      'capability_missing': 409}
            status = getattr(error, 'status', mapped.get(code, 500))
            self._reply(status if isinstance(status, int) and 400 <= status <= 599 else 500,
                        {'error': code if isinstance(code, str) and code.replace('_', '').isalnum() else 'gateway_unavailable'})

    do_GET = _handle
    do_POST = _handle


def call_gateway(descriptor, path, *, body=None, registration=None, credential=None, timeout=25):
    if not isinstance(descriptor, dict) or descriptor.get('protocol') != PROTOCOL:
        raise GatewayError('gateway_protocol_mismatch', 409)
    try:
        url = urlsplit(descriptor['url'])
        valid = (url.scheme == 'http' and url.hostname == '127.0.0.1' and url.port
                 and not url.path and not url.query and not url.fragment and not url.username)
    except (KeyError, ValueError, TypeError):
        valid = False
    if not valid:
        raise GatewayError('invalid_gateway_descriptor')
    if not isinstance(credential, str) or not 32 <= len(credential) <= 256:
        raise GatewayError('credential_required', 403)
    headers = {'Authorization': 'Bearer ' + credential, 'Content-Type': 'application/json'}
    if registration is not None:
        headers['X-Cockdex-Registration'] = identifier(registration)
    connection = http.client.HTTPConnection('127.0.0.1', url.port, timeout=timeout)
    try:
        connection.request('POST' if body is not None else 'GET', path,
                           canonical_json(body) if body is not None else None, headers)
        response = connection.getresponse()
        value = parse_json(response.read(MAX_JSON + 1))
        if not isinstance(value, dict):
            raise GatewayError('invalid_gateway_response', 502)
        if response.status != 200:
            raise GatewayError(value.get('error', 'gateway_request_failed'), response.status)
        return value
    except (OSError, http.client.HTTPException):
        # This is client -> durable gateway uncertainty, not a new native status.
        # Read/retry this exact event file; never regenerate its UUID.
        raise GatewayError('gateway_response_uncertain', 504) from None
    finally:
        connection.close()
