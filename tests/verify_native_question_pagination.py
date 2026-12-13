"""Native metadata paging verifies late original questions without sending live input."""
import copy
import json
from pathlib import Path
import sys
import unittest
from unittest.mock import patch
import uuid

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'app'))
from control import ControlError
from desktop_async import native_question_item_id, reply_envelope
from desktop_questions import desktop_question
from desktop_relay import Relay, RelayError

THREAD, TURN = str(uuid.uuid4()), 'original-turn'
ITEM = {'type': 'agentMessage', 'id': 'call_original', 'questions': [{'title': 'Original?', 'options': ['Yes', 'No']}], 'text': 'Original?'}
REQUEST = desktop_question(THREAD, TURN, {**ITEM, 'type': 'AgentMessage'})
QID = REQUEST['params']['questions'][0]['id']
RESPONSE = {'answers': {QID: {'answers': ['Yes']}}}
ORIGINAL = {'turnId': TURN, 'item': ITEM}


class NativeQuestionPagination(unittest.TestCase):
    def relay(self, pages):
        writes = []
        relay = None
        def write(raw):
            frame = json.loads(raw); writes.append(frame)
            method, params = frame['method'], frame['params']
            if method == 'thread/read':
                result = {'thread': {'id': THREAD, 'status': {'type': 'active'}}}
            elif method == 'thread/items/list':
                self.assertEqual(params['turnId'], TURN)
                self.assertEqual(params['threadId'], THREAD)
                self.assertEqual(params['limit'], 100)
                self.assertEqual(params['deferOutput'], {})
                result = pages(params)
            elif method == 'turn/steer':
                self.assertEqual(params['expectedTurnId'], TURN)
                result = {'turnId': TURN}
            else:
                self.fail(method)
            relay.observe({'id': frame['id'], 'result': result})
        relay = Relay(write)
        return relay, writes

    def respond(self, relay):
        return relay.respond_question({'epoch': relay.epoch, 'request': REQUEST, 'response': RESPONSE})

    def test_question_after_225_items_uses_three_unique_metadata_pages(self):
        filler = [{'turnId': TURN, 'item': {'type': 'commandExecution', 'id': str(i), 'status': 'completed',
                   'aggregatedOutput': None, 'outputDeferred': True}} for i in range(240)]
        all_rows = [*filler, ORIGINAL]
        def pages(params):
            index = int(params.get('cursor', 0))
            end = index + 100
            return {'data': all_rows[index:end], 'nextCursor': str(end) if end < len(all_rows) else None}
        relay, writes = self.relay(pages)
        self.assertTrue(self.respond(relay)['submitted'])
        reads = [row['params'] for row in writes if row['method'] == 'thread/items/list']
        self.assertEqual([row.get('cursor') for row in reads], [None, '100', '200'])
        self.assertEqual(sum(row['method'] == 'turn/steer' for row in writes), 1)

    def test_answer_on_newer_page_stops_before_original_or_mutation(self):
        envelope = reply_envelope(REQUEST, RESPONSE)
        calls = []
        def pages(params):
            cursor = params.get('cursor'); calls.append(cursor)
            if cursor is None:
                return {'data': [], 'nextCursor': 'next'}
            return {'data': [{'turnId': TURN, 'item': {'type': 'userMessage', 'content': [{'type': 'text', 'text': envelope}]}}],
                    'nextCursor': 'original-later'}
        relay, writes = self.relay(pages)
        with self.assertRaises(RelayError) as caught:
            self.respond(relay)
        self.assertEqual(caught.exception.status, 409)
        self.assertEqual(calls, [None, 'next'])
        self.assertFalse(relay.question_answers)
        self.assertFalse(any(row['method'].startswith('turn/') for row in writes))

    def test_cursor_loop_and_100_page_budget_are_incomplete_not_stale(self):
        for pages in (lambda params: {'data': [], 'nextCursor': 'loop'},
                      lambda params: {'data': [], 'nextCursor': str(int(params.get('cursor', 0)) + 1)}):
            relay, writes = self.relay(pages)
            with self.assertRaises(RelayError) as caught:
                self.respond(relay)
            self.assertEqual(caught.exception.status, 503)
            self.assertIn('verification incomplete', str(caught.exception))
            self.assertLessEqual(sum(row['method'] == 'thread/items/list' for row in writes), 100)
            self.assertFalse(relay.question_answers)
            self.assertFalse(any(row['method'].startswith('turn/') for row in writes))

    def test_page_timeout_and_elapsed_budget_remain_non_submitted(self):
        relay = Relay(lambda raw: None)
        def unavailable(method, params, timeout=2):
            if method == 'thread/read':
                return {'thread': {'id': THREAD, 'status': {'type': 'active'}}}
            raise RelayError('Native owner has not confirmed the operation', 504)
        relay.call_owner = unavailable
        with self.assertRaises(RelayError) as caught:
            self.respond(relay)
        self.assertEqual(caught.exception.status, 503)
        self.assertFalse(relay.question_answers)
        relay, writes = self.relay(lambda params: {'data': [ORIGINAL]})
        with patch('desktop_relay.time.monotonic', side_effect=[0, 0, 9]):
            with self.assertRaises(RelayError) as caught:
                self.respond(relay)
        self.assertEqual(caught.exception.status, 503)
        self.assertFalse(any(row['method'].startswith('turn/') for row in writes))

    def test_missing_native_question_metadata_cannot_fallback_to_text(self):
        native = copy.deepcopy(ORIGINAL); native['item'].pop('questions')
        relay, writes = self.relay(lambda params: {'data': [native]})
        with self.assertRaises(RelayError) as caught:
            self.respond(relay)
        self.assertEqual(caught.exception.status, 503)
        self.assertIn('metadata unavailable', str(caught.exception))
        self.assertFalse(any(row['method'].startswith('turn/') for row in writes))

    def test_exact_native_schema_identity_and_content_are_required(self):
        malformed = copy.deepcopy(REQUEST); malformed['params']['questions'][0]['id'] = 'borrowed-call'
        with self.assertRaises(ControlError):
            native_question_item_id(malformed)
        native = copy.deepcopy(ORIGINAL); native['item']['questions'][0]['title'] = 'Different'
        relay, writes = self.relay(lambda params: {'data': [native]})
        with self.assertRaises(RelayError) as caught:
            self.respond(relay)
        self.assertEqual(caught.exception.status, 409)
        self.assertFalse(any(row['method'].startswith('turn/') for row in writes))


if __name__ == '__main__':
    unittest.main(verbosity=2)
