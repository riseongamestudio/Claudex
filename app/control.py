"""Authenticated control of sessions owned by this monitor's Codex App Server."""
from collections import deque
import calendar
import copy
from email.errors import HeaderParseError
from email.headerregistry import Address
import hashlib
import ipaddress
import json
import math
import os
from pathlib import Path
from turn_outcome import terminal_outcome
from provider_notices import is_account_switch_notice
from desktop_messages import COLLABORATOR_FIELDS, project_control_item
import queue
import re
import secrets
import shutil
import subprocess
import tempfile
import base64
import binascii
import threading
import time
import uuid


class ControlError(Exception):
    def __init__(self, message, status=400):
        super().__init__(message)
        self.status = status


MAX_INPUT_IMAGE_BYTES = 2 * 1024 * 1024
MAX_NATIVE_FRAME_BYTES = 8 * 1024 * 1024
_IMAGE_PREFIXES = {
    'image/png': b'\x89PNG\r\n\x1a\n',
    'image/jpeg': b'\xff\xd8\xff',
    'image/gif': (b'GIF87a', b'GIF89a'),
    'image/webp': b'RIFF',
}


def _input_images(value):
    """Validate Cockdex image data before putting it on the native turn wire."""
    if value is None:
        return []
    if not isinstance(value, list):
        raise ControlError('Danh sách ảnh đính kèm không hợp lệ', 400)
    result = []
    for image in value:
        if not isinstance(image, str) or len(image) > 4 * 1024 * 1024:
            raise ControlError('Ảnh đính kèm quá lớn hoặc không hợp lệ', 413)
        head, separator, encoded = image.partition(',')
        if not separator or not head.startswith('data:image/') or not head.endswith(';base64'):
            raise ControlError('Ảnh phải là dữ liệu base64 hợp lệ', 400)
        mime = head[5:-7]
        signature = _IMAGE_PREFIXES.get(mime)
        if signature is None:
            raise ControlError('Định dạng ảnh chưa được hỗ trợ', 415)
        try:
            raw = base64.b64decode(encoded, validate=True)
        except (ValueError, binascii.Error):
            raise ControlError('Ảnh đính kèm không hợp lệ', 400) from None
        if not raw or len(raw) > MAX_INPUT_IMAGE_BYTES:
            raise ControlError('Ảnh đính kèm phải nhỏ hơn 2 MiB', 413)
        if mime == 'image/webp':
            valid = raw.startswith(b'RIFF') and len(raw) >= 12 and raw[8:12] == b'WEBP'
        elif isinstance(signature, tuple):
            valid = raw.startswith(signature)
        else:
            valid = raw.startswith(signature)
        if not valid:
            raise ControlError('Nội dung ảnh không khớp định dạng đã khai báo', 400)
        result.append(image)
    return result


def identifier(value):
    try:
        return str(uuid.UUID(value))
    except (ValueError, TypeError, AttributeError):
        raise ControlError("Mã phiên không hợp lệ")


def text(value, maximum=32000):
    if not isinstance(value, str) or not value.strip() or len(value) > maximum or '\0' in value:
        raise ControlError("Nội dung trống hoặc quá dài")
    return value


def runtime_notice(error, will_retry=False):
    """Project the native error event; never invent retry counters or reasoning."""
    if not isinstance(error, dict):
        error = {'message': str(error)}
    message = error.get('message')
    notice = {'kind': 'retry' if will_retry else 'error',
              'message': message[:8000] if isinstance(message, str) and message else 'Codex gặp lỗi'}
    info = error.get('codexErrorInfo')
    if isinstance(info, (str, dict)):
        notice['codex_error_info'] = copy.deepcopy(info)
    details = error.get('additionalDetails')
    if isinstance(details, str) and details:
        notice['details'] = details[:8000]
    # 0.160 ErrorNotification has no attempt/max fields. The explicit native
    # progress string is the only supported way to expose a counter here.
    counter = re.search(r'\bReconnecting\s+(\d{1,4})/(\d{1,4})\b', notice['message'])
    if counter:
        attempt, maximum = map(int, counter.groups())
        if 1 <= attempt <= maximum:
            notice.update(attempt=attempt, max_attempts=maximum)
    return notice


def validate_approval_decision(params, decision, file_change=False):
    """Native decision variants; persistent rules must match the owner's proposal."""
    offered = params.get('availableDecisions')
    if offered is not None and decision not in offered:
        raise ControlError('Lựa chọn không được yêu cầu')
    if isinstance(decision, str) and decision in {'accept', 'acceptForSession', 'decline', 'cancel'}:
        return
    if not file_change and isinstance(decision, dict):
        proposal = params.get('proposedExecpolicyAmendment')
        if (isinstance(proposal, list) and proposal and all(isinstance(v, str) for v in proposal)
                and decision == {'acceptWithExecpolicyAmendment': {'execpolicy_amendment': proposal}}):
            return
        for proposal in params.get('proposedNetworkPolicyAmendments') or []:
            if (isinstance(proposal, dict)
                    and decision == {'applyNetworkPolicyAmendment': {'network_policy_amendment': proposal}}):
                return
    raise ControlError('Lựa chọn chấp thuận không hợp lệ')


def validate_permission_response(params, answer):
    """Preserve native optional review/scope fields without expanding a grant."""
    if (not isinstance(answer, dict) or 'permissions' not in answer
            or set(answer) - {'permissions', 'scope', 'strictAutoReview'}):
        raise ControlError('Đáp án cấp quyền không hợp lệ')
    if 'scope' in answer and answer['scope'] not in ('turn', 'session'):
        raise ControlError('Phạm vi quyền không hợp lệ')
    if 'strictAutoReview' in answer and answer['strictAutoReview'] is not None and type(answer['strictAutoReview']) is not bool:
        raise ControlError('Lựa chọn kiểm tra lệnh không hợp lệ')
    requested, granted = params.get('permissions'), answer['permissions']
    if (not isinstance(requested, dict) or not isinstance(granted, dict)
            or set(granted) - {'network', 'fileSystem'}):
        raise ControlError('Quyền không hợp lệ')

    def same_json(left, right):
        # Permission profiles contain booleans and unsigned integer fields:
        # Python's True==1 must not turn a malformed numeric grant into consent.
        if type(left) is not type(right):
            return False
        if isinstance(left, dict):
            return set(left) == set(right) and all(same_json(left[key], right[key]) for key in left)
        if isinstance(left, list):
            return len(left) == len(right) and all(same_json(a, b) for a, b in zip(left, right))
        return left == right

    for key, value in granted.items():
        if value is not None and not isinstance(value, dict):
            raise ControlError('Quyền không hợp lệ')
        if key not in requested or not same_json(value, requested[key]):
            raise ControlError('Không được cấp quyền ngoài yêu cầu')
    # scope omission means the engine's declared default turn; do not insert or
    # enable strictAutoReview when the original answer did not specify it.
    return copy.deepcopy(answer)


def elicitation_metadata(params, answer):
    """Only forward persistence explicitly offered by this native approval."""
    if '_meta' not in answer:
        return None
    meta, offered = answer['_meta'], params.get('_meta') or {}
    choices = offered.get('persist')
    choices = choices if isinstance(choices, list) else [choices]
    if (answer.get('action') != 'accept' or params.get('mode') == 'url'
            or offered.get('codex_approval_kind') != 'mcp_tool_call'
            or not isinstance(meta, dict) or set(meta) != {'persist'}
            or meta['persist'] not in ('session', 'always') or meta['persist'] not in choices):
        raise ControlError('Phạm vi chấp thuận không được yêu cầu')
    return copy.deepcopy(meta)


