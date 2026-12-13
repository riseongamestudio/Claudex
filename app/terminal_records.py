"""Bounded projection of oversized terminal JSON; unrelated message bodies stay opaque."""
import json
import re


TERMINALS = {'task_started', 'task_complete', 'task_failed', 'turn_failed', 'turn_aborted', 'task_aborted', 'shutdown_complete'}


def terminal_header(prefix):
    return bool(re.match(rb'\s*\{\s*"timestamp"\s*:\s*"[^"\n]+"\s*,\s*(?:"ordinal"\s*:\s*\d+\s*,\s*)?'
                         rb'"type"\s*:\s*"event_msg"\s*,\s*"payload"\s*:\s*\{\s*"type"\s*:\s*"'
                         rb'(?:task_started|task_complete|task_failed|turn_failed|turn_aborted|task_aborted|shutdown_complete)"', prefix[:1024]))


def project_terminal(stream, begin, end):
    """Validate complete JSON in chunks and retain only terminal metadata.

    String bodies may be arbitrarily large. Metadata keys, error strings, nesting,
    and numeric atoms have fixed bounds; invalid/duplicate metadata fails closed.
    """
    position = stream.tell()
    try:
        stream.seek(begin)
        parser = _Projection(stream, end - begin)
        row = parser.value((), True)
        parser.space()
        if parser.peek() or row.get('type') != 'event_msg' or row.get('payload', {}).get('type') not in TERMINALS:
            return None
        return row
    except (ValueError, TypeError, UnicodeError, RecursionError):
        return None
    finally:
        stream.seek(position)


class _Projection:
    def __init__(self, stream, remaining):
        self.stream, self.remaining = stream, remaining
        self.buffer, self.index = '', 0
        import codecs
        self.decoder = codecs.getincrementaldecoder('utf-8')('strict')

    def peek(self):
        while self.index == len(self.buffer) and self.remaining:
            chunk = self.stream.read(min(65536, self.remaining))
            if not chunk:
                raise ValueError('Unexpected EOF')
            self.remaining -= len(chunk)
            self.buffer = self.decoder.decode(chunk, final=self.remaining == 0)
            self.index = 0
        return self.buffer[self.index] if self.index < len(self.buffer) else ''

    def take(self):
        char = self.peek()
        self.index += bool(char)
        return char

    def space(self):
        while self.peek() and self.peek() in ' \t\r\n':
            self.take()

    def string(self, limit, strict=False):
        if self.take() != '"':
            raise ValueError('Expected string')
        parts, count = [], 0
        while True:
            char = self.take()
            if not char or ord(char) < 32:
                raise ValueError('Invalid string')
            if char == '"':
                return ''.join(parts)
            if char == '\\':
                char = self.take()
                if char == 'u':
                    digits = ''.join(self.take() for _ in range(4))
                    if len(digits) != 4 or any(c not in '0123456789abcdefABCDEF' for c in digits):
                        raise ValueError('Invalid escape')
                    char = chr(int(digits, 16))
                else:
                    mapping = {'"': '"', '\\': '\\', '/': '/', 'b': '\b', 'f': '\f', 'n': '\n', 'r': '\r', 't': '\t'}
                    if char not in mapping:
                        raise ValueError('Invalid escape')
                    char = mapping[char]
            count += 1
            if count <= limit:
                parts.append(char)
            elif strict:
                raise ValueError('Oversized key')

    @staticmethod
    def keep(path):
        return (path in {('timestamp',), ('type',), ('payload',), ('payload', 'type'),
                         ('payload', 'turn_id'), ('payload', 'status'), ('payload', 'error')}
                or path[:2] == ('payload', 'error'))

    def value(self, path, keep=False, depth=0):
        if depth > 64:
            raise ValueError('Excessive nesting')
        self.space()
        char = self.peek()
        if char == '"':
            return self.string(4000 if keep else 0)
        if char in '{[' and char:
            self.take()
            obj, seen, count = {}, set(), 0
            close = '}' if char == '{' else ']'
            self.space()
            if self.peek() == close:
                self.take()
                return obj if keep else None
            while True:
                if char == '{':
                    self.space()
                    key = self.string(256, strict=True)
                    retain = keep and self.keep((*path, key))
                    if retain:
                        if key in seen:
                            raise ValueError('Duplicate metadata')
                        seen.add(key)
                    self.space()
                    if self.take() != ':':
                        raise ValueError('Missing colon')
                    child = self.value((*path, key), retain, depth + 1)
                    if retain:
                        if len(obj) >= 64:
                            raise ValueError('Too many metadata keys')
                        obj[key] = child
                else:
                    self.value((*path, '*'), False, depth + 1)
                count += 1
                self.space()
                token = self.take()
                if token == close:
                    return obj if keep else None
                if token != ',':
                    raise ValueError('Invalid separator')
        atom = ''
        while self.peek() and self.peek() not in ',]} \t\r\n':
            atom += self.take()
            if len(atom) > 128:
                raise ValueError('Invalid atom')
        if not re.fullmatch(r'(?:null|true|false|-?(?:0|[1-9][0-9]*)(?:\.[0-9]+)?(?:[eE][+-]?[0-9]+)?)', atom):
            raise ValueError('Invalid atom')
        return json.loads(atom) if keep else None
