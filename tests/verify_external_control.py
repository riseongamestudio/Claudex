"""External gateway tests: fake adapters only; no installed Desktop/CLI contact."""
from concurrent.futures import ThreadPoolExecutor
import copy
import json
from pathlib import Path
import sys
import tempfile
import threading
import uuid
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'app'))
from external_control import ExternalControl
from external_desktop import DesktopError
from control import ControlError
from desktop_relay import RelayError

DESKTOP, SHARED, QUEUE, MISSING = (str(uuid.uuid4()) for _ in range(4))
metadata = {DESKTOP: {'desktop': True}, SHARED: {'desktop': False}, QUEUE: {'desktop': False}}

class EmptyRelay:
    def pending(self): return {'alive':False,'pending':[]}
    def features(self): return {'alive':False}


with tempfile.TemporaryDirectory() as folder:
    class ConfiguredOfflineRelay(EmptyRelay):
        def readiness(self): return {'code': 'desktop_reload_required', 'reason': 'Fixture native relay needs reload'}
    class CarrierMustNotRun:
        def capabilities(self, *_): raise AssertionError('Never substitute a carrier chat for configured human input')
        def send(self, *_): raise AssertionError('Never delegate human input on native integration failure')
    gateway = ExternalControl(folder, folder, 'unused.exe', metadata.get,
                              desktop=CarrierMustNotRun(), relay=ConfiguredOfflineRelay())
    state = gateway.capabilities(DESKTOP)
    assert not state['can_send'] and state['transport'] == 'desktop-native'
    assert state['integration_status'] == 'desktop_reload_required'
    try:
        gateway.perform({'action': 'send', 'thread_id': DESKTOP, 'transport': 'desktop-native',
                         'text': 'Do not delegate this', 'operation_id': str(uuid.uuid4())})
    except ControlError as error:
        assert 'needs reload' in str(error)
    else:
        raise AssertionError('Offline native transport accepted a human message')

class CompletionNotifier:
    def __init__(self): self.calls=[]
    def show_completed(self, *args): self.calls.append(args)

with tempfile.TemporaryDirectory() as folder:
    import time
    rows=[]; notifier=CompletionNotifier()
    gateway=ExternalControl(folder,folder,'unused.exe',metadata.get,notifier=notifier,
                            relay=EmptyRelay(),completion_reader=lambda:rows)
    rows.append({'thread_id':DESKTOP,'turn_id':'finished-turn','at':time.time()-60,'title':'Old task','body':'Old result','status':'completed'})
    gateway.notify_completed(); assert not notifier.calls, 'Startup must not alert old completed chats'
    rows.append({'thread_id':DESKTOP,'turn_id':'new-finished-turn','at':time.time(),'title':'New task','body':'Final result','status':'completed'})
    gateway.notify_completed(); gateway.notify_completed()
    assert len(notifier.calls)==1 and notifier.calls[0][3]=='Final result'

class Relay:
    def __init__(self, rows): self.rows=copy.deepcopy(rows);self.calls=[];self.reads=0;self.error=None
    def pending(self): self.reads+=1;return {'alive':True,'pending':copy.deepcopy(self.rows)}
    def features(self): return {'alive':True}
    def respond(self, body):
        self.calls.append(copy.deepcopy(body))
        if self.error: raise self.error
        matches=[row for row in self.rows if all(type(row[field]) is type(body[field]) and row[field]==body[field]
                 for field in ('epoch','request_instance','request_id','thread_id','turn_id'))]
        assert len(matches)==1,'Gateway must preserve exact native request identity'
        self.rows.remove(matches[0]);return {'submitted':True}

class Desktop:
    def __init__(self): self.calls=[]; self.reads=[]; self.error=None
    def capabilities(self, tid):
        self.reads.append(tid)
        return {'thread_id':tid,'can_send':True,'can_respond':False,'can_interrupt':False,'reason':'Desktop text only'}
    def send(self, tid, text, operation):
        self.calls.append((tid,text,operation))
        if self.error: raise self.error
        return {'accepted':True,'thread_id':tid,'transport':'desktop'}

class Cli:
    def __init__(self): self.calls=[]; self.reads=[]; self.closed=0
    def capabilities(self, tid):
        self.reads.append(tid)
        return {'transport':'shared-cli-daemon' if tid==SHARED else 'cli-queue',
                'loaded':tid==SHARED,'send_text':True}
    def perform(self, body): self.calls.append(copy.deepcopy(body)); return {'accepted':True,'thread_id':body['thread_id']}
    def snapshot(self, **options): return {'threads':[{'id':SHARED,'status':'idle'}],'pending':[]}
    def close(self): self.closed+=1

