"""Bind automatic recovery to existing native Desktop chats, never a bridge carrier."""
import time


class DesktopWatchdogAdapter:
    def __init__(self, monitor, external, agents, desktop_catalog, session_root, is_desktop, is_agent):
        self.monitor, self.external, self.agents = monitor, external, agents
        self.catalog, self.root = desktop_catalog, session_root
        self.is_desktop, self.is_agent = is_desktop, is_agent

    def read_candidates(self):
        features = self.external.relay.features()
        # Recovery only needs the durable human-message route.  Native
        # read/models/goal controls are optional in some Codex releases and
        # must not disable retry of a failed turn.
        if features.get('alive') is not True or not features.get('human_messages'):
            raise RuntimeError('Kết nối khôi phục Desktop chưa sẵn sàng')
        epoch = features.get('epoch')
        if not epoch:
            raise RuntimeError('Chưa xác định kết nối Desktop')
        with self.monitor.lock:
            rows = []
            for session in self.monitor.files.values():
                if not session.caught_up or not self.is_desktop(session) or self.is_agent(session):
                    continue
                error = dict(session.turn_error or {})
                active = bool(session.active_turns or session.unkeyed_active)
                if not active and session.turn_status != 'failed':
                    continue
                if not session.current_turn_id:
                    continue
                live = session.live('running') if active else {}
                rows.append({'owner_id': epoch, 'thread_id': session.id, 'turn_id': session.current_turn_id,
                             'status': 'running' if active else 'failed', 'source': 'desktop', 'is_subagent': False,
                             'ended_at': error.get('at', 0), 'last_activity_at': session.last_event,
                             'pending_tool_count': len(live.get('pending_calls', [])), 'pending_approval': False,
                             'error': error, 'title': session.title})
        pending = self.external.relay.pending().get('pending', [])
        blocked = {item.get('thread_id') for item in pending if item.get('state', 'pending') == 'pending'}
        names = self.catalog(self.root, tuple(sorted({row['thread_id'] for row in rows})), int(time.time() // 3))
        for row in rows:
            row['pending_approval'] = row['thread_id'] in blocked
            row['title'] = names.get(row['thread_id'], {}).get('name') or row['title']
        return rows

    def send(self, candidate, operation_id):
        """Check the exact failed turn immediately before the existing durable sender."""
        features = self.external.relay.features()
        if features.get('alive') is not True or features.get('epoch') != candidate['owner_id']:
            return {'state': 'rejected', 'reason': 'Kết nối Desktop đã thay đổi; chưa gửi'}
        target = candidate['thread_id']
        metadata = self.external.metadata(target)
        if not metadata or not metadata.get('desktop') or metadata.get('source') == 'subagent' or metadata.get('is_agent'):
            return {'state': 'rejected', 'reason': 'Không phải chat Desktop gốc; chưa gửi'}
        controls_available = features.get('native_chat_controls') is True
        if controls_available:
            state = self.external.relay.chat_controls_read(target, candidate['owner_id'])
        else:
            import sqlite3
            from contextlib import closing
            path = self.root.resolve() / 'goals_1.sqlite'
            try:
                with closing(sqlite3.connect(path.as_uri() + '?mode=ro', uri=True, timeout=1)) as db:
                    row = db.execute('SELECT status FROM thread_goals WHERE thread_id=?', (target,)).fetchone()
            except sqlite3.Error:
                return {'state': 'rejected', 'reason': 'goal_state_unavailable'}
            state = {'thread_id': target, 'epoch': candidate['owner_id'],
                     'goal': {'threadId': target, 'status': row[0]} if row else None}
        resume = state.get('resume', {})
        same_turn = resume.get('turn_id') == candidate['turn_id']
        # Native Resume hides its turn ID while an active goal manages the
        # conversation. The admitted, fully caught-up source can still prove
        # which failed turn is current without changing or clearing that goal.
        if not controls_available or (not same_turn and resume.get('reason') in {'goal_active', 'not_loaded'}):
            with self.monitor.lock:
                current = next((s for s in self.monitor.files.values() if s.id == target), None)
                if current is not None:
                    stat = current.path.stat()
                    same_turn = (current.caught_up and current.offset == stat.st_size
                        and current.identity == (stat.st_dev, stat.st_ino)
                        and current.mtime == stat.st_mtime and current.current_turn_id == candidate['turn_id']
                        and current.turn_status == 'failed' and not current.active_turns and not current.unkeyed_active
                        and (current.turn_error or {}).get('at') == candidate.get('ended_at'))
        if (state.get('thread_id') != target or state.get('epoch') != candidate['owner_id']
                or controls_available and state.get('status', {}).get('type') not in {'idle', 'systemError', 'error', 'failed'}
                or not same_turn):
            return {'state': 'rejected', 'reason': 'failed_turn_changed'}
        goal = state.get('goal')
        if goal is not None and (not isinstance(goal, dict) or goal.get('threadId', target) != target):
            return {'state': 'rejected', 'reason': 'Goal không thuộc chat đang khôi phục; chưa gửi'}
        if goal is not None and goal.get('status') not in {'active', 'complete', 'blocked', 'usage_limited', 'usageLimited'}:
            return {'state': 'rejected', 'reason': 'goal_not_resumable'}
        resume_goal = goal is not None and goal['status'] != 'complete'
        if any(item.get('state', 'pending') == 'pending' for item in self.external.relay.pending(target).get('pending', [])):
            return {'state': 'rejected', 'reason': 'Chat đang chờ trả lời hoặc duyệt; chưa gửi'}
        result = self.external.perform({'action': 'send', 'transport': 'desktop-native',
                                        'thread_id': target, 'operation_id': operation_id,
                                        'text': 'Tiếp tục công việc đang dở từ checkpoint hiện tại.',
                                        'resume_goal': resume_goal})
        return {'state': 'accepted' if result.get('accepted') is True else 'uncertain',
                'reason': 'Đã gửi yêu cầu tiếp tục qua kết nối Desktop gốc' if result.get('accepted') else 'Chưa xác định kết quả'}
