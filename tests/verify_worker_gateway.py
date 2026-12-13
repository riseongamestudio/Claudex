"""Isolated real HTTP/WAL boundary tests; no Desktop owner or model is used."""
from concurrent.futures import ThreadPoolExecutor
import http.client
import importlib.util
import json
from pathlib import Path
import secrets
import sys
import tempfile
import threading
import time
import uuid

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'app'))
from worker_events import WorkerEvents
from worker_gateway import (GatewayError, GatewayHTTP, WorkerGateway, WorkerRelayTransport,
                            call_gateway, private_json, read_json_file, verify_executor_evidence)


def verified_route(target, epoch, provider):
    assert provider == 'fixture-provider'
    return {'epoch': epoch, 'main_thread_id': target, 'model_provider_id': provider,
            'provider_history': {'protocol': 1, 'provider_id': provider,
                'route_kind': 'other', 'evidence': 'native_thread_effective_provider'}}


def uid():
    return str(uuid.uuid4())


def rejects(callback, code=None):
    try:
        callback()
    except GatewayError as error:
        assert code is None or error.code == code, (error.code, code)
        return error
    raise AssertionError('Expected rejection')


class Native:
    def __init__(self):
        self.supported, self.mode = True, 'accept'
        self.frames, self.targets = [], []
        self.history_mode, self.history_reads = 'missing', []

    def features(self):
        return {'alive': True, 'worker_events': self.supported, 'worker_events_protocol': 1,
                'worker_tool_output': self.supported, 'epoch': 'isolated-owner'}

    def target(self, target):
        self.targets.append(target)
        return {'ready': True, 'status': 'active', **verified_route(target, 'isolated-owner', 'fixture-provider')}

    def worker_event(self, frame):
        self.frames.append(frame)
        if self.mode == 'lost':
            raise OSError('Private fake transport error must not reach HTTP output')
        if self.mode == 'wrong-receipt':
            return {'accepted': True, 'event_id': uid()}
        return {**{key: frame[key] for key in ('epoch', 'event_id', 'worker_thread_id', 'main_thread_id')},
                'accepted': True, 'native_method': 'turn/start', 'transport': 'desktop-tool-output',
                'turn_id': {} if self.mode == 'malformed-id' else 'x' * 201 if self.mode == 'oversize-id' else 'synthetic-turn'}

    def history(self, request):
        self.history_reads.append(request)
        if self.history_mode == 'read-failed':
            raise OSError('Synthetic read failure')
        response = {key: request[key] for key in ('epoch', 'event_id', 'worker_thread_id', 'main_thread_id', 'payload_hash')}
        if self.history_mode == 'wrong-binding':
            return dict(response, event_id=uid(), found=True)
        if self.history_mode == 'missing':
            return dict(response, found=False, uncertain=True)
        envelope = dict(request['envelope'])
        if self.history_mode == 'wrong-output':
            envelope['text'] = 'Unrelated native item'
        return dict(response, found=True, native_item={'type': 'functionCallOutput', 'name': 'worker_event',
                    'namespace': 'cockdex', 'output': json.dumps(envelope)})


