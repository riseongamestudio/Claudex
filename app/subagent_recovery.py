"""Durable, once-only notification of failed subagents to their verified parent."""
from contextlib import contextmanager
import hashlib
import json
from pathlib import Path
import sqlite3
import threading
import time
import uuid


class SubagentRecovery:
    """Route a failed worker to its parent once, never retry the delivery silently."""
    def __init__(self, path, monitor, external, agent_threads, is_subagent):
        self.path = Path(path)
        self.path.parent.mkdir(parents=True, exist_ok=True)
        self.monitor, self.external, self.agent_threads = monitor, external, agent_threads
        self.is_subagent = is_subagent
        self.stop_event = threading.Event()
        self.thread = None
        self.lock = threading.Lock()
        with self._db() as db:
            db.execute("""CREATE TABLE IF NOT EXISTS events(
                event_key TEXT PRIMARY KEY, worker_id TEXT NOT NULL, parent_id TEXT NOT NULL,
                turn_id TEXT NOT NULL, state TEXT NOT NULL, operation_id TEXT NOT NULL,
                reason TEXT NOT NULL, updated_at REAL NOT NULL)""")

    @contextmanager
    def _db(self):
        db = sqlite3.connect(str(self.path), timeout=5)
        db.row_factory = sqlite3.Row
        try:
            yield db
            db.commit()
        finally:
            db.close()

    def _event_key(self, worker_id, turn_id, error):
        raw = json.dumps([worker_id, turn_id, error.get('at'), error.get('code'), error.get('message')],
                         ensure_ascii=False, sort_keys=True, separators=(',', ':'))
        return hashlib.sha256(raw.encode('utf-8')).hexdigest()

    def _already_seen(self, key):
        with self._db() as db:
            return db.execute('SELECT 1 FROM events WHERE event_key=?', (key,)).fetchone() is not None

    def _record(self, key, worker_id, parent_id, turn_id, state, operation_id, reason, now):
        with self._db() as db:
            db.execute('INSERT OR REPLACE INTO events VALUES (?,?,?,?,?,?,?,?)',
                       (key, worker_id, parent_id, turn_id, state, operation_id, reason[:1000], now))

    def tick(self):
        features = self.external.relay.features()
        if features.get('alive') is not True or features.get('human_messages') is not True:
            return
        with self.monitor.lock:
            sessions = list(self.monitor.files.values())
        for session in sessions:
            if not self.is_subagent(session) or session.turn_status != 'failed' or not session.current_turn_id:
                continue
            error = dict(session.turn_error or {})
            key = self._event_key(session.id, session.current_turn_id, error)
            if self._already_seen(key):
                continue
            parent_id = ''
            try:
                child, parent_id, parent = self.external._agent_parent(session.id)
                if parent.get('desktop') is not True or self.is_subagent(parent):
                    continue
                operation_id = str(uuid.uuid4())
                text = (f"Worker agent {child.get('agent_name') or child.get('title') or session.id[:8]} "
                        f"đã dừng lỗi ở lượt {session.current_turn_id}. "
                        "Hãy tiếp tục goal hiện tại hoặc tạo worker thay thế; không gửi lại cùng worker mù. "
                        f"Mã sự kiện: {key[:16]}")
                # Inform the verified parent only. The parent decides whether
                # to resume its goal or create a replacement worker.
                result = self.external.relay.send_message(parent_id, text, operation_id, resume_goal=False)
                state = 'accepted' if result.get('accepted') is True else 'uncertain'
                reason = 'parent_notified' if state == 'accepted' else 'parent_delivery_uncertain'
            except Exception as exc:
                state, reason, operation_id = 'rejected', str(exc), ''
            self._record(key, session.id, parent_id,
                         session.current_turn_id, state, operation_id, reason, time.time())

    def start(self, interval=2.0):
        if self.thread and self.thread.is_alive():
            return False
        def run():
            while not self.stop_event.is_set():
                try:
                    with self.lock:
                        self.tick()
                except Exception:
                    pass
                self.stop_event.wait(interval)
        self.stop_event.clear()
        self.thread = threading.Thread(target=run, name='cockdex-subagent-recovery', daemon=True)
        self.thread.start()
        return True

    def stop(self, timeout=2):
        self.stop_event.set()
        if self.thread and self.thread is not threading.current_thread():
            self.thread.join(timeout)
        return not self.thread or not self.thread.is_alive()
