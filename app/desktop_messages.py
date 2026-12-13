"""Recognize authoritative incoming Desktop messages, never quoted tool context.

source_thread_id identifies transport. It does not establish a human/Claude/AI
author; consumers should render a generic collaborator role and preserve it as
metadata, rather than infer identity from the prose or carrier chat name.
"""
import html
import hashlib
import json
import re
from collections import OrderedDict

MAX_ENVELOPE_CHARS = 2 * 1024 * 1024
_UUID = r'[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}'
_ENVELOPE = re.compile(r'\s*<codex_delegation>\s*<source_thread_id>(' + _UUID
                       + r')</source_thread_id>\s*<input>([\s\S]*?)</input>\s*</codex_delegation>\s*')
_MESSAGE_ID = re.compile(r'[A-Za-z0-9_-]{1,256}')

# One contract for recent units, indexed history and full-message expansion.
COLLABORATOR_FIELDS = ('source_thread_id', 'target_thread_id', 'target_title', 'owner_thread_id',
    'direction', 'delivery_state', 'delivery_reason', 'native_operation', 'agent_uuid_provenance',
    'native_item_id',
    'recipient_thread_id', 'message_id', 'native_text_sha256', 'agent_author', 'agent_recipient',
    'message_source', 'worker_event_id', 'worker_event_kind', 'worker_registration_id', 'worker_payload_hash')
DISPLAY_NAME_FIELDS = ('source_display_name', 'source_display_name_provenance',
                       'target_display_name', 'target_display_name_provenance')
COLLABORATOR_FIELDS += DISPLAY_NAME_FIELDS


def _json_object(value):
    if isinstance(value, dict):
        return value
    if isinstance(value, str) and len(value) <= MAX_ENVELOPE_CHARS:
        try:
            parsed = json.loads(value)
            return parsed if isinstance(parsed, dict) else None
        except (ValueError, TypeError, RecursionError):
            pass
    return None


def _outgoing(text, owner, identifier, source, **extra):
    if (not isinstance(text, str) or not text.strip() or len(text) > MAX_ENVELOPE_CHARS
            or not isinstance(owner, str) or not re.fullmatch(_UUID, owner)
            or not isinstance(identifier, str) or not _MESSAGE_ID.fullmatch(identifier)):
        return None
    return {'text': text, 'message_id': 'outgoing-' + identifier, 'message_source': source,
            'native_item_id': identifier,
            'source_thread_id': owner, 'owner_thread_id': owner, 'direction': 'outgoing',
            'native_text_sha256': hashlib.sha256(text.encode('utf-8')).hexdigest(), **extra}


def extract_outgoing_desktop(row, owner):
    """A completed native MCP item includes the actual arguments even inside exec.

    Never search JavaScript source or a quoted tool result for a purported send.
    A matching native receipt establishes acceptance, not receiver processing.
    """
    if not isinstance(row, dict):
        return None
    payload = row.get('payload')
    if (row.get('type') != 'event_msg' or not isinstance(payload, dict)
            or payload.get('type') != 'item_completed' or payload.get('thread_id', owner) != owner):
        return None
    item = payload.get('item')
    if (not isinstance(item, dict) or item.get('type') != 'McpToolCall'
            or item.get('server') != 'codex_app' or item.get('tool') != 'send_message_to_thread'):
        return None
    arguments = _json_object(item.get('arguments'))
    target = arguments.get('threadId') if arguments else None
    if not isinstance(target, str) or not re.fullmatch(_UUID, target):
        return None
    state, reason = 'uncertain', 'receipt_missing'
    result = item.get('result')
    if item.get('status') in {'failed', 'error'} or isinstance(result, dict) and result.get('isError') is True:
        state, reason = 'failed', 'tool_error'
    elif item.get('status') == 'completed' and isinstance(result, dict):
        content = result.get('content')
        receipt = (_json_object(content[0].get('text')) if isinstance(content, list) and len(content) == 1
                   and isinstance(content[0], dict) and content[0].get('type') == 'text' else None)
        if receipt and receipt.get('threadId') == target and result.get('isError') is False:
            state, reason = 'accepted', 'matching_native_receipt'
        elif receipt and 'threadId' in receipt:
            reason = 'receipt_target_mismatch'
    return _outgoing(arguments.get('prompt'), owner, item.get('id'), 'desktop_send',
                     target_thread_id=target, recipient_thread_id=target,
                     delivery_state=state, delivery_reason=reason)


