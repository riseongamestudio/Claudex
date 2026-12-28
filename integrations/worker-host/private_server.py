"""A framework-owned stdio app-server; only this process tree receives a cap.

Never starts, stops, attaches a Job Object to, or reconfigures the shared daemon.
No prompt, environment value, tool body or stderr is logged here.
"""
import ctypes
from ctypes import wintypes
import json
import os
from pathlib import Path
import queue
import subprocess
import threading

from transport import ControlError, MAX_MESSAGE
from worker_guard import clean_environment, validate_memory_limit


class _BasicLimits(ctypes.Structure):
    _fields_ = [('process_time', ctypes.c_int64), ('job_time', ctypes.c_int64),
                ('flags', wintypes.DWORD), ('minimum_working_set', ctypes.c_size_t),
                ('maximum_working_set', ctypes.c_size_t), ('active_processes', wintypes.DWORD),
                ('affinity', ctypes.c_size_t), ('priority', wintypes.DWORD),
                ('scheduling', wintypes.DWORD)]


class _ExtendedLimits(ctypes.Structure):
    _fields_ = [('basic', _BasicLimits), ('io', ctypes.c_uint64 * 6),
                ('process_memory', ctypes.c_size_t), ('job_memory', ctypes.c_size_t),
                ('peak_process', ctypes.c_size_t), ('peak_job', ctypes.c_size_t)]


class ProcessMemoryJob:
    """Windows commit limit per process, inherited by descendants; not total RSS."""
    def __init__(self, pid, limit):
        validate_memory_limit(limit)
        if limit > ctypes.c_size_t(-1).value:
            raise ValueError('Memory limit exceeds the current Windows process pointer width')
        if os.name != 'nt':
            raise RuntimeError('Private process-memory cap currently requires Windows Job Objects')
        self.kernel = ctypes.WinDLL('kernel32', use_last_error=True)
        k = self.kernel
        k.CreateJobObjectW.argtypes = [ctypes.c_void_p, wintypes.LPCWSTR]
        k.CreateJobObjectW.restype = wintypes.HANDLE
        k.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
        k.OpenProcess.restype = wintypes.HANDLE
        k.SetInformationJobObject.argtypes = [wintypes.HANDLE, ctypes.c_int, ctypes.c_void_p, wintypes.DWORD]
        k.AssignProcessToJobObject.argtypes = [wintypes.HANDLE, wintypes.HANDLE]
        k.CloseHandle.argtypes = [wintypes.HANDLE]
        self.handle = k.CreateJobObjectW(None, None)
        process = k.OpenProcess(0x0100 | 0x0001, False, pid)
        try:
            rules = _ExtendedLimits()
            rules.basic.flags = 0x100  # JOB_OBJECT_LIMIT_PROCESS_MEMORY only
            rules.process_memory = limit
            if not (self.handle and process
                    and k.SetInformationJobObject(self.handle, 9, ctypes.byref(rules), ctypes.sizeof(rules))
                    and k.AssignProcessToJobObject(self.handle, process)):
                raise ctypes.WinError(ctypes.get_last_error())
        except BaseException:
            self.close()
            raise
        finally:
            if process:
                k.CloseHandle(process)

    def close(self):
        if self.handle:
            self.kernel.CloseHandle(self.handle)
            self.handle = None


