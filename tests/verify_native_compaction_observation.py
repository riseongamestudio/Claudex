"""Observe exact native compaction events without attributing them to a write UUID."""
import copy
from pathlib import Path
import sys
import uuid

sys.path.insert(0,str(Path(__file__).resolve().parents[1]/'app'))
from native_thread_controls import NativeThreadControls

TARGET=str(uuid.uuid4());OTHER=str(uuid.uuid4())
class Error(Exception):
    def __init__(self,message,status=400):super().__init__(message);self.status=status
class Owner:
    epoch='owner-epoch';alive=True
    def call_owner(self,method,params):
        if method=='thread/read':return {'thread':{'id':params['threadId'],'status':{'type':'idle'}}}
        if method=='thread/goal/get':return {'goal':None}
        raise AssertionError('Unexpected write or engine call: '+method)

service=NativeThreadControls(Owner(),Error);query={'thread_id':TARGET,'epoch':'owner-epoch'}
assert 'compaction' not in service.read(query)['observed']
for method,params in [('thread/compacted',{'threadId':TARGET}),('thread/compacted',{'threadId':TARGET,'turnId':None}),
                      ('thread/compacted',{'threadId':'bad','turnId':'bad'}),('other',{'threadId':TARGET,'turnId':'bad'})]:
    service.observe(method,params)
assert 'compaction' not in service.read(query)['observed']
service.observe('thread/compacted',{'threadId':OTHER,'turnId':'foreign-turn'})
assert 'compaction' not in service.read(query)['observed']
service.observe('thread/compacted',{'threadId':TARGET,'turnId':'original-turn'})
first=service.read(query)['observed']['compaction']
assert first=={'state':'completed','turn_id':'original-turn','sequence':2,'source':'native_notification'}
assert 'operation_id' not in first
service.observe('thread/compacted',{'threadId':TARGET,'turnId':'original-turn'})
assert service.read(query)['observed']['compaction']==first,'Mirrored same-turn event must not imply a newer compact'
service.observe('thread/compacted',{'threadId':TARGET,'turnId':'new-turn'})
latest=service.read(query)['observed']['compaction'];assert latest['sequence']>first['sequence'] and latest['turn_id']=='new-turn'
latest['sequence']=-1
assert service.read(query)['observed']['compaction']['sequence']>first['sequence'],'Read cannot mutate observed cache'
for _ in range(260):service.observe('thread/compacted',{'threadId':str(uuid.uuid4()),'turnId':'bounded-turn'})
assert len(service.observed)==256
service.observe('thread/compacted',{'threadId':TARGET,'turnId':'after-eviction'})
assert service.read(query)['observed']['compaction']['sequence']>first['sequence'],'Sequence is owner-monotonic across bounded cache eviction'
from desktop_relay import Relay
relay=Relay(lambda _:None,native_chat_controls=True);relay.call_owner=Owner().call_owner
relay.observe({'id':9,'method':'thread/compacted','params':{'threadId':TARGET,'turnId':'not-a-notification'}})
relay_query={'thread_id':TARGET,'epoch':relay.epoch}
assert 'compaction' not in relay.chat_controls_request('/v1/chat-controls/read',relay_query)['observed']
relay.observe({'method':'thread/compacted','params':{'threadId':TARGET,'turnId':'actual-relay-turn'}})
assert relay.chat_controls_request('/v1/chat-controls/read',relay_query)['observed']['compaction']['turn_id']=='actual-relay-turn'
print('PASS native compaction observation: exact thread/turn source, latest-only metadata, same-turn dedupe, owner-monotonic sequence, immutable read, bounded cache; no write/op-completion attribution')
