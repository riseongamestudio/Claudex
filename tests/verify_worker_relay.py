"""Opt-in worker Relay protocol fixture; no real chat, model or policy is touched."""
import copy
import json
from pathlib import Path
import sys
import tempfile
import threading
import uuid
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'app'))
from desktop_relay import Relay, RelayAdapter, RelayError, RelayHTTP
from worker_events import envelope_hash, tool_output_params
import desktop_relay
from worker_relay import verify_worker_engine

MAIN, WORKER, REGISTRATION, OTHER = [str(uuid.uuid4()) for _ in range(4)]


def body(relay):
    envelope = {'schema_version': 1, 'event_id': str(uuid.uuid4()), 'registration_id': REGISTRATION,
                'worker_thread_id': WORKER, 'main_thread_id': MAIN, 'kind': 'completed',
                'text': 'Fixture worker output\nLiteral Unicode: Tiếng Việt', 'created_at': 1797062400.25}
    return {'epoch': relay.epoch, 'event_id': envelope['event_id'], 'worker_thread_id': WORKER,
            'main_thread_id': MAIN, 'payload_hash': envelope_hash(envelope), 'envelope': envelope}


def verified_route(target, epoch, provider):
    assert provider == 'fixture-provider'
    return {'epoch': epoch, 'main_thread_id': target, 'model_provider_id': provider,
            'provider_history': {'protocol': 1, 'provider_id': provider,
                'route_kind': 'other', 'evidence': 'native_thread_effective_provider'}}


def fixture(status='idle', fail=None, child=False, target_mismatch=False):
    frames, queued, started = [], [], []
    relay = None
    def write(raw):
        frame = json.loads(raw);frames.append(frame)
        assert set(frame['params']) in ({'threadId', 'includeTurns'}, {'threadId', 'input', 'toolOutput'}, {'threadId','limit','sortDirection'}, {'threadId','limit','sortDirection','cursor'})
        if frame['method'] == 'thread/read':
            result = {'thread': {'id': OTHER if target_mismatch else frame['params']['threadId'],
                                'status': {'type': status}, 'originator': 'Codex Desktop', 'modelProvider': 'fixture-provider',
                                'source': 'vscode', 'parentThreadId': OTHER if child else None}}
        elif frame['method'] == 'thread/items/list':
            result = {'data': [], 'nextCursor': None}
        else:
            assert frame['method'] == 'turn/start'
            params = frame['params'];assert params['input'] == []
            assert params['toolOutput']['name'] == 'worker_event' and params['toolOutput']['namespace'] == 'cockdex'
            event = json.loads(params['toolOutput']['output'])
            assert params == tool_output_params(event), 'Exact shared canonical tool-output wire'
            assert params['threadId'] == MAIN and event['worker_thread_id'] == WORKER
            if fail == 'disconnect': raise OSError('Synthetic transport loss after native dispatch')
            if fail == 'oversize':
                raw = ('{"id":' + json.dumps(frame['id']) + ',"result":{"large":"').encode()
                assert relay.suppress_internal_chunk(raw, parse=False)
                return
            if fail == 'reject':
                relay.observe({'id': frame['id'], 'error': {'message': 'Synthetic native rejection'}});return
            if fail == 'malformed': result = {}
            else:
                # Separate fake-engine behavior for documented idle/start vs active/queue.
                (queued if status == 'active' else started).append(event)
                result = {'turn': {'id': 'existing-turn' if status == 'active' else 'new-turn', 'status': 'inProgress'}}
        relay.observe({'id': frame['id'], 'result': result})
    relay = Relay(write, worker_events=True, worker_provider_reader=verified_route)
    return relay, frames, queued, started


def rejected(call, *, no_dispatch=False, native_rejected=False):
    try: call()
    except RelayError as error:
        assert getattr(error, 'no_dispatch', False) is no_dispatch
        assert getattr(error, 'native_rejected', False) is native_rejected
        assert getattr(error, 'delivery_rejected', False) is (no_dispatch or native_rejected)
        return error
    raise AssertionError('Expected worker event refusal')


