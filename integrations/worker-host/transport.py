"""Explicit control of an existing CLI's shared daemon; standalone text queue.

No daemon is started, no initial unloaded thread is resumed, and no writes occur
at import/construction. The 0.160 protocol has no atomic loaded-only join: after
an explicit Connect/Send, thread/read must report loaded before thread/resume.
Codex's own writer lock remains authoritative during the small close/join race.
Standalone embedded CLIs support queued text only, not native approval replies.
"""
import base64
import copy
import hashlib
import hmac
import json
import os
from pathlib import Path
import queue
import re
import secrets
import struct
import subprocess
import threading
import time
from worker_guard import clean_environment

class ControlError(Exception):
    def __init__(self, message, status=500):
        super().__init__(message)
        self.status = status

MAX_MESSAGE = 8 * 1024 * 1024
GUID = b'258EAFA5-E914-47DA-95CA-C5AB0DC85B11'


def _frame(opcode, payload):
    if len(payload) > MAX_MESSAGE:
        raise ControlError('Thông điệp Codex quá lớn')
    size = len(payload)
    header = bytes([0x80 | opcode, 0x80 | size]) if size < 126 else (
        bytes([0x80 | opcode, 0xfe]) + struct.pack('>H', size) if size < 65536 else
        bytes([0x80 | opcode, 0xff]) + struct.pack('>Q', size))
    mask = secrets.token_bytes(4)
    return header + mask + bytes(value ^ mask[index % 4] for index, value in enumerate(payload))


