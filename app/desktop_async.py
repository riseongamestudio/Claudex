"""Exact native async-question envelopes, never delegated chat messages."""
import json
import re
from control import ControlError, identifier
from desktop_questions import REPLY_START, REPLY_END, question_replies

QUESTION_RELAY_BYTES = 256 * 1024


def question_json(value):
    """Encode the complete async-question body within the Relay HTTP budget."""
    try:
        encoded = json.dumps(value, ensure_ascii=False, separators=(',', ':'), allow_nan=False).encode('utf-8')
    except (TypeError, ValueError, RecursionError):
        raise ControlError('Nội dung câu hỏi hoặc câu trả lời không hợp lệ', 400) from None
    if len(encoded) > QUESTION_RELAY_BYTES:
        raise ControlError('Câu hỏi và câu trả lời vượt giới hạn tổng 256 KiB của Relay; chưa gửi tới Codex Desktop', 413)
    return encoded


def legacy_question_compatible(request, response):
    """Whether the old frozen parser preserves this exact async batch/reply."""
    params = request.get('params') if isinstance(request, dict) else None
    questions = params.get('questions') if isinstance(params, dict) else None
    answers = response.get('answers') if isinstance(response, dict) else None
    if not isinstance(questions, list) or not 1 <= len(questions) <= 8 or not isinstance(answers, dict):
        return False
    item_ids, question_ids = set(), set()
    for question in questions:
        if not isinstance(question, dict) or set(question) != {'id', 'question', 'options'}:
            return False
        title, options, qid = question['question'], question['options'], question['id']
        if (not isinstance(title, str) or not title.strip() or len(title) > 1500 or '\0' in title
                or not isinstance(options, list) or len(options) > 12 or not isinstance(qid, str)):
            return False
        try:
            identity = json.loads(qid)
        except (ValueError, RecursionError):
            return False
        if (not isinstance(identity, list) or len(identity) != 3 or identity[0] != 'request_user_input_async'
                or not isinstance(identity[1], str) or not re.fullmatch(r'call_[A-Za-z0-9_-]{1,155}', identity[1])
                or type(identity[2]) is not int or not 0 <= identity[2] < 8
                or qid != json.dumps(identity, separators=(',', ':')) or qid in question_ids):
            return False
        item_ids.add(identity[1])
        question_ids.add(qid)
        labels = []
        for option in options:
            if not isinstance(option, dict) or set(option) != {'label'}:
                return False
            label = option['label']
            if not isinstance(label, str) or not label.strip() or len(label) > 500 or '\0' in label:
                return False
            labels.append(label)
        if len(set(labels)) != len(labels):
            return False
    if len(item_ids) != 1 or not answers or set(answers) - question_ids:
        return False
    for value in answers.values():
        if (not isinstance(value, dict) or set(value) != {'answers'} or not isinstance(value['answers'], list)
                or len(value['answers']) != 1):
            return False
        answer = value['answers'][0]
        if not isinstance(answer, str) or not answer.strip() or len(answer) > 16000 or '\0' in answer:
            return False
    return True


def native_question(item, turn_id):
    from desktop_questions import desktop_question
    if not isinstance(item, dict) or item.get('type') not in ('agentMessage', 'AgentMessage'):
        return None
    return desktop_question('validation', turn_id, {**item, 'type': 'AgentMessage'})


def native_question_item_id(request):
    """Resolve the exact native item from canonical opaque question identities."""
    questions = request.get('params', {}).get('questions')
    item_id = None
    if not isinstance(questions, list) or not questions:
        raise ControlError('Original native question identity is invalid', 400)
    for question in questions:
        qid = question.get('id') if isinstance(question, dict) else None
        try:
            identity = json.loads(qid) if isinstance(qid, str) else None
        except (ValueError, RecursionError):
            identity = None
        if (not isinstance(identity, list) or len(identity) != 3 or identity[0] != 'request_user_input_async'
                or not isinstance(identity[1], str) or not identity[1] or '\0' in identity[1]
                or type(identity[2]) is not int or identity[2] < 0
                or qid != json.dumps(identity, separators=(',', ':'))
                or item_id is not None and identity[1] != item_id):
            raise ControlError('Original native question identity is invalid', 400)
        item_id = identity[1]
    return item_id


def reply_envelope(request, response):
    """Use the same stable identity and original question as Desktop's composer."""
    question_json({'request': request, 'response': response})
    identifier(request.get('thread_id'))
    questions = request.get('params', {}).get('questions')
    answers = response.get('answers') if isinstance(response, dict) else None
    if (not isinstance(response, dict) or set(response) != {'answers'}
            or not isinstance(questions, list) or not questions
            or any(not isinstance(q, dict)
                   or not isinstance(q.get('id'), str) or '\0' in q['id']
                   or not isinstance(q.get('question'), str) or '\0' in q['question']
                   for q in questions)
            or not isinstance(answers, dict) or not answers
            or set(answers) - {q['id'] for q in questions}):
        raise ControlError('Chọn hoặc nhập câu trả lời cho câu hỏi gốc')
    replies = []
    for question in questions:
        if question['id'] not in answers:
            continue
        value = answers[question['id']]
        if not isinstance(value, dict) or set(value) != {'answers'} or not isinstance(value['answers'], list) or len(value['answers']) != 1:
            raise ControlError('Câu trả lời không hợp lệ')
        answer = value['answers'][0]
        if not isinstance(answer, str) or '\0' in answer:
            raise ControlError('Câu trả lời không hợp lệ')
        replies.append({'questionItemId': question['id'], 'question': question['question'], 'answer': answer})
    return REPLY_START + '\n' + json.dumps(replies, ensure_ascii=False, separators=(',', ':')) + '\n' + REPLY_END


def validate_native_question(request, entries, answer_ids=None):
    """Require the exact question in the owner's current native item page."""
    question_json(request)
    expected = request.get('params', {}).get('questions')
    found, answered = False, set()
    for entry in entries:
        item = entry.get('item', entry)
        turn_id = entry.get('turnId', request.get('turn_id'))
        candidate = native_question(item, turn_id)
        if (candidate and turn_id == request.get('turn_id')
                and all(q in candidate['params']['questions'] for q in expected or [])):
            found = True
        if item.get('type') in ('userMessage', 'steeringUserMessage'):
            if item.get('type') == 'steeringUserMessage' and item.get('status') != 'accepted' and not item.get('steerAcknowledged'):
                continue
            parts = item.get('content', item.get('input', []))
            value = '\n'.join(part.get('text', '') for part in parts if part.get('type') in ('text', 'input_text'))
            answered.update(reply['questionItemId'] for reply in question_replies(value, include_identity=True) or [])
    selected = set(answer_ids) if answer_ids is not None else {q['id'] for q in expected or []}
    if not found or selected & answered:
        raise ControlError('Câu hỏi đã được trả lời hoặc không còn trong phiên gốc', 409)