assert 'worker_events' not in Relay(lambda _: None).snapshot(), '020/default Relay never advertises unfinished worker support'
for status in ('idle', 'active'):
    relay, frames, queued, started = fixture(status)
    caps = relay.snapshot();assert caps['worker_events'] is True and caps['worker_events_protocol'] == 1 and caps['worker_tool_output'] is True
    request = body(relay)
    result = relay.worker_event_relay.submit(request)
    assert result['accepted'] is True and result['native_method'] == 'turn/start' and result['transport'] == 'desktop-tool-output'
    assert result['event_id'] == request['event_id'] and result['epoch'] == relay.epoch
    assert result['turn_id'] == ('existing-turn' if status == 'active' else 'new-turn')
    assert bool(queued) is (status == 'active') and bool(started) is (status == 'idle')
    assert [frame['method'] for frame in frames] == ['thread/read', 'turn/start']
    assert relay.worker_event_relay.submit(request) == result and len(frames) == 2
    conflict = copy.deepcopy(request);conflict['envelope']['text'] += 'changed';conflict['payload_hash'] = envelope_hash(conflict['envelope'])
    rejected(lambda: relay.worker_event_relay.submit(conflict), no_dispatch=True)

for options in ({'status': 'notLoaded'}, {'child': True}, {'target_mismatch': True}):
    relay, frames, _, _ = fixture(**options)
    rejected(lambda: relay.worker_event_relay.submit(body(relay)), no_dispatch=True)
    assert not any(frame['method'] != 'thread/read' for frame in frames), 'No resume or borrowed-context fallback'

relay, frames, _, _ = fixture()
request = body(relay)
for changed in ({**request, 'epoch': 'other-owner'}, {**request, 'main_thread_id': OTHER},
                {**request, 'payload_hash': '0' * 64}, {**request, 'input': []}):
    rejected(lambda: relay.worker_event_relay.submit(changed), no_dispatch=True)
assert not frames
invalid = copy.deepcopy(request);invalid['envelope']['kind'] = []
rejected(lambda: relay.worker_event_relay.submit(invalid), no_dispatch=True)

for fail in ('disconnect', 'malformed', 'oversize', 'reject'):
    relay, frames, _, _ = fixture(fail=fail);request = body(relay)
    error = rejected(lambda: relay.worker_event_relay.submit(request), native_rejected=fail == 'reject')
    assert error.status == (409 if fail == 'reject' else 504)
    if fail != 'reject':
        before = len(frames);rejected(lambda: relay.worker_event_relay.submit(request));assert len(frames) == before


def http_fixture(enabled):
    relay, frames, _, _ = fixture()
    if not enabled: relay.worker_event_relay = None
    server = RelayHTTP(relay, 'a' * 64)
    thread = threading.Thread(target=server.serve_forever, daemon=True);thread.start()
    try:
        with tempfile.TemporaryDirectory() as directory:
            registry = Path(directory) / 'fixture-registry.json'
            registry.write_text(json.dumps({'schemaVersion': 1, 'url': 'http://127.0.0.1:' + str(server.server_address[1]),
                                           'token': 'a' * 64, 'epoch': relay.epoch}))
            adapter = RelayAdapter(registry)
            assert adapter.features().get('worker_events') is (True if enabled else None)
            if enabled:
                ready = adapter._call('/v1/worker/target', {'epoch': relay.epoch, 'main_thread_id': MAIN})
                assert ready['ready'] and [frame['method'] for frame in frames] == ['thread/read']
                result = adapter._call('/v1/worker/event', body(relay));assert result['accepted']
                unresolved = adapter._call('/v1/worker/history', body(relay));assert unresolved['found'] is False and unresolved['uncertain'] is True
                rejected(lambda: adapter._call('/v1/worker/event', {'epoch': 'wrong'}), no_dispatch=True)
            else:
                rejected(lambda: adapter._call('/v1/worker/event', body(relay)), no_dispatch=True)
                rejected(lambda: adapter._call('/v1/worker/history', body(relay)), no_dispatch=True)
                assert not frames
    finally:
        server.shutdown();server.server_close();thread.join(3)


http_fixture(False);http_fixture(True)


