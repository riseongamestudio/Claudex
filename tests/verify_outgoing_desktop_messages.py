"""Actual native send receipts, indexed expansion, ancestry links and controller projection."""
import copy
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import struct
import sys
import tempfile
import threading
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'app'))
from desktop_messages import extract_outgoing_desktop, native_send_call, NativeAgentLinks, project_control_item
from control import Controller
from external_cli import ExternalCliController

OWNER = '00000000-0000-0000-0000-000000000001'
TARGET = '00000000-0000-0000-0000-000000000002'
CHILD = '00000000-0000-0000-0000-000000000003'
OTHER = '00000000-0000-0000-0000-000000000004'
TS = '2026-12-13T10:00:00Z'


def record(kind, payload):
    return {'type': kind, 'timestamp': TS, 'payload': payload}


def desktop(text='Actual message', key='mcp-send-1', **changes):
    item = {'type': 'McpToolCall', 'id': key, 'server': 'codex_app', 'tool': 'send_message_to_thread',
            'arguments': {'threadId': TARGET, 'prompt': text}, 'status': 'completed',
            'result': {'isError': False, 'content': [{'type': 'text', 'text': json.dumps({'threadId': TARGET})}]}}
    item.update(changes)
    return record('event_msg', {'type': 'item_completed', 'thread_id': OWNER, 'item': item})


def native(key, message, operation='send_message', target='/root/child'):
    args = {'message': message, ('task_name' if operation == 'spawn_agent' else 'target'): target}
    return record('response_item', {'type': 'function_call', 'namespace': 'collaboration', 'name': operation,
                                   'call_id': key, 'arguments': json.dumps(args)})


def output(key, value='', **extra):
    return record('response_item', {'type': 'function_call_output', 'call_id': key, 'output': value, **extra})


accepted = extract_outgoing_desktop(desktop(), OWNER)
assert accepted['text'] == 'Actual message' and accepted['direction'] == 'outgoing'
assert accepted['source_thread_id'] == OWNER and accepted['target_thread_id'] == TARGET
assert accepted['native_item_id']=='mcp-send-1' and accepted['message_id']=='outgoing-mcp-send-1'
assert accepted['delivery_state'] == 'accepted' and accepted['delivery_reason'] == 'matching_native_receipt'
assert extract_outgoing_desktop(desktop(result={'isError': True, 'content': []}), OWNER)['delivery_state'] == 'failed'
assert extract_outgoing_desktop(desktop(result=None), OWNER)['delivery_state'] == 'uncertain'
mismatch = desktop(result={'isError': False, 'content': [{'type': 'text', 'text': json.dumps({'threadId': OTHER})}]})
assert extract_outgoing_desktop(mismatch, OWNER)['delivery_reason'] == 'receipt_target_mismatch'
for bad in [None, {}, record('response_item', desktop()['payload']), desktop(server='other'), desktop(tool='read_thread'),
            record('event_msg', {**desktop()['payload'], 'type': 'item_started'}),
            record('event_msg', {**desktop()['payload'], 'thread_id': OTHER})]:
    assert extract_outgoing_desktop(bad, OWNER) is None
quoted = record('response_item', {'type': 'custom_tool_call', 'name': 'exec', 'input': json.dumps(desktop())})
assert extract_outgoing_desktop(quoted, OWNER) is None and native_send_call(quoted) is None


class Provider:
    ambiguous = False
    def metadata(self, identifier):
        return {OWNER: {'id': OWNER, 'is_agent': False},
                CHILD: {'id': CHILD, 'is_agent': True, 'parent_id': OWNER}}.get(identifier)
    def snapshot(self, root):
        assert root == OWNER
        rows = [{'id': CHILD, 'parent_id': OWNER, 'agent_path': '/root/child'}]
        if self.ambiguous:
            rows.append({'id': OTHER, 'parent_id': OWNER, 'agent_path': '/root/child'})
        return {'thread_id': root, 'agents': rows, 'truncated': False}


