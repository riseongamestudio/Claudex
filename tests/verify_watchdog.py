"""Focused, offline recovery tests: no model, Desktop, bridge or timer needed."""
from copy import deepcopy
from contextlib import closing
from datetime import datetime
from pathlib import Path
import sqlite3
import sys
import tempfile
import threading

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'app'))
from watchdog import (Watchdog, failure_kind, retry_at, LOCAL_ZONE, FRESH_SECONDS,
                      MODEL_STALL_SECONDS, TOOL_STALL_SECONDS)


def candidate(now=10000, **values):
    return {'owner_id': 'owner-epoch-1', 'thread_id': 'desktop-1', 'turn_id': 'failed-turn-1',
            'source': 'desktop', 'is_subagent': False, 'status': 'failed',
            'ended_at': now, 'last_activity_at': now, 'pending_approval': False,
            'pending_tool_count': 0, 'error': {'code': 'serverOverloaded', 'message': 'At capacity'},
            **values}


class Fixture:
    def __init__(self, path, *, rows=None, now=10000, response=None):
        self.rows = [candidate()] if rows is None else rows
        self.now, self.sent, self.alerts = now, [], []
        self.response = response or {'state': 'accepted'}
        self.preflight = lambda c: True
        self.watch = Watchdog(path, lambda: deepcopy(self.rows), self.send, self.alerts.append,
                              clock=lambda: self.now)

    def send(self, c, operation_id):
        # This models the adapter's required late native preflight, including
        # a user starting another turn between inventory and dispatch.
        if not self.preflight(c):
            return {'state': 'rejected', 'reason': 'native_state_changed'}
        self.sent.append((c, operation_id))
        if isinstance(self.response, Exception):
            raise self.response
        return self.response


