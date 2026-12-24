"""Real indexed old-message search and authenticated HTTP; synthetic history only."""
import http.client
import importlib.util
import json
import os
from pathlib import Path
import sys
import tempfile
import threading
from urllib.parse import urlencode
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'app'))
from chat_search import visible_search_text
annotation_rows = [{'text': 'Selected quote needle', 'annotation': 'User reply needle', 'id': 'private-metadata'}]
annotated = ('# Response annotations:\nEach item contains text selected from an earlier Codex response and may include a user comment.\n'
             '<response-annotations>\n' + json.dumps(annotation_rows) + '\n</response-annotations>\n\n## My request:\nExtra request')
visible_annotation = visible_search_text({'kind':'user','text':annotated})
assert visible_annotation == 'Selected quote needle\n\nUser reply needle\n\nExtra request'
assert 'private-metadata' not in visible_annotation
assert visible_search_text({'kind':'user','text':'Example:\n'+annotated}) == 'Example:\n'+annotated
assert visible_search_text({'kind':'user','text':annotated.replace('"annotation": "User reply needle"','"annotation": 12')}) != visible_annotation

# Synthetic carriers exercise the verified display projection, never private logs.
bridge_carrier = '[SYNTHETIC_BRIDGE_PRIVATE_HEADER] VISIBLE_BRIDGE_BODY'
native_carrier = ('Message Type: MESSAGE\nTask name: /root/NATIVE_PRIVATE_RECIPIENT\n'
                  'Sender: /root/NATIVE_PRIVATE_AUTHOR\nPayload:\nVISIBLE_NATIVE_BODY')
native_entry = {'kind': 'collaborator', 'text': native_carrier,
                'message_source': 'native_agent', 'agent_recipient': '/root/NATIVE_PRIVATE_RECIPIENT',
                'agent_author': '/root/NATIVE_PRIVATE_AUTHOR'}
assert visible_search_text(native_entry) == 'VISIBLE_NATIVE_BODY'
for changes in ({'agent_recipient': '/root/unverified'}, {'agent_author': '/root/unverified'},
                {'message_source': 'unverified'}, {'kind': 'assistant'}):
    assert visible_search_text({**native_entry, **changes}) == native_carrier, 'unverified envelope must remain literal'
assert visible_search_text({'kind': 'collaborator', 'text': bridge_carrier,
                            'display_text': 'UNVERIFIED_DISPLAY'}) == bridge_carrier

