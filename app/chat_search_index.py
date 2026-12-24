"""Bounded in-memory index of verified visible text only.

The caller supplies the current projection generation
and a cancellation predicate. One finite initial build may continue after its caller
cancels so the next query can reuse it; cancelled waiters never begin query work.
"""
from collections import OrderedDict
from dataclasses import dataclass, replace
import hashlib
import os
from pathlib import Path
import re
import sys
import threading
import time
import uuid

from chat_search import search_conversation, visible_search_text


class SearchIndexError(Exception):
    status = 409


class SearchCancelled(SearchIndexError):
    status = 499


class SearchBusy(SearchIndexError):
    status = 429


class SearchIndexCapacity(SearchIndexError):
    status = 413


@dataclass(frozen=True, slots=True)
class Source:
    thread_id: str
    version: str
    path: str
    identity: tuple
    end: int
    count: int
    stamp: tuple


@dataclass(frozen=True, slots=True)
class Row:
    sequence: int
    kind: str
    timestamp: object
    text: str


@dataclass(frozen=True, slots=True)
class Snapshot:
    source: Source
    digest: str
    rows: tuple
    byte_size: int
    oversized: str = ''


def _stamp(stat):
    return (stat.st_dev, stat.st_ino, stat.st_size, stat.st_mtime_ns, stat.st_ctime_ns)


def _cancelled(predicate):
    return predicate is not None and bool(predicate())