def history_fixture(shape='wrapped', fail=None):
    frames = []
    relay = None
    request = None
    def write(raw):
        frame = json.loads(raw);frames.append(frame)
        assert frame['method'] in {'thread/read', 'thread/items/list'}, 'Recovery never starts/steers/resumes a turn'
        assert frame['params']['threadId'] == MAIN
        if frame['method'] == 'thread/read':
            # A huge-Main fixture would exceed8MiB if full history were requested.
            assert frame['params']['includeTurns'] is False, 'Never load unbounded native history'
            thread = {'id': OTHER if fail == 'wrong-target' else MAIN, 'status': {'type': 'idle'},
                      'originator': 'Codex Desktop', 'source': 'vscode'}
            result = {'thread': thread}
        else:
            assert frame['params']['limit'] == 100 and frame['params']['sortDirection'] == 'desc'
            if fail == 'oversize':
                assert relay.suppress_internal_chunk(('{"id":'+json.dumps(frame['id'])+',"result":{').encode(), parse=False);return
            if fail == 'read':
                relay.observe({'id': frame['id'], 'error': {'message': 'Synthetic native read unavailable'}});return
            item = {'id': 'exact-native-item', 'type': 'functionCallOutput', 'namespace': 'cockdex',
                    'name': 'worker_event', 'output': tool_output_params(request['envelope'])['toolOutput']['output']}
            if fail == 'wrong-event':
                event = copy.deepcopy(request['envelope']);event['event_id'] = str(uuid.uuid4())
                item['output'] = tool_output_params(event)['toolOutput']['output']
            if fail == 'wrong-namespace': item['namespace'] = 'unrelated'
            if fail == 'duplicate-json': item['output'] = item['output'].replace('"schema_version":1', '"schema_version":1,"schema_version":1')
            entry = {'turnId': 'history-turn', 'startedAtMs': 1, 'completedAtMs': 2, 'item': item}
            if shape == 'direct': entry = item
            elif shape == 'missing-wrapper-turn': entry = {'item': item}
            elif shape == 'quoted': entry = {'type': 'agentMessage', 'turnId': 'history-turn', 'text': json.dumps(item), 'item': item}
            private = {'turnId': 'private-turn', 'item': {'id': 'private', 'type': 'agentMessage', 'text': 'OTHER-HISTORY-SECRET'}}
            result = {'data': [private, entry], 'nextCursor': None}
            if shape == 'second-page' and not frame['params'].get('cursor'):
                result = {'data': [private], 'nextCursor': 'second-page-cursor'}
            if fail in {'pages', 'stalled'}:
                result = {'data': [private] * 100, 'nextCursor': 'same' if fail == 'stalled' else 'next-' + str(len(frames))}
        relay.observe({'id': frame['id'], 'result': result})
    relay = Relay(write, worker_events=True);request = body(relay)
    return relay, request, frames


for shape in ('wrapped', 'second-page', 'direct', 'missing-wrapper-turn', 'quoted'):
    relay, request, frames = history_fixture(shape)
    result = relay.worker_event_relay.history(request)
    assert result['found'] is (shape in {'wrapped', 'second-page'})
    assert result['uncertain'] is not result['found']
    assert 'OTHER-HISTORY-SECRET' not in json.dumps(result)
    if result['found']:
        assert result['native_item']['id'] == 'exact-native-item' and result['turn_id'] == 'history-turn'
        assert result['payload_hash'] == request['payload_hash']
    else: assert 'native_item' not in result
    assert not relay.worker_event_relay.operations, 'Read-only recovery never mutates dispatch tombstones'
    assert len(frames) == (3 if shape == 'second-page' else 2)
for fail in ('oversize', 'read', 'wrong-target', 'wrong-event', 'wrong-namespace', 'duplicate-json', 'pages', 'stalled'):
    relay, request, frames = history_fixture(fail=fail)
    result = relay.worker_event_relay.history(request)
    assert result['found'] is False and result['uncertain'] is True and 'native_item' not in result
    assert 'OTHER-HISTORY-SECRET' not in json.dumps(result)
    if fail == 'pages': assert len(frames) == 5 and result['reason'] == 'history_budget_exhausted'
    if fail == 'stalled': assert len(frames) == 3 and result['reason'] == 'history_cursor_unavailable'
relay, request, frames = history_fixture()
rejected(lambda: relay.worker_event_relay.history({**request, 'main_thread_id': OTHER}), no_dispatch=True)
rejected(lambda: relay.worker_event_relay.history({**request, 'event_id': str(uuid.uuid4())}), no_dispatch=True)
assert not frames, 'Wrong target/event binding never reads another history'
from types import SimpleNamespace
clock = iter([0, 7])
with patch('worker_relay.time', SimpleNamespace(monotonic=lambda: next(clock))):
    result = relay.worker_event_relay.history(request)
    assert result['found'] is False and result['reason'] == 'history_budget_exhausted' and len(frames) == 1

# The real generated2770 schema and reviewed baseline must agree on toolOutput.
from engine_compatibility import CompatibilityError, validate_schema
base = Path(__file__).resolve().parents[1]
baseline = json.loads((base / 'app/relay-protocol-contract.json').read_text())
expected = baseline['documents']['v2/TurnStartParams.json']
projection = json.loads((base / 'tests/fixtures/worker-tool-output-2770.json').read_text())
generated = projection['schema']
assert {'input', 'threadId'} <= set(projection['turnStartRequired'])
# This retained audit was generated without --experimental, so only compare the
# worker feature here. Runtime verify_bundled_upgrade regenerates experimental
# schemas and checks the entire reviewed contract before enabling the flag.
validate_schema({'properties': {'toolOutput': expected['properties']['toolOutput']}, 'definitions': expected['definitions']},
                generated, 'outgoing')
