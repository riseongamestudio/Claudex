"""Capabilities and explicit commands for chats owned by another Codex client."""
import hashlib
import copy
import json
from pathlib import Path
import threading
import time

from control import ControlError, identifier, text, _input_images
from external_desktop import DesktopAdapter, DesktopError
from external_cli import ExternalCliController
from desktop_relay import RelayAdapter, RelayError, validate_response
from desktop_questions import TRANSPORT as QUESTION_TRANSPORT
from permission_hook import TRANSPORT as HOOK_TRANSPORT
from human_input import TRANSPORT as HUMAN_TRANSPORT


class ExternalControl:
    def __init__(self, folder, root, executable, metadata, notifier=None, desktop=None, cli=None, relay=None,
                 question_reader=None, permission_hook=None, human_input=None, completion_reader=None,
                 attachment_preparer=None):
        self.folder = Path(folder)
        self.folder.mkdir(parents=True, exist_ok=True)
        self.metadata = metadata
        self.desktop = desktop or DesktopAdapter()
        self.cli = cli or ExternalCliController(self.folder / 'cli', root, executable, notifier)
        self.relay = relay or RelayAdapter()
        self.question_reader = question_reader
        self.permission_hook = permission_hook
        self.human_input = human_input
        self.completion_reader = completion_reader
        self.attachment_preparer = attachment_preparer
        self.started_at = time.time()
        self.completed_seen = set()
        self.withdrawn_completed_seen = {}
        self.notifier = notifier
        self.relay_requests = {}
        self.relay_refresh_lock = threading.Lock()
        self.relay_checked = 0
        self.stopping = threading.Event()
        self.worker = None
        # Writes/receipts serialize independently of cheap state projections.
        # Network calls may hold actions, never the snapshot/cache lock.
        self.actions = threading.Lock()
        self.lock = threading.RLock()
        self.operations = {}
        self.cache = {}
        try:
            file = self.folder / 'operations.json'
            if file.stat().st_size < 4 * 1024 * 1024:
                data = json.loads(file.read_text(encoding='utf-8'))
                if isinstance(data, dict):
                    self.operations = data
        except (OSError, ValueError):
            pass

    @staticmethod
    def _is_agent(item):
        return bool(item) and (item.get('source') == 'subagent' or item.get('is_agent') is True)

    def _agent_parent(self, thread_id):
        """Walk resolver-owned ancestry; user-supplied parent IDs never route input."""
        child = self.metadata(thread_id)
        if not self._is_agent(child):
            raise ControlError('Không xác minh được phiên agent đích.', 409)
        try:
            verified_parent_id = identifier(child.get('orchestrator_parent_id'))
        except ControlError:
            raise ControlError('Chưa xác minh được nguồn gốc chat cha của agent.', 409) from None
        current, seen = child, {thread_id}
        for _ in range(8):
            try:
                parent_id = identifier(current.get('parent_id'))
            except ControlError:
                raise ControlError('Chưa xác minh được chat cha của agent.', 409) from None
            if parent_id in seen:
                raise ControlError('Quan hệ chat cha của agent không hợp lệ.', 409)
            seen.add(parent_id)
            parent = self.metadata(parent_id)
            if not parent:
                raise ControlError('Không tìm thấy chat cha đã xác minh.', 409)
            if not self._is_agent(parent):
                if not parent.get('desktop') or parent_id != verified_parent_id:
                    raise ControlError('Agent chưa có chat cha Desktop đã xác minh.', 409)
                return child, parent_id, parent
            current = parent
        raise ControlError('Quan hệ chat cha của agent vượt giới hạn.', 409)

    def capabilities(self, thread_id):
        thread_id = identifier(thread_id)
        item = self.metadata(thread_id)
        if not item:
            return {'thread_id': thread_id, 'can_send': False, 'reason': 'Không tìm thấy hội thoại trên máy này'}
        if self._is_agent(item):
            value = {'thread_id': thread_id, 'source': 'subagent', 'transport': 'desktop-agent-parent',
                     'can_send': False, 'can_respond': False, 'can_interrupt': False, 'can_send_images': False,
                     'can_upload_files': False, 'can_request_agent_interrupt': False, 'target_agent_id': thread_id}
            try:
                _, parent_id, parent = self._agent_parent(thread_id)
                features = self.relay.features()
                if not isinstance(features, dict):
                    raise RelayError('Chưa xác minh được khả năng nhận tin của chat cha.', 409)
                ready = features.get('alive') is True and features.get('human_messages') is True
                value.update(parent_thread_id=parent_id, parent_title=parent.get('title', ''),
                             can_send=ready, can_send_images=ready and features.get('image_input') is True,
                             can_upload_files=ready and callable(self.attachment_preparer),
                             can_request_agent_interrupt=ready,
                             reason='Yêu cầu được gửi tới chat cha để chuyển cho agent' if ready else
                             'Chat cha chưa có kết nối gửi tin gốc; yêu cầu chưa được gửi.')
            except (ControlError, RelayError) as error:
                value['reason'] = str(error)
            return value
        now = time.monotonic()
        with self.lock:
            cached = self.cache.get(thread_id)
        if cached and now - cached[0] < 15:
            return self.with_pending_permission(dict(cached[1]), thread_id)
        if item.get('desktop'):
            try:
                features = self.relay.features()
            except RelayError:
                features = {}
            if features.get('alive') and (features.get('human_messages') or features.get('native_interrupt') is True):
                value = {'thread_id': thread_id, 'source': 'desktop', 'transport': 'desktop-native',
                         'can_send': bool(features.get('human_messages')), 'available': True, 'can_respond': False,
                         'can_interrupt': features.get('native_interrupt') is True,
                         'can_send_images': features.get('image_input') is True,
                         'reason': 'Tin nhắn người dùng gửi trực tiếp vào phiên Desktop.'}
            else:
                readiness = self.relay.readiness() if hasattr(self.relay, 'readiness') else None
                if readiness:
                    # Human phone input must never silently become a delegated
                    # message from a carrier chat when the configured Relay is down.
                    value = {'thread_id': thread_id, 'source': 'desktop', 'transport': 'desktop-native',
                             'can_send': False, 'can_respond': False, 'can_send_images': False,
                             'integration_status': readiness['code'], 'reason': readiness['reason']}
                else:
                    value = self.desktop.capabilities(thread_id)
                    value.update(transport='desktop', can_send_images=False)
            self.refresh_relay()
            with self.lock:
                value['can_respond'] = any(r['thread_id'] == thread_id and r['state'] == 'pending' and r['transport'] != QUESTION_TRANSPORT
                                           for r in self.relay_requests.values())
        else:
            result = self.cli.capabilities(thread_id)
            shared = result.get('loaded') is True
            value = {**result, 'thread_id': thread_id, 'can_send': result.get('send_text', False),
                     'can_respond': bool(shared), 'can_interrupt': bool(shared),
                     'reason': 'Kết nối phiên CLI đang mở để nhận câu hỏi và duyệt yêu cầu.' if shared else
                     'Tin được xếp hàng, có thể chờ phiên tương thích nạp lại. Không chèn vào lượt exec đang chạy; chưa hỗ trợ trả lời hoặc duyệt qua hàng đợi.'}
        with self.lock:
            if item.get('desktop'):
                value['can_respond'] = any(r['thread_id'] == thread_id and r['state'] == 'pending' and r['transport'] != QUESTION_TRANSPORT
                                           for r in self.relay_requests.values())
            self.cache[thread_id] = (now, value)
        return self.with_pending_permission(dict(value), thread_id)

    def with_pending_permission(self, value, thread_id):
        if value.get('transport') in {'desktop', 'desktop-native'} and self.permission_hook:
            if any(row['thread_id'] == thread_id for row in self.permission_hook.pending()):
                value['can_respond'] = True
        return value

    def snapshot(self, thread_id=None, summary=False):
        self.refresh_relay()
        value = self.cli.snapshot(thread_id=thread_id, summary=summary)
        for thread in value['threads']:
            thread['external'] = True
        value['pending'].extend(self.relay_pending())
        if self.permission_hook:
            value['pending'].extend(self.permission_hook.pending())
        if self.human_input:
            value['pending'].extend(self.human_input.pending())
        return value

    def relay_pending(self):
        with self.lock:
            dismissed = {row.get('result', {}).get('dismissed_request_key') for row in self.operations.values()
                         if row.get('state') == 'complete'}
            return [{k: copy.deepcopy(v) for k, v in row.items()
                     if k not in {'request_id', 'epoch', 'request_instance'}}
                    for row in self.relay_requests.values() if row['key'] not in dismissed]

    def refresh_relay(self, force=False):
        if not force and time.monotonic() - self.relay_checked < 1:
            return
        if not self.relay_refresh_lock.acquire(blocking=False):
            return
        try:
            self.relay_checked = time.monotonic()
            try:
                result = self.relay.pending()
                rows = result.get('pending', []) if result.get('alive') else []
            except RelayError:
                rows, result = [], {}
            requests = {}
            for row in rows:
                identity = [row['epoch'], row['request_instance'], type(row['request_id']).__name__, row['request_id'],
                            row['thread_id'], row['turn_id']]
                key = 'desktop-relay-' + hashlib.sha256(json.dumps(identity).encode()).hexdigest()
                requests[key] = {**row, 'key': key, 'transport': 'desktop-relay',
                                 'supports_persistence': bool(result.get('elicitation_persistence')),
                                 'supports_titled_multi_select': bool(result.get('supports_titled_multi_select')),
                                 'supports_extended_forms': bool(result.get('supports_extended_forms')),
                                 'supports_strict_auto_review': bool(result.get('supports_strict_auto_review')),
                                 'supports_url_elicitation': bool(result.get('supports_url_elicitation')),
                                 'supports_extended_approvals': bool(result.get('extended_approvals'))}
            if self.question_reader:
                questions = self.question_reader()
                for row in questions:
                    if result.get('alive') and result.get('async_questions'):
                        row = {**row, 'transport': 'desktop-async-relay'}
                    requests[row['key']] = row
            with self.lock:
                old = self.relay_requests
                self.relay_requests = requests
                if old != requests:
                    self.cache.clear()
            if self.notifier:
                for key in old.keys() - requests.keys():
                    self.notifier.remove(key)
                for key in requests.keys() - old.keys():
                    row = requests[key]
                    if row['state'] == 'pending':
                        metadata = self.metadata(row['thread_id']) or {}
                        self.notifier.show(key, row['thread_id'], metadata.get('title') or 'Codex Desktop', row)
        finally:
            self.relay_refresh_lock.release()

    def start(self):
        if self.worker and self.worker.is_alive():
            return
        def watch():
            while not self.stopping.is_set():
                self.refresh_relay()
                self.notify_completed()
                self.stopping.wait(1.5)
        self.worker = threading.Thread(target=watch, daemon=True, name='cockpit-desktop-requests')
        self.worker.start()

    def notify_completed(self):
        if not self.completion_reader or not self.notifier:
            return
        for row in self.completion_reader():
            key = 'task-complete-' + hashlib.sha256((row['thread_id'] + ':' + row['turn_id']).encode()).hexdigest()[:40]
            if row.get('status') != 'completed' or row.get('error'):
                withdrawn = self.withdrawn_completed_seen.setdefault(row['thread_id'], [])
                if (row.get('status') in {'failed', 'blocked', 'cancelled', 'stopped'}
                        and key not in withdrawn
                        and hasattr(self.notifier, 'withdraw_completed')):
                    self.notifier.withdraw_completed(key, row['thread_id'])
                    self.withdrawn_completed_seen[row['thread_id']] = [*withdrawn[-31:], key]
                continue
            if row['at'] < self.started_at:
                continue
            if key in self.completed_seen:
                continue
            self.completed_seen.add(key)
            if len(self.completed_seen) > 4096:
                self.completed_seen = {key}
            metadata = self.metadata(row['thread_id']) or {}
            self.notifier.show_completed(key, row['thread_id'], metadata.get('title') or row['title'], row['body'])

    def _save(self):
        self.operations = {key: value for key, value in self.operations.items()
                           if isinstance(value, dict) and value.get('at', 0) > time.time() - 7 * 86400}
        path = self.folder / 'operations.json'
        temporary = path.with_suffix('.tmp')
        temporary.write_text(json.dumps(self.operations, separators=(',', ':')), encoding='utf-8')
        temporary.replace(path)

    def perform(self, body):
        operation = identifier(body.get('operation_id'))
        thread_id = identifier(body.get('thread_id'))
        action = body.get('action')
        if action not in {'send', 'connect', 'respond', 'interrupt'}:
            raise ControlError('Thao tác phiên ngoài không hợp lệ')
        if action == 'respond' and body.get('transport') == QUESTION_TRANSPORT:
            raise ControlError('Câu hỏi này cần trả lời trong Codex Desktop.', 409)
        digest = hashlib.sha256(json.dumps(body, sort_keys=True, ensure_ascii=False).encode()).hexdigest()
        with self.actions:
            prior = self.operations.get(operation)
            if prior:
                if prior.get('digest') != digest:
                    raise ControlError('Mã thao tác đã được dùng cho nội dung khác', 409)
                if prior.get('state') == 'complete':
                    return prior['result']
                raise ControlError('Thao tác chưa xác định kết quả; kiểm tra hội thoại trước khi gửi lại', 409)
            transport = body.get('transport')
            hook_response = self.permission_hook is not None and transport == HOOK_TRANSPORT and action == 'respond'
            human_response = self.human_input is not None and transport == HUMAN_TRANSPORT and action == 'respond'
            async_response = transport == 'desktop-async-relay' and action == 'respond'
            relay_response = transport == 'desktop-relay' and action == 'respond'
            capabilities = {} if relay_response or async_response or hook_response or human_response else self.capabilities(thread_id)
            if relay_response or async_response:
                self.refresh_relay(force=True)
                with self.lock:
                    native = copy.deepcopy(self.relay_requests.get(body.get('request_key')))
                if (not native or native['thread_id'] != thread_id or native['state'] != 'pending'
                        or native['transport'] != transport
                        or not (self.metadata(thread_id) or {}).get('desktop')):
                    raise ControlError('Yêu cầu Desktop đã đóng hoặc kết nối đã đổi.', 409)
            elif not (hook_response or human_response) and transport != capabilities.get('transport'):
                raise ControlError('Kết nối phiên đã đổi. Tải lại trước khi gửi.', 409)
            if not (relay_response or async_response or hook_response or human_response or capabilities.get('can_send')
                    or action == 'interrupt' and capabilities.get('can_interrupt')):
                raise ControlError(capabilities.get('reason') or 'Chưa có kết nối điều khiển', 409)
            native_interrupt_epoch = None
            agent_parent = None
            if 'agent_operation' in body and transport != 'desktop-agent-parent':
                raise ControlError('Thao tác agent phải đi qua chat cha đã xác minh.', 409)
            if transport == 'desktop-agent-parent':
                if action != 'send':
                    raise ControlError('Agent chưa hỗ trợ dừng trực tiếp từ Cockdex.', 409)
                agent_operation = body.get('agent_operation', 'message')
                if not isinstance(agent_operation, str) or agent_operation not in {'message', 'interrupt'}:
                    raise ControlError('Thao tác yêu cầu cho agent không hợp lệ.', 400)
                if agent_operation == 'interrupt' and (body.get('text') not in (None, '')
                        or body.get('images') or body.get('attachments')):
                    raise ControlError('Yêu cầu dừng agent không nhận nội dung hoặc tệp bổ sung.', 400)
                child, parent_id, parent = self._agent_parent(thread_id)
                if (parent_id != capabilities.get('parent_thread_id')
                        or body.get('expected_parent_thread_id') != parent_id
                        or body.get('expected_agent_thread_id') != thread_id
                        or body.get('parent_thread_id', parent_id) != parent_id
                        or body.get('target_agent_id', thread_id) != thread_id):
                    raise ControlError('Chat cha hoặc agent đích đã đổi. Tải lại trước khi gửi.', 409)
                try:
                    features = self.relay.features()
                    if not isinstance(features, dict):
                        raise RelayError('Chưa xác minh được khả năng nhận tin của chat cha.', 409)
                except RelayError as error:
                    raise ControlError(str(error), error.status) from None
                if features.get('alive') is not True or features.get('human_messages') is not True:
                    raise ControlError('Chat cha chưa có kết nối gửi tin gốc; yêu cầu chưa được gửi.', 409)
                if agent_operation == 'interrupt' and capabilities.get('can_request_agent_interrupt') is not True:
                    raise ControlError('Chat cha chưa sẵn sàng nhận yêu cầu dừng agent.', 409)
                images = _input_images(body.get('images'))
                if images and (capabilities.get('can_send_images') is not True or features.get('image_input') is not True):
                    raise ControlError('Chat cha chưa có kết nối nhận ảnh gốc.', 409)
                prepared = body
                if body.get('attachments'):
                    if capabilities.get('can_upload_files') is not True or not callable(self.attachment_preparer):
                        raise ControlError('Chat cha chưa sẵn sàng nhận tệp đã tải lên.', 409)
                    # Resolve IDs only after the selected child's authoritative
                    # ancestry and expected parent binding have both passed.
                    prepared = self.attachment_preparer(dict(body))
                    if (not isinstance(prepared, dict) or prepared.get('thread_id') != thread_id
                            or prepared.get('attachments') != body.get('attachments')):
                        raise ControlError('Không xác minh được tệp của agent đích.', 409)
                user_text = prepared.get('text', '')
                if agent_operation == 'interrupt':
                    user_text = ''
                if agent_operation == 'message' and (user_text != '' or not images):
                    user_text = text(user_text)
                # File resolution must not race a change of authoritative parent.
                fresh_child, fresh_parent_id, _ = self._agent_parent(thread_id)
                if fresh_parent_id != parent_id or fresh_child.get('agent_path') != child.get('agent_path'):
                    raise ControlError('Chat cha hoặc agent đích đã đổi. Tải lại trước khi gửi.', 409)
                agent_path = json.dumps(str(child.get('agent_path') or ''), ensure_ascii=False)
                envelope = ('Yêu cầu của người dùng gửi qua Cockdex tới agent phụ.\n'
                            f'Agent đích: {thread_id}\nĐường dẫn agent: {agent_path}\n'
                            'Hãy dùng công cụ phối hợp của chính chat này để chuyển yêu cầu tới đúng agent. '
                            'Đây là yêu cầu chuyển tiếp minh bạch, không phải tin đã được giao trực tiếp cho agent.\n'
                            'Nội dung người dùng (giữ nguyên):\n' + user_text)
                if agent_operation == 'interrupt':
                    envelope = ('Yêu cầu dừng agent của người dùng gửi qua Cockdex tới chat cha.\n'
                                f'Agent đích: {thread_id}\nĐường dẫn agent: {agent_path}\n'
                                'Hãy kiểm tra đúng agent này thuộc phạm vi phối hợp hiện tại, rồi dùng công cụ '
                                'dừng agent được hỗ trợ của chính chat này (interrupt_agent nếu có). '
                                'Giữ nguyên mọi bước duyệt bắt buộc; không dừng chat cha, agent khác hoặc tiến trình khác.\n'
                                'Cockdex chỉ chuyển yêu cầu tới chat cha; chưa có thao tác dừng native nào được thực hiện '
                                'và chưa xác nhận agent đã dừng. Báo kết quả thực tế sau khi công cụ trả về.')
                text(envelope)  # Validate the complete native input before recording any operation.
                agent_parent = (parent_id, envelope, images, agent_operation)
            if transport == 'desktop-native':
                if action not in {'send', 'interrupt'}:
                    raise ControlError('Kênh Desktop chưa hỗ trợ thao tác này.', 409)
                if action == 'interrupt':
                    if capabilities.get('can_interrupt') is not True:
                        raise ControlError('Relay đang chạy chưa hỗ trợ dừng lượt gốc.', 409)
                    try:
                        features = self.relay.features()
                    except RelayError as error:
                        raise ControlError(str(error), error.status) from None
                    if not features.get('alive') or features.get('native_interrupt') is not True:
                        raise ControlError('Relay đang chạy chưa hỗ trợ dừng lượt gốc.', 409)
                    native_interrupt_epoch = features.get('epoch')
                    if not isinstance(native_interrupt_epoch, str) or not native_interrupt_epoch:
                        raise ControlError('Chưa xác định được phiên Desktop đang chạy.', 409)
            if action == 'send' and body.get('images') and transport not in {'desktop-native', 'desktop-agent-parent'}:
                raise ControlError('Kênh Desktop ngoài hiện chỉ nhận tin nhắn chữ; hãy mở phiên Cockdex do máy chủ quản lý để gửi ảnh.', 409)
            if transport == 'desktop' and action != 'send':
                raise ControlError('Desktop chưa cung cấp kết nối trả lời hoặc duyệt yêu cầu.', 409)
            if transport == 'cli-queue' and action != 'send':
                raise ControlError('Hàng đợi CLI chỉ hỗ trợ tin nhắn thường, không phải câu trả lời hoặc Accept.', 409)
            if relay_response:
                # Validate against the exact native request before creating an
                # operation. The frozen owner still performs its own mandatory
                # validation; an older helper may support a narrower schema.
                if (native.get('method') == 'item/permissions/requestApproval'
                        and isinstance(body.get('response'), dict) and 'strictAutoReview' in body['response']
                        and not native.get('supports_strict_auto_review')):
                    raise ControlError('Relay đang chạy chưa hỗ trợ lựa chọn kiểm tra các lệnh tiếp theo. Yêu cầu vẫn chờ trong Codex Desktop.', 409)
                if (native.get('method') == 'mcpServer/elicitation/request'
                        and isinstance(body.get('response'), dict) and body['response'].get('action') == 'accept'):
                    mode = (native.get('params') or {}).get('mode')
                    if mode == 'url' and not native.get('supports_url_elicitation'):
                        raise ControlError('Relay đang chạy chưa hỗ trợ xác nhận mở liên kết. Yêu cầu vẫn chờ trong Codex Desktop.', 409)
                    if mode in ('openai/form', 'openaiForm') and not native.get('supports_extended_forms'):
                        # Older helpers already support ordinary flat forms in
                        # these modes. Preserve that path; reject only schemas
                        # needing the newly advertised extended validator.
                        from control import validate_form
                        try:
                            validate_form((native.get('params') or {}).get('requestedSchema'), body['response'].get('content'))
                        except ControlError:
                            raise ControlError('Relay đang chạy chưa hỗ trợ biểu mẫu mở rộng này. Yêu cầu vẫn chờ trong Codex Desktop.', 409) from None
                try:
                    validate_response(native, body.get('response'))
                except RelayError as error:
                    raise ControlError(str(error), error.status) from None
                if (native.get('method') == 'mcpServer/elicitation/request'
                        and isinstance(body.get('response'), dict) and body['response'].get('action') == 'accept'
                        and not native.get('supports_titled_multi_select')
                        and any(field.get('type') == 'array' and isinstance(field.get('items'), dict)
                                and field['items'].get('anyOf') and not field['items'].get('type')
                                for field in ((native.get('params') or {}).get('requestedSchema') or {}).get('properties', {}).values()
                                if isinstance(field, dict))):
                    raise ControlError('Relay đang chạy chưa hỗ trợ biểu mẫu chọn nhiều có nhãn. Câu hỏi được giữ nguyên trong Codex Desktop.', 409)
            self.operations[operation] = {'at': time.time(), 'digest': digest, 'state': 'sending'}
            self._save()
            try:
                if human_response:
                    result = self.human_input.respond(thread_id, body.get('request_key'), body.get('response'))
                elif hook_response:
                    result = self.permission_hook.respond(thread_id, body.get('request_key'), body.get('response'))
                elif async_response:
                    if body.get('response') == {'answers': {}}:
                        # Native async Skip is a client-local dismissal, not a
                        # tool reply or an empty user message to the engine.
                        result = {'accepted': True, 'dismissed_request_key': native['key'],
                                  'transport': 'desktop-async-relay', 'client_dismissed': True}
                    else:
                        result = self.relay.respond_question(native, body.get('response'))
                    self.refresh_relay(force=True)
                elif relay_response:
                    result = self.relay.respond({k: native[k] for k in ('epoch', 'request_instance', 'request_id', 'thread_id', 'turn_id')}
                                                | {'response': body.get('response')})
                    self.refresh_relay(force=True)
                elif transport == 'desktop':
                    result = self.desktop.send(thread_id, body.get('text'), operation)
                elif transport == 'desktop-agent-parent':
                    parent_id, envelope, images, agent_operation = agent_parent
                    native = (self.relay.send_message(parent_id, envelope, operation, images)
                              if images else self.relay.send_message(parent_id, envelope, operation))
                    if native.get('accepted') is not True or native.get('thread_id') != parent_id:
                        raise ControlError('Chưa xác nhận được chat cha đã nhận yêu cầu; không gửi lại tự động.', 504)
                    result = {'accepted': True, 'transport': 'desktop-agent-parent', 'parent_thread_id': parent_id,
                              'target_agent_id': thread_id, 'operation_id': operation}
                    if agent_operation == 'interrupt':
                        result.update(agent_operation='interrupt', parent_admission_only=True)
                elif transport == 'desktop-native':
                    if action == 'interrupt':
                        result = self.relay.interrupt(thread_id, operation, epoch=native_interrupt_epoch)
                    else:
                        result = self.relay.send_message(thread_id, body.get('text', ''), operation,
                                                         body.get('images'), resume_goal=body.get('resume_goal', False))
                else:
                    mapped = 'queue' if transport == 'cli-queue' else 'attach' if action == 'connect' else action
                    result = self.cli.perform({**body, 'action': mapped})
            except RelayError as error:
                self.operations[operation].update(state='unknown' if error.status == 504 else 'failed')
                self._save()
                raise ControlError(str(error), error.status) from None
            except DesktopError as error:
                self.operations[operation].update(state='unknown' if error.may_have_sent else 'failed')
                self._save()
                raise ControlError(str(error), 504 if error.may_have_sent else 409) from None
            except ControlError:
                self.operations[operation]['state'] = 'failed' if hook_response else 'unknown'
                self._save()
                raise
            except Exception:
                self.operations[operation]['state'] = 'unknown'
                self._save()
                raise
            self.operations[operation].update(state='complete', result=result)
            self._save()
            return result

    def close(self):
        self.stopping.set()
        if self.worker:
            self.worker.join(timeout=4)
        self.cli.close()
