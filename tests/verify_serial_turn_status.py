"""A missing old terminal record cannot keep a completed thread running forever."""
import importlib.util
import json
import os
from pathlib import Path
import sys
import tempfile
from unittest.mock import patch
import uuid

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'app'))
with tempfile.TemporaryDirectory(prefix='cockdex-serial-status-') as temporary, patch.dict(os.environ, {'LOCALAPPDATA': temporary}):
    spec = importlib.util.spec_from_file_location('serial_status_test', ROOT / 'app/server.py')
    m = importlib.util.module_from_spec(spec);spec.loader.exec_module(m)
    folder = Path(temporary);identifier = str(uuid.uuid4());path = folder / ('rollout-' + identifier + '.jsonl')
    path.write_text('{}\n', encoding='utf-8');s = m.Session(path, path.stat());s.caught_up = True
    def event(kind, turn=None):
        p = {'type': kind}
        if turn is not None:p['turn_id'] = turn
        s.consume({'type': 'event_msg', 'timestamp': '2026-12-12T10:00:00Z', 'payload': p})
    event('task_started', 'old-without-terminal')
    event('task_started', 'current')
    assert s.active_turns == {'current'}
    event('task_complete', 'old-without-terminal')
    assert not s.completed and s.active_turns == {'current'}
    assert s.summary(s.last_event, {identifier})['status'] == 'running'
    event('task_complete', 'current')
    assert s.completed and not s.active_turns
    assert s.summary(s.last_event, {identifier})['status'] == 'idle'
    assert s.summary(s.last_event, set())['status'] == 'done'
    event('task_started', 'previous');event('task_started')
    assert s.unkeyed_active and not s.active_turns
    event('turn_aborted')
    assert not s.unkeyed_active and not s.active_turns and not s.completed
    assert s.summary(s.last_event, set())['status'] == 'cancelled'
    assert s.turn_status == 'cancelled' and s.completion is None, 'An explicit native abort is visible cancellation, never successful completion'

    # Real Fish Sort failure shape: latest completed=true, one unmatched old ID
    # persisted separately in an otherwise valid old cache.
    row = {'type': 'event_msg', 'timestamp': '2026-12-12T10:00:00Z', 'payload': {'type': 'task_complete', 'turn_id': 'latest'}}
    path.write_text(json.dumps(row) + '\n', encoding='utf-8');s = m.Session(path, path.stat());s.read(path.stat())
    s.active_turns = {'orphan-from-yesterday'};s.unkeyed_active = True
    cache = m.SessionCache(folder / 'cache');cache.save(s, path.stat())
    restored = cache.load(path, path.stat())
    assert restored and restored.completed and not restored.active_turns and not restored.unkeyed_active
    assert restored.summary(restored.last_event, {identifier})['status'] == 'idle'
    m.MONITOR.stop()
print('PASS serial turn state: orphan old starts, delayed old completion, current completion, unkeyed abort and legacy completed-cache repair')
