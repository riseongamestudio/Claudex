"""Send request links and bounded context through the Cockdex FCM project."""
import json
import os
from pathlib import Path
import queue
import threading
import time
from collections import OrderedDict, deque

import requests
from google.auth.transport.requests import Request
from google.oauth2.service_account import Credentials


PROJECT = 'cockdex-riseon'
LEGACY_PROJECT = 'cockdex'
ENDPOINT = f'https://fcm.googleapis.com/v1/projects/{PROJECT}/messages:send'
SCOPE = 'https://www.googleapis.com/auth/firebase.messaging'


class PushAlerts:
    def __init__(self, folder, device_tokens, server_id):
        self.device_tokens = device_tokens
        self.server_id = server_id
        self.credentials = None
        self.project_credentials = {}
        self.token_projects = OrderedDict()
        self.auth_lock = threading.Lock()
        self.jobs = queue.Queue(maxsize=64)
        self.stopped = threading.Event()
        self.pending_lock = threading.Lock()
        self.active = {}
        self.requests = OrderedDict()
        self.resolved = OrderedDict()
        self.timings = deque(maxlen=64)
        path = Path(os.environ.get('COCKDEX_FCM_CREDENTIALS') or Path(folder) / 'fcm-service-account.json')
        for source, allowed in ((path, {PROJECT, LEGACY_PROJECT}),
                                (Path(folder) / 'fcm-service-account.cockdex-legacy.json', {LEGACY_PROJECT})):
            try:
                if source.stat().st_size > 64 * 1024:
                    continue
                document = json.loads(source.read_text(encoding='utf-8'))
                project = document.get('project_id')
                if (document.get('type') == 'service_account' and project in allowed
                        and document.get('token_uri') == 'https://oauth2.googleapis.com/token'):
                    self.project_credentials[project] = Credentials.from_service_account_info(document, scopes=[SCOPE])
            except (OSError, ValueError, AttributeError):
                pass
        self.credentials = self.project_credentials.get(PROJECT) or self.project_credentials.get(LEGACY_PROJECT)
        if self.available:
            threading.Thread(target=self._run, daemon=True, name='cockdex-push').start()

    @property
    def available(self):
        return self.credentials is not None

    def _send(self, token, data, validate=False):
        if not self.available:
            return False
        with self.auth_lock:
            cached = self.token_projects.get(token)
        projects = [project for project in (cached, PROJECT, LEGACY_PROJECT)
                    if project in self.project_credentials]
        for project in dict.fromkeys(projects):
            result = self._send_project(project, token, data, validate)
            if result == 'accepted':
                with self.auth_lock:
                    self.token_projects[token] = project
                    self.token_projects.move_to_end(token)
                    while len(self.token_projects) > 128:
                        self.token_projects.popitem(last=False)
                return True
            # This explicit provider rejection proves the first attempt did not
            # deliver. Never retry an uncertain/network failure on another project.
            if result != 'sender_mismatch':
                return False
        return False

    def _send_project(self, project, token, data, validate=False):
        endpoint = f'https://fcm.googleapis.com/v1/projects/{project}/messages:send'
        try:
            with self.auth_lock:
                headers = {}
                request = Request()
                self.project_credentials[project].before_request(
                    lambda *args, **kwargs: request(*args, **(kwargs | {'timeout': 5})),
                    'POST', endpoint, headers,
                )
            clearing = data.get('type') == 'request_resolved'
            message = {'token': token, 'data': data, 'android': {
                'priority': 'normal' if clearing else 'high',
                'ttl': '86400s' if clearing else '60s', 'restricted_package_name': 'com.riseon.cockdex',
            }}
            response = requests.post(endpoint, headers=headers, json={'message': message, 'validate_only': validate},
                                     timeout=(3, 5), allow_redirects=False)
            if response.status_code == 200:
                return 'accepted'
            if response.status_code == 403:
                details = response.json().get('error', {}).get('details', [])
                if isinstance(details, list) and any(isinstance(item, dict)
                        and item.get('@type') == 'type.googleapis.com/google.firebase.fcm.v1.FcmError'
                        and item.get('errorCode') == 'SENDER_ID_MISMATCH' for item in details):
                    return 'sender_mismatch'
        except (requests.RequestException, ValueError):
            pass
        except Exception:
            # Credentials and provider replies may contain private material.
            pass
        return 'failed'

    def validate(self, token):
        return self._send(token, {'type': 'validation'}, validate=True)

    def show(self, key, thread_id, notice=None):
        if self.available:
            queued_at = time.time()
            marker = object()
            with self.pending_lock:
                self.active[key] = marker
                self.requests[key] = {'marker': marker, 'thread_id': thread_id, 'attempted': False}
                self.requests.move_to_end(key)
                while len(self.requests) > 2048:
                    self.requests.popitem(last=False)
            try:
                self.jobs.put_nowait((key, thread_id, queued_at, marker, dict(notice or {})))
            except queue.Full:
                with self.pending_lock:
                    if self.active.get(key) is marker:
                        self.active.pop(key, None)
                        self.requests.pop(key, None)
                    self.timings.append({'at': queued_at, 'result': 'queue_full'})

    def remove(self, key):
        with self.pending_lock:
            self.active.pop(key, None)
            request = self.requests.pop(key, None)
            if request and request['attempted']:
                # The worker sends this after any in-flight original message.
                # Android also keeps a bounded tombstone if FCM reorders them.
                self.resolved[key] = request['thread_id']
                while len(self.resolved) > 2048:
                    self.resolved.popitem(last=False)

    def resolve(self, key, thread_id):
        """Queue a tombstone for a known-invalid identity without an old RAM send."""
        with self.pending_lock:
            self.active.pop(key, None)
            self.requests.pop(key, None)
            self.resolved[key] = thread_id
            self.resolved.move_to_end(key)
            while len(self.resolved) > 2048:
                self.resolved.popitem(last=False)

    def diagnostics(self):
        with self.pending_lock:
            return {'available': self.available, 'queued': self.jobs.qsize() + len(self.resolved),
                    'recent': list(self.timings)}

    def _deliver(self, key, thread_id, queued_at, marker, notice=None):
        started = time.time()
        with self.pending_lock:
            current = self.active.get(key) is marker
        if not current or started - queued_at > 60:
            with self.pending_lock:
                self.timings.append({'at': started, 'queue_ms': round((started - queued_at) * 1000),
                                     'result': 'canceled' if not current else 'expired'})
            return
        payload = {'server_id': self.server_id(), 'thread_id': thread_id, 'request_id': key,
                   'sent_at_ms': str(round(started * 1000)),
                   'expires_at_ms': str(round((queued_at + 60) * 1000))}
        if (notice or {}).get('type') == 'task_completed':
            payload['type'] = 'task_completed'
        for field, limit in [('title', 160), ('body', 600)]:
            if isinstance((notice or {}).get(field), str):
                payload[field] = notice[field][:limit]
        if isinstance((notice or {}).get('actions'), list):
            payload['actions'] = json.dumps(notice['actions'][:3], ensure_ascii=False, separators=(',', ':'))
        # FCM's data budget is bytes, not characters; keep long Unicode previews
        # below it without dropping the exact request or action identities.
        while len(json.dumps(payload, ensure_ascii=False).encode('utf-8')) > 3600 and payload.get('body'):
            payload['body'] = payload['body'][:-40]
        kind = 'completions' if payload.get('type') == 'task_completed' else 'questions'
        for token in self.device_tokens(kind=kind):
            # Preferences may have changed while this job was queued or while
            # another device's provider request was in flight.
            if token not in self.device_tokens(kind=kind):
                continue
            with self.pending_lock:
                current = self.active.get(key) is marker
                if current and not self.stopped.is_set():
                    request = self.requests.get(key)
                    if request and request['marker'] is marker:
                        # Includes uncertain sends: resolution must still clear
                        # a notification accepted before a network timeout.
                        request['attempted'] = True
            if self.stopped.is_set() or not current:
                return
            send_started = time.monotonic()
            accepted = self._send(token, payload)
            with self.pending_lock:
                self.timings.append({'at': time.time(), 'queue_ms': round((started - queued_at) * 1000),
                                     'provider_ms': round((time.monotonic() - send_started) * 1000),
                                     'result': 'accepted' if accepted else 'failed'})

    def _deliver_resolved(self, key, thread_id):
        payload = {'type': 'request_resolved', 'server_id': self.server_id(),
                   'thread_id': thread_id, 'request_id': key,
                   'sent_at_ms': str(round(time.time() * 1000)),
                   # Earlier clients ignore this expired message instead of
                   # displaying an unsupported cancellation as a new request.
                   'expires_at_ms': '0'}
        for token in self.device_tokens():
            if self.stopped.is_set():
                return
            started = time.monotonic()
            accepted = self._send(token, payload)
            with self.pending_lock:
                self.timings.append({'at': time.time(), 'kind': 'resolve',
                                     'provider_ms': round((time.monotonic() - started) * 1000),
                                     'result': 'accepted' if accepted else 'failed'})

    def _run(self):
        while not self.stopped.is_set():
            with self.pending_lock:
                clearing = self.resolved.popitem(last=False) if self.resolved else None
            if clearing:
                self._deliver_resolved(*clearing)
                continue
            try:
                key, thread_id, queued_at, marker, notice = self.jobs.get(timeout=.25)
            except queue.Empty:
                continue
            try:
                self._deliver(key, thread_id, queued_at, marker, notice)
            except (OSError, ValueError):
                continue
            finally:
                with self.pending_lock:
                    if self.active.get(key) is marker:
                        self.active.pop(key, None)

    def close(self):
        self.stopped.set()
