"""Read-only native agent ancestry, independent of the current history window."""
from collections import defaultdict, deque
from contextlib import closing
import json
import math
from pathlib import Path
import re
import sqlite3
import threading
import time

ID = re.compile(r'[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}', re.I)
MAX_ROWS, MAX_AGENTS, MAX_DEPTH = 10000, 256, 8
FIELDS = ('id', 'source', 'thread_source', 'attached_thread_parent_id', 'agent_path',
          'agent_nickname', 'agent_name', 'agent_role', 'title', 'name', 'updated_at', 'updated_at_ms', 'archived', 'originator', 'rollout_path')


def _text(value, limit=400):
    return value[:limit] if isinstance(value, str) else ''


def _identifier(value):
    return value if isinstance(value, str) and ID.fullmatch(value) else None


def _normalize(row):
    identifier = _identifier(row.get('id'))
    if not identifier:
        return None
    source, spawn = row.get('source'), {}
    if isinstance(source, str) and source.startswith('{') and len(source) <= 16384:
        try:
            parsed = json.loads(source)
            candidate = (parsed.get('subagent') or {}).get('thread_spawn') if isinstance(parsed, dict) else None
            if isinstance(candidate, dict):
                spawn = candidate
        except (ValueError, TypeError, AttributeError, RecursionError):
            pass
    parent = _identifier(spawn.get('parent_thread_id')) or _identifier(row.get('attached_thread_parent_id')) or _identifier(row.get('parent_id'))
    if parent == identifier:
        parent = None
    agent_path = _text(row.get('agent_path') or spawn.get('agent_path'), 400)
    is_agent = bool(spawn) or row.get('thread_source') == 'subagent' or source == 'subagent' or bool(parent and agent_path)
    timestamp = row.get('updated_at_ms')
    if isinstance(timestamp, (int, float)) and not isinstance(timestamp, bool) and math.isfinite(timestamp):
        timestamp /= 1000
    else:
        timestamp = row.get('updated_at', row.get('last_activity', 0))
    if isinstance(timestamp, bool) or not isinstance(timestamp, (int, float)) or not math.isfinite(timestamp):
        timestamp = 0
    name = _text(row.get('agent_nickname') or row.get('agent_name') or spawn.get('agent_nickname'), 100)
    return {'id': identifier, 'parent_id': parent, 'name': name or (agent_path.rsplit('/', 1)[-1] if agent_path else 'Agent ' + identifier[:8]),
            'native_name': name,
            'agent_path': agent_path, 'role': _text(row.get('agent_role') or row.get('role') or spawn.get('agent_role'), 100),
            'title': _text(row.get('name') or row.get('title')), 'updated_at': timestamp,
            'archived': row.get('archived') is True or row.get('archived') == 1,
            'source': 'subagent' if is_agent else _text(source, 100), 'originator': _text(row.get('originator'), 100),
            'rollout_path': _text(row.get('rollout_path'), 32768), 'is_agent': is_agent}


