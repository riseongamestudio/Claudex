"""Terminal worker status, supervisor events, and bounded continuation recovery.

A socket error is never evidence that input failed. Only an actual failed
turn/completed can authorize a new continuation; the old input is never replayed.
This module never changes approvals, sandbox grants, model, effort or accounts.
"""
import argparse
from datetime import datetime
from email.utils import parsedate_to_datetime
import json
import math
import os
from pathlib import Path
import re
import subprocess
import threading
import time
import uuid

MAX_EVENTS = 64
CONTINUATION = ('Continue the same already-authorized task from its last confirmed progress. '
                'The previous turn ended unexpectedly. Inspect git status and current '
                'state before acting; do not replay earlier input or repeat completed side effects. '
                'Respect any stop, pause, cancellation, approval or changed user instruction.')


def atomic(file, value):
    temporary = file.with_name(file.name + '.' + uuid.uuid4().hex + '.tmp')
    try:
        with temporary.open('x', encoding='utf-8') as out:
            json.dump(value, out, ensure_ascii=False, allow_nan=False)
            out.flush()
            os.fsync(out.fileno())
        temporary.replace(file)
    finally:
        temporary.unlink(missing_ok=True)


def finite_number(value):
    if isinstance(value, bool):
        return None
    if isinstance(value, str) and re.fullmatch(r'\d+(?:\.\d+)?', value):
        value = float(value)
    try:
        return float(value) if isinstance(value, (int, float)) and math.isfinite(value) and value >= 0 else None
    except OverflowError:
        return None


def waiting_until(error, now):
    """Honor explicit server timing; never guess a quota reset from prose."""
    if not isinstance(error, dict):
        return None
    times = []
    containers = [error]
    for key in ('details', 'additionalDetails', 'additional_details'):
        if isinstance(error.get(key), dict):
            containers.append(error[key])
    for fields in containers:
        for key in ('retryAfterSeconds', 'retry_after_seconds', 'retryAfter', 'retry_after'):
            value = finite_number(fields.get(key))
            if value is not None:
                times.append(now + value)
        for key in ('retryAfterMs', 'retry_after_ms'):
            value = finite_number(fields.get(key))
            if value is not None:
                times.append(now + value / 1000)
        for key in ('reset_at', 'resetAt', 'resets_at', 'resetsAt'):
            raw = fields.get(key)
            value = finite_number(raw)
            if value is not None:
                times.append(value / 1000 if value > 100_000_000_000 else value)
            elif isinstance(raw, str):
                try:
                    date = datetime.fromisoformat(raw.replace('Z', '+00:00'))
                    if date.tzinfo is not None:
                        times.append(date.timestamp())
                except ValueError:
                    pass
        headers = fields.get('headers')
        if isinstance(headers, dict):
            raw = next((value for key, value in headers.items() if str(key).lower() == 'retry-after'), None)
            value = finite_number(raw)
            if value is not None:
                times.append(now + value)
            elif isinstance(raw, str):
                try:
                    date = parsedate_to_datetime(raw)
                    if date.tzinfo is not None:
                        times.append(date.timestamp())
                except (ValueError, TypeError, OverflowError):
                    pass
    return max(now, *times) if times else None


