"""Human chat controls on the existing Desktop-owned native connection.

This module never creates an engine, alters approval policy, injects history or
interprets slash commands as ordinary chat messages. The HTTP caller must be
authenticated and bind an explicit human operation to the current owner epoch.
"""
from collections import OrderedDict
import copy
import hashlib
import json
import threading
import uuid


def _uuid(value):
    if not isinstance(value, str) or str(uuid.UUID(value)) != value:
        raise ValueError('Invalid exact thread/operation identity')
    return value


class NativeThreadControls:
    READ_METHODS = {'thread/read', 'thread/goal/get', 'model/list'}
    PRESERVED = ('modelProvider', 'cwd', 'approvalPolicy', 'approvalsReviewer', 'sandbox',
                 'serviceTier', 'disabledPluginIds')

    def __init__(self, owner, error):
        self.owner, self.error = owner, error
        self.lock = threading.RLock()
        self.actions = threading.Lock()
        self.observed = OrderedDict()
        self.operations = OrderedDict()

    def observe(self, method, params):
        """Only metadata from this owner's native notifications, bounded per chat."""
        if method not in {'thread/tokenUsage/updated', 'thread/settings/updated',
                          'thread/goal/updated', 'thread/goal/cleared', 'thread/compacted'} or not isinstance(params, dict):
            return
        try:
            target = _uuid(params.get('threadId'))
        except (ValueError, TypeError, AttributeError):
            return
        if len(json.dumps(params, ensure_ascii=False).encode()) > 128 * 1024:
            return
        if method == 'thread/compacted' and (not isinstance(params.get('turnId'), str)
                or not 1 <= len(params['turnId']) <= 256):
            return
        with self.lock:
            value = self.observed.setdefault(target, {})
            if method == 'thread/tokenUsage/updated' and isinstance(params.get('tokenUsage'), dict):
                usage = params['tokenUsage']
                last, total = usage.get('last'), usage.get('total')
                # Keep separate fields. Lifetime totals are never a context percentage.
                value['token_usage'] = {'last': copy.deepcopy(last), 'total': copy.deepcopy(total),
                                        'model_context_window': usage.get('modelContextWindow'),
                                        'turn_id': params.get('turnId'), 'source': 'native_notification'}
            elif method == 'thread/settings/updated' and isinstance(params.get('threadSettings'), dict):
                settings = params['threadSettings']
                value['settings'] = {key: copy.deepcopy(settings.get(key))
                                     for key in ('model', 'effort', 'modelProvider', 'serviceTier')}
            elif method == 'thread/goal/updated' and isinstance(params.get('goal'), dict):
                value['goal'] = copy.deepcopy(params['goal'])
            elif method == 'thread/goal/cleared':
                value['goal'] = None
            elif method == 'thread/compacted':
                if value.get('compaction', {}).get('turn_id') != params['turnId']:
                    self.compaction_sequence = getattr(self, 'compaction_sequence', 0) + 1
                    value['compaction'] = {'state': 'completed', 'turn_id': params['turnId'],
                                           'sequence': self.compaction_sequence,
                                           'source': 'native_notification'}
            self.observed.move_to_end(target)
            while len(self.observed) > 256:
                self.observed.popitem(last=False)

    def _bind(self, body):
        if not isinstance(body, dict) or body.get('epoch') != self.owner.epoch or not self.owner.alive:
            raise self.error('Kết nối Codex đã thay đổi. Tải lại trạng thái chat.', 409)
        try:
            return _uuid(body.get('thread_id'))
        except (ValueError, TypeError, AttributeError):
            raise self.error('Mã chat không hợp lệ.', 400) from None

    def _thread(self, target):
        result = self.owner.call_owner('thread/read', {'threadId': target, 'includeTurns': False})
        thread = result.get('thread') if isinstance(result, dict) else None
        if not isinstance(thread, dict) or thread.get('id') != target:
            raise self.error('Codex chưa xác nhận đúng phiên chat.', 409)
        return thread

    def read(self, body):
        target = self._bind(body)
        thread = self._thread(target)
        goal = self.owner.call_owner('thread/goal/get', {'threadId': target})
        if not isinstance(goal, dict) or 'goal' not in goal:
            raise self.error('Codex chưa trả trạng thái goal hợp lệ.', 409)
        value = goal['goal']
        if value is not None and (not isinstance(value, dict) or value.get('threadId') != target):
            raise self.error('Goal trả về không thuộc chat đã chọn.', 409)
        with self.lock:
            observed = copy.deepcopy(self.observed.get(target, {}))
        return {'thread_id': target, 'epoch': self.owner.epoch,
                'status': copy.deepcopy(thread.get('status')), 'model': thread.get('model'),
                'effort': thread.get('reasoningEffort'), 'model_provider': thread.get('modelProvider'),
                'goal': copy.deepcopy(value), 'observed': observed,
                'transport': 'desktop-owner-native', 'context_is_lifetime_total': False}

    def models(self, body):
        target = self._bind(body)
        thread = self._thread(target)
        result = self.owner.call_owner('model/list', {'limit': 100, 'includeHidden': False,
                                                      'modelProvider': thread.get('modelProvider')})
        rows = result.get('data') if isinstance(result, dict) else None
        if not isinstance(rows, list) or len(rows) > 100:
            raise self.error('Danh sách model chưa hợp lệ.', 409)
        models = []
        for row in rows:
            if not isinstance(row, dict) or row.get('hidden') or not isinstance(row.get('model'), str):
                continue
            efforts = row.get('supportedReasoningEfforts')
            if not isinstance(efforts, list):
                continue
            models.append({'id': row.get('id'), 'model': row['model'], 'name': row.get('displayName'),
                           'default_effort': row.get('defaultReasoningEffort'),
                           'efforts': [{'value': e['reasoningEffort'], 'description': e.get('description', '')}
                                       for e in efforts if isinstance(e, dict) and isinstance(e.get('reasoningEffort'), str)]})
        return {'thread_id': target, 'epoch': self.owner.epoch, 'models': models,
                'next_cursor': result.get('nextCursor')}

    def mutate(self, body):
        """No retries after a write. The caller also keeps a durable dispatch ledger."""
        target = self._bind(body)
        try:
            operation = _uuid(body.get('operation_id'))
        except (ValueError, TypeError, AttributeError):
            raise self.error('Mã thao tác không hợp lệ.', 400) from None
        if body.get('user_action') is not True:
            raise self.error('Thao tác này cần xuất phát từ lựa chọn của người dùng.', 400)
        action = body.get('action')
        allowed = {'epoch', 'thread_id', 'operation_id', 'user_action', 'action'}
        allowed |= {'objective', 'status', 'token_budget'} if action == 'goal_set' else set()
        allowed |= {'model', 'effort'} if action == 'configure' else set()
        if set(body) - allowed or action not in {'compact', 'goal_set', 'goal_clear', 'configure'}:
            raise self.error('Lệnh điều khiển chat không hợp lệ.', 400)
        params = {'threadId': target}
        if action == 'goal_set':
            if 'objective' in body:
                objective = body['objective']
                if not isinstance(objective, str) or not objective.strip() or len(objective) > 4000 or '\0' in objective:
                    raise self.error('Goal phải có từ 1 đến 4000 ký tự.', 400)
                params['objective'] = objective
            if 'status' in body:
                if body['status'] not in {'active', 'paused', 'complete'}:
                    raise self.error('Trạng thái goal không hợp lệ.', 400)
                params['status'] = body['status']
            if 'token_budget' in body:
                budget = body['token_budget']
                if budget is not None and (type(budget) is not int or budget <= 0 or budget > 10**12):
                    raise self.error('Giới hạn token phải là số nguyên dương.', 400)
                params['tokenBudget'] = budget
            if len(params) == 1:
                raise self.error('Chưa có thay đổi goal.', 400)
            params['origin'] = 'user'
        if action == 'goal_clear':
            params['origin'] = 'user'
        fingerprint = hashlib.sha256(json.dumps(body, sort_keys=True, ensure_ascii=False).encode()).hexdigest()
        with self.actions:
            self._bind(body)
            with self.lock:
                previous = self.operations.get(operation)
                if previous:
                    if previous['fingerprint'] != fingerprint:
                        raise self.error('Mã thao tác đã được dùng với nội dung khác.', 409)
                    return copy.deepcopy(previous['result'])
                if len(self.operations) >= 512:
                    raise self.error('Nhật ký thao tác của kết nối đã đầy; không gửi thêm lệnh để tránh lặp thao tác cũ.', 503)
            thread = self._thread(target)
            state = thread.get('status', {})
            if action == 'compact' and isinstance(state, dict) and state.get('type') == 'active':
                raise self.error('Chờ lượt đang chạy kết thúc trước khi compact.', 409)
            if action == 'configure':
                if not isinstance(state, dict) or state.get('type') not in {'idle', 'active'}:
                    raise self.error('Chat chưa có phiên đang được Codex nạp. Kết nối chat trước khi đổi model.', 409)
                model, effort = body.get('model'), body.get('effort')
                if not isinstance(model, str) or not isinstance(effort, str):
                    raise self.error('Model và effort chưa hợp lệ.', 400)
                model_row = next((row for row in self.models(body)['models'] if row['model'] == model), None)
                if not model_row or effort not in {e['value'] for e in model_row['efforts']}:
                    raise self.error('Model hoặc effort không nằm trong danh sách Codex hỗ trợ.', 400)
                params = {'threadId': target, 'model': model, 'effort': effort}
            methods = {'compact': 'thread/compact/start', 'goal_set': 'thread/goal/set',
                       'goal_clear': 'thread/goal/clear', 'configure': 'thread/settings/update'}
            result = {'operation_id': operation, 'thread_id': target, 'epoch': self.owner.epoch,
                      'state': 'uncertain', 'action': action, 'retry_safe': False}
            with self.lock:
                if action == 'compact':
                    result['compaction_baseline'] = self.observed.get(target, {}).get('compaction', {}).get('sequence', 0)
                self.operations[operation] = {'fingerprint': fingerprint, 'result': copy.deepcopy(result)}
            try:
                if action == 'configure':
                    # Resume can load native state. Reserve the operation before
                    # this baseline request too, not only before the override.
                    baseline = self.owner.call_owner('thread/resume', {'threadId': target, 'excludeTurns': True})
                    if (not isinstance(baseline, dict) or not isinstance(baseline.get('thread'), dict)
                            or baseline['thread'].get('id') != target
                            or any(key not in baseline or baseline[key] is None for key in self.PRESERVED[:5])
                            or baseline.get('modelProvider') != thread.get('modelProvider')):
                        raise self.error('Chưa xác minh cấu hình gốc của chat.', 409)
                native = self.owner.call_owner(methods[action], params)
                if action == 'configure':
                    # Loaded-thread resume overrides are deliberately ignored
                    # by Codex. The settings-only API changes subsequent turns;
                    # an unchanged resume then reads back effective rights.
                    native = self.owner.call_owner('thread/resume', {'threadId': target, 'excludeTurns': True})
                    if (not isinstance(native, dict) or native.get('model') != model or native.get('reasoningEffort') != effort
                            or not isinstance(native.get('thread'), dict) or native['thread'].get('id') != target
                            or any(native.get(key) != baseline.get(key) for key in self.PRESERVED)
                            or ('activePermissionProfile' in native) != ('activePermissionProfile' in baseline)
                            or native.get('activePermissionProfile') != baseline.get('activePermissionProfile')):
                        raise self.error('Codex chưa xác nhận cấu hình đã chọn và các quyền được giữ nguyên.', 504)
                if action == 'goal_set':
                    goal = native.get('goal') if isinstance(native, dict) else None
                    if (not isinstance(goal, dict) or goal.get('threadId') != target
                            or any(goal.get(key) != params[key] for key in ('objective', 'status', 'tokenBudget') if key in params)):
                        raise self.error('Codex chưa xác nhận nội dung goal của đúng chat.', 504)
                if action == 'goal_clear' and (not isinstance(native, dict) or type(native.get('cleared')) is not bool):
                    raise self.error('Codex chưa xác nhận thao tác xóa goal.', 504)
                result.update(state='accepted', native=copy.deepcopy(native))
            except self.error as error:
                if getattr(error, 'native_rejected', False):
                    result.update(state='rejected', error=str(error), retry_safe=True)
                else:
                    result['error'] = str(error)
            except Exception as error:
                # A malformed/local failure after baseline dispatch has the same
                # replay boundary as a lost native response. Keep the receipt.
                result['error'] = 'Native control response unavailable: ' + type(error).__name__
            with self.lock:
                self.operations[operation]['result'] = copy.deepcopy(result)
            return result
