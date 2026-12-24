"""Durable, callback-driven recovery of failed Desktop turns.

The caller owns discovery and native dispatch. ``send(candidate, operation_id)``
must freshly verify the exact owner, thread, failed turn and idle/no-approval
state immediately before dispatch. It must return accepted, rejected or
uncertain; accepted means native admission, never task completion. This module
does not import a bridge, run a CLI, interrupt work or change a model/account.
"""
from datetime import datetime, timedelta, timezone
import copy
import hashlib
import json
import math
from pathlib import Path
import re
import sqlite3
import threading
import time
import uuid

FRESH_SECONDS = 30 * 60
MODEL_STALL_SECONDS = 40 * 60
TOOL_STALL_SECONDS = 45 * 60
QUOTA_FALLBACK_SECONDS = 600
LOCAL_ZONE = timezone(timedelta(hours=7))
TERMINAL_STATES = frozenset({'accepted', 'rejected', 'uncertain'})
_QUOTA = {'usagelimitexceeded', 'usagelimit', 'quotaexceeded',
          'ratelimitexceeded', 'ratelimit', 'routeratelimitexceeded'}
_TRANSIENT = {'serveroverloaded', 'serverisoverloaded', 'policycapacityunavailable',
              'internalservererror', 'httpconnectionfailed', 'responsestreamconnectionfailed',
              'responsestreamdisconnected', 'responsetoomanyfailedattempts',
              'upstreamerror', 'networkerror', 'connectiontimeout', 'requesttimeout',
              'networkrecoveryexhausted', 'upstreamunavailable'}
_DENIED = {'blocked', 'cancelled', 'canceled', 'interrupted', 'aborted', 'usercancelled',
           'usercanceled', 'permissiondenied', 'approvalrequired', 'authfailed',
           'authenticationerror', 'unauthorized', 'forbidden', 'contextwindowexceeded',
           'invalidrequest', 'badrequest', 'apikeyspendlimitexceeded',
           'projectspendlimitexceeded', 'organizationspendlimitexceeded'}


def _number(value):
    return float(value) if type(value) in (int, float) and math.isfinite(value) else None


def _identifier(value):
    return isinstance(value, str) and 0 < len(value) <= 256 and '\0' not in value


def _code(value):
    if isinstance(value, dict) and len(value) == 1:
        value = next(iter(value))
    return re.sub('[^a-z0-9]', '', value.casefold()) if isinstance(value, str) else ''


def failure_kind(error):
    """Only known runtime failures qualify; unknown/tool/approval failures do not."""
    if not isinstance(error, dict):
        return None
    code = _code(error.get('code') or error.get('codexErrorInfo') or error.get('codex_error_info'))
    message = error.get('message', '')
    message = message[:8000] if isinstance(message, str) else ''
    if (code in _DENIED or re.search(r'\b(?:approval required|permission denied|authentication failed|'
            r'unauthorized|forbidden|cancelled by user|canceled by user|billing|payment required)\b', message, re.I)):
        return None
    if code in _QUOTA:
        return 'quota'
    if code in _TRANSIENT:
        return 'transient'
    if code in {'other', 'nativeerror', ''}:
        if re.search(r"\b(?:you['’]ve hit your usage limit|usage limit reached|rate limit exceeded|quota exceeded)\b", message, re.I):
            return 'quota'
        if re.search(r'\b(?:selected model is at capacity|unexpected status 504 gateway timeout|servers are currently overloaded|model is temporarily unavailable|'
                r'server is overloaded|connection (?:reset|timed out)|network connection failed|'
                r'stream disconnected|upstream .*?(?:retry|timeout|overload)|'
                r'retries? .*?upstream .*?(?:stopped|exhausted))\b', message, re.I):
            return 'transient'
    return None