class VisibleSearchIndex:
    """Serialize source scans and query CPU; coalesce waiting queries via snapshots.

    Cache caps count Python retained objects conservatively, not process RSS. Parser
    pages and hashing buffers are transient and separately bounded. No index is
    written to disk, and no query/result cache retains user search terms.
    """
    def __init__(self, *, max_bytes=64 * 1024 * 1024, snapshot_bytes=32 * 1024 * 1024,
                 max_rows=100000, max_snapshots=8, max_source_bytes=2 * 1024 * 1024 * 1024,
                 page_size=64, max_waiters=16):
        values = (max_bytes, snapshot_bytes, max_rows, max_snapshots, max_source_bytes, page_size, max_waiters)
        if (any(type(value) is not int or value < 1 for value in values) or snapshot_bytes > max_bytes
                or snapshot_bytes < 4096 or page_size > 64):
            raise ValueError('Invalid bounded search-index configuration')
        self.max_bytes, self.snapshot_bytes, self.max_rows = max_bytes, snapshot_bytes, max_rows
        self.max_snapshots, self.max_source_bytes, self.page_size = max_snapshots, max_source_bytes, page_size
        self.max_waiters = max_waiters
        self.condition = threading.Condition()
        self.busy, self.waiters = False, 0
        self.snapshots, self.bytes = OrderedDict(), 0
        self.metrics = {'builds': 0, 'extensions': 0, 'hits': 0, 'source_pages': 0,
                        'oversized': 0, 'evictions': 0, 'cancelled_waiters': 0}

    def _acquire(self, cancelled):
        with self.condition:
            if self.waiters >= self.max_waiters:
                raise SearchBusy('Too many pending searches; retry the current query later')
            self.waiters += 1
            try:
                while self.busy:
                    if _cancelled(cancelled):
                        self.metrics['cancelled_waiters'] += 1
                        raise SearchCancelled('Search was cancelled before work began')
                    self.condition.wait(.025)
                if _cancelled(cancelled):
                    raise SearchCancelled('Search was cancelled before work began')
                self.busy = True
            finally:
                self.waiters -= 1

    def _release(self):
        with self.condition:
            self.busy = False
            self.condition.notify_all()

    @staticmethod
    def _source(session):
        target = session.id
        if not isinstance(target, str) or str(uuid.UUID(target)) != target:
            raise ValueError('Search requires an exact thread UUID')
        version = session.history_version
        if not isinstance(version, str) or not version or len(version) > 256:
            raise ValueError('Search requires an exact history version')
        path = Path(session.path).resolve(strict=True)
        stat = path.stat()
        identity = tuple(session.identity)
        end, count = session.offset, session.entries_seen
        if (type(end) is not int or type(count) is not int or min(end, count) < 0
                or identity != (stat.st_dev, stat.st_ino) or stat.st_size < end
                or (stat.st_size == end and stat.st_mtime != session.mtime)):
            raise SearchIndexError('Indexed source changed; reload the conversation')
        return Source(target, version, str(path), identity, end, count, _stamp(stat))

    @staticmethod
    def _same_session(session, source):
        if (session.id != source.thread_id or session.history_version != source.version
                or str(Path(session.path).resolve(strict=True)) != source.path
                or tuple(session.identity) != source.identity or session.offset < source.end
                or session.entries_seen < source.count):
            raise SearchIndexError('Conversation generation changed during search')

    @staticmethod
    def _hash(source, previous=None, allow_append=False):
        """Hash the full admitted prefix; head/tail samples cannot prove append-only."""
        hasher, consumed = hashlib.sha256(), 0
        with Path(source.path).open('rb') as stream:
            before = _stamp(os.fstat(stream.fileno()))
            if before != source.stamp or before[:2] != source.identity or before[2] < source.end:
                raise SearchIndexError('Source was replaced or truncated')
            if previous is not None and previous.source.end > source.end:
                raise SearchIndexError('Source moved behind its cached boundary')
            # Stop exactly at the old prefix before continuing over admitted append.
            boundaries = [previous.source.end, source.end] if previous is not None else [source.end]
            for boundary in boundaries:
                while consumed < boundary:
                    chunk = stream.read(min(1024 * 1024, boundary - consumed))
                    if not chunk:
                        raise SearchIndexError('Source ended during fingerprinting')
                    hasher.update(chunk)
                    consumed += len(chunk)
                if previous is not None and boundary == previous.source.end and hasher.hexdigest() != previous.digest:
                    raise SearchIndexError('Cached source prefix was rewritten')
            after = _stamp(os.fstat(stream.fileno()))
            current = _stamp(Path(source.path).stat())
            # A live rollout may append complete records after the admitted
            # prefix while an uncached search is reading it.  The bytes we
            # hashed are still the prefix; permit only a size/mtime advance
            # when the caller explicitly asks for append-safe validation.
            same_identity = after[:2] == before[:2] == current[:2]
            append_only = (allow_append and same_identity
                           and after[2] > before[2] and current[2] >= after[2])
            if (after != before or current != before) and not append_only:
                raise SearchIndexError('Source changed during fingerprinting; retry')
        return hasher.hexdigest(), current

    def _drop(self, key):
        old = self.snapshots.pop(key, None)
        if old is not None:
            self.bytes -= old.byte_size

    def _store(self, key, snapshot):
        self._drop(key)
        while self.snapshots and (len(self.snapshots) >= self.max_snapshots
                                  or self.bytes + snapshot.byte_size > self.max_bytes):
            _, old = self.snapshots.popitem(last=False)
            self.bytes -= old.byte_size
            self.metrics['evictions'] += 1
        self.snapshots[key] = snapshot
        self.bytes += snapshot.byte_size

    def _build(self, session, source, project, previous, text_limit):
        lower = previous.source.count if previous is not None and not previous.oversized else 0
        rows, byte_size, before = [], 0, source.count
        self.metrics['builds'] += 1
        if lower:
            self.metrics['extensions'] += 1
            byte_size = previous.byte_size
        if source.end > self.max_source_bytes:
            return (), 0, 'source_bytes'
        while before > lower:
            replay, start, _ = session.history(before, count=min(self.page_size, before - lower), text_limit=text_limit)
            self.metrics['source_pages'] += 1
            if not isinstance(start, int) or not 0 <= start < before:
                raise SearchIndexError('History replay did not advance')
            visible = [entry for entry in replay.timeline if lower < entry['sequence'] <= source.count
                       and entry['sequence'] > start and entry['kind'] in {'user', 'assistant', 'collaborator'}]
            projected = project(visible) if project is not None else visible
            # Projection may alter display metadata, but cannot introduce a new record.
            admitted = {(entry['sequence'], entry['kind']) for entry in visible}
            identities = [(entry.get('sequence'), entry.get('kind')) for entry in projected]
            if len(identities) != len(admitted) or set(identities) != admitted:
                raise SearchIndexError('Display projection changed the visible record set')
            for entry in reversed(projected):
                if (entry.get('sequence'), entry.get('kind')) not in admitted:
                    raise SearchIndexError('Display projection changed record identity')
                text = visible_search_text(entry)
                if not isinstance(text, str) or entry.get('text_more'):
                    raise SearchIndexError('Full visible text was not available; index is incomplete')
                timestamp = entry.get('timestamp')
                if timestamp is not None and type(timestamp) not in {int, float}:
                    timestamp = None
                row = Row(entry['sequence'], entry['kind'], timestamp, text)
                # Include row, tuple-slot and scalar overhead; strings dominate the cap.
                cost = (sys.getsizeof(row) + sys.getsizeof(text) + sys.getsizeof(row.sequence)
                        + sys.getsizeof(timestamp) + 64)
                byte_size += cost
                if byte_size > self.snapshot_bytes or len(rows) + 1 + (len(previous.rows) if lower else 0) > self.max_rows:
                    return (), 0, 'visible_text_capacity'
                rows.append(row)
            before = start
        if lower:
            rows.extend(previous.rows)
        self._same_session(session, source)
        return tuple(rows), byte_size + sys.getsizeof(tuple(rows)), ''

    def _snapshot(self, session, source, key, project, text_limit, projection_current, boundary):
        previous = self.snapshots.get(key)
        if previous is not None and (source.end < previous.source.end or source.count < previous.source.count):
            self._drop(key)
            raise SearchIndexError('Indexed conversation moved behind the cached boundary')
        if previous is not None and source.stamp == previous.source.stamp and boundary <= previous.source.count:
            self.snapshots.move_to_end(key)
            self.metrics['hits'] += 1
            return previous, 'hit'
        try:
            if (previous is None or not previous.digest) and source.stamp[2] != source.end:
                # The Session has already admitted and indexed every record up
                # to source.end. An active rollout may append bytes after that
                # boundary while search is requested. Search the proven admitted
                # prefix now; the next session refresh extends the snapshot.
                # _hash() still fingerprints exactly the admitted prefix and
                # rejects replacement/truncation before returning results.
                pass
            if previous is not None and not previous.oversized and boundary <= previous.source.count:
                # A historical snapshot stays usable after an append, even if
                # the latest admitted history would exceed the cache capacity.
                old_boundary = replace(source, end=previous.source.end, count=previous.source.count)
                digest, stamp = self._hash(old_boundary, previous)
                refreshed = replace(previous, source=replace(previous.source, stamp=stamp))
                self._store(key, refreshed)
                self.metrics['hits'] += 1
                return refreshed, 'validated_hit'
            if source.end > self.max_source_bytes:
                if previous is not None and previous.digest:
                    old_boundary = replace(source, end=previous.source.end, count=previous.source.count)
                    _, stamp = self._hash(old_boundary, previous, allow_append=True)
                digest, stamp = self._hash(source, previous, allow_append=True)
            elif previous is not None and previous.digest:
                # Append reuse requires full prefix verification, even if only a
                # historical through-boundary is requested. No sampling shortcut.
                digest, stamp = self._hash(source, previous)
            else:
                # The source boundary is the last admitted record, so bytes
                # appended after it during the initial fingerprint are safe.
                digest, stamp = self._hash(source, allow_append=True)
            rows, size, oversized = self._build(session, source, project, previous, text_limit)
            # Rehash after replay: reject same-size edits or rewrite+append races.
            if not oversized:
                final_source = replace(source, stamp=_stamp(Path(source.path).stat()))
                final_digest, stamp = self._hash(final_source)
                if final_digest != digest:
                    raise SearchIndexError('Source prefix changed while indexing')
            self._same_session(session, source)
            if projection_current is not None and not projection_current():
                raise SearchIndexError('Display provenance changed while indexing')
            if oversized:
                self.metrics['oversized'] += 1
                size = 512
            overhead = 1024 + sys.getsizeof(source.path) + sys.getsizeof(key) + sum(sys.getsizeof(value) for value in key)
            snapshot = Snapshot(replace(source, stamp=stamp), digest, rows, size + overhead, oversized)
            if snapshot.byte_size > self.snapshot_bytes:
                snapshot = Snapshot(snapshot.source, digest, (), 512, 'visible_text_capacity')
            self._store(key, snapshot)
            return snapshot, 'oversized' if snapshot.oversized else ('extended' if previous is not None else 'built')
        except Exception:
            self._drop(key)
            raise

    def search(self, session, query, offset=0, limit=30, *, through=None, project=None,
               projection_generation=None, projection_current=None, projection_context=None, cancelled=None,
               session_context=None, text_limit=16 * 1024 * 1024, oversized='error'):
        if (not isinstance(query, str) or not query.strip() or len(query) > 300
                or type(offset) is not int or not 0 <= offset <= 100000
                or type(limit) is not int or not 1 <= limit <= 100
                or type(text_limit) is not int or not 1 <= text_limit <= 16 * 1024 * 1024
                or oversized not in {'error', 'uncached'}):
            raise ValueError('Invalid bounded search request')
        if projection_context is not None and (not callable(projection_context) or projection_generation is not None
                                               or project is not None or projection_current is not None):
            raise ValueError('Use one serialized projection context or explicit projection values')
        if session_context is not None and (not callable(session_context) or session is not None):
            raise ValueError('Use one admitted session context or an explicit session')
        started = time.perf_counter()
        self._acquire(cancelled)
        try:
            if session_context is not None:
                session = session_context()
            # Fingerprint proof metadata only after acquiring the existing CPU
            # slot; concurrent typing must not fan out proof-tree scans either.
            if projection_context is not None:
                projection_generation, project, projection_current = projection_context()
            if (not isinstance(projection_generation, str) or not projection_generation
                    or len(projection_generation) > 256 or project is not None and not callable(project)
                    or projection_current is not None and not callable(projection_current)):
                raise ValueError('A bounded exact display-projection generation is required')
            source = self._source(session)
            boundary = source.count if through is None else through
            if type(boundary) is not int or not 0 <= boundary <= source.count:
                raise ValueError('Invalid indexed snapshot boundary')
            if projection_current is not None and not projection_current():
                raise SearchIndexError('Display provenance generation changed')
            key = (source.thread_id, source.version, source.path, source.identity,
                   projection_generation, text_limit)
            snapshot, status = self._snapshot(session, source, key, project, text_limit, projection_current, boundary)
            if _cancelled(cancelled):
                raise SearchCancelled('Search was cancelled; the bounded shared index is retained')
            if snapshot.oversized:
                if oversized == 'error':
                    raise SearchIndexCapacity('Visible history exceeds index capacity: ' + snapshot.oversized
                                              + '; no partial result was returned')
                # The legacy scanner assumes complete replay. Validate that
                # assumption on every fallback page instead of labeling a
                # truncated/nonprogressing scan as a complete result.
                class CompleteReplay:
                    entries_seen, history_version = session.entries_seen, session.history_version
                    def history(self, before, count, text_limit):
                        if _cancelled(cancelled):
                            raise SearchCancelled('Uncached search was cancelled')
                        replay, start, end = session.history(before, count=count, text_limit=text_limit)
                        if type(start) is not int or not 0 <= start < before or end != before:
                            raise SearchIndexError('Uncached history replay did not advance completely')
                        return replay, start, end
                def complete_projection(entries):
                    projected = project(entries) if project is not None else entries
                    admitted = {(entry['sequence'], entry['kind']) for entry in entries}
                    identities = [(entry.get('sequence'), entry.get('kind')) for entry in projected]
                    if (len(identities) != len(admitted) or set(identities) != admitted
                            or any(entry.get('text_more') or not isinstance(visible_search_text(entry), str)
                                   for entry in projected)):
                        raise SearchIndexError('Full uncached visible text was not available; no partial result returned')
                    return projected
                result = search_conversation(CompleteReplay(), query, offset, limit, text_limit, boundary, complete_projection)
                if _cancelled(cancelled):
                    raise SearchCancelled('Uncached search was cancelled')
                self._same_session(session, source)
                if projection_current is not None and not projection_current():
                    raise SearchIndexError('Display provenance generation changed')
                final_stat = _stamp(Path(source.path).stat())
                if final_stat[:2] != snapshot.source.stamp[:2] or final_stat[2] < snapshot.source.stamp[2]:
                    raise SearchIndexError('Source changed during uncached search; retry')
                # Validate the exact admitted prefix.  Growth after that
                # boundary is an allowed append; any rewrite/truncation is not.
                final_source = replace(source, stamp=final_stat)
                admitted = replace(final_source, end=snapshot.source.end, count=snapshot.source.count)
                final_digest, _ = self._hash(admitted, snapshot, allow_append=True)
                if final_digest != snapshot.digest:
                    raise SearchIndexError('Source prefix changed during uncached search; retry')
                result['cache'] = {'status': 'oversized_uncached', 'complete': True,
                                   'reason': snapshot.oversized, 'retained_bytes': self.bytes}
                return result
            pattern, matches, total = re.compile(re.escape(query), re.IGNORECASE), [], 0
            for row in snapshot.rows:
                if _cancelled(cancelled):
                    raise SearchCancelled('Search query was cancelled')
                if row.sequence > boundary:
                    continue
                for match in pattern.finditer(row.text):
                    if offset <= total < offset + limit:
                        left, right = max(0, match.start() - 100), min(len(row.text), match.end() + 160)
                        matches.append({'sequence': row.sequence, 'kind': row.kind, 'timestamp': row.timestamp,
                            'text': row.text[left:right], 'match_start': match.start() - left,
                            'match_end': match.end() - left, 'source_match_start': match.start(),
                            'source_match_end': match.end()})
                    total += 1
            self._same_session(session, source)
            if projection_current is not None and not projection_current():
                raise SearchIndexError('Display provenance generation changed')
            # An active rollout may append while matching. Revalidate the
            # admitted prefix when the file stamp advances; rewrite/truncate
            # remains a hard failure.
            final_stat = _stamp(Path(source.path).stat())
            if final_stat[:2] != snapshot.source.stamp[:2] or final_stat[2] < snapshot.source.stamp[2]:
                raise SearchIndexError('Source changed while matching; retry')
            if final_stat != snapshot.source.stamp:
                admitted = replace(source, stamp=final_stat, end=snapshot.source.end, count=snapshot.source.count)
                final_digest, _ = self._hash(admitted, snapshot, allow_append=True)
                if final_digest != snapshot.digest:
                    raise SearchIndexError('Source prefix changed while matching; retry')
            return {'matches': matches, 'total': total, 'offset': offset, 'limit': limit,
                    'has_more': offset + len(matches) < total, 'entries_seen': boundary,
                    'history_version': source.version, 'cache': {'status': status, 'complete': True,
                    'retained_bytes': self.bytes, 'elapsed_ms': round((time.perf_counter() - started) * 1000, 3)}}
        finally:
            self._release()