def failure_policy(error, now):
    if not isinstance(error, dict):
        return {'kind': 'unknown', 'retry_at': None, 'native_retry': False, 'error_code': None}
    code = error.get('codexErrorInfo', error.get('codex_error_info', error.get('code', '')))
    details = {}
    if isinstance(code, dict) and len(code) == 1:
        code, details = next(iter(code.items()))
        details = details if isinstance(details, dict) else {}
    code = re.sub('[^a-z0-9]', '', code.lower()) if isinstance(code, str) else ''
    status = details.get('httpStatusCode', error.get('httpStatusCode', error.get('http_status_code')))
    # Some Codex versions report a clean EOF before response.completed as
    # Other. Only classify the exact terminal diagnostic, never text from a
    # tool, a generic timeout or an error with a conflicting status/code.
    message = error.get('message')
    if (code in ('', 'other') and status is None and isinstance(message, str)
            and message.strip().lower() in (
                'stream disconnected before completion: stream closed before response.completed',
                'stream closed before response.completed')):
        code = 'streamdisconnected'
    elif (code in ('', 'other') and status is None and isinstance(message, str)
          and message.strip().lower() == 'stream disconnected before completion: upstream completed without a visible answer or tool call'):
        code = 'emptyresponse'
    if ((isinstance(status, int) and 400 <= status < 500 and status not in (408, 429))
            or code in ('unauthorized', 'authenticationerror', 'deactivatedworkspace',
                        'contextwindowexceeded', 'cyberpolicy', 'badrequest', 'invalidrequest')):
        kind = 'permanent'
    elif code in ('usagelimit', 'usagelimitreached', 'usagelimitexceeded'):
        kind = 'quota'
    elif code in ('ratelimit', 'ratelimitexceeded', 'ratelimitreached') or status == 429:
        kind = 'rate_limit'
    elif code in ('emptyresponse', 'ownerprocesslost', 'httpconnectionfailed', 'connectionfailed', 'networkerror', 'streamdisconnected',
                  'streamdisconnection', 'responsestreamdisconnected', 'streamconnectionfailed',
                  'responsetoomanyfailedattempts', 'serveroverloaded', 'internalservererror') or status in (408, 500, 502, 503, 504):
        kind = 'network'
    else:
        kind = 'unknown'
    timing = dict(error)
    if details:
        timing['details'] = {**details, **(timing.get('details') if isinstance(timing.get('details'), dict) else {})}
    safe_codes = {'emptyresponse': 'empty_response', 'ownerprocesslost': 'owner_process_lost', 'serveroverloaded': 'server_overloaded', 'httpconnectionfailed': 'http_connection_failed',
                  'networkerror': 'network_error', 'streamdisconnected': 'stream_disconnected',
                  'responsestreamdisconnected': 'response_stream_disconnected',
                  'internalservererror': 'internal_server_error', 'usagelimitexceeded': 'usage_limit_exceeded',
                  'ratelimitexceeded': 'rate_limit_exceeded', 'contextwindowexceeded': 'context_window_exceeded',
                  'unauthorized': 'unauthorized', 'authenticationerror': 'authentication_error'}
    safe_code = f'http_{status}' if type(status) is int and status in (401, 403, 408, 429, 500, 502, 503, 504) else safe_codes.get(code)
    return {'kind': kind, 'retry_at': waiting_until(timing, now), 'error_code': safe_code,
            'native_retry': error.get('willRetry') is True or error.get('will_retry') is True}


class FrameworkContinuation:
    """New service input through the same verified framework route as all events."""
    def __init__(self, script=None, node='node', environment=None):
        here = Path(__file__).resolve().parent
        candidates = [here.parent / 'scripts/worker-event.mjs',
                      here.parent / 'bridge-claude-codex/scripts/worker-event.mjs']
        self.script = Path(script).resolve() if script else next((p for p in candidates if p.is_file()), None)
        self.node, self.environment = node, environment

    def __call__(self, thread_id, operation_id):
        if self.script is None or not self.script.is_file():
            return {'accepted': False, 'uncertain': False, 'reason': 'framework_route_missing'}
        from worker_guard import clean_environment
        try:
            result = subprocess.run([self.node, str(self.script), '--thread-id', thread_id, '--operation-id', operation_id],
                                    input=CONTINUATION, capture_output=True, text=True, encoding='utf-8',
                                    timeout=55, env=clean_environment(self.environment),
                                    **({'creationflags': 0x08000000} if os.name == 'nt' else {}))
            if len(result.stdout) > 32768:
                raise ValueError('Unbounded receipt')
            receipt = json.loads(result.stdout)
            outcome = receipt.get('outcome', {})
            if receipt.get('thread_id') != thread_id or receipt.get('message_id') != operation_id:
                raise ValueError('Receipt mismatch')
            if result.returncode == 0 and receipt.get('ok') is True and outcome.get('delivered') is True:
                return {'accepted': True, 'uncertain': False, 'reason': 'submitted'}
            return {'accepted': False, 'uncertain': outcome.get('delivered') is not False,
                    'reason': 'framework_refused' if outcome.get('delivered') is False else 'delivery_unconfirmed'}
        except (OSError, ValueError, subprocess.SubprocessError):
            return {'accepted': False, 'uncertain': True, 'reason': 'delivery_unconfirmed'}