def payload(tid=DESKTOP, action='send', transport='desktop', **extra):
    return {'thread_id':tid,'action':action,'transport':transport,'operation_id':str(uuid.uuid4()),
            **({'text':'  Exact Unicode tin nhắn\n<quoted>  '} if action=='send' else {}),**extra}

def rejected(fn, status=409):
    try: fn()
    except ControlError as error: assert error.status==status,(error.status,str(error))
    else: raise AssertionError('Unsupported command unexpectedly succeeded')

with tempfile.TemporaryDirectory() as directory:
    folder=Path(directory); desktop=Desktop();cli=Cli()
    gateway=ExternalControl(folder,folder,'unused-fake.exe',metadata.get,desktop=desktop,cli=cli,relay=EmptyRelay())
    assert not desktop.calls and not desktop.reads and not cli.calls and not cli.reads
    assert not list(folder.iterdir()),'Constructing the gateway must not create a command ledger or send anything'
    capabilities=gateway.capabilities(DESKTOP)
    assert capabilities['transport']=='desktop' and capabilities['can_send'] and not capabilities['can_respond']
    assert not desktop.calls and not cli.calls,'Capability reads are never writes'
    command=payload(); result=gateway.perform(command)
    assert desktop.calls==[(DESKTOP,command['text'],command['operation_id'])]
    assert not cli.calls
    assert gateway.perform(dict(reversed(list(command.items()))))==result
    assert len(desktop.calls)==1,'Same operation ID and exact payload must be replayed from the ledger'
    restarted=ExternalControl(folder,folder,'unused-fake.exe',metadata.get,desktop=desktop,cli=cli,relay=EmptyRelay())
    assert restarted.perform(command)==result and len(desktop.calls)==1,'Deduplication must survive restart'
    rejected(lambda:restarted.perform({**command,'text':'different'}))
    rejected(lambda:restarted.perform({**command,'thread_id':SHARED}))
    assert len(desktop.calls)==1 and not cli.calls
    saved=json.loads((folder/'operations.json').read_text())
    assert saved[command['operation_id']]['state']=='complete'
    assert command['text'] not in json.dumps(saved),'The operation ledger stores a digest, not message text'
    for action in ('connect','respond','interrupt'):
        rejected(lambda action=action:gateway.perform(payload(action=action,response={'decision':'accept'})))
    rejected(lambda:gateway.perform(payload(transport='shared-cli-daemon')))
    rejected(lambda:gateway.perform(payload(MISSING)))
    assert not cli.calls and len(desktop.calls)==1,'Blocked Desktop requests must never fall back to CLI'
    shared=gateway.capabilities(SHARED)
    assert shared['can_respond'] and shared['can_interrupt'] and shared['transport']=='shared-cli-daemon'
    gateway.perform(payload(SHARED,'connect','shared-cli-daemon'))
    assert cli.calls[-1]['action']=='attach' and cli.calls[-1]['thread_id']==SHARED
    gateway.perform(payload(SHARED,'respond','shared-cli-daemon',request_key='request-exact',response={'answers':{'q':{'answers':['A']}}}))
    assert cli.calls[-1]['action']=='respond' and cli.calls[-1]['request_key']=='request-exact'
    gateway.perform(payload(QUEUE,transport='cli-queue'))
    assert cli.calls[-1]['action']=='queue' and cli.calls[-1]['thread_id']==QUEUE
    for action in ('connect','respond','interrupt'):
        before=len(cli.calls)
        rejected(lambda action=action:gateway.perform(payload(QUEUE,action,'cli-queue')))
        assert len(cli.calls)==before
    snapshot=gateway.snapshot()
    assert snapshot['threads'][0]['external'] is True and snapshot['threads'][0]['id']==SHARED
    gateway.close();assert cli.closed==1

for may_have_sent in (False,True):
    with tempfile.TemporaryDirectory() as directory:
        desktop=Desktop();cli=Cli();desktop.error=DesktopError('fake unavailable',may_have_sent=may_have_sent)
        gateway=ExternalControl(directory,directory,'unused.exe',metadata.get,desktop=desktop,cli=cli,relay=EmptyRelay())
        command=payload()
        rejected(lambda:gateway.perform(command),504 if may_have_sent else 409)
        restarted=ExternalControl(directory,directory,'unused.exe',metadata.get,desktop=desktop,cli=cli,relay=EmptyRelay())
        rejected(lambda:restarted.perform(command))
        assert len(desktop.calls)==1 and not cli.calls,'A failure or uncertain result cannot auto retry or change transports'

