"""Resolve real source names for recent status and history, without changing request cache."""
import copy
from contextlib import closing
import importlib.util
import os
from pathlib import Path
import sqlite3
import sys
import tempfile
import time
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0,str(ROOT/'app'))
with tempfile.TemporaryDirectory(prefix='cockdex-account-sources-') as temporary:
    home=Path(temporary)/'home';home.mkdir()
    database=home/'state_5.sqlite'
    desktop='00000000-0000-0000-0000-000000000001'
    child='00000000-0000-0000-0000-000000000002'
    cli='00000000-0000-0000-0000-000000000003'
    with closing(sqlite3.connect(database)) as conn:
        conn.execute('CREATE TABLE threads (id TEXT,title TEXT,name TEXT,source TEXT,thread_source TEXT,attached_thread_parent_id TEXT,agent_nickname TEXT)')
        conn.executemany('INSERT INTO threads VALUES (?,?,?,?,?,?,?)',[
            (desktop,'Old Main title','Main','vscode','user',None,None),
            (child,'Task description','', 'subagent','subagent',desktop,'Ada'),
            (cli,'CLI source worker','','exec','user',None,None)])
        conn.commit()
    with patch.dict(os.environ,{'LOCALAPPDATA':temporary}):
        spec=importlib.util.spec_from_file_location('account_source_fixture',ROOT/'app/server.py')
        app=importlib.util.module_from_spec(spec);spec.loader.exec_module(app)
    app.SESSION_ROOT=home/'sessions';app.AGENT_THREADS=app.AgentThreads(home)
    monitor=app.Monitor.__new__(app.Monitor);monitor.files={}
    now=time.time()
    def row(identifier,thread=desktop,error=False):
        return {'id':identifier,'account_key':'id:a','timestamp':now,'thread_id':thread,
                'model':'fixture','total_tokens':100,'error':error,'http_status':'499' if error else '200',
                'error_category':'client_cancelled' if error else '', 'error_message':'cancel' if error else '',
                '_ms':123,'_order':(1,2,3)}
    rows=[row('desktop'),row('child',child),row('cli',cli),row('unknown','')]
    original=copy.deepcopy(rows)
    values=monitor.request_sources(rows)
    assert [value['thread_title'] for value in values]==['Main','Ada','CLI source worker','Chưa rõ chat']
    assert [value['thread_source'] for value in values]==['desktop','subagent','exec','unknown']
    assert values[1]['thread_parent_title']=='Main'
    assert all('_ms' not in value and '_order' not in value for value in values)
    assert rows==original
    # Renames are presentation facts: a refreshed catalog must not require log replay.
    with closing(sqlite3.connect(database)) as conn:
        conn.execute('UPDATE threads SET name=? WHERE id=?',('Main renamed',desktop))
        conn.commit()
    app.desktop_catalog.cache_clear()
    assert monitor.request_sources([rows[0]])[0]['thread_title']=='Main renamed'
    monitor.requests=[row('latest',error=True),{**row('old'), 'timestamp':now-600}]
    monitor.speed_stats={'id:a':{'speed_tps':None,'speed_n':3,'speed_state':'recent_error','speed_last_success_at':now-20}}
    app._EMAILS.update(map={'a':'Account A','idle':'Idle account'},details={'a':{'hourly_percentage':30,'weekly_percentage':20}},meta_at=now)
    accounts=monitor._account_stats(now)
    active=next(value for value in accounts if value['key']=='id:a')
    idle=next(value for value in accounts if value['key']=='id:idle')
    assert active['latest_request']['id']=='latest' and active['latest_request']['thread_title']=='Main renamed'
    assert active['latest_request']['error'] and active['request_recent']
    assert active['speed_tps'] is None
    assert idle['latest_request'] is None and idle['speed_tps'] is None and not idle['request_recent']
    assert not monitor._account_stats(now+600)[0]['request_recent']
print('PASS account latest request + named Desktop/CLI/native sources, parent name, unknown fallback, renames and sanitized immutable projections')
