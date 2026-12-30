"""Finite keeper-health fixtures: fake clocks/process probes, no live workers."""
import copy
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import tempfile
import unittest
import uuid

from test_worker_host import Fake
from worker_host import Host
from worker_health import activity_update, find_worker, read_health, rollout_activity, main

TID = str(uuid.uuid4())


class HealthTests(unittest.TestCase):
    def fixture(self, root, *, status='active', activity=9000):
        state = Path(root) / 'worker-starts' / ('a' * 64)
        state.mkdir(parents=True)
        snapshot = {'name': 'Fixture only', 'thread_id': TID, 'status': status, 'turn_id': 'one', 'pid': 123,
                    'process_identity': {'state': 'alive', 'token': 'exact-start'}, 'pending_requests': [],
                    'activity': None if activity is None else {'at': activity, 'source': 'engine_event', 'method': 'item/commandExecution/outputDelta'}}
        life = {'v': 1, 'thread_id': TID, 'state': status, 'last_terminal': None, 'hold': None}
        self.write(state / 'status.json', snapshot)
        self.write(state / 'worker-status.json', life)
        self.write(state / 'lifecycle.json', {'status': 'created', 'thread_id': TID})
        return state, snapshot, life

    def write(self, file, value):
        file.write_text(json.dumps(value), encoding='utf-8')

    def read(self, state, *, clock=10000, **options):
        options.setdefault('probe', lambda _: {'state': 'alive', 'token': 'exact-start'})
        return read_health(state, now=lambda: clock, **options)

    def rollout(self, root, records):
        file = Path(root) / 'sessions/2026/12/28' / ('rollout-fixture-' + TID + '.jsonl')
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text('\n'.join(json.dumps(row) for row in records) + '\n', encoding='utf-8')
        return file

    def stamp(self, at):
        return datetime.fromtimestamp(at, timezone.utc).isoformat()

    def test_working_and_exact_45_minute_boundary_use_fake_clock(self):
        with tempfile.TemporaryDirectory() as root:
            state, _, _ = self.fixture(root, activity=7300)
            at_limit = self.read(state)
            self.assertEqual(at_limit['classification'], 'working')
            self.assertEqual(at_limit['quiet_seconds'], 2700)
            self.assertFalse(at_limit['silent_over_45m'])
            after = self.read(state, clock=10000.001)
            self.assertEqual(after['classification'], 'silent')
            self.assertTrue(after['silent_over_45m'])

    def test_dead_reused_and_unknown_pid_are_distinct_from_completed_work(self):
        with tempfile.TemporaryDirectory() as root:
            state, status, life = self.fixture(root, status='idle')
            status['turn_id'] = None
            life.update(state='completed', last_terminal={'status': 'completed', 'turn_id': 'one', 'ended_at': 9001})
            self.write(state / 'status.json', status); self.write(state / 'worker-status.json', life)
            self.assertEqual(self.read(state)['classification'], 'completed')
            self.assertEqual(self.read(state, clock=20000)['classification'], 'completed')
            for probe, identity in [(lambda _: {'state': 'dead'}, 'absent'),
                                    (lambda _: {'state': 'alive', 'token': 'another-start'}, 'pid_reused')]:
                dead = self.read(state, probe=probe)
                self.assertEqual(dead['classification'], 'host_dead')
                self.assertFalse(dead['host']['alive'])
                self.assertEqual(dead['host']['identity'], identity)
                self.assertEqual(dead['last_terminal']['status'], 'completed')
            unknown = self.read(state, probe=lambda _: {'state': 'unknown', 'reason': 'access_unverified'})
            self.assertEqual(unknown['classification'], 'unknown')
            self.assertIsNone(unknown['host']['alive'])

    def test_legacy_pid_requires_exact_argv_and_a_stable_second_creation_probe(self):
        with tempfile.TemporaryDirectory() as root:
            state, status, _ = self.fixture(root)
            status.pop('process_identity'); self.write(state / 'status.json', status)
            self.assertIsNone(self.read(state, verify_legacy=lambda *_: False)['host']['alive'])
            alive = self.read(state, verify_legacy=lambda *_: True)
            self.assertEqual(alive['host']['identity'], 'legacy_exact_argv')
            probes = iter([{'state': 'alive', 'token': 'a'}, {'state': 'alive', 'token': 'b'}])
            changed = self.read(state, probe=lambda _: next(probes), verify_legacy=lambda *_: True)
            self.assertIsNone(changed['host']['alive'])

    def test_missing_or_future_activity_is_unknown_not_fabricated_from_file_mtime(self):
        with tempfile.TemporaryDirectory() as root:
            state, status, _ = self.fixture(root, activity=None)
            before = self.read(state)
            self.assertIsNone(before['quiet_seconds'])
            self.assertIsNone(before['silent_over_45m'])
            status['activity'] = {'at': 10001, 'source': 'engine_event'}
            self.write(state / 'status.json', status)
            future = self.read(state)
            self.assertTrue(future['clock_skew'])
            self.assertIsNone(future['quiet_seconds'])
            self.assertIsNone(future['silent_over_45m'])

    def test_tool_output_renews_activity_but_probes_and_other_threads_do_not(self):
        prior = {'at': 100, 'tool_active': False}
        started = {'method': 'item/started', 'params': {'threadId': TID, 'turnId': 'one', 'item': {'type': 'commandExecution'}}}
        current = activity_update(prior, started, TID, 101)
        self.assertTrue(current['tool_active'])
        delta = {'method': 'item/commandExecution/outputDelta', 'params': {'threadId': TID, 'turnId': 'one', 'delta': 'PRIVATE-OUTPUT'}}
        current = activity_update(current, delta, TID, 150)
        self.assertEqual(current['at'], 150)
        self.assertTrue(current['tool_active'])
        self.assertNotIn('PRIVATE-OUTPUT', json.dumps(current))
        for method in ('health', 'thread/read', 'thread/status/changed', 'thread/tokenUsage/updated', '_disconnected'):
            self.assertIs(activity_update(current, {'method': method, 'params': {'threadId': TID}}, TID, 10000), current)
        other = copy.deepcopy(delta); other['params']['threadId'] = str(uuid.uuid4())
        self.assertIs(activity_update(current, other, TID, 10000), current)
        ended = {'method': 'item/completed', 'params': {'threadId': TID, 'item': {'type': 'commandExecution'}}}
        self.assertFalse(activity_update(current, ended, TID, 151)['tool_active'])

    def test_legacy_blocked_receipt_gets_safe_stream_code_only_for_its_own_turn(self):
        with tempfile.TemporaryDirectory() as root:
            state, _, life = self.fixture(root, status='idle')
            error = {'codex_error_info':'other',
                     'message':'stream disconnected before completion: stream closed before response.completed'}
            self.rollout(root, [{'timestamp': self.stamp(9990), 'type':'event_msg',
                'payload':{'type':'task_complete','turn_id':'one','error':error}}])
            life.update(state='failed', retry={'state':'blocked'}, last_terminal={
                'turn_id':'one','ended_at':9990.05,'status':'failed','error_code':None,
                'error_kind':'unknown','final_answer_available':True})
            self.write(state / 'worker-status.json',life)
            health = self.read(state, sessions_root=Path(root)/'sessions')
            self.assertEqual(health['classification'],'failed')
            self.assertFalse(health['last_terminal']['final_answer_available'])
            self.assertEqual(health['last_terminal']['error_code'],'stream_disconnected')
            self.assertEqual(health['retry']['state'],'blocked')
            self.assertNotIn(error['message'],json.dumps(health))
            life['last_terminal']['turn_id'] = 'another'
            self.write(state / 'worker-status.json',life)
            self.assertIsNone(self.read(state, sessions_root=Path(root)/'sessions')['last_terminal']['error_code'])

    def test_disconnected_legacy_host_is_working_when_its_exact_rollout_still_has_work(self):
        with tempfile.TemporaryDirectory() as root:
            state, _, life = self.fixture(root, status='disconnected', activity=None)
            records = [
                {'timestamp': self.stamp(9990), 'type': 'response_item', 'payload': {'type': 'custom_tool_call', 'input': 'PRIVATE-TOOL'}},
                {'timestamp': self.stamp(9995), 'type': 'event_msg', 'payload': {'type': 'token_count'}},
                {'timestamp': self.stamp(9999), 'type': 'session_meta', 'payload': {'type': 'health_probe'}},
            ]
            self.rollout(root, records)
            evidence = rollout_activity(Path(root) / 'sessions', TID)
            self.assertEqual(evidence['at'], 9990)
            health = self.read(state, sessions_root=Path(root) / 'sessions')
            self.assertEqual(health['classification'], 'working')
            self.assertEqual(health['status'], 'disconnected')
            self.assertEqual(health['quiet_seconds'], 10)
            self.assertNotIn('PRIVATE-TOOL', json.dumps(health))
            # An old terminal from another client cannot override newer work.
            life.update(state='completed', last_terminal={'status': 'completed', 'turn_id': 'one', 'ended_at': 9980})
            self.write(state / 'worker-status.json', life)
            self.assertEqual(self.read(state, sessions_root=Path(root) / 'sessions')['classification'], 'working')

    def test_only_exact_rollout_task_complete_is_terminal_for_a_legacy_disconnected_host(self):
        with tempfile.TemporaryDirectory() as root:
            state, _, _ = self.fixture(root, status='disconnected', activity=None)
            self.rollout(root, [{'timestamp': self.stamp(9990), 'type': 'event_msg',
                                 'payload': {'type': 'task_complete', 'turn_id': 'one', 'last_agent_message': 'PRIVATE-FINAL'}}])
            result = self.read(state, sessions_root=Path(root) / 'sessions')
            self.assertEqual(result['classification'], 'completed')
            self.assertEqual(result['last_terminal']['turn_id'], 'one')
            self.assertNotIn('PRIVATE-FINAL', json.dumps(result))
            self.rollout(root, [{'timestamp': self.stamp(9990), 'type': 'event_msg',
                                 'payload': {'type': 'task_complete'}}])
            self.assertEqual(self.read(state, sessions_root=Path(root) / 'sessions')['classification'], 'disconnected')

    def test_thread_lookup_is_exact_bounded_and_duplicate_is_not_guessed(self):
        with tempfile.TemporaryDirectory() as root:
            state, status, life = self.fixture(root)
            self.assertEqual(find_worker(TID, root), state)
            with self.assertRaises(ValueError): find_worker(str(uuid.uuid4()), root)
            duplicate = state.parent / ('b' * 64); duplicate.mkdir()
            self.write(duplicate / 'status.json', status)
            self.write(duplicate / 'lifecycle.json', {'status': 'created', 'thread_id': TID})
            with self.assertRaises(ValueError): find_worker(TID, root)

    def test_idle_waiting_and_aborted_are_not_silent_workers(self):
        with tempfile.TemporaryDirectory() as root:
            state, status, life = self.fixture(root, status='idle', activity=100)
            status['turn_id'] = None
            self.write(state / 'status.json', status)
            self.assertEqual(self.read(state)['classification'], 'idle')
            status.update(status='active', turn_id='one', pending_requests=[{'id':'approval'}])
            self.write(state / 'status.json', status)
            self.assertEqual(self.read(state)['classification'], 'waiting')
            status.update(status='disconnected', pending_requests=[])
            self.write(state / 'status.json', status)
            self.rollout(root, [{'timestamp': self.stamp(1100), 'type': 'event_msg',
                                 'payload': {'type': 'turn_aborted', 'turn_id': 'one'}}])
            result = self.read(state, sessions_root=Path(root) / 'sessions')
            self.assertEqual(result['classification'], 'interrupted')
            self.assertFalse(result['silent_over_45m'])

    def test_task_complete_with_error_is_failed_even_with_no_native_receipt(self):
        with tempfile.TemporaryDirectory() as root:
            state, _, _ = self.fixture(root, status='disconnected', activity=100)
            for code in ('server_overloaded', 'PRIVATE-CODE', {'other':'private'}):
                self.rollout(root, [{'timestamp': self.stamp(9000), 'type': 'event_msg',
                     'payload': {'type': 'task_complete', 'turn_id': 'one', 'last_agent_message': None,
                                 'error': {'message': 'PRIVATE', 'codex_error_info': code}}}])
                result = self.read(state, sessions_root=Path(root) / 'sessions')
                self.assertEqual(result['classification'], 'failed')
                self.assertEqual(result['last_terminal']['status'], 'failed')
                self.assertFalse(result['last_terminal']['final_answer_available'])
                self.assertNotIn('PRIVATE', json.dumps(result))
                self.assertEqual(result['last_terminal']['error_code'], 'server_overloaded' if code == 'server_overloaded' else 'other')

    def test_retry_is_not_a_final_failure_or_a_silent_worker(self):
        with tempfile.TemporaryDirectory() as root:
            state, status, life = self.fixture(root, status='idle', activity=100)
            status['turn_id'] = None
            self.write(state / 'status.json', status)
            life.update(state='failed', last_terminal={'status':'failed', 'turn_id':'one', 'ended_at':200})
            for retry in ['waiting', 'dispatching', 'submitted', 'exhausted']:
                life['retry'] = {'state':retry, 'failed_turn_id':'one', 'attempts':2, 'due_at':800}
                self.write(state / 'worker-status.json', life)
                result = self.read(state)
                self.assertEqual(result['classification'], 'failed' if retry == 'exhausted' else 'retrying')
                self.assertFalse(result['silent_over_45m'])

    def test_late_background_item_does_not_reopen_a_terminal_turn(self):
        with tempfile.TemporaryDirectory() as root:
            state, _, _ = self.fixture(root, status='disconnected', activity=100)
            for error in [None, {'codex_error_info':'server_overloaded'}]:
                rows = [{'type':'event_msg', 'timestamp': self.stamp(8000),
                         'payload':{'type':'task_complete','turn_id':'one','error':error}},
                        {'type':'event_msg', 'timestamp': self.stamp(8500),
                         'payload':{'type':'item_completed','turn_id':'one'}}]
                self.rollout(root, rows)
                result = self.read(state, sessions_root=Path(root) / 'sessions')
                self.assertEqual(result['classification'], 'failed' if error else 'completed')
                self.assertEqual(result['last_terminal']['ended_at'], 8000)
                rows.append({'type':'event_msg', 'timestamp': self.stamp(8600),
                             'payload':{'type':'task_started','turn_id':'two'}})
                self.rollout(root, rows)
                self.assertEqual(rollout_activity(Path(root) / 'sessions', TID)['turn_id'], 'two')

    def test_probes_do_not_write_any_fixture_or_refresh_activity(self):
        with tempfile.TemporaryDirectory() as root:
            state, _, _ = self.fixture(root)
            def hashes(): return {str(p): hashlib.sha256(p.read_bytes()).hexdigest() for p in Path(root).rglob('*') if p.is_file()}
            before = hashes()
            first = self.read(state)
            second = self.read(state, clock=11000)
            self.assertEqual(first['activity'], second['activity'])
            self.assertEqual(second['quiet_seconds'], first['quiet_seconds'] + 1000)
            self.assertEqual(before, hashes())

    def test_host_persists_work_events_but_snapshot_and_control_reads_leave_them_unchanged(self):
        with tempfile.TemporaryDirectory() as root:
            clock = [500]
            backend = []
            def factory(callback): backend.append(Fake(callback)); return backend[0]
            host = Host(root, 'Fixture', 'gpt-6.1-sol', 'low', root, factory, clock=lambda: clock[0],
                        process_probe=lambda _: {'state': 'alive', 'token': 'fixture'})
            try:
                thread = host.thread_id
                host.event(backend[0], {'method': 'turn/started', 'params': {'threadId': thread, 'turn': {'id': 'one'}}})
                clock[0] = 600
                host.event(backend[0], {'method': 'item/commandExecution/outputDelta', 'params': {'threadId': thread, 'turnId': 'one', 'delta': 'PRIVATE'}})
                current = host.snapshot()['activity']
                clock[0] = 9000
                host.snapshot(); host.save(); host.monitor.events()
                self.assertEqual(host.snapshot()['activity'], current)
                self.assertEqual(json.loads((Path(root) / 'status.json').read_text())['activity']['at'], 600)
                self.assertEqual(host.snapshot()['process_identity']['token'], 'fixture')
            finally: host.close()


if __name__ == '__main__': unittest.main()