_FORM_KEYWORDS = {'type', 'title', 'description', 'default', '$schema', 'properties', 'required',
                  'minLength', 'maxLength', 'format', 'minimum', 'maximum', 'items', 'minItems',
                  'maxItems', 'enum', 'enumNames', 'const', 'oneOf', 'anyOf', 'additionalProperties'}
_FORM_FORMATS = {'email', 'uri', 'date', 'date-time'}
_URI_CHARACTER = r"(?:[A-Za-z0-9._~!$&'()*+,;=\-]|%[0-9A-Fa-f]{2})"


def _check_form_schema(schema, depth=0):
    """Reject unsupported assertions, including optional fields, before accepting data."""
    if depth > 8 or not isinstance(schema, dict) or set(schema) - _FORM_KEYWORDS:
        raise ControlError('Biểu mẫu này cần xử lý tại ứng dụng gốc')
    if schema.get('type') is not None and schema['type'] not in ('object', 'string', 'number', 'integer', 'boolean', 'array'):
        raise ControlError('Biểu mẫu này cần xử lý tại ứng dụng gốc')
    if schema.get('format') is not None and (not isinstance(schema['format'], str) or schema['format'] not in _FORM_FORMATS):
        raise ControlError('Định dạng biểu mẫu chưa được hỗ trợ')
    if 'additionalProperties' in schema and schema['additionalProperties'] is not False:
        raise ControlError('Biểu mẫu này cần xử lý tại ứng dụng gốc')
    for key in ('minLength', 'maxLength', 'minItems', 'maxItems'):
        value = schema.get(key)
        if value is not None and (type(value) is not int or value < 0):
            raise ControlError('Giới hạn biểu mẫu không hợp lệ')
    for key in ('minimum', 'maximum'):
        value = schema.get(key)
        if value is not None and (isinstance(value, bool) or not isinstance(value, (int, float)) or isinstance(value, float) and not math.isfinite(value)):
            raise ControlError('Giới hạn biểu mẫu không hợp lệ')
    required = schema.get('required')
    if required is not None and (not isinstance(required, list) or any(not isinstance(key, str) for key in required)):
        raise ControlError('Biểu mẫu không được hỗ trợ')
    if 'properties' in schema:
        if not isinstance(schema['properties'], dict):
            raise ControlError('Biểu mẫu không được hỗ trợ')
        for field in schema['properties'].values():
            _check_form_schema(field, depth + 1)
    if 'items' in schema:
        _check_form_schema(schema['items'], depth + 1)
    for key in ('oneOf', 'anyOf'):
        if key in schema:
            branches = schema[key]
            if not isinstance(branches, list) or not branches or len(branches) > 100:
                raise ControlError('Biểu mẫu không được hỗ trợ')
            for branch in branches:
                _check_form_schema(branch, depth + 1)


def _valid_form_date(value):
    """RFC3339 full-date: four-digit years, Gregorian day/leap-year bounds."""
    if not re.fullmatch(r'[0-9]{4}-[0-9]{2}-[0-9]{2}', value):
        return False
    year, month, day = map(int, value.split('-'))
    return 1 <= month <= 12 and 1 <= day <= calendar.monthrange(year, month)[1]


def _valid_form_datetime(value):
    # RFC3339 section5.6 permits lowercase t/z, arbitrary fractional precision,
    # numeric offsets and unknown-local-offset -00:00. Never rewrite the input.
    match = re.fullmatch(r'([0-9]{4}-[0-9]{2}-[0-9]{2})[Tt]([0-9]{2}):([0-9]{2}):([0-9]{2})(?:\.[0-9]+)?([Zz]|[+-][0-9]{2}:[0-9]{2})', value)
    if not match or not _valid_form_date(match[1]):
        return False
    hour, minute, second = map(int, match.group(2, 3, 4))
    if hour > 23 or minute > 59 or second > 60:
        return False
    offset = 0
    if match[5] not in {'Z', 'z'}:
        zone_hour, zone_minute = map(int, match[5][1:].split(':'))
        if zone_hour > 23 or zone_minute > 59:
            return False
        offset = (zone_hour * 60 + zone_minute) * (-1 if match[5][0] == '-' else 1)
    if second == 60:
        # Leap seconds occur at UTC month-end23:59, shifted by local offset
        # (section5.7). Do not hard-code a stale IERS calendar of leap events.
        day_shift, utc_minute = divmod(hour * 60 + minute - offset, 1440)
        year, month, day = map(int, match[1].split('-'))
        utc_day = day + day_shift
        month_end = calendar.monthrange(year, month)[1]
        if utc_minute != 1439 or utc_day not in (0, month_end):
            return False
    return True


def _valid_form_uri(value):
    """RFC3986 generic URI syntax, not HTTP-only and not a network lookup."""
    match = re.fullmatch(r'[A-Za-z][A-Za-z0-9+.-]*:([^?#]*)(?:\?([^#]*))?(?:#([^#]*))?', value)
    if not match:
        return False
    path, query, fragment = match.groups()
    if any(part is not None and not re.fullmatch('(?:' + _URI_CHARACTER + r'|[:@/?])*', part)
           for part in (query, fragment)):
        return False
    if path.startswith('//'):
        authority, slash, rest = path[2:].partition('/')
        path = slash + rest
        if '@' in authority:
            userinfo, authority = authority.rsplit('@', 1)
            if not re.fullmatch('(?:' + _URI_CHARACTER + r'|:)*', userinfo):
                return False
        if authority.startswith('['):
            host, separator, port = authority.partition(']')
            if not separator or (port and not re.fullmatch(r':[0-9]*', port)):
                return False
            host = host[1:]
            if re.fullmatch(r'[Vv][0-9A-Fa-f]+\.(?:[A-Za-z0-9._~!$&\'()*+,;=:\-])+', host) is None:
                try:
                    if '%' in host:
                        return False
                    ipaddress.IPv6Address(host)
                except ValueError:
                    return False
        else:
            host, separator, port = authority.partition(':')
            if separator and not re.fullmatch(r'[0-9]*', port):
                return False
            if not re.fullmatch(_URI_CHARACTER + '*', host):
                return False
    return re.fullmatch('(?:' + _URI_CHARACTER + r'|[:@/])*', path) is not None


def validate_form_format(format_name, value):
    """Assert one native MCP string format without normalizing or network access."""
    if not isinstance(format_name, str) or format_name not in _FORM_FORMATS:
        raise ControlError('Định dạng biểu mẫu chưa được hỗ trợ')
    if not isinstance(value, str):
        raise ControlError('Trường văn bản không hợp lệ')
    valid = True
    if format_name == 'date':
        valid = _valid_form_date(value)
    elif format_name == 'date-time':
        valid = _valid_form_datetime(value)
    elif format_name == 'uri':
        valid = _valid_form_uri(value)
    elif format_name == 'email':
        # RFC5322 addr-spec includes quoted local parts, comments and literals.
        # Public stdlib parser handles those; RFC6531 Unicode is idn-email,
        # which the native MCP format enum does not advertise.
        try:
            unfolded = re.sub(r'\r\n(?=[ \t])', '', value)
            valid = value.isascii() and bool(Address(addr_spec=unfolded).domain)
        except (ValueError, HeaderParseError, IndexError, RecursionError):
            valid = False
    if not valid:
        raise ControlError('Giá trị không đúng định dạng ' + format_name)