with tempfile.TemporaryDirectory() as directory:
    desktop=Desktop();cli=Cli();gateway=ExternalControl(directory,directory,'unused.exe',metadata.get,desktop=desktop,cli=cli,relay=EmptyRelay())
    command=payload()
    with ThreadPoolExecutor(max_workers=6) as pool: results=list(pool.map(lambda _:gateway.perform(command),range(6)))
    assert all(result==results[0] for result in results) and len(desktop.calls)==1

with tempfile.TemporaryDirectory() as directory:
    entered,release=threading.Event(),threading.Event()
    class BlockedDesktop(Desktop):
        def send(self,*args):
            entered.set();assert release.wait(3),'Test fixture did not release the synthetic send'
            return super().send(*args)
    desktop=BlockedDesktop();cli=Cli();gateway=ExternalControl(directory,directory,'unused.exe',metadata.get,desktop=desktop,cli=cli,relay=EmptyRelay())
    command=payload()
    with ThreadPoolExecutor(max_workers=5) as pool:
        submitted=pool.submit(gateway.perform,command)
        try:
            assert entered.wait(2)
            duplicate=pool.submit(gateway.perform,command)
            pending=pool.submit(gateway.relay_pending)
            snapshot=pool.submit(gateway.snapshot)
            assert pending.result(timeout=.5)==[],'A blocked send must not hold pet/pending state hostage'
            assert snapshot.result(timeout=.5)['pending']==[],'State polling stays responsive while Desktop delivery waits'
            assert not submitted.done() and not duplicate.done(),'Fixture must still be blocked while the state reads complete'
        finally: release.set()
        assert submitted.result(timeout=2)==duplicate.result(timeout=2)
    assert len(desktop.calls)==1,'Separating state and action locks must preserve durable operation deduplication'

def native(request_id=7, epoch='engine-epoch-fixture', instance=None):
    return {'epoch':epoch,'request_instance':instance or 'request-'+str(type(request_id).__name__),'request_id':request_id,'thread_id':DESKTOP,'turn_id':'exact-turn',
            'method':'item/tool/requestUserInput','params':{'questions':[{'id':'q','question':'Fixture?'}]},'state':'pending'}

with tempfile.TemporaryDirectory() as directory:
    desktop,cli,relay=Desktop(),Cli(),Relay([native(7),native('7')])
    gateway=ExternalControl(directory,directory,'unused.exe',metadata.get,desktop=desktop,cli=cli,relay=relay)
    assert relay.reads==0 and not relay.calls,'Construction must not contact or respond to a relay'
    view=gateway.snapshot();pending=view['pending'];assert len(pending)==2
    assert pending[0]['key']!=pending[1]['key'],'Integer and string RPC IDs cannot share a request key'
    assert all(row['transport']=='desktop-relay' and not {'epoch','request_id','request_instance'}.intersection(row) for row in pending)
    assert DESKTOP not in [thread['id'] for thread in view['threads']],'Pending requests must not fabricate Desktop ownership'
    assert gateway.capabilities(DESKTOP)['can_respond'] is True
    response={'answers':{'q':{'answers':['Exact answer']}}}
    command=payload(action='respond',transport='desktop-relay',request_key=pending[0]['key'],response=response)
    catalog_reads=len(desktop.reads);gateway.cache.clear()
    first=gateway.perform(command);assert len(desktop.reads)==catalog_reads,'A native relay answer must not wait on a separate Desktop text catalog probe'
    assert len(relay.calls)==1 and relay.calls[0]=={
        'epoch':'engine-epoch-fixture','request_instance':'request-int','request_id':7,'thread_id':DESKTOP,'turn_id':'exact-turn','response':response}
    assert gateway.perform(command)==first and len(relay.calls)==1
    restarted=ExternalControl(directory,directory,'unused.exe',metadata.get,desktop=desktop,cli=cli,relay=relay)
    assert restarted.perform(command)==first and len(relay.calls)==1,'Relay operation receipts survive restart'
    assert all(row['key']!=pending[0]['key'] for row in gateway.relay_pending()),'Successful native response removes the resolved request'
    raw=payload(text='  Desktop message stays raw\n<not an approval>  ');gateway.perform(raw)
    assert desktop.calls==[(DESKTOP,raw['text'],raw['operation_id'])] and not cli.calls
    assert len(relay.calls)==1,'Ordinary Desktop text uses the Desktop send adapter, never the approval relay'
    rejected(lambda:gateway.perform(payload(SHARED,'respond','desktop-relay',request_key=pending[1]['key'],response=response)))
    relay.rows=[native('7',instance='replacement-native-instance')]
    rejected(lambda:gateway.perform(payload(action='respond',transport='desktop-relay',request_key=pending[1]['key'],response=response)))
    assert len(relay.calls)==1,'Reused RPC IDs in the same engine require the exact pending lifecycle nonce'
    relay.rows=[native('7',epoch='replacement-engine')]
    rejected(lambda:gateway.perform(payload(action='respond',transport='desktop-relay',request_key=pending[1]['key'],response=response)))
    assert len(relay.calls)==1,'A replaced engine cannot accept an old opaque request key'

