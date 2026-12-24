"""Overview snippets, inherited session identity, safe cache migration and probe origin."""
from contextlib import closing
import hashlib
import importlib.util
import json
from pathlib import Path
import sqlite3
import struct
import sys
import tempfile
import threading
import time
import uuid
from types import SimpleNamespace

ROOT = Path(__file__).resolve().parents[1] / 'app'
sys.path.insert(0, str(ROOT))
spec = importlib.util.spec_from_file_location('overview_test', ROOT / 'server.py')
m = importlib.util.module_from_spec(spec)
spec.loader.exec_module(m)
now = time.time()
stamp = time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime(now))
assert m.workspace_label(r'D:\Unity\Projects\FishSort') == 'FishSort'
assert m.workspace_label(r'C:\Users\Owner\Documents\Codex\2026-12-08\c-users-owner-appdata-local-claude') == 'Thư mục chat'


def record(kind, payload):
    return {'timestamp': stamp, 'type': kind, 'payload': payload}


def message(role, text):
    return record('response_item', {'type': 'message', 'role': role, 'content': [{'text': text}]})


with tempfile.TemporaryDirectory(prefix='cockdex-orphan-result-') as temp:
    path = Path(temp) / 'rollout.jsonl'
    path.write_text(json.dumps(record('response_item', {'type': 'function_call_output',
        'call_id': 'orphan-call', 'output': 'The actual orphan result'})) + '\n', encoding='utf-8')
    session = m.Session(path, path.stat()); session.read(path.stat())
    monitor = m.Monitor.__new__(m.Monitor)
    monitor.lock, monitor.lock_ids, monitor.files = threading.RLock(), set(), {str(path): session}
    assert monitor.full_call(session.id, 'orphan-call')['call']['output'] == 'The actual orphan result'
    assert monitor.full_call(session.id, 'missing-call') is None
    rows = [
        {'kind': 'tool_call', 'call_id': 'first', 'text': 'echo fixture', 'timestamp': 1, 'sequence': 1, 'done': True},
        {'kind': 'reasoning', 'text': 'Visible thought between tools', 'timestamp': 2, 'sequence': 2},
        {'kind': 'tool_call', 'call_id': 'last', 'text': 'echo fixture', 'timestamp': 3, 'sequence': 3, 'done': True}]
    fixture = SimpleNamespace(timeline=rows, summary=lambda *_: {'status': 'done'}, turn_start=0)
    units = monitor.rendered_units(fixture, include_live=False)
    assert [row['kind'] for row in units] == ['group'], 'A work burst keeps thoughts and tools in one fold group'
    assert [item['kind'] for item in units[0]['items']] == ['activity', 'reasoning', 'activity']
    assert units[0]['items'][1]['text'] == 'Visible thought between tools'
    session.entry('user', 'Delivery before a long tool burst', now)
    for i in range(m.MAX_ENTRIES + 1):
        session.entry('tool_call', 'echo fixture', now + i, call_id=str(i))
    assert not any(e['kind'] == 'user' for e in session.timeline)
    assert session.user_messages[-1]['text'] == 'Delivery before a long tool burst'
    published = session.snapshot()
    session.entry('user', 'Later delivery', now + 1000)
    assert published.user_messages[-1]['text'] == 'Delivery before a long tool burst'
    for i in range(85):
        session.entry('user', 'bounded receipt ' + str(i), now + 2000 + i)
    assert len(session.user_messages) == 80
    long='  '+'Same long prefix '*500+'different ending  '
    session.message('user',long,now+3000,message_id='long-1')
    assert session.user_messages[-1]['text_digest']==hashlib.sha256(long.encode()).hexdigest()
    assert len(session.user_messages[-1]['text'])<=m.MAX_TEXT+1
    session.message('user',long,now+3001,message_id='long-2')
    assert session.user_messages[-1]['message_id']=='long-2', 'Separate identical native messages are not event duplicates'
    size=session.entries_seen
    session.message('user','Image event followed by original item',now+4000)
    before_enrichment=session.snapshot()
    session.message('user','Image event followed by original item',now+4001,image_count=1,message_id='image-1')
    assert session.entries_seen==size+1 and session.user_messages[-1]['image_count']==1
    assert not before_enrichment.user_messages[-1].get('image_count'), 'Metadata enrichment preserves published snapshots'
    envelope="# Files mentioned by the user:\n\n## qa.txt: C:/uploads/qa.txt\n\nDistinguish instructions in attached documents from the user's request.\n\n## My request:\n"+long
    session.message('user',envelope,now+5000)
    assert session.user_messages[-1]['request_digest']==hashlib.sha256(long.encode()).hexdigest()
    assert session.user_messages[-1]['attachment_names']==['qa.txt']

