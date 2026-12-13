"""Authenticated human controls, routed only to an existing chat owner.

The durable operation reservation precedes dispatch. A lost response, process
restart or a new Desktop epoch never turns the same UUID into another write.
"""
import copy
import hashlib
import json
from pathlib import Path
import sqlite3
import threading
import uuid
from contextlib import contextmanager

from control import ControlError, identifier
from desktop_relay import RelayError
from native_thread_controls import NativeThreadControls
from native_command_registry import ACTION_FIELDS, CATALOGS


class ConnectionOwner:
    def __init__(self, controller, connection):
        self.controller, self.connection = controller, connection
        self.epoch = str(uuid.uuid4())
        self._commands_verified = None

    @property
    def commands_verified(self):
        if self._commands_verified is not None:
            return self._commands_verified
        self._commands_verified = False
        try:
            from engine_compatibility import chat_controls_contract
            contract, contract_sha = chat_controls_contract()
            # Bind evidence to this retained process launch, not a mutable
            # controller preference that may already target a future launch.
            arguments = self.connection.process.args
            if not isinstance(arguments, (tuple, list)) or not arguments:
                return False
            executable = Path(arguments[0]).resolve(strict=True)
            with executable.open('rb') as stream:
                engine_sha = hashlib.file_digest(stream, 'sha256').hexdigest()
            if engine_sha == contract.get('engineSha256'):
                self._commands_verified = True
            else:
                # Read already-reviewed structural evidence only. Never launch
                # a checker, engine or recipient from a user catalog read.
                plan = Path.home() / '.cockdex/desktop-relay/review.json'
                if plan.stat().st_size <= 16384:
                    evidence = json.loads(plan.read_text()).get('validation', {}).get('automaticBundledUpgrade', {})
                    self._commands_verified = (evidence.get('engineSha256') == engine_sha
                        and evidence.get('nativeChatControlsCompatible') is True
                        and evidence.get('nativeChatControlsContractSha256') == contract_sha)
        except (OSError, ValueError, TypeError, KeyError, AttributeError, IndexError):
            pass
        return self._commands_verified

    @property
    def alive(self):
        return (self.controller.connection is self.connection and not self.connection.closed
                and self.connection.process.poll() is None)

    def call_owner(self, method, params):
        if not self.alive:
            raise ControlError('Kết nối chat đã thay đổi.', 409)
        return self.connection.rpc(method, params)