class WorkerLifecycle:
    def __init__(self, state, thread_id, *, dispatch=None, ready=lambda: True, on_terminal=None,
                 now=time.time, timer_factory=threading.Timer, max_retries=12, max_wait_seconds=86400):
        uuid.UUID(thread_id)
        if isinstance(max_retries, bool) or not isinstance(max_retries, int) or not 0 <= max_retries <= 12:
            raise ValueError('Retry limit must be between zero and twelve')
        if finite_number(max_wait_seconds) is None or max_wait_seconds > 7 * 86400:
            raise ValueError('Invalid retry wait bound')
        self.path = Path(state) / 'worker-status.json'
        self.path.parent.mkdir(parents=True, exist_ok=True)
        self.thread_id, self.dispatch, self.ready, self.on_terminal = thread_id, dispatch, ready, on_terminal
        self.now, self.timer_factory, self.max_retries, self.max_wait = now, timer_factory, max_retries, max_wait_seconds
        self.guard, self.timer, self.closed = threading.RLock(), None, False
        self.error_hint = None
        self.data = {'v': 1, 'thread_id': thread_id, 'state': 'idle', 'hold': None, 'sequence': 0,
                     'current_turn': None, 'last_terminal': None, 'events': [],
                     'retry': {'state': 'none', 'attempts': 0, 'chain_started_at': None}}
        if self.path.exists():
            if self.path.is_symlink() or self.path.stat().st_size > 256 * 1024:
                raise RuntimeError('Invalid lifecycle status file')
            saved = json.loads(self.path.read_text('utf-8'))
            if saved.get('v') != 1 or saved.get('thread_id') != thread_id:
                raise RuntimeError('Lifecycle belongs to another worker')
            self.data = saved
            # A restart never proves that no other client continued the thread.
            retry = self.data['retry']
            if retry['state'] in ('waiting', 'dispatching', 'submitted'):
                retry['state'] = 'uncertain' if retry['state'] == 'dispatching' else 'blocked'
                retry['reason'] = 'host_restarted_verify_owner_and_turn'
        self.data['host_closed'] = False
        saved_superseded = self.data.get('superseded_continuations', [])
        self.superseded = set(value for value in saved_superseded if isinstance(value, str))
        self._save()

    def _save(self):
        self.data['superseded_continuations'] = sorted(self.superseded)[-64:]
        atomic(self.path, self.data)

    def snapshot(self):
        with self.guard:
            return json.loads(json.dumps(self.data))

    def events(self, after=0):
        if isinstance(after, bool) or not isinstance(after, int) or after < 0:
            raise ValueError('Event cursor must be a nonnegative integer')
        data = self.snapshot()
        return {'thread_id': self.thread_id, 'sequence': data['sequence'],
                'earliest_sequence': data['events'][0]['sequence'] if data['events'] else data['sequence'] + 1,
                'events': [event for event in data['events'] if event['sequence'] > after]}

    def _cancel_timer(self):
        if self.timer is not None:
            self.timer.cancel()
            self.timer = None

    def control(self, command):
        if command not in ('pause', 'resume', 'stop', 'cancel'):
            raise ValueError('Unknown lifecycle control')
        with self.guard:
            self._cancel_timer()
            self.data['hold'] = None if command == 'resume' else command
            if self.data['retry']['state'] in ('waiting', 'dispatching'):
                self.data['retry'].update(state='blocked', reason='explicit_' + command)
            # Resume clears the hold, but never resurrects a previously stopped
            # retry. A new genuine terminal failure can start another decision.
            self._save()
        return self.snapshot()

    def _schedule(self):
        self._cancel_timer()
        delay = max(0.001, self.data['retry']['due_at'] - self.now())
        self.timer = self.timer_factory(delay, self.retry_due)
        self.timer.daemon = True
        self.timer.start()

    def before_input(self, operation_id):
        """A new user/Lead input wins before its native write, not after ACK.

        Only the currently dispatching framework continuation may keep the
        retry chain. A superseded continuation that arrives late is refused.
        No prompt content is inspected or retained to decide this.
        """
        with self.guard:
            retry = self.data['retry']
            if operation_id in self.superseded:
                return False
            if operation_id == retry.get('operation_id'):
                return not self.closed and not self.data['hold'] and retry['state'] == 'dispatching'
            self._cancel_timer()
            old = retry.get('operation_id')
            if old:
                self.superseded.add(old)
            self.data['retry'] = {'state': 'none', 'attempts': 0, 'chain_started_at': None,
                                  'reason': 'external_input_superseded_retry'}
            self._save()
            return True

    def observe(self, event, *, pending_requests=False):
        method, params = event.get('method'), event.get('params', {})
        summary = None
        schedule = False
        with self.guard:
            if self.closed:
                return None
            if method == '_disconnected':
                self._cancel_timer()
                self.data['state'] = 'disconnected'
                if self.data['retry']['state'] in ('waiting', 'dispatching'):
                    self.data['retry'].update(state='uncertain', reason='connection_lost_without_terminal_proof')
                self._save()
                return None
            if params.get('threadId') != self.thread_id:
                return None
            turn = params.get('turn', {})
            current = self.data['current_turn']
            if method == 'turn/started':
                turn_id = turn.get('id')
                if not isinstance(turn_id, str) or not turn_id or len(turn_id) > 256:
                    return None
                if any(item['turn_id'] == turn_id for item in self.data['events']):
                    return None  # stale start after an already confirmed terminal
                self._cancel_timer()
                if self.data['retry']['state'] == 'waiting':
                    if self.data['retry'].get('operation_id'):
                        self.superseded.add(self.data['retry']['operation_id'])
                    self.data['retry'] = {'state': 'none', 'attempts': 0, 'chain_started_at': None}
                self.data['current_turn'] = {'id': turn_id, 'final_answer_available': False}
                self.data['state'] = 'active'
                self.error_hint = None
            elif method == 'item/completed' and current:
                if self.data['state'] != 'active' or any(item['turn_id'] == current['id'] for item in self.data['events']):
                    return None  # late final/tool item cannot rewrite a terminal receipt
                item = params.get('item', {})
                if (item.get('type') == 'agentMessage' and item.get('phase') == 'final_answer'
                        and (params.get('turnId') in (None, current['id']))):
                    current['final_answer_available'] = True
            elif method == 'error' and current and params.get('turnId') == current['id']:
                self.error_hint = failure_policy(params.get('error'), self.now())
                self.error_hint['native_retry'] |= params.get('willRetry') is True
            elif method == 'turn/completed':
                turn_id, status = turn.get('id'), turn.get('status')
                if not isinstance(turn_id, str) or not current or turn_id != current['id']:
                    return None
                if any(item['turn_id'] == turn_id for item in self.data['events']):
                    return None
                if status not in ('completed', 'failed', 'interrupted', 'cancelled', 'canceled', 'aborted', 'stopped', 'paused', 'blocked'):
                    return None  # an incomplete event is not a terminal receipt
                self._cancel_timer()
                self.data['state'] = status
                policy = failure_policy(turn.get('error'), self.now()) if turn.get('error') else self.error_hint
                policy = policy or {'kind': 'unknown', 'retry_at': None, 'native_retry': False}
                retry = self.data['retry']
                retry.update(state='none', reason='terminal_' + status)
                if status in ('interrupted', 'cancelled', 'canceled', 'aborted', 'stopped', 'paused'):
                    self.data['hold'] = status
                elif status == 'completed':
                    retry.update(attempts=0, chain_started_at=None)
                elif status == 'failed':
                    if self.data['hold'] or pending_requests:
                        retry.update(state='blocked', reason='explicit_hold_or_pending_approval')
                    elif policy['native_retry']:
                        retry.update(state='blocked', reason='native_retry_pending')
                    elif policy['kind'] not in ('network', 'quota', 'rate_limit'):
                        retry.update(state='blocked', reason='nontransient_or_unclassified')
                    elif retry['attempts'] >= self.max_retries:
                        retry.update(state='exhausted', reason='retry_limit_reached')
                    elif self.dispatch is None:
                        retry.update(state='blocked', reason='framework_dispatch_unconfigured')
                    elif policy['kind'] == 'quota' and policy['retry_at'] is None:
                        retry.update(state='blocked', reason='quota_reset_not_provided')
                    else:
                        first = retry.get('chain_started_at') or self.now()
                        due = max(self.now() + min(30 * 2 ** retry['attempts'], 600), policy['retry_at'] or 0)
                        if due - first > self.max_wait:
                            retry.update(state='blocked', reason='server_wait_exceeds_retry_bound')
                        else:
                            operation = str(uuid.uuid5(uuid.NAMESPACE_URL, f'claudex-continuation:{self.thread_id}:{turn_id}'))
                            retry.update(state='waiting', reason=policy['kind'], failed_turn_id=turn_id,
                                         due_at=due, chain_started_at=first, operation_id=operation)
                self.data['sequence'] += 1
                summary = {'id': str(uuid.uuid5(uuid.NAMESPACE_URL, f'claudex-terminal:{self.thread_id}:{turn_id}')),
                           'sequence': self.data['sequence'], 'thread_id': self.thread_id, 'turn_id': turn_id,
                           'status': status, 'ended_at': self.now(), 'error_kind': policy['kind'] if status == 'failed' else None,
                           'error_code': policy.get('error_code') if status == 'failed' else None,
                           'final_answer_available': status == 'completed' and current['final_answer_available'],
                           'retry_state': retry['state'], 'supervisor_notification': 'available'}
                self.data['last_terminal'] = summary
                self.data['events'] = [*self.data['events'], summary][-MAX_EVENTS:]
                if retry['state'] == 'waiting':
                    schedule = True
            else:
                return None
            self._save()
            if schedule:
                self._schedule()
        if summary is not None and self.on_terminal is not None:
            # The supervisor callback receives only terminal metadata, with a
            # stable ID. It must use its ordinary framework route and never
            # convert a notification into authority to start a new task.
            try:
                receipt = self.on_terminal(dict(summary))
                delivery = ('submitted' if isinstance(receipt, dict) and receipt.get('accepted') is True else
                            'callback_completed' if receipt is None else 'unconfirmed')
            except Exception:
                delivery = 'unconfirmed'  # never blindly replay after a lost ACK
            with self.guard:
                summary['supervisor_notification'] = delivery
                self._save()
        return dict(summary) if summary is not None else None

    def recover_crash(self, turn_id):
        # Called only after both the immutable rollout and the resumed native
        # session confirm the same interrupted turn. Never resubmit old input.
        with self.guard:
            if (self.data['state'] != 'active' or self.data['hold'] or
                    (self.data['current_turn'] or {}).get('id') != turn_id or
                    self.data['retry']['state'] != 'none'):
                raise RuntimeError('Crash continuation is no longer safe')
        return self.observe({'method': 'turn/completed', 'params': {
            'threadId': self.thread_id, 'turn': {'id': turn_id, 'status': 'failed',
            'error': {'codexErrorInfo': 'ownerProcessLost'}}}})

    def retry_due(self):
        with self.guard:
            retry = self.data['retry']
            if (self.closed or self.data['hold'] or retry['state'] != 'waiting'
                    or self.data['state'] != 'failed' or self.now() < retry['due_at']):
                return None
            if not self.ready():
                retry.update(state='blocked', reason='owner_not_idle_or_pending_request')
                self._save()
                return None
            # Persist BEFORE a possible write. No restart, timeout or repeated
            # timer invocation may replay a dispatching/uncertain operation.
            retry.update(state='dispatching', attempts=retry['attempts'] + 1)
            operation = retry['operation_id']
            self._save()
        try:
            # Yielding from ready()/a callback must not let a superseded timer
            # initiate a new framework dispatch.
            with self.guard:
                if (self.closed or self.data['hold'] or self.data['retry'].get('operation_id') != operation
                        or self.data['retry']['state'] != 'dispatching'):
                    return None
            answer = self.dispatch(self.thread_id, operation)
        except Exception:
            answer = {'accepted': False, 'uncertain': True, 'reason': 'delivery_unconfirmed'}
        with self.guard:
            retry = self.data['retry']
            # A synchronous event or explicit stop may have superseded this
            # dispatch. Record no second action and never clear that hold.
            if retry.get('operation_id') == operation and retry['state'] == 'dispatching':
                reason = answer.get('reason')
                safe_reason = reason if reason in ('framework_route_missing', 'framework_refused', 'delivery_unconfirmed') else 'continuation_not_confirmed'
                retry.update(state='submitted' if answer.get('accepted') is True else
                             'uncertain' if answer.get('uncertain') is not False else 'blocked',
                             reason='continuation_submitted' if answer.get('accepted') is True else safe_reason)
                self._save()
            return dict(retry)

    def close(self):
        with self.guard:
            if self.closed:
                return
            self._cancel_timer()
            self.closed = True
            self.data['host_closed'] = True
            if self.data['retry']['state'] in ('waiting', 'dispatching'):
                self.data['retry'].update(state='blocked', reason='host_closed')
            self._save()


def read_status(state):
    file = Path(state) / 'worker-status.json'
    if file.is_symlink() or not file.is_file() or file.stat().st_size > 256 * 1024:
        raise RuntimeError('Lifecycle status is unavailable')
    value = json.loads(file.read_text('utf-8'))
    if value.get('v') != 1:
        raise RuntimeError('Unsupported lifecycle status')
    return value


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('command', choices=['status', 'events'])
    parser.add_argument('--state', required=True)
    parser.add_argument('--after-sequence', type=int, default=0)
    args = parser.parse_args()
    status = read_status(args.state)
    if args.command == 'events':
        if args.after_sequence < 0:
            parser.error('after-sequence must be nonnegative')
        status = {'thread_id': status['thread_id'], 'sequence': status['sequence'],
                  'earliest_sequence': status['events'][0]['sequence'] if status['events'] else status['sequence'] + 1,
                  'events': [event for event in status['events'] if event['sequence'] > args.after_sequence]}
    print(json.dumps(status, ensure_ascii=False))


if __name__ == '__main__':
    main()
