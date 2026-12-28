"""Finite IPC RPC checks against a fake owner connection only."""
import json
import unittest
import uuid
from types import SimpleNamespace
from worker_rpc import parse_request, validated_request, execute, safe_thread_read, safe_history_page, MAX_RPC_BYTES
from transport import ControlError

TID = str(uuid.uuid4())


class RpcTests(unittest.TestCase):
    def host(self):
        return SimpleNamespace(execution_route='private', thread_id=TID, model='gpt-6.1-sol', effort='high')

    def send(self):
        return {'method': 'turn/start', 'params': {'threadId': TID,
            'clientUserMessageId': str(uuid.uuid4()), 'input': [{'type': 'text', 'text': 'fixture'}]}}

    def test_exact_owner_and_no_configuration_or_daemon_routes(self):
        host = self.host()
        method, params = validated_request(host, self.send())
        self.assertEqual(method, 'turn/start')
        self.assertEqual((params['model'], params['effort']), ('gpt-6.1-sol', 'high'))
        for key, value in [('approvalPolicy','never'), ('sandboxPolicy',{}), ('config',{}), ('model','different'), ('effort','low'), ('threadId',str(uuid.uuid4()))]:
            request = self.send()
            request['params'][key] = value
            self.assertIn('error', execute(host, request))
        for method in ('initialize', 'thread/resume', 'thread/start', 'config/value/write', 'turn/interrupt', 'command/exec'):
            request = self.send()
            request['method'] = method
            self.assertIn('error', execute(host, request))
        host.execution_route = 'daemon'
        self.assertIn('error', execute(host, self.send()))

    def test_metadata_only_read_and_finite_json(self):
        host = self.host()
        self.assertEqual(validated_request(host, {'method':'thread/read', 'params':{'threadId':TID}}),
                         ('thread/read', {'threadId':TID, 'includeTurns':False}))
        with self.assertRaises(ValueError):
            validated_request(host, {'method':'thread/read','params':{'threadId':TID,'includeTurns':True}})
        for raw in (b'{"method":1,"method":2}', b'{"v":NaN}', b'[]', b'['*3000+b']'*3000, b'x'*(MAX_RPC_BYTES+1)):
            with self.assertRaises((ValueError,UnicodeError)):
                parse_request(raw)
        request = self.send()
        request['params']['input'][0]['text'] = 'x'*MAX_RPC_BYTES
        self.assertIn('error', execute(host, request))

    def test_native_not_submitted_refusal_is_preserved_without_second_rpc(self):
        calls=[]
        def rpc(method, params):
            calls.append(method)
            error=ControlError('failed to submit turn input: ActiveTurnNotSteerable { turn_kind: Compact }')
            error.rpc_code, error.rpc_data = -32603, None
            raise error
        host=self.host()
        host.connection=SimpleNamespace(rpc=rpc)
        reply=execute(host,self.send())
        self.assertEqual(reply['error']['code'],-32603)
        self.assertIn('ActiveTurnNotSteerable',reply['error']['message'])
        self.assertEqual(calls,['turn/start'])
        host.connection=SimpleNamespace(rpc=lambda *_: {'turn':{'id':'fixture-turn'}})
        self.assertEqual(execute(host,self.send()),{'result':{'turn':{'id':'fixture-turn'}}})

    def test_read_strips_tools_reasoning_commentary_and_unknown_fields(self):
        raw = {'thread': {'id': TID, 'status': {'type':'idle','unknown':'excluded'}, 'secret':'excluded', 'turns': [
            {'id':'turn', 'status':'completed', 'error':'excluded', 'items': [
                {'id':'message-id','type':'userMessage','content':[{'type':'text','text':'task'},{'type':'image','image_url':'excluded'}],'clientUserMessageId':'operation-id','unknown':'excluded'},
                {'id':'answer','type':'agentMessage','phase':'final_answer','text':'done','unknown':'excluded'},
                {'type':'agentMessage','phase':'commentary','text':'excluded'},
                {'type':'reasoning','text':'excluded'},
                {'type':'commandExecution','aggregatedOutput':'excluded'}]}]}}
        clean=safe_thread_read(raw,TID)
        self.assertNotIn('excluded',json.dumps(clean))
        items=clean['thread']['turns'][0]['items']
        self.assertEqual([item['type'] for item in items],['userMessage','agentMessage'])
        self.assertEqual(items[0]['id'],'message-id')
        self.assertEqual(items[1]['text'],'done')
        with self.assertRaises(ValueError): safe_thread_read(raw,'another-thread')

    def test_paged_reads_are_finite_exact_target_and_metadata_only(self):
        host = self.host()
        for method in ('thread/turns/list', 'thread/items/list'):
            params = {'threadId': TID, 'limit': 20, 'sortDirection': 'asc'}
            if method == 'thread/items/list': params['turnId'] = 'exact-turn'
            self.assertEqual(validated_request(host, {'method': method, 'params': params})[0], method)
            for key, value in [('limit', 0), ('limit', 51), ('limit', True), ('cursor', {'itemId': 'not-supported'}),
                               ('sortDirection', 'random'), ('threadId', str(uuid.uuid4())), ('config', {})]:
                with self.assertRaises(ValueError):
                    validated_request(host, {'method': method, 'params': {**params, key: value}})
        with self.assertRaises(ValueError):
            validated_request(host, {'method': 'thread/items/list', 'params': {'threadId': TID}})
        with self.assertRaises(ValueError):
            validated_request(host, {'method': 'thread/turns/list', 'params': {'threadId': TID, 'itemsView': 'full'}})

    def test_paged_items_keep_client_id_and_compact_but_never_private_content(self):
        params = {'threadId': TID, 'turnId': 'exact-turn', 'limit': 20}
        items = [{'id': 'input', 'type': 'userMessage', 'clientId': 'native-client-id', 'content': [{'type': 'text', 'text': 'task'}]},
                 {'id': 'compact', 'type': 'contextCompaction', 'private': 'EXCLUDED'},
                 {'id': 'commentary', 'type': 'agentMessage', 'phase': 'commentary', 'text': 'EXCLUDED'},
                 {'id': 'reason', 'type': 'reasoning', 'text': 'EXCLUDED'},
                 {'id': 'tool', 'type': 'commandExecution', 'aggregatedOutput': 'EXCLUDED'},
                 {'id': 'final', 'type': 'agentMessage', 'phase': 'final_answer', 'text': 'done'}]
        result = {'data': [{'turnId': 'exact-turn', 'item': item} for item in items], 'nextCursor': 'next-page'}
        safe = safe_history_page(result, 'thread/items/list', params)
        self.assertNotIn('EXCLUDED', json.dumps(safe))
        self.assertEqual([row['item']['type'] for row in safe['data']], ['userMessage', 'contextCompaction', 'agentMessage'])
        self.assertEqual(safe['data'][0]['item']['clientId'], 'native-client-id')
        self.assertEqual(safe['nextCursor'], 'next-page')
        result['data'][0]['turnId'] = 'wrong-turn'
        with self.assertRaises(ValueError): safe_history_page(result, 'thread/items/list', params)

    def test_paged_turns_strip_items_and_reject_oversized_or_bad_cursor(self):
        params = {'threadId': TID, 'limit': 1}
        result = {'data': [{'id': 'turn', 'status': 'completed', 'items': [{'text': 'EXCLUDED'}]}], 'nextCursor': None}
        safe = safe_history_page(result, 'thread/turns/list', params)
        self.assertEqual(safe['data'], [{'id': 'turn', 'status': 'completed'}])
        with self.assertRaises(ValueError): safe_history_page({**result, 'nextCursor': {}}, 'thread/turns/list', params)
        with self.assertRaises(ValueError): safe_history_page({**result, 'data': result['data'] * 2}, 'thread/turns/list', params)


if __name__ == '__main__':
    unittest.main()