def native_send_call(row):
    """Recognize real native collaboration calls, never arbitrary exec text."""
    payload = row.get('payload') if isinstance(row, dict) else None
    if (not isinstance(payload, dict) or row.get('type') != 'response_item'
            or payload.get('type') != 'function_call' or payload.get('namespace') != 'collaboration'
            or payload.get('name') not in {'send_message', 'followup_task', 'spawn_agent'}):
        return None
    arguments = _json_object(payload.get('arguments'))
    identifier = payload.get('call_id')
    if not arguments or not isinstance(identifier, str) or not _MESSAGE_ID.fullmatch(identifier):
        return None
    target = arguments.get('task_name') if payload['name'] == 'spawn_agent' else arguments.get('target')
    text = arguments.get('message')
    if (not isinstance(target, str) or not target or len(target) > 400 or '\0' in target
            or not isinstance(text, str) or not text.strip() or len(text) > MAX_ENVELOPE_CHARS):
        return None
    return {'call_id': identifier, 'target': target, 'text': text, 'operation': payload['name']}


def extract_outgoing_agent(call, row, owner):
    payload = row.get('payload') if isinstance(row, dict) else None
    if (not call or not isinstance(payload, dict) or row.get('type') != 'response_item'
            or payload.get('type') != 'function_call_output' or payload.get('call_id') != call['call_id']):
        return None
    state, reason = 'uncertain', 'unrecognized_native_result'
    result = _json_object(payload.get('output'))
    target = call['target']
    if payload.get('is_error') is True or result and (result.get('isError') is True or 'error' in result):
        state, reason = 'failed', 'tool_error'
    elif call['operation'] == 'spawn_agent':
        if result and isinstance(result.get('task_name'), str) and result['task_name'].startswith('/'):
            target = result['task_name']
            state, reason = 'accepted', 'native_spawn_receipt'
    elif payload.get('output') == '':
        state, reason = 'submitted', 'native_tool_returned'
    return _outgoing(call['text'], owner, call['call_id'], 'native_agent',
                     agent_recipient=target, native_operation=call['operation'],
                     delivery_state=state, delivery_reason=reason)


