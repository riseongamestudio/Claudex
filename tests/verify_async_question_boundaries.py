"""Native async-question compatibility regressions; no live chat or transport.

The installed 26.1209.2770 protocol's AsyncUserInputQuestion has title:string
and options:Array<string>|null, with no maxItems/maxLength constraints. These
fixtures intentionally fail while Cockdex imposes smaller per-field limits.
They preserve the separate, real 256 KiB Relay HTTP request boundary.
"""
import copy
import hashlib
import io
import json
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch
import uuid

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'app'))
from control import ControlError
from desktop_async import QUESTION_RELAY_BYTES, legacy_question_compatible, question_json, reply_envelope, validate_native_question
from desktop_questions import TRANSPORT, desktop_question, question_replies
from desktop_relay import Relay, RelayAdapter, RelayError, RelayHandler


THREAD = str(uuid.UUID('66de2707-389d-4073-bfd8-9791c7d1ed66'))
TURN = 'async-boundary-turn'


def item(questions=None, item_id='call_async_boundaries'):
    return {'type': 'AgentMessage', 'id': item_id, 'questions': questions or [
        {'title': 'Choose one', 'options': ['First', 'Second']}]}


def expected_request(value):
    """Independent, lossless projection of a known-valid native fixture."""
    questions = [
        {'id': json.dumps(['request_user_input_async', value['id'], index], separators=(',', ':')),
         'question': question['title'],
         'options': [{'label': label} for label in question.get('options') or []]}
        for index, question in enumerate(value['questions'])
    ]
    identity = json.dumps([THREAD, TURN, questions], ensure_ascii=False, separators=(',', ':'))
    return {'key': TRANSPORT + '-' + hashlib.sha256(identity.encode()).hexdigest(),
            'thread_id': THREAD, 'turn_id': TURN, 'state': 'pending',
            'transport': TRANSPORT, 'method': 'item/tool/requestUserInput',
            'params': {'questions': questions}}


def native_entries(value):
    return [{'turnId': TURN, 'item': {**copy.deepcopy(value), 'type': 'agentMessage'}}]


class QuestionProjection(unittest.TestCase):
    def assert_lossless(self, value):
        self.assertEqual(desktop_question(THREAD, TURN, value), expected_request(value))

    def test_baseline_preserves_unicode_and_whitespace(self):
        self.assert_lossless(item([{'title': '  Câu hỏi gốc?\n第二行 ',
                                    'options': [' Có ', 'Không', 'Có']}]))

    def test_nullable_and_absent_options(self):
        self.assert_lossless(item([{'title': 'Free text', 'options': None},
                                  {'title': 'Another free text'}]))

    def test_nine_questions_have_no_native_max_items(self):
        self.assert_lossless(item([{'title': f'Question {i}', 'options': ['Yes', 'No']}
                                   for i in range(9)]))

    def test_sixty_five_questions_are_not_silently_discarded(self):
        self.assert_lossless(item([{'title': f'Question {i}'} for i in range(65)]))

    def test_title_above_1500_is_preserved(self):
        self.assert_lossless(item([{'title': 'Q' * 1501}]))

    def test_unicode_title_above_1500_is_preserved(self):
        self.assert_lossless(item([{'title': '問' * 1501}]))

    def test_thirteen_choices_are_preserved(self):
        self.assert_lossless(item([{'title': 'Choose', 'options': [f'Choice {i}' for i in range(13)]}]))

    def test_long_choice_label_is_preserved(self):
        self.assert_lossless(item([{'title': 'Choose', 'options': ['Option ' + 'x' * 501, 'Other']}]))

    def test_duplicate_labels_keep_original_positions(self):
        self.assert_lossless(item([{'title': 'Choose', 'options': ['Same', 'Other', 'Same']}]))

    def test_empty_and_whitespace_native_strings_are_preserved(self):
        self.assert_lossless(item([{'title': '', 'options': ['', '  ', '\t\n']},
                                  {'title': ' \t\n', 'options': []}], item_id=' '))

    def test_nul_and_non_utf8_native_strings_are_rejected(self):
        invalid = [item([{'title': 'Q\0'}]), item([{'title': 'Q', 'options': ['A\0']}]),
                   item(item_id='call_\0'), item(item_id='\ud800'), item([{'title': '\ud800'}])]
        for value in invalid:
            with self.subTest(value=value):
                self.assertIsNone(desktop_question(THREAD, TURN, value))

    def test_oversize_question_stays_visible_without_ingestion_exception(self):
        self.assert_lossless(item([{'title': 'Q' * (QUESTION_RELAY_BYTES + 1)}]))

    def test_native_item_id_is_opaque(self):
        self.assert_lossless(item(item_id='native-message-v2'))

    def test_native_item_id_above_160_is_not_shortened(self):
        self.assert_lossless(item(item_id='call_' + 'x' * 161))

    def test_invalid_structural_shapes_are_rejected(self):
        invalid = [item([{'title': 1}]), item([{'title': 'Question', 'options': 'Yes'}]),
                   item([{'title': 'Question', 'options': [False]}]),
                   {**item(), 'questions': 'Question'}, {**item(), 'id': None}]
        for value in invalid:
            with self.subTest(value=value):
                self.assertIsNone(desktop_question(THREAD, TURN, value))