class AgentThreads:
    def __init__(self, codex_home, clock=time.monotonic):
        self.home, self.clock = Path(codex_home).resolve(), clock
        self.lock = threading.Lock()
        self.checked, self.database, self.rows, self.direct = -float('inf'), None, {}, {}
        self.unavailable = False

    def _databases(self):
        candidates = []
        for path in self.home.glob('state_[0-9]*.sqlite'):
            match = re.fullmatch(r'state_([0-9]+)\.sqlite', path.name)
            if match and not path.is_symlink() and path.resolve().parent == self.home:
                candidates.append((int(match[1]), path))
        return [path for _, path in sorted(candidates, reverse=True)[:3]]

    @staticmethod
    def _columns(connection):
        return {row[1] for row in connection.execute('PRAGMA table_info(threads)')}

    @staticmethod
    def _select(columns):
        # Project only bounded metadata, never messages, credentials, permissions
        # or rollout paths. All identifiers below are fixed source constants.
        parts = []
        for name in FIELDS:
            if name not in columns:
                parts.append('NULL AS ' + name)
            elif name in {'updated_at', 'updated_at_ms', 'archived'}:
                parts.append(name)
            else:
                parts.append('substr(' + name + ',1,' + str(16384 if name == 'source' else 32768 if name == 'rollout_path' else 400) + ') AS ' + name)
        return ','.join(parts)

    def _refresh(self):
        if self.clock() - self.checked < 3:
            return
        self.checked, self.database, self.rows, self.direct, self.unavailable = self.clock(), None, {}, {}, False
        for path in self._databases():
            try:
                with closing(sqlite3.connect(path.as_uri() + '?mode=ro', uri=True, timeout=.15)) as connection:
                    connection.row_factory = sqlite3.Row
                    columns = self._columns(connection)
                    if 'id' not in columns:
                        continue
                    where = []
                    if 'source' in columns:
                        where.append("source LIKE '%subagent%'")
                    if 'thread_source' in columns:
                        where.append("thread_source = 'subagent'")
                    if 'attached_thread_parent_id' in columns:
                        where.append("COALESCE(attached_thread_parent_id,'') <> ''")
                    query = 'SELECT ' + self._select(columns) + ' FROM threads WHERE ' + (' OR '.join(where) or '0') + ' ORDER BY id LIMIT ?'
                    records = connection.execute(query, (MAX_ROWS + 1,)).fetchall()
                    if len(records) > MAX_ROWS:
                        self.unavailable = True
                        return  # Never present an arbitrary partial graph.
                    self.rows = {value['id']: value for row in records if (value := _normalize(dict(row))) and value['is_agent']}
                    self.database = path
                    return
            except (OSError, ValueError, sqlite3.Error):
                continue

    def _metadata(self, thread_id):
        if thread_id in self.rows:
            return dict(self.rows[thread_id])
        if thread_id in self.direct:
            value = self.direct[thread_id]
            return dict(value) if value else None
        if self.database:
            try:
                with closing(sqlite3.connect(self.database.as_uri() + '?mode=ro', uri=True, timeout=.15)) as connection:
                    connection.row_factory = sqlite3.Row
                    columns = self._columns(connection)
                    row = connection.execute('SELECT ' + self._select(columns) + ' FROM threads WHERE id=? LIMIT 1', (thread_id,)).fetchone()
                    value = _normalize(dict(row)) if row else None
                    self.direct[thread_id] = value
                    return dict(value) if value else None
            except (OSError, ValueError, sqlite3.Error):
                pass
        return None

    def metadata(self, thread_id):
        if not _identifier(thread_id):
            return None
        with self.lock:
            self._refresh()
            return self._metadata(thread_id)

    def metadata_many(self, thread_ids):
        """One bounded lookup for request-history names, including ordinary chats."""
        identifiers = sorted({value for value in thread_ids if _identifier(value)})
        with self.lock:
            self._refresh()
            missing = [value for value in identifiers if value not in self.rows and value not in self.direct]
            if missing and self.database:
                try:
                    with closing(sqlite3.connect(self.database.as_uri() + '?mode=ro', uri=True, timeout=.15)) as connection:
                        connection.row_factory = sqlite3.Row
                        fields = self._select(self._columns(connection))
                        for start in range(0, len(missing), 250):
                            batch = missing[start:start+250]
                            records = connection.execute('SELECT ' + fields + ' FROM threads WHERE id IN (' +
                                                         ','.join('?' for _ in batch) + ')', batch).fetchall()
                            found = {value['id']: value for row in records if (value := _normalize(dict(row)))}
                            self.direct.update({identifier: found.get(identifier) for identifier in batch})
                except (OSError, ValueError, sqlite3.Error):
                    pass
            return {identifier: dict(value) for identifier in identifiers
                    if (value := self.rows.get(identifier) or self.direct.get(identifier))}

    def snapshot(self, thread_id, monitor_rows=()):
        if not _identifier(thread_id):
            return None
        with self.lock:
            self._refresh()
            if self.unavailable:
                raise ValueError('Danh sách agent vượt giới hạn đọc an toàn')
            records = {key: dict(row) for key, row in self.rows.items()}
            selected = self._metadata(thread_id)
            live = {}
            for source in monitor_rows:
                if not isinstance(source, dict) or not _identifier(source.get('id')):
                    continue
                live[source['id']] = source
                value = _normalize(source)
                if source['id'] == thread_id and selected is None:
                    selected = value
                if value and value['is_agent']:
                    if value['id'] not in records:
                        records[value['id']] = value
                    else:
                        for key in ('name', 'title', 'originator'):
                            if not records[value['id']].get(key) and value.get(key):
                                records[value['id']][key] = value[key]
            children = defaultdict(list)
            for value in records.values():
                if value['parent_id']:
                    children[value['parent_id']].append(value)
            if selected is None and thread_id not in children:
                return None
            for values in children.values():
                values.sort(key=lambda value: (-value['updated_at'], value['id']))
            queue = deque((value, 1) for value in children[thread_id])
            agents, seen, truncated = [], {thread_id}, False
            while queue:
                row, depth = queue.popleft()
                if row['id'] in seen:
                    truncated = True
                    continue
                seen.add(row['id'])
                if len(agents) >= MAX_AGENTS:
                    truncated = True
                    break
                current = live.get(row['id'], {})
                status = 'archived' if row['archived'] else current.get('status', 'unknown')
                if status not in {'running', 'idle', 'done', 'stopped', 'loading', 'disconnected', 'waiting', 'archived'}:
                    status = 'unknown'
                agents.append({key: row[key] for key in ('id', 'parent_id', 'name', 'native_name', 'agent_path', 'role', 'title', 'updated_at')} | {'depth': depth, 'status': status})
                descendants = children[row['id']]
                if depth < MAX_DEPTH:
                    queue.extend((child, depth + 1) for child in descendants)
                elif descendants:
                    truncated = True
            result = {'thread_id': thread_id, 'agents': agents, 'truncated': truncated}
            if selected and selected['parent_id']:
                parent = self._metadata(selected['parent_id']) or live.get(selected['parent_id'])
                result['parent'] = {'id': selected['parent_id'], 'title': _text((parent or {}).get('title'))}
            return result
