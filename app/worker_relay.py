"""Opt-in worker tool-output transport for an existing Desktop owner.

The authenticated gateway owns registration/credentials and the durable WAL.
This layer verifies its exact envelope and native target, never borrows a chat
caller context, sends human input, resumes threads or changes turn policies.
"""
import copy
import json
from pathlib import Path
import sys
import threading
import time
import uuid

from worker_events import MAX_ENVELOPE_BYTES, WorkerEventError, envelope_hash, tool_output_params, validate_envelope
from worker_provider_compat import assess, HOST_RESULT

MAX_HISTORY_PAGES = 4
MAX_HISTORY_ITEMS = 400
HISTORY_DEADLINE_SECONDS = 6.0


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError('Duplicate JSON keys are not native worker evidence')
        result[key] = value
    return result


def verify_worker_engine(engine, contract_path=None):
    """Use the existing model-free upgrade checker, including toolOutput schema."""
    from engine_compatibility import CompatibilityError, verify_bundled_upgrade
    path = Path(contract_path) if contract_path else Path(getattr(sys, '_MEIPASS', Path(__file__).parent)) / 'relay-protocol-contract.json'
    if path.stat().st_size > 4 * 1024 * 1024:
        raise CompatibilityError('Worker protocol contract exceeds its size limit')
    baseline = json.loads(path.read_text(encoding='utf-8'))
    document = baseline.get('documents', {}).get('v2/TurnStartParams.json', {})
    output = document.get('definitions', {}).get('TurnToolOutput', {})
    if ('toolOutput' not in document.get('properties', {})
            or not {'input', 'threadId'} <= set(document.get('required', []))
            or not {'name', 'output'} <= set(output.get('required', []))
            or not {'namespace', 'name', 'output'} <= set(output.get('properties', {}))):
        raise CompatibilityError('Worker events require a reviewed turn/start.toolOutput contract')
    worker_contract = Path(getattr(sys, '_MEIPASS', Path(__file__).parent)) / 'worker-relay-protocol-contract.json'
    evidence = verify_bundled_upgrade(engine, contract_path=path, extra_contract_path=worker_contract)
    if evidence.get('workerProtocolCompatible') is not True:
        raise CompatibilityError('Worker item paging protocol has not passed compatibility checks')
    return {**evidence, 'workerEventsProtocol': 1, 'workerToolOutput': True}


