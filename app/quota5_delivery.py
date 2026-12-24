"""Read-only quota source. Durable, single-target ABook quota notifications."""
import json, sqlite3, time, uuid, sys
from pathlib import Path
from datetime import datetime
from contextlib import closing

TARGET = '01a2687c-c60f-7ac2-ae86-efbfa715e61f'
ROOT = Path(r'C:/Users/NGDtuanh/Documents/Codex/2026-12-12/ch-o/work/abook-context/quota5')
MODES = ('HOLD', 'SAVE', 'NORMAL')

def read(path):
    if path.is_symlink() or path.stat().st_size > 131072:
        raise ValueError('unsafe input')
    return json.loads(path.read_text(encoding='utf-8-sig'))

def stamp(s):
    d = datetime.fromisoformat(s)
    if d.tzinfo is None:
        raise ValueError('missing timezone')
    return d.timestamp()

def ack_valid(root,eid):
    path=root/'outbox'/(eid+'.ack')
    if not path.exists():
        return False
    a=read(path)
    return a.get('target')==TARGET and a.get('event_id')==eid and bool(a.get('decision'))

def poll(root, db, now, claim=False):
    state = read(root/'state.json')
    mode = state['mode']
    if mode not in MODES or not 0 <= now-stamp(state['checked']) <= 180:
        return {'status':'unknown_or_stale'}
    baseline = None
    latest = None
    for path in sorted((root/'outbox').glob('*.json'), key=lambda p:p.stat().st_mtime_ns):
        e = read(path)
        n = e['event']
        if type(n) is not int or n < 1 or n > state['event']:
            continue
        eid = str(uuid.uuid5(uuid.NAMESPACE_URL, TARGET+':quota5:'+str(n)))
        if e['target'] != TARGET or e['event_id'] != eid or path.stem != eid:
            raise ValueError('identity mismatch')
        if e['mode'] not in MODES:
            continue
        ack = path.with_suffix('.ack')
        if ack.exists():
            a = read(ack)
            if a['target'] != TARGET or a['event_id'] != eid:
                raise ValueError('invalid ack')
            if baseline is None or n > baseline[0]:
                baseline = n,e['mode']
        if latest is None or n > latest['event']:
            latest = e
    if not baseline or not latest or latest['event'] != state['event'] or latest['mode'] != mode:
        return {'status':'await_baseline'}
    if latest['event'] <= baseline[0] or mode == baseline[1]:
        return {'status':'no_level_change'}
    if now-stamp(latest['checked']) < 30 or not 0 <= now-stamp(state['observed']) <= 600 or stamp(state['checked']) <= stamp(latest['checked']):
        return {'status':'await_confirmation'}
    eid = latest['event_id']
    db.execute('BEGIN IMMEDIATE')
    try:
        for prior, status in db.execute('SELECT id,status FROM deliveries'):
            if prior==eid or not ack_valid(root,prior):
                return {'status':'inspect_only','event_id':prior,'delivery':status}
        if claim:
            if (root/'outbox'/(eid+'.ack')).exists() or read(root/'state.json') != state:
                return {'status':'changed'}
            db.execute('INSERT INTO deliveries VALUES(?,?,?,?)',(eid,'uncertain',now,None))
        return dict(status='claimed' if claim else 'eligible',event_id=eid,target=TARGET,
                    source='ABook quota5',previous=baseline[1],mode=mode)
    finally:
        db.commit()

def connect(path):
    db=sqlite3.connect(path)
    db.execute('CREATE TABLE IF NOT EXISTS deliveries(id TEXT PRIMARY KEY,status TEXT,at REAL,turn TEXT)')
    return db

def accepted(db,eid,turn):
    if str(uuid.UUID(turn))!=turn:
        raise ValueError('invalid turn')
    with db:
        if db.execute("UPDATE deliveries SET status='accepted',turn=? WHERE id=? AND status='uncertain'",(turn,eid)).rowcount!=1:
            raise ValueError('unknown or duplicate receipt')

if __name__=='__main__':
    folder=Path.home()/'.cockdex'/'quota5'
    folder.mkdir(parents=True,exist_ok=True)
    with closing(connect(folder/'delivery.sqlite')) as db:
        args=sys.argv[1:]
        if len(args)==3 and args[0]=='accepted':
            accepted(db,*args[1:])
        elif args in ([],['claim']):
            print(json.dumps(poll(ROOT,db,time.time(),bool(args))))
        else:
            raise SystemExit(2)
