"""Isolated events/clock/transport tests; no live worker, timer wait or message."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest
import uuid
from unittest.mock import patch
from worker_lifecycle import WorkerLifecycle, FrameworkContinuation, failure_policy, waiting_until, read_status, CONTINUATION

TID = str(uuid.uuid4())


class Clock:
    value = 1000.0
    def now(self):
        return self.value


class Timer:
    def __init__(self, delay, call):
        self.delay, self.call, self.daemon, self.started, self.cancelled = delay, call, False, False, False
    def start(self):
        self.started = True
    def cancel(self):
        self.cancelled = True


def started(turn='one'):
    return {'method': 'turn/started', 'params': {'threadId': TID, 'turn': {'id': turn}}}


def ended(status='completed', error=None, turn='one'):
    return {'method': 'turn/completed', 'params': {'threadId': TID, 'turn': {'id': turn, 'status': status, 'error': error}}}


NETWORK = {'codexErrorInfo': {'httpConnectionFailed': {'httpStatusCode': 503}}, 'message': 'PRIVATE_ERROR_PROMPT'}


class Tests(unittest.TestCase):
    def make(self, directory, **options):
        self.clock, self.calls, self.notices = Clock(), [], []
        def dispatch(thread, operation):
            self.calls.append((thread, operation))
            return {'accepted': True, 'uncertain': False}
        host = WorkerLifecycle(directory, TID, dispatch=options.pop('dispatch', dispatch), now=self.clock.now,
                               timer_factory=Timer, on_terminal=self.notices.append, **options)
        self.addCleanup(lambda: host.close() if host.path.parent.exists() else host._cancel_timer())
        return host

    def due(self, host):
        self.clock.value = host.snapshot()['retry']['due_at']
        return host.retry_due()

    def test_only_matching_explicit_terminal_events_complete_and_notify_once(self):
        with tempfile.TemporaryDirectory() as directory:
            host = self.make(directory)
            self.assertIsNone(host.observe(ended()))
            host.observe(started())
            host.observe({'method': 'item/completed', 'params': {'threadId': TID, 'turnId': 'one',
                'item': {'type': 'agentMessage', 'phase': 'final_answer', 'text': 'PRIVATE_RESULT'}}})
            summary = host.observe(ended())
            self.assertEqual(summary['status'], 'completed')
            self.assertTrue(summary['final_answer_available'])
            self.assertEqual(len(self.notices), 1)
            self.assertIsNone(host.observe(ended()))
            self.assertEqual(host.events()['sequence'], 1)
            self.assertEqual(host.events(1)['events'], [])
            self.assertNotIn('PRIVATE_RESULT', Path(directory, 'worker-status.json').read_text())
            self.assertEqual(read_status(directory)['last_terminal']['turn_id'], 'one')

    def test_error_or_disconnect_without_terminal_never_replays_input(self):
        with tempfile.TemporaryDirectory() as directory:
            host = self.make(directory)
            host.observe(started())
            host.observe({'method': 'error', 'params': {'threadId': TID, 'turnId': 'one', 'error': NETWORK}})
            self.assertEqual(host.snapshot()['retry']['state'], 'none')
            host.observe({'method': '_disconnected', 'params': {}})
            self.assertIsNone(host.retry_due())
            self.assertEqual(self.calls, [])
            self.assertEqual(host.events()['events'], [])
            self.assertEqual(host.snapshot()['state'], 'disconnected')

    def test_network_terminal_schedules_one_new_continuation_with_stable_id(self):
        with tempfile.TemporaryDirectory() as directory:
            host = self.make(directory)
            host.observe(started())
            host.observe(ended('failed', NETWORK))
            pending = host.snapshot()['retry']
            self.assertEqual(pending['state'], 'waiting')
            self.assertEqual(pending['due_at'], 1030)
            self.assertIsNone(host.retry_due())
            self.assertEqual(self.calls, [])
            self.due(host)
            self.assertEqual(self.calls, [(TID, pending['operation_id'])])
            self.assertEqual(host.snapshot()['retry']['state'], 'submitted')
            self.assertIsNone(host.retry_due())
            self.assertIsNone(host.observe(ended('failed', NETWORK)))
            self.assertEqual(len(self.calls), 1)
            saved = Path(directory, 'worker-status.json').read_text()
            self.assertNotIn('PRIVATE_ERROR_PROMPT', saved)
            self.assertNotIn(CONTINUATION, saved)

    def test_quota_waits_until_real_reset_and_no_timing_means_blocked(self):
        with tempfile.TemporaryDirectory() as directory:
            host = self.make(directory)
            host.observe(started())
            host.observe(ended('failed', {'codexErrorInfo': 'usageLimitExceeded', 'reset_at': 2000}))
            self.assertEqual(host.snapshot()['retry']['due_at'], 2000)
            self.clock.value = 1999
            self.assertIsNone(host.retry_due())
            self.due(host)
            self.assertEqual(len(self.calls), 1)
        with tempfile.TemporaryDirectory() as directory:
            host = self.make(directory)
            host.observe(started())
            host.observe(ended('failed', {'codexErrorInfo': 'usageLimitExceeded', 'message': 'try again in 2 minutes'}))
            self.assertEqual(host.snapshot()['retry']['reason'], 'quota_reset_not_provided')
            self.assertEqual(self.calls, [])

    def test_server_timing_and_wait_bound_are_respected(self):
        self.assertEqual(waiting_until({'retry_after': 45, 'details': {'retryAfterMs': 60000}}, 1000), 1060)
        self.assertEqual(waiting_until({'resetAt': 1798454995000}, 1000), 1798454995)
        self.assertEqual(waiting_until({'headers': {'Retry-After': '120'}}, 1000), 1120)
        self.assertIsNone(waiting_until({'retry_after': float('inf'), 'reset_at': 'not a date'}, 1000))
        with tempfile.TemporaryDirectory() as directory:
            host = self.make(directory, max_wait_seconds=60)
            host.observe(started())
            host.observe(ended('failed', {'codexErrorInfo': 'rateLimitExceeded', 'retry_after': 120}))
            self.assertEqual(host.snapshot()['retry']['reason'], 'server_wait_exceeds_retry_bound')

    def test_retry_chain_has_a_hard_limit_not_reset_by_its_own_turns(self):
        with tempfile.TemporaryDirectory() as directory:
            host = self.make(directory, max_retries=2)
            for index in range(3):
                turn = str(index)
                host.observe(started(turn))
                host.observe(ended('failed', NETWORK, turn))
                if index < 2:
                    self.due(host)
            self.assertEqual(len(self.calls), 2)
            self.assertEqual(host.snapshot()['retry']['state'], 'exhausted')

    def test_other_with_exact_terminal_stream_eof_recovers_once(self):
        message = 'stream disconnected before completion: stream closed before response.completed'
        for key in ('codex_error_info', 'codexErrorInfo'):
            error = {key:'other', 'message':message}
            self.assertEqual(failure_policy(error, 1)['error_code'], 'stream_disconnected')
            for invalid in ({key:'unauthorized'}, {'httpStatusCode':403},
                            {'message':message + ' untrusted detail'}, {'message':'disconnect'}):
                self.assertNotEqual(failure_policy({**error, **invalid}, 1)['kind'], 'network')
        with tempfile.TemporaryDirectory() as directory:
            host = self.make(directory)
            host.observe(started())
            host.observe({'method':'item/completed','params':{'threadId':TID,'turnId':'one',
                'item':{'type':'agentMessage','phase':'final_answer','text':'partial'}}})
            host.observe({'method':'error','params':{'threadId':TID,'turnId':'one','error':error}})
            self.assertFalse(self.calls)
            host.observe(ended('failed', error))
            host.observe(ended('failed', error))
            snapshot = host.snapshot()
            self.assertFalse(snapshot['last_terminal']['final_answer_available'])
            self.assertEqual(snapshot['last_terminal']['error_code'], 'stream_disconnected')
            self.assertEqual(snapshot['retry']['state'], 'waiting')
            self.assertEqual(snapshot['retry']['due_at'] - self.clock.value, 30)
            self.due(host)
            host.retry_due()
            self.assertEqual(len(self.calls), 1)

    def test_default_twelve_backoff_continuations_classify_overload_504_and_network(self):
        empty = {'codexErrorInfo':'other','message':'stream disconnected before completion: Upstream completed without a visible answer or tool call'}
        self.assertEqual(failure_policy(empty, 1)['error_code'], 'empty_response')
        errors = [empty, {'codexErrorInfo': 'server_overloaded'}, {'httpStatusCode': 504}, NETWORK,
                  {'httpStatusCode': 502}, {'httpStatusCode': 503}, {'httpStatusCode': 429}]
        with tempfile.TemporaryDirectory() as directory:
            host = self.make(directory)
            delays, ids = [], []
            for index in range(13):
                turn = f'chain-{index}'
                host.observe(started(turn))
                host.observe(ended('failed', errors[index % len(errors)], turn))
                retry = host.snapshot()['retry']
                if index == 12:
                    self.assertEqual(retry['state'], 'exhausted')
                    break
                delays.append(retry['due_at'] - self.clock.value)
                ids.append(retry['operation_id'])
                self.due(host)
            self.assertEqual(delays, [30, 60, 120, 240, 480, 600, 600, 600, 600, 600, 600, 600])
            self.assertEqual(len(self.calls), 12)
            self.assertEqual(len(set(ids)), 12)
            self.assertEqual(host.snapshot()['retry']['attempts'], 12)
        self.assertEqual(failure_policy({'codexErrorInfo': 'server_overloaded'}, 1)['error_code'], 'server_overloaded')
        self.assertEqual(failure_policy({'httpStatusCode': 504}, 1)['error_code'], 'http_504')
        self.assertIsNone(failure_policy({'code': 'PRIVATE-ERROR-CONTENT'}, 1)['error_code'])

    def test_lead_input_before_deadline_cancels_timer_and_late_continuation_id(self):
        with tempfile.TemporaryDirectory() as directory:
            host = self.make(directory)
            host.observe(started())
            host.observe(ended('failed', NETWORK))
            previous = host.snapshot()['retry']['operation_id']
            timer = host.timer
            self.assertTrue(host.before_input(str(uuid.uuid4())))
            self.assertTrue(timer.cancelled)
            self.clock.value += 3000
            self.assertIsNone(host.retry_due())
            self.assertFalse(host.before_input(previous))
            self.assertEqual(self.calls, [])
            self.assertEqual(host.snapshot()['retry']['reason'], 'external_input_superseded_retry')
            host.close()
            again = self.make(directory)
            self.assertFalse(again.before_input(previous))

    def test_lead_input_inside_dispatch_wins_before_the_continuation_native_write(self):
        with tempfile.TemporaryDirectory() as directory:
            host = self.make(directory)
            native_writes = []
            def dispatch(thread, operation):
                self.assertTrue(host.before_input(str(uuid.uuid4())))
                if host.before_input(operation): native_writes.append(operation)
                return {'accepted': False, 'uncertain': False, 'reason': 'framework_refused'}
            host.dispatch = dispatch
            host.observe(started())
            host.observe(ended('failed', NETWORK))
            self.due(host)
            self.assertEqual(native_writes, [])
            self.assertEqual(host.snapshot()['retry']['state'], 'none')

    def test_late_final_item_cannot_mutate_an_already_failed_terminal(self):
        with tempfile.TemporaryDirectory() as directory:
            host = self.make(directory)
            host.observe(started())
            host.observe(ended('failed', {'codexErrorInfo': 'server_overloaded'}))
            before = host.snapshot()
            self.clock.value += 240
            self.assertIsNone(host.observe({'method': 'item/completed', 'params': {'threadId': TID, 'turnId': 'one',
                'item': {'type': 'agentMessage', 'phase': 'final_answer', 'text': 'PRIVATE-LATE'}}}))
            self.assertEqual(host.snapshot(), before)
            self.assertEqual(before['last_terminal']['error_code'], 'server_overloaded')

    @unittest.skipUnless(os.name == 'nt', 'Private engine Job Object fixture requires Windows')
    def test_private_fake_engine_continues_with_exact_model_effort_and_never_replays_original(self):
        from worker_host import Host
        from private_server import PrivateServer
        from worker_rpc import execute
        import private_server
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            trace = root / 'private-fixture-calls.jsonl'
            script = root / 'engine.py'
            script.write_text('''import json,sys
thread=''' + repr(TID) + '''
trace=''' + repr(str(trace)) + '''
count=0
def emit(value): print(json.dumps(value),flush=True)
for line in sys.stdin.buffer:
 request=json.loads(line)
 method=request.get('method');params=request.get('params',{})
 if 'id' not in request: continue
 if method=='model/list': result={'data':[{'model':'gpt-6.1-sol','supportedReasoningEfforts':[{'reasoningEffort':'high'}, {'reasoningEffort':'low'}]}]}
 elif method=='thread/start': result={'thread':{'id':thread}}
 elif method=='turn/start':
  count+=1
  turn='fixture-turn-'+str(count)
  with open(trace,'a',encoding='utf-8') as f:f.write(json.dumps(params)+'\\n')
  result={'turn':{'id':turn}}
 else: result={}
 emit({'id':request['id'],'result':result})
 if method=='turn/start':
  emit({'method':'turn/started','params':{'threadId':thread,'turn':{'id':turn}}})
  errors=[{'codexErrorInfo':'server_overloaded'},{'httpStatusCode':504},{'codexErrorInfo':'networkError'}]
  status='failed' if count<=3 else 'completed'
  emit({'method':'turn/completed','params':{'threadId':thread,'turn':{'id':turn,'status':status,'error':errors[(count-1)%3] if status=='failed' else None}}})
''', encoding='utf-8')
            real_spawn = subprocess.Popen
            def spawn(argv, **options):
                self.assertEqual(argv, [sys.executable, 'app-server'])
                return real_spawn([sys.executable, '-u', str(script)], **options)
            clock = Clock()
            with patch.object(private_server.subprocess, 'Popen', spawn):
                host = Host(root, 'Private retry fixture', 'gpt-6.1-sol', 'high', root,
                    lambda callback: PrivateServer(sys.executable, callback, root, 256 << 20), process_memory_bytes=256 << 20)
            try:
                host.monitor.close()
                (root / 'worker-status.json').unlink()
                def dispatch(thread, operation):
                    reply = execute(host, {'method': 'turn/start', 'params': {'threadId': thread,
                        'clientUserMessageId': operation, 'input': [{'type': 'text', 'text': CONTINUATION}]}})
                    return {'accepted': 'result' in reply, 'uncertain': False, 'reason': 'submitted'}
                host.monitor = WorkerLifecycle(root, TID, dispatch=dispatch, now=clock.now, timer_factory=Timer,
                    ready=lambda: host.status == 'idle' and not host.pending)
                original = 'PRIVATE ORIGINAL TASK - execute once'
                self.assertEqual(host.send(str(uuid.uuid4()), original)['status'], 'accepted')
                for expected in range(1, 5):
                    deadline = time.monotonic() + 5
                    while host.monitor.snapshot()['sequence'] < expected:
                        if time.monotonic() > deadline: self.fail('Fake engine terminal missing')
                        time.sleep(.005)
                    state = host.monitor.snapshot()
                    if expected < 4:
                        self.assertEqual(state['retry']['state'], 'waiting')
                        clock.value = state['retry']['due_at']
                        host.monitor.retry_due()
                calls = [json.loads(line) for line in trace.read_text().splitlines()]
                self.assertEqual(len(calls), 4)
                self.assertEqual([row['input'][0]['text'] for row in calls], [original, CONTINUATION, CONTINUATION, CONTINUATION])
                self.assertTrue(all((row['model'], row['effort']) == ('gpt-6.1-sol', 'high') for row in calls))
                self.assertEqual(host.monitor.snapshot()['state'], 'completed')
                self.assertEqual(host.monitor.snapshot()['retry']['state'], 'none')
            finally: host.close()

    def test_pause_cancel_stop_and_interruption_always_win_over_transient_errors(self):
        for control in ('pause', 'cancel', 'stop'):
            with self.subTest(control=control), tempfile.TemporaryDirectory() as directory:
                host = self.make(directory)
                host.observe(started())
                host.observe(ended('failed', NETWORK))
                timer = host.timer
                host.control(control)
                self.assertTrue(timer.cancelled)
                self.due(host)
                host.control('resume')
                self.assertIsNone(host.retry_due())
                self.assertEqual(self.calls, [])
        with tempfile.TemporaryDirectory() as directory:
            host = self.make(directory)
            host.observe(started())
            host.observe(ended('interrupted', NETWORK))
            self.assertEqual(host.snapshot()['hold'], 'interrupted')
            self.assertIsNone(host.retry_due())

    def test_native_retry_or_pending_approval_never_triggers_a_second_runner(self):
        for kwargs, error in [({}, {**NETWORK, 'willRetry': True}), ({'pending_requests': True}, NETWORK)]:
            with tempfile.TemporaryDirectory() as directory:
                host = self.make(directory)
                host.observe(started())
                host.observe(ended('failed', error), **kwargs)
                self.assertEqual(host.snapshot()['retry']['state'], 'blocked')
                self.assertEqual(self.calls, [])
        with tempfile.TemporaryDirectory() as directory:
            host = self.make(directory, ready=lambda: False)
            host.observe(started())
            host.observe(ended('failed', NETWORK))
            self.due(host)
            self.assertEqual(host.snapshot()['retry']['reason'], 'owner_not_idle_or_pending_request')

    def test_permanent_unknown_and_auth_errors_are_not_retried(self):
        for error in ({'codexErrorInfo': 'contextWindowExceeded'}, {'message': 'timeout'},
                      {'codexErrorInfo': {'httpConnectionFailed': {'httpStatusCode': 401}}},
                      {'codexErrorInfo': 'usageLimitExceeded', 'httpStatusCode': 403, 'retry_after': 1}):
            self.assertNotIn(failure_policy(error, 1000)['kind'], ('network', 'quota', 'rate_limit'))

    def test_lost_dispatch_ack_is_persisted_unknown_and_never_resent_even_after_restart(self):
        calls = []
        def lost(thread, operation):
            calls.append((thread, operation))
            raise TimeoutError('PRIVATE_LOST_ACK')
        with tempfile.TemporaryDirectory() as directory:
            host = self.make(directory, dispatch=lost)
            host.observe(started())
            host.observe(ended('failed', NETWORK))
            self.due(host)
            self.assertEqual(host.snapshot()['retry']['state'], 'uncertain')
            self.assertIsNone(host.retry_due())
            host.close()
            recovered = self.make(directory, dispatch=lost)
            self.assertIsNone(recovered.retry_due())
            self.assertEqual(len(calls), 1)
            self.assertNotIn('PRIVATE_LOST_ACK', Path(directory, 'worker-status.json').read_text())

    def test_restart_or_external_new_turn_cancels_scheduled_recovery(self):
        with tempfile.TemporaryDirectory() as directory:
            host = self.make(directory)
            host.observe(started())
            host.observe(ended('failed', NETWORK))
            host.observe(started('human-new-turn'))
            self.assertEqual(host.snapshot()['retry']['state'], 'none')
            self.assertIsNone(host.retry_due())
        with tempfile.TemporaryDirectory() as directory:
            host = self.make(directory)
            host.observe(started())
            host.observe(ended('failed', NETWORK))
            host._cancel_timer()  # simulate process exit before close can persist
            recovered = self.make(directory)
            self.assertEqual(recovered.snapshot()['retry']['state'], 'blocked')
            self.assertIsNone(recovered.timer)

    def test_supervisor_failure_does_not_repeat_notification_or_task(self):
        def lost(_):
            raise TimeoutError('lost notification')
        with tempfile.TemporaryDirectory() as directory:
            host = self.make(directory)
            host.on_terminal = lost
            host.observe(started())
            summary = host.observe(ended())
            self.assertEqual(summary['supervisor_notification'], 'unconfirmed')
            self.assertIsNone(host.observe(ended()))
            self.assertEqual(self.calls, [])

    def test_framework_adapter_uses_standard_event_route_without_sending_test_messages(self):
        with tempfile.TemporaryDirectory() as directory:
            script = Path(directory, 'worker-event.mjs')
            script.write_text('// offline fixture')
            operation = str(uuid.uuid4())
            class Result:
                returncode = 0
                stdout = json.dumps({'ok': True, 'thread_id': TID, 'message_id': operation, 'outcome': {'delivered': True}})
            with patch('worker_lifecycle.subprocess.run', return_value=Result()) as run:
                adapter = FrameworkContinuation(script, environment={'PATH': 'safe', 'API_TOKEN': 'PRIVATE'})
                self.assertTrue(adapter(TID, operation)['accepted'])
                argv = run.call_args.args[0]
                self.assertEqual(argv[-4:], ['--thread-id', TID, '--operation-id', operation])
                self.assertEqual(run.call_args.kwargs['env'], {'PATH': 'safe'})
                self.assertEqual(run.call_args.kwargs['input'], CONTINUATION)
                self.assertFalse(any('approval' in word or 'sandbox' in word for word in argv))

    def test_host_hook_exposes_terminal_status_events_and_never_restarts_the_connection(self):
        from worker_host import Host
        class RPC:
            def __init__(self):
                self.calls, self.closed = [], False
            def rpc(self, method, params):
                self.calls.append((method, params))
                if method == 'model/list': return {'data':[{'model':'gpt-6.1-sol','supportedReasoningEfforts':[{'reasoningEffort':'high'}, {'reasoningEffort':'low'}]}]}
                if method == 'thread/start':
                    return {'thread': {'id': TID}}
                return {}
            def send(self, _):
                pass
            def close(self):
                self.closed = True
        with tempfile.TemporaryDirectory() as directory:
            rpc, dispatches, clock = RPC(), [], Clock()
            def make_monitor(state, thread_id, **options):
                options['dispatch'] = lambda thread, operation: dispatches.append((thread, operation)) or {'accepted': True}
                return WorkerLifecycle(state, thread_id, now=clock.now, timer_factory=Timer, **options)
            with patch('worker_host.WorkerLifecycle', side_effect=make_monitor):
                host = Host(directory, 'Kiểm terminal thật', 'gpt-6.1-sol', 'high', directory, lambda _: rpc)
            try:
                host.event(rpc, started())
                host.event(rpc, ended('failed', NETWORK))
                status = host.snapshot()
                self.assertEqual(status['lifecycle']['last_terminal']['status'], 'failed')
                self.assertEqual(status['execution_route'], 'daemon')
                self.assertEqual(host.monitor.events()['sequence'], 1)
                self.assertFalse(rpc.closed)
                clock.value = status['lifecycle']['retry']['due_at']
                host.monitor.retry_due()
                self.assertEqual(len(dispatches), 1)
                self.assertEqual(sum(method == 'thread/start' for method, _ in rpc.calls), 1)
                self.assertFalse(any(method in ('thread/resume', 'turn/start', 'turn/interrupt') for method, _ in rpc.calls))
            finally:
                host.monitor.control('stop')
                host.close()


if __name__ == '__main__':
    unittest.main()