class FrozenVerifierAndReply(unittest.TestCase):
    def test_backend_only_fix_cannot_skip_frozen_verifier(self):
        value = item([{'title': f'Question {i}'} for i in range(9)])
        validate_native_question(expected_request(value), native_entries(value))

    def test_long_selected_choice_roundtrips_without_truncation(self):
        label = 'Native choice ' + 'x' * 16001
        request = expected_request(item([{'title': 'Choose the exact native option', 'options': [label]}]))
        question = request['params']['questions'][0]
        response = {'answers': {question['id']: {'answers': [label]}}}
        envelope = reply_envelope(request, response)
        self.assertEqual(question_replies(envelope, include_identity=True), [
            {'questionItemId': question['id'], 'question': question['question'], 'answer': label}])

    def test_empty_and_whitespace_answers_roundtrip_exactly(self):
        for answer in ('', '   ', '\t\n', ' First \n'):
            request = expected_request(item([{'title': '', 'options': [answer]}]))
            question = request['params']['questions'][0]
            with self.subTest(answer=answer):
                envelope = reply_envelope(request, {'answers': {question['id']: {'answers': [answer]}}})
                self.assertEqual(question_replies(envelope)[0]['answer'], answer)
                validate_native_question(request, native_entries(item([{'title': '', 'options': [answer]}])))

    def test_invalid_answer_strings_reject_before_envelope(self):
        request = expected_request(item())
        qid = request['params']['questions'][0]['id']
        for answer in (False, 'A\0', '\ud800'):
            with self.subTest(answer=answer), self.assertRaises(ControlError) as caught:
                reply_envelope(request, {'answers': {qid: {'answers': [answer]}}})
            self.assertEqual(caught.exception.status, 400)

    def test_oversize_verification_reports_size_instead_of_stale_question(self):
        request = expected_request(item([{'title': 'Q' * QUESTION_RELAY_BYTES}]))
        with self.assertRaises(ControlError) as caught:
            validate_native_question(request, [])
        self.assertEqual(caught.exception.status, 413)

    def test_exact_turn_and_original_question_still_required(self):
        value = item()
        request = expected_request(value)
        for entries in ([], [{**native_entries(value)[0], 'turnId': 'different-turn'}],
                        native_entries(item([{'title': 'Changed question', 'options': ['First', 'Second']}]))):
            with self.subTest(entries=entries), self.assertRaises(ControlError):
                validate_native_question(request, entries)

    def test_already_answered_still_rejected(self):
        value = item()
        request = expected_request(value)
        qid = request['params']['questions'][0]['id']
        envelope = reply_envelope(request, {'answers': {qid: {'answers': ['First']}}})
        entries = native_entries(value) + [{'turnId': 'next-turn', 'item': {
            'type': 'userMessage', 'content': [{'type': 'text', 'text': envelope}]}}]
        with self.assertRaises(ControlError):
            validate_native_question(request, entries)


