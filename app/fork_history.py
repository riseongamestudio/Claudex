"""Read-only native referenced history, projected into a Cockdex-owned byte index.

Native rollouts and their ownership metadata are never rewritten. The projection
is only a local display cache; the native fork remains dependent on its base.
"""
from contextlib import closing
import hashlib
import json
from pathlib import Path
import re
import sqlite3
import tempfile
import os
import threading

ID = re.compile(r'[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}', re.I)
ORDINAL = re.compile(rb'"ordinal"\s*:\s*(\d+)\s*[,}]')
MAX_HEADER = 2 * 1024 * 1024
MAX_BYTES = 256 * 1024 * 1024
MAX_CACHE_BYTES = 512 * 1024 * 1024
MAX_DEPTH = 8


class ForkHistoryError(ValueError):
    pass


class ForkHistory:
    def __init__(self, codex_home, cache):
        self.home, self.cache = Path(codex_home).resolve(), Path(cache).resolve()
        self.lock = threading.Lock()
        self.states = {}

    @staticmethod
    def fingerprint(path):
        s = path.stat()
        return [s.st_dev, s.st_ino, s.st_size, s.st_mtime_ns]

    def validate_path(self, path, identifier):
        path = Path(path)
        value = str(path.resolve())
        if re.match(r'^\\\\\?\\[A-Za-z]:\\', value):
            path = Path(value[4:])
        allowed = (self.home / 'sessions', self.home / 'archived_sessions')
        if (path.is_symlink() or path.suffix != '.jsonl' or path.stem[-36:] != identifier
                or not any(path.resolve().is_relative_to(root.resolve()) for root in allowed)):
            raise ForkHistoryError('Nguồn hội thoại kế thừa không hợp lệ')
        return path.resolve()

    def lookup(self, identifier):
        if not isinstance(identifier, str) or not ID.fullmatch(identifier):
            raise ForkHistoryError('Mã hội thoại kế thừa không hợp lệ')
        databases = sorted(self.home.glob('state_[0-9]*.sqlite'),
                           key=lambda p: int(p.stem.split('_')[-1]), reverse=True)
        for database in databases[:3]:
            with closing(sqlite3.connect(database.as_uri() + '?mode=ro', uri=True, timeout=.2)) as connection:
                row = connection.execute('SELECT rollout_path FROM threads WHERE id=?', (identifier,)).fetchone()
            if row and row[0]:
                return self.validate_path(row[0], identifier)
        raise ForkHistoryError('Chưa tìm thấy nguồn hội thoại kế thừa')

    def header(self, path, identifier):
        with path.open('rb') as source:
            raw = source.readline(MAX_HEADER + 1)
        if len(raw) > MAX_HEADER or not raw.endswith(b'\n'):
            raise ForkHistoryError('Metadata hội thoại kế thừa chưa đầy đủ')
        row = json.loads(raw)
        if (not isinstance(row, dict) or row.get('type') != 'session_meta'
                or not isinstance(row.get('payload'), dict) or row['payload'].get('id') != identifier):
            raise ForkHistoryError('Metadata không đúng hội thoại kế thừa')
        return row, raw

    def segments(self, path, identifier, limit=None, expected_end=None, seen=()):
        if identifier in seen or len(seen) >= MAX_DEPTH:
            raise ForkHistoryError('Chuỗi hội thoại kế thừa bị vòng lặp hoặc quá sâu')
        path = self.validate_path(path, identifier)
        row, header = self.header(path, identifier)
        payload, first = row['payload'], row.get('ordinal', 0)
        base = payload.get('history_base')
        parts, owners = [], []
        if base is not None:
            if payload.get('history_mode') != 'paginated' or not isinstance(base, dict):
                raise ForkHistoryError('Định dạng hội thoại kế thừa không hợp lệ')
            parent, end, byte_end = (base.get(k) for k in ('thread_id', 'end_ordinal_exclusive', 'end_byte_offset'))
            if (type(end) is not int or end < 1 or type(byte_end) is not int or byte_end < 1
                    or payload.get('forked_from_id') != parent
                    or payload.get('forked_from_ordinal_exclusive') != end or first != end):
                raise ForkHistoryError('Ranh giới hội thoại kế thừa không khớp')
            parts, owners = self.segments(self.lookup(parent), parent, byte_end, end, (*seen, identifier))
        size = path.stat().st_size if limit is None else limit
        if size < len(header) or size > path.stat().st_size:
            raise ForkHistoryError('Nguồn hội thoại kế thừa bị thiếu hoặc thu ngắn')
        if expected_end is not None:
            # Physical files may start after inherited ordinals. Validate every
            # physical record prefix and the exact exclusive byte/ordinal pair.
            ordinal, position = first, 0
            with path.open('rb') as source:
                while position < size:
                    prefix = source.readline(min(1024, size - position))
                    match = ORDINAL.search(prefix)
                    if not match or int(match[1]) != ordinal:
                        raise ForkHistoryError('Thứ tự bản ghi kế thừa không khớp')
                    position += len(prefix)
                    tail = prefix
                    while not tail.endswith(b'\n') and position < size:
                        tail = source.readline(min(65536, size - position))
                        if not tail:
                            break
                        position += len(tail)
                    if not tail.endswith(b'\n'):
                        raise ForkHistoryError('Ranh giới kế thừa cắt giữa bản ghi')
                    ordinal += 1
            if position != size or ordinal != expected_end:
                raise ForkHistoryError('Số bản ghi kế thừa không khớp ranh giới')
        parts.append((path, 0, size))
        owners.append(identifier)
        if sum(end - start for _, start, end in parts) > MAX_BYTES:
            raise ForkHistoryError('Hội thoại kế thừa vượt giới hạn bộ nhớ đệm')
        return parts, owners

    def project(self, path):
        with self.lock:
            return self._project(path)

    def _project(self, path):
        identifier = path.stem[-36:]
        original = self.fingerprint(path)
        with path.open('rb') as source:
            raw = source.readline(MAX_HEADER + 1)
        try:
            row = json.loads(raw) if len(raw) <= MAX_HEADER else None
        except (ValueError, TypeError):
            row = None
        if (not isinstance(row, dict) or row.get('type') != 'session_meta'
                or not isinstance(row.get('payload'), dict)
                or row['payload'].get('history_base') is None):
            return path
        row, owner_header = self.header(path, identifier)
        if self.fingerprint(path) != original:
            raise ForkHistoryError('Nguồn hội thoại thay đổi trong khi đọc; thử lại')
        prior = self.states.get(identifier)
        if prior and prior['source_fingerprint'] == original:
            if (prior['path'].exists() and self.fingerprint(prior['path']) == prior['projection_fingerprint']
                    and all(p.exists() and self.fingerprint(p) == fp for p, fp in prior['bases'])):
                return prior['path']
        parts, owners = self.segments(path, identifier)
        fingerprints = [(p, self.fingerprint(p)) for p, _, _ in parts]
        if fingerprints[-1][1] != original:
            raise ForkHistoryError('Nguồn hội thoại thay đổi trong khi đọc; thử lại')
        base_key = [(str(p), start, end, self.digest(p, end)) for p, start, end in parts[:-1]]
        self.cache.mkdir(parents=True, exist_ok=True)
        target = self.cache / ('rollout-fork-' + identifier + '.jsonl')
        if target.is_symlink():
            raise ForkHistoryError('Đường dẫn bộ nhớ đệm không hợp lệ')
        cache_bytes = sum(p.stat().st_size for p in self.cache.glob('rollout-fork-*.jsonl')
                          if p != target and not p.is_symlink())
        if cache_bytes + len(owner_header) + sum(end-start for _, start, end in parts) > MAX_CACHE_BYTES:
            raise ForkHistoryError('Bộ nhớ đệm lịch sử đã đạt giới hạn; nguồn gốc vẫn được giữ nguyên')
        append = (prior and prior['base_key'] == base_key and prior['path'].exists()
                  and prior['source_fingerprint'][:2] == original[:2]
                  and prior['source_fingerprint'][2] <= original[2]
                  and self.fingerprint(target) == prior['projection_fingerprint']
                  and self.digest(path, prior['source_fingerprint'][2]) == prior['source_digest'])
        source_digest = self.digest(path, original[2])
        temporary = None
        try:
            with tempfile.NamedTemporaryFile(dir=self.cache, suffix='.tmp', delete=False) as output:
                temporary = output.name
                if append:
                    with path.open('rb') as source:
                        source.seek(prior['source_fingerprint'][2])
                        self.copy(source, output, original[2] - prior['source_fingerprint'][2])
                else:
                    output.write(owner_header)
                    for source_path, start, end in parts:
                        with source_path.open('rb') as source:
                            source.seek(start)
                            self.copy(source, output, end - start)
            # No existing projection is touched until every source has passed
            # its post-copy check. A changing writer never publishes mixed bytes.
            if any(self.fingerprint(p) != fp for p, fp in fingerprints):
                raise ForkHistoryError('Nguồn kế thừa thay đổi trong khi đọc; thử lại')
            if append:
                if self.fingerprint(target) != prior['projection_fingerprint']:
                    raise ForkHistoryError('Bộ nhớ đệm hội thoại thay đổi; thử lại')
                with open(temporary, 'rb') as source, target.open('ab') as output:
                    self.copy(source, output, os.path.getsize(temporary))
            else:
                os.replace(temporary, target)
                temporary = None
        finally:
            if temporary and os.path.exists(temporary):
                os.unlink(temporary)
        self.states[identifier] = {'path': target, 'source_fingerprint': original,
                                  'base_key': base_key, 'bases': fingerprints[:-1], 'owners': owners,
                                  'source_digest': source_digest,
                                  'projection_fingerprint': self.fingerprint(target),
                                  'ranges': self.ranges(len(owner_header), parts, owners)}
        return target

    @staticmethod
    def copy(source, output, remaining):
        while remaining:
            data = source.read(min(1024 * 1024, remaining))
            if not data:
                raise ForkHistoryError('Nguồn kế thừa chưa đầy đủ')
            output.write(data)
            remaining -= len(data)

    @staticmethod
    def ranges(start, parts, owners):
        values = []
        for (_, begin, end), owner in zip(parts, owners):
            values.append((start, start + end - begin, owner))
            start += end - begin
        return values

    @staticmethod
    def digest(path, end):
        value = hashlib.sha256()
        with path.open('rb') as source:
            while end:
                chunk = source.read(min(end, 1024 * 1024))
                if not chunk:
                    raise ForkHistoryError('Nguồn kế thừa bị thu ngắn')
                value.update(chunk)
                end -= len(chunk)
        return value.hexdigest()

    def source_ranges(self, path):
        with self.lock:
            return next((tuple(state['ranges']) for state in self.states.values() if state['path'] == path), ())

    def owner_at(self, path, position, fallback):
        return next((owner for start, end, owner in self.source_ranges(path)
                     if position is not None and start <= position < end), fallback)

    def owners(self, path):
        return next((list(state['owners']) for state in self.states.values() if state['path'] == path), [])


    def manifest(self, path):
        """Export display provenance only; this is not a native import or grant."""
        with self.lock:
            state = next((value for value in self.states.values() if value['path'] == path), None)
            if not state:
                return None
            return {'schema': 1, 'kind': 'cockdex_display_projection',
                    'native_self_contained': False, 'projection_path': str(path),
                    'projection_sha256': self.digest(path, path.stat().st_size),
                    'source_owners': list(state['owners']),
                    'base_prefixes': [{'path': value[0], 'start': value[1], 'end': value[2], 'sha256': value[3]}
                                      for value in state['base_key']],
                    'fork_source_fingerprint': list(state['source_fingerprint']),
                    'fork_source_sha256': state['source_digest'],
                    'synthetic_owner_header': True}


    def last_valid(self, source_path):
        """Keep an already verified display cache during a transient source race."""
        with self.lock:
            state=self.states.get(source_path.stem[-36:])
            if state and state['path'].exists() and self.fingerprint(state['path'])==state['projection_fingerprint']:
                return state['path']
        return None