def validate_form(schema, value, depth=0, *, extended=False):
    """Validate native MCP form values, including titled and multi-select enums."""
    if extended:
        from form_schema import FormSchemaError, validate_extended_form
        try:
            validate_extended_form(schema, value, validate_form_format, ControlError)
            return
        except FormSchemaError as error:
            raise ControlError(str(error), 400) from None
    if depth > 8 or not isinstance(schema, dict):
        raise ControlError("Biểu mẫu không được hỗ trợ")
    if depth == 0:
        _check_form_schema(schema)
    def equal(left, right):
        # JSON booleans must not compare equal to the numbers 0 and 1.
        if isinstance(left, bool) or isinstance(right, bool):
            return type(left) is type(right) and left == right
        if isinstance(left, (int, float)) and isinstance(right, (int, float)):
            return left == right
        return type(left) is type(right) and left == right

    constrained = False
    if 'const' in schema:
        if not equal(value, schema['const']):
            raise ControlError("Lựa chọn không có trong biểu mẫu")
        constrained = True
    for union in ('oneOf', 'anyOf'):
        if union not in schema:
            continue
        branches = schema[union]
        if not isinstance(branches, list) or not branches or len(branches) > 100:
            raise ControlError("Biểu mẫu không được hỗ trợ")
        matches = 0
        for branch in branches:
            try:
                validate_form(branch, value, depth + 1)
                matches += 1
            except ControlError:
                pass
        if (union == 'oneOf' and matches != 1) or (union == 'anyOf' and matches == 0):
            raise ControlError("Lựa chọn không có trong biểu mẫu")
        constrained = True
    def limit(name, fallback):
        result = schema.get(name)
        return fallback if result is None else result

    kind = schema.get('type')
    if kind == 'object':
        if not isinstance(value, dict):
            raise ControlError("Đáp án phải là một đối tượng")
        props = schema.get('properties', {})
        required = schema.get('required') or []
        if not isinstance(props, dict) or not isinstance(required, list):
            raise ControlError("Biểu mẫu không được hỗ trợ")
        if set(value) - set(props) or any(k not in value for k in required):
            raise ControlError("Thiếu hoặc thừa trường trong biểu mẫu")
        for key, val in value.items():
            validate_form(props[key], val, depth + 1)
    elif kind == 'string':
        if not isinstance(value, str) or len(value) < limit('minLength', 0) or len(value) > min(32000, limit('maxLength', 32000)):
            raise ControlError("Trường văn bản không hợp lệ")
        if schema.get('format') is not None:
            validate_form_format(schema['format'], value)
    elif kind in {'number', 'integer'}:
        if isinstance(value, bool) or not isinstance(value, (int, float)) or isinstance(value, float) and not math.isfinite(value) or (kind == 'integer' and not isinstance(value, int)):
            raise ControlError("Trường số không hợp lệ")
        if value < limit('minimum', float('-inf')) or value > limit('maximum', float('inf')):
            raise ControlError("Giá trị ngoài giới hạn")
    elif kind == 'boolean':
        if not isinstance(value, bool):
            raise ControlError("Trường lựa chọn không hợp lệ")
    elif kind == 'array':
        if not isinstance(value, list) or len(value) < limit('minItems', 0) or len(value) > min(100, limit('maxItems', 100)):
            raise ControlError("Danh sách không hợp lệ")
        for entry in value:
            validate_form(schema.get('items'), entry, depth + 1)
    elif kind is not None or not constrained:
        raise ControlError("Biểu mẫu này cần xử lý tại ứng dụng gốc")
    if 'enum' in schema:
        if not isinstance(schema['enum'], list) or not any(equal(value, option) for option in schema['enum']):
            raise ControlError("Lựa chọn không có trong biểu mẫu")


