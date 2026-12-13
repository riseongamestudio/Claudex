"""Native032 actions/catalogs on synthetic owner only; no engine, account or model call."""
import copy
import http.client
import json
from pathlib import Path
import sys
import tempfile
import threading
from types import SimpleNamespace
import uuid

ROOT=Path(__file__).resolve().parents[1]
sys.path.insert(0,str(ROOT/'app'))
from native_thread_controls import NativeThreadControls
from native_command_registry import CATALOGS
from desktop_relay import Relay,RelayHTTP,RelayAdapter
from chat_controls import ChatControls

TARGET,FOREIGN,EPOCH=[str(uuid.uuid4()) for _ in range(3)]
class Error(Exception):
    def __init__(self,text,status=400):super().__init__(text);self.status=status
class Owner:
    epoch,alive,commands_verified=EPOCH,True,True
    def __init__(self):
        self.calls=[];self.active=False;self.fail=None;self.settings_count=0;self.reviews=0;self.archived=False
        self.model='model-a';self.effort='high';self.name='Before';self.profile={'id':'read-only'}
        self.mode={'mode':'default','settings':{'model':self.model,'reasoning_effort':self.effort,'developer_instructions':None}}
        self.sandbox={'type':'readOnly'};self.policy='on-request';self.rename_wrong=False
    def snapshot(self):
        return {'thread':{'id':TARGET},'model':self.model,'reasoningEffort':self.effort,'modelProvider':'fixture',
            'cwd':'D:/Fixture','approvalPolicy':self.policy,'approvalsReviewer':'user','sandbox':copy.deepcopy(self.sandbox),
            'serviceTier':None,'disabledPluginIds':['keep-disabled'],'activePermissionProfile':copy.deepcopy(self.profile),
            'collaborationMode':copy.deepcopy(self.mode)}
    def call_owner(self,method,params):
        self.calls.append((method,copy.deepcopy(params)))
        if self.fail==method:raise Error('Synthetic native lost response',504)
        if method=='thread/read':return {'thread':{'id':TARGET,'model':self.model,'reasoningEffort':self.effort,
            'modelProvider':'fixture','cwd':'D:/Fixture','name':'Wrong' if self.rename_wrong else self.name,
            'status':{'type':'active' if self.active else 'idle'}}}
        if method=='thread/resume':return self.snapshot()
        if method=='thread/goal/get':return {'goal':None}
        if method=='model/list':return {'data':[{'id':'a','model':self.model,'supportedReasoningEfforts':[{'reasoningEffort':'high'},{'reasoningEffort':'low'}]}]}
        if method=='permissionProfile/list':return {'data':[{'id':'read-only','allowed':True},{'id':'workspace','allowed':True,'description':'Native allowed'}, {'id':'denied','allowed':False,'token':'SECRET'}]}
        if method=='collaborationMode/list':return {'data':[{'name':'Plan','mode':'plan'},{'name':'Default','mode':'default'}]}
        if method=='thread/settings/update':
            self.settings_count+=1
            if 'permissions' in params:self.profile={'id':params['permissions']};self.sandbox={'type':'workspaceWrite'}
            if 'collaborationMode' in params:self.mode=copy.deepcopy(params['collaborationMode'])
            if 'model' in params:self.model=params['model'];self.effort=params['effort']
            return {}
        if method=='thread/name/set':self.name=params['name'];return {}
        if method=='review/start':self.reviews+=1;return {'reviewThreadId':TARGET,'turn':{'id':'review-1','status':'inProgress','secret':'SECRET'}}
        if method=='thread/archive':self.archived=True;return {}
        if method=='thread/list':return {'data':[{'id':TARGET}] if self.archived else []}
        if method=='hooks/list':return {'data':[{'hooks':[{'key':'hook-1','eventName':'Stop','enabled':True,'trustStatus':'trusted','sourcePath':'PRIVATE','command':'SECRET'}]}]}
        if method=='skills/list':return {'data':[{'skills':[{'name':'Skill','path':'D:/Fixture/SKILL.md','description':'Native skill','enabled':True,'auth':'SECRET'}]}]}
        if method=='mcpServerStatus/list':return {'data':[{'name':'native-mcp','authStatus':'OAuth','tools':{'tool':{'SECRET':True}},'httpUrl':'https://example.test/?token=SECRET','token':'SECRET'}]}
        if method=='app/list':return {'data':[{'id':'app-1','name':'App','isEnabled':True,'isAccessible':True,'auth':'SECRET'}]}
        if method=='plugin/installed':return {'marketplaces':[{'name':'market','plugins':[{'id':'plugin-1','name':'Plugin','enabled':True,'installed':True,'source':{'secret':'SECRET'}}]}]}
        if method=='thread/backgroundTerminals/list':return {'data':[{'processId':'process-1','itemId':'item-1','osPid':100,'command':'secret=SECRET','rssKb':10}]}
        if method=='account/rateLimits/read':return {'rateLimits':{'limitName':'Current','primary':{'usedPercent':20,'resetsAt':2000,'windowDurationMins':300}},'auth':'SECRET'}
        if method=='account/usage/read':return {'summary':{'lifetimeTokens':123,'peakDailyTokens':40,'token':'SECRET'}}
        raise AssertionError(method)

