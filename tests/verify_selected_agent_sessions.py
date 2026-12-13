"""Selected old agents are loaded safely without adopting or sending to them."""
import base64
import importlib.util
import json
from pathlib import Path
import sqlite3
import sys
import tempfile
import time
import uuid
from types import SimpleNamespace
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'app'))
from agent_threads import AgentThreads
from external_control import ExternalControl

with tempfile.TemporaryDirectory() as temporary:
    home = Path(temporary)
    spec = importlib.util.spec_from_file_location('selected_agent_server_fixture', ROOT / 'app/server.py')
    m = importlib.util.module_from_spec(spec)
    with patch.dict('os.environ', {'LOCALAPPDATA': str(home / 'profile')}):
        spec.loader.exec_module(m)
    m.SESSION_ROOT = home / 'sessions';m.LOCK_ROOT = home / 'locks';m.LOCK_ROOT.mkdir()
    m.DATA_FOLDER = home / 'data';m.DATA_FOLDER.mkdir()
    connection = sqlite3.connect(home / 'state_5.sqlite')
    connection.execute('CREATE TABLE threads(id TEXT PRIMARY KEY,rollout_path TEXT,source TEXT,title TEXT,cwd TEXT,updated_at INTEGER,archived INTEGER,originator TEXT)')
    root = str(uuid.uuid4())
    def make(identifier, *, parent=root, outside=False, wrong_header=False, archived=False):
        folder = home / 'outside' if outside else home / 'archived_sessions' if archived else m.SESSION_ROOT / '2020/01/01'
        folder.mkdir(parents=True, exist_ok=True)
        path = folder / ('rollout-old-' + identifier + '.jsonl')
        source = {'subagent': {'thread_spawn': {'parent_thread_id': parent, 'agent_nickname': 'Fixture Agent', 'agent_path': '/root/fixture'}}} if parent else 'vscode'
        originator = 'codex_exec' if parent else 'Codex Desktop'
        def row(kind, payload):return {'timestamp': '2020-01-01T00:00:00Z', 'type': kind, 'payload': payload}
        records = [row('session_meta', {'id': str(uuid.uuid4()) if wrong_header else identifier, 'cwd': 'C:/fixture', 'source': source, 'originator': originator}),
                   row('response_item', {'type': 'message', 'role': 'user', 'content': [{'type': 'input_text', 'text': 'Long fixture ' + 'x'*4500}]}),
                   row('response_item', {'type': 'function_call', 'name': 'functions.exec_command', 'call_id': 'fixture-call', 'arguments': json.dumps({'cmd': 'fixture only, never executed'})}),
                   row('response_item', {'type': 'function_call_output', 'call_id': 'fixture-call', 'output': 'Actual old fixture output'})]
        path.write_text(''.join(json.dumps(record)+'\n' for record in records), encoding='utf-8')
        connection.execute('INSERT INTO threads VALUES(?,?,?,?,?,?,?,?)', (identifier,str(path),json.dumps(source) if isinstance(source,dict) else source,'Native title','C:/fixture',1,int(archived),originator))
        return path
    make(root, parent=None)
    ids = [str(uuid.uuid4()) for _ in range(10)]
    paths = [make(identifier, archived=index==0) for index,identifier in enumerate(ids)]
    foreign, wrong = str(uuid.uuid4()), str(uuid.uuid4())
    make(foreign,outside=True);make(wrong,wrong_header=True)
    connection.commit();connection.close()
    m.AGENT_THREADS = AgentThreads(home)
    monitor = m.Monitor();monitor.start=lambda:None;monitor.logs=lambda now:None
    monitor.session_cache = m.SessionCache(home / 'session-cache')
    m.MONITOR = monitor
    with patch.object(m.Session,'read',side_effect=AssertionError('Selected Desktop must not parse on HTTP thread')):
        assert monitor.ensure_selected_session(root)
    assert not monitor.files[next(path for path,value in monitor.files.items() if value.id==root)].caught_up
    assert not monitor.ensure_selected_session(foreign), 'Native DB cannot authorize a path outside sessions/archive'
    assert not monitor.ensure_selected_session(wrong), 'File UUID header must match exact selected agent'
    child = ids[0]
    detail = monitor.detail(child,'2d',entries_only=True)
    assert detail and detail['session']['id']==child and detail['entries_seen']==3
    assert detail['session']['agent_name']=='Fixture Agent' and detail['session']['parent_id']==root
    assert detail['session']['agent_path']=='/root/fixture'
    assert len(monitor.history_page(child)['entries'])==3
    assert monitor.full_call(child,'fixture-call')['call']['output']=='Actual old fixture output'
    user = next(entry for entry in detail['history_entries'] if entry['kind']=='user')
    assert len(monitor.chat_message(child,user['sequence'],detail['history_version'])['message']['text'])>4000
    owner = m.request_owner_metadata(child)
    assert owner['desktop'] is True and owner['parent_id']==root and owner['agent_path']=='/root/fixture'
    assert owner['title']=='Agent · Fixture Agent', 'Parent Desktop catalog cannot rename an agent to the parent name'
    assert owner['orchestrator_parent_id']==root
    class NoCLI:
        def capabilities(self,*args):raise AssertionError('Desktop child cannot fall back to CLI queue')
    relay = SimpleNamespace(features=lambda:{'alive':True,'human_messages':True,'image_input':True},pending=lambda:{'alive':True,'pending':[]})
    gateway = ExternalControl(home/'gateway',home,'unused.exe',m.request_owner_metadata,cli=NoCLI(),relay=relay,desktop=SimpleNamespace())
    route = gateway.capabilities(child)
    assert route['transport']=='desktop-agent-parent' and route['can_send'] is True and route['thread_id']==child
    assert route['parent_thread_id']==root, 'A child request routes transparently through its verified non-agent Desktop owner'
    monitor.refresh('2d')
    assert paths[0] in monitor.files, 'Refresh must retain explicitly selected old agents'
    for identifier in ids[1:]:assert monitor.ensure_selected_session(identifier)
    assert len(monitor.selected_agent_paths)==8
    assert paths[0] not in monitor.selected_agent_paths and paths[-1] in monitor.selected_agent_paths
    monitor.refresh('2d')
    assert len(monitor.files)==8, 'Only the8 most recently selected old paths remain beyond the date window'
    with patch.object(m.time,'time',return_value=time.time()+301):monitor.refresh('2d')
    assert not monitor.selected_agent_paths and not monitor.files

print('PASS selected agents: native-only old/archive loading, header/path checks, bounded8/300s retention, full detail/history/output/text and verified Desktop orchestration capability without send')
