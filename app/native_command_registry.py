"""Explicit public command inventory and bounded, secret-free native catalogs."""
import json
import math
import re

ACTION_FIELDS = {
    'compact': set(), 'configure': {'model', 'effort', 'service_tier', 'tier_model', 'tier_model_provider'},
    'goal_set': {'objective', 'status', 'token_budget'}, 'goal_clear': set(),
    'rename': {'name'}, 'plan': {'mode'}, 'permissions': {'profile_id', 'confirmed'},
    'review_start': {'target', 'confirmed'}, 'archive': {'confirmed'},
    'resume_interrupted': {'expected_turn_id'},
}
CATALOGS = {'permissions', 'modes', 'hooks', 'skills', 'mcp', 'apps', 'plugins', 'usage', 'terminals'}

# name, description, argument hint, category, destination, active-turn policy.
SUPPORTED = [
    ('compact', 'Thu gọn ngữ cảnh', '', 'action', 'compact', 'reject_active'),
    ('goal', 'Xem hoặc đặt mục tiêu', '[nội dung]', 'ui', 'goal', 'allowed'),
    ('model', 'Chọn model và mức suy luận', '[model]', 'ui', 'model', 'allowed'),
    ('fast', 'Chọn tốc độ xử lý từ danh sách của model', '', 'ui', 'fast', 'allowed'),
    ('reasoning', 'Chọn mức suy luận', '[effort]', 'ui', 'model', 'allowed'),
    ('rename', 'Đổi tên chat', '[tên mới]', 'action', 'rename', 'allowed'),
    ('plan', 'Chọn chế độ lập kế hoạch', '[plan|default]', 'action', 'plan', 'reject_active'),
    ('permissions', 'Chọn hồ sơ quyền', '[profile-id]', 'action', 'permissions', 'allowed'),
    ('review', 'Bắt đầu code review thực', '[uncommitted|branch|commit|custom]', 'action', 'review_start', 'reject_active'),
    ('archive', 'Lưu trữ chat', '', 'action', 'archive', 'reject_active'),
    ('status', 'Xem trạng thái và ngữ cảnh', '', 'ui', 'context', 'allowed'),
    ('context', 'Xem ngữ cảnh', '', 'ui', 'context', 'allowed'),
    ('cwd', 'Xem thư mục làm việc', '', 'ui', 'cwd', 'allowed'),
    ('pwd', 'Xem thư mục làm việc', '', 'ui', 'cwd', 'allowed'),
    ('usage', 'Xem hạn mức của kết nối hiện tại', '', 'catalog', 'usage', 'allowed'),
    ('mcp', 'Xem trạng thái MCP', '', 'catalog', 'mcp', 'allowed'),
    ('apps', 'Xem ứng dụng', '', 'catalog', 'apps', 'allowed'),
    ('plugins', 'Xem plugin đã cài', '', 'catalog', 'plugins', 'allowed'),
    ('hooks', 'Xem hook của chat', '', 'catalog', 'hooks', 'allowed'),
    ('skills', 'Xem kỹ năng', '', 'catalog', 'skills', 'allowed'),
    ('ps', 'Xem terminal của chat', '', 'catalog', 'terminals', 'allowed'),
    ('agents', 'Mở danh sách agent', '', 'ui', 'agents', 'allowed'),
    ('subagents', 'Mở danh sách agent', '', 'ui', 'agents', 'allowed'),
    ('new', 'Mở chat mới', '', 'ui', 'new', 'reject_active'),
    ('chat', 'Mở bộ chọn chat', '', 'ui', 'new', 'reject_active'),
    ('resume', 'Chọn chat có sẵn', '[UUID]', 'ui', 'resume', 'allowed'),
    ('help', 'Tìm lệnh và hướng dẫn', '[từ khóa]', 'ui', 'help', 'allowed'),
]
UNAVAILABLE = {
    'fork': 'Cần bộ chọn tạo bản sao chat và xác minh kế thừa quyền.',
    'cd': 'Cần bộ chọn workspace và xác minh quyền thư mục.',
    'diff': 'Chưa có adapter Git chỉ đọc đã được kiểm chứng.',
    'copy': 'Dùng thao tác sao chép trên tin nhắn.',
    'export': 'Cần bộ chọn phạm vi xuất và tải tệp phía client.',
    'mention': 'Dùng bộ chọn tệp đính kèm.',
    'project': 'Cần bộ chọn project cho chat mới.',
    'feedback': 'Cần xem trước dữ liệu và xác nhận chia sẻ.',
    'config': 'Không mở cấu hình thô hoặc thông tin xác thực qua chat.',
    'debug-config': 'Chưa có bộ lọc cấu hình chẩn đoán an toàn.',
    'memories': 'Cần bộ chọn chế độ bộ nhớ và quyền tương ứng.',
    'approve': 'Cần đúng ID hành động native bị từ chối, không cấp quyền chung.',
    'experimental': 'Cần giao diện chọn tính năng; không tự bật cờ toàn ứng dụng.',
    'stop': 'Chưa mở thao tác dọn terminal; khác với nút dừng lượt chat.',
    'clean': 'Chưa mở thao tác dọn terminal; không dừng dịch vụ hoặc job toàn máy.',
    'clear': 'Không xóa lịch sử ngầm; dùng Chat mới.',
    'persistent': 'Chưa xác minh capability Persistent riêng của model.',
    'side': 'Chưa xác minh vòng đời side chat trên nền tảng này.',
    'btw': 'Chưa xác minh vòng đời side chat trên nền tảng này.',
    'worktree': 'Cần quy trình worktree được hỗ trợ, không chỉ fork chat.',
    'cloud': 'Chưa xác minh chuyển chat sang môi trường cloud.',
    'cloud-environment': 'Chưa có bộ chọn môi trường cloud được hỗ trợ.',
    'local': 'Cần bộ chọn project/môi trường của Desktop.',
    'ide': 'Cần kết nối IDE có thật.', 'ide-context': 'Cần kết nối IDE có thật.',
    'pin': 'Chưa có route ghim chat được kiểm chứng.',
    'voice': 'Cần giao diện thu âm và quyền microphone; không dùng alias văn bản.',
    'delete': 'Không hỗ trợ xóa chat vĩnh viễn từ lệnh này.',
    'logout': 'Đăng xuất có phạm vi tài khoản; cần giao diện xác nhận riêng.',
}
for _name in ('presets daybreak keymap vim title statusline raw tui setup-default-sandbox '
              'import app dot init recap daemon rc remote warnings rollout test-approval '
              'debug-m-drop debug-m-update quit exit theme pet pets').split():
    UNAVAILABLE.setdefault(_name, 'Lệnh thuộc giao diện/nền tảng khác; chưa có route Cockdex được kiểm chứng.')


