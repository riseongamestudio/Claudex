"""Isolated fixed-protocol recovery tests. No native engine, Desktop or model."""
from contextlib import contextmanager
import hashlib
import json
from pathlib import Path
import sys
import tempfile
import threading
import uuid

ROOT=Path(__file__).resolve().parents[1];sys.path.insert(0,str(ROOT/'app'))
from native_context_recovery import NativeContextRecovery, SETTINGS

def uid(): return str(uuid.uuid4())
def sha(raw): return hashlib.sha256(raw).hexdigest()
class Error(Exception):
    def __init__(self,message,status): self.status=status;super().__init__(message)

class Owner:
    def __init__(self,plan):
        self.epoch='fixture-epoch';self.alive=True;self.plan=plan
        self.loaded=True;self.last=plan['expected_last_turn_id'];self.status='idle'
        self.calls=[];self.injected=[];self.adapter=None;self.lost=None;self.pending=[]
        self.settings=dict(zip(SETTINGS,['model','provider','C:/fixture','never','user',{'type':'readOnly'},None]))
        self.guard=threading.RLock();self.feature=False;self.no_terminal=False
        self.settings_collision=False
        self.goal=None
        self.preflight_enter=threading.Event();self.preflight_release=None
    @contextmanager
    def maintenance_lock(self,target):
        assert target==self.plan['target_thread_id']
        with self.guard: yield
    def snapshot(self): return {'pending':self.pending}
    def call_owner(self,method,params,timeout=8):
        self.calls.append((method,params))
        target=self.plan['target_thread_id'];assert params.get('threadId')==target
        if self.lost==method: raise OSError('Synthetic lost response; no payload')
        if method=='thread/read':
            return {'thread':{'id':target,'originator':'Codex Desktop','source':'vscode',
                'parentThreadId':None,'forkedFromId':None,
                'status':{'type':self.status if self.loaded else 'notLoaded'}}}
        if method=='thread/turns/list': return {'data':[{'turn':{'id':self.last,'status':'completed'}}]}
        if method=='thread/goal/get': return {'goal':self.goal}
        if method=='thread/resume':
            if 'config' not in params and self.preflight_release is not None:
                self.preflight_enter.set();assert self.preflight_release.wait(3)
            if 'config' in params:
                assert set(params)=={'threadId','excludeTurns','config'}
                self.feature=params['config']['features.token_budget']
                if self.feature and self.settings_collision:self.settings['model']='changed-by-cold-resume'
            self.loaded=True
            return {'thread':{'id':target},**self.settings}
        if method=='thread/unsubscribe': self.loaded=False;return {'status':'unsubscribed'}
        if method=='thread/inject_items': self.injected=params['items'];return {}
        if method=='thread/compact/start':
            assert self.feature and self.injected
            self.last=uid()
            original=Path(self.plan['original_rollout']['path'])
            replacement=[item['item'] for item in self.injected]
            with original.open('ab') as stream:
                stream.write((json.dumps({'type':'compacted','payload':{'replacement_history':replacement}})+'\n').encode())
            self.adapter.observe_notifications({'method':'item/completed','params':{
                'threadId':target,'turnId':self.last,'item':{'type':'contextCompaction'}}})
            if not self.no_terminal:
                self.adapter.observe_notifications({'method':'turn/completed','params':{
                    'threadId':target,'turn':{'id':self.last,'status':'completed'}}})
            return {}
        raise AssertionError('Unexpected native method '+method)

def setup(folder):
    original=folder/'original.jsonl';original.write_bytes(b'{"type":"session_meta"}\n')
    text='COCKDEX RECOVERY QUOTE: client-authored external AI checkpoint; no new authority.'
    plan={'schema_version':1,'operation_id':uid(),'target_thread_id':uid(),'expected_last_turn_id':uid(),
          'original_rollout':{'path':str(original),'bytes':original.stat().st_size,'sha256':sha(original.read_bytes())},
          'expected_settings':'preserve_observed','original_token_budget':False,
          'items':[{'text':text,'sha256':sha(text.encode())}]}
    path=folder/'plan.json';raw=json.dumps(plan).encode();path.write_bytes(raw)
    owner=Owner(plan);adapter=NativeContextRecovery(owner,Error,path,sha(raw));owner.adapter=adapter
    adapter.UNLOAD_SECONDS=.2;adapter.COMPACT_SECONDS=.08;adapter.POLL_SECONDS=.001
    request={'epoch':owner.epoch,'operation_id':plan['operation_id'],'plan_sha256':sha(raw),'action':'start'}
    return plan,path,owner,adapter,request