class NativeAgentLinks:
    """Resolve paths only inside the exact verified native ancestry graph.

    Paths can be reused by different agent UUIDs. Ambiguous, truncated or missing
    graphs produce no UUID link; neither titles nor message prose repair them.
    """
    def __init__(self, provider):
        self.provider, self.metadata, self.graphs = provider, OrderedDict(), {}

    def _meta(self, identifier):
        if identifier not in self.metadata:
            if len(self.metadata) >= 4096:
                return None
            self.metadata[identifier] = self.provider.metadata(identifier)
        return self.metadata[identifier]

    def _graph(self, owner):
        row, seen = self._meta(owner), set()
        if not row:
            return None
        while row.get('is_agent'):
            if row['id'] in seen or len(seen) >= 8 or not row.get('parent_id'):
                return None
            seen.add(row['id']);row = self._meta(row['parent_id'])
            if not row:
                return None
        root = row['id']
        if root not in self.graphs:
            if len(self.graphs) >= 256:
                return None
            graph = self.provider.snapshot(root)
            if not graph or graph.get('truncated'):
                self.graphs[root] = None
            else:
                paths = {'/root': {root}}
                for agent in graph.get('agents', ()):
                    if agent.get('agent_path'):
                        paths.setdefault(agent['agent_path'], set()).add(agent['id'])
                self.graphs[root] = paths
        return self.graphs[root]

    def enrich(self, entry):
        if entry.get('message_source') != 'native_agent':
            return entry
        # Names are presentation metadata, re-derived on every projection so a
        # rename or withdrawn ancestry can never leave a stale human identity.
        entry = {key: value for key, value in entry.items() if key not in DISPLAY_NAME_FIELDS}
        if entry.get('agent_uuid_provenance') == 'native_ancestry':
            stale = {'target_thread_id', 'agent_uuid_provenance', 'target_title'}
            if entry.get('direction') == 'outgoing':
                stale.add('recipient_thread_id')
            if entry.get('direction') != 'outgoing':
                stale.update({'source_thread_id', 'source_title'})
            entry = {key: value for key, value in entry.items() if key not in stale}
        owner = entry.get('owner_thread_id') or entry.get('recipient_thread_id')
        if not isinstance(owner, str) or not re.fullmatch(_UUID, owner):
            return entry
        try:
            paths = self._graph(owner)
        except (OSError, ValueError, KeyError, TypeError):
            return entry
        if not paths:
            return entry
        own_paths = [path for path, ids in paths.items() if ids == {owner}]
        if len(own_paths) != 1:
            return entry
        outgoing = entry.get('direction') == 'outgoing'
        recipient = entry.get('agent_recipient')
        if outgoing:
            candidates = [recipient] if isinstance(recipient, str) and recipient.startswith('/') else [own_paths[0] + '/' + str(recipient)]
            resolved = {identifier for path in candidates for identifier in paths.get(path, ())}
            extra = {'agent_author': own_paths[0], 'source_thread_id': owner}
            if len(resolved) == 1:
                extra.update(target_thread_id=next(iter(resolved)), recipient_thread_id=next(iter(resolved)),
                             agent_recipient=candidates[0], agent_uuid_provenance='native_ancestry')
            return {**entry, **extra}
        if paths.get(recipient) != {owner}:
            return entry
        authors = paths.get(entry.get('agent_author'), set())
        if len(authors) != 1:
            return entry
        return {**entry, 'source_thread_id': next(iter(authors)), 'target_thread_id': owner, 'recipient_thread_id': owner,
                'agent_uuid_provenance': 'native_ancestry'}

    def display_names(self, entry, titles):
        """Human labels only for UUIDs verified by this projection's ancestry.

        Reuse the per-projection bounded UUID cache above; repeated messages do
        not cause per-message SQLite reads. AgentThreads refreshes native names
        independently of rollout/history caches. A path-derived fallback in
        metadata['name'] is deliberately not evidence of a native nickname.
        """
        if (entry.get('message_source') != 'native_agent'
                or entry.get('agent_uuid_provenance') != 'native_ancestry'):
            return entry
        labels = {}
        for side in ('source', 'target'):
            identifier = entry.get(side + '_thread_id')
            if not isinstance(identifier, str) or not re.fullmatch(_UUID, identifier):
                continue
            try:
                meta = self._meta(identifier)
            except (OSError, ValueError, KeyError, TypeError):
                continue
            if not isinstance(meta, dict) or meta.get('id') != identifier:
                continue
            if meta.get('is_agent'):
                label, provenance = meta.get('native_name'), 'native_ancestry_name'
            else:
                label, provenance = titles.get(identifier) or meta.get('title'), 'chat_title'
                if label == identifier[:8]:
                    label = meta.get('title')
            if not isinstance(label, str):
                continue
            label = re.sub(r'\s+', ' ', label.replace('\0', '')).strip()[:400]
            if not label or label.startswith('/') or label == identifier[:8]:
                continue
            labels[side + '_display_name'] = label
            labels[side + '_display_name_provenance'] = provenance
        return {**entry, **labels} if labels else entry


def project_control_item(item, owner):
    """Native app-server item projection; never derive identity from user text."""
    if not isinstance(item, dict):
        return None
    if item.get('type') == 'mcpToolCall':
        if item.get('status') not in {'completed', 'failed', 'error'}:
            return None
        return extract_outgoing_desktop({'type': 'event_msg', 'payload': {
            'type': 'item_completed', 'thread_id': owner, 'item': {**item, 'type': 'McpToolCall'}}}, owner)
    if item.get('type') in {'FunctionCallOutput', 'function_call_output'}:
        row = ({'type': 'response_item', 'payload': item} if item['type'] == 'function_call_output'
               else {'type': 'event_msg', 'payload': {'type': 'item_completed', 'item': item}})
        return extract_incoming(row) or extract_worker_event(row, owner)
    if item.get('type') == 'agent_message':
        return extract_agent_message({'type': 'response_item', 'payload': item})
    return None


