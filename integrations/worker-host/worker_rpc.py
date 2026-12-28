"""Finite owner IPC adapter for the framework router, never arbitrary Codex RPC."""
import json
import uuid

MAX_RPC_BYTES = 900_000
METHODS = {'thread/read', 'turn/start', 'thread/queue/add'}


def parse_request(raw):
    if not isinstance(raw, bytes) or len(raw) > MAX_RPC_BYTES:
        raise ValueError('Worker RPC stdin exceeds 900000 bytes')
    def unique_pairs(pairs):
        result = {}
        for key, value in pairs:
            if key in result:
                raise ValueError('Duplicate worker RPC JSON key')
            result[key] = value
        return result
    def invalid_constant(_):
        raise ValueError('Non-finite worker RPC JSON value')
    try:
        value = json.loads(raw.decode('utf-8'), object_pairs_hook=unique_pairs, parse_constant=invalid_constant)
    except RecursionError:
        raise ValueError('Worker RPC JSON nesting is too deep') from None
    if not isinstance(value, dict):
        raise ValueError('Worker RPC object required')
    return value


def validated_request(host, request):
    if not isinstance(request, dict) or set(request) != {'method', 'params'}:
        raise ValueError('Worker RPC requires only method and params')
    if getattr(host, 'execution_route', None) != 'private':
        raise ValueError('Owner RPC is only available for a private managed worker')
    method, params = request['method'], request['params']
    if method not in METHODS or not isinstance(params, dict):
        raise ValueError('Worker RPC method is not allowed')
    if params.get('threadId') != host.thread_id:
        raise ValueError('Worker RPC target does not match its owner')
    if method == 'thread/read':
        if set(params) - {'threadId', 'includeTurns'} or not isinstance(params.get('includeTurns', False), bool):
            raise ValueError('Invalid worker thread/read')
        return method, {'threadId': host.thread_id, 'includeTurns': params.get('includeTurns', False)}
    if set(params) - {'threadId', 'input', 'clientUserMessageId', 'model', 'effort'}:
        raise ValueError('Worker RPC cannot override configuration, permissions, or approval policy')
    if params.get('model', host.model) != host.model or params.get('effort', host.effort) != host.effort:
        raise ValueError('Worker RPC must preserve the owner model and effort')
    identity = params.get('clientUserMessageId')
    if not isinstance(identity, str):
        raise ValueError('Worker RPC send requires a stable message UUID')
    uuid.UUID(identity)
    items = params.get('input')
    if not isinstance(items, list) or not items:
        raise ValueError('Worker RPC send requires nonempty text input')
    for item in items:
        if (not isinstance(item, dict) or set(item) - {'type', 'text', 'text_elements'}
                or item.get('type') != 'text' or not isinstance(item.get('text'), str)
                or not item['text'].strip() or item.get('text_elements', []) != []):
            raise ValueError('Worker RPC input supports plain text only')
    if len(json.dumps(request, ensure_ascii=False, allow_nan=False).encode('utf-8')) > MAX_RPC_BYTES:
        raise ValueError('Worker RPC request exceeds 900000 bytes')
    return method, {**params, 'model': host.model, 'effort': host.effort}


def safe_thread_read(result, expected_id):
    """Only reply matching metadata, sent user text and final assistant answers.

    Never forward tool arguments/output, approvals, reasoning, commentary or
    arbitrary unknown fields over the owner IPC. This is not sender validation;
    the framework router must match the native message ID to its sent operation.
    """
    if not isinstance(result, dict) or result.get('thread', {}).get('id') != expected_id:
        raise ValueError('Private worker read returned a different thread')
    source = result['thread']
    def status(value):
        if isinstance(value, str):
            return value[:64]
        if isinstance(value, dict) and isinstance(value.get('type'), str):
            return {'type': value['type'][:64]}
        return None
    safe = {'id': expected_id, 'status': status(source.get('status'))}
    turns = []
    for turn in source.get('turns', []):
        if not isinstance(turn, dict):
            continue
        row = {'status': status(turn.get('status'))}
        if isinstance(turn.get('id'), str):
            row['id'] = turn['id']
        items = []
        for item in turn.get('items', []):
            if not isinstance(item, dict):
                continue
            kind = item.get('type')
            if kind == 'agentMessage' and item.get('phase') == 'final_answer' and isinstance(item.get('text'), str):
                items.append({key: item[key] for key in ('id', 'type', 'phase', 'text') if isinstance(item.get(key), str)})
            elif kind == 'userMessage':
                kept = {key: item[key] for key in ('id', 'type', 'clientUserMessageId') if isinstance(item.get(key), str)}
                kept['content'] = [{'type': 'text', 'text': part['text']}
                                   for part in item.get('content', [])
                                   if isinstance(part, dict) and part.get('type') == 'text'
                                   and isinstance(part.get('text'), str)]
                items.append(kept)
        row['items'] = items
        turns.append(row)
    if 'turns' in source:
        safe['turns'] = turns
    return {'thread': safe}


def execute(host, request):
    try:
        method, params = validated_request(host, request)
    except (ValueError, TypeError, UnicodeError):
        return {'error': {'code': -32602, 'message': 'Invalid or unsupported private worker RPC', 'data': None}}
    try:
        result = host.connection.rpc(method, params)
        if method == 'thread/read':
            result = safe_thread_read(result, host.thread_id)
        reply = {'result': result}
        if len(json.dumps(reply, ensure_ascii=False, allow_nan=False).encode('utf-8')) > MAX_RPC_BYTES:
            return {'error': {'code': -32603, 'message': 'Private worker RPC response exceeds size limit; delivery is unconfirmed', 'data': None}}
        return reply
    except Exception as error:
        # Keep structured native refusals for the exact NotSubmitted fallback.
        # Missing ACK never proves a mutation failed and is never auto-retried.
        code = getattr(error, 'rpc_code', None)
        return {'error': {'code': code if isinstance(code, int) else -32000,
                          'message': str(error)[:1000] if code is not None else 'Private worker receipt is unconfirmed; inspect the same operation ID',
                          'data': getattr(error, 'rpc_data', None) if code is not None else None}}
