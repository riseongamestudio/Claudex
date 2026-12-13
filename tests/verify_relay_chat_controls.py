"""Offline native-control Relay/HTTP/adapter and additive optional protocol checks."""
import copy
import http.client
import json
from pathlib import Path
import sys
import tempfile
import threading
from unittest.mock import patch
import uuid

ROOT=Path(__file__).resolve().parents[1]
sys.path.insert(0,str(ROOT/'app'))
from desktop_relay import (Relay,RelayHTTP,RelayError,RelayAdapter,CHAT_CONTROL_REQUEST_LIMIT,
                           chat_controls_protocol_support)
from engine_compatibility import (chat_controls_contract,validate_chat_controls_protocol,CompatibilityError)

TARGET=str(uuid.uuid4())
relay=Relay(lambda _:None,native_chat_controls=True)
calls=[]
goal=None
def native(method,params):
    global goal
    calls.append((method,copy.deepcopy(params)))
    if method=='thread/read':
        return {'thread':{'id':params['threadId'],'status':{'type':'idle'},'modelProvider':'fixture','model':'a','reasoningEffort':'high'}}
    if method=='thread/goal/get':
        return {'goal':goal}
    if method=='model/list':
        return {'data':[{'id':'a','model':'a','displayName':'A','supportedReasoningEfforts':[{'reasoningEffort':'high'}]}]}
    if method=='thread/goal/set':
        goal={'threadId':params['threadId'],'objective':params.get('objective','existing'),'status':params.get('status','active')}
        return {'goal':goal}
    if method=='thread/compact/start':
        return {}
    raise AssertionError(method)
relay.call_owner=native
query={'epoch':relay.epoch,'thread_id':TARGET}
assert relay.snapshot()['native_chat_controls'] is True
relay.observe({'method':'thread/tokenUsage/updated','params':{'threadId':TARGET,'tokenUsage':{'last':{'inputTokens':8},'total':{'totalTokens':1000000},'modelContextWindow':32000}}})
relay.observe({'id':7,'method':'thread/tokenUsage/updated','params':{'threadId':TARGET,'tokenUsage':{'last':{'inputTokens':999}}}})
assert relay.chat_controls_request('/v1/chat-controls/read',query)['observed']['token_usage']['last']['inputTokens']==8
assert relay.chat_controls_request('/v1/chat-controls/models',query)['models'][0]['model']=='a'
assert Relay(lambda _:None).snapshot()['native_chat_controls'] is False

server=RelayHTTP(relay,'a'*64)
worker=threading.Thread(target=server.serve_forever,daemon=True);worker.start()
def request(path,body,**overrides):
    connection=http.client.HTTPConnection('127.0.0.1',server.server_port,timeout=4)
    headers={'Authorization':'Bearer '+'a'*64,'X-Relay-CSRF':'a'*64,'Content-Type':'application/json'}
    headers.update(overrides)
    try:
        connection.request('POST',path,json.dumps(body),headers)
        response=connection.getresponse();return response.status,json.loads(response.read())
    finally:connection.close()
try:
    assert request('/v1/chat-controls/read',query)[0]==200
    assert request('/v1/chat-controls/models',query)[0]==200
    action={**query,'operation_id':str(uuid.uuid4()),'user_action':True,'action':'goal_set','objective':'Explicit human goal'}
    before=len(calls)
    status,result=request('/v1/chat-controls/action',action)
    assert status==200 and result['state']=='accepted' and calls[-1][1]['origin']=='user'
    count=len(calls)
    assert request('/v1/chat-controls/action',action)==(status,result) and len(calls)==count
    for fields,expected in [
            ({'epoch':str(uuid.uuid4())},409),({'user_action':False},400),
            ({'approvalPolicy':'never'},400),({'thread_id':'not-a-uuid'},400)]:
        assert request('/v1/chat-controls/action',{**action,**fields})[0]==expected
    for headers in [{'Authorization':'Bearer wrong'},{'X-Relay-CSRF':'wrong'},
                    {'Origin':'https://foreign.invalid'},{'Sec-Fetch-Site':'cross-site'},{'Host':'foreign.invalid'}]:
        assert request('/v1/chat-controls/action',action,**headers)[0]==403
    assert request('/v1/chat-controls/read',{**query,'rpc':'thread/resume'})[0]==400
    assert request('/v1/chat-controls/rpc',query)[0]==404
    assert request('/v1/chat-controls/read',{**query,'padding':'x'*CHAT_CONTROL_REQUEST_LIMIT})[0]==413
    assert len(calls)==count, 'Rejected HTTP requests reached the engine'
    # Existing adapter registry and exact epoch remain the only transport.
    with tempfile.TemporaryDirectory() as temporary:
        registry=Path(temporary)/'active.json'
        registry.write_text(json.dumps({'schemaVersion':1,'url':server.origin,'token':'a'*64,'epoch':relay.epoch}))
        adapter=RelayAdapter(registry)
        assert adapter.chat_controls_read(TARGET,relay.epoch)['thread_id']==TARGET
        assert adapter.chat_controls_models(TARGET,relay.epoch)['models']
        try:adapter.chat_controls_read(TARGET,str(uuid.uuid4()))
        except RelayError:pass
        else:raise AssertionError('Adapter silently rebound a stale caller epoch')
finally:
    server.shutdown();server.server_close();worker.join(2)

contract,digest=chat_controls_contract()
assert chat_controls_protocol_support({'engineSha256':contract['engineSha256']})==(True,None)
future={'engineSha256':'f'*64,'engine':'not-launched','validation':{'automaticBundledUpgrade':{
    'engineSha256':'f'*64,'nativeChatControlsCompatible':True,'nativeChatControlsContractSha256':digest}}}