class AggregateHttpBoundary(unittest.TestCase):
    """Exercise the real handler without starting a server or a native owner."""
    LIMIT = 256 * 1024

    def handle(self, raw):
        handler = object.__new__(RelayHandler)
        replies, dispatches = [], []
        handler.path = '/v1/question/respond'
        handler.headers = {'Content-Type': 'application/json', 'Content-Length': str(len(raw))}
        handler.rfile = io.BytesIO(raw)
        handler._authorize = lambda: None
        handler._reply = lambda status, body: replies.append((status, body))
        def respond(body):
            dispatches.append(body)
            return {'submitted': True}
        handler.server = SimpleNamespace(relay=SimpleNamespace(respond_question=respond))
        handler.do_POST()
        return replies, dispatches, handler.rfile.tell()

    def test_exact_aggregate_limit_is_accepted(self):
        replies, dispatches, consumed = self.handle(b'{}' + b' ' * (self.LIMIT - 2))
        self.assertEqual(replies, [(200, {'submitted': True})])
        self.assertEqual(dispatches, [{}])
        self.assertEqual(consumed, self.LIMIT)

    def test_aggregate_overflow_rejected_before_read_or_dispatch(self):
        replies, dispatches, consumed = self.handle(b'{}' + b' ' * (self.LIMIT - 1))
        self.assertEqual(replies[0][0], 413)
        self.assertEqual(dispatches, [])
        self.assertEqual(consumed, 0)

    def test_utf8_bytes_not_character_count_define_resource_limit(self):
        raw = json.dumps({'title': '🙂' * (self.LIMIT // 4)}, ensure_ascii=False).encode('utf-8')
        self.assertLess(len(raw.decode('utf-8')), self.LIMIT)
        self.assertGreater(len(raw), self.LIMIT)
        replies, dispatches, consumed = self.handle(raw)
        self.assertEqual(replies[0][0], 413)
        self.assertEqual(dispatches, [])
        self.assertEqual(consumed, 0)


class AggregateQuestionDispatch(unittest.TestCase):
    def body(self, size):
        request = expected_request(item())
        qid = request['params']['questions'][0]['id']
        body = {'epoch': 'boundary-epoch', 'request': request,
                'response': {'answers': {qid: {'answers': ['First']}}},
                'context': {'unicode': '問🙂', 'padding': ''}}
        minimum = len(question_json(body))
        self.assertGreaterEqual(size, minimum)
        body['context']['padding'] = 'x' * (size - minimum)
        self.assertEqual(len(json.dumps(body, ensure_ascii=False, separators=(',', ':')).encode('utf-8')), size)
        return body

    def test_native_owner_accepts_exact_full_body_boundary(self):
        body = self.body(QUESTION_RELAY_BYTES)
        writes = []
        relay = None
        def write(raw):
            frame = json.loads(raw)
            writes.append(frame)
            if frame['method'] == 'thread/read':
                result = {'thread': {'id': THREAD, 'status': {'type': 'idle'}}}
            elif frame['method'] == 'thread/items/list':
                result = {'data': native_entries(item())}
            elif frame['method'] == 'turn/start':
                result = {'turn': {'id': 'confirmed-boundary-turn'}}
            else:
                raise AssertionError(frame['method'])
            relay.observe({'id': frame['id'], 'result': result})
        relay = Relay(write, epoch=body['epoch'])
        self.assertTrue(relay.respond_question(body)['submitted'])
        self.assertEqual([frame['method'] for frame in writes], ['thread/read', 'thread/items/list', 'turn/start'])
        self.assertEqual(question_replies(writes[-1]['params']['input'][0]['text'])[0]['answer'], 'First')

    def test_native_oversize_rejects_before_any_owner_rpc_or_reservation(self):
        body = self.body(QUESTION_RELAY_BYTES + 1)
        writes = []
        relay = Relay(writes.append, epoch=body['epoch'])
        with self.assertRaises(RelayError) as caught:
            relay.respond_question(body)
        self.assertEqual(caught.exception.status, 413)
        self.assertEqual(writes, [])
        self.assertFalse(relay.question_answers)

    def test_native_roundtrip_preserves_long_batch_and_exact_selected_value(self):
        answer = ' \n' + 'x' * 16001 + '\t '
        value = item([{'title': 'Q' * 1501 + str(i),
                       'options': ['', 'Same', 'Same'] + [f'Option {j}' for j in range(13)] + [answer]}
                      for i in range(9)], item_id='opaque-native-' + 'x' * 180)
        request = desktop_question(THREAD, TURN, value)
        self.assertEqual(request, expected_request(value))
        qid = request['params']['questions'][-1]['id']
        body = {'epoch': 'long-batch-epoch', 'request': request,
                'response': {'answers': {qid: {'answers': [answer]}}}}
        writes = []
        relay = None
        def write(raw):
            frame = json.loads(raw)
            writes.append(frame)
            if frame['method'] == 'thread/read':
                result = {'thread': {'id': THREAD, 'status': {'type': 'active'}}}
            elif frame['method'] == 'thread/items/list':
                result = {'data': native_entries(value)}
            elif frame['method'] == 'turn/steer':
                result = {'turnId': TURN}
            else:
                raise AssertionError(frame['method'])
            relay.observe({'id': frame['id'], 'result': result})
        relay = Relay(write, epoch=body['epoch'])
        self.assertTrue(relay.respond_question(body)['submitted'])
        self.assertEqual(writes[-1]['params']['expectedTurnId'], TURN)
        self.assertEqual(question_replies(writes[-1]['params']['input'][0]['text'], include_identity=True), [
            {'questionItemId': qid, 'question': value['questions'][-1]['title'], 'answer': answer}])

    def test_adapter_exact_serialized_body_and_context_before_http_write(self):
        for size, expected_writes in ((QUESTION_RELAY_BYTES, 1), (QUESTION_RELAY_BYTES + 1, 0)):
            body = self.body(size)
            writes = []
            class Connection:
                def __init__(self, *args, **kwargs):
                    pass
                def request(self, method, path, raw, headers):
                    writes.append((method, path, raw))
                def getresponse(self):
                    return SimpleNamespace(status=200, read=lambda maximum: json.dumps({
                        'epoch': body['epoch'], 'submitted': True}).encode('utf-8'))
                def close(self):
                    pass
            with self.subTest(size=size), tempfile.TemporaryDirectory(prefix='cockdex-question-boundary-') as folder:
                registry = Path(folder) / 'active.json'
                registry.write_text(json.dumps({'schemaVersion': 1, 'url': 'http://127.0.0.1:12345',
                                                 'token': 'a' * 64, 'epoch': body['epoch']}), encoding='utf-8')
                adapter = RelayAdapter(registry)
                with patch('desktop_relay.http.client.HTTPConnection', Connection):
                    if expected_writes:
                        self.assertTrue(adapter._call('/v1/question/respond', body)['submitted'])
                    else:
                        with self.assertRaises(RelayError) as caught:
                            adapter._call('/v1/question/respond', body)
                        self.assertEqual(caught.exception.status, 413)
                self.assertEqual(len(writes), expected_writes)
                if writes:
                    self.assertEqual(writes[0][0:2], ('POST', '/v1/question/respond'))
                    self.assertEqual(writes[0][2], question_json(body))
                    self.assertEqual(len(writes[0][2]), QUESTION_RELAY_BYTES)


class LegacyAsyncCapability(unittest.TestCase):
    def response(self, request, answer='First'):
        return {'answers': {request['params']['questions'][0]['id']: {'answers': [answer]}}}

    def adapter(self, features):
        adapter = object.__new__(RelayAdapter)
        adapter.features = lambda: copy.deepcopy(features)
        writes = []
        def call(path, body):
            writes.append((path, copy.deepcopy(body)))
            return {'submitted': True}
        adapter._call = call
        return adapter, writes

    def test_old_helper_ordinary_and_free_text_requests_still_send(self):
        for value in (item(), item([{'title': 'Enter text', 'options': None}])):
            request = expected_request(value)
            response = self.response(request, ' First \n')
            adapter, writes = self.adapter({'epoch': 'old', 'async_questions': True})
            self.assertTrue(legacy_question_compatible(request, response))
            self.assertTrue(adapter.respond_question(request, response)['submitted'])
            self.assertEqual(writes, [('/v1/question/respond', {
                'epoch': 'old', 'request': request, 'response': response})])

    def test_old_helper_new_shapes_do_not_dispatch_question_http(self):
        fixtures = [item([{'title': f'Q{i}'} for i in range(9)]),
                    item([{'title': 'Q' * 1501}]),
                    item([{'title': 'Q', 'options': [str(i) for i in range(13)]}]),
                    item([{'title': 'Q', 'options': ['x' * 501]}]),
                    item([{'title': 'Q', 'options': ['Same', 'Same']}]),
                    item([{'title': ''}]), item([{'title': 'Q', 'options': ['']}]),
                    item(item_id='opaque-id'), item(item_id='call_' + 'x' * 156)]
        cases = [(expected_request(value), 'First') for value in fixtures]
        cases += [(expected_request(item()), answer) for answer in ('x' * 16001, '', ' \t\n')]
        for request, answer in cases:
            with self.subTest(question=request['params']['questions'][0], answer_length=len(answer)):
                response = self.response(request, answer)
                adapter, writes = self.adapter({'epoch': 'old', 'async_questions': True})
                self.assertFalse(legacy_question_compatible(request, response))
                with self.assertRaises(RelayError) as caught:
                    adapter.respond_question(request, response)
                self.assertEqual(caught.exception.status, 409)
                self.assertIn('cần nạp bản Relay mới', str(caught.exception))
                self.assertEqual(writes, [])

    def test_old_helper_requires_exact_structured_legacy_question_identity(self):
        for qid in ('not-json', '["wrong-tool","call_x",0]',
                    '["request_user_input_async","call_x",true]',
                    '["request_user_input_async","call_x",8]',
                    '["request_user_input_async", "call_x", 0]'):
            request = expected_request(item())
            request['params']['questions'][0]['id'] = qid
            response = self.response(request)
            adapter, writes = self.adapter({'epoch': 'old', 'async_questions': True})
            with self.subTest(qid=qid), self.assertRaises(RelayError) as caught:
                adapter.respond_question(request, response)
            self.assertEqual(caught.exception.status, 409)
            self.assertEqual(writes, [])

    def test_new_helper_marker_roundtrips_boundary_batch_through_adapter(self):
        answer = ' \n' + 'x' * 16001 + '\t '
        value = item([{'title': 'Q' * 1501 + str(i), 'options': ['', 'Same', 'Same', answer]}
                      for i in range(9)], item_id='opaque-v2')
        request = expected_request(value)
        response = self.response(request, answer)
        relay = None
        native_writes, http_writes = [], []
        def write(raw):
            frame = json.loads(raw)
            native_writes.append(frame)
            if frame['method'] == 'thread/read':
                result = {'thread': {'id': THREAD, 'status': {'type': 'active'}}}
            elif frame['method'] == 'thread/items/list':
                result = {'data': native_entries(value)}
            elif frame['method'] == 'turn/steer':
                result = {'turnId': TURN}
            else:
                raise AssertionError(frame['method'])
            relay.observe({'id': frame['id'], 'result': result})
        relay = Relay(write, epoch='new')
        adapter = object.__new__(RelayAdapter)
        adapter.features = relay.snapshot
        def call(path, body):
            http_writes.append((path, question_json(body)))
            return relay.respond_question(json.loads(http_writes[-1][1]))
        adapter._call = call
        self.assertTrue(adapter.respond_question(request, response)['submitted'])
        self.assertEqual(len(http_writes), 1)
        self.assertEqual(question_replies(native_writes[-1]['params']['input'][0]['text'])[0]['answer'], answer)

    def test_marker_is_exposed_by_pending_and_actual_status_handler(self):
        relay = Relay(lambda raw: None)
        self.assertIs(relay.snapshot()['supports_lossless_async_questions'], True)
        handler = object.__new__(RelayHandler)
        handler.path = '/v1/status'
        handler.server = SimpleNamespace(relay=relay)
        handler._authorize = lambda: None
        replies = []
        handler._reply = lambda status, value: replies.append((status, value))
        handler.do_GET()
        self.assertEqual(replies[0][0], 200)
        self.assertIs(replies[0][1]['supports_lossless_async_questions'], True)

if __name__ == '__main__':
    unittest.main(verbosity=2)