def extract_incoming(row):
    """Return text/transport/messageID for the two exact native record shapes."""
    if not isinstance(row, dict) or not isinstance(row.get('payload'), dict):
        return None
    payload = row['payload']
    if row.get('type') == 'response_item' and payload.get('type') == 'function_call_output':
        item = payload
    elif (row.get('type') == 'event_msg' and payload.get('type') == 'item_completed'
          and isinstance(payload.get('item'), dict) and payload['item'].get('type') == 'FunctionCallOutput'):
        item = payload['item']
    else:
        return None
    if item.get('name') != 'send_message_to_thread' or item.get('namespace') != 'codex_app':
        return None
    output = item.get('output')
    if not isinstance(output, str) or len(output) > MAX_ENVELOPE_CHARS:
        return None
    match = _ENVELOPE.fullmatch(output)
    if match is None:
        return None
    text = html.unescape(match[2]).strip()
    if not text:
        return None
    identifier = item.get('id')
    return {'text': text, 'source_thread_id': match[1],
            'native_text_sha256': hashlib.sha256(text.encode('utf-8')).hexdigest(),
            'message_id': identifier if isinstance(identifier, str) and _MESSAGE_ID.fullmatch(identifier) else None}


def extract_worker_event(row, target_thread_id):
    """Promote only a native gateway output addressed to this exact session.

    The registration describes a worker, not a human author or new authority.
    Quoted envelopes in ordinary messages and unrelated tool results stay text.
    """
    if not isinstance(row, dict) or not isinstance(row.get('payload'), dict):
        return None
    payload = row['payload']
    if row.get('type') == 'response_item' and payload.get('type') == 'function_call_output':
        item = payload
    elif (row.get('type') == 'event_msg' and payload.get('type') == 'item_completed'
          and isinstance(payload.get('item'), dict) and payload['item'].get('type') == 'FunctionCallOutput'):
        item = payload['item']
    else:
        return None
    if item.get('name') != 'worker_event' or item.get('namespace') != 'cockdex':
        return None
    from worker_events import MAX_ENVELOPE_BYTES, WorkerEventError, envelope_hash, validate_envelope
    output = item.get('output')
    if not isinstance(output, str) or len(output) > MAX_ENVELOPE_BYTES:
        return None
    try:
        def unique(pairs):
            value = {}
            for key, item_value in pairs:
                if key in value:
                    raise ValueError('Duplicate worker event field')
                value[key] = item_value
            return value
        envelope = json.loads(output, object_pairs_hook=unique)
        validate_envelope(envelope)
    except (ValueError, TypeError, RecursionError, UnicodeError, WorkerEventError):
        return None
    if envelope['main_thread_id'] != target_thread_id:
        return None
    return {'text': envelope['text'], 'source_thread_id': envelope['worker_thread_id'],
            'message_id': 'worker-' + envelope['event_id'],
            'message_source': 'cockdex_worker', 'worker_event_id': envelope['event_id'],
            'worker_event_kind': envelope['kind'], 'worker_registration_id': envelope['registration_id'],
            'worker_payload_hash': envelope_hash(envelope)}


def extract_agent_message(row):
    """Project an exact native agent message; agent paths are not chat UUIDs."""
    if not isinstance(row, dict) or row.get('type') != 'response_item':
        return None
    payload = row.get('payload')
    if not isinstance(payload, dict) or payload.get('type') != 'agent_message':
        return None
    author, recipient, content = (payload.get(key) for key in ('author', 'recipient', 'content'))
    if (not all(isinstance(value, str) and value and len(value) <= 400 and '\0' not in value for value in (author, recipient))
            or not isinstance(content, list) or not content
            or any(not isinstance(part, dict) or part.get('type') not in {'input_text', 'text', 'output_text'}
                   or not isinstance(part.get('text'), str) for part in content)):
        return None
    text = '\n'.join(part['text'] for part in content)
    identity = payload.get('id')
    if not isinstance(identity, str) or not identity or len(identity) > 256:
        identity = 'native-agent-' + hashlib.sha256(json.dumps([author, recipient, text, row.get('ordinal')], ensure_ascii=False).encode()).hexdigest()
    return {'text': text, 'message_id': identity, 'message_source': 'native_agent',
            'agent_author': author, 'agent_recipient': recipient,
            'native_text_sha256': hashlib.sha256(text.encode('utf-8')).hexdigest()}