provider = Provider()
incoming = {'kind': 'collaborator', 'message_source': 'native_agent', 'owner_thread_id': OWNER,
            'recipient_thread_id': OWNER, 'agent_author': '/root/child', 'agent_recipient': '/root'}
linked = NativeAgentLinks(provider).enrich(incoming)
assert linked['source_thread_id'] == CHILD and linked['agent_uuid_provenance'] == 'native_ancestry'
provider.ambiguous = True
assert 'source_thread_id' not in NativeAgentLinks(provider).enrich(linked), 'Withdraw stale UUID on ambiguous path'
provider.ambiguous = False
assert 'source_thread_id' not in NativeAgentLinks(provider).enrich({**incoming, 'agent_author': '/root/unknown'})
assert 'source_thread_id' not in NativeAgentLinks(provider).enrich({**incoming, 'agent_recipient': '/root/child'})

with tempfile.TemporaryDirectory(prefix='cockdex-outgoing-') as temporary, patch.dict(os.environ, {'LOCALAPPDATA': temporary}):
    spec = importlib.util.spec_from_file_location('outgoing_messages_test', ROOT / 'app/server.py')
    m = importlib.util.module_from_spec(spec);spec.loader.exec_module(m)
    folder = Path(temporary);path = folder / ('rollout-' + OWNER + '.jsonl')
    long_text = 'Native full message\n' * 400 + 'EXACT FINAL LINE'
    rows = [desktop(long_text), desktop(long_text), native('native-call', long_text), output('native-call'),
            native('native-failed', 'Failed attempt'), output('native-failed', '{"isError":true}'),
            native('native-uncertain', 'Unknown attempt'), output('native-uncertain', '{"other":true}'),
            native('native-followup', 'Follow-up task', 'followup_task'), output('native-followup'),
            native('native-spawn', 'Initial task', 'spawn_agent', 'child'), output('native-spawn', '{"task_name":"/root/child"}'),
            record('response_item', {'type': 'agent_message', 'id': 'amsg-verified', 'author': '/root/child',
                                    'recipient': '/root', 'content': [{'type': 'text', 'text': 'Incoming native result'}]})]
    path.write_text(''.join(json.dumps(row) + '\n' for row in rows), encoding='utf-8')
    session = m.Session(path, path.stat());session.read(path.stat())
    entries = [entry for entry in session.timeline if entry['kind'] == 'collaborator']
    assert len(entries) == 7, 'A repeated native MCP item must produce one bubble, not two'
    assert [entry.get('delivery_state') for entry in entries[:-1]] == ['accepted','submitted','failed','uncertain','submitted','accepted']
    assert entries[0]['text_more'] and entries[1]['text_more']
    assert entries[1]['native_item_id']=='native-call' and entries[1]['message_id']=='outgoing-native-call'
    monitor = m.Monitor.__new__(m.Monitor)
    monitor.lock, monitor.lock_ids, monitor.files = threading.RLock(), set(), {path: session}
    with patch.object(m, 'AGENT_THREADS', provider), patch.object(m, 'desktop_catalog', return_value={
            OWNER: {'name': 'Owner'}, TARGET: {'name': 'Target'}, CHILD: {'name': 'Native child'}}):
        units = monitor.rendered_units(session, include_live=False)
        bubbles = [unit for unit in units if unit['kind'] == 'collaborator']
        assert bubbles[0]['target_title'] == 'Target'
        assert bubbles[1]['target_thread_id'] == CHILD and bubbles[1]['agent_author'] == '/root'
        assert bubbles[-1]['source_thread_id'] == CHILD and bubbles[-1]['source_title'] == 'Native child'
        for entry in entries[:2]:
            expanded = monitor.chat_message(OWNER, entry['sequence'], session.history_version)['message']
            assert expanded['text'] == long_text and expanded['direction'] == 'outgoing'
            assert expanded['delivery_state'] in {'accepted','submitted'}
        history = monitor.history_page(OWNER)
        history_messages = [entry for entry in history['entries'] if entry['kind'] == 'collaborator']
        assert len(history_messages) == len(entries) and history_messages[1]['target_thread_id'] == CHILD
        # The owned controller omitted native collaboration tool messages. Use
        # exact existing tool IDs to weave actual rollout records in place.
        owned = {'id': OWNER, 'messages': [{'id':'native-call','role':'tool','text':'send_message'},
                 {'id':'live-delta','role':'assistant','text':'Unindexed live tail'}]}
        with patch.object(m, 'MONITOR', monitor):
            m.project_control_transcript(owned)
            m.enrich_control_messages({'threads':[owned]})
        ordered = owned['messages']
        native_index = next(i for i,v in enumerate(ordered) if v['id']=='native-call')
        sent_index = next(i for i,v in enumerate(ordered) if v.get('message_id')=='outgoing-native-call')
        assert native_index < sent_index < len(ordered)-1
        assert ordered[-1]['id']=='live-delta'
        assert ordered[sent_index]['sequence'] == entries[1]['sequence'] and ordered[sent_index]['text_more']
        assert ordered[sent_index]['history_version'] == session.history_version
        assert ordered[sent_index]['target_thread_id'] == CHILD
        assert sum(v.get('role')=='collaborator' for v in ordered)==7

    # New native sends are absent from old offset indexes: require a single source replay.
    cache = m.SessionCache(folder / 'cache');cache.save(session, path.stat())
    restored = cache.load(path, path.stat())
    assert restored and restored.native_send_links == session.native_send_links
    replay, _, _ = restored.history(count=100)
    assert len([entry for entry in replay.timeline if entry['kind'] == 'collaborator']) == 7
    cache_path = cache.path(path);blob = cache_path.read_bytes();size = struct.unpack('<I',blob[40:44])[0]
    data = json.loads(blob[44:44+size]);data.pop('outgoing_message_metadata')
    encoded = json.dumps(data).encode();payload = struct.pack('<I',len(encoded)) + encoded + blob[44+size:]
    cache_path.write_bytes(cache.MAGIC + hashlib.sha256(payload).digest() + payload)
    assert cache.load(path,path.stat()) is None

    # Owned/CLI live and hydration use native item admission and a field allowlist.
    item = copy.deepcopy(desktop()['payload']['item']);item['type'] = 'mcpToolCall'
    thread = {'id': OWNER, 'messages': []}
    controller = Controller.__new__(Controller)
    controller._hydrate(thread, {'turns': [{'items': [item,item]}]})
    assert len(thread['messages']) == 1 and thread['messages'][0]['role'] == 'collaborator'
    assert thread['messages'][0]['target_thread_id'] == TARGET
    assert project_control_item({**item,'status':'inProgress'},OWNER) is None
    controller._message(thread,'allowlist','collaborator','Message',metadata={'target_thread_id':TARGET,'csrf':'NOT PUBLIC'})
    assert 'csrf' not in thread['messages'][-1]
    controller_long = 'START OF OWNED MESSAGE\n' + 'x' * 120000 + '\nEND OF OWNED MESSAGE'
    controller._message(thread,'long-owned','collaborator',controller_long,metadata=accepted)
    assert thread['messages'][-1]['text'] == controller_long
    external = ExternalCliController.__new__(ExternalCliController);external.pending = {}
    thread = {'id': OWNER, 'messages': []};external._hydrate(thread,{'turns':[{'items':[item]}]})
    assert sum(message['role']=='collaborator' for message in thread['messages']) == 1
    assert sum(message['role']=='tool' and message['item']['id']==item['id'] for message in thread['messages']) == 1

print('PASS outgoing messaging: actual nested-exec MCP receipts, no quoted/JS inference, native send/followup/spawn admission, failed/uncertain states, mirror dedupe, ancestry-only UUIDs, indexed full/history/cache and owned/CLI typed hydration')
