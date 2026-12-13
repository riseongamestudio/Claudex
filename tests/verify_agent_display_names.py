"""Verified native UUID human names, exact directions, rename refresh and bounded lookups."""
from collections import Counter
import copy
import importlib.util
import json
import os
from pathlib import Path
import sqlite3
import sys
import tempfile
import threading
from unittest.mock import patch

ROOT=Path(__file__).resolve().parents[1]
sys.path.insert(0,str(ROOT/'app'))
from agent_threads import AgentThreads
from desktop_messages import NativeAgentLinks, COLLABORATOR_FIELDS
from control import Controller

OWNER='00000000-0000-0000-0000-000000000001'
CHILD='00000000-0000-0000-0000-000000000002'
NESTED='00000000-0000-0000-0000-000000000003'
OTHER='00000000-0000-0000-0000-000000000004'
OTHER_CHILD='00000000-0000-0000-0000-000000000005'
MISSING='00000000-0000-0000-0000-000000000006'


class Provider:
    def __init__(self):
        self.calls=Counter();self.snapshots=Counter()
        self.rows={
            OWNER:{'id':OWNER,'is_agent':False,'title':'Native owner title'},
            CHILD:{'id':CHILD,'is_agent':True,'parent_id':OWNER,'native_name':'Faraday','name':'Faraday','agent_path':'/root/review'},
            NESTED:{'id':NESTED,'is_agent':True,'parent_id':CHILD,'native_name':'Curie','name':'Curie','agent_path':'/root/review/collector19'},
            OTHER:{'id':OTHER,'is_agent':False,'title':'Fish Sort'},
            OTHER_CHILD:{'id':OTHER_CHILD,'is_agent':True,'parent_id':OTHER,'native_name':'Feynman','agent_path':'/root/review'},
            MISSING:{'id':MISSING,'is_agent':True,'parent_id':OWNER,'native_name':'','name':'no_human_name','agent_path':'/root/no_human_name'}}
    def metadata(self,identifier):
        self.calls[identifier]+=1
        return copy.deepcopy(self.rows.get(identifier))
    def snapshot(self,root):
        self.snapshots[root]+=1
        ids=[CHILD,NESTED,MISSING] if root==OWNER else [OTHER_CHILD]
        return {'thread_id':root,'agents':[copy.deepcopy(self.rows[i]) for i in ids],'truncated':False}


def incoming(owner,author,recipient,**extra):
    return {'kind':'collaborator','message_source':'native_agent','direction':'incoming',
            'owner_thread_id':owner,'recipient_thread_id':owner,'agent_author':author,
            'agent_recipient':recipient,'text':'Exact native message',**extra}


def outgoing(owner,recipient,**extra):
    return {'kind':'collaborator','message_source':'native_agent','direction':'outgoing',
            'owner_thread_id':owner,'source_thread_id':owner,'agent_recipient':recipient,
            'text':'Prepare next collector19 OUTSIDE Assets',**extra}


provider=Provider();titles={OWNER:'Cockdex',OTHER:'Fish Sort',CHILD:'Task path must not replace nickname'}
links=NativeAgentLinks(provider)
def named(entry):return links.display_names(links.enrich(entry),titles)

