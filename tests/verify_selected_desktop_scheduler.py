"""Foreground Desktop/fork indexing stays responsive while bulk quota SQL is blocked."""
import importlib.util,json,os,sqlite3,sys,tempfile,threading,time,uuid
from pathlib import Path
from unittest.mock import patch
ROOT=Path(__file__).resolve().parents[1];sys.path.insert(0,str(ROOT/'app'))
from agent_threads import AgentThreads
from fork_history import ForkHistory,ForkHistoryError
with tempfile.TemporaryDirectory() as directory,patch.dict(os.environ,{'LOCALAPPDATA':directory}):
 spec=importlib.util.spec_from_file_location('selected_scheduler',ROOT/'app/server.py');m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m)
 home=Path(directory);sessions=home/'sessions';today=sessions/time.strftime('%Y/%m/%d');today.mkdir(parents=True);old=sessions/'2020/01/01';old.mkdir(parents=True)
 parent,fork=str(uuid.uuid4()),str(uuid.uuid4());base=old/('rollout-'+parent+'.jsonl');source=today/('rollout-'+fork+'.jsonl')
 def row(i,kind,payload):return (json.dumps({'timestamp':'2026-12-13T00:00:00Z','ordinal':i,'type':kind,'payload':payload})+'\n').encode()
 def header(id,**kw):return {'id':id,'originator':'Codex Desktop','source':'vscode',**kw}
 with base.open('wb') as output:
  output.write(row(0,'session_meta',header(parent)))
  for i in range(1,12001):output.write(row(i,'response_item',{'type':'message','role':'user','content':[{'type':'input_text','text':'Old full text '+('x'*1000)+str(i)}]}))
 source.write_bytes(row(12001,'session_meta',header(fork,history_mode='paginated',forked_from_id=parent,forked_from_ordinal_exclusive=12001,history_base={'thread_id':parent,'end_ordinal_exclusive':12001,'end_byte_offset':base.stat().st_size}))+row(12002,'response_item',{'type':'message','role':'assistant','content':[{'type':'output_text','text':'CURRENT FULL TAIL'}]}))
 # Real competing sources, not a mocked candidate ordering implementation.
 for index in range(327):
  id=str(uuid.uuid4());p=today/('rollout-'+id+'.jsonl');p.write_bytes(row(0,'session_meta',header(id))+row(1,'response_item',{'type':'message','role':'user','content':[{'text':'Other chat '+str(index)}]}))
 c=sqlite3.connect(home/'state_5.sqlite');c.execute('create table threads(id text,rollout_path text,source text,originator text,thread_source text,attached_thread_parent_id text,name text,title text,archived int,updated_at int)');c.executemany('insert into threads values(?,?,?,?,?,?,?,?,?,?)',[(parent,str(base),'vscode','Codex Desktop','user',None,'Old Main','',0,int(time.time())),(fork,str(source),'vscode','Codex Desktop','agent_forked_thread',None,'Main','',0,int(time.time()))]);c.commit();c.close()
 m.SESSION_ROOT=sessions;m.LOCK_ROOT=home/'locks';m.LOCK_ROOT.mkdir();m.AGENT_THREADS=AgentThreads(home);m.FORK_HISTORY=ForkHistory(home,home/'projection')
 monitor=m.Monitor();monitor.session_cache=m.SessionCache(home/'cache');entered=threading.Event();release=threading.Event()
 def slow_sql(now):entered.set();release.wait(8)
 monitor.logs=slow_sql;monitor.quota_usage.refresh=lambda *args:None
 try:
  monitor.start();assert entered.wait(4),'bulk reader reached the deliberately blocked SQL stage'
  started=time.perf_counter()
  original_read=m.Session.read
  def read_guard(session,*args,**kw):
   assert threading.current_thread() is not threading.main_thread(),'HTTP selection parsed a full rollout'
   return original_read(session,*args,**kw)
  with patch.object(m.Session,'read',read_guard):
   assert monitor.ensure_selected_session(fork)
   response_ms=(time.perf_counter()-started)*1000
   assert response_ms<250, response_ms
   deadline=time.monotonic()+6
   while time.monotonic()<deadline:
    with monitor.lock:selected=next((s for s in monitor.files.values() if s.id==fork and s.caught_up),None)
    if selected:break
    time.sleep(.02)
   assert selected is not None,'selected Main starved behind bulk quota/discovery'
   assert not release.is_set(),'selected completion must not depend on quota SQL release'
   assert selected.last_assistant=='CURRENT FULL TAIL'
   assert selected.entries_seen==12001
   ready_ms=round((time.perf_counter()-started)*1000)
  release.set();time.sleep(.1)
  with monitor.lock:other_ready=sum(s.caught_up for s in monitor.files.values() if s.id!=fork)
  assert other_ready>0,'foreground work must not erase or indefinitely starve bulk progress'
 finally:release.set();monitor.stop()
 # A transient projection race keeps the last verified full history in files.
 cached_path=selected.path;before=selected.offset;real_project=m.FORK_HISTORY.project
 def transient(path):
  if path.stem[-36:]==fork:raise ForkHistoryError('Synthetic source race')
  return real_project(path)
 monitor.logs=lambda now:None
 with patch.object(m.FORK_HISTORY,'project',side_effect=transient):monitor.refresh('2d')
 assert cached_path in monitor.files and monitor.files[cached_path].offset>=before
 assert any('Synthetic source race' in warning for warning in monitor.warnings)
 print(json.dumps({'selected_response_ms':round(response_ms,2),'selected_ready_ms':ready_ms,'competing_sources':327,'base_bytes':base.stat().st_size,'selected_entries':selected.entries_seen,'bulk_ready':other_ready,'blocked_quota_dependency':False,'projection_race_kept_full_cache':True}))
print('PASS selected Desktop scheduler: async bounded response, fork caught up independently of blocked bulk SQL, bulk progress and last-valid race retention')
