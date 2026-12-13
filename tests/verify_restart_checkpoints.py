import json
import sys
import tempfile
import uuid
from pathlib import Path
from unittest.mock import patch
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
from restart_checkpoints import record, idle_snapshot


def rejects(*args):
    try:
        record(*args)
    except (ValueError, FileExistsError):
        return
    raise AssertionError(args)


with tempfile.TemporaryDirectory() as temp:
    base = Path(temp)
    a, b = str(uuid.uuid4()), str(uuid.uuid4())
    run = dict(run_id=str(uuid.uuid4()), required_peers={'a': a, 'b': b}, required_peer_count=2)
    (base / 'prepared-run.json').write_text(json.dumps(run))
    assert record(base, 'begin') == run['required_peers']
    rejects(base, 'begin')
    rejects(base, 'held', 'unknown', 'wrong target')
    record(base, 'held', a, 'verified terminal')
    rejects(base, 'held', a, 'duplicate')
    rejects(base, 'seal')
    with patch('restart_checkpoints.time.time', return_value=9999999999):
        record(base, 'held', b, 'verified terminal')
        assert record(base, 'seal')['held'] == ['a', 'b']
        record(base, 'seal')
        record(base, 'withdraw', b, 'new human task')
        rejects(base, 'seal')
        record(base, 'resume', a, 'dispatch reserved')
        rejects(base, 'resume', a, 'duplicate')
print('PASS one durable batch, delayed peer, duplicates, withdrawal and exact resume')

owner, other = str(uuid.uuid4()), str(uuid.uuid4())
initial = {i: dict(thread_id=i, status='notLoaded', turn_id=str(uuid.uuid4()),
                   turn_status='failed', completed_at=100, at=101) for i in [a, b, other]}
current = {i: dict(row, at=103) for i, row in initial.items()}
verified = idle_snapshot(run, initial, current, owner)
assert all(row['state'] == 'IDLE_VERIFIED' and 'ready' not in row for row in verified['peers'].values())
for invalid in ({a: current[a]}, {**current, other: dict(current[other], status='active')},
                {**current, b: dict(current[b], turn_id=str(uuid.uuid4()))},
                {**current, a: dict(current[a], turn_status='inProgress')},
                {**current, b: dict(current[b], completed_at=None)}, initial):
    try:
        idle_snapshot(run, initial, invalid, owner)
    except ValueError:
        continue
    raise AssertionError('Unstable idle inventory accepted')
print('PASS no-contact idle path, unrelated active session, missing/changed/unfinished turns')

from restart_checkpoints import observed_snapshot, save_once
import time
with tempfile.TemporaryDirectory() as temp:
    base = Path(temp)
    (base / 'prepared-run.json').write_text(json.dumps(run))
    record(base, 'begin')
    ledger = base / ('checkpoint-' + run['run_id'])
    save_once(ledger / 'requested.json', dict(run_id=run['run_id'], threads=[a]))
    record(base, 'held', a, 'verified receipt from a')
    now = time.time()
    with patch('restart_checkpoints.time.time', return_value=now+60):
        first = {i: dict(item, at=now+2) for i, item in initial.items()}
        second = {i: dict(item, at=now+5) for i, item in initial.items()}
        verified = observed_snapshot(base, first, second, owner, [a])
        assert list(verified['explicit_holds']) == [a]
        assert verified['peers']['b']['state'] == 'IDLE_VERIFIED'
        record(base, 'withdraw', a, 'new job started')
        try:
            observed_snapshot(base, first, second, owner, [a])
        except ValueError:
            pass
        else:
            raise AssertionError('Withdrawal not detected')
print('PASS mixed inventory, only active peers contacted, explicit withdrawal rejected')
