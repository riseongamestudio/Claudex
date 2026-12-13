"""Human chat controls on the existing Desktop-owned native connection.

This module never creates an engine, alters approval policy, injects history or
interprets slash commands as ordinary chat messages. The HTTP caller must be
authenticated and bind an explicit human operation to the current owner epoch.
"""
from collections import OrderedDict
import copy
import hashlib
import json
import re
import threading
import uuid
from native_command_registry import ACTION_FIELDS, CATALOGS, command_descriptors, read_catalog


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
                                     for key in ('model', 'effort', 'modelProvider', 'serviceTier') if key in settings}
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
                **({'service_tier': thread['serviceTier']} if 'serviceTier' in thread else {}),
                'cwd': thread.get('cwd'), 'name': thread.get('name') or thread.get('title'),
                'goal': copy.deepcopy(value), 'observed': observed,
                'resume': self._resume_state(target, thread, value),
                'transport': 'desktop-owner-native', 'context_is_lifetime_total': False}

    def _resume_state(self, target, thread=None, goal='unread'):
        """Native Desktop's retry eligibility, from bounded public reads only."""
        result = {'available': False, 'reason': 'unavailable', 'turn_id': None, 'epoch': self.owner.epoch}
        if getattr(self.owner, 'commands_verified', False) is not True:
            return {**result, 'reason': 'protocol_unverified'}
        try:
            thread = thread if thread is not None else self._thread(target)
            status = thread.get('status', {}).get('type')
            if status != 'idle':
                return {**result, 'reason': 'active' if status == 'active' else 'not_loaded'}
            if goal == 'unread':
                value = self.owner.call_owner('thread/goal/get', {'threadId': target})
                if not isinstance(value, dict) or 'goal' not in value:
                    return result
                goal = value['goal']
            if goal is not None:
                if not isinstance(goal, dict) or goal.get('threadId') != target:
                    return result
                if goal.get('status') != 'complete':
                    return {**result, 'reason': 'goal_active'}
            page = self.owner.call_owner('thread/turns/list', {'threadId': target, 'limit': 1,
                'sortDirection': 'desc', 'itemsView': 'summary'})
            rows = page.get('data') if isinstance(page, dict) else None
            if not isinstance(rows, list) or len(rows) > 1:
                return result
            if not rows:
                return {**result, 'reason': 'no_interrupted_turn'}
            turn = rows[0]
            if (not isinstance(turn, dict) or not isinstance(turn.get('id'), str)
                    or not 1 <= len(turn['id']) <= 256 or '\0' in turn['id']):
                return result
            result['turn_id'] = turn['id']
            state, error = turn.get('status'), turn.get('error')
            if state == 'interrupted':
                result.update(available=True, reason='interrupted')
            elif state == 'failed' and isinstance(error, dict):
                code = error.get('codexErrorInfo')
                retryable = isinstance(code, str) and code in {
                    'serverOverloaded', 'policyCapacityUnavailable', 'internalServerError'}
                if isinstance(code, dict) and len(code) == 1:
                    retryable = bool(set(code) & {'httpConnectionFailed', 'responseStreamConnectionFailed',
                                                 'responseStreamDisconnected', 'responseTooManyFailedAttempts'})
                if code == 'other' and isinstance(error.get('message'), str):
                    message = error['message'][:8000]
                    retryable = (not re.search(r'\b(?:usage|quota|rate[\s_-]+limit(?:s|ed|ing)?|billing|credits?)\b', message, re.I)
                        and bool(re.search(r"\bmodel\s+is\s+temporarily\s+unavailable\b|^stream\s+disconnected\s+before\s+completion:\s*we['\u2019]re\s+currently\s+processing\s+too\s+many\s+requests\b", message, re.I)))
                result.update(available=bool(retryable), reason='retryable_failure' if retryable else 'failure_not_retryable')
                if isinstance(code, str) and code in {'usageLimitExceeded', 'rateLimitExceeded', 'apiKeySpendLimitExceeded', 'projectSpendLimitExceeded', 'organizationSpendLimitExceeded'}:
                    result.update(available=False, reason='usage_limit')
            else:
                result['reason'] = 'no_interrupted_turn'
            # Public turn/start has no compare-and-swap parameter. This is the
            # same fresh idle precheck used by Desktop, never a CAS guarantee.
            final_status = self._thread(target).get('status', {}).get('type')
            if final_status != 'idle':
                result.update(available=False, reason='active' if final_status == 'active' else 'not_loaded')
        except Exception:
            result.update(available=False, reason='unavailable')
        return result

    @staticmethod
    def _service_tiers(row):
        """Actual catalog data only; no inferred eligibility, price or fast ID."""
        tiers = row.get('serviceTiers', [])
        default = row.get('defaultServiceTier')
        def text(value, limit, nonblank=False):
            return (isinstance(value, str) and len(value) <= limit and '\0' not in value
                    and (not nonblank or bool(value.strip())))
        if (not isinstance(tiers, list) or len(tiers) > 32
                or default is not None and not text(default, 256, True)):
            raise ValueError('Invalid model service-tier catalog')
        result, seen = [], set()
        for tier in tiers:
            if (not isinstance(tier, dict) or not text(tier.get('id'), 256, True)
                    or not text(tier.get('name'), 256, True)
                    or not text(tier.get('description'), 2048)
                    or tier['id'] in seen):
                raise ValueError('Invalid or duplicate model service tier')
            seen.add(tier['id'])
            result.append({key: tier[key] for key in ('id', 'name', 'description')})
        return result, default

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
            try:
                tiers, default_tier = self._service_tiers(row)
            except ValueError:
                raise self.error('Danh mục service tier của model chưa hợp lệ.', 409) from None
            models.append({'id': row.get('id'), 'model': row['model'], 'name': row.get('displayName'),
                           'service_tiers': tiers, 'default_service_tier': default_tier,
                           'default_effort': row.get('defaultReasoningEffort'),
                           'efforts': [{'value': e['reasoningEffort'], 'description': e.get('description', '')}
                                       for e in efforts if isinstance(e, dict) and isinstance(e.get('reasoningEffort'), str)]})
        self._bind(body)
        return {'thread_id': target, 'epoch': self.owner.epoch, 'models': models,
                'next_cursor': result.get('nextCursor'), 'model_provider': thread.get('modelProvider')}

    def commands(self, body):
        target = self._bind(body)
        if set(body) != {'epoch', 'thread_id'}:
            raise self.error('Tham số danh sách lệnh không hợp lệ.', 400)
        thread = self._thread(target)
        descriptors = command_descriptors(thread.get('status', {}).get('type') == 'active')
        if getattr(self.owner, 'commands_verified', False) is not True:
            descriptors = [{**row, 'available': False, 'reason': 'Kết nối chưa xác minh giao thức danh mục lệnh.'}
                           for row in descriptors]
        return {'thread_id': target, 'epoch': self.owner.epoch, 'protocol': 2, 'commands': descriptors}

    def query(self, body):
        target = self._bind(body)
        if getattr(self.owner, 'commands_verified', False) is not True:
            raise self.error('Kết nối chưa xác minh giao thức danh mục lệnh.', 409)
        if (set(body) - {'epoch', 'thread_id', 'catalog', 'cursor', 'limit'}
                or not isinstance(body.get('catalog'), str) or body['catalog'] not in CATALOGS):
            raise self.error('Danh mục lệnh không hợp lệ.', 400)
        limit, cursor = body.get('limit', 25), body.get('cursor')
        if (type(limit) is not int or not 1 <= limit <= 50
                or cursor is not None and (not isinstance(cursor, str) or not 1 <= len(cursor) <= 4096 or '\0' in cursor)):
            raise self.error('Tham số phân trang không hợp lệ.', 400)
        if (body['catalog'] not in {'permissions', 'mcp', 'apps', 'terminals'} and cursor is not None
                and not re.fullmatch(r'offset:[0-9]{1,5}', cursor)):
            raise self.error('Cursor của danh mục cục bộ không hợp lệ.', 400)
        thread = self._thread(target)
        try:
            items, next_cursor = read_catalog(self.owner, thread, body['catalog'], cursor, limit)
        except (ValueError, TypeError, KeyError, OverflowError):
            raise self.error('Danh mục native chưa trả dữ liệu hợp lệ trong giới hạn.', 502) from None
        return {'thread_id': target, 'epoch': self.owner.epoch, 'catalog': body['catalog'],
                'items': items, 'next_cursor': next_cursor}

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
        if not isinstance(action, str):
            raise self.error('Lệnh điều khiển chat không hợp lệ.', 400)
        if action not in {'compact', 'configure', 'goal_set', 'goal_clear'} and getattr(self.owner, 'commands_verified', False) is not True:
            raise self.error('Kết nối chưa xác minh giao thức lệnh mới.', 409)
        allowed = {'epoch', 'thread_id', 'operation_id', 'user_action', 'action'}
        allowed |= ACTION_FIELDS.get(action, set())
        if set(body) - allowed or action not in ACTION_FIELDS:
            raise self.error('Lệnh điều khiển chat không hợp lệ.', 400)
        params = {'threadId': target}
        tier_selected = action == 'configure' and 'service_tier' in body
        model_selected = action == 'configure' and ('model' in body or 'effort' in body)
        if action == 'configure':
            if not tier_selected and ('tier_model' in body or 'tier_model_provider' in body):
                raise self.error('Ngữ cảnh tier chỉ dùng khi chọn rõ service tier.', 400)
            if not model_selected and not tier_selected:
                raise self.error('Chưa chọn trường cài đặt cần thay đổi.', 400)
            if model_selected and (not isinstance(body.get('model'), str) or not isinstance(body.get('effort'), str)):
                raise self.error('Cần chọn rõ cả model và effort.', 400)
            if tier_selected:
                if any(not isinstance(body.get(key), str) or not body[key].strip()
                       or len(body[key]) > 256 or '\0' in body[key] for key in ('tier_model', 'tier_model_provider')):
                    raise self.error('Thiếu đúng model/provider của catalog service tier đã chọn.', 400)
                if getattr(self.owner, 'commands_verified', False) is not True:
                    raise self.error('Kết nối chưa xác minh giao thức service tier.', 409)
                tier = body['service_tier']
                if tier is not None and (not isinstance(tier, str) or not tier.strip() or len(tier) > 256 or '\0' in tier):
                    raise self.error('Service tier phải là ID đã chọn hoặc null để xóa lựa chọn.', 400)
        if action == 'resume_interrupted':
            expected_turn = body.get('expected_turn_id')
            if not isinstance(expected_turn, str) or not 1 <= len(expected_turn) <= 256 or '\0' in expected_turn:
                raise self.error('Thiếu ID lượt bị gián đoạn đã quan sát.', 400)
            params.update(input=[], turnTrigger='resume_interrupted_task')
        if action in {'permissions', 'review_start', 'archive'} and body.get('confirmed') is not True:
            raise self.error('Cần xác nhận rõ thao tác và phạm vi trước khi thực hiện.', 400)
        if action == 'rename':
            name = body.get('name')
            if not isinstance(name, str) or not name.strip() or len(name) > 400 or '\0' in name:
                raise self.error('Tên chat phải có từ 1 đến 400 ký tự.', 400)
            params['name'] = name
        if action == 'plan' and (not isinstance(body.get('mode'), str) or body['mode'] not in {'plan', 'default'}):
            raise self.error('Chế độ lập kế hoạch không hợp lệ.', 400)
        if action == 'permissions':
            profile = body.get('profile_id')
            if not isinstance(profile, str) or not 1 <= len(profile) <= 256 or '\0' in profile:
                raise self.error('Hồ sơ quyền không hợp lệ.', 400)
            params['permissions'] = profile
        if action == 'review_start':
            review = body.get('target')
            fields = {'uncommittedChanges': {'type'}, 'baseBranch': {'type', 'branch'},
                      'commit': {'type', 'sha'}, 'custom': {'type', 'instructions'}}
            if (not isinstance(review, dict) or not isinstance(review.get('type'), str)
                    or review['type'] not in fields or set(review) != fields[review['type']]):
                raise self.error('Mục tiêu review không hợp lệ.', 400)
            for key, value in review.items():
                if not isinstance(value, str) or not value.strip() or len(value) > (4000 if key == 'instructions' else 256) or '\0' in value:
                    raise self.error('Tham số review không hợp lệ.', 400)
            params.update(target=copy.deepcopy(review), delivery='inline')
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
            if action == 'resume_interrupted':
                resume = self._resume_state(target, thread)
                if not resume['available'] or resume['turn_id'] != expected_turn:
                    rejected = self.error('Trạng thái hoặc lượt gián đoạn đã thay đổi. Đọc lại chat trước khi tiếp tục.', 409)
                    rejected.no_dispatch = True
                    raise rejected
            if action in {'compact', 'plan', 'review_start', 'archive'} and isinstance(state, dict) and state.get('type') == 'active':
                raise self.error('Chờ lượt đang chạy kết thúc trước khi thực hiện lệnh này.', 409)
            if action in {'configure', 'plan', 'permissions'} and (not isinstance(state, dict) or state.get('type') not in {'idle', 'active'}):
                raise self.error('Chat chưa được native owner nạp; kết nối trước khi đổi cài đặt.', 409)
            if action == 'configure':
                if not isinstance(state, dict) or state.get('type') not in {'idle', 'active'}:
                    raise self.error('Chat chưa có phiên đang được Codex nạp. Kết nối chat trước khi đổi model.', 409)
                model, effort = body.get('model'), body.get('effort')
                if model_selected:
                    if not isinstance(model, str) or not isinstance(effort, str):
                        raise self.error('Model và effort chưa hợp lệ.', 400)
                    model_row = next((row for row in self.models(body)['models'] if row['model'] == model), None)
                    if not model_row or effort not in {e['value'] for e in model_row['efforts']}:
                        raise self.error('Model hoặc effort không nằm trong danh sách Codex hỗ trợ.', 400)
                    params = {'threadId': target, 'model': model, 'effort': effort}
            if action == 'plan':
                modes, _ = read_catalog(self.owner, thread, 'modes', None, 50)
                if not any(row['id'] == body['mode'] for row in modes):
                    raise self.error('Chế độ không có trong catalog native hiện tại.', 400)
            if action == 'permissions':
                cursor, seen, selectable = None, set(), False
                for _ in range(5):
                    profiles, cursor = read_catalog(self.owner, thread, 'permissions', cursor, 50)
                    selectable = any(row['id'] == profile and row['allowed'] is True for row in profiles)
                    if selectable or cursor is None: break
                    if cursor in seen: raise self.error('Catalog quyền lặp cursor; không thực hiện.', 409)
                    seen.add(cursor)
                if not selectable:
                    raise self.error('Hồ sơ quyền chưa được catalog native cho phép.', 400)
            methods = {'compact': 'thread/compact/start', 'goal_set': 'thread/goal/set',
                       'goal_clear': 'thread/goal/clear', 'configure': 'thread/settings/update',
                       'rename': 'thread/name/set', 'plan': 'thread/settings/update',
                       'permissions': 'thread/settings/update', 'review_start': 'review/start',
                       'archive': 'thread/archive'}
            methods['resume_interrupted'] = 'turn/start'
            result = {'operation_id': operation, 'thread_id': target, 'epoch': self.owner.epoch,
                      'state': 'uncertain', 'action': action, 'retry_safe': False}
            with self.lock:
                if action == 'compact':
                    result['compaction_baseline'] = self.observed.get(target, {}).get('compaction', {}).get('sequence', 0)
                self.operations[operation] = {'fingerprint': fingerprint, 'result': copy.deepcopy(result)}
            try:
                if action == 'resume_interrupted':
                    resume = self._resume_state(target)
                    if not resume['available'] or resume['turn_id'] != expected_turn:
                        rejected = self.error('Lượt đã đổi trước khi gửi; chưa yêu cầu tiếp tục.', 409)
                        rejected.no_dispatch = True
                        raise rejected
                if action in {'configure', 'plan', 'permissions'}:
                    # Codex's native settings picker can update a chat while its
                    # turn is active. Loading that chat with thread/resume here
                    # re-applies the active turn's old model/effort and can undo
                    # the setting just written. Use the already-read thread for
                    # an active model/effort change. Full resume remains needed
                    # for idle preservation and for the richer settings actions.
                    active_model_configure = (action == 'configure'
                                              and state.get('type') == 'active'
                                              and model_selected and not tier_selected)
                    if active_model_configure:
                        baseline = {'thread': {'id': target},
                                    'model': thread.get('model'),
                                    'reasoningEffort': thread.get('reasoningEffort'),
                                    'modelProvider': thread.get('modelProvider')}
                    else:
                        baseline = self.owner.call_owner('thread/resume', {'threadId': target, 'excludeTurns': True})
                    if (not isinstance(baseline, dict) or not isinstance(baseline.get('thread'), dict)
                            or baseline['thread'].get('id') != target
                            or (not active_model_configure
                                and any(key not in baseline or baseline[key] is None for key in self.PRESERVED[:5]))
                            or baseline.get('modelProvider') != thread.get('modelProvider')):
                        raise self.error('Chưa xác minh cấu hình gốc của chat.', 409)
                    if (action != 'configure' or tier_selected) and not isinstance(baseline.get('model'), str):
                        raise self.error('Chưa xác minh model gốc trước khi đổi cài đặt.', 409)
                    if tier_selected:
                        effective_model = model if model_selected else baseline['model']
                        catalog = self.models(body)
                        matches = [row for row in catalog['models'] if row['model'] == effective_model]
                        if (body['tier_model'] != effective_model or body['tier_model_provider'] != baseline['modelProvider']
                                or catalog['model_provider'] != baseline['modelProvider'] or len(matches) != 1
                                or tier is not None and tier not in {row['id'] for row in matches[0]['service_tiers']}):
                            rejected = self.error('Tier không nằm trong catalog của model/provider đã xác minh.', 409)
                            rejected.no_dispatch = True
                            raise rejected
                        if not model_selected:
                            model, effort = baseline['model'], baseline.get('reasoningEffort')
                        params['serviceTier'] = tier
                        # An owner change during catalog/baseline reads must not dispatch a write.
                        self._bind(body)
                    if action == 'plan':
                        # A mode selection intentionally uses native built-ins.
                        # Resume returns effective instructions, including expanded
                        # built-ins; copying them would carry Plan into Default.
                        params['collaborationMode'] = {'mode': body['mode'], 'settings': {
                            'model': baseline['model'], 'reasoning_effort': baseline.get('reasoningEffort'),
                            'developer_instructions': None}}
                native = self.owner.call_owner(methods[action], params)
                if action == 'resume_interrupted':
                    turn = native.get('turn') if isinstance(native, dict) else None
                    if (not isinstance(turn, dict) or not isinstance(turn.get('id'), str)
                            or not 1 <= len(turn['id']) <= 256 or turn['id'] == expected_turn or '\0' in turn['id']):
                        raise self.error('Chưa xác nhận lượt mới sau yêu cầu tiếp tục.', 504)
                    native = {'thread_id': target, 'requested_previous_turn_id': expected_turn,
                              'turn': {key: turn.get(key) for key in ('id', 'status')}}
                if action in {'configure', 'plan', 'permissions'}:
                    # Do not resume an active chat after a model/effort write.
                    # The native Codex picker keeps the active turn alive and
                    # applies the selected settings to the next turn. A resume
                    # here makes the old active settings win again.
                    if active_model_configure:
                        active_read = self._thread(target)
                        native = {'thread': copy.deepcopy(active_read), **active_read}
                    else:
                        # Loaded-thread resume overrides are deliberately ignored
                        # by Codex. The settings-only API changes subsequent turns;
                        # an unchanged resume then reads back effective rights.
                        native = self.owner.call_owner('thread/resume', {'threadId': target, 'excludeTurns': True})
                    preserved = self.PRESERVED if action != 'permissions' else tuple(key for key in self.PRESERVED if key != 'sandbox')
                    if active_model_configure:
                        preserved = ()
                    if action == 'configure' and not tier_selected and isinstance(native, dict):
                        if ('serviceTier' in native) != ('serviceTier' in baseline):
                            raise self.error('Chưa xác nhận giữ nguyên lựa chọn service tier.', 504)
                    if tier_selected:
                        self._bind(body)
                        preserved = tuple(key for key in preserved if key != 'serviceTier')
                        # Presence is part of preservation. Null and omitted are not interchangeable.
                        unchanged = preserved + ('activePermissionProfile', 'collaborationMode',
                            'multiAgentMode', 'runtimeWorkspaceRoots', 'instructionSources')
                        if not model_selected:
                            unchanged += ('model', 'reasoningEffort')
                        # Engine 2770 normalizes an explicit null reset to the wire sentinel
                        # 'default'. Never infer a reset from an arbitrary advertised tier.
                        valid_readback = (None, 'default') if tier is None else (tier,)
                        if (not isinstance(native, dict) or 'serviceTier' not in native or native['serviceTier'] not in valid_readback
                                or any((key in native) != (key in baseline) or native.get(key) != baseline.get(key)
                                       for key in unchanged)):
                            raise self.error('Chưa xác nhận tier đã chọn và các cài đặt khác được giữ nguyên.', 504)
                    wanted_model = model if action == 'configure' else baseline.get('model')
                    wanted_effort = effort if action == 'configure' else baseline.get('reasoningEffort')
                    profile_changed = (native.get('activePermissionProfile') if isinstance(native, dict) else None)
                    if (not isinstance(native, dict) or native.get('model') != wanted_model or native.get('reasoningEffort') != wanted_effort
                            or not isinstance(native.get('thread'), dict) or native['thread'].get('id') != target
                            or any(native.get(key) != baseline.get(key) for key in preserved)
                            or action != 'permissions' and (('activePermissionProfile' in native) != ('activePermissionProfile' in baseline)
                                or native.get('activePermissionProfile') != baseline.get('activePermissionProfile'))
                            or action == 'permissions' and (not isinstance(profile_changed, dict) or profile_changed.get('id') != profile)
                            or action == 'plan' and (not isinstance(native.get('collaborationMode'), dict)
                                or native['collaborationMode'].get('mode') != body['mode']
                                or not isinstance(native['collaborationMode'].get('settings'), dict)
                                or native['collaborationMode']['settings'].get('model') != baseline['model']
                                or native['collaborationMode']['settings'].get('reasoning_effort') != baseline.get('reasoningEffort')
                                or 'developer_instructions' not in native['collaborationMode']['settings']
                                or native['collaborationMode']['settings']['developer_instructions'] is not None
                                   and not isinstance(native['collaborationMode']['settings']['developer_instructions'], str))
                            or action == 'permissions' and native.get('collaborationMode') != baseline.get('collaborationMode')):
                        raise self.error('Codex chưa xác nhận cấu hình đã chọn và các quyền được giữ nguyên.', 504)
                if action == 'rename':
                    renamed = self._thread(target)
                    if renamed.get('name') != name:
                        raise self.error('Native chưa xác nhận tên mới của đúng chat.', 504)
                    native = {'thread_id': target, 'name': name}
                if action == 'review_start':
                    if (not isinstance(native, dict) or native.get('reviewThreadId') != target
                            or not isinstance(native.get('turn'), dict) or not isinstance(native['turn'].get('id'), str)
                            or not 1 <= len(native['turn']['id']) <= 256 or '\0' in native['turn']['id']):
                        raise self.error('Native chưa xác nhận lượt review của đúng chat.', 504)
                    native = {'reviewThreadId': target, 'turn': {key: native['turn'].get(key) for key in ('id', 'status')}}
                if action == 'archive':
                    archived = self.owner.call_owner('thread/list', {'archived': True, 'includedThreadIds': [target],
                        'limit': 1, 'useStateDbOnly': True})
                    rows = archived.get('data') if isinstance(archived, dict) else None
                    if not isinstance(rows, list) or len(rows) != 1 or rows[0].get('id') != target:
                        raise self.error('Native chưa xác nhận chat đã được lưu trữ.', 504)
                    native = {'thread_id': target, 'archived': True}
                if action == 'goal_set':
                    goal = native.get('goal') if isinstance(native, dict) else None
                    if (not isinstance(goal, dict) or goal.get('threadId') != target
                            or any(goal.get(key) != params[key] for key in ('objective', 'status', 'tokenBudget') if key in params)):
                        raise self.error('Codex chưa xác nhận nội dung goal của đúng chat.', 504)
                if action == 'goal_clear' and (not isinstance(native, dict) or type(native.get('cleared')) is not bool):
                    raise self.error('Codex chưa xác nhận thao tác xóa goal.', 504)
                result.update(state='accepted', native=copy.deepcopy(native))
            except self.error as error:
                if getattr(error, 'native_rejected', False) or getattr(error, 'no_dispatch', False):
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