class ControlAuth:
    SESSION_VERSION = 1
    SESSION_SECONDS = 7 * 86400
    PAIRED_SECONDS = 365 * 86400

    def __init__(self, folder, persistent=True, session_file=None):
        self.folder = Path(folder)
        self.folder.mkdir(parents=True, exist_ok=True)
        self.lock = threading.Lock()
        self.persistent = persistent
        legacy_file = self.folder / 'control-auth-sessions.json'
        self.session_file = Path(session_file) if session_file is not None else legacy_file
        self.session_file.parent.mkdir(parents=True, exist_ok=True)
        self.persistence_error = ''
        self.pair = None
        self.pair_requests = {}
        self.pair_attempts = deque()
        self.attempts = deque()
        self.sessions = {}
        if self.persistent:
            target = self.session_file
            migrate = not target.exists() and legacy_file.exists() and target != legacy_file
            if migrate:
                self.session_file = legacy_file
            self._restore()
            self.session_file = target
            if migrate:
                self._persist()

    @staticmethod
    def _key(token):
        # A persisted key is never accepted as a cookie: always hash the input.
        return hashlib.sha256(token.encode()).hexdigest()

    def _restore(self):
        with self.lock:
            try:
                if self.session_file.stat().st_size > 1024 * 1024:
                    return
                saved = json.loads(self.session_file.read_text(encoding='utf-8'))
                if not isinstance(saved, dict) or saved.get('version') != self.SESSION_VERSION or not isinstance(saved.get('sessions'), dict):
                    return
                now = time.time()
                for key, session in saved['sessions'].items():
                    if (not isinstance(key, str) or len(key) != 64
                            or any(char not in '0123456789abcdef' for char in key)
                            or not isinstance(session, dict)):
                        continue
                    csrf, expires = session.get('csrf'), session.get('expires')
                    if (not isinstance(csrf, str) or not 16 <= len(csrf) <= 128
                            or any(char not in 'abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-_' for char in csrf)
                            or isinstance(expires, bool) or not isinstance(expires, (int, float))
                            or not math.isfinite(expires) or not now < expires <= now + (self.PAIRED_SECONDS if session.get('paired') is True else self.SESSION_SECONDS) + 60):
                        continue
                    self.sessions[key] = {'csrf': csrf, 'expires': expires}
                    push = session.get('push')
                    if self.valid_push_token(push):
                        self.sessions[key]['push'] = push
                    if session.get('paired') is True or self.valid_push_token(push):
                        self.sessions[key]['paired'] = True
                        self.sessions[key]['notification_preferences'] = self._notification_preferences(session)
                # Remove expired/malformed records on restore, without extending TTL.
                if self.sessions != saved['sessions']:
                    self._persist()
            except FileNotFoundError:
                pass
            except (OSError, ValueError, TypeError, RecursionError):
                self.sessions = {}

    def _persist(self):
        """Caller holds self.lock. Atomic replacement never writes raw cookies."""
        if not self.persistent:
            return
        temporary = None
        try:
            with tempfile.NamedTemporaryFile(mode='w', encoding='utf-8', dir=self.session_file.parent,
                                             prefix='.control-auth-', suffix='.tmp', delete=False) as output:
                temporary = output.name
                json.dump({'version': self.SESSION_VERSION, 'sessions': self.sessions}, output,
                          separators=(',', ':'), allow_nan=False)
                output.flush()
                os.fsync(output.fileno())
            os.replace(temporary, self.session_file)
            self.persistence_error = ''
        except (OSError, ValueError, TypeError):
            # Keep local control available if the user profile is temporarily
            # unwritable; this session simply will not survive that restart.
            self.persistence_error = 'Không lưu được phiên ghép nối'
        finally:
            if temporary:
                try:
                    os.unlink(temporary)
                except OSError:
                    pass

    def _prune(self, now):
        previous = len(self.sessions)
        self.sessions = {key: value for key, value in self.sessions.items() if value['expires'] > now}
        return len(self.sessions) != previous

    def pairing(self):
        with self.lock:
            self.pair = (secrets.token_urlsafe(12), time.time() + 600)
            return {'code': self.pair[0], 'expires_at': self.pair[1]}

    @staticmethod
    def _pair_secret(value):
        if not isinstance(value, str) or len(value) != 64 or any(c not in '0123456789abcdef' for c in value):
            raise ControlError('Yêu cầu ghép nối không hợp lệ', 400)
        return value

    def _prune_pairs(self, now):
        self.pair_requests = {key: value for key, value in self.pair_requests.items() if value['expires_at'] > now}

    @staticmethod
    def _pair_view(key, value):
        return {name: value[name] for name in ('label', 'state', 'created_at', 'expires_at')} | {'request_id': key}

    def request_pair(self, nonce, label='Điện thoại'):
        nonce = self._pair_secret(nonce)
        if not isinstance(label, str):
            raise ControlError('Tên thiết bị không hợp lệ')
        label = ' '.join(label.split())[:40] or 'Điện thoại'
        with self.lock:
            now = time.time()
            self._prune_pairs(now)
            hashed = self._key(nonce)
            for key, value in self.pair_requests.items():
                if secrets.compare_digest(value['nonce_hash'], hashed):
                    return self._pair_view(key, value)
            while self.pair_attempts and self.pair_attempts[0] <= now - 600:
                self.pair_attempts.popleft()
            if len(self.pair_attempts) >= 10 or sum(v['state'] != 'rejected' for v in self.pair_requests.values()) >= 8:
                raise ControlError('Có quá nhiều yêu cầu ghép nối. Thử lại sau.', 429)
            self.pair_attempts.append(now)
            key = secrets.token_hex(32)
            value = {'nonce_hash': hashed, 'label': label, 'state': 'pending', 'created_at': now, 'expires_at': now + 120}
            self.pair_requests[key] = value
            return self._pair_view(key, value)

    def _find_pair(self, request_id, nonce):
        self._pair_secret(request_id)
        self._pair_secret(nonce)
        self._prune_pairs(time.time())
        value = self.pair_requests.get(request_id)
        if not value or not secrets.compare_digest(value['nonce_hash'], self._key(nonce)):
            raise ControlError('Yêu cầu ghép nối không còn hiệu lực', 404)
        return value

    def pair_status(self, request_id, nonce):
        with self.lock:
            return self._pair_view(request_id, self._find_pair(request_id, nonce))

    def pending_pairs(self):
        with self.lock:
            self._prune_pairs(time.time())
            return [self._pair_view(key, value) for key, value in self.pair_requests.items()]

    def approve_pair(self, request_id, decision):
        self._pair_secret(request_id)
        if decision not in {'approve', 'reject'}:
            raise ControlError('Lựa chọn không hợp lệ')
        with self.lock:
            self._prune_pairs(time.time())
            value = self.pair_requests.get(request_id)
            if not value:
                raise ControlError('Yêu cầu ghép nối đã hết hạn', 404)
            if value['state'] != 'pending':
                raise ControlError('Yêu cầu này đã được xử lý', 409)
            value['state'] = 'approved' if decision == 'approve' else 'rejected'
            return self._pair_view(request_id, value)

    def _new_session(self, now, *, paired=False):
        token, csrf = secrets.token_urlsafe(32), secrets.token_urlsafe(24)
        self.sessions[self._key(token)] = {'csrf': csrf, 'expires': now + (self.PAIRED_SECONDS if paired else self.SESSION_SECONDS)}
        if paired:
            self.sessions[self._key(token)]['paired'] = True
            self.sessions[self._key(token)]['notification_preferences'] = self._notification_preferences({})
        self._prune(now)
        self._persist()
        return token, csrf

    def claim_pair(self, request_id, nonce):
        with self.lock:
            value = self._find_pair(request_id, nonce)
            if value['state'] != 'approved':
                raise ControlError('Máy tính chưa cho phép kết nối', 409)
            credentials = self._new_session(time.time(), paired=True)
            del self.pair_requests[request_id]
            return credentials

    def login(self, code=None, local=False):
        with self.lock:
            now = time.time()
            while self.attempts and self.attempts[0] < now - 600:
                self.attempts.popleft()
            if not local:
                if len(self.attempts) >= 10:
                    raise ControlError("Thử lại sau 10 phút", 429)
                self.attempts.append(now)
                if not isinstance(code, str) or not self.pair or now > self.pair[1] or not secrets.compare_digest(code, self.pair[0]):
                    raise ControlError("Mã ghép nối sai hoặc đã hết hạn", 401)
                self.pair = None
            return self._new_session(now, paired=not local)

    def check(self, token, csrf=None):
        if not isinstance(token, str) or not token or len(token) > 512:
            return None
        with self.lock:
            if self._prune(time.time()):
                self._persist()
            session = self.sessions.get(self._key(token))
            if not session:
                return None
            if csrf is not None and not secrets.compare_digest(str(csrf), session['csrf']):
                return None
            if session.get('paired') and session['expires'] < time.time() + self.PAIRED_SECONDS - 86400:
                session['expires'] = time.time() + self.PAIRED_SECONDS
                self._persist()
            return session['csrf']

    def is_paired(self, token):
        with self.lock:
            session = self.sessions.get(self._key(token))
            return bool(session and session['expires'] > time.time() and session.get('paired') is True)

    def revoke(self, token=None):
        """Forget one paired device, or all devices when no cookie is supplied."""
        with self.lock:
            if token is None:
                self.sessions.clear()
            elif isinstance(token, str):
                self.sessions.pop(self._key(token), None)
            self._prune(time.time())
            self._persist()

    @staticmethod
    def valid_push_token(value):
        return (isinstance(value, str) and 20 <= len(value) <= 1024
                and all(c.isascii() and (c.isalnum() or c in ':_.-') for c in value))

    def set_push_token(self, token, push):
        with self.lock:
            session = self.sessions.get(self._key(token))
            if not session or session['expires'] <= time.time():
                raise ControlError('Phiên ghép nối đã hết hạn', 401)
            if push is not None:
                for other in self.sessions.values():
                    if other is not session and other.get('push') == push:
                        other.pop('push', None)
                session['push'] = push
            else:
                session.pop('push', None)
            self._persist()

    @staticmethod
    def _notification_preferences(session):
        saved = session.get('notification_preferences')
        saved = saved if isinstance(saved, dict) else {}
        return {kind: saved[kind] if type(saved.get(kind)) is bool else True
                for kind in ('questions', 'completions')}

    def _notification_session(self, token):
        """Caller holds self.lock; preferences belong to a paired bearer, not a host."""
        if not isinstance(token, str) or not token or len(token) > 512:
            raise ControlError('Phiên ghép nối đã hết hạn', 401)
        session = self.sessions.get(self._key(token))
        if not session or session['expires'] <= time.time():
            raise ControlError('Phiên ghép nối đã hết hạn', 401)
        if session.get('paired') is not True:
            raise ControlError('Tùy chọn thông báo này dành cho thiết bị đã ghép nối', 403)
        return session

    def get_notification_preferences(self, token):
        with self.lock:
            return self._notification_preferences(self._notification_session(token))

    def set_notification_preferences(self, token, patch):
        if (not isinstance(patch, dict) or not patch or set(patch) - {'questions', 'completions'}
                or any(type(value) is not bool for value in patch.values())):
            raise ControlError('Tùy chọn thông báo không hợp lệ', 400)
        with self.lock:
            session = self._notification_session(token)
            previous = copy.deepcopy(session.get('notification_preferences'))
            existed = 'notification_preferences' in session
            preferences = self._notification_preferences(session) | patch
            session['notification_preferences'] = preferences
            self._persist()
            if self.persistent and self.persistence_error:
                if existed:
                    session['notification_preferences'] = previous
                else:
                    session.pop('notification_preferences', None)
                raise ControlError('Không lưu được tùy chọn thông báo', 500)
            return dict(preferences)

    def push_tokens(self, kind=None):
        if kind not in (None, 'questions', 'completions'):
            raise ControlError('Loại thông báo không hợp lệ', 400)
        with self.lock:
            now = time.time()
            return tuple({row['push'] for row in self.sessions.values()
                          if row['expires'] > now and 'push' in row
                          and (kind is None or self._notification_preferences(row)[kind])})[:16]


