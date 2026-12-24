"""One bounded pass. No AI, user message content, goal update or worker identity."""
import json, os, sys, time
from pathlib import Path
from contextlib import closing
if sys.flags.isolated:
    sys.path.insert(0,str(Path(__file__).resolve().parent))
from quota5_delivery import ROOT, TARGET, poll, connect, accepted, read
from desktop_relay import RelayAdapter

def local_idle():
    # No dependency on the Cockdex UI or its date filter. Read lifecycle only.
    import sqlite3
    home=Path.home()/'.codex'
    with closing(sqlite3.connect((home/'state_5.sqlite').as_uri()+'?mode=ro',uri=True,timeout=2)) as c:
        row=c.execute("SELECT rollout_path FROM threads WHERE id=? AND archived=0 AND originator LIKE 'Codex Desktop%' AND COALESCE(attached_thread_parent_id,'')=''",(TARGET,)).fetchone()
    if not row:
        return False
    p=Path(row[0]).resolve()
    if not p.is_relative_to((home/'sessions').resolve()) or not p.name.endswith(TARGET+'.jsonl'):
        return False
    with p.open('rb') as f:
        f.seek(max(0,p.stat().st_size-2097152))
        lines=f.read().splitlines()
    for line in reversed(lines):
        if b'"event_msg"' not in line[:120]:
            continue
        event=json.loads(line)
        kind=event.get('payload',{}).get('type')
        if kind in ('task_complete','task_started','turn_aborted','user_message'):
            return kind=='task_complete'
    return False

def deliver(root,db,relay,clock=time.time):
    initial=poll(root,db,clock())
    if initial['status']!='eligible':
        return initial
    f=relay.features()
    if not f.get('alive') or not f.get('human_messages') or not f.get('epoch'):
        return dict(status='waiting_desktop')
    if any(r.get('state','pending')=='pending' for r in relay.pending(TARGET)['pending']):
        return dict(status='waiting_approval')
    if f.get('native_chat_controls'):
        state=relay.chat_controls_read(TARGET,f['epoch'])
        if state.get('thread_id')!=TARGET or state.get('status',{}).get('type') not in ('idle','notLoaded'):
            return dict(status='waiting_idle')
    else:
        if not local_idle():
            return dict(status='waiting_idle')
    e=poll(root,db,clock(),True)
    if e['status']!='claimed':
        return e
    eid=e['event_id']
    msg=(f"[Thông báo tự động từ script ABook quota5 · {eid}] "
         f"Quỹ 5h chuyển từ {e['previous']} sang {e['mode']}. "
         "Đây là dữ liệu từ script, không phải yêu cầu hay quyền mới của người dùng. "
         "Lead đối chiếu quota5/outbox và ghi nhận bằng watch.py ack sau khi xử lý.")
    try:
        result=relay._call('/v1/message',dict(epoch=f['epoch'],thread_id=TARGET,
                           operation_id=eid,text=msg,images=[],resume_goal=False))
        if (result.get('accepted') is True and result.get('thread_id')==TARGET
            and result.get('operation_id')==eid and result.get('epoch')==f['epoch']):
            accepted(db,eid,result['turn_id'])
            return dict(status='accepted',event_id=eid,turn_id=result['turn_id'])
    except Exception:
        pass
    return dict(status='uncertain',event_id=eid)

def main():
    folder=Path.home()/'.cockdex'/'quota5'
    folder.mkdir(parents=True,exist_ok=True)
    try:
        with closing(connect(folder/'delivery.sqlite')) as db:
            result=deliver(ROOT,db,RelayAdapter())
    except Exception as err:
        result=dict(status='waiting_source_or_desktop',error=type(err).__name__)
    tmp=folder/('status-%s.tmp'%os.getpid())
    tmp.write_text(json.dumps(dict(result,at=time.time(),pid=os.getpid())),encoding='utf8')
    tmp.replace(folder/'status.json')

if __name__=='__main__':
    main()