class DaemonProxy:
    """Controller-compatible JSON-RPC connection over codex app-server proxy."""
    def __init__(self, executable, callback, cwd):
        binary = Path(executable)
        if not binary.is_absolute() or not binary.is_file():
            raise ControlError('Không tìm thấy Codex CLI', 503)
        self.callback = callback
        self.closed = False
        self.sequence = 0
        self.lock = threading.Lock()
        self.write_lock = threading.Lock()
        self.waiters = {}
        self.ready = threading.Event()
        self.error = ''
        try:
            self.process = subprocess.Popen([str(binary), 'app-server', 'proxy'], cwd=str(cwd),
                                            env=clean_environment(),
                                            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                                            creationflags=0x08000000 if os.name == 'nt' else 0)
        except OSError:
            raise ControlError('Không mở được proxy tới daemon Codex đang chạy', 503)
        key = base64.b64encode(secrets.token_bytes(16))
        self.accept = base64.b64encode(hashlib.sha1(key + GUID).digest()).decode('ascii')
        self.process.stdin.write(b'GET / HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n'
                                 b'Sec-WebSocket-Key: ' + key + b'\r\nSec-WebSocket-Version: 13\r\n\r\n')
        self.process.stdin.flush()
        self.reader = threading.Thread(target=self._read, name='cockpit-shared-cli', daemon=True)
        self.reader.start()
        if not self.ready.wait(8) or self.closed:
            self.close()
            raise ControlError('Chưa kết nối được daemon Codex đang chạy; phiên CLI độc lập chỉ nhận tin qua hàng đợi.', 503)

    def _exact(self, size):
        parts = bytearray()
        while len(parts) < size:
            chunk = self.process.stdout.read(size - len(parts))
            if not chunk:
                raise EOFError()
            parts.extend(chunk)
        return bytes(parts)

    def _wire(self, opcode, payload):
        with self.write_lock:
            if self.closed or self.process.poll() is not None:
                raise ControlError('Kết nối CLI đã đóng', 503)
            self.process.stdin.write(_frame(opcode, payload))
            self.process.stdin.flush()

    def send(self, message):
        try:
            self._wire(1, json.dumps(message, ensure_ascii=False, allow_nan=False).encode('utf-8'))
        except (OSError, ValueError):
            raise ControlError('Chưa xác định thao tác đã gửi chưa; không gửi lại tự động.', 503)

    def rpc(self, method, params, timeout=20):
        with self.lock:
            self.sequence += 1
            key = 'cockpit-cli-' + str(self.sequence)
            waiter = self.waiters[key] = queue.Queue(1)
        try:
            self.send({'jsonrpc': '2.0', 'id': key, 'method': method, 'params': params})
            try:
                reply = waiter.get(timeout=timeout)
            except queue.Empty:
                raise ControlError('Codex chưa xác nhận; không gửi lại thao tác này.', 504)
            if 'error' in reply:
                error = ControlError(str(reply['error'].get('message', 'Codex từ chối'))[:1000], 409)
                error.rpc_code = reply['error'].get('code')
                error.rpc_data = reply['error'].get('data')
                raise error
            result = reply.get('result')
            if not isinstance(result, dict):
                raise ControlError('Phản hồi daemon Codex không hợp lệ', 503)
            return result
        finally:
            with self.lock:
                self.waiters.pop(key, None)

    def _read(self):
        try:
            upgrade = bytearray()
            while not upgrade.endswith(b'\r\n\r\n'):
                upgrade.extend(self._exact(1))
                if len(upgrade) > 16384:
                    raise ValueError('Oversized handshake')
            lines = upgrade.decode('ascii').split('\r\n')
            headers = {}
            for line in lines[1:]:
                if ':' in line:
                    name, value = line.split(':', 1)
                    headers[name.casefold()] = value.strip()
            if (not lines[0].startswith('HTTP/1.1 101 ') or headers.get('upgrade', '').casefold() != 'websocket'
                    or 'upgrade' not in headers.get('connection', '').casefold()
                    or not hmac.compare_digest(headers.get('sec-websocket-accept', ''), self.accept)):
                raise ValueError('Invalid WebSocket handshake')
            self.ready.set()
            fragments = bytearray()
            fragmented = False
            while not self.closed:
                first, second = self._exact(2)
                final, opcode = bool(first & 0x80), first & 15
                if first & 0x70 or second & 0x80:
                    raise ValueError('Unsupported WebSocket frame')
                size = second & 127
                if size == 126:
                    size = struct.unpack('>H', self._exact(2))[0]
                elif size == 127:
                    size = struct.unpack('>Q', self._exact(8))[0]
                if size > MAX_MESSAGE or (opcode >= 8 and (not final or size > 125)):
                    raise ValueError('Oversized WebSocket frame')
                payload = self._exact(size)
                if opcode == 8:
                    break
                if opcode == 9:
                    self._wire(10, payload)
                    continue
                if opcode == 10:
                    continue
                if opcode == 1 and not fragmented:
                    fragments = bytearray(payload)
                    fragmented = not final
                elif opcode == 0 and fragmented:
                    fragments.extend(payload)
                    fragmented = not final
                else:
                    raise ValueError('Invalid WebSocket continuation')
                if len(fragments) > MAX_MESSAGE:
                    raise ValueError('Oversized WebSocket message')
                if not final:
                    continue
                message = json.loads(fragments.decode('utf-8'))
                if not isinstance(message, dict):
                    raise ValueError('Invalid JSON-RPC envelope')
                if 'method' in message:
                    self.callback(self, message)
                else:
                    if ('result' in message) == ('error' in message):
                        raise ValueError('Invalid JSON-RPC reply')
                    with self.lock:
                        waiter = self.waiters.get(message.get('id'))
                    if waiter:
                        waiter.put_nowait(message)
        except (OSError, ValueError, EOFError, UnicodeError, queue.Full):
            self.error = 'Kết nối daemon CLI đã đóng hoặc không tương thích.'
        finally:
            self.closed = True
            self.ready.set()
            with self.lock:
                for waiter in self.waiters.values():
                    try:
                        waiter.put_nowait({'error': {'message': 'Kết nối daemon CLI đã đóng'}})
                    except queue.Full:
                        pass
            self.callback(self, {'method': '_disconnected', 'params': {}})

    def close(self):
        if self.process.poll() is None:
            try:
                if not self.closed:
                    self._wire(8, b'')
                self.process.stdin.close()
                self.process.wait(timeout=1)
            except (OSError, ValueError, ControlError, subprocess.TimeoutExpired):
                self.process.terminate()
                try:
                    self.process.wait(timeout=2)
                except subprocess.TimeoutExpired:
                    self.process.kill()
                    self.process.wait(timeout=2)
        self.closed = True
        if self.reader is not threading.current_thread():
            self.reader.join(1)
        for stream in (self.process.stdin, self.process.stdout, self.process.stderr):
            if stream:
                stream.close()