with tempfile.TemporaryDirectory(prefix='cockdex-worker-gateway-') as temporary:
    folder = Path(temporary)
    sessions = folder / 'codex' / 'sessions'
    sessions.mkdir(parents=True)
    started, rollout = folder / 'started.json', sessions / 'worker.jsonl'
    worker, main, regid = uid(), uid(), uid()
    secret = secrets.token_urlsafe(32)
    private_json(started, {'type': 'thread.started', 'thread_id': worker})
    private_json(rollout, {'type': 'session_meta', 'payload': {'id': worker, 'source': 'exec', 'originator': 'codex_exec'}})
    assert verify_executor_evidence(folder / 'codex', started, rollout) == worker
    rejects(lambda: verify_executor_evidence(folder / 'different', started, rollout), 'worker_rollout_outside_codex_home')
    wrong = sessions / 'wrong.jsonl'
    private_json(wrong, {'type': 'session_meta', 'payload': {'id': worker, 'source': 'vscode', 'originator': 'desktop'}})
    rejects(lambda: verify_executor_evidence(folder / 'codex', started, wrong), 'worker_executor_identity_mismatch')

    native = Native()
    database = folder / 'events.sqlite'
    store = WorkerEvents(database)
    gateway = WorkerGateway(store, native, folder / 'codex', folder / 'active.json')
    server = GatewayHTTP(gateway)
    listener = threading.Thread(target=server.serve_forever, daemon=True)
    listener.start()
    admin = dict(server.descriptor(), credential=server.admin_token)
    registration = {'thread_started_file': str(started), 'worker_rollout_file': str(rollout),
                    'main_thread_id': main, 'name': 'Isolated worker', 'registration_id': regid, 'credential': secret}
    def admin_call(path, body):
        return call_gateway(admin, path, body=body, credential=admin['credential'])
    def event_call(body):
        return call_gateway(admin, '/v1/events', body=body, registration=regid, credential=secret)
    try:
        result = admin_call('/v1/admin/register', registration)
        assert result['registration_id'] == regid and result['worker_thread_id'] == worker and result['main_thread_id'] == main
        assert admin_call('/v1/admin/register', registration) == result, 'Lost registration response retries the same durable plan'
        assert native.targets == [main, main]
        # A worker credential is never a supervisor credential, and no event
        # accepts source/target/name overrides.
        rejects(lambda: call_gateway(admin, '/v1/admin/register', body=registration, credential=secret), 'supervisor_credential_required')
        event = {'event_id': uid(), 'kind': 'completed', 'text': 'Synthetic result'}
        rejects(lambda: event_call(dict(event, main_thread_id=uid())), 'invalid_event_fields')
        rejects(lambda: event_call(dict(event, worker_thread_id=uid())), 'invalid_event_fields')
        assert rejects(lambda: event_call(dict(event, kind=[])), 'invalid_event_kind').status == 400
        rejects(lambda: call_gateway(admin, '/v1/events', body=event, registration=regid, credential='x' * 43), 'unauthorized')
        with ThreadPoolExecutor(max_workers=5) as pool:
            receipts = list(pool.map(lambda _: event_call(event), range(5)))
        assert all(item['state'] in {'submitted', 'accepted'} for item in receipts)
        accepted = event_call(event)
        assert accepted['state'] == 'accepted' and len(native.frames) == 1
        assert native.frames[0]['envelope']['worker_thread_id'] == worker
        assert native.frames[0]['envelope']['main_thread_id'] == main
        rejects(lambda: event_call(dict(event, text='Altered immutable event')), 'event_conflict')
        read = call_gateway(admin, '/v1/events/' + event['event_id'], registration=regid, credential=secret)
        assert read == accepted

        lost_http = {'event_id': uid(), 'kind': 'completed', 'text': 'Gateway response deliberately not read'}
        native_count = len(native.frames)
        disconnected = http.client.HTTPConnection('127.0.0.1', server.server_address[1], timeout=5)
        disconnected.request('POST', '/v1/events', json.dumps(lost_http),
                             {'Authorization': 'Bearer ' + secret, 'X-Cockdex-Registration': regid,
                              'Content-Type': 'application/json'})
        disconnected.close()  # No getresponse: accepted response is lost to the caller.
        deadline = time.monotonic() + 3
        while time.monotonic() < deadline:
            try:
                if store.receipt(regid, secret, lost_http['event_id'])['state'] == 'accepted':
                    break
            except Exception:
                pass
            time.sleep(.01)
        assert event_call(lost_http)['state'] == 'accepted' and len(native.frames) == native_count + 1

        native.mode = 'lost'
        uncertain = {'event_id': uid(), 'kind': 'blocked', 'text': 'Synthetic blocked result'}
        assert event_call(uncertain)['state'] == 'uncertain'
        count = len(native.frames)
        assert event_call(uncertain)['state'] == 'uncertain' and len(native.frames) == count
        native.mode = 'wrong-receipt'
        mismatch = {'event_id': uid(), 'kind': 'failed', 'text': 'Synthetic failed result'}
        assert event_call(mismatch)['state'] == 'uncertain', 'Unbound native acknowledgment is not acceptance'
        for native_mode in ('malformed-id', 'oversize-id'):
            native.mode = native_mode
            malformed = {'event_id': uid(), 'kind': 'completed', 'text': 'Malformed optional native acknowledgment'}
            result = event_call(malformed)
            assert result['state'] == 'uncertain' and 'native_receipt' not in result
            native_count = len(native.frames)
            assert event_call(malformed)['state'] == 'uncertain' and len(native.frames) == native_count

        native.mode = 'lost'
        recoverable = {'event_id': uid(), 'kind': 'completed', 'text': 'Read-only reconciliation fixture'}
        assert event_call(recoverable)['state'] == 'uncertain'
        native_count = len(native.frames)
        repair = {'event_id': recoverable['event_id']}
        rejects(lambda: call_gateway(admin, '/v1/admin/reconcile', body=repair, credential=secret), 'supervisor_credential_required')
        assert not native.history_reads
        for history_mode in ('missing', 'read-failed', 'wrong-binding', 'wrong-output'):
            native.history_mode = history_mode
            observation = admin_call('/v1/admin/reconcile', repair)
            assert observation['state'] == 'uncertain' and len(native.frames) == native_count
        native.history_mode = 'found'
        observation = admin_call('/v1/admin/reconcile', repair)
        assert observation['state'] == 'accepted' and observation['reconciliation']['state'] == 'matched_native_output'
        assert len(native.frames) == native_count, 'Reconciliation only reads; never claims/replays'
        native.supported = False
        queued = {'event_id': uid(), 'kind': 'completed', 'text': 'Wait for new owner capability'}
        assert event_call(queued)['state'] == 'queued'
        count = len(native.frames)
        gateway.drain()
        assert len(native.frames) == count, 'Old helper cannot get an event dispatch'

        # Browser and cross-site requests are rejected before any worker write.
        connection = http.client.HTTPConnection('127.0.0.1', server.server_address[1], timeout=5)
        connection.request('POST', '/v1/events', json.dumps({'event_id': uid(), 'kind': 'completed', 'text': 'x'}),
                           {'Authorization': 'Bearer ' + secret, 'X-Cockdex-Registration': regid,
                            'Content-Type': 'application/json', 'Origin': 'https://untrusted.invalid'})
        response = connection.getresponse()
        assert response.status == 403 and json.loads(response.read())['error'] == 'local_client_required'
        connection.close()
        assert len(native.frames) == count
    finally:
        server.shutdown()
        server.server_close()
        listener.join(timeout=5)
        store.close()

    # Actual WAL restart recovery: accepted/uncertain keys are never replayed.
    with WorkerEvents(database) as restarted:
        native.supported, native.mode = True, 'accept'
        recovered = WorkerGateway(restarted, native, folder / 'codex', folder / 'active.json')
        count = len(native.frames)
        recovered.drain()
        assert len(native.frames) == count + 1, 'Only never-attempted queued event recovers'
        assert restarted.receipt(regid, secret, queued['event_id'])['state'] == 'accepted'
        assert restarted.receipt(regid, secret, uncertain['event_id'])['state'] == 'uncertain'
        assert restarted.receipt(regid, secret, event['event_id'])['state'] == 'accepted'

    # CLI persists the UUID/event before send and refuses to overwrite it.
    specification = importlib.util.spec_from_file_location('cockdex_worker_cli', ROOT / 'scripts' / 'cockdex-worker.py')
    cli = importlib.util.module_from_spec(specification)
    specification.loader.exec_module(cli)
    actual_rollout = sessions / ('rollout-2026-12-12T00-00-00-' + worker + '.jsonl')
    actual_rollout.write_bytes(rollout.read_bytes())
    stdout_jsonl = folder / 'executor.stdout.jsonl'
    stdout_jsonl.write_text(json.dumps({'type': 'thread.started', 'thread_id': worker}) + '\n' +
                            json.dumps({'type': 'turn.completed', 'usage': {}}) + '\n', encoding='utf-8')
    captured_started, evidence_path = folder / 'captured.started.json', folder / 'worker.evidence.json'
    capture_command = ['--codex-home', str(folder / 'codex'), 'capture', '--exec-jsonl', str(stdout_jsonl),
                       '--thread-started-file', str(captured_started), '--evidence-file', str(evidence_path)]
    assert cli.main(capture_command) == 0
    assert cli.main(capture_command) == 0
    assert read_json_file(evidence_path)['worker_rollout_file'] == str(actual_rollout)
    assert read_json_file(captured_started) == {'type': 'thread.started', 'thread_id': worker}
    stdout_jsonl.write_text(json.dumps({'type': 'thread.started', 'thread_id': worker}) + '\n' +
                            json.dumps({'type': 'thread.started', 'thread_id': uid()}) + '\n', encoding='utf-8')
    assert cli.main(capture_command) == 2, 'Ambiguous stdout cannot register another worker'
    text_file, event_file = folder / 'text.txt', folder / 'prepared.json'
    text_file.write_text('Synthetic CLI result', encoding='utf-8')
    assert cli.main(['prepare', '--kind', 'completed', '--text-file', str(text_file), '--event-file', str(event_file)]) == 0
    saved = read_json_file(event_file)
    assert saved['kind'] == 'completed' and saved['text'] == 'Synthetic CLI result'
    assert cli.main(['prepare', '--kind', 'failed', '--text-file', str(text_file), '--event-file', str(event_file)]) == 2
    assert read_json_file(event_file) == saved

    # Exercise the documented CLI end-to-end against the actual HTTP/WAL
    # gateway, but an isolated native transport, not an existing human chat.
    with WorkerEvents(database) as cli_store:
        cli_gateway = WorkerGateway(cli_store, native, folder / 'codex', folder / 'active.json')
        cli_server = GatewayHTTP(cli_gateway)
        cli_listener = threading.Thread(target=cli_server.serve_forever, daemon=True)
        cli_listener.start()
        private_json(folder / 'active.json', cli_server.descriptor())
        private_json(folder / 'supervisor.json', dict(cli_server.descriptor(), credential=cli_server.admin_token))
        credentials = folder / 'worker.credentials.json'
        private_json(credentials, {'protocol': 1, 'registration_id': regid, 'credential': secret,
                     'worker_thread_id': worker, 'main_thread_id': main, 'name': 'Isolated worker',
                     'gateway_registry': str(folder / 'active.json')})
        try:
            command = ['--state-dir', str(folder), '--codex-home', str(folder / 'codex'), 'register',
                       '--thread-started-file', str(started), '--worker-rollout-file', str(rollout),
                       '--main-thread-id', main, '--name', 'Isolated worker', '--credentials', str(credentials)]
            assert cli.main(command) == 0
            assert cli.main(command) == 0
            native_count = len(native.frames)
            send = ['send', '--credentials', str(credentials), '--event-file', str(event_file)]
            assert cli.main(send) == 0
            assert cli.main(send) == 0
            assert len(native.frames) == native_count + 1
            assert cli.main(['receipt', '--credentials', str(credentials), '--event-file', str(event_file)]) == 0
            durable_receipt = read_json_file(str(event_file) + '.receipt.json')
            assert durable_receipt['event_id'] == saved['event_id'] and durable_receipt['state'] == 'accepted'
            repair_file = folder / 'uncertain.event.json'
            private_json(repair_file, uncertain)
            count = len(native.frames)
            native.history_mode = 'missing'
            recovery = ['--state-dir', str(folder), 'reconcile', '--event-file', str(repair_file)]
            assert cli.main(recovery) == 0
            assert read_json_file(str(repair_file) + '.receipt.json')['state'] == 'uncertain'
            native.history_mode = 'found'
            assert cli.main(recovery) == 0
            assert read_json_file(str(repair_file) + '.receipt.json')['state'] == 'accepted'
            assert len(native.frames) == count
        finally:
            cli_server.shutdown()
            cli_server.server_close()
            cli_listener.join(timeout=5)

    class OldOwner:
        def features(self):
            return {'alive': True, 'epoch': 'old-owner'}
        def _call(self, *args):
            raise AssertionError('Old owner must never get the new worker endpoint')
    rejects(lambda: WorkerRelayTransport(OldOwner()).target(main), 'relay_worker_capability_unavailable')

    # Connect the actual gateway adapter to actual authenticated Relay HTTP,
    # preserving the protocol contract across both transport layers.
    from desktop_relay import Relay, RelayAdapter, RelayHTTP
    relay_frames = []
    owner = None
    native_reject = [False]
    native_disconnect, persisted_outputs = [False], []
    def native_wire(raw):
        frame = json.loads(raw)
        relay_frames.append(frame)
        if frame['method'] == 'thread/read':
            response = {'thread': {'id': main, 'modelProvider': 'fixture-provider', 'originator': 'Codex Desktop', 'source': 'vscode', 'status': {'type': 'idle'}}}
            assert frame['params']['includeTurns'] is False
        elif frame['method'] == 'thread/items/list':
            assert frame['params'] == {'threadId': main, 'limit': 100, 'sortDirection': 'desc'}
            response = {'data': [{'turnId': 'integrated-native-turn', 'item': value}
                                 for value in persisted_outputs], 'nextCursor': None}
        else:
            assert frame['method'] == 'turn/start' and frame['params']['input'] == []
            assert set(frame['params']) == {'threadId', 'input', 'toolOutput'}
            assert frame['params']['toolOutput']['namespace'] == 'cockdex'
            assert frame['params']['toolOutput']['name'] == 'worker_event'
            if native_reject[0]:
                owner.observe({'id': frame['id'], 'error': {'code': -32000, 'message': 'Synthetic explicit rejection'}})
                return
            persisted_outputs.append({'id': 'native-item-' + str(len(persisted_outputs)),
                                      'type': 'functionCallOutput', 'name': 'worker_event', 'namespace': 'cockdex',
                                      'output': frame['params']['toolOutput']['output']})
            if native_disconnect[0]:
                raise OSError('Synthetic native ACK lost after persistence')
            response = {'turn': {'id': 'integrated-native-turn', 'status': 'inProgress'}}
        owner.observe({'id': frame['id'], 'result': response})
    owner = Relay(native_wire, worker_events=True, worker_provider_reader=verified_route)
    owner_http = RelayHTTP(owner, 'b' * 64)
    owner_listener = threading.Thread(target=owner_http.serve_forever, daemon=True)
    owner_listener.start()
    relay_registry = folder / 'native-owner.json'
    private_json(relay_registry, {'schemaVersion': 1, 'epoch': owner.epoch,
                                'url': owner_http.origin, 'token': 'b' * 64})
    try:
        with WorkerEvents(database) as integrated_store:
            integrated = WorkerGateway(integrated_store, WorkerRelayTransport(RelayAdapter(relay_registry)),
                                       folder / 'codex', folder / 'active.json')
            assert integrated.relay.target(main)['ready'] is True
            actual = {'event_id': uid(), 'kind': 'completed', 'text': 'Integration fixture output'}
            owner.worker_event_relay.provider_reader = None
            held = integrated.submit(regid, secret, actual)
            assert held['state'] == 'queued' and held['no_dispatch'] is True
            assert held['reason'] == 'provider_history_preflight_unavailable'
            def unsupported_route(target, epoch, provider):
                proof = verified_route(target, epoch, provider)
                proof['provider_history'].update(route_kind='cockpit_codex_local_access',
                                                 evidence='authenticated_provider_connection')
                return proof
            owner.worker_event_relay.provider_reader = unsupported_route
            held = integrated.submit(regid, secret, actual)
            assert held['state'] == 'queued' and held['reason'] == 'provider_history_incompatible'
            assert all(frame['method'] == 'thread/read' for frame in relay_frames)
            owner.worker_event_relay.provider_reader = verified_route
            assert integrated.submit(regid, secret, actual)['state'] == 'accepted'
            assert len(persisted_outputs) == 1
            native_count = len(relay_frames)
            assert integrated.submit(regid, secret, actual)['state'] == 'accepted'
            assert len(relay_frames) == native_count
            native_reject[0] = True
            rejection = {'event_id': uid(), 'kind': 'failed', 'text': 'Explicit rejection fixture'}
            receipt = integrated.submit(regid, secret, rejection)
            assert receipt['state'] == 'error' and receipt['error_code'] == 'native_rejected'
            native_count = len(relay_frames)
            assert integrated.submit(regid, secret, rejection)['state'] == 'error'
            assert len(relay_frames) == native_count
            native_reject[0], native_disconnect[0] = False, True
            lost = {'event_id': uid(), 'kind': 'completed', 'text': 'Exact native wrapper recovery'}
            assert integrated.submit(regid, secret, lost)['state'] == 'uncertain'
            native_disconnect[0] = False
            before = len(relay_frames)
            repaired = integrated.reconcile(lost['event_id'])
            assert repaired['state'] == 'accepted' and repaired['reconciliation']['state'] == 'matched_native_output'
            assert [frame['method'] for frame in relay_frames[before:]] == ['thread/read', 'thread/items/list']
    finally:
        owner_http.shutdown()
        owner_http.server_close()
        owner_listener.join(timeout=5)

print('PASS worker gateway: verified registration, durable prepare, real HTTP/WAL duplicate/restart recovery, old-cap guard, uncertain no replay, authority separation')
