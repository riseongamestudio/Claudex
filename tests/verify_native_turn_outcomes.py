"""Native failures must remain visible and can never become successful task alerts."""
import hashlib
import importlib.util
import json
from pathlib import Path
import struct
import sys
import tempfile
import time
import uuid
from types import SimpleNamespace

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'app'))
spec = importlib.util.spec_from_file_location('native_outcome_test', ROOT / 'app/server.py')
m = importlib.util.module_from_spec(spec)
spec.loader.exec_module(m)
from control import Controller
from external_control import ExternalControl
from pet_notifications import ActivityLedger
from terminal_records import project_terminal


def event(kind, turn='one', **values):
    return {'timestamp': '2026-12-12T18:39:17.962Z', 'type': 'event_msg',
            'payload': {'type': kind, 'turn_id': turn, **values}}


def session(folder, rows):
    p = Path(folder) / ('rollout-' + str(uuid.uuid4()) + '.jsonl')
    p.write_bytes(b''.join((json.dumps(row, ensure_ascii=False) + '\n').encode() for row in rows))
    result = m.Session(p, p.stat())
    result.read(p.stat())
    return result


failure = event('task_complete', error={'message': 'You’ve hit your usage limit. Try again at 5:56 AM.',
                                      'codex_error_info': 'usage_limit_exceeded'}, last_agent_message=None)
