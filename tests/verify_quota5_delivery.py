import sys,tempfile,uuid,json,time
from datetime import datetime,timezone
from pathlib import Path
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/'app'))
from quota5_delivery import TARGET,connect,poll,accepted
now=int(time.time())
def ts(age):return datetime.fromtimestamp(now-age,timezone.utc).isoformat()
with tempfile.TemporaryDirectory() as d:
    root=Path(d)
    out=root/'outbox'
    out.mkdir()
    def event(n,mode,ack=False,age=50):
        eid=str(uuid.uuid5(uuid.NAMESPACE_URL,TARGET+':quota5:'+str(n)))
        e=dict(event=n,event_id=eid,target=TARGET,mode=mode,checked=ts(age))
        (out/(eid+'.json')).write_text(json.dumps(e))
        if ack:(out/(eid+'.ack')).write_text(json.dumps(e))
        (root/'state.json').write_text(json.dumps(dict(e,checked=ts(0),observed=ts(5))))
        return eid
    db=connect(root/'db')
    event(4,'HOLD',True)
    event(5,'UNKNOWN')
    assert poll(root,db,now)['status']=='unknown_or_stale'
    event(6,'HOLD')
    assert poll(root,db,now,True)['status']=='no_level_change'
    event(7,'SAVE',age=5)
    assert poll(root,db,now,True)['status']=='await_confirmation'
    eid=event(8,'NORMAL')
    assert poll(root,db,now,True)['event_id']==eid
    db.close()
    db=connect(root/'db')
    assert poll(root,db,now,True)['delivery']=='uncertain'
    accepted(db,eid,str(uuid.uuid4()))
    assert poll(root,db,now,True)['delivery']=='accepted'
    event(8,'NORMAL',True)
    bad=event(9,'SAVE')
    path=out/(bad+'.json')
    path.write_text(path.read_text().replace(TARGET,str(uuid.uuid4())))
    try:poll(root,db,now,True)
    except ValueError:pass
    else:raise AssertionError('wrong target')
    db.close()
print('PASS quota5 coalescing, confirmation, target, restart, lost receipt, accepted')