sent=named(outgoing(OWNER,'/root/review'))
assert sent['source_display_name']=='Cockdex' and sent['target_display_name']=='Faraday'
assert sent['source_display_name_provenance']=='chat_title' and sent['target_display_name_provenance']=='native_ancestry_name'
assert sent['source_thread_id']==OWNER and sent['target_thread_id']==sent['recipient_thread_id']==CHILD
received=named(incoming(OWNER,'/root/review','/root'))
assert received['source_display_name']=='Faraday' and received['target_display_name']=='Cockdex'
to_child=named(incoming(CHILD,'/root','/root/review'))
assert to_child['source_display_name']=='Cockdex' and to_child['target_display_name']=='Faraday'
to_parent=named(outgoing(CHILD,'/root'))
assert to_parent['source_display_name']=='Faraday' and to_parent['target_display_name']=='Cockdex'
assert named(outgoing(CHILD,'collector19'))['target_display_name']=='Curie'
other=named(outgoing(OTHER,'/root/review'))
assert other['target_thread_id']==OTHER_CHILD and other['target_display_name']=='Feynman','Same path under another exact root must never borrow Faraday identity'
missing=named(outgoing(OWNER,'/root/no_human_name'))
assert missing['target_thread_id']==MISSING and 'target_display_name' not in missing,'Path leaf fallback is not native nickname evidence'
unknown=named(outgoing(OWNER,'/root/unknown',target_display_name='Wrong stale name',target_display_name_provenance='native_ancestry_name'))
assert 'target_display_name' not in unknown and 'target_thread_id' not in unknown
stale=named({**received,'source_thread_id':OTHER_CHILD,'target_thread_id':OTHER,'recipient_thread_id':OTHER,
             'source_display_name':'Feynman','target_display_name':'Fish Sort'})
assert stale['source_thread_id']==CHILD and stale['target_thread_id']==stale['recipient_thread_id']==OWNER
assert stale['source_display_name']=='Faraday' and stale['target_display_name']=='Cockdex'
for _ in range(500):named(outgoing(OWNER,'/root/review'));named(incoming(OWNER,'/root/review','/root'))
assert max(provider.calls.values())==1 and max(provider.snapshots.values())==1,'No per-message metadata/database lookups'
assert len(links.metadata)<=4096 and len(links.graphs)<=256
provider.rows[CHILD]['native_name']='Lovelace'
fresh=NativeAgentLinks(provider)
renamed=fresh.display_names(fresh.enrich(sent),titles)
assert renamed['target_display_name']=='Lovelace','Display rename refreshes independently of stored transcript entry'
del provider.rows[CHILD]
no_meta=NativeAgentLinks(provider)
assert 'target_display_name' not in no_meta.display_names(no_meta.enrich(sent),titles)

# Actual native SQLite normalization distinguishes real name from path fallback,
# and the provider's existing 3-second refresh exposes a renamed native agent.
with tempfile.TemporaryDirectory(prefix='agent-name-native-') as temporary:
    home=Path(temporary);db=home/'state_5.sqlite';connection=sqlite3.connect(db)
    connection.execute('CREATE TABLE threads(id TEXT PRIMARY KEY,source TEXT,agent_nickname TEXT,title TEXT)')
    connection.execute('INSERT INTO threads VALUES(?,?,?,?)',(OWNER,'vscode',None,'Cockdex'))
    def source(path):return json.dumps({'subagent':{'thread_spawn':{'parent_thread_id':OWNER,'agent_path':path}}})
    connection.execute('INSERT INTO threads VALUES(?,?,?,?)',(CHILD,source('/root/review'),'Faraday','Review task'))
    connection.execute('INSERT INTO threads VALUES(?,?,?,?)',(MISSING,source('/root/no_human_name'),None,'Task only'))
    connection.commit();clock=[0.0];native=AgentThreads(home,clock=lambda:clock[0])
    assert native.metadata(CHILD)['native_name']=='Faraday'
    assert native.metadata(MISSING)['name']=='no_human_name' and native.metadata(MISSING)['native_name']==''
    assert next(row for row in native.snapshot(OWNER)['agents'] if row['id']==CHILD)['native_name']=='Faraday'
    connection.execute('UPDATE threads SET agent_nickname=? WHERE id=?',('Lovelace',CHILD));connection.commit()
    assert native.metadata(CHILD)['native_name']=='Faraday'
    clock[0]=3.1;assert native.metadata(CHILD)['native_name']=='Lovelace';connection.close()