with tempfile.TemporaryDirectory() as temp:
    s = session(temp, [event('task_started', 'old'), event('task_complete', 'old', last_agent_message='Prior successful answer'),
                       event('task_started'), failure])
    for locks in (None, set(), {s.id}):
        row = s.summary(time.time(), locks)
        assert row['status'] == 'failed' and row['turn_status'] == 'failed'
        assert row['turn_error']['code'] == 'usage_limit_exceeded'
    assert s.last_assistant == 'Prior successful answer' and not s.completed and s.completion is None
    assert len(s.completions) == 1 and s.completions[0]['turn_id'] == 'old'
    assert s.timeline[-1]['kind'] == 'error' and 'usage limit' in s.timeline[-1]['text']
    units = m.Monitor().rendered_units(s, enrich_sources=False)
    assert units[-1]['kind'] == 'error' and units[-1]['code'] == 'usage_limit_exceeded'
    assert not any(unit['kind'] == 'live' for unit in units)
    ledger = ActivityLedger(temp)
    assert ledger.observe([{'id': s.id, 'status': 'running'}])[0]['status'] == 'running'
    assert ledger.observe([row])[0]['status'] == 'blocked'
    cache = m.SessionCache(Path(temp) / 'cache')
    cache.save(s, s.path.stat())
    warm = cache.load(s.path, s.path.stat())
    assert warm and warm.turn_error == s.turn_error and warm.completions == s.completions
    assert warm.summary(time.time(), {s.id})['status'] == 'failed'
    # A v4 checkpoint may contain invented success events; it cannot be trusted.
    p = cache.path(s.path)
    blob = p.read_bytes(); size = struct.unpack('<I', blob[40:44])[0]
    data = json.loads(blob[44:44 + size]); data['version'] = 4
    metadata = json.dumps(data).encode()
    body = struct.pack('<I', len(metadata)) + metadata + blob[44 + size:]
    p.write_bytes(cache.MAGIC + hashlib.sha256(body).digest() + body)
    assert cache.load(s.path, s.path.stat()) is None
    # A late old completion and duplicate success must not erase the failure.
    s.consume(event('task_complete', 'old'))
    s.consume(event('task_complete'))
    assert s.turn_status == 'failed' and len(s.completions) == 1
    s.consume(event('task_started', 'recovery'))
    assert s.turn_error is None and s.summary(time.time(), {s.id})['status'] == 'running'
    s.consume(event('task_complete', 'recovery', last_agent_message='Recovered'))
    assert s.turn_status == 'completed' and len(s.completions) == 2
    assert s.completions[-1]['body'] == 'Recovered'
    for kind, values, outcome in [('turn_aborted', {}, 'cancelled'), ('task_complete', {'status': 'interrupted'}, 'cancelled'),
                                   ('task_complete', {'status': 'blocked'}, 'blocked'), ('task_failed', {}, 'failed'),
                                   ('task_complete', {'status': 'failed'}, 'failed'),
                                   ('task_complete', {'status': 'completed', 'error': {'message': 'Failed'}}, 'failed')]:
        attempt = session(temp, [event('task_started'), event(kind, **values)])
        assert attempt.summary(time.time(), {attempt.id})['status'] == outcome
        assert not attempt.completed and not attempt.completions
    # No stale answer may be reused for an empty successful turn either.
    s.consume(event('task_started', 'empty')); s.consume(event('task_complete', 'empty'))
    assert s.completions[-1]['body'] == ''
    # Initial authoritative catch-up cannot push completion alerts mid-replay.
    s.originator, s.source = 'Codex Desktop', 'vscode'
    old_files = m.MONITOR.files
    m.MONITOR.files = {s.path: s}
    try:
        s.caught_up = False
        assert s.summary(time.time(), set())['status'] == 'loading'
        assert m.completed_tasks() == []
        s.caught_up = True
    finally:
        m.MONITOR.files = old_files
    # Oversized last_agent_message must not hide trailing terminal error metadata.
    giant = event('task_complete', last_agent_message='opaque' * (m.MAX_LINE // 6 + 20), error=failure['payload']['error'])
    huge = session(temp, [event('task_started'), giant])
    assert huge.turn_status == 'failed' and huge.turn_error['code'] == 'usage_limit_exceeded'
    replay, _, _ = huge.history()
    assert replay.timeline[-1]['kind'] == 'error'
    assert len(huge.timeline[-1]['text']) < 200 and huge.skipped == 1
    # Invalid oversized JSON/duplicate retained metadata never gets projected.
    for raw in (b'{"type":"event_msg","payload":{"type":"task_complete","error":{}}} trailing',
                b'{"type":"event_msg","payload":{"type":"task_complete","error":{},"error":null}}'):
        bad = Path(temp) / 'bad.json'; bad.write_bytes(raw)
        with bad.open('rb') as stream:
            assert project_terminal(stream, 0, len(raw)) is None

    notices = []
    notifier = SimpleNamespace(show_completed=lambda *args: notices.append(args))
    rows = []
    external = ExternalControl(temp, temp, 'unused.exe', lambda _: {}, notifier=notifier,
                               completion_reader=lambda: rows)
    for status in ('failed', 'blocked', 'cancelled', None):
        rows.append({'thread_id': s.id, 'turn_id': str(status), 'at': time.time(), 'title': 'Task', 'body': 'No', 'status': status})
    external.notify_completed()
    assert notices == []
    rows.append({'thread_id': s.id, 'turn_id': 'yes', 'at': time.time(), 'title': 'Task', 'body': 'Yes', 'status': 'completed'})
    external.notify_completed(); external.notify_completed()
    assert len(notices) == 1 and notices[0][-1] == 'Yes'
    # Managed transport path applies the same error-over-completed precedence.
    controller = Controller(temp, temp, notifier=notifier)
    controller._release_idle = lambda *args: None
    connection = controller.connection = object()
    controller.threads[s.id] = {'id': s.id, 'title': 'Task', 'status': 'running', 'turn_id': 'managed', 'messages': []}
    controller._event(connection, {'method': 'turn/completed', 'params': {'threadId': s.id,
                       'turn': {'id': 'managed', 'status': 'completed', 'error': failure['payload']['error']}}})
    assert controller.threads[s.id]['status'] == 'failed' and len(notices) == 1
    assert controller.threads[s.id]['turn_error']['code'] == 'usage_limit_exceeded'

print('PASS native outcomes: failure/cancel/blocked, history, recovery, stale terminal, cache migration, oversized metadata, notifier/controller guards')

if '--main-rollout' in sys.argv:
    # Inspect lifecycle/error metadata only, never output or retain transcript bodies.
    source = Path(sys.argv[sys.argv.index('--main-rollout') + 1])
    records, last_raw = [], None
    with source.open('rb') as stream:
        for raw in stream:
            if b'"type":"task_started"' not in raw and b'"type":"task_complete"' not in raw:
                continue
            row = json.loads(raw)
            payload = row.get('payload', {})
            if row.get('type') != 'event_msg' or payload.get('type') not in {'task_started', 'task_complete'}:
                continue
            records.append({'timestamp': row.get('timestamp'), 'type': 'event_msg',
                            'payload': {key: payload[key] for key in ('type', 'turn_id', 'status', 'error') if key in payload}})
            if payload.get('error', {}).get('codex_error_info') == 'usage_limit_exceeded':
                last_raw = raw
    assert last_raw is not None
    with tempfile.TemporaryDirectory() as folder:
        actual = session(folder, records)
        assert actual.turn_status == 'failed' and actual.turn_error['code'] == 'usage_limit_exceeded'
        assert not actual.completed and actual.completion is None
        failed_ids = {r['payload'].get('turn_id') for r in records if r['payload'].get('error')}
        assert not failed_ids.intersection(r['turn_id'] for r in actual.completions)
        original = json.loads(last_raw)
        exact = session(folder, [event('task_started', original['payload']['turn_id']), original])
        assert exact.turn_status == 'failed' and not exact.completions
        print(json.dumps({'authoritative_failure_sha256': hashlib.sha256(last_raw).hexdigest(),
                          'turn_status': actual.turn_status, 'code': actual.turn_error['code'],
                          'failed_turn_count': len(failed_ids), 'false_completed_events': 0,
                          'last_successful_turn': actual.completions[-1]['turn_id']}))
