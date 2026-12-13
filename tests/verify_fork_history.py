"""Lossless display projection of native referenced forks; no native state writes."""
import base64,hashlib,importlib.util,json,sqlite3,sys,tempfile,time,uuid
from pathlib import Path
from unittest.mock import patch
ROOT=Path(__file__).resolve().parents[1];sys.path.insert(0,str(ROOT/'app'))
from fork_history import ForkHistory,ForkHistoryError
spec=importlib.util.spec_from_file_location('fork_history_server',ROOT/'app/server.py');m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m)
def uid():return str(uuid.uuid4())
def rows(path, values, start=0):
 path.write_bytes(b''.join((json.dumps({'ordinal':start+i,'timestamp':'2026-12-13T00:00:00Z',**v},ensure_ascii=False)+'\n').encode() for i,v in enumerate(values)))
def meta(id,**extra):return {'type':'session_meta','payload':{'id':id,'source':'vscode','originator':'Codex Desktop',**extra}}
def message(role,text):return {'type':'response_item','payload':{'type':'message','role':role,'content':[{'type':'input_text','text':text}]}}
with tempfile.TemporaryDirectory() as directory:
 home=Path(directory);folder=home/'sessions';folder.mkdir();old,fork,worker=uid(),uid(),uid();oldpath=folder/('rollout-'+old+'.jsonl');forkpath=folder/('rollout-'+fork+'.jsonl')
 long='FULL ORIGINAL '+('line\n'*1100)+'FINAL FULL END'
 workerbody={'schema_version':1,'event_id':uid(),'registration_id':uid(),'worker_thread_id':worker,'main_thread_id':old,'kind':'completed','text':'Original worker report','created_at':123.5}
 png=base64.b64encode(b'\x89PNG\r\n\x1a\nsynthetic').decode()
 original=[meta(old),{'type':'event_msg','payload':{'type':'item_completed','turn_id':'old-turn','item':{'type':'AgentMessage','id':'old-question','questions':[{'title':'Old unresolved question'}]}}},message('user',long),{'type':'response_item','payload':{'type':'function_call','name':'exec_command','call_id':'old-call','arguments':'{"cmd":"echo exact"}'}},{'type':'response_item','payload':{'type':'function_call_output','call_id':'old-call','output':'Exact old result'}},{'type':'response_item','payload':{'type':'message','role':'user','content':[{'type':'input_image','image_url':'data:image/png;base64,'+png}]}},{'type':'response_item','payload':{'type':'function_call_output','namespace':'cockdex','name':'worker_event','output':json.dumps(workerbody)}},message('assistant','Old exact answer')]
 rows(oldpath,original);boundary=oldpath.stat().st_size
 header=meta(fork,forked_from_id=old,forked_from_ordinal_exclusive=len(original),history_mode='paginated',history_base={'thread_id':old,'end_ordinal_exclusive':len(original),'end_byte_offset':boundary})
 rows(forkpath,[header,message('user','New request'),message('assistant','New answer'),{'type':'event_msg','payload':{'type':'item_completed','turn_id':'own-turn','item':{'type':'AgentMessage','id':'own-question','questions':[{'title':'Own unresolved question'}]}}}],len(original))
 c=sqlite3.connect(home/'state_5.sqlite');c.execute('create table threads(id text,rollout_path text)');c.executemany('insert into threads values(?,?)',[(old,str(oldpath)),(fork,str(forkpath))]);c.commit();c.close()
 projection=ForkHistory(home,home/'display-cache');before=hashlib.sha256(oldpath.read_bytes()).hexdigest();target=projection.project(forkpath)
 assert target.read_bytes()==forkpath.read_bytes().splitlines(keepends=True)[0]+oldpath.read_bytes()+forkpath.read_bytes()
 with patch.object(m,'FORK_HISTORY',projection):
  session=m.Session(target,target.stat());session.read(target.stat());assert session.id==fork
  monitor=m.Monitor();monitor.start=lambda:None;monitor.files[target]=session
  allentries=[];before_entry=session.entries_seen
  while before_entry:
   page=monitor.history_page(fork,before_entry);allentries=page['entries']+allentries;before_entry=page['before']
  assert len(session.async_questions)==1 and next(iter(session.async_questions.values()))['turn_id']=='own-turn'
  cold=m.Session(target,target.stat());assert cold.recover_desktop_questions(0,target.stat().st_size,reset=True);assert len(cold.async_questions)==1 and next(iter(cold.async_questions.values()))['turn_id']=='own-turn'
  assert len({x['sequence'] for x in allentries})==session.entries_seen
  assert any(x.get('text')=='New answer' for x in allentries)
  inheritedworker=next(x for x in allentries if x.get('worker_event_id')==workerbody['event_id']);assert inheritedworker['recipient_thread_id']==old
  longentry=next(x for x in allentries if x.get('text_more') and x['kind']=='user');assert monitor.chat_message(fork,longentry['sequence'],session.history_version)['message']['text']==long
  assert monitor.full_call(fork,'old-call')['call']['output']=='Exact old result'
  image=next(x for x in allentries if x.get('image_count'));assert monitor.chat_image(fork,image['sequence'],0)[1]==b'\x89PNG\r\n\x1a\nsynthetic'
  inode=target.stat().st_ino;version=session.history_version;stable=[x['sequence'] for x in allentries]
  extra={'ordinal':len(original)+4,**message('user','Later append')};forkpath.write_bytes(forkpath.read_bytes()+(json.dumps(extra)+'\n').encode());assert projection.project(forkpath)==target and target.stat().st_ino==inode
  session.read(target.stat());assert session.history_version==version and session.entries_seen>max(stable)
 # Race: a changing source never modifies the last published display cache.
 stable_bytes=target.read_bytes();copy=projection.copy;mutated=[False]
 forkpath.write_bytes(forkpath.read_bytes()+(json.dumps({'ordinal':len(original)+5,**message('user','Stage race')})+'\n').encode())
 def racing_copy(source,output,remaining):
  copy(source,output,remaining)
  if not mutated[0]:
   mutated[0]=True
   with forkpath.open('ab') as writer:writer.write((json.dumps({'ordinal':len(original)+6,**message('user','Concurrent append')})+'\n').encode())
 with patch.object(projection,'copy',side_effect=racing_copy):
  try:projection.project(forkpath);raise AssertionError('Concurrent source accepted')
  except ForkHistoryError:pass
 assert target.read_bytes()==stable_bytes
 projection.project(forkpath)
 # Referenced fork-of-fork resolves both exact prefixes and preserves all bytes.
 nested=uid();nestedpath=folder/('rollout-'+nested+'.jsonl');end_ordinal=len(original)+7
 rows(nestedpath,[meta(nested,forked_from_id=fork,forked_from_ordinal_exclusive=end_ordinal,history_mode='paginated',history_base={'thread_id':fork,'end_ordinal_exclusive':end_ordinal,'end_byte_offset':forkpath.stat().st_size}),message('user','Nested request')],end_ordinal)
 c=sqlite3.connect(home/'state_5.sqlite');c.execute('insert into threads values(?,?)',(nested,str(nestedpath)));c.commit();c.close();nestedtarget=projection.project(nestedpath)
 assert nestedtarget.read_bytes()==nestedpath.read_bytes().splitlines(keepends=True)[0]+oldpath.read_bytes()+forkpath.read_bytes()+nestedpath.read_bytes()
 # Source archive is resolved by exact DB identity; native bytes remain untouched.
 archived=home/'archived_sessions';archived.mkdir();moved=archived/oldpath.name;oldpath.rename(moved);c=sqlite3.connect(home/'state_5.sqlite');c.execute('update threads set rollout_path=? where id=?',(str(moved),old));c.commit();c.close();projection.project(forkpath);assert hashlib.sha256(moved.read_bytes()).hexdigest()==before
 for change in ('bytes','ordinal','cycle'):
  broken=json.loads(json.dumps(header));base=broken['payload']['history_base']
  if change=='bytes':base['end_byte_offset']-=1
  elif change=='ordinal':base['end_ordinal_exclusive']-=1
  else:base['thread_id']=fork;broken['payload']['forked_from_id']=fork
  rows(forkpath,[broken],len(original))
  try:projection.project(forkpath);raise AssertionError('Invalid boundary accepted')
  except ForkHistoryError:pass
print('PASS fork display history: exact bytes, inherited fulltext/tools/images/worker provenance, pagination, stable append, archive lookup and invalid boundary/cycle rejection')
