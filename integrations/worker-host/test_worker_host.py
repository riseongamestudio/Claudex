"""Offline fixtures only: never starts Codex, a daemon, or a live thread."""
import json
from pathlib import Path
import tempfile
import subprocess
import sys
import unittest
import uuid
from unittest.mock import patch
from worker_host import Host, send_json, receive_json, MAX_IPC
from transport import DaemonProxy, ControlError
import transport

TID = str(uuid.uuid4())


class ModelTests(unittest.TestCase):
    def test_catalog_refresh_only_for_idle_private_owner_and_never_replay(self):
        with tempfile.TemporaryDirectory() as directory, patch('worker_host.installed_bridge_build', return_value='new'):
            fake = Fake(None, loaded='idle')
            host = Host(directory, 'Catalog check', 'gpt-6.1-sol', 'high', directory, lambda _: fake)
            try:
                reloads = []
                rpc = fake.rpc
                def observe(method, params, **kwargs):
                    if method == 'config/mcpServer/reload':
                        reloads.append(params)
                        if len(reloads) == 1: raise TimeoutError()
                    return rpc(method, params)
                fake.rpc = observe
                host.bridge_build='old'
                host.refresh_bridge(before_turn=True)
                host.execution_route='private'
                host.status='active'
                host.refresh_bridge(before_turn=True)
                host.status='idle'
                fake.loaded='active'
                host.refresh_bridge(before_turn=True)
                self.assertEqual(reloads,[])
                fake.loaded='idle'
                host.refresh_bridge(before_turn=True)
                self.assertEqual(host.bridge_build,'old')
                op=str(uuid.uuid4())
                for _ in range(2):
                    self.assertEqual(host.send(op,'hello')['status'],'accepted')
                host.refresh_bridge(before_turn=True)
                self.assertEqual(reloads,[{},{}])
                self.assertEqual(host.snapshot()['bridge_build'],'new')
                self.assertEqual(host.turn_settings,{'model':'gpt-6.1-sol','effort':'high'})
                self.assertEqual([m for m,p in fake.calls].count('turn/start'),1)
            finally:
                host.close()

    def test_account_pages_and_denials(self):
        from worker_host import verify_model, UnsupportedWorkerModel, WorkerCatalogUnavailable
        class Catalog:
            def rpc(self, method, params):
                assert method == 'model/list' and not params['includeHidden']
                if not params.get('cursor'):
                    return {'data': [], 'nextCursor':'next'}
                return {'data':[{'model':'gpt-6.3-astra','supportedReasoningEfforts':[{'reasoningEffort':'high'}]}]}
        verify_model(Catalog(), 'gpt-6.3-astra', 'high')
        for name, effort in [('missing','high'),('gpt-6.3-astra','low')]:
            with self.assertRaises(UnsupportedWorkerModel): verify_model(Catalog(), name, effort)
        with self.assertRaises(WorkerCatalogUnavailable): verify_model(None, 'missing','high')

    def test_idle_only_verified_configuration_no_hidden_input(self):
        from worker_rpc import validated_request
        with tempfile.TemporaryDirectory() as directory:
            fake = Fake(None, loaded='idle')
            host = Host(directory, 'Model fixture', 'gpt-6.1-sol', 'high', directory, lambda _: fake)
            try:
                host.execution_route='private'
                change = dict(thread_id=TID, model='gpt-6.1-sol', effort='low')
                host.status = 'active'
                self.assertEqual(host.configure(change)['error'], 'not_idle')
                host.status = 'idle'
                self.assertEqual(host.configure(dict(change, model='unknown'))['error'], 'unsupported_model_effort')
                self.assertEqual(host.configure(dict(change, thread_id=str(uuid.uuid4())))['error'], 'wrong_owner')
                self.assertTrue(host.configure(change)['configured'])
                self.assertFalse(any(m.startswith('turn/') for m, _ in fake.calls))
                self.assertEqual(host.snapshot()['effort'], 'low')
                self.assertEqual(host.snapshot()['registration']['effort'], 'high')
                self.assertEqual(json.loads((Path(directory)/'status.json').read_text())['turn_settings']['effort'], 'low')
                _, params = validated_request(host, {'method':'turn/start','params':{'threadId':TID,
                    'clientUserMessageId':str(uuid.uuid4()),'input':[{'type':'text','text':'task'}]}})
                self.assertEqual(params['effort'], 'low')
                host.send(str(uuid.uuid4()), 'fixture')
                self.assertEqual(fake.calls[-1][1]['effort'],'low')
                host.monitor.control('pause')
                self.assertEqual(host.configure(change)['error'],'not_idle')
            finally: host.close()

    def test_unknown_model_rejected_before_thread_creation(self):
        from worker_host import UnsupportedWorkerModel
        with tempfile.TemporaryDirectory() as directory:
            fake = Fake(None)
            with self.assertRaises(UnsupportedWorkerModel):
                Host(directory, 'Model check', 'unlisted', 'high', directory, lambda _: fake)
            self.assertFalse(any(m.startswith(('thread/', 'turn/')) for m, _ in fake.calls))


