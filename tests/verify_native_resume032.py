"""Genuine empty-input native Continue; synthetic public reads/writes only."""
import copy
from pathlib import Path
import sys
import uuid

ROOT=Path(__file__).resolve().parents[1];sys.path.insert(0,str(ROOT/'app'))
from native_thread_controls import NativeThreadControls
TARGET,EPOCH=[str(uuid.uuid4()) for _ in range(2)]
class Error(Exception):
    def __init__(self,message,status=400):super().__init__(message);self.status=status
class Owner:
    alive=True;epoch=EPOCH;commands_verified=True
    def __init__(self):
        self.calls=[];self.status='idle';self.goal=None;self.turn={'id':'old-turn','status':'interrupted','error':None}
        self.turn_reads=0;self.race=False;self.fail=False;self.same_turn=False
    def call_owner(self,method,params):
        self.calls.append((method,copy.deepcopy(params)))
        if method=='thread/read':return {'thread':{'id':TARGET,'status':{'type':self.status}}}
        if method=='thread/goal/get':return {'goal':copy.deepcopy(self.goal)}
        if method=='thread/turns/list':
            assert params=={'threadId':TARGET,'limit':1,'sortDirection':'desc','itemsView':'summary'}
            self.turn_reads+=1
            if self.race and self.turn_reads==2:self.turn={'id':'different-turn','status':'interrupted','error':None}
            return {'data':[copy.deepcopy(self.turn)] if self.turn else []}
        if method=='turn/start':
            assert params=={'threadId':TARGET,'input':[],'turnTrigger':'resume_interrupted_task'},'No config/permission/model/context/history overrides or fake text'
            if self.fail:raise Error('Response lost after dispatch',504)
            return {'turn':{'id':'old-turn' if self.same_turn else 'actual-new-turn','status':'inProgress'}}
        raise AssertionError('Unexpected native method '+method)
def action():return {'thread_id':TARGET,'epoch':EPOCH,'operation_id':str(uuid.uuid4()),'user_action':True,
                    'action':'resume_interrupted','expected_turn_id':'old-turn'}
def read(owner):return NativeThreadControls(owner,Error).read({'thread_id':TARGET,'epoch':EPOCH})['resume']
owner=Owner();assert read(owner)=={'available':True,'reason':'interrupted','turn_id':'old-turn','epoch':EPOCH}
assert all(method!='turn/start' for method,_ in owner.calls),'Reading status starts no inference'
for goal_status in ['active','paused','blocked','usageLimited','budgetLimited']:
    owner=Owner();owner.goal={'threadId':TARGET,'status':goal_status};assert read(owner)['reason']=='goal_active'
owner=Owner();owner.goal={'threadId':TARGET,'status':'complete'};assert read(owner)['available']
for status,reason in [('active','active'),('notLoaded','not_loaded'),('completed','not_loaded')]:
    owner=Owner();owner.status=status;assert read(owner)['available'] is False and read(owner)['reason']==reason
for turn_status in ['completed','inProgress','failed']:
    owner=Owner();owner.turn['status']=turn_status;assert not read(owner)['available']
for code in ['serverOverloaded','policyCapacityUnavailable','internalServerError',
             {'httpConnectionFailed':{'httpStatusCode':500}},{'responseStreamConnectionFailed':{}},
             {'responseStreamDisconnected':{}},{'responseTooManyFailedAttempts':{}}]:
    owner=Owner();owner.turn.update(status='failed',error={'codexErrorInfo':code,'message':'Native failure'})
    assert read(owner)['available'],code
for code in ['usageLimitExceeded','rateLimitExceeded','apiKeySpendLimitExceeded','projectSpendLimitExceeded','organizationSpendLimitExceeded','unauthorized','badRequest','contextWindowExceeded','other']:
    owner=Owner();owner.turn.update(status='failed',error={'codexErrorInfo':code,'message':'Not a retryable overload'})
    assert not read(owner)['available'],code
for message,expected in [('model is temporarily unavailable',True),
        ("stream disconnected before completion: we're currently processing too many requests",True),
        ('model is temporarily unavailable due to quota',False),('billing limit; model is temporarily unavailable',False)]:
    owner=Owner();owner.turn.update(status='failed',error={'codexErrorInfo':'other','message':message});assert read(owner)['available'] is expected
owner=Owner();owner.commands_verified=False;assert read(owner)['reason']=='protocol_unverified'
owner=Owner();owner.turn=None;assert read(owner)['reason']=='no_interrupted_turn'

owner=Owner();native=NativeThreadControls(owner,Error);request=action();result=native.mutate(request)
assert result['state']=='accepted' and result['native']['turn']['id']=='actual-new-turn'
count=len(owner.calls);assert native.mutate(request)==result and len(owner.calls)==count
assert sum(method=='turn/start' for method,_ in owner.calls)==1
owner=Owner();owner.race=True;native=NativeThreadControls(owner,Error);request=action()
result=native.mutate(request);assert result['state']=='rejected' and result['retry_safe']
assert not any(method=='turn/start' for method,_ in owner.calls),'Fresh final latest-turn mismatch must not start another turn'
count=len(owner.calls);assert native.mutate(request)==result and len(owner.calls)==count
owner=Owner();owner.turn['id']='newer-observed-turn';native=NativeThreadControls(owner,Error)
try:native.mutate(action())
except Error as error:assert error.no_dispatch is True
else:raise AssertionError('Stale observed-turn binding admitted')
assert not any(method=='turn/start' for method,_ in owner.calls)
for kind in ['fail','same_turn']:
    owner=Owner();setattr(owner,kind,True);native=NativeThreadControls(owner,Error);request=action()
    result=native.mutate(request);assert result['state']=='uncertain'
    count=len(owner.calls);assert native.mutate(request)==result and len(owner.calls)==count
    assert sum(method=='turn/start' for method,_ in owner.calls)==1
print('PASS native Continue: read-only exact interrupted/retryable status, goal/active/notloaded/quota rejection, empty-input supported turn/start, exact expected-turn rechecks, race rejection, duplicate/lost-response no retry; no native engine or inference called')
