"""Isolated maintenance admission/auth fixtures; no Desktop or engine calls."""
import http.client
import hashlib
import io
import json
from pathlib import Path
import sqlite3
import sys
import tempfile
import threading
import uuid
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'app'))
from desktop_relay import Relay, RelayError, RelayHTTP, MAX_FRAME, pump, native_recovery_configuration
from native_context_recovery import SETTINGS
from worker_events import envelope_hash

TARGET, OTHER = str(uuid.uuid4()), str(uuid.uuid4())


def rejects(action):
    try:
        action()
    except RelayError as error:
        return error
    raise AssertionError('Expected fail-closed rejection')


def reserve(relay, target=TARGET):
    with relay.maintenance_lock(target):
        pass


def admitted_gap(kind):
    entered, release = threading.Event(), threading.Event()
    frames, outcomes = [], []

    def write(raw):
        frames.append(json.loads(raw))
        entered.set()
        assert release.wait(2)

    relay = Relay(write)

    def request():
        try:
            if kind == 'owner':
                relay.call_owner('turn/start', {'threadId': TARGET}, timeout=.02)
            else:
                relay.desktop_message(json.dumps({'id': 'desktop-target', 'method': 'turn/start',
                                                  'params': {'threadId': TARGET}}).encode() + b'\n')
        except RelayError as error:
            outcomes.append(error)

    thread = threading.Thread(target=request)
    thread.start()
    assert entered.wait(2)
    try:
        assert rejects(lambda: reserve(relay)).status == 409
        reserve(relay, OTHER)
    finally:
        release.set()
        thread.join(2)
    assert not thread.is_alive()
    assert len(frames) == 1
    # Neither successful local write nor timeout proves native completion.
    assert rejects(lambda: reserve(relay)).status == 409
    if kind == 'owner':
        assert len(outcomes) == 1 and outcomes[0].status == 504
    else:
        assert not outcomes
    # A real correlated late native reply permits a new maintenance operation.
    relay.observe({'id': frames[0]['id'], 'result': {}})
    reserve(relay)


def busy_and_other_target():
    writes, replies, errors, thread_failures = [], [], [], []
    relay = None

    def write(raw):
        value = json.loads(raw)
        writes.append(value)
        if isinstance(value.get('id'), str) and value['id'].startswith('cockdex-native-'):
            relay.observe({'id': value['id'], 'result': {}})

    relay = Relay(write, write_desktop=lambda raw: replies.append(json.loads(raw)))

    def concurrent():
        try:
            errors.append(rejects(lambda: relay.call_owner('turn/start', {'threadId': TARGET})))
            assert relay.desktop_message(json.dumps({'id': 8, 'method': 'turn/start',
                                                    'params': {'threadId': TARGET}}).encode()) is False
            relay.call_owner('turn/start', {'threadId': OTHER})
            relay.call_owner('thread/read', {'threadId': TARGET})
        except BaseException as error:
            thread_failures.append(error)

    with relay.maintenance_lock(TARGET):
        thread = threading.Thread(target=concurrent)
        thread.start()
        thread.join(2)
        assert not thread.is_alive()
    assert not thread_failures, thread_failures
    assert len(errors) == 1 and errors[0].no_dispatch and errors[0].delivery_rejected
    assert len(replies) == 1 and replies[0]['id'] == 8 and 'error' in replies[0]
    assert len(writes) == 2
    assert all(x['method'] == 'thread/read' or x['params']['threadId'] == OTHER for x in writes)


def persisted_uncertain_guard():
    writes = []
    relay = Relay(writes.append)

    class PersistedUncertain:
        def target_is_blocked(self, target):
            return target == TARGET

    relay.context_recovery = PersistedUncertain()
    assert rejects(lambda: relay.call_owner('turn/start', {'threadId': TARGET})).no_dispatch
    raw = json.dumps({'id': 'busy', 'method': 'turn/start', 'params': {'threadId': TARGET}}).encode()
    assert relay.desktop_message(raw) is False
    assert not writes
    assert relay.desktop_message(json.dumps({'id': 'other', 'method': 'turn/start',
                                            'params': {'threadId': OTHER}}).encode()) is True
    assert len(writes) == 1


