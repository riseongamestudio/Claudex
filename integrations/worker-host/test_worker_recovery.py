"""Offline recovery proof, host-lock and bounded native metadata tests."""
import json
import os
from pathlib import Path
import tempfile
import unittest
import uuid
from unittest.mock import patch
from worker_recovery import verify_recovery, validate_proof, confirm_native_terminal, available_host_lock

CAP = 24 << 30


class Tests(unittest.TestCase):
    def fixture(self, root):
        expected = {'thread_id': str(uuid.uuid4()), 'old_pid': 12345, 'recovery_id': str(uuid.uuid4()),
                    'state_dir': str(Path(root).resolve()), 'name': 'Kiểm khôi phục',
                    'model': 'gpt-6.1-sol', 'effort': 'high', 'process_memory_bytes': CAP,
                    'codex_home': str(Path(os.environ.get('CODEX_HOME') or Path.home() / '.codex').resolve())}
        status = {'pid': expected['old_pid'], 'thread_id': expected['thread_id'], 'execution_route': 'private',
                  'name': expected['name'], 'model': expected['model'], 'effort': expected['effort'],
                  'status': 'idle', 'turn_id': None, 'pending_requests': [],
                  'execution_guard': {'process_memory_bytes': CAP, 'process_memory_limit': 'windows-private-job-per-process-commit'}}
        terminal = {'turn_id': 'completed-turn', 'thread_id': expected['thread_id'], 'status': 'completed'}
        life = {'v': 1, 'thread_id': expected['thread_id'], 'state': 'completed', 'hold': None,
                'current_turn': {'id': 'completed-turn', 'final_answer_available': True}, 'last_terminal': terminal,
                'retry': {'state': 'none', 'attempts': 0, 'chain_started_at': None}, 'sequence': 1, 'events': [terminal]}
        for name, value in [('status.json', status), ('worker-status.json', life), ('operations.json', {})]:
            Path(root, name).write_text(json.dumps(value), encoding='utf-8')
        Path(root, 'host.lock').write_bytes(b'0')
        return expected

    def test_verified_dead_completed_owner_produces_no_mutation_or_input(self):
        with tempfile.TemporaryDirectory() as root:
            expected = self.fixture(root)
            before = {p.name: p.read_bytes() for p in Path(root).iterdir()}
            proof = verify_recovery(root, expected, absent=lambda _: True)
            self.assertTrue(proof['verified'])
            self.assertEqual(proof['completed_turn_id'], 'completed-turn')
            self.assertEqual(before, {p.name: p.read_bytes() for p in Path(root).iterdir()})

    def test_live_pid_unknown_process_and_held_host_lock_are_not_death_proof(self):
        with tempfile.TemporaryDirectory() as root:
            expected = self.fixture(root)
            with self.assertRaisesRegex(RuntimeError, 'still exists'):
                verify_recovery(root, expected, absent=lambda _: False)
            def denied(_):
                raise PermissionError('unverifiable')
            with self.assertRaises(PermissionError):
                verify_recovery(root, expected, absent=denied)
            with available_host_lock(root), self.assertRaises(OSError):
                verify_recovery(root, expected, absent=lambda _: True)

    def test_active_pending_held_failed_or_unknown_input_is_never_recovered(self):
        cases = [('status.json', 'status', 'active'), ('status.json', 'turn_id', 'not-finished'),
                 ('status.json', 'pending_requests', [{'id': 'approval'}]), ('worker-status.json', 'hold', 'pause'),
                 ('worker-status.json', 'hold', 'stop'), ('worker-status.json', 'hold', 'cancel'),
                 ('worker-status.json', 'state', 'failed'),
                 ('worker-status.json', 'current_turn', {'id': 'newer-turn'}),
                 ('worker-status.json', 'retry', {'state': 'uncertain'}),
                 ('operations.json', 'op', {'status': 'unknown'}),
                 ('operations.json', 'op', {'status': 'accepted', 'queue_id': 'pending'})]
        for name, key, value in cases:
            with self.subTest(file=name, key=key, value=value), tempfile.TemporaryDirectory() as root:
                expected = self.fixture(root)
                file = Path(root, name)
                payload = json.loads(file.read_text()); payload[key] = value
                file.write_text(json.dumps(payload))
                with self.assertRaises(RuntimeError):
                    verify_recovery(root, expected, absent=lambda _: True)

    def test_replacement_rechecks_the_same_metadata_under_its_host_lock(self):
        with tempfile.TemporaryDirectory() as root:
            expected = self.fixture(root)
            proof = verify_recovery(root, expected, absent=lambda _: True)
            file = Path(root, 'proof.json'); file.write_text(json.dumps(proof))
            kwargs = {key: expected[key] for key in ('thread_id', 'name', 'model', 'effort', 'process_memory_bytes')}
            self.assertEqual(validate_proof(root, file, **kwargs, absent=lambda _: True), proof)
            operations = Path(root, 'operations.json'); operations.write_text('{"late":{"status":"unknown"}}')
            with self.assertRaises(RuntimeError):
                validate_proof(root, file, **kwargs, absent=lambda _: True)

    def test_framework_rpc_only_worker_has_no_local_send_ledger_until_first_host_send(self):
        with tempfile.TemporaryDirectory() as root:
            expected = self.fixture(root)
            operations = Path(root, 'operations.json')
            operations.unlink()  # exact shape of an owner created/sent through RPC
            proof = verify_recovery(root, expected, absent=lambda _: True)
            file = Path(root, 'proof.json'); file.write_text(json.dumps(proof))
            kwargs = {key: expected[key] for key in ('thread_id', 'name', 'model', 'effort', 'process_memory_bytes')}
            self.assertTrue(validate_proof(root, file, **kwargs, absent=lambda _: True)['verified'])
            operations.write_text('{}')  # even an apparently empty new file changes the bound state
            with self.assertRaisesRegex(RuntimeError, 'metadata changed'):
                validate_proof(root, file, **kwargs, absent=lambda _: True)
            operations.write_text('broken-json')
            with self.assertRaises(ValueError):
                verify_recovery(root, expected, absent=lambda _: True)

    def test_native_confirmation_uses_only_one_metadata_turn_and_no_input_or_full_history(self):
        with tempfile.TemporaryDirectory() as root:
            expected = self.fixture(root)
            proof = verify_recovery(root, expected, absent=lambda _: True)
            calls = []
            class Native:
                def rpc(self, method, params):
                    calls.append((method, params))
                    return {'data': [{'id': 'completed-turn', 'status': 'completed'}]}
            response = {'thread': {'id': expected['thread_id']}, 'model': expected['model'], 'reasoningEffort': expected['effort']}
            receipt = confirm_native_terminal(Native(), proof, response)
            self.assertFalse(receipt['input_replayed'])
            self.assertEqual(calls, [('thread/turns/list', {'threadId': expected['thread_id'], 'limit': 1,
                                                          'sortDirection': 'desc', 'itemsView': 'notLoaded'})])
            for rows in [[], [{'id': 'newer', 'status': 'completed'}], [{'id': 'completed-turn', 'status': 'inProgress'}]]:
                class Wrong:
                    def rpc(self, *_): return {'data': rows}
                with self.assertRaises(RuntimeError):
                    confirm_native_terminal(Wrong(), proof, response)
            with self.assertRaises(RuntimeError):
                confirm_native_terminal(Native(), proof, {**response, 'model': 'different'})

    def test_host_recovery_keeps_uuid_model_effort_and_never_replays_the_old_task(self):
        from worker_host import Host
        with tempfile.TemporaryDirectory() as root:
            expected = self.fixture(root)
            proof = verify_recovery(root, expected, absent=lambda _: True)
            file = Path(root, 'proof.json'); file.write_text(json.dumps(proof))
            class Native:
                process_memory_bytes, memory_guard_verified = CAP, True
                def __init__(self): self.calls = []; self.closed = False
                def rpc(self, method, params):
                    self.calls.append((method, params))
                    if method == 'thread/read': return {'thread': {'id': expected['thread_id'], 'status': {'type': 'notLoaded'}}}
                    if method == 'thread/resume':
                        return {'thread': {'id': expected['thread_id']}, 'model': expected['model'], 'reasoningEffort': expected['effort']}
                    if method == 'thread/turns/list': return {'data': [{'id': 'completed-turn', 'status': 'completed'}]}
                    return {}
                def send(self, _): pass
                def close(self): self.closed = True
            native = Native()
            original = validate_proof
            with patch('worker_host.validate_proof', side_effect=lambda state, path, **kw: original(state, path, absent=lambda _: True, **kw)):
                host = Host(root, expected['name'], expected['model'], expected['effort'], root, lambda _: native,
                            thread_id=expected['thread_id'], claim_unowned=True, process_memory_bytes=CAP, recovery_file=file)
            try:
                self.assertEqual(host.snapshot()['recovery']['id'], proof['recovery_id'])
                self.assertFalse(host.snapshot()['recovery']['input_replayed'])
                self.assertFalse(any(method in ('thread/start', 'turn/start', 'turn/steer', 'thread/queue/add') for method, _ in native.calls))
                params = next(params for method, params in native.calls if method == 'thread/resume')
                self.assertTrue(params['excludeTurns'])
                self.assertEqual(params['threadId'], expected['thread_id'])
                self.assertNotIn('model', params)
                self.assertNotIn('effort', params)
            finally:
                host.close()


if __name__ == '__main__':
    unittest.main()