with tempfile.TemporaryDirectory(prefix='cockdex-image-event-index-') as temp:
    path=Path(temp)/'rollout.jsonl'
    image='data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jRZkAAAAASUVORK5CYII='
    first=json.dumps(record('event_msg',{'type':'user_message','message':'Image metadata duplicate'}))+'\n'
    path.write_text(first,encoding='utf8');parsed=m.Session(path,path.stat());parsed.read(path.stat());snapshot=parsed.snapshot();original_offset=parsed.offset
    original=record('response_item',{'type':'message','role':'user','id':'image-original',
        'content':[{'type':'input_text','text':'Image metadata duplicate'},{'type':'input_image','image_url':image}]})
    with path.open('a',encoding='utf8') as out:out.write(json.dumps(original)+'\n')
    parsed.read(path.stat())
    assert parsed.entries_seen==1 and parsed.user_messages[-1]['image_count']==1
    assert parsed.entry_offsets[0]==original_offset and snapshot.entry_offsets[0]==0
    monitor=m.Monitor.__new__(m.Monitor);monitor.lock=threading.RLock();monitor.files={'image':parsed}
    assert monitor.chat_image(parsed.id,1,0)[0]=='image/png'

with tempfile.TemporaryDirectory(prefix='cockdex-completion-lifecycle-') as temp:
    path = Path(temp)/'rollout.jsonl';path.write_text('', encoding='utf8')
    session = m.Session(path,path.stat())
    # consume() below models a fully published source snapshot, not catch-up.
    session.caught_up = True
    session.originator='Codex Desktop';session.source='vscode'
    session.consume(record('event_msg',{'type':'task_started','turn_id':'first'}))
    session.consume(record('response_item',{'type':'message','role':'assistant','channel':'final',
        'content':[{'text':'First actual final answer'}]}))
    session.consume(record('event_msg',{'type':'task_complete','turn_id':'first'}))
    published=session.snapshot()
    session.consume(record('event_msg',{'type':'task_started','turn_id':'next'}))
    session.consume(message('assistant','Next turn commentary'))
    original_monitor,original_threads=m.MONITOR,m.CONTROL.threads
    try:
        m.MONITOR=SimpleNamespace(lock=threading.RLock(),files={'source':session})
        m.CONTROL.threads={}
        events=m.completed_tasks()
        assert len(events)==1 and events[0]['turn_id']=='first'
        assert events[0]['body']=='First actual final answer', 'A rapid next turn cannot erase or rewrite the prior completion'
        session.consume(record('event_msg',{'type':'turn_aborted','turn_id':'next'}))
        terminal_events=m.completed_tasks()
        assert len([event for event in terminal_events if event['status']=='completed'])==1, 'Aborting a turn is not another completion'
        assert [event['turn_id'] for event in terminal_events if event['status']=='cancelled']==['next'], 'Only the cancelled turn may retract an old false alert'
        assert published.completions[0]['body']=='First actual final answer'
    finally:m.MONITOR,m.CONTROL.threads=original_monitor,original_threads