with patch('engine_compatibility.verify_bundled_upgrade',side_effect=AssertionError('Unnecessary compatibility probe')):
    assert chat_controls_protocol_support(future)==(True,None), 'A compatible future engine was SHA-pinned out'
with patch('engine_compatibility.verify_bundled_upgrade',return_value={'nativeChatControlsCompatible':False,'nativeChatControlsUnavailable':'optional_protocol_incompatible'}):
    assert chat_controls_protocol_support({'engineSha256':'e'*64,'engine':'not-launched'})==(False,'optional_protocol_incompatible')

with tempfile.TemporaryDirectory() as temporary:
    schemas=Path(temporary)
    for name,document in contract['documents'].items():
        target=schemas/name;target.parent.mkdir(parents=True,exist_ok=True);target.write_text(json.dumps(document))
    notifications={'oneOf':[{'type':'object','required':['method','params'],'properties':{
        'method':{'type':'string','enum':[method]},'params':{'$ref':'#/definitions/'+name}}}
        for method,name in contract['notificationMethods'].items()]}
    (schemas/'ServerNotification.json').write_text(json.dumps(notifications))
    requests={'oneOf':[{'type':'object','required':['id','method','params'],'properties':{
        'id':{'type':'integer'},'method':{'type':'string','enum':[method]},
        'params':{'$ref':'#/definitions/'+name}}}
        for method,name in contract['requestMethods'].items()]}
    requests['oneOf'].extend({'type':'object','required':['id','method'],'properties':{
        'id':{'type':'integer'},'method':{'type':'string','enum':[method]},
        'params':{'anyOf':[{'$ref':'#/definitions/'+name},{'type':'null'}]}}}
        for method,name in contract['optionalRequestMethods'].items())
    (schemas/'ClientRequest.json').write_text(json.dumps(requests))
    assert validate_chat_controls_protocol(schemas)['nativeChatControlsCompatible']
    for change in ('binding','missing','duplicate'):
        changed=copy.deepcopy(notifications)
        branch=next(row for row in changed['oneOf'] if row['properties']['method']['enum']==['thread/compacted'])
        if change=='binding':branch['properties']['params']['$ref']='#/definitions/ThreadGoalClearedNotification'
        elif change=='missing':changed['oneOf'].remove(branch)
        else:changed['oneOf'].append(copy.deepcopy(branch))
        (schemas/'ServerNotification.json').write_text(json.dumps(changed))
        try:validate_chat_controls_protocol(schemas)
        except CompatibilityError:pass
        else:raise AssertionError('Unsafe thread/compacted notification '+change+' accepted')
    (schemas/'ServerNotification.json').write_text(json.dumps(notifications))
    compacted=schemas/'v2/ContextCompactedNotification.json';original_compacted=json.loads(compacted.read_text())
    changed=copy.deepcopy(original_compacted);changed['required'].remove('threadId')
    compacted.write_text(json.dumps(changed))
    try:validate_chat_controls_protocol(schemas)
    except CompatibilityError:pass
    else:raise AssertionError('Compaction notification without required thread identity accepted')
    compacted.write_text(json.dumps(original_compacted))
    for change in ('binding','missing','duplicate','required','new_required'):
        changed=copy.deepcopy(requests)
        branch=next(row for row in changed['oneOf'] if row['properties']['method']['enum']==['thread/settings/update'])
        if change=='binding':branch['properties']['params']['$ref']='#/definitions/ThreadResumeParams'
        elif change=='missing':changed['oneOf'].remove(branch)
        elif change=='duplicate':changed['oneOf'].append(copy.deepcopy(branch))
        elif change=='required':branch['required'].remove('id')
        else:branch['required'].append('futureRequired')
        (schemas/'ClientRequest.json').write_text(json.dumps(changed))
        try:validate_chat_controls_protocol(schemas)
        except CompatibilityError:pass
        else:raise AssertionError('Unsafe settings/update client request '+change+' accepted')
    (schemas/'ClientRequest.json').write_text(json.dumps(requests))
    update=schemas/'v2/ThreadSettingsUpdateParams.json';original=json.loads(update.read_text())
    for change in ('missing_model','changed_effort','required_permissions'):
        changed=copy.deepcopy(original)
        if change=='missing_model':del changed['properties']['model']
        elif change=='changed_effort':changed['properties']['effort']={'type':'integer'}
        else:changed['required'].append('permissions')
        update.write_text(json.dumps(changed))
        try:validate_chat_controls_protocol(schemas)
        except CompatibilityError:pass
        else:raise AssertionError('Unsafe settings/update params '+change+' accepted')
    update.write_text(json.dumps(original))
    path=schemas/'v2/ThreadGoalSetParams.json';value=json.loads(path.read_text())
    value['properties']['futureOptional']={'type':['string','null']}
    value['definitions']['ThreadGoalMutationOrigin']['enum'].append('futureOrigin')
    path.write_text(json.dumps(value))
    assert validate_chat_controls_protocol(schemas)['nativeChatControlsCompatible'], 'Additive enum/optional fields broke optional support'
    value['definitions']['ThreadGoalMutationOrigin']['enum'].remove('user');path.write_text(json.dumps(value))
    try:validate_chat_controls_protocol(schemas)
    except CompatibilityError:pass
    else:raise AssertionError('Required user provenance enum removed without rejection')

print('PASS Relay chat controls: bounded authenticated explicit endpoints, epoch/user/target rejection, notification allowlist, no replay, exact adapter, future compatible optional schema accepted and incompatibility isolated from core; offline only')
