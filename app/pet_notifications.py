"""Small persistent activity/read ledger. No transcript bodies are stored."""
import hashlib
import json
import os
from pathlib import Path
import tempfile
import threading
import time


class ActivityLedger:
    def __init__(self, folder):
        self.path = Path(folder) / 'pet-notifications.json'
        self.lock = threading.RLock()
        self.rows = {}
        try:
            if self.path.stat().st_size <= 512 * 1024:
                data = json.loads(self.path.read_text(encoding='utf-8'))
                if data.get('version') == 1 and isinstance(data.get('rows'), dict):
                    self.rows = {key: value for key, value in data['rows'].items()
                                 if isinstance(value, dict) and isinstance(value.get('marker'), str)}
        except (OSError, ValueError, TypeError, AttributeError):
            pass

    def observe(self, threads, now=None):
        now = time.time() if now is None else now
        activity, changed = [], False
        with self.lock:
            for item in threads:
                key, status = item['id'], item.get('status')
                prior = self.rows.get(key, {})
                stage = ('needs_attention' if item.get('request_marker') else
                         'blocked' if status in {'failed', 'error', 'blocked', 'cancelled'} else
                         'running' if status == 'running' else
                         'ready' if status in {'idle', 'done'} and
                         (prior.get('stage') in {'running', 'ready'} or
                          status == 'done' and now - item.get('last_activity', 0) <= 1800) else None)
                if not stage:
                    continue
                revision = str(item.get('request_marker') or item.get('revision') or item.get('last_activity') or '')
                marker = hashlib.sha256((key + '\n' + stage + '\n' + revision).encode()).hexdigest()[:24]
                # The same completion remains the same event after a restart.
                unread = stage != 'running' and not (prior.get('marker') == marker and prior.get('read'))
                row = {'stage': stage, 'marker': marker, 'read': not unread, 'revision': revision,
                       'title': str(item.get('title') or 'Chat')[:120], 'at': prior.get('at', now) if prior.get('marker') == marker else now}
                if row != prior:
                    self.rows[key] = row
                    changed = True
                activity.append({'id': key, 'title': row['title'], 'status': stage, 'marker': marker, 'unread': unread})
            if changed:
                self.rows = dict(sorted(self.rows.items(), key=lambda pair: pair[1].get('at', 0), reverse=True)[:500])
                self._save()
        rank = {'needs_attention': 0, 'blocked': 1, 'ready': 2, 'running': 3}
        activity.sort(key=lambda row: (rank[row['status']], not row['unread'], row['title'].casefold(), row['id']))
        return activity[:64]

    def read(self, thread_id, marker=None, revision=None):
        with self.lock:
            row = self.rows.get(thread_id)
            if not row or marker is not None and row['marker'] != marker:
                return False
            if revision is not None and row.get('revision') != str(revision):
                return False
            if not row.get('read'):
                row['read'] = True
                self._save()
            return True

    def _save(self):
        self.path.parent.mkdir(parents=True, exist_ok=True)
        temporary = None
        try:
            with tempfile.NamedTemporaryFile(mode='w', encoding='utf-8', dir=self.path.parent,
                                             prefix='.pet-notice-', suffix='.tmp', delete=False) as output:
                temporary = output.name
                json.dump({'version': 1, 'rows': self.rows}, output, ensure_ascii=False, separators=(',', ':'))
            os.replace(temporary, self.path)
        finally:
            if temporary and os.path.exists(temporary):
                os.unlink(temporary)