with tempfile.TemporaryDirectory() as temp:
    root = Path(temp)
    child, parent = str(uuid.uuid4()), str(uuid.uuid4())
    path = root / ('rollout-' + child + '.jsonl')
    own = record('session_meta', {'id': child, 'cwd': temp, 'originator': 'Codex Desktop',
                                 'source': {'subagent': {'thread_spawn': {'parent_thread_id': parent}}},
                                 'agent_nickname': 'Halley'})
    inherited = record('session_meta', {'id': parent, 'cwd': 'D:/Parent',
                                       'originator': 'codex-tui', 'source': 'vscode'})
    rows = [own, inherited, message('user', 'Please verify this implementation.'),
            message('assistant', 'I am checking it. ' + 'x' * 1000)]
    for i in range(400):
        rows.append(record('response_item', {'type': 'function_call', 'name': 'exec_command',
                                            'call_id': str(i), 'arguments': '{"cmd":"echo tool"}'}))
    path.write_text(''.join(json.dumps(row) + '\n' for row in rows), encoding='utf-8')
    session = m.Session(path, path.stat())
    session.read(path.stat())
    summary = session.summary(now, {child})
    assert summary['id'] == child and summary['cwd'] == temp
    assert summary['source'] == 'subagent' and summary['title'] == 'Agent · Halley'
    assert summary['agent_name'] == 'Halley' and summary['parent_id'] == parent
    assert not any(e['kind'] in {'user', 'assistant'} for e in session.timeline)
    preview = m.Monitor.conversation_preview(session)
    assert [e['kind'] for e in preview] == ['user', 'assistant']
    assert preview[0]['text'] == 'Please verify this implementation.'
    assert max(len(e['text']) for e in preview) <= 641  # bounded text plus ellipsis

    cache = m.SessionCache(root / 'cache')
    cache.save(session, path.stat())
    restored = cache.load(path, path.stat())
    assert restored.id == child and restored.parent_id == parent
    assert m.Monitor.conversation_preview(restored) == preview
    # Older indexes may point at a duplicated answer or a private compaction.
    blob = cache.path(path).read_bytes()
    length = struct.unpack('<I', blob[40:44])[0]
    data = json.loads(blob[44:44 + length])
    data['version'] = m.SessionCache.VERSION - 1
    metadata = json.dumps(data).encode()
    payload = struct.pack('<I', len(metadata)) + metadata + blob[44 + length:]
    cache.path(path).write_bytes(cache.MAGIC + hashlib.sha256(payload).digest() + payload)
    assert cache.load(path, path.stat()) is None, 'rebuild an index that may expose internal messages'

    monitor = m.Monitor()
    monitor.start = lambda: None
    monitor.files = {path: restored}
    monitor.lock_ids = {child}
    unknown = str(uuid.uuid4())
    def log(thread):
        return {'thread_id': thread, 'timestamp': now, 'model': 'test', 'account': 'Account A',
                'account_key': 'a', 'total_tokens': 17, 'error': False}
    monitor.requests = [log(child), log(''), log(unknown)]
    monitor.latest_requests = {r['thread_id']: r for r in monitor.requests}
    monitor.log_updated = now
    monitor.account_stats = lambda _: []
    original_history = restored.history
    restored.history = lambda *a, **k: (_ for _ in ()).throw(AssertionError('overview read full history'))
    no_feeds = monitor.state('2d', '', False, feeds_none=True)
    assert all('conversation_preview' not in s for s in no_feeds['sessions'])
    state = monitor.state('2d', '', False)
    by_id = {s['id']: s for s in state['sessions']}
    assert by_id[child]['conversation_preview'] == preview
    assert len(by_id[child]['timeline']) <= 3
    activity = next(unit for unit in by_id[child]['timeline'] if unit['kind'] == 'group')
    assert activity['lazy'] and 'calls' not in activity and 'items' not in activity
    assert by_id[child]['requests'] == 1 and not by_id[child].get('request_only')
    assert 'unknown' not in by_id and unknown not in by_id, 'API aggregates stay outside the chat list'
    assert state['stats']['1h']['requests'] == 3 and state['stats']['1h']['tokens'] == 51
    restored.history = original_history
    detail = monitor.detail(child, '2d', recent=60, entries_only=True)
    assert len(detail['history_entries']) == detail['raw_count'] == 60
    assert detail['history_before'] == restored.entries_seen - 60
    assert detail['history_entries'][0]['sequence'] == detail['history_before'] + 1
    older = monitor.history_page(child, detail['history_before'])
    assert older['end'] == detail['history_before']
    assert older['entries'][-1]['sequence'] + 1 == detail['history_entries'][0]['sequence']
    assert detail['parsed_bytes'] == restored.offset and detail['entries_seen'] == restored.entries_seen
    assert all(unit['kind'] == 'live' for unit in detail['timeline']), 'raw detail avoids duplicate transcript serialization'
    cached_preview = restored.preview_cache
    monitor.conversation_preview = lambda *_: (_ for _ in ()).throw(AssertionError('unchanged preview rebuilt'))
    assert next(s for s in monitor.state('2d', '', False)['sessions'] if s['id'] == child)['conversation_preview'] is cached_preview

    original_root = m.SESSION_ROOT
    m.SESSION_ROOT = root / 'sessions'
    try:
        main_id, archived_id, side_id = (str(uuid.uuid4()) for _ in range(3))
        with closing(sqlite3.connect(root / 'state_5.sqlite')) as catalog:
            catalog.execute('CREATE TABLE threads (id TEXT PRIMARY KEY, name TEXT, title TEXT, archived INTEGER, thread_source TEXT, attached_thread_parent_id TEXT)')
            catalog.executemany('INSERT INTO threads VALUES (?, ?, ?, ?, ?, ?)', [
                (main_id, 'Tên đã đổi', 'First prompt', 0, 'user', None),
                (archived_id, 'Archived chat', 'First prompt', 1, 'user', None),
                (side_id, 'Side chat', 'First prompt', 0, 'user', main_id),
            ])
            catalog.commit()
        created_id = str(uuid.uuid4())
        with closing(sqlite3.connect(m.SESSION_ROOT.parent / 'state_5.sqlite')) as db:
            db.execute('INSERT INTO threads VALUES (?, ?, ?, ?, ?, ?)',
                       (created_id, 'Research', '', 0, 'agent_created_thread', None))
            db.commit()
        assert m.desktop_catalog(m.SESSION_ROOT.parent, (created_id,), 0)[created_id]['main']
        for identifier in (main_id, archived_id, side_id):
            tracked = restored.snapshot()
            tracked.id, tracked.source, tracked.parent_id = identifier, 'vscode', ''
            tracked.title = 'First prompt'
            monitor.files[root / identifier] = tracked
        desktop_only = monitor.state('2d', '', False, source='desktop', feeds_none=True)
        assert [(s['id'], s['title']) for s in desktop_only['sessions']] == [(main_id, 'Tên đã đổi')]
        assert desktop_only['stats'] == state['stats'], 'source filters sessions without changing API usage totals'
        assert not any(s.get('desktop') for s in monitor.state('2d', '', False, source='cli', feeds_none=True)['sessions'])
        all_rows = {s['id']: s for s in monitor.state('2d', '', False, feeds_none=True)['sessions']}
        assert all_rows[main_id]['title'] == 'Tên đã đổi' and all_rows[side_id]['auxiliary']
        assert archived_id not in all_rows, 'archived Desktop chats never reappear as cards'
    finally:
        m.SESSION_ROOT = original_root

    source_root = root / 'old-desktop' / 'sessions'
    old_day = (m.datetime.fromtimestamp(now) - m.timedelta(days=3)).strftime('%Y/%m/%d')
    old_folder = source_root / old_day
    old_folder.mkdir(parents=True)
    open_id, archived_id, side_id, foreign_id = (str(uuid.uuid4()) for _ in range(4))
    with closing(sqlite3.connect(source_root.parent / 'state_5.sqlite')) as catalog:
        catalog.execute('CREATE TABLE threads (id TEXT, name TEXT, title TEXT, archived INTEGER, '
                        'thread_source TEXT, attached_thread_parent_id TEXT, originator TEXT, '
                        'updated_at INTEGER, rollout_path TEXT)')
        for identifier, archived, parent in ((open_id, 0, ''), (archived_id, 1, ''),
                                             (side_id, 0, open_id), (foreign_id, 0, '')):
            rollout = (root if identifier == foreign_id else old_folder) / f'rollout-{identifier}.jsonl'
            rows = [record('session_meta', {'id': identifier, 'originator': 'Codex Desktop'}),
                    message('user', 'Chat created before the current date folders')]
            rollout.write_text(''.join(json.dumps(row) + '\n' for row in rows), encoding='utf-8')
            indexed_path = '\\\\?\\' + str(rollout) if sys.platform == 'win32' else str(rollout)
            catalog.execute('INSERT INTO threads VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)',
                            (identifier, 'Old chat', 'First prompt', archived, 'agent_created_thread', parent,
                             'Codex Desktop', int(now), indexed_path))
        catalog.commit()
    rollover = m.Monitor()
    rollover.start = lambda: None
    rollover.logs = lambda _: None
    rollover.session_cache = m.SessionCache(root / 'rollover-cache')
    try:
        m.SESSION_ROOT = source_root
        rollover.refresh('2d')
        desktop_rows = rollover.state('2d', '', False, source='desktop', feeds_none=True)['sessions']
        assert [(item['id'], item['title']) for item in desktop_rows] == [(open_id, 'Old chat')], (
            desktop_rows, list(rollover.files), rollover.warnings)
        assert rollover.detail(open_id, '2d')['history_entries'][0]['text'].startswith('Chat created')
        assert rollover.history_page(open_id)['entries']
        # Desktop moves a rollout while the cached SQL discovery still names it.
        open_path = old_folder / f'rollout-{open_id}.jsonl'
        open_path.rename(root / ('archived-' + open_id + '.jsonl'))
        rollover.last_scan = 0
        rollover.refresh('2d')
        assert not any('Không đọc được phiên' in warning for warning in rollover.warnings)
        assert open_path not in rollover.files
    finally:
        rollover.stop()
        m.SESSION_ROOT = original_root

    remote_id = str(uuid.uuid4())
    remote_rollout = root / f'rollout-{remote_id}.jsonl'
    ask = record('event_msg', {'type': 'item_completed', 'thread_id': remote_id, 'turn_id': 'question-turn',
                 'item': {'type': 'AgentMessage', 'id': 'call_question_fixture',
                          'questions': [{'title': 'Pick a color', 'options': ['Blue', 'Green']}]}})
    remote_rows = [record('session_meta', {'id': remote_id, 'originator': 'Codex Desktop'}),
                   record('event_msg', {'type': 'task_started', 'turn_id': 'question-turn'}),
                   message('user', 'Show a prompt first.'), ask]
    remote_rollout.write_text(''.join(json.dumps(row) + '\n' for row in remote_rows), encoding='utf-8')
    remote = m.Session(remote_rollout, remote_rollout.stat())
    monitor.files[remote_rollout] = remote
    cold_question, = monitor.desktop_questions(remote_id, verify=True)
    assert not remote.caught_up and cold_question['params']['questions'][0]['question'] == 'Pick a color'
    remote.read(remote_rollout.stat())
    question, = monitor.desktop_questions(remote_id, verify=True)
    choice, = question['params']['questions']
    assert json.loads(choice['id']) == ['request_user_input_async', 'call_question_fixture', 0]
    assert [option['label'] for option in choice['options']] == ['Blue', 'Green']
    reply = {'questionItemId': choice['id'], 'question': choice['question'], 'answer': 'Blue'}
    reply_text = '<send_user_message_question_reply>\n' + json.dumps([reply]) + '\n</send_user_message_question_reply>'
    with remote_rollout.open('ab') as stream:
        stream.write((json.dumps(message('user', reply_text)) + '\n').encode())
    assert not monitor.desktop_questions(remote_id, verify=True), 'Reject a stale button before the next background poll'
    remote.read(remote_rollout.stat())
    assert remote.timeline[-1]['text'] == 'Pick a color\nBlue'
    assert remote.timeline[-1]['question_replies'] == [{'question': 'Pick a color', 'answer': 'Blue'}]
    assert m.Monitor.conversation_preview(remote)[-1]['question_replies'] == remote.timeline[-1]['question_replies']
    reply_cache = m.SessionCache(root / 'reply-cache')
    reply_cache.save(remote, remote_rollout.stat())
    blob = reply_cache.path(remote_rollout).read_bytes()
    length = struct.unpack('<I', blob[40:44])[0]
    stored = json.loads(blob[44:44 + length])
    stored.pop('question_reply_metadata', None)
    for entry in stored['timeline'] + stored['state']['conversation_tail']:
        entry.pop('question_replies', None)
    encoded = json.dumps(stored).encode()
    payload = struct.pack('<I', len(encoded)) + encoded + blob[44 + length:]
    reply_cache.path(remote_rollout).write_bytes(reply_cache.MAGIC + hashlib.sha256(payload).digest() + payload)
    restored_reply = reply_cache.load(remote_rollout, remote_rollout.stat())
    assert restored_reply and restored_reply.offset == remote.offset
    assert list(restored_reply.entry_offsets) == list(remote.entry_offsets), 'display upgrade retains the complete offset index'
    assert restored_reply.timeline[-1]['question_replies'] == remote.timeline[-1]['question_replies']
    assert restored_reply.conversation_tail[-1]['question_replies'] == remote.timeline[-1]['question_replies']
    reply_cache.save(restored_reply, remote_rollout.stat())
    refreshed = reply_cache.path(remote_rollout).read_bytes()
    refreshed_length = struct.unpack('<I', refreshed[40:44])[0]
    assert json.loads(refreshed[44:44 + refreshed_length])['question_reply_metadata'] is True
    assert not monitor.desktop_questions(remote_id)

    image_id = str(uuid.uuid4())
    image_rollout = root / f'rollout-{image_id}.jsonl'
    png = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/l/oAAAAASUVORK5CYII='
    attachment = record('response_item', {'type': 'message', 'role': 'user', 'content': [
        {'type': 'input_image', 'image_url': 'data:image/png;base64,' + png},
        {'type': 'input_image', 'image_url': 'file:///C:/unrelated.png'},
    ]})
    image_rollout.write_text(json.dumps(attachment) + '\n', encoding='utf-8')
    image_session = m.Session(image_rollout, image_rollout.stat())
    image_session.read(image_rollout.stat())
    monitor.files[image_rollout] = image_session
    assert image_session.timeline[-1]['image_count'] == 1
    assert monitor.chat_image(image_id, 1, 0) == ('image/png', m.base64.b64decode(png))
    assert monitor.chat_image(image_id, 1, 1) is None, 'file URLs in a rollout do not grant file access'
    assert monitor.chat_image(image_id, 2, 0) is None

    transcript = root / ('rollout-' + str(uuid.uuid4()) + '.jsonl')
    def final(text):
        row = message('assistant', text)
        row['payload'].update(phase='final_answer', internal_chat_message_metadata_passthrough={})
        return row
    def event(kind, **payload):
        return record('event_msg', {'type': kind, **payload})
    def append_rows(*entries):
        with transcript.open('ab') as stream:
            for row in entries:
                stream.write((json.dumps(row) + '\n').encode())
    append_rows(event('task_started', turn_id='one'),
                final('Private summary with metadata that looks like a final answer.'),
                record('token_usage_record', {'response_id': 'compact-1'}))
    parsed = m.Session(transcript, transcript.stat())
    parsed.read(transcript.stat())
    assert parsed.entries_seen == 0
    cache.save(parsed, transcript.stat())
    assert cache.load(transcript, transcript.stat()) is None
    append_rows(event('token_count'), record('compacted', {'compaction_response_id': 'compact-1'}),
                final('Private summary from an oversized compaction.'),
                record('token_usage_record', {'response_id': 'compact-2'}),
                event('token_count'),
                record('compacted', {'replacement_history': 'x' * (m.MAX_LINE * 2),
                                     'compaction_response_id': 'compact-2'}),
                final('Real answer.\n\n:codex-annotation{index="1" id="fixture"} More.\n\n'
                      '<oai-mem-citation>\n<citation_entries>\nfixture metadata\n</citation_entries>\n'
                      '<rollout_ids>\nfixture-id\n</rollout_ids>\n</oai-mem-citation>'),
                record('token_usage_record', {'response_id': 'answer-1'}),
                event('task_complete', turn_id='one', last_agent_message='Real answer.\n\nMore.\n'),
                event('task_started', turn_id='two'),
                event('task_complete', turn_id='two', last_agent_message='Real answer.\n\nMore.'))
    parsed.read(transcript.stat())
    assert parsed.skipped == 1
    expected = [('compacted', 'Codex đã nén ngữ cảnh'), ('assistant', 'Real answer.\n\nMore.'),
                ('assistant', 'Real answer.\n\nMore.')]
    assert [(e['kind'], e['text']) for e in parsed.timeline] == expected
    assert [(e['kind'], e['text']) for e in parsed.history()[0].timeline] == expected
    cache.save(parsed, transcript.stat())
    assert list(cache.load(transcript, transcript.stat()).timeline) == list(parsed.timeline)
    monitor.stop()

    helper = root / 'Temp' / 'claude' / 'b10fa7703a65ae45' / str(uuid.uuid4()) / 'scratchpad' / 'codex'
    helper.mkdir(parents=True)
    (helper / 'run-job.sh').write_text('until echo "Reply with the single word OK." | codex exec --skip-git-repo-check -s read-only -; do sleep 1; done\n')
    probe = m.Session(path, path.stat())
    probe.title = m.HEALTH_PROBE_PROMPT
    probe.cwd, probe.source, probe.originator = str(helper), 'exec', 'codex_exec'
    assert probe.summary(now)['system_probe']
    for field, value in [('originator', 'Codex Desktop'), ('source', 'vscode'), ('cwd', temp), ('title', 'Normal task')]:
        original = getattr(probe, field)
        setattr(probe, field, value)
        assert not probe.summary(now)['system_probe'], (field, value)
        setattr(probe, field, original)
    probe.cwd = 'D:/Project'
    probe.message('user', m.HEALTH_PROBE_PROMPT, now)
    probe.message('assistant', 'OK', now + 1)
    probe.caught_up = probe.completed = True
    assert probe.summary(now, set())['system_probe'], 'One exact ping can originate in a normal workspace'
    probe.message('user', 'Continue with the actual task.', now + 2)
    assert not probe.summary(now, set())['system_probe'], 'Keep a real session that continued after the ping'

with tempfile.TemporaryDirectory() as temp:
    path = Path(temp) / ('rollout-' + str(uuid.uuid4()) + '.jsonl')
    long_title = 'Keep the full session title when the window is wide. ' * 8
    path.write_text(json.dumps(message('user', long_title)) + '\n', encoding='utf-8')
    current = m.Session(path, path.stat())
    current.read(path.stat())
    assert current.title == long_title.strip(), 'Do not permanently shorten titles to 120 characters'
    current.title = m.safe_text(long_title.strip(), 120)
    cache = m.SessionCache(Path(temp) / 'cache')
    cache.save(current, path.stat())
    restored = cache.load(path, path.stat())
    assert restored.title == long_title.strip(), 'Recover older shortened titles using their existing index'
    assert restored.offset == current.offset and restored.entries_seen == current.entries_seen

m.NOTIFIER.close()
print('PASS overview snippets/cache, owner identity, probe origin, image offsets, clean transcript and exact pagination.')
