"""Recovery binds to exact live owner/failed turn and never uses a bridge fallback."""
from pathlib import Path
import sys
from types import SimpleNamespace
import threading
import tempfile
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/'app'))
from watchdog_adapter import DesktopWatchdogAdapter

class Relay:
    def features(self):return {'alive':True,'epoch':'owner','native_chat_controls':True,'human_messages':True}
    def pending(self,target=None):return {'pending':self.pending_rows}
    def chat_controls_read(self,target,epoch):return self.state
    pending_rows=[]
    state={'thread_id':'target','epoch':'owner','status':{'type':'idle'},'resume':{'turn_id':'failed'},'goal':None}
class External:
    relay=Relay()
    def metadata(self,target):return {'desktop':True,'source':'vscode'}
    def perform(self,body):self.calls.append(body);return {'accepted':True}
    calls=[]
e=External();m=SimpleNamespace(lock=threading.Lock(),files={})
a=DesktopWatchdogAdapter(m,e,None,lambda *args:{},Path('.'),lambda s:True,lambda s:False)
c={'thread_id':'target','owner_id':'owner','turn_id':'failed'}
assert a.send(c,'operation')['state']=='accepted'
assert len(e.calls)==1 and e.calls[0]['transport']=='desktop-native'
assert e.calls[0]['resume_goal'] is False
for changes in ({'epoch':'other'},{'status':{'type':'active'}},{'resume':{'turn_id':'new'}},
                {'goal':{'status':'paused'}}):
    prior=e.relay.state;e.relay.state={**prior,**changes}
    assert a.send(c,'another')['state']=='rejected' and len(e.calls)==1
    e.relay.state=prior
e.relay.pending_rows=[{'thread_id':'target','state':'pending'}]
assert a.send(c,'pending')['state']=='rejected' and len(e.calls)==1
e.relay.pending_rows=[]
e.metadata=lambda target:{'desktop':True,'source':'subagent'}
assert a.send(c,'agent')['state']=='rejected' and len(e.calls)==1
e.metadata=lambda target:{'desktop':True,'source':'vscode'}
e.relay.state={'thread_id':'target','epoch':'owner','status':{'type':'idle'},
              'resume':{'turn_id':'failed'},'goal':{'threadId':'target','status':'blocked'}}
assert a.send(c,'goal-retry')['state']=='accepted'
assert e.calls[-1]['resume_goal'] is True
e.relay.state['goal']={'threadId':'target','status':'paused'}
assert a.send(c,'paused-goal')['state']=='rejected'
e.relay.state={'thread_id':'target','epoch':'owner','status':{'type':'systemError'},
              'resume':{'reason':'not_loaded','turn_id':None},'goal':None}
with tempfile.NamedTemporaryFile() as source:
    stat=Path(source.name).stat()
    m.files[Path(source.name)] = SimpleNamespace(id='target', path=Path(source.name), caught_up=True,
        offset=stat.st_size, identity=(stat.st_dev,stat.st_ino), mtime=stat.st_mtime,
        current_turn_id='failed', turn_status='failed', active_turns=[], unkeyed_active=False,
        turn_error={'at': 10000})
    c_system={**c,'ended_at':10000}
    assert a.send(c_system,'system-error')['state']=='accepted'
    import sqlite3
    with tempfile.TemporaryDirectory() as tmp:
        a.root=Path(tmp)
        db=sqlite3.connect(a.root/'goals_1.sqlite')
        db.execute('create table thread_goals(thread_id text,status text)')
        db.execute("insert into thread_goals values('target','blocked')")
        db.commit()
        e.relay.features=lambda:dict(alive=True,human_messages=True,native_chat_controls=False,epoch='owner')
        assert a.send(c_system,'capacity')['state']=='accepted'
        assert e.calls[-1]['resume_goal'] and not {'model','thinking','effort'} & e.calls[-1].keys()
        db.execute("update thread_goals set status='paused'")
        db.commit()
        assert a.send(c_system,'paused')['state']=='rejected'
        db.execute('delete from thread_goals')
        db.commit();db.close()
        assert a.send(c_system,'normal')['state']=='accepted' and not e.calls[-1]['resume_goal']
        m.files[Path(source.name)].current_turn_id='new'
        assert a.send(c_system,'changed')['state']=='rejected'
print('PASS exact owner/thread/failed-turn preflight, active/goal/approval/agent rejection and native-only durable route')