class AppServer:
    def __init__(self, command, callback, cwd):
        self.callback, self.sequence = callback, 0
        self.lock, self.write_lock = threading.Lock(), threading.Lock()
        self.waiters = {}
        self.closed = False
        flags = 0x08000000 if os.name == 'nt' else 0
        self.process = subprocess.Popen(command, cwd=cwd, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                        stderr=subprocess.DEVNULL, creationflags=flags)
        self.reader = threading.Thread(target=self._read, daemon=True, name='monitor-app-server')
        self.reader.start()

    def send(self, message):
        data = (json.dumps(message, ensure_ascii=False, allow_nan=False) + '\n').encode('utf-8')
        if len(data) > MAX_NATIVE_FRAME_BYTES:
            raise ControlError('Tổng dữ liệu vượt giới hạn truyền của kết nối Codex; chưa gửi nội dung nào', 413)
        with self.write_lock:
            if self.process.poll() is not None:
                raise ControlError("Mất kết nối Codex", 503)
            try:
                self.process.stdin.write(data)
                self.process.stdin.flush()
            except (OSError, ValueError):
                raise ControlError("Không xác định tin đã được gửi chưa; kiểm tra phiên trước khi gửi lại", 503)

    def rpc(self, method, params, timeout=35):
        with self.lock:
            self.sequence += 1
            key = self.sequence
            waiter = self.waiters[key] = queue.Queue(1)
        try:
            self.send({'jsonrpc': '2.0', 'id': key, 'method': method, 'params': params})
            try:
                reply = waiter.get(timeout=timeout)
            except queue.Empty:
                raise ControlError("Codex chưa xác nhận; không gửi lại thao tác này", 504)
            if 'error' in reply:
                raise ControlError(str(reply['error'].get('message', 'Codex từ chối yêu cầu'))[:1000], 409)
            return reply.get('result', {})
        finally:
            with self.lock:
                self.waiters.pop(key, None)

    def _read(self):
        try:
            while True:
                line = self.process.stdout.readline(8 * 1024 * 1024 + 1)
                if not line:
                    break
                if len(line) > 8 * 1024 * 1024:
                    break
                try:
                    message = json.loads(line)
                    if 'method' in message:
                        self.callback(self, message)
                    else:
                        with self.lock:
                            waiter = self.waiters.get(message.get('id'))
                        if waiter:
                            waiter.put_nowait(message)
                except (ValueError, TypeError, queue.Full):
                    continue
        finally:
            self.closed = True
            with self.lock:
                for waiter in self.waiters.values():
                    try:
                        waiter.put_nowait({'error': {'message': 'Kết nối Codex đã đóng'}})
                    except queue.Full:
                        pass
            self.callback(self, {'method': '_disconnected', 'params': {}})

    def close(self):
        try:
            self.process.stdin.close()
            self.process.wait(timeout=3)
        except (OSError, subprocess.TimeoutExpired):
            self.process.terminate()
            try:
                self.process.wait(timeout=3)
            except subprocess.TimeoutExpired:
                self.process.kill()