def command_descriptors(active=False):
    result = []
    for name, description, arguments, category, destination, busy in SUPPORTED:
        allowed = not (active and busy == 'reject_active')
        result.append({'name': name, 'aliases': [], 'description': description, 'arguments': arguments,
            'category': category, category: destination, 'available': allowed,
            'reason': '' if allowed else 'Chờ lượt hiện tại kết thúc.', 'busy': busy,
            'requires_confirmation': destination in {'permissions', 'review_start', 'archive'}})
    for name, reason in UNAVAILABLE.items():
        result.append({'name': name, 'aliases': [], 'description': reason, 'arguments': '',
            'category': 'unavailable', 'available': False, 'reason': reason,
            'busy': 'unavailable', 'requires_confirmation': False})
    return result


def _text(value, limit=512):
    return value.replace('\0', '')[:limit] if isinstance(value, str) else ''


def _number(value):
    return value if type(value) in (int, float) and math.isfinite(value) else None


def _id(value, limit=256):
    if not isinstance(value, str) or not 1 <= len(value) <= limit or '\0' in value:
        raise ValueError('Native catalog identity is invalid or oversized')
    return value


def _rows(value, key):
    rows = value.get(key) if isinstance(value, dict) else None
    if not isinstance(rows, list) or len(rows) > 2000 or any(not isinstance(row, dict) for row in rows):
        raise ValueError('Native catalog returned an invalid bounded list')
    return rows