class WorkerRelay:
    def __init__(self, owner, error_type, *, provider_reader=None):
        self.provider_reader = provider_reader
        self.owner, self.error_type = owner, error_type
        self.lock = threading.RLock()
        self.operations = {}

    @staticmethod
    def capabilities():
        return {'worker_events': True, 'worker_events_protocol': 1, 'worker_tool_output': True}

    def error(self, message, status=409, *, no_dispatch=False, native_rejected=False):
        error = self.error_type(message, status)
        error.no_dispatch = no_dispatch
        error.native_rejected = native_rejected
        error.delivery_rejected = no_dispatch or native_rejected
        return error

    def identifier(self, value):
        try:
            if not isinstance(value, str) or str(uuid.UUID(value)) != value:
                raise ValueError()
        except (ValueError, TypeError, AttributeError):
            raise self.error('Canonical worker/target/event UUID required', 400, no_dispatch=True) from None
        return value

    def epoch(self, body):
        if not isinstance(body, dict) or body.get('epoch') != self.owner.epoch or not self.owner.alive:
            raise self.error('Worker event owner has changed', no_dispatch=True)

    def validate_target(self, body):
        self.epoch(body)
        target = self.identifier(body.get('main_thread_id'))
        try:
            result = self.owner.call_owner('thread/read', {'threadId': target, 'includeTurns': False})
            thread = result.get('thread', {})
            source, status = thread.get('source'), thread.get('status', {})
            if (thread.get('id') != target or status.get('type') not in {'idle', 'active'}
                    or thread.get('parentThreadId') or isinstance(source, dict) and 'subAgent' in source
                    or not isinstance(thread.get('originator'), str)
                    or not thread['originator'].casefold().startswith('codex desktop')):
                raise self.error('Worker target is not a loaded original Desktop main thread', no_dispatch=True)
            self.epoch(body)
            ready = {'epoch': body['epoch'], 'main_thread_id': target, 'ready': True, 'status': status['type']}
            provider = thread.get('modelProvider')
            if (isinstance(provider, str) and 0 < len(provider) <= 128
                    and provider.strip() == provider and '\0' not in provider):
                ready['model_provider_id'] = provider
                self.attach_provider_history(ready)
            self.epoch(body)
            return ready
        except self.error_type as error:
            error.no_dispatch = True
            error.delivery_rejected = True
            raise
        except Exception:
            raise self.error('Could not verify the worker target before dispatch', no_dispatch=True) from None

    def attach_provider_history(self, ready):
        # Only a trusted owner-side reader may supply evidence. Never consume
        # caller metadata, global defaults, credentials or a guessed endpoint.
        if self.provider_reader is None:
            return
        target, epoch, provider = (ready[k] for k in ('main_thread_id', 'epoch', 'model_provider_id'))
        try:
            proof = self.provider_reader(target, epoch, provider)
            if not isinstance(proof, dict) or any(proof.get(k) != ready[k] for k in
                    ('main_thread_id', 'epoch', 'model_provider_id')):
                return
            metadata = proof.get('provider_history')
            decision = assess(dict(ready, provider_history=metadata), target, epoch)
            if decision['reason'] == 'provider_history_preflight_unavailable':
                return
            # Never return the raw connection object or arbitrary capability data.
            clean = {'protocol': 1, 'provider_id': provider, 'route_kind': metadata['route_kind']}
            if clean['route_kind'] == 'other':
                clean['evidence'] = 'native_thread_effective_provider'
            elif decision['allowed']:
                clean.update(evidence='authenticated_provider_capability', capabilities={
                    'protocol': 1, 'account_rebuild': True, 'standalone_host_results': [HOST_RESULT]})
            else:
                clean['evidence'] = 'authenticated_provider_connection'
            ready['provider_history'] = clean
        except Exception:
            # Registration and read-only reconciliation can still use native
            # identity. New dispatch remains closed without fresh evidence.
            return

    def validate(self, body):
        self.epoch(body)
        fields = {'epoch', 'event_id', 'worker_thread_id', 'main_thread_id', 'payload_hash', 'envelope'}
        if set(body) != fields:
            raise self.error('Invalid worker event request fields', 400, no_dispatch=True)
        envelope = body['envelope']
        try:
            validate_envelope(envelope)
            digest = envelope_hash(envelope)
        except (WorkerEventError, ValueError, UnicodeError, TypeError, OverflowError):
            raise self.error('Invalid or oversized worker event envelope', 400, no_dispatch=True) from None
        if any(body[key] != envelope[key] for key in ('event_id', 'worker_thread_id', 'main_thread_id')):
            raise self.error('Worker/target/event envelope identity mismatch', 400, no_dispatch=True)
        if body['payload_hash'] != digest:
            raise self.error('Worker event payload hash mismatch', 400, no_dispatch=True)
        return envelope, digest

    def submit(self, body):
        envelope, digest = self.validate(body)
        event = envelope['event_id']
        with self.lock:
            prior = self.operations.get(event)
            if prior:
                if prior['digest'] != digest:
                    raise self.error('Event UUID already names another worker payload', no_dispatch=True)
                if 'result' in prior:
                    return copy.deepcopy(prior['result'])
                # Once a write might have happened this event is inspect-only.
                raise self.error_type('Worker event already attempted; inspect the original native history', 504)
            if len(self.operations) >= 4096:
                raise self.error('Worker event owner operation limit reached', no_dispatch=True)
            self.operations[event] = {'digest': digest}
        dispatched = False
        try:
            target = self.validate_target({'epoch': body['epoch'], 'main_thread_id': envelope['main_thread_id']})
            decision = assess(target, envelope['main_thread_id'], body['epoch'])
            if not decision['allowed']:
                raise self.error(decision['reason'], no_dispatch=True)
            params = tool_output_params(envelope)
            dispatched = True
            result = self.owner.call_owner('turn/start', params, timeout=6)
            turn = result.get('turn') if isinstance(result, dict) else None
            if (not isinstance(turn, dict) or not isinstance(turn.get('id'), str) or not turn['id']
                    or turn.get('status') not in {'inProgress', 'completed', 'interrupted', 'failed'}):
                raise self.error_type('Native worker event receipt did not match the turn/start protocol', 504)
            receipt = {'accepted': True, 'epoch': self.owner.epoch, 'event_id': event,
                       'worker_thread_id': envelope['worker_thread_id'], 'main_thread_id': envelope['main_thread_id'],
                       'turn_id': turn['id'], 'native_method': 'turn/start', 'transport': 'desktop-tool-output',
                       'target_status_before_dispatch': target['status']}
            with self.lock:
                self.operations[event]['result'] = receipt
            return receipt
        except self.error_type as error:
            if not dispatched or getattr(error, 'native_rejected', False) or getattr(error, 'no_dispatch', False):
                error.no_dispatch = not dispatched or getattr(error, 'no_dispatch', False)
                error.delivery_rejected = True
                with self.lock:
                    self.operations.pop(event, None)
                raise
            raise self.error_type('Worker event delivery uncertain; inspect native history before retrying', 504) from error
        except Exception:
            if not dispatched:
                with self.lock:
                    self.operations.pop(event, None)
                raise self.error('Worker event failed before native dispatch', no_dispatch=True) from None
            raise self.error_type('Worker event delivery uncertain; inspect native history before retrying', 504) from None

    def history(self, body):
        """Read bounded native item pages; absence never permits replay."""
        envelope, digest = self.validate(body)
        bound = {'epoch': self.owner.epoch, 'event_id': envelope['event_id'],
                 'worker_thread_id': envelope['worker_thread_id'], 'main_thread_id': envelope['main_thread_id'],
                 'payload_hash': digest}
        unknown = {**bound, 'found': False, 'uncertain': True, 'reason': 'not_found_in_bounded_history'}
        deadline = time.monotonic() + HISTORY_DEADLINE_SECONDS
        try:
            self.validate_target({'epoch': body['epoch'], 'main_thread_id': envelope['main_thread_id']})
            expected = tool_output_params(envelope)['toolOutput']['output']
            cursor, seen_cursors, visited = None, set(), 0
            for _ in range(MAX_HISTORY_PAGES):
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    return {**unknown, 'reason': 'history_budget_exhausted'}
                params = {'threadId': envelope['main_thread_id'], 'limit': 100, 'sortDirection': 'desc'}
                if cursor is not None:
                    params['cursor'] = cursor
                page = self.owner.call_owner('thread/items/list', params, timeout=min(2.0, remaining))
                rows = page.get('data') if isinstance(page, dict) else None
                if not isinstance(rows, list) or len(rows) > 100:
                    return {**unknown, 'reason': 'history_unavailable'}
                for entry in rows:
                    visited += 1
                    if visited > MAX_HISTORY_ITEMS:
                        return {**unknown, 'reason': 'history_budget_exhausted'}
                    # This public method returns ThreadItemEntry, not raw items.
                    # Never recurse through agent text, quoted JSON or MCP results.
                    if (not isinstance(entry, dict) or 'type' in entry
                            or not isinstance(entry.get('turnId'), str) or not entry['turnId']
                            or not isinstance(entry.get('item'), dict)):
                        continue
                    item = entry['item']
                    if (item.get('type') != 'functionCallOutput' or item.get('namespace') != 'cockdex'
                            or item.get('name') != 'worker_event' or not isinstance(item.get('id'), str)
                            or not item['id'] or not isinstance(item.get('output'), str)):
                        continue
                    try:
                        if len(item['output'].encode('utf-8')) > MAX_ENVELOPE_BYTES:
                            continue
                        actual = validate_envelope(json.loads(item['output'], object_pairs_hook=unique_object))
                        if envelope_hash(actual) != digest or tool_output_params(actual)['toolOutput']['output'] != expected:
                            continue
                    except (WorkerEventError, ValueError, UnicodeError, TypeError, OverflowError, RecursionError):
                        continue
                    native_item = {key: item[key] for key in ('id', 'type', 'namespace', 'name', 'output')}
                    return {**bound, 'found': True, 'uncertain': False, 'turn_id': entry['turnId'], 'native_item': native_item}
                next_cursor = page.get('nextCursor')
                if next_cursor is None:
                    return unknown
                if (not isinstance(next_cursor, str) or not next_cursor or len(next_cursor) > 8192
                        or next_cursor in seen_cursors):
                    return {**unknown, 'reason': 'history_cursor_unavailable'}
                seen_cursors.add(next_cursor)
                cursor = next_cursor
            return {**unknown, 'reason': 'history_budget_exhausted'}
        except Exception:
            # A read rejection or truncated page says nothing about prior delivery.
            return {**unknown, 'reason': 'history_unavailable'}