class Fake:
    def __init__(self, event, loaded='notLoaded', fail=False):
        self.event, self.loaded, self.fail = event, loaded, fail
        self.calls, self.notifications, self.closed = [], [], False

    def rpc(self, method, params):
        self.calls.append((method, params))
        if method == 'thread/read':
            return {'thread': {'id': TID, 'status': {'type': self.loaded}}}
        if method == 'model/list': return {'data':[{'model':'gpt-6.1-sol','supportedReasoningEfforts':[{'reasoningEffort':'high'}, {'reasoningEffort':'low'}]}]}
        if method in ('thread/start', 'thread/resume'):
            return {'thread': {'id': TID}}
        if method == 'turn/start':
            if self.fail:
                raise TimeoutError('synthetic lost ACK')
            return {'turn': {'id': 'turn-one'}}
        return {'userAgent': 'offline-fixture'}

    def send(self, value):
        self.notifications.append(value)

    def close(self):
        self.closed = True


class Tests(unittest.TestCase):
    def make(self, directory, **options):
        self.fake = None
        loaded = options.pop('loaded', 'notLoaded')
        fail = options.pop('fail', False)
        def factory(event):
            self.fake = Fake(event, loaded, fail)
            return self.fake
        return Host(directory, 'Kiểm giao tiếp', 'gpt-6.1-sol', 'high', directory, factory, **options)

    def test_lost_large_event_rechecks_only_same_owner_and_turn(self):
        with tempfile.TemporaryDirectory() as directory:
            host = self.make(directory)
            try:
                fake = self.fake
                host.event(fake, {'method': 'turn/started', 'params': {'threadId': TID, 'turn': {'id': 'active'}}})
                calls = []
                def rpc(method, params):
                    calls.append((method, params))
                    if method == 'thread/read':
                        return {'thread': {'id': TID, 'status': {'type':'idle'}}}
                    return {'data': [{'id':'active','status':'completed'}]}
                fake.rpc = rpc
                host._check_lost_frame(fake, 'older')
                self.assertEqual(host.turn_id, 'active')
                host._check_lost_frame(fake, 'active')
                self.assertEqual(host.status, 'idle')
                prior = host.snapshot()['activity']
                host.event(fake, {'method': 'item/completed', 'params': {'threadId': TID, 'turnId': 'active',
                    'item': {'type': 'commandExecution'}}})
                self.assertEqual(host.snapshot()['activity'], prior)
                self.assertEqual(host.snapshot()['lifecycle']['last_terminal']['turn_id'], 'active')
                self.assertEqual([m for m, _ in calls], ['thread/read','thread/turns/list'] * 2)
                self.assertFalse(calls[0][1]['includeTurns'])
                self.assertEqual(calls[1][1]['itemsView'], 'notLoaded')
                host.event(fake, {'method': '_disconnected', 'params': {'reason':'secret request',
                    'bytes':123,'engine_alive': True}})
                detail = host.snapshot()['reader_diagnostic']
                self.assertEqual(detail, {'type':'reader_closed','bytes':123,'engine_alive':True})
            finally:
                host.close()

    def test_user_image_only_and_caption_are_one_idempotent_native_input(self):
        with tempfile.TemporaryDirectory() as directory:
            host = self.make(directory)
            image = 'data:image/png;base64,iVBORw0KGgo='
            try:
                operation = str(uuid.uuid4())
                receipt = host.send(operation, '', [image])
                self.assertEqual(receipt['status'],'accepted')
                self.assertEqual(host.send(operation,'',[image]),receipt)
                with self.assertRaises(ValueError): host.send(operation,'',[image,image])
                for bad in (['file:///secret'], ['https://example.org/x'], [image]*7, ['data:image/png;base64,bm8=']):
                    with self.assertRaises(ValueError): host.send(str(uuid.uuid4()),'test',bad)
                host.send(str(uuid.uuid4()),'Chú thích',[image])
                turns = [p['input'] for m,p in self.fake.calls if m=='turn/start']
                self.assertEqual(turns, [[{'type':'image','url':image}],
                    [{'type':'text','text':'Chú thích'},{'type':'image','url':image}]])
                self.assertNotIn(image,host.operations_file.read_text())
            finally:
                host.close()

    def test_active_idle_and_duplicate(self):
        with tempfile.TemporaryDirectory() as directory:
            host = self.make(directory)
            try:
                op = str(uuid.uuid4())
                first = host.send(op, 'first')
                self.assertEqual(first['status'], 'accepted')
                self.assertEqual(host.send(op, 'first'), first)
                self.assertEqual(sum(m == 'turn/start' for m, _ in self.fake.calls), 1)
                with self.assertRaises(ValueError):
                    host.send(op, 'changed')
                host.event(self.fake, {'method': 'turn/started', 'params': {'threadId': TID, 'turn': {'id': 'turn-one'}}})
                self.assertEqual(host.status, 'active')
                self.assertEqual(host.send(str(uuid.uuid4()), 'during turn')['status'], 'accepted')
                host.event(self.fake, {'method': 'turn/completed', 'params': {'threadId': TID, 'turn': {'id': 'turn-one', 'status': 'completed'}}})
                self.assertEqual(host.status, 'idle')
                self.assertFalse(self.fake.closed)
                sent = next(p for m, p in self.fake.calls if m == 'turn/start')
                self.assertEqual((sent['model'], sent['effort']), ('gpt-6.1-sol', 'high'))
            finally:
                host.close()

    def test_uncertain_persists_without_resend(self):
        with tempfile.TemporaryDirectory() as directory:
            op = str(uuid.uuid4())
            host = self.make(directory, fail=True)
            self.assertEqual(host.send(op, 'hello')['status'], 'unknown')
            host.close()
            host = self.make(directory, claim_unowned=True)
            try:
                self.assertEqual(host.send(op, 'hello')['status'], 'unknown')
                self.assertFalse(any(m == 'turn/start' for m, _ in self.fake.calls))
                self.assertTrue(any(m == 'thread/resume' for m, _ in self.fake.calls))
            finally:
                host.close()

    def test_refuse_loaded_and_unclaimed(self):
        for state, claim in [('active', True), ('idle', True), ('notLoaded', False)]:
            with self.subTest(state=state, claim=claim), tempfile.TemporaryDirectory() as directory:
                with self.assertRaises(RuntimeError):
                    self.make(directory, thread_id=TID, claim_unowned=claim, loaded=state)
                # External threads now require runner consent before connecting.
                self.assertIsNone(self.fake)

    def test_approval_never_autoanswered(self):
        with tempfile.TemporaryDirectory() as directory:
            host = self.make(directory)
            try:
                before = len(self.fake.notifications)
                host.event(self.fake, {'method': 'item/commandExecution/requestApproval', 'id': 7,
                                      'params': {'threadId': TID}})
                host.event(self.fake, {'method': 'item/commandExecution/requestApproval', 'id': 8,
                                      'params': {'threadId': str(uuid.uuid4())}})
                self.assertEqual(len(self.fake.notifications), before)
                self.assertEqual(list(host.pending), ['7'])
            finally:
                host.close()

    def test_compact_queue_only_after_exact_refusal(self):
        with tempfile.TemporaryDirectory() as directory:
            host = self.make(directory)
            original = self.fake.rpc
            def refused(method, params):
                if method == 'turn/start':
                    error = ControlError('failed to submit turn input: ActiveTurnNotSteerable { turn_kind: Compact }')
                    error.rpc_code, error.rpc_data = -32603, None
                    raise error
                if method == 'thread/queue/add':
                    return {'queuedSubmission': {'id': 'q-one', 'clientUserMessageId': params['clientUserMessageId'], 'input': params['input']}}
                return original(method, params)
            self.fake.rpc = refused
            try:
                receipt = host.send(str(uuid.uuid4()), 'queued')
                self.assertEqual((receipt['status'], receipt['queue_id']), ('accepted', 'q-one'))
            finally:
                host.close()

    def test_json_ipc_bounded_and_no_event_payload(self):
        class Pipe:
            def send_bytes(self, body): self.body = body
            def recv_bytes(self, limit):
                self.limit = limit
                return self.body
        pipe = Pipe()
        send_json(pipe, {'text': 'Tiếng Việt'})
        self.assertEqual(receive_json(pipe), {'text': 'Tiếng Việt'})
        self.assertEqual(pipe.limit, MAX_IPC)
        with self.assertRaises(ValueError):
            send_json(pipe, {'text': 'x' * MAX_IPC})
        with tempfile.TemporaryDirectory() as directory:
            host = self.make(directory)
            host.event(self.fake, {'method': 'item/completed', 'params': {'threadId': TID, 'text': 'PRIVATE-PAYLOAD'}})
            host.close()
            self.assertNotIn('PRIVATE-PAYLOAD', (Path(directory) / 'events.jsonl').read_text())

    def test_actual_proxy_wire_without_codex(self):
        fixture = r'''
import sys, json, hashlib, base64, struct
i=sys.stdin.buffer;o=sys.stdout.buffer
def exact(n):
 b=bytearray()
 while len(b)<n:
  p=i.read(n-len(b))
  if not p:raise EOFError()
  b.extend(p)
 return bytes(b)
h=bytearray()
while not h.endswith(b'\r\n\r\n'):h.extend(exact(1))
k=next(x.split(b':',1)[1].strip() for x in h.split(b'\r\n') if x.lower().startswith(b'sec-websocket-key:'))
a=base64.b64encode(hashlib.sha1(k+b'258EAFA5-E914-47DA-95CA-C5AB0DC85B11').digest())
o.write(b'HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: '+a+b'\r\n\r\n');o.flush()
while True:
 try:f,s=exact(2)
 except EOFError:break
 n=s&127
 if n==126:n=struct.unpack('>H',exact(2))[0]
 elif n==127:n=struct.unpack('>Q',exact(8))[0]
 assert s&128
 k=exact(4);p=bytes(v^k[x%4] for x,v in enumerate(exact(n)))
 if f&15==8:break
 v=json.loads(p)
 if 'id' not in v:continue
 p=json.dumps({'id':v['id'],'result':{'ok':True}}).encode()
 o.write(bytes([129,len(p)])+p);o.flush()
'''
        with tempfile.TemporaryDirectory() as directory:
            script = Path(directory) / 'fake_proxy.py'
            script.write_text(fixture)
            real_popen = subprocess.Popen
            def fake_popen(argv, **options):
                self.assertEqual(argv, [sys.executable, 'app-server', 'proxy'])
                return real_popen([sys.executable, '-u', str(script)], **options)
            with patch.object(transport.subprocess, 'Popen', fake_popen):
                proxy = DaemonProxy(sys.executable, lambda *_: None, directory)
                try:
                    self.assertEqual(proxy.rpc('fixture', {}), {'ok': True})
                finally:
                    proxy.close()
                self.assertIsNotNone(proxy.process.poll())


if __name__ == '__main__':
    unittest.main()