def body(action,**fields):return {'thread_id':TARGET,'epoch':EPOCH,'operation_id':str(uuid.uuid4()),'user_action':True,'action':action,**fields}
def rejects(run):
    try:run()
    except (Error,ValueError,TypeError):return
    raise AssertionError('Expected fail-closed rejection')
owner=Owner();native=NativeThreadControls(owner,Error);query={'thread_id':TARGET,'epoch':EPOCH}
descriptors=native.commands(query)['commands'];names={row['name'] for row in descriptors}
assert len(names)>=65 and {'model','status','plan','permissions','rename','review','mcp','apps','plugins','hooks','usage','new','fork','voice','quit','init','worktree'}<=names
for key in CATALOGS:
    result=native.query({**query,'catalog':key,'limit':25})
    assert result['thread_id']==TARGET and result['catalog']==key and isinstance(result['items'],list)
    assert 'SECRET' not in json.dumps(result) and 'PRIVATE' not in json.dumps(result)
assert owner.settings_count==owner.reviews==0,'Catalog reads must not mutate or start review'
assert [p for m,p in owner.calls if m=='mcpServerStatus/list'][-1]['detail']=='toolsAndAuthOnly'
assert [p for m,p in owner.calls if m=='account/rateLimits/read'][-1]['threadId']==TARGET
for extra in [{'catalog':'thread/inject_items'},{'catalog':{}},{'catalog':'apps','method':'account/logout'}, {'catalog':'apps','limit':True},{'catalog':'apps','limit':51},{'catalog':'apps','cursor':'x'*4097}]:
    before=len(owner.calls);rejects(lambda:native.query({**query,**extra}));assert len(owner.calls)==before
owner.commands_verified=False
assert not any(row['available'] for row in native.commands(query)['commands'])
rejects(lambda:native.query({**query,'catalog':'apps'}));rejects(lambda:native.mutate(body('rename',name='Unsafe unverified')))
owner.commands_verified=True
for action,fields in [('permissions',{'profile_id':'workspace'}),('review_start',{'target':{'type':'uncommittedChanges'}}),('archive',{})]:
    before=len(owner.calls);rejects(lambda:native.mutate(body(action,**fields)));assert len(owner.calls)==before
for fields in [{'profile_id':'denied'},{'profile_id':'invented'}]:rejects(lambda:native.mutate(body('permissions',confirmed=True,**fields)))
rejects(lambda:native.mutate(body('permissions',profile_id='workspace',confirmed=True,sandboxPolicy={'type':'dangerFullAccess'})))
rename=body('rename',name='Actual native rename');assert native.mutate(rename)['state']=='accepted' and owner.name=='Actual native rename'
count=len(owner.calls);assert native.mutate(rename)['state']=='accepted' and len(owner.calls)==count
before=owner.snapshot();plan=body('plan',mode='plan');result=native.mutate(plan)
assert result['state']=='accepted'
params=[p for m,p in owner.calls if m=='thread/settings/update'][-1]
assert set(params)=={'threadId','collaborationMode'} and params['collaborationMode']['settings']['model']==before['model']
assert owner.snapshot()['sandbox']==before['sandbox'] and owner.profile==before['activePermissionProfile']
custom_owner=Owner();custom_owner.mode['settings']['developer_instructions']='OLD_EFFECTIVE_INSTRUCTIONS'
custom_controls=NativeThreadControls(custom_owner,Error)
assert custom_controls.mutate(body('plan',mode='plan'))['state']=='accepted'
assert custom_owner.mode['settings']['developer_instructions'] is None, 'mode selection uses native built-ins explicitly'
class ExpandedInstructionsOwner(Owner):
    def call_owner(self,method,params):
        result=super().call_owner(method,params)
        if method=='thread/settings/update' and 'collaborationMode' in params:
            assert params['collaborationMode']['settings']['developer_instructions'] is None
            self.mode['settings']['developer_instructions']='SYNTHETIC_NATIVE_BUILTIN_'+self.mode['mode']
        return result