def interrupt_retry():
    relay = Relay(lambda raw: None)
    attempts = []

    def fake(method, params, timeout=2):
        if method == 'thread/read':
            return {'thread': {'id': TARGET, 'status': {'type': 'active'}}}
        if method == 'thread/turns/list':
            return {'data': [{'id': 'turn', 'status': 'inProgress'}]}
        attempts.append(method)
        error = RelayError('Maintenance before dispatch', 409)
        error.no_dispatch = True
        error.delivery_rejected = True
        raise error

    relay.call_owner = fake
    body = {'epoch': relay.epoch, 'thread_id': TARGET, 'operation_id': str(uuid.uuid4())}
    assert rejects(lambda: relay.interrupt(body)).no_dispatch
    assert rejects(lambda: relay.interrupt(body)).no_dispatch
    assert attempts == ['turn/interrupt', 'turn/interrupt']
    assert not relay.interrupt_operations


def worker_no_dispatch_and_uncertain():
    for uncertain in (False, True):
        def provider_reader(target, epoch, provider):
            assert target == TARGET and provider == 'fixture-provider'
            return {'main_thread_id': target, 'epoch': epoch, 'model_provider_id': provider,
                    'provider_history': {'provider_id': provider, 'protocol': 1,
                        'route_kind': 'other', 'evidence': 'native_thread_effective_provider'}}
        relay = Relay(lambda raw: None, worker_events=True, worker_provider_reader=provider_reader)
        attempts = []

        def fake(method, params, timeout=2):
            if method == 'thread/read':
                return {'thread': {'id': TARGET, 'status': {'type': 'idle'},
                                   'originator': 'Codex Desktop', 'source': 'vscode', 'modelProvider': 'fixture-provider'}}
            attempts.append(method)
            if uncertain or len(attempts) == 1:
                error = RelayError('Synthetic uncertain' if uncertain else 'Maintenance before write',
                                   504 if uncertain else 409)
                if not uncertain:
                    error.no_dispatch = True
                    error.delivery_rejected = True
                raise error
            return {'turn': {'id': 'fixture-turn', 'status': 'inProgress'}}

        relay.call_owner = fake
        envelope = {'schema_version': 1, 'event_id': str(uuid.uuid4()),
                    'registration_id': str(uuid.uuid4()), 'worker_thread_id': OTHER,
                    'main_thread_id': TARGET, 'kind': 'completed', 'text': 'Fixture only',
                    'created_at': 1797062400.25}
        body = {'epoch': relay.epoch, 'event_id': envelope['event_id'],
                'worker_thread_id': OTHER, 'main_thread_id': TARGET,
                'payload_hash': envelope_hash(envelope), 'envelope': envelope}
        first = rejects(lambda: relay.worker_event_relay.submit(body))
        if uncertain:
            assert first.status == 504 and not getattr(first, 'no_dispatch', False)
            assert rejects(lambda: relay.worker_event_relay.submit(body)).status == 504
            assert attempts == ['turn/start']
        else:
            assert first.no_dispatch and first.delivery_rejected
            assert not relay.worker_event_relay.operations
            accepted = relay.worker_event_relay.submit(body)
            assert accepted['accepted'] and attempts == ['turn/start', 'turn/start']
            assert relay.worker_event_relay.submit(body) == accepted
            assert len(attempts) == 2