def read_catalog(owner, thread, catalog, cursor=None, limit=25):
    """No caller method/params accepted. Only selected public read operations."""
    if catalog not in CATALOGS or type(limit) is not int or not 1 <= limit <= 50:
        raise ValueError('Invalid catalog or page size')
    if cursor is not None and (not isinstance(cursor, str) or not 1 <= len(cursor) <= 4096 or '\0' in cursor):
        raise ValueError('Invalid catalog cursor')
    target, cwd = thread['id'], thread.get('cwd')
    native_page = catalog in {'permissions', 'mcp', 'apps', 'terminals'}
    offset = 0
    if not native_page and cursor is not None:
        if not re.fullmatch(r'offset:[0-9]{1,5}', cursor):
            raise ValueError('Invalid local catalog cursor')
        offset = int(cursor.split(':')[1])
    params = {'limit': limit, **({'cursor': cursor} if cursor else {})}
    if catalog == 'permissions':
        if cwd: params['cwd'] = cwd
        method = 'permissionProfile/list'
    elif catalog == 'mcp':
        method = 'mcpServerStatus/list'; params.update(threadId=target, detail='toolsAndAuthOnly')
    elif catalog == 'apps':
        method = 'app/list'; params.update(threadId=target, forceRefetch=False)
    elif catalog == 'terminals':
        method = 'thread/backgroundTerminals/list'; params['threadId'] = target
    elif catalog == 'modes': method, params = 'collaborationMode/list', {}
    elif catalog == 'hooks': method, params = 'hooks/list', {'threadId': target}
    elif catalog == 'skills': method, params = 'skills/list', {'cwds': [cwd] if cwd else [], 'forceReload': False}
    elif catalog == 'plugins': method, params = 'plugin/installed', {'cwds': [cwd] if cwd else []}
    else:
        method, params = 'account/rateLimits/read', {'threadId': target, 'excludeResetCreditDetails': True}
    value = owner.call_owner(method, params)
    if not isinstance(value, dict) or len(json.dumps(value, ensure_ascii=False, allow_nan=False).encode()) > 2 * 1024 * 1024:
        raise ValueError('Native catalog exceeds its bounded response')
    items = []
    if catalog in {'permissions', 'modes', 'mcp', 'apps', 'terminals'}:
        for row in _rows(value, 'data'):
            if catalog == 'permissions':
                items.append({'id': _id(row.get('id')), 'label': _text(row.get('id'), 256),
                              'description': _text(row.get('description')), 'allowed': row.get('allowed') is True})
            elif catalog == 'modes':
                if row.get('mode') not in {'plan', 'default'}: continue
                items.append({'id': _id(row.get('mode'), 40), 'label': _text(row.get('name'), 100),
                    'mode': _text(row.get('mode'), 40), 'model': _text(row.get('model'), 100),
                    'reasoning_effort': _text(row.get('reasoning_effort'), 40)})
            elif catalog == 'mcp':
                items.append({'id': _id(row.get('name')), 'label': _text(row.get('name'), 256),
                    'auth_status': _text(row.get('authStatus'), 80), 'runtime_status': _text(row.get('runtimeStatus'), 80),
                    'tool_count': len(row['tools']) if isinstance(row.get('tools'), dict) else 0})
            elif catalog == 'apps':
                items.append({'id': _id(row.get('id')), 'label': _text(row.get('name'), 100),
                    'description': _text(row.get('description')), 'enabled': row.get('isEnabled') is True,
                    'accessible': row.get('isAccessible') is True})
            else:
                identifier = _id(row.get('processId'))
                items.append({'id': identifier, 'label': 'Terminal ' + identifier,
                    'item_id': _text(row.get('itemId'), 256), 'os_pid': _number(row.get('osPid')),
                    'cpu_percent': _number(row.get('cpuPercent')), 'rss_kb': _number(row.get('rssKb'))})
    elif catalog in {'hooks', 'skills', 'plugins'}:
        outer, inner = ('marketplaces', 'plugins') if catalog == 'plugins' else ('data', catalog)
        for group in _rows(value, outer):
            for row in _rows(group, inner):
                if len(items) >= 2000: raise ValueError('Flattened catalog exceeds safe row count')
                if catalog == 'hooks':
                    identifier = _id(row.get('key'))
                    items.append({'id': identifier, 'label': _text(row.get('eventName'), 100) + ' · ' + identifier,
                        'enabled': row.get('enabled') is True, 'event_name': _text(row.get('eventName'), 100),
                        'trust_status': _text(row.get('trustStatus'), 80)})
                elif catalog == 'skills':
                    items.append({'id': _id(row.get('path'), 1024), 'path': _text(row.get('path'), 1024),
                        'label': _text(row.get('name'), 100), 'name': _text(row.get('name'), 100),
                        'description': _text(row.get('shortDescription') or row.get('description')),
                        'enabled': row.get('enabled') is True})
                else:
                    items.append({'id': _id(row.get('id')), 'label': _text(row.get('name'), 100),
                        'enabled': row.get('enabled') is True, 'installed': row.get('installed') is True,
                        'version': _text(row.get('localVersion') or row.get('version'), 100)})
    else:
        buckets = value.get('rateLimitsByLimitId')
        buckets = buckets if isinstance(buckets, dict) else {'current': value.get('rateLimits')}
        if len(buckets) > 100: raise ValueError('Usage catalog exceeds safe bucket count')
        for key, row in buckets.items():
            if not isinstance(row, dict): continue
            item = {'id': _text(key, 256), 'label': _text(row.get('limitName') or key, 100)}
            for field in ('primary', 'secondary'):
                window = row.get(field)
                item[field] = ({'used_percent': _number(window.get('usedPercent')),
                    'resets_at': _number(window.get('resetsAt')),
                    'window_minutes': _number(window.get('windowDurationMins'))} if isinstance(window, dict) else None)
            items.append(item)
        usage = owner.call_owner('account/usage/read', {'threadId': target})
        if len(json.dumps(usage, ensure_ascii=False, allow_nan=False).encode()) > 2 * 1024 * 1024:
            raise ValueError('Native usage response exceeds its bounded size')
        summary = usage.get('summary') if isinstance(usage, dict) else None
        if not isinstance(summary, dict):
            raise ValueError('Native usage summary is unavailable')
        items.append({'id': 'token-summary', 'label': 'Tổng token tích lũy',
            'lifetime_tokens': _number(summary.get('lifetimeTokens')),
            'peak_daily_tokens': _number(summary.get('peakDailyTokens'))})
    if native_page:
        if len(items) > limit: raise ValueError('Native catalog page exceeded requested limit')
        next_cursor = value.get('nextCursor')
        if next_cursor is not None and (not isinstance(next_cursor, str) or not 1 <= len(next_cursor) <= 4096):
            raise ValueError('Invalid native catalog next cursor')
        return items, next_cursor
    return items[offset:offset + limit], ('offset:' + str(offset + limit) if offset + limit < len(items) else None)