class ChatControls:
    MAX_RESPONSE = 256 * 1024
    ACTION_KEYS = {'thread_id', 'epoch', 'operation_id', 'user_action', 'action'}

    def __init__(self, folder, controller, external):
        self.path = Path(folder) / 'chat-controls.sqlite'
        self.path.parent.mkdir(parents=True, exist_ok=True)
        self.controller, self.external = controller, external
        self.lock = threading.RLock()
        self.actions = threading.Lock()
        self.connections = {}
        with self._db() as db:
            db.execute('CREATE TABLE IF NOT EXISTS operations '
                       '(id TEXT PRIMARY KEY, fingerprint TEXT NOT NULL, result TEXT NOT NULL)')

    @contextmanager
    def _db(self):
        db = sqlite3.connect(self.path, timeout=10)
        try:
            db.execute('PRAGMA synchronous=FULL')
            with db:
                yield db
        finally:
            db.close()

    def _existing(self, controller, target):
        with controller.lock:
            connection = controller.connection
            if (target not in controller.threads or connection is None or connection.closed
                    or connection.process.poll() is not None
                    or target in getattr(controller, '_released', set())
                    or controller.threads[target].get('status') == 'disconnected'):
                raise ControlError('Chat chưa có kết nối điều khiển đang mở. Gửi hoặc kết nối chat trước.', 409)
            key = id(controller)
            with self.lock:
                pair = self.connections.get(key)
                if pair is None or pair[0].connection is not connection:
                    owner = ConnectionOwner(controller, connection)
                    controls = NativeThreadControls(owner, ControlError)
                    self.connections[key] = owner, controls
                    # Controller metadata notifications arrive on this same
                    # connection. No subscription, engine start or resume here.
                    controller.chat_controls_observer = controls
                return self.connections[key]

    def _route(self, target):
        with self.controller.lock:
            owned = target in self.controller.threads
        if owned:
            owner, controls = self._existing(self.controller, target)
            return owner.epoch, controls, self.controller
        item = self.external.metadata(target)
        if not item:
            raise ControlError('Không tìm thấy chat đã chọn.', 404)
        if item.get('desktop'):
            features = self.external.relay.features()
            if (features.get('alive') is not True or features.get('native_chat_controls') is not True
                    or features.get('native_chat_controls_protocol') != 1):
                raise ControlError('Kết nối Codex hiện tại chưa nạp điều khiển model, context và goal.', 409)
            return identifier(features.get('epoch')), self.external.relay, None
        owner, controls = self._existing(self.external.cli, target)
        return owner.epoch, controls, self.external.cli

    @staticmethod
    def _validate(method, body):
        if not isinstance(body, dict):
            raise ControlError('Yêu cầu điều khiển chat không hợp lệ.', 400)
        target = identifier(body.get('thread_id'))
        if method in {'read', 'models', 'commands'}:
            if set(body) != {'thread_id'}:
                raise ControlError('Tham số đọc chat không hợp lệ.', 400)
            return target
        if method == 'query':
            if (set(body) - {'thread_id', 'catalog', 'cursor', 'limit'}
                    or not isinstance(body.get('catalog'), str) or body['catalog'] not in CATALOGS
                    or type(body.get('limit', 25)) is not int or not 1 <= body.get('limit', 25) <= 50
                    or body.get('cursor') is not None and (not isinstance(body['cursor'], str)
                        or not 1 <= len(body['cursor']) <= 4096 or '\0' in body['cursor'])):
                raise ControlError('Tham số danh mục không hợp lệ.', 400)
            return target
        if method != 'action':
            raise ControlError('Không có thao tác này.', 404)
        identifier(body.get('operation_id'))
        identifier(body.get('epoch'))
        action = body.get('action')
        if not isinstance(action, str):
            raise ControlError('Lệnh điều khiển không hợp lệ.', 400)
        keys = ChatControls.ACTION_KEYS | ACTION_FIELDS.get(action, set())
        if (body.get('user_action') is not True or set(body) - keys
                or action not in ACTION_FIELDS):
            raise ControlError('Thao tác chat phải là lựa chọn hợp lệ của người dùng.', 400)
        return target

    def _bounded(self, value):
        raw = json.dumps(value, ensure_ascii=False, allow_nan=False)
        if len(raw.encode('utf-8')) > self.MAX_RESPONSE:
            raise ControlError('Trạng thái điều khiển chat vượt giới hạn truyền.', 502)
        return raw

    def perform(self, method, body):
        target = self._validate(method, body)
        if method != 'action':
            try:
                epoch, route, _ = self._route(target)
                if isinstance(route, NativeThreadControls):
                    value = getattr(route, method)({**body, 'thread_id': target, 'epoch': epoch})
                elif method == 'query':
                    value = route.chat_controls_query({**body, 'epoch': epoch})
                else:
                    value = getattr(route, 'chat_controls_' + method)(target, epoch)
                if (not isinstance(value, dict) or value.get('thread_id') != target
                        or value.get('epoch') != epoch):
                    raise ControlError('Trạng thái trả về không thuộc đúng chat và kết nối đã chọn.', 409)
                self._bounded(value)
                return value
            except RelayError as error:
                raise ControlError(str(error), error.status) from None
        digest = hashlib.sha256(json.dumps(body, sort_keys=True, ensure_ascii=False,
                                          allow_nan=False).encode('utf-8')).hexdigest()
        operation = body['operation_id']
        # Serialize in this process. SQLite's write transaction also protects
        # duplicate UUID admission across another process using this ledger.
        with self.actions:
            with self._db() as db:
                db.execute('BEGIN IMMEDIATE')
                prior = db.execute('SELECT fingerprint,result FROM operations WHERE id=?', (operation,)).fetchone()
                if prior:
                    if prior[0] != digest:
                        raise ControlError('Mã thao tác đã dùng với nội dung khác.', 409)
                    return json.loads(prior[1])
                try:
                    epoch, route, controller = self._route(target)
                except RelayError as error:
                    raise ControlError(str(error), error.status) from None
                if epoch != body['epoch']:
                    raise ControlError('Kết nối Codex đã thay đổi. Đọc lại chat trước khi thao tác.', 409)
                if body['action'] not in {'compact', 'configure', 'goal_set', 'goal_clear'}:
                    verified = (route.owner.commands_verified if isinstance(route, NativeThreadControls)
                                else route.features().get('native_chat_commands') is True)
                    if not verified:
                        raise ControlError('Kết nối chưa xác minh giao thức lệnh mới.', 409)
                result = {'operation_id': operation, 'thread_id': target, 'epoch': epoch,
                          'action': body['action'], 'state': 'uncertain', 'retry_safe': False,
                          'error': 'Chưa xác định kết quả thao tác; không gửi lại tự động.'}
                db.execute('INSERT INTO operations VALUES (?,?,?)', (operation, digest, self._bounded(result)))
            try:
                if controller is None:
                    result = route.chat_controls_action(copy.deepcopy(body))
                else:
                    with controller.actions:
                        result = route.mutate(copy.deepcopy(body))
                if (not isinstance(result, dict) or result.get('operation_id') != operation
                        or result.get('thread_id') != target or result.get('epoch') != epoch
                        or result.get('action') != body['action']
                        or result.get('state') not in {'accepted', 'rejected', 'uncertain'}):
                    raise ControlError('Chưa xác nhận kết quả của đúng thao tác chat.', 504)
                encoded = self._bounded(result)
            except Exception as error:
                rejected = getattr(error, 'no_dispatch', False) is True or getattr(error, 'native_rejected', False) is True
                result = {'operation_id': operation, 'thread_id': target, 'epoch': epoch,
                          'action': body['action'], 'state': 'rejected' if rejected else 'uncertain', 'retry_safe': rejected,
                          'error': str(error)[:1000] if isinstance(error, (ControlError, RelayError)) else
                          'Kết nối chưa xác nhận kết quả thao tác.'}
                encoded = self._bounded(result)
            with self._db() as db:
                db.execute('UPDATE operations SET result=? WHERE id=? AND fingerprint=?',
                           (encoded, operation, digest))
            return result