with tempfile.TemporaryDirectory() as directory:
    form = {**native(), 'method': 'mcpServer/elicitation/request', 'params': {
        'mode': 'form', 'requestedSchema': {'type': 'object', 'required': ['single', 'multi'], 'properties': {
            'single': {'type': 'string', 'oneOf': [{'const': 'raw', 'title': 'Visible label'}]},
            'multi': {'type': 'array', 'minItems': 1, 'maxItems': 1, 'items': {'type': 'string', 'enum': ['a', 'b']}}}}}}
    desktop, cli, relay = Desktop(), Cli(), Relay([form])
    gateway = ExternalControl(directory, directory, 'unused.exe', metadata.get, desktop=desktop, cli=cli, relay=relay)
    key = gateway.snapshot()['pending'][0]['key']
    for content in ({'single': 'Visible label', 'multi': ['a']}, {'single': 'raw', 'multi': ['a', 'b']},
                    {'single': 'raw', 'multi': []}, {'single': 'raw', 'multi': ['unknown']}):
        command = payload(action='respond', transport='desktop-relay', request_key=key,
                          response={'action': 'accept', 'content': content})
        rejected(lambda: gateway.perform(command), 400)
        assert command['operation_id'] not in gateway.operations
        assert not relay.calls, 'Updated gateway validates exact choice and bounds before a potentially older frozen helper'
    valid = {'action': 'accept', 'content': {'single': 'raw', 'multi': ['b']}}
    gateway.perform(payload(action='respond', transport='desktop-relay', request_key=key, response=valid))
    assert relay.calls[0]['response'] == valid
    titled = copy.deepcopy(form)
    titled['request_instance'] = 'titled-multi-instance'
    titled['params']['requestedSchema']['properties']['multi']['items'] = {'anyOf': [{'const': 'b', 'title': 'Choice B'}]}
    relay.rows = [titled]
    gateway.refresh_relay(force=True)
    pending = gateway.relay_pending()[0]
    assert pending['supports_titled_multi_select'] is False
    command = payload(action='respond', transport='desktop-relay', request_key=pending['key'], response=valid)
    rejected(lambda: gateway.perform(command), 409)
    assert len(relay.calls) == 1 and command['operation_id'] not in gateway.operations
    original_pending = relay.pending
    relay.pending = lambda: {**original_pending(), 'supports_titled_multi_select': True}
    gateway.refresh_relay(force=True)
    assert gateway.relay_pending()[0]['supports_titled_multi_select'] is True
    gateway.perform(command)
    assert len(relay.calls) == 2 and relay.calls[-1]['response'] == valid

with tempfile.TemporaryDirectory() as directory:
    desktop,cli,relay=Desktop(),Cli(),Relay([native()])
    gateway=ExternalControl(directory,directory,'unused.exe',metadata.get,desktop=desktop,cli=cli,relay=relay)
    key=gateway.snapshot()['pending'][0]['key'];relay.error=RelayError('Synthetic uncertain write',504)
    command=payload(action='respond',transport='desktop-relay',request_key=key,response={'answers':{'q':{'answers':['A']}}})
    rejected(lambda:gateway.perform(command),504)
    restarted=ExternalControl(directory,directory,'unused.exe',metadata.get,desktop=desktop,cli=cli,relay=relay)
    rejected(lambda:restarted.perform(command))
    assert len(relay.calls)==1 and not desktop.calls and not cli.calls,'An uncertain approval never retries or falls back to a chat message'

