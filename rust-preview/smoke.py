import sys
"""Drive only the preview's own test window, using disposable data."""
import json, os, sqlite3, subprocess, tempfile, uuid
from pathlib import Path
from contextlib import closing

with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    (root / 'sessions').mkdir()
    (root / 'fixture-only').touch()
    tools=root/'dashboard'/'.cockpit_tools'
    tools.mkdir(parents=True)
    meta=tools.parent/'.cockpit-smart-reset'
    meta.mkdir()
    db=sqlite3.connect(tools/'codex_accounts.sqlite')
    db.execute('CREATE TABLE summaries(account_id,email,name,plan_type,position)')
    db.executemany('INSERT INTO summaries VALUES(?,?,?,?,?)',[(str(i),f'QA{i}@example.invalid','Example','Plus',i) for i in range(41)])
    db.commit()
    db.close()
    (meta/'accounts_meta.json').write_text(json.dumps({str(i):{'workspace':f'Workshop {i}'} for i in range(40)}))
    with closing(sqlite3.connect(tools/'codex_local_access_logs.sqlite')) as logs:
        logs.executescript("""CREATE TABLE request_display_summaries(log_id,client_thread_id);
            CREATE TABLE request_logs(id INTEGER PRIMARY KEY,account_id,timestamp,model_id,http_status,success,error_category,latency_ms,output_tokens,output_generation_ms);""")
        logs.executemany("INSERT INTO request_logs VALUES(?, '0', ?, 'mock',200,1,'',20,40,100)",[(k,1797409729000-k) for k in range(110)])
        logs.commit()
    movie = ''
    if os.environ.get('COCKDEX_QA_VIDEO'):
        import shutil
        shutil.copyfile(os.environ['COCKDEX_QA_VIDEO'],root/'preview.mp4')
        movie = f"## preview.mp4: {(root/'preview.mp4').as_posix()}\n"
    db = sqlite3.connect(root / 'state_5.sqlite')
    db.execute('CREATE TABLE threads(id,name,title,rollout_path,updated_at,archived,source,originator,attached_thread_parent_id,thread_source,is_pinned)')
    import base64,struct,zlib
    def chunk(k,v):
        return struct.pack(">I",len(v))+k+v+struct.pack(">I",zlib.crc32(k+v))
    picture=bytes.fromhex("89504e470d0a1a0a")+chunk(b"IHDR",struct.pack(">IIBBBBB",3,2,8,2,0,0,0))+chunk(b"IDAT",zlib.compress(bytes(20)))+chunk(b"IEND",b"")
    for n, source in enumerate(['vscode', 'vscode', 'exec', 'vscode']):
        uid = str(uuid.uuid4())
        path = root / 'sessions' / f'rollout-{uid}.jsonl'
        db.execute('INSERT INTO threads VALUES(?,?,?,?,?,?,?,?,?,?,?)',
                   (uid, f'Chat {n}', '', str(path), 10-n, int(n==3), source, 'Codex Desktop', None, 'user', 0))
        with path.open('w', encoding='utf8') as out:
            for i in range(80 if n==0 else 1):
                if n==0 and i==77:
                    print(json.dumps(dict(type='response_item',timestamp='2026-12-15T00:00:00Z',payload=dict(
                        type='agent_message',author='/root/fixture_agent',recipient='/root',
                        content=[dict(type='input_text',text='Message Type: FINAL_ANSWER\nTask name: /root\nSender: /root/fixture_agent\nPayload:\nAgent report')]))),file=out)
                    continue
                if n==0 and i==78:
                    print(json.dumps(dict(type='response_item',timestamp='2026-12-15T00:00:00Z',payload=dict(
                        type='message',role='assistant',id='msg_cockpit_switch_'+'a'*32,
                        content=[dict(type='output_text',text='Yêu cầu thất bại. Đã đổi tài khoản để tiếp tục.')]))),file=out)
                    continue
                value = 'second'+'x'*500 if n else ('Đường đến' if i==5 else f'Tin {i}')
                print(json.dumps(dict(type='response_item', timestamp='2026-12-15T00:00:00Z',
                      payload=dict(type='message',role='user',content=[dict(type='input_text',text=value)]))), file=out)
            if n==1:
                print(json.dumps(dict(type='event_msg',timestamp='2026-12-15T00:00:01Z',
                    payload=dict(type='item_completed',thread_id=uid,turn_id='qa-turn',
                        item=dict(type='AgentMessage',id='qa-item',questions=[dict(title='Fixture question',options=['First','Second'])])))),file=out)
            if n==0:
                print(json.dumps(dict(type="event_msg",timestamp="2026-12-15T00:00:00Z",
                    payload=dict(type="token_count",info=dict(model_context_window=200000,
                    last_token_usage=dict(input_tokens=0,total_tokens=100000),
                    total_token_usage=dict(total_tokens=9600000))))),file=out)
                def event(item):
                    print(json.dumps(dict(type="response_item",timestamp="2026-12-15T00:00:00Z",payload=item)),file=out)
                for i,name in enumerate(["exec_command","apply_patch","view_image"]):
                    call_id="call_"+str(i)
                    event(dict(type="custom_tool_call" if i==1 else "function_call",name=name,call_id=call_id,
                               arguments="*** Update File: src/x.rs\n-old\n+new" if i==1 else json.dumps(dict(cmd="rg test",path="cover.png"))))
                    out_data="result-ok" if i!=2 else [dict(type="input_image",image_url="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVQIW2P4//8/AwAI/AL+KDvDZwAAAABJRU5ErkJggg==")]
                    event(dict(type="function_call_output",call_id=call_id,output=out_data))
                event(dict(type="message",role="assistant",content=[dict(type="output_text",text="| Tên | Giá trị |\n|---|---|\n| Mẫu | 42 |")]))
                event(dict(type="message",role="user",content=[dict(type="input_image",image_url="data:image/png;base64,"+base64.b64encode(picture).decode())]))
                event(dict(type="message",role="user",content=[dict(type="input_text",text="# Files mentioned by the user:\n\n## Hello.txt: C:/fixture/Hello.txt\n"+movie+"\n## My request:\n")]))
                event(dict(type="message",role="assistant",channel="analysis",content=[dict(type="output_text",text="PRIVATE_TEST")]))
    (root/"demo.png").write_bytes(picture)
    (root/"Ghi chú.txt").write_text("QA",encoding="utf8")
    from fake_relay import launch
    server,seen=launch(root,db.execute("SELECT id FROM threads WHERE name='Chat 1'").fetchone()[0])
    parent=db.execute("SELECT id FROM threads WHERE name='Chat 0'").fetchone()[0]
    db.execute("ALTER TABLE threads ADD COLUMN agent_nickname TEXT")
    db.execute("CREATE TABLE thread_spawn_edges(parent_thread_id,child_thread_id,status)")
    child=str(uuid.uuid4())
    file=root/'sessions'/f'rollout-{child}.jsonl'
    with file.open('w',encoding='utf8') as out:
        for i in range(85):
            event(dict(type='message',role='user',content=[dict(type='input_text',text=f'Parent note {i}')]))
        event(dict(type='message',role='assistant',content=[dict(type='output_text',text='**Child** history')]))
        event(dict(type='custom_tool_call',name='apply_patch',call_id='child-patch',input='*** Update File: child.rs\n-oldChild\n+newChild'))
        event(dict(type='message',role='user',content=[dict(type='input_image',image_url='data:image/png;base64,'+base64.b64encode(picture).decode())]))
    db.execute("INSERT INTO threads VALUES(?,?,?,?,?,?,?,?,?,?,?,?)",(child,'','',''+str(file),10,0,'agent','Codex Desktop',None,'subagent',0,'Ada'))
    db.execute("ALTER TABLE threads ADD COLUMN agent_path TEXT")
    db.execute("UPDATE threads SET agent_path='/root/fixture_agent' WHERE id=?",(child,))
    db.execute("INSERT INTO thread_spawn_edges VALUES(?,?,?)",(parent,child,'open'))
    for path,sql,args in [('sqlite/codex-dev.db','CREATE TABLE automations(name,status,next_run_at,target_thread_id)',('Daily','ACTIVE',1797409729000,parent)),('goals_1.sqlite','CREATE TABLE thread_goals(objective,status,updated_at_ms,tokens_used,token_budget,thread_id)',('Goal fixture','active',1797409729000,352,None,parent)),('logs.sqlite','CREATE TABLE request_display_summaries(client_thread_id,timestamp,data_json)',(parent,1797409729000,json.dumps(dict(model='Fixture model',httpStatus=504,success=False,errorCategory='time_out'))))]:
        (root/path).parent.mkdir(exist_ok=True)
        sample=sqlite3.connect(root/path)
        sample.execute(sql);sample.execute('INSERT INTO '+sql.split('(')[0].split()[-1]+' VALUES('+','.join('?'*len(args))+')',args);sample.commit();sample.close()
    db.commit()
    db.close()
    # Read-only Settings must never turn an in-flight submission into uncertain.
    (root/'rust-preview').mkdir(exist_ok=True)
    audit=sqlite3.connect(root/'rust-preview/recovery.sqlite')
    audit.executescript("CREATE TABLE operations(thread_id,updated_at,state,reason,due_at);CREATE TABLE alerts(created_at,payload_json);")
    audit.execute("INSERT INTO operations VALUES(?,200,'submitted','',100)",(parent,))
    audit.execute("INSERT INTO alerts VALUES(100,?)",(json.dumps(dict(thread_id=parent,kind='tool_stall')),))
    audit.commit();audit.close()
    run=subprocess.run([str(Path(os.environ.get('COCKDEX_SMOKE_BINARY','target/release/cockdex-preview.exe')).resolve()), '--smoke'],
                   env={**os.environ,'CODEX_HOME':tmp,'COCKDEX_TEST_HOME':tmp},creationflags=getattr(subprocess,"CREATE_NO_WINDOW",0),capture_output=True,timeout=120 if sys.platform=="darwin" else 60)
    print(run.stderr.decode(errors="replace")[-700:])
    run.check_returncode()
    if os.environ.get('COCKDEX_QA_LOCAL_CLIPBOARD'):
        assert not any(item.get('action')=='send' for item in seen if isinstance(item,dict))
        sys.exit(0)
    audit=sqlite3.connect(root/'rust-preview/recovery.sqlite')
    assert audit.execute('SELECT state FROM operations').fetchall()==[('submitted',)]
    audit.close()
    if os.environ.get("COCKDEX_QA_REOPEN"):
        with closing(sqlite3.connect(root/'rust-preview/drafts.sqlite')) as saved:
            data=[v[0] for v in saved.execute('SELECT text FROM drafts')]
            assert any(t.startswith('# Response annotations:') and 'Edited reply' in t and t.endswith('Offline note') for t in data), data
        again=subprocess.run(run.args,env={**os.environ,'CODEX_HOME':tmp,'COCKDEX_TEST_HOME':tmp,'COCKDEX_REOPEN_ONLY':'1'},
                             creationflags=getattr(subprocess,"CREATE_NO_WINDOW",0),capture_output=True,timeout=25)
        print(again.stderr.decode(errors="replace")[-500:])
        again.check_returncode()
    server.shutdown()
    server.server_close()
    with closing(sqlite3.connect(root/'rust-preview/questions.sqlite')) as ledger:
        assert ledger.execute("SELECT state FROM question_answers").fetchall()==[('accepted',)]
    assert [i[1] for i in seen]==['/v1/question/respond','goal_set' ,'configure','/v1/message','/v1/interrupt','compact','/v1/message'], seen
    print("PASS desktop", "WebView2" if os.name=="nt" else "WebKit")
