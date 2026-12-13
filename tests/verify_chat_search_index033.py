"""Monitor033 integration using only synthetic histories and public proof files."""
from concurrent.futures import ThreadPoolExecutor
import hashlib
import html
import http.client
import importlib.util
import json
import math
import os
from pathlib import Path
import sys
import tempfile
import threading
from urllib.parse import urlencode
from unittest.mock import patch
import uuid

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'app'))
from bridge_provenance import LEGACY_CONTEXT, VERSION
from chat_search_index import VisibleSearchIndex


def fails(status, function):
    try:
        function()
    except app.ControlError as error:
        assert error.status == status, (status, error.status, str(error))
        return
    raise AssertionError('Expected ControlError ' + str(status))


with tempfile.TemporaryDirectory(prefix='cockdex-monitor-search033-') as temporary, patch.dict(os.environ, {'LOCALAPPDATA': temporary}):
    spec = importlib.util.spec_from_file_location('monitor_search033_fixture', ROOT / 'app/server.py')
    app = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(app)
    target, transport, sender = [str(uuid.uuid4()) for _ in range(3)]
    native_id, message_id, body = 'synthetic-native-id', 'synthetic-bridge-id', 'VISIBLE_BRIDGE_BODY needle'
    carrier = ('[From Claude Desktop session ' + json.dumps(sender) + '; bridge message '
               + json.dumps(message_id) + ']\n' + LEGACY_CONTEXT + '\n\n' + body)
    path = Path(temporary) / ('rollout-' + target + '.jsonl')
    def message(text, channel='final'):
        return {'timestamp': '2026-12-13T08:00:00Z', 'type': 'response_item', 'payload': {
            'type': 'message', 'role': 'assistant', 'channel': channel,
            'content': [{'type': 'output_text', 'text': text}]}}
    native_text = ('Message Type: MESSAGE\nTask name: /root/HIDDEN_NATIVE_RECIPIENT\n'
                   'Sender: /root/HIDDEN_NATIVE_AUTHOR\nPayload:\nVISIBLE_NATIVE_BODY needle')
    rows = [message('😀 old needle and second needle')]
    rows += [message('synthetic filler ' + str(index)) for index in range(350)]
    rows += [{'timestamp': '2026-12-13T08:00:00Z', 'type': 'response_item', 'payload': {
        'type': 'function_call_output', 'name': 'send_message_to_thread', 'namespace': 'codex_app',
        'id': native_id, 'output': '<codex_delegation>\n<source_thread_id>' + transport + '</source_thread_id>\n<input>'
                                 + html.escape(carrier) + '</input>\n</codex_delegation>'}},
        {'timestamp': '2026-12-13T08:00:00Z', 'type': 'response_item', 'payload': {
            'type': 'agent_message', 'id': 'synthetic-agent', 'author': '/root/HIDDEN_NATIVE_AUTHOR',
            'recipient': '/root/HIDDEN_NATIVE_RECIPIENT', 'content': [{'type': 'text', 'text': native_text}]}},
        message('ANALYSIS_PRIVATE', 'analysis'),
        {'timestamp': '2026-12-13T08:00:00Z', 'type': 'response_item',
         'payload': {'type': 'function_call_output', 'call_id': 'synthetic-tool', 'output': 'TOOL_PRIVATE'}}]
    path.write_text(''.join(json.dumps(row) + '\n' for row in rows), encoding='utf-8')
    session = app.Session(path, path.stat()); session.read(path.stat())
    monitor = app.Monitor.__new__(app.Monitor)
    monitor.lock, monitor.files = threading.RLock(), {path: session}
    monitor.ensure_selected_session = lambda _: None
    monitor.search_proof_root = Path(temporary) / 'proofs'
    original_history = app.Session.history
    pages = []
    def counted_history(self, *args, **kwargs):
        pages.append((self.path, self.entries_seen))
        return original_history(self, *args, **kwargs)
    # Search must not invoke graph/title enrichment, even on its first page.
    with patch.object(monitor, 'enrich_source_titles', side_effect=AssertionError('Title enrichment forbidden')), \
         patch.object(app, 'NativeAgentLinks', side_effect=AssertionError('Native graph lookup forbidden')), \
         patch.object(app.Session, 'history', counted_history):
        first = monitor.chat_search(target, 'needle', limit=1)
        assert first['total'] == 4 and first['cache']['status'] == 'built'
        assert len(pages) == math.ceil(session.entries_seen / 64), 'one indexed replay pass only'
        cold_pages = len(pages)
        second = monitor.chat_search(target, 'needle', offset=1, limit=1)
        assert second['total'] == 4 and second['cache']['status'] == 'hit' and len(pages) == cold_pages
        assert monitor.chat_search(target, 'AI collaborator context')['total'] == 1
        assert monitor.chat_search(target, 'HIDDEN_NATIVE_AUTHOR')['total'] == 0
        assert monitor.chat_search(target, 'HIDDEN_NATIVE_RECIPIENT')['total'] == 0
        assert monitor.chat_search(target, 'ANALYSIS_PRIVATE')['total'] == 0
        assert monitor.chat_search(target, 'TOOL_PRIVATE')['total'] == 0
        assert len(pages) == cold_pages

        # Add a genuine-schema synthetic proof; no stale negative TTL may survive.
        directory = monitor.search_proof_root / target / hashlib.sha256(native_id.encode()).hexdigest()
        directory.mkdir(parents=True)
        proof = directory / (hashlib.sha256(message_id.encode()).hexdigest() + '.json')
        claim = {'schema_version': 1, 'issuer': 'bridge-claude-codex', 'issuer_version': VERSION,
            'evidence': 'verified-delivery-and-native-item', 'bridge_message_id': message_id,
            'recipient_thread_id': target, 'native_message_id': native_id, 'transport_thread_id': transport,
            'native_text_sha256': hashlib.sha256(carrier.encode()).hexdigest(),
            'message_sha256': hashlib.sha256(body.encode()).hexdigest(),
            'sender_app': 'claude', 'sender_id': sender, 'created_at': 1}
        proof.write_text(json.dumps(claim), encoding='utf-8')
        assert monitor.chat_search(target, 'AI collaborator context')['total'] == 0
        assert len(pages) == cold_pages * 2, 'changed proof generation rebuilds once'
        sanitized = monitor.chat_search(target, 'VISIBLE_BRIDGE_BODY')['matches'][0]
        assert sanitized['text'] == body and sanitized['source_match_start'] == 0
        assert set(sanitized) == {'sequence','kind','timestamp','text','match_start','match_end','source_match_start','source_match_end'}
        assert 'AI collaborator context' not in repr(next(reversed(monitor._chat_search_index.snapshots.values())).rows)
        proof.write_text(json.dumps({**claim, 'message_sha256': '0' * 64}), encoding='utf-8')
        assert monitor.chat_search(target, 'AI collaborator context')['total'] == 1, 'same-path proof edit invalidates positive cache'
        proof.unlink()
        assert monitor.chat_search(target, 'AI collaborator context')['total'] == 1
        old_boundary, before_append = session.entries_seen, len(pages)
        with path.open('a', encoding='utf-8') as stream:
            stream.write(json.dumps(message('new appended needle')) + '\n')
        session.read(path.stat())
        assert monitor.chat_search(target, 'needle', through=old_boundary)['total'] == 4
        assert len(pages) == before_append, 'old through snapshot needs no history replay'
        assert monitor.chat_search(target, 'needle')['total'] == 5
        assert len(pages) == before_append + 1, 'append replays only one new page'

    # Busy/cancelled requests must not copy offsets or scan proof metadata first.
    monitor._chat_search_index = VisibleSearchIndex(max_waiters=1)
    entered, release = threading.Event(), threading.Event()
    abandoned = threading.Event()
    counts = {'pages': 0, 'contexts': 0, 'copies': 0}
    original_context, original_copy = monitor._search_projection_context, app.copy.copy
    def context():
        counts['contexts'] += 1
        return original_context()
    def copying(value):
        if isinstance(value, app.Session) and value.path == path:
            counts['copies'] += 1
        return original_copy(value)
    def paused_history(self, *args, **kwargs):
        counts['pages'] += 1
        entered.set(); assert release.wait(5)
        return original_history(self, *args, **kwargs)
    with patch.object(monitor, '_search_projection_context', context), patch.object(app.copy, 'copy', copying), \
         patch.object(app.Session, 'history', paused_history), ThreadPoolExecutor(max_workers=3) as pool:
        active = pool.submit(monitor.chat_search, target, 'needle')
        assert entered.wait(2)
        waiter = pool.submit(monitor.chat_search, target, 'abandoned', cancelled=abandoned.is_set)
        for _ in range(100):
            with monitor._chat_search_index.condition:
                if monitor._chat_search_index.waiters == 1:
                    break
            threading.Event().wait(.005)
        fails(429, lambda: monitor.chat_search(target, 'excess'))
        abandoned.set()
        fails(499, lambda: waiter.result(timeout=2))
        assert counts['contexts'] == 1 and counts['copies'] == 1, 'rejected waiters allocate no source snapshot or proof context'
        release.set()
        assert active.result(timeout=3)['total'] == 5
    assert counts['pages'] == math.ceil(session.entries_seen / 64)

    # Explicit complete fallback; incomplete text/progress is never called complete.
    monitor._chat_search_index = VisibleSearchIndex(max_source_bytes=1)
    fallback = monitor.chat_search(target, 'needle')
    assert fallback['total'] == 5 and fallback['cache']['status'] == 'oversized_uncached' and fallback['cache']['complete']
    def partial_history(self, *args, **kwargs):
        replay, start, end = original_history(self, *args, **kwargs)
        for value in replay.timeline:
            if value['kind'] in {'user','assistant','collaborator'}:
                value['text_more'] = True
        return replay, start, end
    with patch.object(app.Session, 'history', partial_history):
        fails(409, lambda: monitor.chat_search(target, 'needle'))
    def stalled_history(self, before, **kwargs):
        replay, _, _ = original_history(self, before, **kwargs)
        return replay, before, before
    with patch.object(app.Session, 'history', stalled_history):
        fails(409, lambda: monitor.chat_search(target, 'needle'))
    with patch.object(app, 'bridge_proof_generation', side_effect=PermissionError('synthetic denial')):
        fails(409, lambda: monitor.chat_search(target, 'needle'))

    # Real HTTP optional request-pair validation and newer-query cancellation.
    app.MONITOR = monitor
    monitor._chat_search_index = VisibleSearchIndex()
    app.SEARCH_REQUESTS = app.LatestSearchRequests()
    server = app.ThreadingHTTPServer(('127.0.0.1', 0), app.Handler)
    server_thread = threading.Thread(target=server.serve_forever, daemon=True); server_thread.start()
    def get(query):
        connection = http.client.HTTPConnection('127.0.0.1', server.server_port, timeout=5)
        try:
            connection.request('GET', '/api/chat-search?' + urlencode({'id':target,'q':'needle',**query}))
            response = connection.getresponse()
            return response.status, json.loads(response.read())
        finally:
            connection.close()
    try:
        client = str(uuid.uuid4())
        for invalid in ({'client_id':client}, {'request_seq':1}, {'client_id':'invalid','request_seq':1},
                        {'client_id':client,'request_seq':0}, {'client_id':client,'request_seq':9007199254740992},
                        {'client_id':client,'request_seq':'one'}):
            assert get(invalid)[0] == 400
        assert get({})[0] == 200, 'old clients retain read-only compatibility'
        monitor._chat_search_index = VisibleSearchIndex()
        entered.clear(); release.clear()
        with patch.object(app.Session, 'history', paused_history), ThreadPoolExecutor(max_workers=2) as pool:
            old = pool.submit(get, {'client_id':client,'request_seq':1})
            assert entered.wait(2)
            new = pool.submit(get, {'client_id':client,'request_seq':2})
            for _ in range(100):
                with app.SEARCH_REQUESTS.lock:
                    current = app.SEARCH_REQUESTS.latest.get((target,client))
                    if current and current[0] == 2:
                        break
                threading.Event().wait(.005)
            release.set()
            old_status, old_body = old.result(timeout=4)
            assert old_status == 499 and 'yêu cầu mới' in old_body['error']
            assert str(monitor.search_proof_root) not in old_body['error']
            new_status, new_body = new.result(timeout=4)
            assert new_status == 200 and new_body['total'] == 5
            assert monitor._chat_search_index.metrics['builds'] == 1
    finally:
        release.set()
        server.shutdown(); server.server_close(); server_thread.join()

print('PASS Monitor033 integration: dedicated fresh proof projection/no titles or graph, one cold replay/warm and paging no parser, stale proof edits, append snapshot/tail, bounded admission before copies, busy/cancel, sanitized results, complete explicit fallback and partial/progress rejection; synthetic files only')
