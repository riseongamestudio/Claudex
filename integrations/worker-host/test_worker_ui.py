"""Native UI adapter: fake authenticated IPC only, never a worker or turn."""
import hashlib
import json
from pathlib import Path
import tempfile
import unittest
import uuid

from worker_ui import execute, registration


class UiTests(unittest.TestCase):
    def fixture(self, root, *, adopted=False):
        actor, operation, thread = {'kind': 'codex', 'id': str(uuid.uuid4())}, str(uuid.uuid4()), str(uuid.uuid4())
        if adopted: actor['id'] = thread
        identity = json.dumps([actor, operation], ensure_ascii=False, separators=(',', ':'))
        state = Path(root) / 'worker-starts' / hashlib.sha256(identity.encode()).hexdigest()
        state.mkdir(parents=True)
        worker = {'thread_id': thread, 'state_dir': str(state.resolve()), 'pid': 123, 'name': 'Test worker',
                  'model': 'gpt-6.1-sol', 'effort': 'low', 'cwd': root}
        op = {'v': 1, 'actor': actor, 'operation_id': operation, 'phase': 'complete', 'execution_route': 'private', 'worker': worker}
        life = {'status': 'adopted' if adopted else 'created', 'thread_id': thread}
        if adopted: op['kind'] = 'worker-handoff'; life['handoff_id'] = operation
        else: op['result'] = {'delivery': {'to': {'app': 'codex', 'id': thread}, 'status': 'submitted', 'message_id': operation}}
        self.write(state / 'operation.json', op); self.write(state / 'lifecycle.json', life)
        _, epoch = registration(state, thread)
        status = {**worker, 'execution_route': 'private', 'status': 'active', 'host_closed': False}
        base = {'state_dir': str(state), 'thread_id': thread, 'epoch': epoch}
        return state, base, status, op

    def write(self, path, value): path.write_text(json.dumps(value), encoding='utf-8')

    def test_ui_state_proves_the_existing_private_owner_for_created_and_adopted_workers(self):
        for adopted in (False, True):
            with self.subTest(adopted=adopted), tempfile.TemporaryDirectory() as root:
                _, base, status, _ = self.fixture(root, adopted=adopted)
                calls = []
                def ipc(state, body, timeout): calls.append(body); return status
                result = execute({**base, 'action': 'state'}, ipc)
                self.assertTrue(result['control'])
                self.assertEqual(result['status'], {'type': 'active'})
                self.assertEqual(result['epoch'], base['epoch'])
                self.assertEqual(calls, [{'command': 'status'}])

    def test_disconnected_or_closed_owner_is_not_online_and_cannot_dispatch(self):
        for changes in ({'status': 'starting'}, {'status': 'disconnected'}, {'status': 'degraded'},
                        {'host_closed': True}, {'status': 'closed'}, {'status': 'disconnected', 'host_closed': True}):
            with self.subTest(changes=changes), tempfile.TemporaryDirectory() as root:
                _, base, status, _ = self.fixture(root)
                status.update(changes)
                calls = []
                def ipc(state, body, timeout): calls.append(body); return status
                result = execute({**base, 'action': 'state'}, ipc)
                self.assertFalse(result['control'])
                self.assertEqual(result['status']['type'], 'notLoaded')
                sent = execute({**base, 'action': 'send', 'operation_id': str(uuid.uuid4()), 'text': 'đúng worker'}, ipc)
                self.assertEqual(sent['state'], 'rejected')
                self.assertFalse(sent['may_have_sent'])
                self.assertFalse(sent['accepted'])
                temporary = changes.get('status') != 'closed' and not changes.get('host_closed')
                self.assertEqual(sent['retry_before_dispatch'], temporary)
                self.assertEqual(sent['reason_code'], 'worker_not_ready' if temporary else 'worker_closed')
                self.assertEqual(calls, [{'command': 'status'}, {'command': 'status'}])

    def test_send_after_status_race_preserves_operation_and_writes_once(self):
        with tempfile.TemporaryDirectory() as root:
            _, base, status, _ = self.fixture(root)
            value = {**base, 'action': 'send', 'operation_id': str(uuid.uuid4()), 'text': 'một lần'}
            writes = []
            def ipc(state, body, timeout):
                if body['command'] == 'status': return status
                writes.append(body['operation_id'])
                return {'status': 'accepted', 'thread_id': base['thread_id']}
            self.assertTrue(execute({**base, 'action': 'state'}, ipc)['control'])
            status['status'] = 'disconnected'
            self.assertTrue(execute(value, ipc)['retry_before_dispatch'])
            self.assertFalse(writes)
            status['status'] = 'active'
            self.assertTrue(execute(value, ipc)['accepted'])
            self.assertEqual(writes, [value['operation_id']])

    def test_image_input_requires_capable_owner_and_never_drops_an_attachment(self):
        with tempfile.TemporaryDirectory() as root:
            _, base, status, _ = self.fixture(root)
            calls = []
            def ipc(state,body,timeout):
                if body['command']=='status': return status
                calls.append(body)
                return {'status':'accepted','thread_id':base['thread_id']}
            value = {**base,'action':'send','operation_id':str(uuid.uuid4()),'text':'',
                     'images':['data:image/png;base64,iVBORw0KGgo=']}
            self.assertFalse(execute(value,ipc)['may_have_sent'])
            self.assertEqual(calls,[])
            status['image_input_version']=1
            self.assertEqual(execute(value,ipc)['state'],'accepted')
            self.assertEqual(len(calls),1)
            self.assertEqual(calls[0]['images'],value['images'])

    def test_send_uses_one_host_send_with_the_same_id_and_no_alternate_rpc(self):
        with tempfile.TemporaryDirectory() as root:
            _, base, status, _ = self.fixture(root)
            calls, operation = [], str(uuid.uuid4())
            def ipc(state, body, timeout):
                calls.append(body)
                return status if body['command'] == 'status' else {'status': 'accepted', 'thread_id': base['thread_id'], 'turn_id': 'turn'}
            result = execute({**base, 'action': 'send', 'operation_id': operation, 'text': '> trích dẫn\n\nLời người dùng'}, ipc)
            self.assertEqual(result['state'], 'accepted')
            self.assertEqual(calls, [{'command': 'status'}, {'command': 'send', 'operation_id': operation, 'text': '> trích dẫn\n\nLời người dùng'}])

    def test_unconfirmed_send_is_not_repeated_or_routed_to_desktop(self):
        with tempfile.TemporaryDirectory() as root:
            _, base, status, _ = self.fixture(root)
            calls = []
            def ipc(state, body, timeout):
                calls.append(body['command'])
                if body['command'] == 'status': return status
                raise TimeoutError('PRIVATE-ERROR')
            result = execute({**base, 'action': 'send', 'operation_id': str(uuid.uuid4()), 'text': 'one'}, ipc)
            self.assertEqual(result['state'], 'uncertain')
            self.assertTrue(result['may_have_sent'])
            self.assertEqual(calls, ['status', 'send'])
            self.assertNotIn('PRIVATE-ERROR', json.dumps(result))

    def test_wrong_owner_or_epoch_never_reaches_send(self):
        for field, value in [('pid', 456), ('thread_id', str(uuid.uuid4())), ('execution_route', 'daemon'), ('effort', 'high')]:
            with self.subTest(field=field), tempfile.TemporaryDirectory() as root:
                _, base, status, _ = self.fixture(root)
                status[field] = value
                calls = []
                def ipc(state, body, timeout): calls.append(body['command']); return status
                with self.assertRaises(ValueError): execute({**base, 'action': 'send', 'operation_id': str(uuid.uuid4()), 'text': 'one'}, ipc)
                self.assertEqual(calls, ['status'])
                with self.assertRaises(ValueError): execute({**base, 'epoch': 'stale', 'action': 'state'}, ipc)

    def test_registration_change_between_status_and_send_never_dispatches(self):
        with tempfile.TemporaryDirectory() as root:
            state, base, status, op = self.fixture(root)
            calls = []
            def ipc(state_arg, body, timeout):
                calls.append(body['command']); op['worker']['pid'] = 999; self.write(state / 'operation.json', op); return status
            with self.assertRaises(ValueError): execute({**base, 'action': 'send', 'operation_id': str(uuid.uuid4()), 'text': 'one'}, ipc)
            self.assertEqual(calls, ['status'])

    def test_incomplete_or_nonprivate_registration_is_not_an_alternate_writer(self):
        for field, value in [('phase', 'launching'), ('execution_route', 'daemon')]:
            with self.subTest(field=field), tempfile.TemporaryDirectory() as root:
                state, base, _, op = self.fixture(root)
                op[field] = value; self.write(state / 'operation.json', op)
                with self.assertRaises(ValueError): execute({**base, 'action': 'state'}, lambda *_: self.fail('must not contact IPC'))


    def test_picker_reads_owner_and_never_starts_a_turn(self):
        with tempfile.TemporaryDirectory() as root:
            _, base, status, _ = self.fixture(root, adopted=True)
            status['models_version'] = 1
            rows = [{'model':'m', 'efforts':[{'value':'medium'}]}]
            def ipc(state, body, timeout):
                if body['command'] == 'status': return status
                self.assertEqual(body, {'command':'models', 'thread_id':base['thread_id'], 'expected_pid':123})
                return {**status,'models':rows}
            self.assertEqual(execute({**base,'action':'models'},ipc)['models'],rows)

    def test_old_host_picker_uses_only_visible_codex_models_and_no_instructions(self):
        from unittest.mock import patch
        with tempfile.TemporaryDirectory() as root, patch.dict('os.environ', {'CODEX_HOME':root}):
            _, base, status, _ = self.fixture(root)
            model = {'slug':'m','visibility':'list','supported_reasoning_levels':[{'effort':'low'}],
                     'model_messages':'private'}
            self.write(Path(root)/'models_cache.json', {'models':[model,{**model,'slug':'hidden','visibility':'hide'}]})
            reply = execute({**base,'action':'models'},lambda *args:status)
            self.assertEqual([row['model'] for row in reply['models']],['m'])
            self.assertNotIn('private',json.dumps(reply))

    def test_only_idle_owner_may_apply_a_picker_change_and_an_unknown_reply_never_replays(self):
        with tempfile.TemporaryDirectory() as root:
            _,base,status,_=self.fixture(root,adopted=True)
            value={**base,'action':'configure','operation_id':str(uuid.uuid4()),'model':'m','effort':'high'}
            calls=[]
            def ipc(state,body,timeout):
                if body['command']=='status': return status
                self.assertEqual(body,{'command':'configure','thread_id':base['thread_id'],
                                       'expected_pid':123,'model':'m','effort':'high'})
                calls.append(body)
                if len(calls)>1: raise TimeoutError()
                return {'configured':True,'pid':123,'thread_id':base['thread_id'],'model':'m','effort':'high'}
            self.assertEqual(execute(value,ipc)['state'],'rejected')
            self.assertFalse(calls)
            status['status']='idle'
            self.assertEqual(execute(value,ipc)['state'],'accepted')
            self.assertEqual(execute({**value,'operation_id':str(uuid.uuid4())},ipc)['state'],'uncertain')
            self.assertEqual(len(calls),2)

if __name__ == '__main__': unittest.main()
