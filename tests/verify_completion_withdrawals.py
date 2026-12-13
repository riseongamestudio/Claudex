"""Retract old false completion alerts after restart without FCM/Windows calls."""
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import queue
import sys
import tempfile
import time
from unittest.mock import patch
import uuid

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'app'))
spec = importlib.util.spec_from_file_location('completion_withdrawals_fixture', ROOT / 'app/server.py')
m = importlib.util.module_from_spec(spec)
spec.loader.exec_module(m)
from external_control import ExternalControl
from notifications import WindowsNotifier
from push_alerts import PushAlerts


def event(kind, turn, **extra):
    return {'timestamp': '2026-12-12T18:39:17Z', 'type': 'event_msg',
            'payload': {'type': kind, 'turn_id': turn, **extra}}


def key(thread, turn):
    return 'task-complete-' + hashlib.sha256((thread + ':' + turn).encode()).hexdigest()[:40]


def notifier(push):
    result = WindowsNotifier.__new__(WindowsNotifier)
    result.seen, result.jobs, result.push = set(), queue.Queue(), push
    return result


with tempfile.TemporaryDirectory() as folder:
    path = Path(folder) / ('rollout-' + str(uuid.uuid4()) + '.jsonl')
    identity = path.stem[-36:]
    rows = [{'type': 'session_meta', 'payload': {'id': identity, 'originator': 'Codex Desktop', 'source': 'vscode'}}]
    rows += [event('task_started', 'genuine'), event('task_complete', 'genuine', last_agent_message='Real successful answer')]
    for turn in ('failed-one', 'failed-two'):
        rows += [event('task_started', turn), event('task_complete', turn, error={
            'message': 'Quota failure', 'codex_error_info': 'usage_limit_exceeded'})]
    path.write_bytes(b''.join((json.dumps(row) + '\n').encode() for row in rows))
    session = m.Session(path, path.stat()); session.read(path.stat())
    assert [row['turn_id'] for row in session.completions] == ['genuine']
    assert [row['turn_id'] for row in session.revoked_completions] == ['failed-one', 'failed-two']
    cache = m.SessionCache(Path(folder) / 'cache'); cache.save(session, path.stat())
    restored = cache.load(path, path.stat())
    assert restored.revoked_completions == session.revoked_completions
    assert restored.completions == session.completions
    old_files = m.MONITOR.files
    m.MONITOR.files = {path: restored}
    try:
        rows = m.completed_tasks()
        assert {row['status'] for row in rows} == {'completed', 'failed'}
        assert sum(row['status'] == 'failed' for row in rows) == 2
        restored.caught_up = False
        assert m.completed_tasks() == [], 'No cleanup or alerts before authoritative catch-up'
        restored.caught_up = True
        with patch.dict(os.environ, {'COCKDEX_FCM_CREDENTIALS': str(Path(folder) / 'no-credentials.json')}):
            for attempt in range(2):
                # Empty RAM mimics a restarted backend: previous send state is absent.
                push = PushAlerts(folder, lambda kind=None: ['synthetic-token'], lambda: 'synthetic-server')
                assert not push.available and not push.requests
                sender = notifier(push)
                external = ExternalControl(folder, folder, 'unused.exe', lambda _: {}, notifier=sender,
                                           completion_reader=m.completed_tasks)
                external.notify_completed(); external.notify_completed()
                jobs = [sender.jobs.get_nowait() for _ in range(sender.jobs.qsize())]
                assert len(jobs) == 2 and all(job['action'] == 'remove' for job in jobs)
                expected = {key(identity, turn) for turn in ('failed-one', 'failed-two')}
                assert set(push.resolved) == expected
                assert key(identity, 'genuine') not in push.resolved
                assert all(value == identity for value in push.resolved.values())
                assert len(external.withdrawn_completed_seen[identity]) == 2
                deliveries = []
                push._send = lambda token, payload: deliveries.append(payload) or True
                while push.resolved:
                    push._deliver_resolved(*push.resolved.popitem(last=False))
                assert len(deliveries) == 2
                for payload in deliveries:
                    assert payload['type'] == 'request_resolved'
                    assert payload['thread_id'] == identity and payload['request_id'] in expected
                    assert payload['expires_at_ms'] == '0'
                    assert not {'title', 'body', 'actions'}.intersection(payload), 'Cleanup contains identities only'
                # Even a contradictory late show request cannot revive this key.
                sender.show_completed(key(identity, 'failed-one'), identity, 'Task', 'Stale success')
                assert sender.jobs.empty() and push.jobs.empty()
                external.notify_completed(); assert sender.jobs.empty() and not push.resolved
                push.close()
    finally:
        m.MONITOR.files = old_files
    for index in range(50):
        session.consume(event('task_started', str(index)))
        session.consume(event('task_complete', str(index), status='failed'))
    assert len(session.revoked_completions) == 32
    assert session.revoked_completions[0]['turn_id'] == '18'
    assert session.completions[0]['turn_id'] == 'genuine'

print('PASS completion withdrawal: restart/empty RAM, exact failed keys, once per key, source catch-up/cache, genuine prior success preserved, bounded32, legacy-safe tombstone payload only')