for mode, schema, content, capability in [
    ('openai/form', {'type': 'object', 'properties': {}}, {}, None),
    ('openaiForm', {'type': 'object', 'properties': {'enabled': {'type': 'boolean'}}, 'required': ['enabled']}, {'enabled': False}, None),
    ('openai/form', {'type': 'object', 'properties': {'value': {'type': ['string', 'null']}}}, {'value': None}, 'supports_extended_forms'),
    ('url', None, None, 'supports_url_elicitation'),
]:
    with tempfile.TemporaryDirectory() as directory:
        params = {'mode': mode, 'message': 'Owned capability fixture', 'serverName': 'owned-fixture'}
        if mode == 'url': params.update(url='https://example.test/authorize', elicitationId='owned-url')
        else: params['requestedSchema'] = schema
        request = {**native(), 'method': 'mcpServer/elicitation/request', 'params': params}
        relay = Relay([request])
        gateway = ExternalControl(directory, directory, 'unused.exe', metadata.get, desktop=Desktop(), cli=Cli(), relay=relay)
        gateway.refresh_relay(force=True)
        pending, = gateway.relay_pending()
        answer = {'action': 'accept', **({} if mode == 'url' else {'content': content})}
        command = payload(action='respond', transport='desktop-relay', request_key=pending['key'], response=answer)
        if capability:
            rejected(lambda: gateway.perform(command), 409)
            assert command['operation_id'] not in gateway.operations and not relay.calls
            original_pending = relay.pending
            relay.pending = lambda: {**original_pending(), capability: True}
            gateway.refresh_relay(force=True)
        gateway.perform(command)
        assert len(relay.calls) == 1 and relay.calls[0]['response'] == answer

from desktop_questions import desktop_question

with tempfile.TemporaryDirectory() as directory:
    desktop, cli, relay = Desktop(), Cli(), Relay([])
    prompt = desktop_question(DESKTOP, 'question-turn', {'type': 'AgentMessage', 'id': 'call_native',
                           'questions': [{'title': 'Choose native answer', 'options': ['A', 'B']}]})
    native_snapshot = relay.pending
    relay.pending = lambda *a, **k: {**native_snapshot(*a, **k), 'async_questions': True, 'alive': True}
    calls = []
    relay.respond_question = lambda request, response: calls.append((request, response)) or {'submitted': True, 'epoch': 'fixture'}
    gateway = ExternalControl(directory, directory, 'unused.exe', metadata.get, desktop=desktop,
                              cli=cli, relay=relay, question_reader=lambda *a, **k: [prompt])
    row, = gateway.snapshot()['pending']
    assert row['transport'] == 'desktop-async-relay'
    response = {'answers': {row['params']['questions'][0]['id']: {'answers': ['B']}}}
    command = payload(action='respond', transport='desktop-async-relay', request_key=row['key'], response=response)
    result = gateway.perform(command)
    assert result['submitted'] and len(calls) == 1 and not desktop.calls and not cli.calls
    assert calls[0][0]['key'] == prompt['key'] and calls[0][1] == response
    assert gateway.perform(command) == result and len(calls) == 1
    skip_command = payload(action='respond', transport='desktop-async-relay', request_key=row['key'], response={'answers': {}})
    skipped = gateway.perform(skip_command)
    assert skipped['client_dismissed'] and len(calls) == 1, 'Skip is a client dismissal, never a delegated or blank native message'
    assert gateway.relay_pending() == []

with tempfile.TemporaryDirectory() as directory:
    desktop, cli, relay = Desktop(), Cli(), Relay([])
    prompt = desktop_question(DESKTOP, 'question-turn', {'type': 'AgentMessage', 'id': 'call_first',
                           'questions': [{'title': 'Pick a color', 'options': ['Blue', 'Green']}]})
    questions = [prompt]
    def reader(thread_id=None, verify=False):
        return [row for row in questions if thread_id in (None, row['thread_id'])]

    gateway = ExternalControl(directory, directory, 'unused.exe', metadata.get, desktop=desktop,
                              cli=cli, relay=relay, question_reader=reader)
    pending, = gateway.snapshot()['pending']
    assert pending['transport'] == 'desktop-question'
    key = pending['key']
    choice, = pending['params']['questions']
    response = {'answers': {choice['id']: {'answers': ['Green']}}}
    rejected(lambda: gateway.perform(payload(SHARED, 'respond', 'desktop-question', request_key=key, response=response)))
    rejected(lambda: gateway.perform(payload(action='respond', transport='desktop-relay', request_key=key, response=response)))
    command = payload(action='respond', transport='desktop-question', request_key=key, response=response)
    rejected(lambda: gateway.perform(command), 409)
    assert gateway.snapshot()['pending'][0]['state'] == 'pending'
    assert not desktop.calls and not relay.calls and not cli.calls
    questions.clear()
    gateway.refresh_relay(force=True)
    assert gateway.snapshot()['pending'] == []

print('PASS external gateway: read-only Desktop questions, durable deduplication, exact native relay identity, engine replacement and raw Desktop sends')
