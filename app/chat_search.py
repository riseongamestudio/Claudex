"""Read-only search of indexed visible conversation, without searching raw metadata."""
import re
import json


def annotation_display_text(text):
    match = re.fullmatch(r'# Response annotations:[ \t]*\r?\n'
        r'(?:Each item contains text selected from an earlier Codex response[^\r\n]*\r?\n)?'
        r'\s*<response-annotations>\s*([\s\S]*?)\s*</response-annotations>\s*\r?\n'
        r'\s*## My request:[ \t]*(?:\r?\n|$)([\s\S]*)', text)
    if not match:
        return text
    try:
        rows = json.loads(match[1])
    except (ValueError, TypeError, RecursionError):
        return text
    if (not isinstance(rows, list) or not rows
            or any(not isinstance(row, dict) or not isinstance(row.get('text'), str)
                   or not isinstance(row.get('annotation'), str) for row in rows)
            or not any(row['text'].strip() or row['annotation'].strip() for row in rows)):
        return text
    return '\n\n'.join([value for row in rows for value in (row['text'], row['annotation'])] + [match[2]])


def visible_search_text(entry):
    text = entry.get('text', '')
    if entry.get('kind') == 'user':
        return annotation_display_text(text)
    if entry.get('kind') == 'collaborator':
        if entry.get('author_provenance') == 'verified_bridge_projection_v1' and isinstance(entry.get('display_text'), str):
            return entry['display_text']
        if entry.get('message_source') == 'native_agent':
            envelope = re.fullmatch(r'Message Type: (?:MESSAGE|FINAL_ANSWER)\r?\nTask name: ([^\r\n]+)\r?\nSender: ([^\r\n]+)\r?\nPayload:\r?\n([\s\S]*)', text)
            if (envelope and envelope[1] == entry.get('agent_recipient')
                    and envelope[2] == entry.get('agent_author') and envelope[3].strip()):
                return envelope[3]
    return text


def search_conversation(session, query, offset=0, limit=30, text_limit=16 * 1024 * 1024, through=None, project=None):
    if (not isinstance(query, str) or not query.strip() or len(query) > 300
            or not isinstance(offset, int) or offset < 0 or offset > 100000
            or not isinstance(limit, int) or not 1 <= limit <= 100):
        raise ValueError('Từ khóa hoặc phạm vi tìm kiếm không hợp lệ')
    if through is not None and (type(through) is not int or not 0 <= through <= session.entries_seen):
        raise ValueError('Mốc hội thoại tìm kiếm không hợp lệ')
    pattern = re.compile(re.escape(query), re.IGNORECASE)
    boundary = session.entries_seen if through is None else through
    results, total, before = [], 0, boundary
    # Newest first; each page rereads indexed records with bounded memory.
    while before > 0:
        replay, start, _ = session.history(before, count=64, text_limit=text_limit)
        visible = [entry for entry in replay.timeline if entry['sequence'] > start
                   and entry['kind'] in {'user', 'assistant', 'collaborator'}]
        if project is not None:
            visible = project(visible)
        for entry in reversed(visible):
            text = visible_search_text(entry)
            for match in pattern.finditer(text):
                if offset <= total < offset + limit:
                    left, right = max(0, match.start() - 100), min(len(text), match.end() + 160)
                    results.append({'sequence': entry['sequence'], 'kind': entry['kind'],
                                    'timestamp': entry.get('timestamp'), 'text': text[left:right],
                                    'match_start': match.start() - left, 'match_end': match.end() - left,
                                    'source_match_start': match.start(), 'source_match_end': match.end()})
                total += 1
        if start >= before:
            break
        before = start
    return {'matches': results, 'total': total, 'offset': offset, 'limit': limit,
            'has_more': offset + len(results) < total,
            'entries_seen': boundary, 'history_version': session.history_version}