def default_and_authenticated_endpoint():
    frames = []
    relay = Relay(frames.append)
    assert relay.context_recovery is None
    original = b'{"id":3,"method":"fixture/unchanged","params":{"threadId":"target"}}\n'
    assert relay.desktop_message(original) is True and frames == [original]
    # Unsupported protocol IDs must still reach native unchanged while default-off.
    malformed_id = b'{"id":{},"method":"turn/start","params":{"threadId":"target"}}\n'
    assert relay.desktop_message(malformed_id) is True and frames[-1] == malformed_id
    calls = []

    class Stub:
        def handle(self, body):
            calls.append(body)
            return {'phase': 'fixture'}

    token = 'e' * 64
    server = RelayHTTP(relay, token)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()

    def post(auth=token, origin=None):
        connection = http.client.HTTPConnection('127.0.0.1', server.server_port, timeout=2)
        headers = {'Content-Type': 'application/json', 'Authorization': 'Bearer ' + auth,
                   'X-Relay-CSRF': auth}
        if origin:
            headers['Origin'] = origin
        try:
            connection.request('POST', '/v1/context-recovery', '{}', headers)
            response = connection.getresponse()
            status, body = response.status, json.loads(response.read())
            return status, body
        finally:
            connection.close()

    try:
        assert post()[0] == 404
        relay.context_recovery = Stub()
        assert post('f' * 64)[0] == 403
        assert post(origin='https://untrusted.invalid')[0] == 403
        assert not calls
        assert post() == (200, {'phase': 'fixture'})
        assert calls == [{}]
    finally:
        server.shutdown()
        server.server_close()
        thread.join(2)


def unavailable_optional_database():
    frames = []
    with patch('native_context_recovery.NativeContextRecovery',
               side_effect=sqlite3.DatabaseError('Synthetic corrupt optional WAL')):
        relay = Relay(frames.append, recovery_plan='unused-fixture-plan', recovery_plan_sha256='fixture')
    assert relay.context_recovery is None
    assert relay.context_recovery_unavailable == 'reviewed_recovery_plan_unavailable'
    raw = b'{"id":1,"method":"initialize","params":{}}\n'
    assert relay.desktop_message(raw) is True and frames == [raw]


def unknown_admission_is_sticky():
    cases = [
        [b'{"id":{},"method":"turn/start","params":{"threadId":"target"}}\n'],
        [b'{"method":"turn/start","params":{"threadId":"target"}}\n'],
        [b'{"id":1,"method":"turn/start","params":{"threadId":"target"}}\n',
         b'{"id":1,"method":"turn/start","params":{"threadId":"other"}}\n'],
        [b'{malformed bounded JSON\n'],
    ]
    for frames in cases:
        writes = []
        relay = Relay(writes.append)
        assert relay.maintenance_transport_valid()
        for raw in frames:
            assert relay.desktop_message(raw) is True
        assert writes == frames
        assert relay.maintenance_transport_valid() is False
        rejects(lambda: reserve(relay))
        # Even an apparently correlated response cannot clear ambiguous admission.
        relay.observe({'id': 1, 'result': {}})
        assert relay.maintenance_transport_valid() is False

    writes = []
    relay = Relay(writes.append)
    oversized = b'{"id":1,"method":"fixture","params":{"pad":"' + b'x' * MAX_FRAME + b'"}}\n'

    def consume(raw, parsed):
        if parsed:
            relay.desktop_message(raw)
        else:
            relay.unparsed_desktop_frame()
            writes.append(raw)

    pump(io.BytesIO(oversized), consume)
    assert b''.join(writes) == oversized
    assert relay.maintenance_transport_valid() is False
    rejects(lambda: reserve(relay))


def engine_pinned_configuration():
    recovery = {'plan': str(Path(__file__).resolve()), 'sha256': 'a' * 64,
                'engineSha256': 'b' * 64}
    plan = {'engineSha256': 'b' * 64, 'nativeContextRecovery': recovery}
    assert native_recovery_configuration(plan) == (recovery['plan'], recovery['sha256'])
    assert native_recovery_configuration({}) == (None, None)
    assert native_recovery_configuration(dict(plan, engineSha256='c' * 64)) == (None, None)
    for bad_digest in (None, '', 'not-a-reviewed-engine'):
        bad = {'engineSha256': bad_digest,
               'nativeContextRecovery': dict(recovery, engineSha256=bad_digest)}
        assert native_recovery_configuration(bad) == (None, None)
    assert native_recovery_configuration(dict(plan, nativeContextRecovery=dict(recovery, extra=True))) == (None, None)


