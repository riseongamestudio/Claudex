"""Durable single-batch checkpoint bookkeeping. No messaging or process control."""
import argparse
import json
import os
import time
import uuid
from pathlib import Path


def save_once(path, value):
    with path.open('x', encoding='utf-8') as stream:
        json.dump(value, stream, indent=2)
        stream.flush()
        os.fsync(stream.fileno())


def idle_snapshot(run, first, second, owner):
    """Compare two complete Desktop inventories without waking an idle chat."""
    rid = run['run_id']
    required = run['required_peers']
    if (str(uuid.UUID(rid)) != rid or not required or owner in required.values()
            or len(set(required.values())) != run['required_peer_count']
            or len(required) != run['required_peer_count']):
        raise ValueError('Invalid peer inventory')
    if not set(required.values()) <= set(first) or set(first) != set(second) or owner in first:
        raise ValueError('Missing or changed inventory')
    result = dict(run_id=rid, mode='desktop_idle', peers={}, root_ready=True)
    for identifier, initial in first.items():
        current = second[identifier]
        for item in (initial, current):
            if (item.get('thread_id') != identifier or item.get('status') not in ('idle', 'notLoaded')
                    or item.get('turn_status') not in ('completed', 'failed', 'interrupted')
                    or not item.get('turn_id') or str(uuid.UUID(item['turn_id'])) != item['turn_id']
                    or type(item.get('completed_at')) not in (int, float)
                    or type(item.get('at')) not in (int, float)
                    or not 0 < item['completed_at'] <= item['at'] <= time.time()):
                raise ValueError('Nonterminal or unknown thread: ' + identifier)
        if (initial['at'] >= current['at']
                or any(initial[key] != current[key] for key in ('turn_id', 'turn_status', 'completed_at'))):
            raise ValueError('Turn changed since first inventory')
    for name, identifier in required.items():
        result['peers'][name] = dict(run_id=rid, thread_id=identifier, terminal=True,
                                     state='IDLE_VERIFIED', at=second[identifier]['at'],
                                     observations=[first[identifier], second[identifier]])
    return result


def observed_snapshot(folder, first, second, owner, requested):
    """Combine direct observations of all terminal turns with explicit holds for busy peers."""
    run = json.loads((folder / 'prepared-run.json').read_text(encoding='utf-8'))
    snapshot = idle_snapshot(run, first, second, owner)
    if not requested:
        return snapshot
    ledger = folder / ('checkpoint-' + run['run_id'])
    targets = json.loads((ledger / 'requested.json').read_text(encoding='utf-8'))
    if (targets.get('run_id') != run['run_id'] or targets.get('threads') != sorted(set(requested))
            or not set(requested) <= set(run['required_peers'].values())):
        raise ValueError('Checkpoint batch does not match original dispatch')
    status = record(folder, 'status')
    if {run['required_peers'][name] for name in status['held']} != set(requested):
        raise ValueError('Missing or unexpected held receipt')
    snapshot['explicit_holds'] = {}
    for identifier in requested:
        receipt = json.loads((ledger / (identifier + '.held')).read_text(encoding='utf-8'))
        if (not receipt.get('evidence') or receipt['at'] > first[identifier]['at']
                or receipt.get('released') or receipt.get('withdrawn')):
            raise ValueError('Recheck the original hold before taking both observations')
        snapshot['explicit_holds'][identifier] = receipt
    return snapshot


def record(folder, action, thread_id=None, evidence=None):
    run = json.loads((folder / 'prepared-run.json').read_text(encoding='utf-8'))
    rid = run['run_id']
    peers = run['required_peers']
    if (str(uuid.UUID(rid)) != rid or not peers or len(set(peers.values())) != len(peers)
            or len(peers) != run['required_peer_count']):
        raise ValueError('Invalid restart identity or peers')
    ledger = folder / ('checkpoint-' + rid)
    ledger.mkdir(exist_ok=True)
    batch = ledger / 'batch.json'
    if action == 'begin':
        save_once(batch, {'run_id': rid, 'at': time.time(), 'peers': peers})
        return peers
    initial = json.loads(batch.read_text(encoding='utf-8'))
    if initial['run_id'] != rid or initial['peers'] != peers:
        raise ValueError('Batch changed')
    if action in ('held', 'withdraw', 'resume'):
        if thread_id not in peers.values() or not evidence or not evidence.strip():
            raise ValueError('Exact sender and verified evidence required')
        row = {'run_id': rid, 'thread_id': thread_id, 'at': time.time(), 'evidence': evidence}
        if action == 'held':
            row.update(ready=True, terminal=True, state='READY_HELD')
        if action == 'resume' and not (ledger / (thread_id + '.held')).exists():
            raise ValueError('No held receipt')
        save_once(ledger / (thread_id + '.' + action), row)
        return row
    pending, held = [], {}
    for name, identifier in peers.items():
        path = ledger / (identifier + '.held')
        if any((ledger / (identifier + '.' + end)).exists() for end in ('withdraw', 'resume')):
            raise ValueError('Peer no longer held: ' + name)
        if not path.exists():
            pending.append(name)
            continue
        row = json.loads(path.read_text(encoding='utf-8'))
        if (row['thread_id'] != identifier or row['run_id'] != rid or row['at'] < initial['at']
                or row.get('ready') is not True or row.get('terminal') is not True or row.get('state') != 'READY_HELD'):
            raise ValueError('Invalid receipt: ' + name)
        held[name] = row
    if action == 'seal':
        if pending:
            raise ValueError('Missing checkpoints: ' + ', '.join(pending))
        value = {'run_id': rid, 'root_ready': True, 'peers': held}
        target = folder / 'fresh-checkpoints.json'
        if not target.exists():
            save_once(target, value)
        if json.loads(target.read_text(encoding='utf-8')) != value:
            raise ValueError('Sealed checkpoints changed')
    return {'pending': pending, 'held': list(held)}


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('folder', type=Path)
    parser.add_argument('action', choices=['begin', 'held', 'withdraw', 'status', 'seal', 'resume'])
    parser.add_argument('thread_id', nargs='?')
    parser.add_argument('evidence', nargs='?')
    args = parser.parse_args()
    print(json.dumps(record(args.folder, args.action, args.thread_id, args.evidence)))