class Controller:
    REQUESTS = {'item/tool/requestUserInput', 'item/commandExecution/requestApproval',
                'item/fileChange/requestApproval', 'item/permissions/requestApproval', 'mcpServer/elicitation/request'}

    def __init__(self, folder, root, command=None, notifier=None, resume_guard=None):
        self.folder, self.root = Path(folder), Path(root)
        self.folder.mkdir(parents=True, exist_ok=True)
        installed = Path(os.environ.get('LOCALAPPDATA', '')) / 'Programs/OpenAI/Codex/bin/codex.exe'
        override = os.environ.get('CODEX_COCKPIT_CODEX', '').strip()
        binary = override or (str(installed) if installed.is_file() else shutil.which('codex.exe') or shutil.which('codex') or str(installed))
        # This dedicated runtime relinquishes idle writers after unsubscribe.
        # Leave the user's Desktop/CLI configuration and active turns untouched.
        self.command = command or [binary, '-c', 'thread_unload_delay_secs=0', 'app-server', '--stdio']
        self.notifier = notifier
        self.resume_guard = resume_guard
        self.idle_resume_guard = None
        self.lock, self.actions = threading.RLock(), threading.Lock()
        self.connection = None
        self.threads, self.pending, self.operations = {}, {}, {}
        self.version, self.error = 0, ''
        self._deltas = {}
        self._activity_revisions, self._released = {}, set()
        self._closed = False
        try:
            saved = json.loads((self.folder / 'control-threads.json').read_text(encoding='utf-8'))
            for item in saved:
                item = {key: item[key] for key in ('id', 'cwd', 'title')}
                identifier(item['id'])
                self.threads[item['id']] = {**item, 'status': 'disconnected', 'turn_id': None, 'messages': []}
        except (OSError, ValueError, TypeError, KeyError):
            pass
        try:
            self.operations = json.loads((self.folder / 'control-operations.json').read_text(encoding='utf-8'))
        except (OSError, ValueError):
            pass

    def _save(self):
        data = [{k: t[k] for k in ('id', 'cwd', 'title')} for t in self.threads.values()]
        target = self.folder / 'control-threads.json'
        temporary = target.with_suffix('.tmp')
        temporary.write_text(json.dumps(data, ensure_ascii=False), encoding='utf-8')
        temporary.replace(target)

    def _connect(self):
        if self.connection and not self.connection.closed and self.connection.process.poll() is None:
            return self.connection
        if self.connection and self.connection.process.poll() is None:
            self.connection.close()
        connection = AppServer(self.command, self._event, self.root)
        try:
            connection.rpc('initialize', {'clientInfo': {'name': 'codex_pool_monitor', 'title': 'Cockdex', 'version': '0.1.5'},
                                          'capabilities': {'experimentalApi': True}})
            connection.send({'jsonrpc': '2.0', 'method': 'initialized', 'params': {}})
        except Exception:
            connection.close()
            raise
        self.connection = connection
        self.error = ''
        return connection

    def _message(self, thread, key, role, value, append=False, images=None, metadata=None):
        if role == 'assistant' and is_account_switch_notice(key):
            role = 'provider_notice'
        messages = thread['messages']
        item = next((m for m in reversed(messages) if m['id'] == key), None)
        if item is None:
            item = {'id': key, 'role': role, 'text': ''}
            messages.append(item)
        body = item['text'] + value if append else value
        # Admitted collaborator bodies already have the 2MiB native-envelope
        # bound. Do not silently drop their beginning without a lazy pointer.
        item['text'] = body if role == 'collaborator' else body[-100000:]
        if role == 'collaborator' and isinstance(metadata, dict):
            item['role'] = item['kind'] = 'collaborator'
            for field in COLLABORATOR_FIELDS:
                item.pop(field, None)
                if field in metadata:
                    item[field] = copy.deepcopy(metadata[field])
            if isinstance(metadata.get('automation'), dict):
                item['automation'] = copy.deepcopy(metadata['automation'])
        if images is not None:
            item['images'] = images
            item['image_count'] = len(images)
            # Bound cached preview bytes; the authoritative images remain in
            # native history and do not need to fill every state projection.
            budget = 8 * 1024 * 1024
            for message in reversed(messages):
                size = sum(len(image) for image in message.get('images', []))
                if size > budget:
                    message.pop('images', None)
                else:
                    budget -= size
        if len(messages) > 300:
            del messages[:-300]

    def _collaborator_item(self, thread, item):
        projected = project_control_item(item, thread['id'])
        if not projected:
            return False
        metadata = {'owner_thread_id': thread['id'], 'recipient_thread_id': thread['id'], 'direction': 'incoming', **projected}
        self._message(thread, projected['message_id'], 'collaborator', projected['text'], metadata=metadata)
        return True

    def _flush_deltas(self, thread_id=None, item_id=None):
        for key in list(self._deltas):
            tid, item = key
            if (thread_id is not None and tid != thread_id) or (item_id is not None and item != item_id):
                continue
            chunks = self._deltas.pop(key)
            thread = self.threads.get(tid)
            if thread:
                self._message(thread, item, 'assistant', ''.join(chunks), True)

    def _event(self, connection, event):
        method, params = event.get('method'), event.get('params') or {}
        notify = release = completion = None
        with self.lock:
            # A late callback on an old transport cannot change a replacement's
            # requests, turn ownership, or cache revision.
            if self.connection is not None and self.connection is not connection:
                return
            controls = getattr(self, 'chat_controls_observer', None)
            if controls is not None and 'id' not in event and controls.owner.connection is connection:
                controls.observe(method, params)
            if method not in self.REQUESTS | {'_disconnected', 'serverRequest/resolved', 'turn/started',
                                             'turn/completed', 'thread/closed', 'item/agentMessage/delta',
                                             'item/started', 'item/completed', 'error'}:
                if 'id' in event:
                    connection.send({'jsonrpc': '2.0', 'id': event['id'], 'error': {'code': -32601, 'message': 'Unsupported monitor request'}})
                return
            self.version += 1
            if method == '_disconnected':
                # A replacement connection must not be invalidated by the old reader.
                if self.connection is not None and self.connection is not connection:
                    return
                self._flush_deltas()
                for thread in self.threads.values():
                    thread['status'], thread['turn_id'] = 'disconnected', None
                    thread.pop('runtime_notice', None)
                for key in list(self.pending):
                    self._resolve(key)
                self.error = 'Kết nối điều khiển đã đóng. Lịch sử Cockdex vẫn hoạt động.'
                return
            thread_id = params.get('threadId')
            thread = self.threads.get(thread_id)
            if 'id' in event:
                if not thread or method not in self.REQUESTS:
                    connection.send({'jsonrpc': '2.0', 'id': event['id'], 'error': {'code': -32601, 'message': 'Unsupported monitor request'}})
                    return
                if any(r['connection'] is connection and r['rpc_id'] == event['id'] and r['thread_id'] == thread_id
                       for r in self.pending.values()):
                    return
                # Request IDs may be reused after a new transport. Opaque browser keys never are.
                key = secrets.token_urlsafe(18)
                request = {'key': key, 'rpc_id': event['id'], 'method': method, 'params': copy.deepcopy(params),
                           'thread_id': thread_id, 'turn_id': params.get('turnId'), 'created_at': time.time(),
                           'connection': connection, 'state': 'pending'}
                item = next((m for m in reversed(thread['messages']) if m['id'] == params.get('itemId')), None)
                if item and item.get('item'):
                    request['item'] = item['item']
                self.pending[key] = request
                notify = (key, thread_id, thread['title'], copy.deepcopy({k: v for k, v in request.items() if k != 'connection'}))
            elif method == 'serverRequest/resolved':
                for key, request in list(self.pending.items()):
                    if request['connection'] is connection and request['rpc_id'] == params.get('requestId') and request['thread_id'] == thread_id:
                        self._resolve(key)
            elif thread:
                if method == 'turn/started':
                    thread.pop('runtime_notice', None)
                    self._activity_revisions[thread_id] = self._activity_revisions.get(thread_id, 0) + 1
                    self._released.discard(thread_id)
                    thread['turn_id'], thread['status'] = params.get('turn', {}).get('id'), 'running'
                    thread['turn_status'], thread['turn_error'] = 'running', None
                elif method in {'turn/completed', 'thread/closed'}:
                    completed = params.get('turn', {}).get('id')
                    if completed and thread['turn_id'] and completed != thread['turn_id']:
                        return  # An old completion cannot retire a newer turn.
                    self._flush_deltas(thread_id)
                    thread.pop('runtime_notice', None)
                    thread['status'], thread['turn_id'] = 'idle', None
                    outcome, detail = terminal_outcome(params.get('turn', {})) if method == 'turn/completed' else ('stopped', None)
                    thread['turn_status'] = outcome
                    thread['turn_error'] = {**detail, 'turn_id': completed, 'at': time.time()} if detail else None
                    if outcome in {'failed', 'blocked', 'cancelled'}:
                        thread['status'] = outcome
                    for key, request in list(self.pending.items()):
                        if request['thread_id'] == thread_id and (not completed or request['turn_id'] == completed):
                            self._resolve(key)
                    error = params.get('turn', {}).get('error')
                    if error:
                        message = str(error.get('message', error)) if isinstance(error, dict) else str(error)
                        if not any(item.get('role') == 'error' and item.get('text') == message for item in thread['messages'][-4:]):
                            self._message(thread, 'error-' + str(time.time_ns()), 'error', message)
                    if method == 'turn/completed':
                        if outcome == 'completed' and params.get('turn', {}).get('status') == 'completed':
                            key = 'task-complete-' + hashlib.sha256((thread_id + ':' + str(completed)).encode()).hexdigest()[:40]
                            final = next((m['text'] for m in reversed(thread['messages']) if m['role'] == 'assistant'), '')
                            completion = (key, thread_id, thread['title'], final)
                        revision = self._activity_revisions.get(thread_id, 0) + 1
                        self._activity_revisions[thread_id] = revision
                        release = (connection, thread_id, revision)
                    else:
                        self._released.add(thread_id)
                elif method == 'item/agentMessage/delta':
                    thread.pop('runtime_notice', None)
                    key = (thread_id, params.get('itemId', ''))
                    chunks = self._deltas.setdefault(key, [])
                    chunks.append(params.get('delta', ''))
                    if len(chunks) >= 512:
                        self._flush_deltas(*key)
                elif method in {'item/started', 'item/completed'}:
                    thread.pop('runtime_notice', None)
                    item = params.get('item', {})
                    kind, key = item.get('type'), item.get('id', '')
                    if method == 'item/completed':
                        self._collaborator_item(thread, item)
                    if kind == 'agentMessage':
                        self._flush_deltas(thread_id, key)
                        self._message(thread, key, 'assistant', item.get('text', ''))
                    elif kind == 'userMessage':
                        value = '\n'.join(c.get('text', '') for c in item.get('content', []) if c.get('type') == 'text')
                        images = [c['url'] for c in item.get('content', []) if c.get('type') == 'image'
                                  and isinstance(c.get('url'), str) and c['url'].startswith('data:image/')]
                        # Item events can arrive before the turn/start RPC result
                        # and can be interleaved with tool events.
                        provisional = next((m for m in reversed(thread['messages'])
                                            if m.get('provisional') and m['text'] == value), None)
                        if provisional:
                            thread['messages'].remove(provisional)
                        self._message(thread, key, 'user', value, images=images)
                    elif kind in {'commandExecution', 'fileChange', 'mcpToolCall'}:
                        self._message(thread, key, 'tool', item.get('command') or item.get('tool') or 'Thay đổi tệp')
                        next(m for m in thread['messages'] if m['id'] == key)['item'] = copy.deepcopy(item)
                elif method == 'error':
                    if params.get('turnId') and thread['turn_id'] and params['turnId'] != thread['turn_id']:
                        return  # A delayed failure must not replace a newer turn's progress.
                    thread['runtime_notice'] = runtime_notice(params.get('error', {}), params.get('willRetry') is True)
                    if params.get('willRetry') is not True:
                        message = thread['runtime_notice']['message']
                        if not any(item.get('role') == 'error' and item.get('text') == message for item in thread['messages'][-4:]):
                            self._message(thread, 'error-' + str(time.time_ns()), 'error', message)
        if notify and self.notifier:
            self.notifier.show(*notify)
        if completion and self.notifier and hasattr(self.notifier, 'show_completed'):
            self.notifier.show_completed(*completion)
        if release:
            # RPCs must never block the transport reader that delivers replies.
            threading.Thread(target=self._release_idle, args=release, daemon=True,
                             name='cockpit-idle-release').start()

    def _release_idle(self, connection, thread_id, revision):
        with self.actions:
            with self.lock:
                thread = self.threads.get(thread_id)
                if (self._closed or connection is not self.connection or not thread
                        or thread['status'] not in {'idle', 'failed', 'blocked', 'cancelled'} or thread.get('turn_id')
                        or self._activity_revisions.get(thread_id) != revision
                        or any(r['thread_id'] == thread_id for r in self.pending.values())):
                    return
            try:
                result = connection.rpc('thread/unsubscribe', {'threadId': thread_id})
                if result.get('status') not in {'unsubscribed', 'notSubscribed', 'notLoaded'}:
                    return
                with self.lock:
                    self._released.add(thread_id)
                # Native unsubscribe acknowledges removal before asynchronous
                # teardown. Serialize the short drain with sends so next resume
                # does not race the server's closing state.
                deadline = time.monotonic() + 2
                while result.get('status') != 'notLoaded' and time.monotonic() < deadline:
                    loaded = connection.rpc('thread/loaded/list', {})
                    if thread_id not in loaded.get('data', []):
                        break
                    time.sleep(.02)
            except (ControlError, OSError):
                # Keep the visible history/status. Never claim a failed RPC
                # released a writer, or interrupt another running conversation.
                return

    def _resolve(self, key):
        request = self.pending.pop(key, None)
        if request and self.notifier:
            self.notifier.remove(key)

    def snapshot(self, thread_id=None, summary=False, version=None):
        with self.lock:
            if version is not None and version == self.version:
                return {'version': self.version, 'unchanged': True}
            self._flush_deltas(thread_id if not summary else None)
            threads = []
            for item in self.threads.values():
                thread = {k: v for k, v in item.items() if k != 'messages'}
                if not summary and (not thread_id or thread_id == item['id']):
                    thread['messages'] = copy.deepcopy(item['messages'])
                threads.append(thread)
            return {'version': self.version, 'connected': bool(self.connection and not self.connection.closed and self.connection.process.poll() is None),
                    'threads': threads,
                    'pending': [{k: copy.deepcopy(v) for k, v in req.items() if k not in {'connection', 'rpc_id'}} for req in self.pending.values()],
                    'error': self.error}

    def perform(self, body):
        operation = identifier(body.get('operation_id'))
        digest = hashlib.sha256(json.dumps(body, sort_keys=True, ensure_ascii=False).encode()).hexdigest()
        with self.actions:
            prior = self.operations.get(operation)
            if prior:
                if prior['digest'] != digest:
                    raise ControlError("Mã thao tác đã được dùng với nội dung khác", 409)
                if prior['state'] != 'complete':
                    raise ControlError(prior.get('error') or 'Thao tác chưa xác định kết quả; không gửi lại', prior.get('status', 409))
                return prior['result']
            self.operations[operation] = {'digest': digest, 'state': 'sending', 'at': time.time()}
            self._save_operations()
            try:
                result = self._perform(body)
            except Exception as exc:
                self.operations[operation].update(state='failed', error=str(exc)[:1000], status=getattr(exc, 'status', 500))
                self._save_operations()
                raise
            self.operations[operation].update(state='complete', result=result)
            self._save_operations()
            return result

    def _save_operations(self):
        # Keep tombstones for a week; never allow a late network retry to repeat a write.
        self.operations = {k: v for k, v in self.operations.items() if v.get('at', 0) > time.time() - 7 * 86400}
        target = self.folder / 'control-operations.json'
        temporary = target.with_suffix('.tmp')
        temporary.write_text(json.dumps(self.operations, ensure_ascii=False), encoding='utf-8')
        temporary.replace(target)

    def _perform(self, body):
        action = body.get('action')
        if action not in {'attach', 'create', 'respond', 'send', 'interrupt'}:
            raise ControlError('Thao tác không được hỗ trợ')
        if action == 'attach':
            thread_id = identifier(body.get('thread_id'))
            if thread_id in self.threads:
                return {'thread_id': thread_id}
            if not self.resume_guard:
                raise ControlError('Chưa có đường tiếp nhận phiên này', 409)
            candidate = self.resume_guard(thread_id)
            if not candidate.get('eligible'):
                raise ControlError(candidate.get('reason', 'Phiên đang được ứng dụng khác quản lý'), 409)
            connection = self._connect()
            result = connection.rpc('thread/resume', {'threadId': thread_id, 'excludeTurns': False})
            if result.get('thread', {}).get('id') != thread_id:
                raise ControlError('Codex trả về sai phiên', 409)
            with self.lock:
                thread = {'id': thread_id, 'cwd': candidate['cwd'], 'title': candidate['title'],
                          'status': 'idle', 'turn_id': None, 'messages': []}
                self.threads[thread_id] = thread
                self._hydrate(thread, result.get('thread', {}))
                self._save()
                self.version += 1
            return {'thread_id': thread_id}
        if action == 'create':
            supplied_cwd = body.get('cwd')
            if supplied_cwd is None or supplied_cwd == '':
                cwd = self.folder / 'QuickChats'
                cwd.mkdir(parents=True, exist_ok=True)
            else:
                cwd = Path(text(supplied_cwd, 32000))
            if not cwd.is_absolute():
                raise ControlError('Cần đường dẫn thư mục đầy đủ')
            cwd = cwd.resolve()
            if not cwd.is_dir():
                raise ControlError('Thư mục làm việc không tồn tại')
            supplied_title = body.get('title')
            first_message = body.get('text')
            if first_message is not None:
                first_message = text(first_message)
            title = (text(supplied_title, 200) if supplied_title not in (None, '') else
                     first_message.strip().splitlines()[0][:80] if first_message else 'Chat mới')
            connection = self._connect()
            result = connection.rpc('thread/start', {'cwd': str(cwd), 'approvalPolicy': 'on-request', 'sandbox': 'workspace-write'})
            item = result['thread']
            thread_id = identifier(item['id'])
            with self.lock:
                self.threads[thread_id] = {'id': thread_id, 'title': title, 'cwd': str(cwd), 'status': 'idle', 'turn_id': None, 'messages': []}
                self._save()
                self.version += 1
            return {'thread_id': thread_id}
        if action == 'respond':
            return self.respond(body)
        thread_id = identifier(body.get('thread_id'))
        with self.lock:
            thread = self.threads.get(thread_id)
            if not thread:
                raise ControlError('Phiên này chỉ xem; Cockdex không sở hữu kết nối điều khiển', 409)
            disconnected = thread['status'] == 'disconnected'
        connection = self._connect()
        if disconnected or thread_id in self._released:
            # Resume only sessions created and saved by this controller.
            guard = self.idle_resume_guard or self.resume_guard
            if thread_id in self._released and guard:
                candidate = guard(thread_id)
                if not candidate.get('eligible'):
                    raise ControlError(candidate.get('reason', 'Phiên không còn có thể tiếp tục'), 409)
            result = connection.rpc('thread/resume', {'threadId': thread_id, 'excludeTurns': False})
            if result.get('thread', {}).get('id') != thread_id:
                raise ControlError('Codex trả về sai phiên', 409)
            with self.lock:
                thread['status'] = 'idle'
                self._released.discard(thread_id)
                self._hydrate(thread, result.get('thread', {}))
                self.version += 1
        if action == 'send':
            images = _input_images(body.get('images'))
            raw_text = body.get('text')
            if images:
                if raw_text is None or raw_text == '':
                    value = ''
                else:
                    value = text(raw_text)
            else:
                value = text(raw_text)
            with self.lock:
                self._activity_revisions[thread_id] = self._activity_revisions.get(thread_id, 0) + 1
                running, turn_id = thread['status'] == 'running', thread['turn_id']
                if any(r['thread_id'] == thread_id for r in self.pending.values()):
                    raise ControlError('Hãy trả lời yêu cầu đang chờ trước khi gửi tin mới', 409)
                if running and not turn_id:
                    raise ControlError('Chưa nhận được mã lượt đang chạy', 409)
                thread['messages'].append({'id': body['operation_id'], 'role': 'user', 'text': value,
                                           'images': images, 'provisional': True})
                if thread['title'] == 'Chat mới' and not any(m['role'] == 'user' for m in thread['messages'][:-1]):
                    thread['title'] = value.strip().splitlines()[0][:80] if value.strip() else 'Ảnh đính kèm'
                    self._save()
                self.version += 1
            payload_input = ([{'type': 'text', 'text': value}] if value else []) + [
                {'type': 'image', 'url': image} for image in images
            ]
            if not payload_input:
                raise ControlError('Tin nhắn phải có nội dung hoặc ảnh đính kèm')
            payload = {'threadId': thread_id, 'input': payload_input,
                       'clientUserMessageId': body['operation_id']}
            try:
                if running:
                    result = connection.rpc('turn/steer', {**payload, 'expectedTurnId': turn_id})
                else:
                    result = connection.rpc('turn/start', payload)
            except ControlError as exc:
                with self.lock:
                    provisional = next((m for m in thread['messages'] if m['id'] == body['operation_id'] and m.get('provisional')), None)
                    if provisional:
                        if exc.status < 500:
                            thread['messages'].remove(provisional)
                        else:
                            provisional['delivery_state'] = 'uncertain'
                        self.version += 1
                raise
            with self.lock:
                # A fast turn can finish before the RPC result arrives. Events own status.
                self.version += 1
            return {'accepted': True, 'thread_id': thread_id}
        if action == 'interrupt':
            with self.lock:
                turn_id = thread['turn_id']
            if not turn_id:
                raise ControlError('Phiên không có lượt đang chạy', 409)
            connection.rpc('turn/interrupt', {'threadId': thread_id, 'turnId': turn_id})
            return {'accepted': True}
        raise ControlError('Thao tác không được hỗ trợ')

    def _hydrate(self, thread, data):
        for turn in data.get('turns', [])[-20:]:
            for item in turn.get('items', [])[-100:]:
                self._collaborator_item(thread, item)
                kind = item.get('type')
                if kind == 'agentMessage':
                    self._message(thread, item.get('id', ''), 'assistant', item.get('text', ''))
                elif kind == 'userMessage':
                    value = '\n'.join(c.get('text', '') for c in item.get('content', []) if c.get('type') == 'text')
                    images = [c['url'] for c in item.get('content', []) if c.get('type') == 'image'
                              and isinstance(c.get('url'), str) and c['url'].startswith('data:image/')]
                    self._message(thread, item.get('id', ''), 'user', value, images=images)

    def respond(self, body):
        with self.lock:
            request = self.pending.get(body.get('request_key'))
            if not request or request['state'] != 'pending':
                raise ControlError('Yêu cầu đã được xử lý hoặc hết hiệu lực', 409)
            if body.get('thread_id') != request['thread_id']:
                raise ControlError('Yêu cầu không thuộc phiên này', 409)
            connection = request['connection']
            if connection is not self.connection or connection.closed or connection.process.poll() is not None:
                raise ControlError('Kết nối sở hữu yêu cầu đã đóng', 409)
            method, params = request['method'], request['params']
            answer = body.get('response')
            if not isinstance(answer, dict):
                raise ControlError('Đáp án không hợp lệ')
            if method == 'item/tool/requestUserInput':
                answers = answer.get('answers')
                questions = params.get('questions', [])
                if set(answer) != {'answers'} or not isinstance(answers, dict) or (answers and set(answers) != {q['id'] for q in questions}):
                    raise ControlError('Cần trả lời đúng từng mã câu hỏi')
                for values in answers.values():
                    if not isinstance(values, dict) or set(values) != {'answers'} or not isinstance(values['answers'], list) or len(values['answers']) != 1:
                        raise ControlError('Đáp án câu hỏi không hợp lệ')
                    text(values['answers'][0], 16000)
                response = {'answers': answers}
            elif method in {'item/commandExecution/requestApproval', 'item/fileChange/requestApproval'}:
                decision = answer.get('decision')
                validate_approval_decision(params, decision, method == 'item/fileChange/requestApproval')
                if decision in ('accept', 'acceptForSession') and method == 'item/fileChange/requestApproval' and not request.get('item', {}).get('changes'):
                    raise ControlError('Chưa có chi tiết thay đổi tệp để duyệt', 409)
                response = {'decision': decision}
            elif method == 'item/permissions/requestApproval':
                response = validate_permission_response(params, answer)
            elif method == 'mcpServer/elicitation/request':
                action = answer.get('action')
                if action not in {'accept', 'decline', 'cancel'}:
                    raise ControlError('Lựa chọn không hợp lệ')
                response = {'action': action}
                if action == 'accept' and params.get('mode') != 'url':
                    validate_form(params.get('requestedSchema'), answer.get('content'),
                                  extended=params.get('mode') in {'openai/form', 'openaiForm'})
                    response['content'] = answer['content']
                metadata = elicitation_metadata(params, answer)
                if metadata is not None:
                    response['_meta'] = metadata
            else:
                raise ControlError('Loại yêu cầu chưa được hỗ trợ')
            request['state'] = 'sending'
            try:
                connection.send({'jsonrpc': '2.0', 'id': request['rpc_id'], 'result': response})
            except Exception:
                request['state'] = 'uncertain'
                self.version += 1
                raise
            # Keep it until serverRequest/resolved: writing isn't proof of resolution.
            self.version += 1
            return {'submitted': True, 'request_key': request['key']}

    def close(self):
        self._closed = True
        if self.connection:
            self.connection.close()