def retry_at(ended_at, error):
    """Quota reset uses authoritative Unix seconds or the displayed +07 clock."""
    kind = failure_kind(error)
    if kind is None:
        return None
    if kind != 'quota':
        return ended_at
    reset = _number(error.get('reset_at'))
    if reset is not None and reset > 0:
        return max(ended_at, reset) + 60
    message = error.get('message', '')
    match = re.search(r'\bTry again at (\d{1,2}):(\d\d)\s*([AP])M\b', message, re.I)
    if match and 1 <= int(match[1]) <= 12 and 0 <= int(match[2]) <= 59:
        hour = int(match[1]) % 12 + (12 if match[3].upper() == 'P' else 0)
        target = datetime.fromtimestamp(ended_at, LOCAL_ZONE).replace(
            hour=hour, minute=int(match[2]), second=0, microsecond=0)
        if target.timestamp() <= ended_at:
            target += timedelta(days=1)
        return target.timestamp() + 60
    return ended_at + QUOTA_FALLBACK_SECONDS


def _candidate(raw):
    if not isinstance(raw, dict):
        return None
    if (not all(_identifier(raw.get(key)) for key in ('owner_id', 'thread_id', 'turn_id'))
            or raw.get('source') != 'desktop' or raw.get('is_subagent') is not False
            or raw.get('pending_approval') is not False
            or type(raw.get('pending_tool_count')) is not int or raw['pending_tool_count'] < 0):
        return None
    ended, last = _number(raw.get('ended_at')), _number(raw.get('last_activity_at'))
    if last is None or last <= 0:
        return None
    candidate = copy.deepcopy(raw)
    candidate['last_activity_at'] = last
    if raw.get('status') == 'failed' and ended is not None and ended > 0:
        if raw['pending_tool_count'] or last > ended or failure_kind(raw.get('error')) is None:
            return None
        candidate['ended_at'] = ended
        return candidate
    if raw.get('status') in {'running', 'inProgress'}:
        return candidate
    return None


def operation_key(candidate):
    # Owner is retained separately. A Desktop epoch change must not repeat the
    # same failed turn, including a send whose response was lost before restart.
    raw = json.dumps([candidate['thread_id'], candidate['turn_id'], candidate['ended_at']], separators=(',', ':'))
    return hashlib.sha256(raw.encode('utf-8')).hexdigest()


