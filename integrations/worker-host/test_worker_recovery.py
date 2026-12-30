"""Offline recovery proof, host-lock and bounded native metadata tests."""
import json
import os
from pathlib import Path
import tempfile
import unittest
import uuid
from unittest.mock import patch
from worker_recovery import (verify_recovery, validate_proof, confirm_native_terminal, available_host_lock,
                             prepare_replacement, rollout_terminal)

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
        Path(root, 'lifecycle.json').write_text(json.dumps({'status': 'created', 'thread_id': expected['thread_id']}))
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

    def test_recovery_restores_the_configured_pair_and_preserves_the_native_title(self):
        from worker_host import Host
        for upgraded in (False, True):
            with self.subTest(v2=upgraded), tempfile.TemporaryDirectory() as root:
                expected = self.fixture(root)
                pair = {'model':'gpt-6.3-astra','effort':'low'}
                saved = Path(root, 'status.json')
                record = json.loads(saved.read_text())
                if upgraded:
                    record['registration'] = {k: record[k] for k in pair}
                    record.update(pair)
                record['turn_settings'] = pair
                saved.write_text(json.dumps(record))
                proof = verify_recovery(root, expected, absent=lambda _: True)
                file = Path(root, 'proof.json')
                file.write_text(json.dumps(proof))
                calls = []
                class Native:
                    process_memory_bytes, memory_guard_verified = CAP, True
                    def rpc(self, method, params):
                        calls.append((method,params))
                        if method == 'thread/read': return {'thread': {'id': expected['thread_id'], 'status': {'type':'notLoaded'}}}
                        if method == 'model/list': return {'data':[{'model':pair['model'],'supportedReasoningEfforts':[{'reasoningEffort':'low'}]}]}
                        if method == 'thread/resume':
                            return {'thread':{'id':expected['thread_id']},'model':params['model'],
                                    'reasoningEffort':params['config']['model_reasoning_effort']}
                        if method == 'thread/turns/list': return {'data':[{'id':'completed-turn','status':'completed'}]}
                        return {}
                    def send(self, _): pass
                    def close(self): pass
                with patch('worker_host.validate_proof', side_effect=lambda state, path, **kw: validate_proof(state, path, absent=lambda _: True, **kw)):
                    host = Host(root, expected['name'], expected['model'], expected['effort'], root, lambda _: Native(),
                                thread_id=expected['thread_id'], claim_unowned=True, process_memory_bytes=CAP, recovery_file=file)
                try:
                    current = json.loads(saved.read_text())
                    self.assertEqual({k:current[k] for k in pair}, pair)
                    self.assertEqual(current['registration']['model'], expected['model'])
                    self.assertEqual(current['turn_settings'],pair)
                    self.assertFalse(any(m.startswith('turn/') or m == 'thread/name/set' for m,_ in calls))
                    with self.assertRaises(RuntimeError):
                        confirm_native_terminal(Native(),proof,{'thread':{'id':expected['thread_id']},'model':expected['model'],'reasoningEffort':expected['effort']})
                finally: host.close()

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

    def legacy(self, root):
        expected = self.fixture(root)
        status_file, life_file = Path(root, 'status.json'), Path(root, 'worker-status.json')
        status = json.loads(status_file.read_text()); status.update(status='disconnected', turn_id='completed-turn')
        life = json.loads(life_file.read_text()); life.update(state='disconnected', last_terminal=None, events=[])
        status_file.write_text(json.dumps(status)); life_file.write_text(json.dumps(life))
        terminal = {'path': str(Path(root, 'rollout.jsonl')), 'size': 123, 'mtime_ns': 1,
                    'tail_sha256': 'fixture-tail', 'turn_id': 'completed-turn', 'terminal_status': 'completed'}
        tree = lambda _: [12346]
        probe = lambda pid: {'state': 'alive', 'token': 'fixture:' + str(pid)}
        ticket = prepare_replacement(root, expected, authorize=True, tree=tree, terminal=lambda *_: terminal,
                                     probe=probe, owner=lambda *_: True)
        return expected, ticket, terminal

    def stopped(self, root):
        for name in ('status.json', 'worker-status.json'):
            file = Path(root, name); value = json.loads(file.read_text()); value['host_closed'] = True
            if name == 'status.json': value['status'] = 'closed'
            else: value['hold'] = 'stop'
            file.write_text(json.dumps(value))

    def test_legacy_exact_completion_can_replace_only_after_pre_stop_ticket_and_process_tree_death(self):
        with tempfile.TemporaryDirectory() as root:
            expected, ticket, terminal = self.legacy(root)
            self.stopped(root)
            before = {p.name: p.read_bytes() for p in Path(root).iterdir()}
            proof = verify_recovery(root, {**expected, 'replacement_ticket': ticket}, absent=lambda _: True,
                                    tree=lambda _: [], terminal_reader=lambda *_: terminal)
            self.assertEqual(proof['terminal_turn_id'], 'completed-turn')
            self.assertEqual(before, {p.name: p.read_bytes() for p in Path(root).iterdir()})
            life = json.loads(Path(root, 'worker-status.json').read_text())
            self.assertIsNone(life['last_terminal']); self.assertEqual(life['hold'], 'stop')
            self.assertEqual(ticket['authorization'], 'replace-owner-only-no-input')
            self.assertEqual([row['pid'] for row in ticket['processes']], [12345, 12346])
            file = Path(root, 'proof.json'); file.write_text(json.dumps(proof))
            kwargs = {key: expected[key] for key in ('thread_id', 'name', 'model', 'effort', 'process_memory_bytes')}
            self.assertEqual(validate_proof(root, file, **kwargs, absent=lambda _: True,
                             tree=lambda _: [], terminal_reader=lambda *_: terminal), proof)

    def test_legacy_replacement_never_overrides_user_hold_or_omits_explicit_authorization(self):
        with tempfile.TemporaryDirectory() as root:
            expected, _, terminal = self.legacy(root)
            for hold in ('stop', 'pause', 'cancel'):
                file = Path(root, 'worker-status.json'); value = json.loads(file.read_text()); value['hold'] = hold
                file.write_text(json.dumps(value))
                with self.assertRaisesRegex(RuntimeError, 'active, held'):
                    prepare_replacement(root, expected, authorize=True, terminal=lambda *_: terminal)
            with self.assertRaisesRegex(RuntimeError, 'authorization'):
                prepare_replacement(root, expected)

    def test_legacy_replacement_rejects_live_child_new_descendant_changed_work_and_wrong_ticket(self):
        for case in ('owner-alive', 'child-alive', 'new-child', 'rollout-new-turn', 'hold-pause', 'new-turn',
                     'pending', 'new-input', 'wrong-uuid', 'wrong-model', 'no-ticket', 'retry', 'activity'):
            with self.subTest(case=case), tempfile.TemporaryDirectory() as root:
                expected, ticket, terminal = self.legacy(root); self.stopped(root)
                absent = lambda _: True
                tree = lambda _: []
                if case == 'owner-alive': absent = lambda pid: pid != 12345
                if case == 'child-alive': absent = lambda pid: pid != 12346
                if case == 'new-child': tree = lambda _: [12347]
                if case == 'rollout-new-turn': terminal = {**terminal, 'turn_id': 'newer'}
                if case in ('hold-pause', 'new-turn', 'retry'):
                    file = Path(root, 'worker-status.json'); value = json.loads(file.read_text())
                    if case == 'hold-pause': value['hold'] = 'pause'
                    if case == 'new-turn': value['current_turn'] = {'id': 'newer'}
                    if case == 'retry': value['retry'] = {'state': 'waiting'}
                    file.write_text(json.dumps(value))
                if case in ('pending', 'activity'):
                    file = Path(root, 'status.json'); value = json.loads(file.read_text())
                    value['pending_requests' if case == 'pending' else 'activity'] = [{'new': True}]
                    file.write_text(json.dumps(value))
                if case == 'new-input': Path(root, 'operations.json').write_text('{"new":{"status":"accepted"}}')
                if case == 'wrong-uuid': ticket['thread_id'] = str(uuid.uuid4())
                if case == 'wrong-model': ticket['model'] = 'gpt-6.3-astra'
                args = expected if case == 'no-ticket' else {**expected, 'replacement_ticket': ticket}
                with self.assertRaises(RuntimeError):
                    verify_recovery(root, args, absent=absent, tree=tree, terminal_reader=lambda *_: terminal)

    def test_legacy_prepare_rejects_pid_reuse_unverified_owner_and_race(self):
        with tempfile.TemporaryDirectory() as root:
            expected, _, terminal = self.legacy(root)
            probe = lambda pid: {'state': 'alive', 'token': str(pid)}
            for owner in (lambda *_: False,):
                with self.assertRaisesRegex(RuntimeError, 'exact old'):
                    prepare_replacement(root, expected, authorize=True, tree=lambda _: [],
                                        terminal=lambda *_: terminal, probe=probe, owner=owner)
            counter = [0]
            def changing(*_):
                counter[0] += 1
                return {**terminal, 'size': counter[0]}
            with self.assertRaisesRegex(RuntimeError, 'changed while'):
                prepare_replacement(root, expected, authorize=True, tree=lambda _: [],
                                    terminal=changing, probe=probe, owner=lambda *_: True)

    def test_rollout_completion_requires_exact_header_latest_work_and_complete_stable_record(self):
        with tempfile.TemporaryDirectory() as root:
            thread, turn = str(uuid.uuid4()), 'exact-turn'
            folder = Path(root, 'sessions', '2026', '12', '28'); folder.mkdir(parents=True)
            file = folder / ('rollout-' + thread + '.jsonl')
            header = {'type': 'session_meta', 'payload': {'id': thread}}
            complete = {'type': 'event_msg', 'payload': {'type': 'task_complete', 'turn_id': turn}}
            def write(rows, newline=True):
                file.write_text('\n'.join(json.dumps(row) for row in rows) + ('\n' if newline else ''))
            write([header, complete]); self.assertEqual(rollout_terminal(root, thread)['turn_id'], turn)
            for rows, newline in [([header, complete], False),
                                  ([header, complete, {'type':'turn_context','payload':{'turn_id':'newer'}}], True),
                                  ([header, complete, {'type':'response_item','payload':{'type':'message','role':'user'}}], True),
                                  ([{**header, 'payload': {'id': str(uuid.uuid4())}}, complete], True)]:
                write(rows, newline)
                with self.assertRaises(RuntimeError): rollout_terminal(root, thread)

    def test_failed_overload_is_never_relabelled_completed_and_only_old_same_turn_item_completion_is_allowed(self):
        with tempfile.TemporaryDirectory() as root:
            thread = str(uuid.uuid4()); folder = Path(root, 'sessions'); folder.mkdir()
            file = folder / ('rollout-' + thread + '.jsonl')
            header = {'type':'session_meta','payload':{'id':thread}}
            failed = {'type':'event_msg','payload':{'type':'task_complete','turn_id':'old-turn','completed_at':100,
                      'error':{'codex_error_info':'server_overloaded'},'last_agent_message':None}}
            late = {'type':'event_msg','payload':{'type':'item_completed','thread_id':thread,'turn_id':'old-turn','started_at_ms':99000}}
            def write(rows): file.write_text(''.join(json.dumps(row)+'\n' for row in rows))
            write([header, failed, late]); evidence = rollout_terminal(root, thread)
            self.assertEqual(evidence['terminal_status'], 'failed'); self.assertEqual(evidence['error_code'], 'server_overloaded')
            for patch in ({'turn_id':'newer'}, {'thread_id':str(uuid.uuid4())}, {'started_at_ms':100001},
                          {'type':'item_started'}, {'started_at_ms':None}):
                write([header, failed, {**late, 'payload': {**late['payload'], **patch}}])
                with self.assertRaises(RuntimeError): rollout_terminal(root, thread)
            write([header, {**failed,'payload':{**failed['payload'],'error':{'codex_error_info':'unknown'}}}])
            with self.assertRaises(RuntimeError): rollout_terminal(root, thread)

    def test_replace_only_the_same_blocked_stream_failure_and_never_a_pending_retry(self):
        for code in ('stream_disconnected', 'empty_response'):
            with tempfile.TemporaryDirectory() as root:
                expected, _, terminal = self.legacy(root)
                terminal.update(terminal_status='failed', error_code=code)
                file = Path(root, 'worker-status.json')
                life = json.loads(file.read_text())
                life.update(state='failed', last_terminal={'turn_id':'completed-turn','status':'failed'},
                            retry={'state':'blocked','reason':'nontransient_or_unclassified'})
                def prepare():
                    file.write_text(json.dumps(life))
                    return prepare_replacement(root, expected, authorize=True, tree=lambda _: [],
                        terminal=lambda *_: terminal, probe=lambda _: {'state':'alive','token':'fixture'}, owner=lambda *_:True)
                for state in ('waiting','uncertain','submitted','dispatching'):
                    life['retry']['state'] = state
                    with self.assertRaises(RuntimeError): prepare()
                life['retry']['state'] = 'blocked'
                life['last_terminal']['turn_id'] = 'different'
                with self.assertRaises(RuntimeError): prepare()
                life['last_terminal']['turn_id'] = 'completed-turn'
                ticket = prepare()
                self.stopped(root)
                proof = verify_recovery(root, {**expected,'replacement_ticket':ticket}, absent=lambda _:True,
                                        tree=lambda _: [], terminal_reader=lambda *_:terminal)
                self.assertEqual(proof['terminal_status'],'failed')
                self.assertNotIn('interrupted_turn_id',proof)

    def test_failed_exact_overload_proof_requires_native_failed_and_does_not_fabricate_completion(self):
        with tempfile.TemporaryDirectory() as root:
            expected, _, terminal = self.legacy(root)
            terminal.update(terminal_status='failed', error_code='server_overloaded')
            ticket = prepare_replacement(root, expected, authorize=True, tree=lambda _: [], terminal=lambda *_: terminal,
                probe=lambda _: {'state':'alive','token':'fixture'}, owner=lambda *_: True)
            self.stopped(root)
            proof = verify_recovery(root, {**expected,'replacement_ticket':ticket}, absent=lambda _: True,
                                    tree=lambda _: [], terminal_reader=lambda *_: terminal)
            self.assertEqual(proof['terminal_status'], 'failed'); self.assertNotIn('completed_turn_id', proof)
            class Native:
                def rpc(self, *_): return {'data':[{'id':'completed-turn','status':'failed'}]}
            response = {'thread':{'id':expected['thread_id']},'model':expected['model'],'reasoningEffort':expected['effort']}
            receipt = confirm_native_terminal(Native(), proof, response)
            self.assertEqual(receipt['terminal_status'],'failed'); self.assertFalse(receipt['input_replayed'])
            class Wrong:
                def rpc(self, *_): return {'data':[{'id':'completed-turn','status':'completed'}]}
            with self.assertRaises(RuntimeError): confirm_native_terminal(Wrong(), proof, response)
            life = json.loads(Path(root,'worker-status.json').read_text())
            self.assertIsNone(life['last_terminal']); self.assertEqual(life['hold'],'stop')

    def test_replacement_host_preserves_stop_without_fabricating_terminal_or_replaying(self):
        from worker_host import Host
        with tempfile.TemporaryDirectory() as root:
            expected, ticket, terminal = self.legacy(root); self.stopped(root)
            proof = verify_recovery(root, {**expected, 'replacement_ticket': ticket}, absent=lambda _: True,
                                    tree=lambda _: [], terminal_reader=lambda *_: terminal)
            file = Path(root, 'proof.json'); file.write_text(json.dumps(proof))
            class Native:
                process_memory_bytes, memory_guard_verified = CAP, True
                def __init__(self): self.calls = []
                def rpc(self, method, params):
                    self.calls.append((method, params))
                    if method == 'thread/read': return {'thread': {'id': expected['thread_id'], 'status': {'type': 'notLoaded'}}}
                    if method == 'thread/resume': return {'thread': {'id': expected['thread_id']}, 'model':expected['model'], 'reasoningEffort':expected['effort']}
                    if method == 'thread/turns/list': return {'data':[{'id':'completed-turn', 'status':'completed'}]}
                    return {}
                def send(self, _): pass
                def close(self): pass
            native = Native(); original = validate_proof
            with patch('worker_host.validate_proof', side_effect=lambda state, file, **kw: original(state, file,
                       absent=lambda _: True, tree=lambda _: [], terminal_reader=lambda *_: terminal, **kw)):
                host = Host(root, expected['name'], expected['model'], expected['effort'], root, lambda _: native,
                            thread_id=expected['thread_id'], claim_unowned=True, process_memory_bytes=CAP, recovery_file=file)
            try:
                self.assertEqual(host.snapshot()['recovery']['prior_hold'], 'stop')
                self.assertTrue(host.snapshot()['recovery']['maintenance_stop_consumed'])
                self.assertIsNone(host.monitor.snapshot()['hold'])
                self.assertIsNone(host.monitor.snapshot()['last_terminal'])
                self.assertFalse(any(method in ('turn/start','turn/steer','thread/queue/add','thread/start') for method, _ in native.calls))
            finally: host.close()


if __name__ == '__main__':
    unittest.main()
