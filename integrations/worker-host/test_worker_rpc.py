"""Finite IPC RPC checks against a fake owner connection only."""
import json
import unittest
import uuid
from types import SimpleNamespace
from worker_rpc import parse_request, validated_request, execute, safe_thread_read, MAX_RPC_BYTES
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
        self.assertEqual(validated_request(host, {'method':'thread/read','params':{'threadId':TID,'includeTurns':True}})[1]['includeTurns'],True)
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


if __name__ == '__main__':
    unittest.main()
