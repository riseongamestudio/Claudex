"""Independent Desktop forks keep their own sidebar identity; native agents stay children."""
import hashlib,importlib.util,json,sqlite3,struct,sys,tempfile,time,uuid
from pathlib import Path
ROOT=Path(__file__).resolve().parents[1];sys.path.insert(0,str(ROOT/'app'))
spec=importlib.util.spec_from_file_location('fork_visibility',ROOT/'app/server.py');m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m)
from agent_threads import AgentThreads
with tempfile.TemporaryDirectory() as folder:
 home=Path(folder);sessions=home/'sessions';sessions.mkdir();parent=str(uuid.uuid4());fork=str(uuid.uuid4());child=str(uuid.uuid4());now=int(time.time())
 path=sessions/('rollout-'+fork+'.jsonl');header={'id':fork,'originator':'Codex Desktop','source':'vscode','forked_from_id':parent,'cwd':folder}
 path.write_text(json.dumps({'type':'session_meta','payload':header})+'\n'+json.dumps({'type':'event_msg','payload':{'type':'task_started','turn_id':'fork-turn'}})+'\n',encoding='utf-8')
 session=m.Session(path,path.stat());session.read(path.stat());assert session.parent_id==parent and m.is_desktop_session(session) and not m.is_subagent_session(session)
 db=sqlite3.connect(home/'state_5.sqlite');db.execute('CREATE TABLE threads(id TEXT,name TEXT,title TEXT,archived INT,thread_source TEXT,attached_thread_parent_id TEXT,source TEXT,agent_path TEXT,originator TEXT,updated_at INT,rollout_path TEXT)')
 db.execute('INSERT INTO threads VALUES(?,?,?,?,?,?,?,?,?,?,?)',(fork,'Main','',0,'agent_forked_thread',None,'vscode',None,'Codex Desktop',now,str(path)))
 db.execute('INSERT INTO threads VALUES(?,?,?,?,?,?,?,?,?,?,?)',(child,'Agent','',0,'subagent',parent,'subagent','/root/worker','Codex Desktop',now,str(path)))
 db.commit();db.close()
 catalog=m.desktop_catalog(home,(fork,child),now);assert catalog[fork]['name']=='Main' and catalog[fork]['main'];assert not catalog[child]['main']
 assert path.resolve() in m.active_desktop_rollouts(sessions,now-1,now)
 assert m.use_desktop_name(session.summary(time.time(),set()),catalog[fork])['title']=='Main'
 provider=AgentThreads(home);assert not provider.metadata(fork)['is_agent'];assert {a['id'] for a in provider.snapshot(parent)['agents']}=={child}
 cache=m.SessionCache(home/'cache');cache.save(session,path.stat());warm=cache.load(path,path.stat());assert warm is not None and not m.is_subagent_session(warm)
 blob=cache.path(path).read_bytes();size=struct.unpack('<I',blob[40:44])[0];meta=json.loads(blob[44:44+size]);meta['state'].pop('agent_path');meta['state'].pop('thread_source');raw=json.dumps(meta).encode();body=struct.pack('<I',len(raw))+raw+blob[44+size:];cache.path(path).write_bytes(cache.MAGIC+hashlib.sha256(body).digest()+body);assert cache.load(path,path.stat()) is None
 # The actual native source marker wins even when there is a fork ancestor.
 agent=m.Session(path,path.stat());agent.consume({'type':'session_meta','payload':{**header,'source':{'subagent':{'thread_spawn':{'parent_thread_id':parent,'agent_path':'/root/worker'}}}}});assert m.is_subagent_session(agent)
print('PASS Desktop fork visibility: independent source/name/discovery/cache, exact native agents remain children')