with tempfile.TemporaryDirectory(prefix='cockdex-watchdog-') as folder:
    path = lambda name: Path(folder) / (name + '.sqlite')
    f = Fixture(path('success'))
    f.watch.tick(); f.watch.tick()
    assert len(f.sent) == 1
    assert f.watch.status()['last_dispatch']['state'] == 'accepted'
    f2 = Fixture(path('success'))
    f2.watch.tick()
    assert not f2.sent, 'An accepted failed-turn recovery must not repeat after restart'

    for receipt in ({'state': 'uncertain'}, None, {'state': 'submitted'}, RuntimeError('lost response'),
                    {'state': 'rejected', 'may_have_sent': True},
                    {'state': 'accepted', 'thread_id': 'wrong-target'}):
        name = 'uncertain-' + str(len(list(Path(folder).glob('*.sqlite'))))
        f = Fixture(path(name), response={'state': 'accepted'})
        f.response = receipt
        f.watch.tick(); f.watch.tick()
        assert len(f.sent) == 1
        assert f.watch.status()['last_dispatch']['state'] == 'uncertain'
        resumed = Fixture(path(name)); resumed.watch.tick()
        assert not resumed.sent, 'Uncertain sends never retry automatically'

    f = Fixture(path('crash-before-receipt'))
    f.watch.tick()
    with closing(sqlite3.connect(path('crash-before-receipt'))) as db:
        db.execute("UPDATE operations SET state='submitted'")
        db.commit()
    resumed = Fixture(path('crash-before-receipt')); resumed.watch.tick()
    assert not resumed.sent
    assert resumed.watch.status()['last_dispatch']['state'] == 'uncertain'

    f = Fixture(path('quota'), rows=[candidate(error={'code': 'usage_limit', 'message': 'Usage limit'})])
    f.watch.tick()
    assert not f.sent and f.watch.status()['operations'] == {'queued': 1}
    f.now += 599; f.watch.tick(); assert not f.sent
    f.now += 1; f.watch.tick(); assert len(f.sent) == 1
    with closing(sqlite3.connect(path('quota'))) as db:
        assert db.execute('SELECT kind FROM operations').fetchone()[0] == 'quota'

    reset = {'code': 'usageLimitExceeded', 'reset_at': 20000, 'message': 'At capacity'}
    assert retry_at(10000, reset) == 20060
    end = datetime(2026, 12, 14, 13, 0, tzinfo=LOCAL_ZONE).timestamp()
    assert retry_at(end, {'code': 'usage_limit', 'message': 'Try again at 1:05 PM'}) == end + 360
    assert retry_at(end, {'code': 'usage_limit', 'message': 'Try again at 12:05 PM'}) == end + 23*3600 + 360

    f = Fixture(path('expired'), rows=[candidate(error={'code': 'usage_limit'})])
    f.watch.tick(); f.now = 10600 + FRESH_SECONDS; f.watch.tick()
    assert not f.sent and f.watch.status()['operations'] == {'rejected': 1}
    assert f.watch.status()['last_dispatch']['reason'] == 'retry_window_expired'

    f = Fixture(path('owner-change'), rows=[candidate(error={'code': 'usage_limit'})])
    f.watch.tick(); f.rows[0]['owner_id'] = 'owner-epoch-2'; f.now = 10600; f.watch.tick()
    assert not f.sent and f.watch.status()['last_dispatch']['reason'] == 'owner_changed'

    f = Fixture(path('preflight')); f.preflight = lambda c: False
    f.watch.tick(); f.preflight = lambda c: True; f.watch.tick()
    assert not f.sent and f.watch.status()['last_dispatch']['state'] == 'rejected'

    rejects = [candidate(status=status) for status in ('idle', 'completed', 'blocked', 'cancelled', 'interrupted')]
    rejects += [candidate(pending_approval=True), candidate(pending_tool_count=1),
                candidate(is_subagent=True), candidate(source='cli'), candidate(last_activity_at=10001),
                candidate(ended_at=20000, last_activity_at=20000)]
    rejects += [candidate(error={'code': code, 'message': 'At capacity'}) for code in (
        'permissionDenied', 'approvalRequired', 'authFailed', 'contextWindowExceeded',
        'invalidRequest', 'apiKeySpendLimitExceeded', 'unknown_error')]
    f = Fixture(path('reject-ineligible'), rows=rejects); f.watch.tick()
    assert not f.sent and not f.watch.status()['operations']
    assert failure_kind({'code': 'serverOverloaded', 'message': 'permission denied'}) is None
    assert failure_kind({'codexErrorInfo': {'httpConnectionFailed': {'httpStatusCode': 503}}}) == 'transient'
    assert failure_kind({'code': 'network_recovery_exhausted'}) == 'transient'
    assert failure_kind({'code': 'upstream_unavailable'}) == 'transient'
    assert failure_kind({'code': 'other', 'message':
        'stream disconnected before completion: retries from upstream stopped automatically'}) == 'transient'

    running = [candidate(status='running', last_activity_at=10000-MODEL_STALL_SECONDS),
               candidate(thread_id='desktop-2', status='running', pending_tool_count=1,
                         last_activity_at=10000-TOOL_STALL_SECONDS)]
    # Positive Unix timestamps, with time moved ahead to exercise both limits.
    for row in running: row['last_activity_at'] += 10000
    f = Fixture(path('stalls'), rows=running, now=20000)
    f.watch.tick(); f.watch.tick()
    assert not f.sent and len(f.alerts) == 2
    assert {r['kind'] for r in f.alerts} == {'model_stall', 'tool_stall'}
    last_alert = f.watch.status()['last_alert']
    assert last_alert == {'kind': 'tool_stall', 'thread_id': 'desktop-2', 'turn_id': 'failed-turn-1',
                          'idle_seconds': TOOL_STALL_SECONDS, 'at': 20000}
    resumed = Fixture(path('stalls'), rows=running, now=20000); resumed.watch.tick()
    assert not resumed.sent and not resumed.alerts, 'Stall alerts persist without interrupting or waking work'
    assert resumed.watch.status()['last_alert'] == last_alert

    # Existing installed ledgers have only key/time columns. Their dedupe keys
    # survive migration; fresh sanitized alerts become visible in status.
    legacy = path('legacy-alerts')
    with closing(sqlite3.connect(legacy)) as db:
        db.execute('CREATE TABLE alerts (event_key TEXT PRIMARY KEY, created_at REAL NOT NULL)')
        db.execute('INSERT INTO alerts VALUES (?, ?)', ('legacy-stall', 10000))
        db.commit()
    migrated = Fixture(legacy, rows=running, now=20000)
    assert migrated.watch.status()['alerts_total'] == 1 and migrated.watch.status()['last_alert'] is None
    migrated.watch.tick()
    assert migrated.watch.status()['alerts_total'] == 3
    assert migrated.watch.status()['last_alert'] == last_alert

    f = Fixture(path('disabled')); f.watch.set_enabled(False); f.watch.tick(); assert not f.sent
    resumed = Fixture(path('disabled')); assert not resumed.watch.status()['enabled']
    resumed.watch.set_enabled(True); resumed.watch.tick(); assert len(resumed.sent) == 1

    f = Fixture(path('lifecycle'), rows=[])
    assert f.watch.start() is True and f.watch.start() is False
    assert f.watch.stop(timeout=1) is True
    assert not f.watch.status()['running']

    # Two owners of the same local ledger may observe the same failed turn.
    # Submission is claimed transactionally before either callback can run.
    f = Fixture(path('concurrent'))
    g = Fixture(path('concurrent'))
    entered, release = threading.Event(), threading.Event()
    def slow_send(c, oid):
        f.sent.append((c, oid)); entered.set(); assert release.wait(2)
        return {'state': 'accepted'}
    f.watch.send = slow_send
    t = threading.Thread(target=f.watch.tick); t.start(); assert entered.wait(2)
    g.watch.tick(); release.set(); t.join(2)
    assert not t.is_alive() and len(f.sent) == 1 and not g.sent

print('PASS watchdog: reset cooldowns, durable once-only admission/uncertain receipts/restart, '
      'fresh native rejection, failure classification, settings persistence and alert-only stalls')
