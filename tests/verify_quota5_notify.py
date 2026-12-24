import sys,uuid,json,time,tempfile
from pathlib import Path
from datetime import datetime,timezone
from contextlib import closing
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/'app'))
from quota5_notify import deliver, TARGET, connect
class Fake:
    live=False
    busy=True
    calls=0
    def features(self):return dict(epoch='demo',alive=self.live,human_messages=True,native_chat_controls=True)
    def pending(self,t):return dict(pending=[])
    def chat_controls_read(self,t,epoch):return dict(thread_id=t,status=dict(type='active' if self.busy else 'idle'))
    def _call(self,path,b):
        assert path=='/v1/message' and b['thread_id']==TARGET and not b['resume_goal']
        assert 'script ABook quota5' in b['text'] and 'inject' not in b['text']
        self.calls+=1
        if lost:raise TimeoutError
        return dict(accepted=True,epoch='demo',thread_id=TARGET,operation_id=b['operation_id'],turn_id=str(uuid.uuid4()))
for lost in (False,True):
    with tempfile.TemporaryDirectory() as folder:
        root=Path(folder)
        out=root/'outbox'
        out.mkdir()
        now=int(time.time())
        def ts(age):return datetime.fromtimestamp(now-age,timezone.utc).isoformat()
        for n,mode in enumerate(['SAVE','NORMAL'],1):
            eid=str(uuid.uuid5(uuid.NAMESPACE_URL,TARGET+':quota5:'+str(n)))
            e=dict(event=n,event_id=eid,target=TARGET,checked=ts(7200),mode=mode,changes='inject')
            (out/(eid+'.json')).write_text(json.dumps(e))
            if n==1:(out/(eid+'.ack')).write_text(json.dumps(dict(e,decision='done')))
        (root/'state.json').write_text(json.dumps(dict(e,checked=ts(1),observed=ts(40))))
        relay=Fake()
        with closing(connect(root/'db')) as db:
            assert deliver(root,db,relay)['status']=='waiting_desktop'
            relay.live=True
            assert deliver(root,db,relay)['status']=='waiting_idle'
            relay.busy=False
            assert deliver(root,db,relay)['status']==('uncertain' if lost else 'accepted')
        with closing(connect(root/'db')) as db:
            assert deliver(root,db,relay)['status']=='inspect_only'
            assert relay.calls==1
print('PASS offline, busy, durable wake, input isolation, lost response, restart')