with tempfile.TemporaryDirectory(prefix='agent-name-projection-') as temporary,patch.dict(os.environ,{'LOCALAPPDATA':temporary}):
    spec=importlib.util.spec_from_file_location('display_names_server_test',ROOT/'app/server.py')
    m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m)
    monitor=m.Monitor.__new__(m.Monitor);monitor.lock=threading.RLock();monitor.files={};monitor.lock_ids=set()
    provider=Provider();messages=[outgoing(OWNER,'/root/review'),incoming(OWNER,'/root/review','/root')]*150
    with patch.object(m,'AGENT_THREADS',provider),patch.object(m,'desktop_catalog',return_value={OWNER:{'name':'Cockdex'},CHILD:{'name':'Wrong task title'}}) as catalog:
        projected=monitor.enrich_source_titles(messages)
        assert catalog.call_count==1 and max(provider.calls.values())==1
        assert all(e['source_display_name']=='Cockdex' and e['target_display_name']=='Faraday' for e in projected[::2])
        assert all(e['source_display_name']=='Faraday' and e['target_display_name']=='Cockdex' for e in projected[1::2])
        thread={'id':OWNER,'messages':[{'role':'collaborator',**incoming(OWNER,'/root/review','/root')}]}
        with patch.object(m,'MONITOR',monitor):m.enrich_control_messages({'threads':[thread]})
        assert thread['messages'][0]['source_display_name']=='Faraday'
        path=Path(temporary)/('rollout-'+OWNER+'.jsonl')
        rows=[{'type':'response_item','payload':{'type':'function_call','namespace':'collaboration','name':'send_message',
              'call_id':'name-send','arguments':json.dumps({'target':'/root/review','message':'Exact outgoing named message'})}},
              {'type':'response_item','payload':{'type':'function_call_output','call_id':'name-send','output':''}},
              {'type':'response_item','payload':{'type':'agent_message','id':'name-incoming','author':'/root/review','recipient':'/root',
               'content':[{'type':'text','text':'Exact incoming named message'}]}}]
        path.write_text(''.join(json.dumps(row)+'\n' for row in rows),encoding='utf-8')
        session=m.Session(path,path.stat());session.read(path.stat());monitor.files={path:session}
        units=[entry for entry in monitor.rendered_units(session,include_live=False) if entry['kind']=='collaborator']
        assert units[0]['source_display_name']=='Cockdex' and units[0]['target_display_name']=='Faraday'
        assert units[1]['source_display_name']=='Faraday' and units[1]['target_display_name']=='Cockdex'
        history=[entry for entry in monitor.history_page(OWNER)['entries'] if entry['kind']=='collaborator']
        assert [entry['source_display_name'] for entry in history]==['Cockdex','Faraday']
        previews=monitor.enrich_source_titles(monitor.conversation_preview(session))
        assert [entry['source_display_name'] for entry in previews]==['Cockdex','Faraday']
        for entry in history:
            full=monitor.chat_message(OWNER,entry['sequence'],session.history_version)['message']
            assert full['source_display_name']==entry['source_display_name']
            assert full['target_display_name']==entry['target_display_name']
        provider.rows[CHILD]['native_name']='Lovelace'
        refreshed=[entry for entry in monitor.rendered_units(session,include_live=False) if entry['kind']=='collaborator']
        assert refreshed[0]['target_display_name']=='Lovelace' and refreshed[1]['source_display_name']=='Lovelace'
    controller=Controller.__new__(Controller);thread={'id':OWNER,'messages':[]}
    controller._message(thread,'named','collaborator','Exact body',metadata=projected[0])
    assert all(thread['messages'][0][field]==projected[0][field] for field in (
        'source_display_name','target_display_name','source_display_name_provenance','target_display_name_provenance'))
    assert set(('source_display_name','target_display_name'))<=set(COLLABORATOR_FIELDS)

print('PASS verified native human names: root chat title, exact named author/recipient UUIDs, nested and same-path crosschat isolation, missing-name generic fallback, rename refresh, bounded repeated lookups, SQLite normalization and Monitor/Controller projection')