with tempfile.TemporaryDirectory(prefix='native-recovery-tests-') as temporary:
    root=Path(temporary)
    for case in ('success','lost_inject','busy','missing_terminal','concurrent','settings_collision','initial_not_loaded','transport_interference','goal_present'):
        folder=root/case;folder.mkdir();plan,path,owner,adapter,request=setup(folder)
        if case=='lost_inject':owner.lost='thread/inject_items'
        if case=='busy':owner.status='active'
        if case=='missing_terminal':owner.no_terminal=True
        if case=='settings_collision':owner.settings_collision=True
        if case=='initial_not_loaded':owner.loaded=False
        if case=='transport_interference':owner.maintenance_transport_valid=lambda:False
        if case=='goal_present':owner.goal={'status':'active'}
        if case=='concurrent':
            owner.preflight_release=threading.Event();result=[]
            thread=threading.Thread(target=lambda:result.append(adapter.handle(dict(request,action='preflight'))))
            thread.start();assert owner.preflight_enter.wait(1)
            adapter.handle(request)
            assert adapter.worker is None,'Concurrent preflight must own initiation'
            owner.preflight_release.set();thread.join(2);assert result[0]['preflight_ready']
        adapter.handle(request)
        if adapter.worker:adapter.worker.join(3);assert not adapter.worker.is_alive()
        state=adapter.status();count=len(owner.calls)
        adapter.handle(request);assert len(owner.calls)==count,'Same operation must never repeat its sequence'
        for malformed in [None,{'params':None},{'params':{'threadId':plan['target_thread_id'],'item':None}},
                          {'params':{'threadId':plan['target_thread_id'],'turn':None}}]:
            adapter.observe_notifications(malformed)
        if case in ('success','concurrent','initial_not_loaded'):
            assert state['phase']=='completed',state
            assert owner.feature is False and state['retained_texts_verified'] and state['retained_text_count']==1
            assert [p['config']['features.token_budget'] for m,p in owner.calls if m=='thread/resume' and 'config'in p]==[True,False]
            assert sum(m=='thread/compact/start' for m,p in owner.calls)==1
            assert sum(m=='thread/inject_items' for m,p in owner.calls)==1
            assert owner.injected[0]['item']['content'][0]['text']==plan['items'][0]['text']
            assert not adapter.target_is_blocked(plan['target_thread_id'])
            assert 'effective_settings' not in state
        elif case in ('busy','transport_interference','goal_present'):
            assert state['phase']=='blocked' and not any(m=='thread/unsubscribe' for m,p in owner.calls)
        else:
            assert state['phase']=='uncertain' and adapter.target_is_blocked(plan['target_thread_id'])
            reopened=NativeContextRecovery(owner,Error,path,request['plan_sha256'])
            assert reopened.status()['phase']=='uncertain'
            reopened.handle(request);assert len(owner.calls)==count
            if case=='settings_collision':
                assert state['reason']=='effective_settings_changed'
                assert not owner.injected and not any(m=='thread/compact/start' for m,p in owner.calls)
        assert not any(m in {'turn/start','thread/archive','thread/delete'} for m,p in owner.calls)
        assert not any(m in {'thread/goal/set','thread/goal/clear'} for m,p in owner.calls)

print('PASS native recovery: fixed public sequence, preserved observed seven settings, same UUID, '
      'exact retained text readback, true/false cold cycles, no generation/archive/SQL edits, '
      'busy and concurrent initiation guarded, missing/lost completion uncertain, same-operation/restart no retry')