with tempfile.TemporaryDirectory(prefix='cockdex-search-') as temporary, patch.dict(os.environ, {'LOCALAPPDATA': temporary}):
    spec = importlib.util.spec_from_file_location('search_fixture', ROOT / 'app/server.py')
    app = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(app)
    identifier = '00000000-0000-0000-0000-000000000032'
    path = Path(temporary) / ('rollout-' + identifier + '.jsonl')
    def message(text, **extra):
        return {'timestamp': '2026-12-13T08:00:00Z', 'type': 'response_item',
                'payload': {'type': 'message', 'role': 'assistant', 'content': [{'type': 'output_text', 'text': text}], **extra}}
    rows = [message('😀 Vietnamese tìm trong chat <script> tìm trong chat'),
            message('prefix ' * 2000 + 'TAIL_ONLY_NEEDLE', channel='final'),
            message('PRIVATE_ANALYSIS_NEEDLE', channel='analysis')]
    rows += [message(f'Ordinary unique answer {i}') for i in range(330)]
    rows += [message(bridge_carrier), message(native_carrier)]
    path.write_text(''.join(json.dumps(row, ensure_ascii=False) + '\n' for row in rows), encoding='utf-8')
    session = app.Session(path, path.stat()); session.read(path.stat())
    assert session.entries_seen > app.MAX_ENTRIES
    monitor = app.Monitor.__new__(app.Monitor)
    monitor.lock, monitor.lock_ids, monitor.files = threading.RLock(), set(), {path: session}
    monitor.search_proof_root = Path(temporary) / 'proofs'
    monitor.ensure_selected_session = lambda _: None
    result = monitor.chat_search(identifier, 'TÌM TRONG CHAT', 0, 1)
    assert result['total'] == 2 and result['has_more'] and len(result['matches']) == 1
    hit = result['matches'][0]
    assert hit['sequence'] == 1 and hit['match_start'] == 13
    assert hit['text'][hit['match_start']:hit['match_end']] == 'tìm trong chat'
    assert monitor.chat_search(identifier, 'tìm trong chat', 1, 1)['matches'][0]['source_match_start'] > hit['source_match_start']
    assert monitor.chat_search(identifier, 'TAIL_ONLY_NEEDLE')['total'] == 1, 'search includes beyond preview truncation'
    assert monitor.chat_search(identifier, 'PRIVATE_ANALYSIS_NEEDLE')['total'] == 0
    projected_batches = []
    def synthetic_display_projection(entries):
        projected_batches.append(len(entries))
        projected = []
        for entry in entries:
            if entry.get('text') == bridge_carrier:
                entry = {**entry, 'text': 'VISIBLE_BRIDGE_BODY'}
            elif entry.get('text') == native_carrier:
                entry = {**entry, 'text': visible_search_text(native_entry)}
            projected.append(entry)
        return projected
    with patch.object(monitor, '_search_projection_context',
                      return_value=('synthetic-test-projection', synthetic_display_projection, None)):
        assert monitor.chat_search(identifier, 'SYNTHETIC_BRIDGE_PRIVATE_HEADER')['total'] == 0
        bridge_hit = monitor.chat_search(identifier, 'VISIBLE_BRIDGE_BODY')['matches'][0]
        assert bridge_hit['text'] == 'VISIBLE_BRIDGE_BODY' and bridge_hit['source_match_start'] == 0
        assert monitor.chat_search(identifier, 'NATIVE_PRIVATE_RECIPIENT')['total'] == 0
        assert monitor.chat_search(identifier, 'NATIVE_PRIVATE_AUTHOR')['total'] == 0
        native_hit = monitor.chat_search(identifier, 'VISIBLE_NATIVE_BODY')['matches'][0]
        assert native_hit['text'] == 'VISIBLE_NATIVE_BODY' and native_hit['source_match_start'] == 0
        assert monitor.chat_search(identifier, 'TAIL_ONLY_NEEDLE')['total'] == 1, 'projection preserves old indexed pages'
    assert len(projected_batches) > 1 and all(0 < size <= 64 for size in projected_batches), 'projection stays page-bounded'
    context = monitor.chat_search_context(identifier, 1, session.history_version)
    assert context['entries'][0]['sequence'] == 1 and len(context['entries']) <= 41
    try:
        monitor.chat_search_context(identifier, 1, 'stale')
    except app.ControlError as error:
        assert error.status == 409
    else:
        raise AssertionError('Stale history admitted')
    snapshot = session.entries_seen
    with path.open('a', encoding='utf-8') as stream:
        stream.write(json.dumps(message('Ordinary unique answer appended')) + '\n')
    session.read(path.stat())
    assert monitor.chat_search(identifier, 'Ordinary unique answer', through=snapshot)['total'] == 330
    assert monitor.chat_search(identifier, 'Ordinary unique answer')['total'] == 331
    assert monitor.chat_search(identifier, 'Ordinary unique answer', through=snapshot)['entries_seen'] == snapshot

    # Indexed offsets must not be reused after same-size rewrite, truncation or replacement.
    for change in ('rewrite', 'truncate', 'replace'):
        changed_path = Path(temporary) / ('changed-' + change + '.jsonl')
        original = (json.dumps(message('ORIGINAL')) + '\n').encode('utf-8')
        changed_path.write_bytes(original)
        changed = app.Session(changed_path, changed_path.stat()); changed.read(changed_path.stat())
        if change == 'rewrite':
            old_stat = changed_path.stat()
            changed_path.write_bytes(original.replace(b'ORIGINAL', b'REPLACED'))
            os.utime(changed_path, ns=(old_stat.st_atime_ns, old_stat.st_mtime_ns + 1_000_000_000))
        elif change == 'truncate':
            changed_path.write_bytes(b'')
        else:
            replacement = Path(temporary) / 'replacement.jsonl'
            replacement.write_bytes(original)
            os.replace(replacement, changed_path)
        try:
            app.search_conversation(changed, 'ORIGINAL')
        except app.ControlError as error:
            assert error.status == 409
        else:
            raise AssertionError('Changed indexed source admitted: ' + change)
    app.MONITOR = monitor
    server = app.ThreadingHTTPServer(('127.0.0.1', 0), app.Handler)
    worker = threading.Thread(target=server.serve_forever, daemon=True); worker.start()
    def get(route, query, headers=None):
        connection = http.client.HTTPConnection('127.0.0.1', server.server_port, timeout=10)
        try:
            connection.request('GET', route + '?' + urlencode(query), headers=headers or {})
            response = connection.getresponse()
            return response.status, json.loads(response.read())
        finally:
            connection.close()
    try:
        route = '/api/chat-search'
        assert get(route, {'id': identifier, 'q': 'TAIL_ONLY_NEEDLE'})[1]['total'] == 1
        for query in ({'id': identifier, 'q': ''}, {'id': identifier, 'q': 'x', 'limit': 0},
                      {'id': identifier, 'q': 'x', 'offset': -1}, {'id': identifier, 'q': 'x', 'path': 'C:/private'}):
            assert get(route, query)[0] == 400
        assert get(route, [('id', identifier), ('id', identifier), ('q', 'x')])[0] == 400
        assert get(route, {'id': identifier, 'q': 'x'}, {'Sec-Fetch-Site': 'cross-site'})[0] == 403
        assert get(route, {'id': identifier, 'q': 'x'}, {'Host': 'foreign.invalid'})[0] == 403
        assert get('/api/chat-search-context', {'id': identifier, 'sequence': 1, 'history_version': session.history_version})[0] == 200
        assert get('/api/chat-search-context', {'id': identifier, 'sequence': 1, 'history_version': 'stale'})[0] == 409
        with patch.object(app.Handler, 'control_context', return_value=(False, 'unpaired')), \
                patch.object(app.CONTROL_AUTH, 'check', return_value=False):
            assert get(route, {'id': identifier, 'q': 'TAIL_ONLY_NEEDLE'})[0] == 401
            assert get('/api/chat-search-context', {'id': identifier, 'sequence': 1, 'history_version': session.history_version})[0] == 401
    finally:
        server.shutdown(); server.server_close(); worker.join()
print('PASS indexed whole-chat search: old pages/full message/Unicode/verified visible projections/literal envelope gating/count/paging/context/stale/auth validation')