def runtime_interference_aborts_mutation():
    with tempfile.TemporaryDirectory(prefix='maintenance-integrity-test-') as directory:
        folder = Path(directory)
        original = folder / 'rollout.jsonl'
        raw = b'{"type":"session_meta"}\n'
        original.write_bytes(raw)
        last_turn = str(uuid.uuid4())
        text = 'Client-authored fixture quote, no new authority.'
        digest = lambda value: hashlib.sha256(value).hexdigest()
        plan = {'schema_version': 1, 'operation_id': str(uuid.uuid4()), 'target_thread_id': TARGET,
                'expected_last_turn_id': last_turn,
                'original_rollout': {'path': str(original), 'sha256': digest(raw), 'bytes': len(raw)},
                'expected_settings': 'preserve_observed', 'original_token_budget': False,
                'items': [{'text': text, 'sha256': digest(text.encode())}]}
        path = folder / 'plan.json'
        content = json.dumps(plan).encode()
        path.write_bytes(content)
        settings = dict(zip(SETTINGS, ['fixture-model', 'fixture-provider', str(folder), 'never',
                                       'user', {'type': 'readOnly'}, None]))
        calls, relay = [], None

        def write(data):
            frame = json.loads(data)
            method = frame['method']
            calls.append((method, frame['params']))
            if method == 'thread/read':
                result = {'thread': {'id': TARGET, 'originator': 'Codex Desktop',
                                     'source': 'vscode', 'status': {'type': 'idle'}}}
            elif method == 'thread/turns/list':
                result = {'data': [{'id': last_turn, 'status': 'completed'}]}
            elif method == 'thread/goal/get':
                result = {'goal': None}
            elif method == 'thread/resume':
                result = {'thread': {'id': TARGET}, **settings}
            elif method == 'thread/unsubscribe':
                result = {}
            else:
                raise AssertionError('Further mutation after integrity loss: ' + method)
            relay.observe({'id': frame['id'], 'result': result})
            if method == 'thread/unsubscribe':
                relay.unparsed_desktop_frame()

        relay = Relay(write, recovery_plan=str(path), recovery_plan_sha256=digest(content))
        recovery = relay.context_recovery
        assert recovery is not None
        body = {'epoch': relay.epoch, 'operation_id': plan['operation_id'],
                'plan_sha256': digest(content), 'action': 'start'}
        recovery.handle(body)
        recovery.worker.join(3)
        assert not recovery.worker.is_alive()
        state = recovery.status()
        assert state['phase'] == 'uncertain' and state['reason'] == 'native_transport_interference', state
        assert calls[-1][0] == 'thread/unsubscribe'
        assert not any(method in {'thread/inject_items', 'thread/compact/start'} for method, _ in calls)
        assert all('config' not in params for _, params in calls)
        count = len(calls)
        recovery.handle(body)
        assert len(calls) == count


if __name__ == '__main__':
    admitted_gap('owner')
    admitted_gap('desktop')
    busy_and_other_target()
    persisted_uncertain_guard()
    interrupt_retry()
    worker_no_dispatch_and_uncertain()
    default_and_authenticated_endpoint()
    unavailable_optional_database()
    unknown_admission_is_sticky()
    engine_pinned_configuration()
    runtime_interference_aborts_mutation()
    print('PASS maintenance relay: admitted races, unresolved/late reply, other target, precise busy rejection, '
          'worker retry/uncertainty, default-off/auth, unknown-frame byte preservation, sticky integrity loss, '
          'runtime abort without further mutation and engine pinning')