expanded_owner=ExpandedInstructionsOwner();expanded_controls=NativeThreadControls(expanded_owner,Error)
for selected_mode in ('plan','default'):
    assert expanded_controls.mutate(body('plan',mode=selected_mode))['state']=='accepted'
    assert expanded_owner.mode['settings']['developer_instructions']=='SYNTHETIC_NATIVE_BUILTIN_'+selected_mode
permission=body('permissions',profile_id='workspace',confirmed=True);assert native.mutate(permission)['state']=='accepted'
assert owner.profile['id']=='workspace'
assert [p for m,p in owner.calls if m=='thread/settings/update'][-1]=={'threadId':TARGET,'permissions':'workspace'}
owner.active=True
for command,fields in [('compact',{}),('plan',{'mode':'default'}),('review_start',{'target':{'type':'uncommittedChanges'},'confirmed':True}),('archive',{'confirmed':True})]:
    rejects(lambda:native.mutate(body(command,**fields)))
assert not next(row for row in native.commands(query)['commands'] if row['name']=='review')['available']
owner.active=False
for target in [{'type':'other'},{'type':'custom','instructions':''},{'type':'commit','sha':'abc','delivery':'detached'}]:
    before=owner.reviews;rejects(lambda:native.mutate(body('review_start',target=target,confirmed=True)));assert owner.reviews==before
review=body('review_start',target={'type':'uncommittedChanges'},confirmed=True)
result=native.mutate(review);assert result['state']=='accepted' and owner.reviews==1 and 'SECRET' not in json.dumps(result)
count=len(owner.calls);assert native.mutate(review)==result and len(owner.calls)==count and owner.reviews==1
owner.fail='review/start';uncertain=body('review_start',target={'type':'custom','instructions':'Native review target'},confirmed=True)
assert native.mutate(uncertain)['state']=='uncertain';count=len(owner.calls);native.mutate(uncertain);assert len(owner.calls)==count
owner.fail=None;assert native.mutate(body('archive',confirmed=True))['state']=='accepted'
owner.rename_wrong=True;assert native.mutate(body('rename',name='Wrong target readback'))['state']=='uncertain';owner.rename_wrong=False

class DriftOwner(Owner):
    def __init__(self, field):super().__init__();self.field=field
    def call_owner(self,method,params):
        result=super().call_owner(method,params)
        if method=='thread/resume' and self.settings_count:
            if self.field=='profile_presence':result.pop('activePermissionProfile')
            elif self.field=='mode_model':result['collaborationMode']['settings']['model']='other-model'
            elif self.field=='mode_effort':result['collaborationMode']['settings']['reasoning_effort']='other-effort'
            elif self.field=='mode_name':result['collaborationMode']['mode']='other-mode'
            elif self.field=='mode_instructions_type':result['collaborationMode']['settings']['developer_instructions']={}
            elif self.field=='mode_instructions_missing':result['collaborationMode']['settings'].pop('developer_instructions')
            else:result[self.field]='UNREQUESTED_CHANGE'
        return result
for action,fields,keys in [
        ('plan',{'mode':'plan'},['approvalPolicy','approvalsReviewer','sandbox','modelProvider','cwd','serviceTier','disabledPluginIds','profile_presence','mode_model','mode_effort','mode_name','mode_instructions_type','mode_instructions_missing']),
        ('permissions',{'profile_id':'workspace','confirmed':True},['approvalPolicy','approvalsReviewer','modelProvider','cwd','serviceTier','disabledPluginIds','collaborationMode'])]:
    for field in keys:
        candidate_owner=DriftOwner(field);candidate=NativeThreadControls(candidate_owner,Error);request=body(action,**fields)
        result=candidate.mutate(request);assert result['state']=='uncertain',(action,field)
        count=len(candidate_owner.calls);assert candidate.mutate(request)==result and len(candidate_owner.calls)==count
        assert candidate_owner.settings_count==1
        assert all(set(params)=={'threadId','excludeTurns'} for method,params in candidate_owner.calls if method=='thread/resume')
