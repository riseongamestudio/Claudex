"""No socket guesses: exact view/thread sequence cancellation, bounded memory."""
from pathlib import Path
import sys
import uuid
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'app'))
from search_queries import LatestSearchRequests

threads = [str(uuid.uuid4()) for _ in range(3)]
clients = [str(uuid.uuid4()) for _ in range(3)]
queries = LatestSearchRequests(capacity=2)
assert queries.claim(threads[0]) is None
first = queries.claim(threads[0], clients[0], 1)
assert not first()
duplicate = queries.claim(threads[0], clients[0], 1)
assert not first() and not duplicate()
newer = queries.claim(threads[0], clients[0], 2)
assert first() and duplicate() and not newer()
older = queries.claim(threads[0], clients[0], 1)
assert older() and not newer(), 'late old request cannot cancel the newest query'
other_thread = queries.claim(threads[1], clients[0], 1)
assert not newer() and not other_thread()
other_client = queries.claim(threads[1], clients[1], 1)
assert newer() and not other_thread() and not other_client()
assert len(queries.latest) == 2
eviction = LatestSearchRequests(capacity=1)
retired = eviction.claim(threads[0], clients[0], 1)
eviction.claim(threads[1], clients[1], 1)
assert retired()
readmitted = eviction.claim(threads[0], clients[0], 1)
assert retired() and not readmitted(), 're-admission cannot resurrect an evicted request'
for client, seq in [(None, 1), (clients[0], None), ('bad', 1), (clients[0], True),
                    (clients[0], 0), (clients[0], 2**53), (clients[0], '1')]:
    try:
        queries.claim(threads[0], client, seq)
    except ValueError:
        pass
    else:
        raise AssertionError('Invalid cancellation token admitted')
print('PASS search request coalescing: exact view/thread isolation, monotonic updates, safe duplicates, cancelled stale/evicted requests and bounded keys')