with patch('engine_compatibility.verify_bundled_upgrade', return_value={'schemaCompatible': True, 'workerProtocolCompatible': True}) as check:
    assert verify_worker_engine('fixture-engine')['workerToolOutput'] is True
    assert check.call_count == 1
    assert Path(check.call_args.kwargs['extra_contract_path']).name == 'worker-relay-protocol-contract.json'
with tempfile.TemporaryDirectory() as directory:
    contract = Path(directory) / 'bad-contract.json'
    bad = copy.deepcopy(baseline);bad['documents']['v2/TurnStartParams.json']['properties'].pop('toolOutput')
    contract.write_text(json.dumps(bad))
    try: verify_worker_engine('fixture-engine', contract)
    except CompatibilityError: pass
    else: raise AssertionError('Absent toolOutput must reject before engine use')
    plan = Path(directory) / 'review.json'
    document = {'schemaVersion': 1, 'enabled': True, 'reviewed': True, 'engine': sys.executable,
                'gates': {key: True for key in desktop_relay.GATES}}
    for flag in ('omitted', False, True, None, 1, 'true'):
        value = copy.deepcopy(document)
        if flag != 'omitted': value['workerEventsEnabled'] = flag
        plan.write_text(json.dumps(value))
        if flag not in ('omitted', False, True) or type(flag) is int:
            rejected(lambda: desktop_relay.reviewed_plan_document(plan))
            continue
        desktop_relay.reviewed_plan_document(plan)
        with patch.object(desktop_relay, 'load_current_plan', return_value=value), patch.object(desktop_relay, 'run_relay', return_value=0) as run, patch('worker_relay.verify_worker_engine', return_value={'workerToolOutput': True}) as verify:
            assert desktop_relay.main(['--plan', str(plan), 'app-server']) == 0
            assert run.call_args.kwargs['worker_events'] is (flag is True)
            assert verify.call_count == int(flag is True)
print('PASS opt-in worker Relay: default cap absent, exact toolOutput/schema/hash/identity, idle/start vs active/queue fixtures, read-only target, dedup/uncertainty and typed rejection over authenticated HTTP')


# Native owner must reject direct writes even if an older gateway skipped its check.
for bad in (None, lambda *args: {}, lambda *args: 1 / 0,
            lambda *args: dict(verified_route(*args), epoch='stale'),
            lambda *args: dict(verified_route(*args), main_thread_id=OTHER),
            lambda *args: dict(verified_route(*args), model_provider_id='foreign')):
    relay, frames, _, _ = fixture()
    relay.worker_event_relay.provider_reader = bad
    rejected(lambda: relay.worker_event_relay.submit(body(relay)), no_dispatch=True)
    assert [frame['method'] for frame in frames] == ['thread/read']

for supported in (False, True):
    relay, frames, _, _ = fixture()
    def connection(target, epoch, provider):
        proof = verified_route(target, epoch, provider)
        proof['provider_history'].update(route_kind='cockpit_codex_local_access',
            evidence='authenticated_provider_capability', token='never-forward-this',
            capabilities={'protocol': 1, 'account_rebuild': supported,
                          'standalone_host_results': ['cockdex.worker_event', 'private-detail']})
        return proof
    owner = relay.worker_event_relay
    owner.provider_reader = connection
    metadata = owner.validate_target({'epoch': relay.epoch, 'main_thread_id': MAIN})
    assert 'never-forward-this' not in json.dumps(metadata) and 'private-detail' not in json.dumps(metadata)
    if supported:
        # The provider loses support between gateway preflight and the final owner check.
        request = body(relay)
        supported = False
        rejected(lambda: owner.submit(request), no_dispatch=True)
        assert all(frame['method'] == 'thread/read' for frame in frames)
        supported = True
        assert owner.submit(request)['accepted'] is True
        assert sum(frame['method'] == 'turn/start' for frame in frames) == 1
    else:
        rejected(lambda: owner.submit(body(relay)), no_dispatch=True)
        assert all(frame['method'] == 'thread/read' for frame in frames)
print('PASS owner-bound provider proof, final recheck, redaction, stale/foreign/unknown no-dispatch')
