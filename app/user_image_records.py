"""Bounded original native user-image records; no media/path/network decoding."""
import json
import re

MAX_USER_IMAGE_RECORD = 8 * 1024 * 1024 + 64 * 1024
MAX_USER_TEXT = 2 * 1024 * 1024
MIMES = {'image/png', 'image/jpeg', 'image/webp', 'image/gif'}


def user_image_header(prefix):
    # Conservative performance gate for the installed native rollout envelope.
    # These tokens never grant admission without strict complete parsing below.
    return all(re.search(rb'"' + key + rb'"\s*:\s*"' + value + rb'"', prefix)
               for key, value in ((b'type', b'response_item'), (b'type', b'message'), (b'role', b'user')))


def _unique(pairs):
    value = {}
    for key, item in pairs:
        if key in value:
            raise ValueError('Duplicate user-image record member')
        value[key] = item
    return value


def read_user_image_record(stream, begin, end=None):
    """Return a full exact typed record, or None; never relax ordinary records."""
    previous = stream.tell()
    try:
        if end is not None and not 0 < end - begin <= MAX_USER_IMAGE_RECORD:
            return None
        stream.seek(begin)
        raw = stream.readline(MAX_USER_IMAGE_RECORD + 1)
        if (len(raw) > MAX_USER_IMAGE_RECORD or not raw.endswith(b'\n')
                or end is not None and stream.tell() != end or not user_image_header(raw[:MAX_USER_TEXT + 1])):
            return None
        source = json.loads(raw.decode('utf-8'), object_pairs_hook=_unique,
                            parse_constant=lambda _: (_ for _ in ()).throw(ValueError('Nonfinite JSON')))
        if not isinstance(source, dict) or source.get('type') != 'response_item':
            return None
        payload = source.get('payload')
        if (not isinstance(payload, dict) or payload.get('type') != 'message'
                or payload.get('role') != 'user' or payload.get('channel') == 'analysis'
                or not isinstance(payload.get('content'), list)):
            return None
        image_count, text_bytes = 0, 0
        for part in payload['content']:
            if not isinstance(part, dict):
                return None
            if part.get('type') in {'input_text', 'text'}:
                if not isinstance(part.get('text'), str):
                    return None
                text_bytes += len(part['text'].encode('utf-8'))
                if text_bytes > MAX_USER_TEXT:
                    return None
            elif part.get('type') == 'input_image':
                value = part.get('image_url')
                if not isinstance(value, str):
                    return None
                head, comma, encoded = value.partition(',')
                if (not comma or not head.startswith('data:') or not head.endswith(';base64')
                        or head[5:-7] not in MIMES or not encoded
                        or not re.fullmatch(r'[A-Za-z0-9+/]*={0,2}', encoded) or len(encoded) % 4):
                    return None
                image_count += 1
            else:
                return None
        return source if image_count else None
    except (ValueError, TypeError, UnicodeError, RecursionError, OverflowError):
        return None
    finally:
        stream.seek(previous)