class BaselineFailure(Owner):
    def call_owner(self,method,params):
        if method=='thread/resume':self.calls.append((method,copy.deepcopy(params)));raise Error('Baseline unavailable',504)
        return super().call_owner(method,params)
for action,fields in [('plan',{'mode':'plan'}),('permissions',{'profile_id':'workspace','confirmed':True})]:
    candidate_owner=BaselineFailure();candidate=NativeThreadControls(candidate_owner,Error);request=body(action,**fields)
    assert candidate.mutate(request)['state']=='uncertain' and candidate_owner.settings_count==0
    count=len(candidate_owner.calls);candidate.mutate(request);assert len(candidate_owner.calls)==count
class WrongReview(Owner):
    def call_owner(self,method,params):
        result=super().call_owner(method,params)
        if method=='review/start':result['reviewThreadId']=FOREIGN
        return result
candidate_owner=WrongReview();candidate=NativeThreadControls(candidate_owner,Error)
assert candidate.mutate(body('review_start',target={'type':'uncommittedChanges'},confirmed=True))['state']=='uncertain'
assert candidate_owner.reviews==1
class OversizedProfile(Owner):
    def call_owner(self,method,params):
        if method=='permissionProfile/list':return {'data':[{'id':'x'*257,'allowed':True}]}
        return super().call_owner(method,params)
candidate_owner=OversizedProfile();candidate=NativeThreadControls(candidate_owner,Error)
rejects(lambda:candidate.query({**query,'catalog':'permissions'}));assert candidate_owner.settings_count==0
legacy=RelayAdapter.__new__(RelayAdapter);legacy.features=lambda:{'alive':True,'native_chat_controls':True,'native_chat_controls_protocol':1,'epoch':EPOCH}
legacy._call=lambda *_:(_ for _ in ()).throw(AssertionError('Legacy registry must not dispatch new command API'))
try:legacy.chat_controls_commands(TARGET,EPOCH)
except Exception as error:assert 'verified command registry' in str(error)
else:raise AssertionError('Legacy owner advertised unsupported registry')

# Actual local HTTP framing and adapter/service path; all engine work remains the fake Owner.
relay=Relay(lambda _:None,native_chat_controls=True);relay.call_owner=owner.call_owner
http=RelayHTTP(relay,'a'*64);worker=threading.Thread(target=http.serve_forever,daemon=True);worker.start()
try:
    with tempfile.TemporaryDirectory(prefix='commands032-http-') as temporary:
        folder=Path(temporary);registry=folder/'active.json';registry.write_text(json.dumps({'schemaVersion':1,'url':http.origin,'token':'a'*64,'epoch':relay.epoch}))
        adapter=RelayAdapter(registry)
        assert adapter.features()['native_chat_commands'] is True
        assert len(adapter.chat_controls_commands(TARGET,relay.epoch)['commands'])>=65
        assert adapter.chat_controls_query({'thread_id':TARGET,'epoch':relay.epoch,'catalog':'permissions'})['items'][0]['id']=='read-only'
        external=SimpleNamespace(metadata=lambda _: {'desktop':True},relay=adapter)
        service=ChatControls(folder/'service',SimpleNamespace(lock=threading.RLock(),threads={}),external)
        assert service.perform('commands',{'thread_id':TARGET})['protocol']==2
        assert service.perform('query',{'thread_id':TARGET,'catalog':'skills'})['items'][0]['label']=='Skill'
        change={'thread_id':TARGET,'epoch':relay.epoch,'operation_id':str(uuid.uuid4()),'user_action':True,'action':'rename','name':'Service rename'}
        assert service.perform('action',change)['state']=='accepted'
        before=len(owner.calls);assert service.perform('action',change)['state']=='accepted' and len(owner.calls)==before
finally:http.shutdown();http.server_close();worker.join(3)
print('PASS native032 verified command registry, bounded whitelisted secret-free catalogs, explicit rename/plan/profile/review/archive, rights preservation, active/unknown rejection, durable no-replay and HTTP adapter/service integration; fake native owner only')
