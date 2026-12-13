"""Content-free provider-history preflight for the worker gateway.

The Desktop owner must derive this evidence from the exact native recipient and
its effective provider route. Workers cannot supply or override it. This module
does not discover providers, read global defaults, grant authority, or send input.
"""
from __future__ import annotations

from contextlib import closing
import sqlite3

PROTOCOL = 1
HOST_RESULT = 'cockdex.worker_event'
REASONS = frozenset({'provider_history_incompatible', 'provider_history_preflight_unavailable'})


def assess(target, main_thread_id, owner_epoch):
    """Return a bounded decision; absence is not a claim of incompatibility.

    A new owner contract must carry this metadata before a production gateway
    can identify per-thread provider history support without guessing.
    """
    unavailable = {'allowed': False, 'reason': 'provider_history_preflight_unavailable'}
    if (not isinstance(target, dict) or target.get('ready') is not True
            or target.get('main_thread_id') != main_thread_id
            or target.get('epoch') != owner_epoch):
        return unavailable
    provider = target.get('model_provider_id')
    metadata = target.get('provider_history')
    if (not isinstance(provider, str) or not 0 < len(provider) <= 128 or '\0' in provider
            or not isinstance(metadata, dict) or type(metadata.get('protocol')) is not int
            or metadata['protocol'] != PROTOCOL
            or metadata.get('provider_id') != provider):
        return unavailable
    kind = metadata.get('route_kind')
    # "other" must be positively identified by the trusted owner. A missing
    # provider or an unknown endpoint must not be silently called another route.
    if kind == 'other' and metadata.get('evidence') == 'native_thread_effective_provider':
        return {'allowed': True, 'reason': None}
    if kind != 'cockpit_codex_local_access':
        return unavailable
    if metadata.get('evidence') not in {'authenticated_provider_connection', 'authenticated_provider_capability'}:
        return unavailable
    capabilities = metadata.get('capabilities')
    compatible = (metadata.get('evidence') == 'authenticated_provider_capability'
                  and isinstance(capabilities, dict)
                  and type(capabilities.get('protocol')) is int
                  and capabilities['protocol'] == PROTOCOL
                  and capabilities.get('account_rebuild') is True
                  and isinstance(capabilities.get('standalone_host_results'), list)
                  and len(capabilities['standalone_host_results']) <= 64
                  and all(isinstance(name, str) and len(name) <= 128 for name in capabilities['standalone_host_results'])
                  and HOST_RESULT in capabilities['standalone_host_results'])
    return {'allowed': compatible,
            'reason': None if compatible else 'provider_history_incompatible'}


class CompatibilityReceipts:
    """Additional metadata in the existing private event WAL, no state changes.

    Short independent connections close after each operation. The event store
    retains its existing owner lock, immutable payload and transition contract.
    No credentials, endpoint URLs, worker text or provider account IDs are saved.
    """
    def __init__(self, database):
        self.database = database

    def _open(self):
        connection = sqlite3.connect(self.database, timeout=5)
        connection.execute('PRAGMA synchronous=FULL')
        connection.execute('''CREATE TABLE IF NOT EXISTS worker_provider_holds_v1(
            event_id TEXT PRIMARY KEY, reason TEXT NOT NULL)''')
        return connection

    def hold(self, event_id, reason):
        if reason not in REASONS:
            raise ValueError('Invalid provider preflight reason')
        with closing(self._open()) as connection, connection:
            # An already dispatched/terminal event must never acquire a new hold.
            connection.execute('''INSERT INTO worker_provider_holds_v1(event_id,reason)
                SELECT id,? FROM worker_events WHERE id=? AND state='queued'
                ON CONFLICT(event_id) DO UPDATE SET reason=excluded.reason''', (reason, event_id))

    def queued_target(self, event_id):
        with closing(self._open()) as connection:
            row = connection.execute('''SELECT w.main_thread_id FROM worker_events e
                JOIN worker_registrations w ON w.id=e.registration_id
                WHERE e.id=? AND e.state='queued' AND w.revoked=0''', (event_id,)).fetchone()
        return row[0] if row else None

    def clear(self, event_id):
        with closing(self._open()) as connection, connection:
            connection.execute('DELETE FROM worker_provider_holds_v1 WHERE event_id=?', (event_id,))

    def decorate(self, receipt):
        if receipt.get('state') != 'queued':
            return receipt
        with closing(self._open()) as connection:
            row = connection.execute('SELECT reason FROM worker_provider_holds_v1 WHERE event_id=?',
                                     (receipt['event_id'],)).fetchone()
        if not row or row[0] not in REASONS:
            return receipt
        return dict(receipt, reason=row[0], no_dispatch=True,
                    retry='same_event_id_after_compatible_provider_preflight')