class PrivateServer:
    """Same connection interface as DaemonProxy, with a private owner/cap."""
    def __init__(self, executable, callback, cwd, process_memory_bytes):
        validate_memory_limit(process_memory_bytes)
        if os.name != 'nt':
            raise ControlError('Memory-limited private workers currently require Windows Job Objects', 503)
        binary = Path(executable)
        if not binary.is_absolute() or not binary.is_file():
            raise ControlError('Không tìm thấy Codex CLI', 503)
        self.callback, self.closed = callback, False
        self.lock, self.write_lock = threading.Lock(), threading.Lock()
        self.sequence, self.waiters, self.job = 0, {}, None
        self.process = subprocess.Popen([str(binary), 'app-server'], cwd=str(cwd), env=clean_environment(),
                                        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                                        creationflags=0x08000000)
        try:
            # No initialize/thread/tools are sent until assignment succeeds.
            self.job = ProcessMemoryJob(self.process.pid, process_memory_bytes)
            self.process_memory_bytes, self.memory_guard_verified = process_memory_bytes, True
        except BaseException:
            self.process.terminate()
            self.process.wait(timeout=5)
            for stream in (self.process.stdin, self.process.stdout):
                stream.close()
            raise
        self.reader = threading.Thread(target=self._read, name='claudex-private-worker', daemon=True)
        self.reader.start()

    def send(self, message):
        payload = json.dumps(message, ensure_ascii=False, allow_nan=False).encode('utf-8') + b'\n'
        if len(payload) > MAX_MESSAGE:
            raise ControlError('Thông điệp Codex quá lớn', 413)
        with self.write_lock:
            if self.closed or self.process.poll() is not None:
                raise ControlError('Private worker connection closed; delivery is unconfirmed', 503)
            self.process.stdin.write(payload)
            self.process.stdin.flush()

    def rpc(self, method, params, timeout=20):
        with self.lock:
            self.sequence += 1
            key = 'claudex-private-' + str(self.sequence)
            waiter = self.waiters[key] = queue.Queue(1)
        try:
            self.send({'jsonrpc': '2.0', 'id': key, 'method': method, 'params': params})
            try:
                reply = waiter.get(timeout=timeout)
            except queue.Empty:
                raise ControlError('Private worker receipt missing; do not resend automatically', 504)
            if 'error' in reply:
                raw = reply['error']
                error = ControlError(str(raw.get('message', 'Private worker refused'))[:1000], 409)
                error.rpc_code, error.rpc_data = raw.get('code'), raw.get('data')
                raise error
            if not isinstance(reply.get('result'), dict):
                raise ControlError('Invalid private worker response', 503)
            return reply['result']
        finally:
            with self.lock:
                self.waiters.pop(key, None)

    def _read(self):
        length, reason = 0, 'eof'
        try:
            while not self.closed:
                raw = self.process.stdout.readline(MAX_MESSAGE + 1)
                length = len(raw)
                if not raw:
                    break
                if len(raw) > MAX_MESSAGE:
                    # stdio is newline-framed. Discard only this response in bounded
                    # chunks; abandoning the pipe would strand a live worker forever.
                    while not raw.endswith(b'\n'):
                        raw = self.process.stdout.readline(64 * 1024)
                        length += len(raw)
                        if not raw:
                            raise ValueError('Incomplete oversized private worker envelope')
                    # Do not guess which concurrent request owned the missing id.
                    # All sends remain unconfirmed until independently reconciled.
                    with self.lock:
                        for waiter in self.waiters.values():
                            try:
                                waiter.put_nowait({'error': {'code': -32098, 'message':
                                    'Private worker response too large; delivery unconfirmed. Do not resend.'}})
                            except queue.Full:
                                pass
                    self.callback(self, {'method': '_oversized', 'params': {'bytes': length}})
                    continue
                if not raw.endswith(b'\n'):
                    raise ValueError('Incomplete private worker envelope')
                message = json.loads(raw)
                if not isinstance(message, dict):
                    raise ValueError('Invalid private worker envelope')
                if 'method' in message:
                    self.callback(self, message)
                else:
                    if ('result' in message) == ('error' in message):
                        raise ValueError('Invalid private worker reply')
                    with self.lock:
                        waiter = self.waiters.get(message.get('id'))
                    if waiter:
                        try:
                            waiter.put_nowait(message)
                        except queue.Full:
                            # A late reply may race a discarded frame or timeout.
                            pass
        except Exception as error:
            # Never record JSON, an exception message, paths or payload samples.
            reason = type(error).__name__
        finally:
            self.closed = True
            with self.lock:
                for waiter in self.waiters.values():
                    try:
                        waiter.put_nowait({'error': {'message': 'Private worker connection closed'}})
                    except queue.Full:
                        pass
            self.callback(self, {'method': '_disconnected', 'params': {
                'bytes': length, 'reason': reason, 'engine_alive': self.process.poll() is None}})

    def close(self):
        self.closed = True
        if self.process.poll() is None:
            try:
                self.process.stdin.close()
                self.process.wait(timeout=3)
            except (OSError, ValueError, subprocess.TimeoutExpired):
                self.process.terminate()
                try:
                    self.process.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    self.process.kill()
                    self.process.wait(timeout=3)
        if self.reader is not threading.current_thread():
            self.reader.join(timeout=1)
        for stream in (self.process.stdin, self.process.stdout):
            if stream and not stream.closed:
                stream.close()
        self.job.close()