class Watchdog:
    def __init__(self, ledger_path, read_candidates, send, alert, *, enabled=None,
                 interval=60, clock=time.time, repair=None):
        self.path = Path(ledger_path)
        self.path.parent.mkdir(parents=True, exist_ok=True)
        self.read_candidates, self.send, self.alert = read_candidates, send, alert
        self.clock, self.interval = clock, max(1, float(interval))
        self.repair = repair
        self._stop = threading.Event()
        self._thread = None
        self._tick_lock = threading.Lock()
        self._lifecycle_lock = threading.Lock()
        self.last_checked_at = None
        self.last_error = None
        with self._db() as db:
            db.executescript('''
                CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                CREATE TABLE IF NOT EXISTS operations (
                    event_key TEXT PRIMARY KEY, operation_id TEXT NOT NULL UNIQUE,
                    owner_id TEXT NOT NULL, thread_id TEXT NOT NULL, turn_id TEXT NOT NULL,
                    ended_at REAL NOT NULL, due_at REAL NOT NULL, kind TEXT NOT NULL,
                    state TEXT NOT NULL, created_at REAL NOT NULL, updated_at REAL NOT NULL,
                    reason TEXT NOT NULL DEFAULT '');
                CREATE TABLE IF NOT EXISTS alerts (event_key TEXT PRIMARY KEY, created_at REAL NOT NULL);
            ''')
            if 'payload_json' not in {row[1] for row in db.execute('PRAGMA table_info(alerts)')}:
                db.execute("ALTER TABLE alerts ADD COLUMN payload_json TEXT NOT NULL DEFAULT '{}'")
            db.execute("INSERT OR IGNORE INTO settings VALUES ('enabled', 'true')")
            if enabled is not None:
                if type(enabled) is not bool:
                    raise ValueError('enabled must be a boolean')
                db.execute("UPDATE settings SET value=? WHERE key='enabled'", (json.dumps(enabled),))
            # A prior dispatch cannot be repeated even if its final receipt was
            # lost. No automatic resend or conversion back to queued exists.
            db.execute("UPDATE operations SET state='uncertain', reason='process_restarted_after_submit' WHERE state='submitted'")

    def _db(self):
        db = sqlite3.connect(str(self.path), timeout=5)
        db.row_factory = sqlite3.Row
        db.execute('PRAGMA journal_mode=WAL')
        db.execute('PRAGMA synchronous=FULL')
        return closing_transaction(db)

    def set_enabled(self, enabled):
        if type(enabled) is not bool:
            raise ValueError('enabled must be a boolean')
        with self._db() as db:
            db.execute("UPDATE settings SET value=? WHERE key='enabled'", (json.dumps(enabled),))

    def status(self):
        with self._db() as db:
            enabled = db.execute("SELECT value FROM settings WHERE key='enabled'").fetchone()[0] == 'true'
            counts = dict(db.execute('SELECT state, COUNT(*) FROM operations GROUP BY state').fetchall())
            latest = db.execute('SELECT operation_id, thread_id, state, reason, updated_at FROM operations '
                                'WHERE state <> ? ORDER BY updated_at DESC LIMIT 1', ('queued',)).fetchone()
            alerts = db.execute('SELECT COUNT(*) FROM alerts').fetchone()[0]
            last_alert = db.execute("SELECT created_at, payload_json FROM alerts WHERE payload_json <> '{}' "
                                   'ORDER BY created_at DESC, rowid DESC LIMIT 1').fetchone()
            alert_payload = json.loads(last_alert['payload_json']) if last_alert else None
            if alert_payload:
                alert_payload['at'] = last_alert['created_at']
        return {'enabled': enabled, 'running': bool(self._thread and self._thread.is_alive()),
                'last_checked_at': self.last_checked_at, 'last_error': self.last_error, 'operations': counts,
                'last_dispatch': dict(latest) if latest else None, 'alerts_total': alerts,
                'last_alert': alert_payload}

    def _alert_once(self, key, payload, now):
        payload = {name: payload[name] for name in ('kind', 'thread_id', 'turn_id', 'idle_seconds')}
        with self._db() as db:
            changed = db.execute('INSERT OR IGNORE INTO alerts (event_key, created_at, payload_json) VALUES (?, ?, ?)',
                                 (key, now, json.dumps(payload, separators=(',', ':')))).rowcount
        if changed:
            self.alert(payload)

    def tick(self):
        if not self._tick_lock.acquire(blocking=False):
            return
        try:
            if not self.status()['enabled'] or self._stop.is_set():
                return
            now = self.clock()
            if self.repair is not None:
                try:
                    self.repair()
                except Exception:
                    pass
            rows = self.read_candidates()
            if not isinstance(rows, (list, tuple)) or len(rows) > 10000:
                raise ValueError('Invalid bounded Desktop candidate inventory')
            self.last_checked_at, self.last_error = now, None
            with self._db() as db:
                db.execute("UPDATE operations SET state='rejected', reason='retry_window_expired', updated_at=? "
                           "WHERE state='queued' AND due_at + ? <= ?", (now, FRESH_SECONDS, now))
            for raw in rows:
                candidate = _candidate(raw)
                if self._stop.is_set() or not self.status()['enabled']:
                    break
                if candidate is None:
                    continue
                if candidate['status'] in {'running', 'inProgress'}:
                    limit = TOOL_STALL_SECONDS if candidate['pending_tool_count'] else MODEL_STALL_SECONDS
                    idle = now - candidate['last_activity_at']
                    if idle >= limit:
                        key = 'stall:' + hashlib.sha256(json.dumps([candidate['owner_id'], candidate['thread_id'],
                            candidate['turn_id'], candidate['last_activity_at']], separators=(',', ':')).encode()).hexdigest()
                        self._alert_once(key, {'kind': 'tool_stall' if candidate['pending_tool_count'] else 'model_stall',
                            'thread_id': candidate['thread_id'], 'turn_id': candidate['turn_id'],
                            'idle_seconds': int(idle)}, now)
                    continue
                due = retry_at(candidate['ended_at'], candidate['error'])
                if candidate['ended_at'] > now or due is None or now >= due + FRESH_SECONDS:
                    continue
                key = operation_key(candidate)
                with self._db() as db:
                    db.execute('INSERT OR IGNORE INTO operations VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)',
                        (key, str(uuid.uuid4()), candidate['owner_id'], candidate['thread_id'], candidate['turn_id'],
                         candidate['ended_at'], due, failure_kind(candidate['error']), 'queued', now, now, ''))
                    op = dict(db.execute('SELECT * FROM operations WHERE event_key=?', (key,)).fetchone())
                    if op['owner_id'] != candidate['owner_id'] and op['state'] == 'queued':
                        db.execute("UPDATE operations SET state='rejected', reason='owner_changed', updated_at=? WHERE event_key=?", (now, key))
                        continue
                    if op['state'] != 'queued' or now < op['due_at']:
                        continue
                    if db.execute("UPDATE operations SET state='submitted', updated_at=? WHERE event_key=? AND state='queued'",
                                  (now, key)).rowcount != 1:
                        continue
                try:
                    # The callback performs the final native preflight. Do not
                    # treat an exception or missing receipt as a safe rejection.
                    result = self.send(copy.deepcopy(candidate), op['operation_id'])
                    state = result.get('state') if isinstance(result, dict) else None
                    state = state if state in TERMINAL_STATES else 'uncertain'
                    reason = result.get('reason', '') if isinstance(result, dict) else 'invalid_receipt'
                    reason = reason if isinstance(reason, str) and re.fullmatch(r'[a-zA-Z0-9_.:-]{0,160}', reason) else 'dispatch_outcome'
                    if isinstance(result, dict):
                        mismatched = any(result.get(field) not in (None, expected) for field, expected in (
                            ('operation_id', op['operation_id']), ('thread_id', candidate['thread_id']),
                            ('turn_id', candidate['turn_id']), ('owner_id', candidate['owner_id'])))
                        if mismatched or state == 'rejected' and result.get('may_have_sent') is True:
                            state, reason = 'uncertain', 'receipt_identity_mismatch' if mismatched else 'dispatch_may_have_sent'
                except Exception:
                    state, reason = 'uncertain', 'dispatch_exception'
                with self._db() as db:
                    db.execute('UPDATE operations SET state=?, reason=?, updated_at=? WHERE event_key=?',
                               (state, reason, self.clock(), key))
        except Exception as error:
            # Do not put exception text or model content in UI/logging.
            self.last_error = type(error).__name__
        finally:
            self._tick_lock.release()

    def start(self):
        with self._lifecycle_lock:
            if self._thread and self._thread.is_alive():
                return False
            self._stop.clear()
            self._thread = threading.Thread(target=self._run, name='cockdex-watchdog', daemon=True)
            self._thread.start()
            return True

    def _run(self):
        while not self._stop.is_set():
            self.tick()
            self._stop.wait(self.interval)

    def stop(self, timeout=5):
        self._stop.set()
        thread = self._thread
        if thread and thread is not threading.current_thread():
            thread.join(max(0, timeout))
        return not bool(thread and thread.is_alive())


class closing_transaction:
    """Commit before closing; sqlite3.Connection's own context leaves it open."""
    def __init__(self, connection):
        self.connection = connection

    def __enter__(self):
        return self.connection

    def __exit__(self, kind, value, traceback):
        try:
            if kind is None:
                self.connection.commit()
            else:
                self.connection.rollback()
        finally:
            self.connection.close()
