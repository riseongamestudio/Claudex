"""Bounded cancellation of obsolete read-only searches within one client view.

Client IDs are coalescing keys, never authentication or chat authority. A client
closing without a newer request may leave one finite shared index build running.
"""
from collections import OrderedDict
import threading
import uuid


class LatestSearchRequests:
    def __init__(self, capacity=512):
        if type(capacity) is not int or not 1 <= capacity <= 4096:
            raise ValueError('Invalid search request capacity')
        self.capacity = capacity
        self.lock = threading.Lock()
        self.latest = OrderedDict()

    def claim(self, thread_id, client_id=None, request_seq=None):
        if client_id is None and request_seq is None:
            return None
        try:
            valid_id = isinstance(client_id, str) and str(uuid.UUID(client_id)) == client_id
        except (ValueError, TypeError, AttributeError):
            valid_id = False
        if (not valid_id or type(request_seq) is not int
                or not 1 <= request_seq <= 9007199254740991):
            raise ValueError('Mã lượt tìm kiếm không hợp lệ')
        key = (thread_id, client_id)
        with self.lock:
            previous = self.latest.get(key)
            record = previous if previous is not None and request_seq == previous[0] else (request_seq, object())
            if previous is None or request_seq >= previous[0]:
                self.latest[key] = record
                self.latest.move_to_end(key)
                while len(self.latest) > self.capacity:
                    self.latest.popitem(last=False)

        def cancelled():
            with self.lock:
                # An evicted sequence re-admitted later belongs to a new token.
                # Equality of the numeric sequence must not revive old work.
                return self.latest.get(key) is not record
        return cancelled
