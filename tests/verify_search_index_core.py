"""Synthetic/adversarial tests only; no user history, live server or native actor."""
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import sys
import tempfile
import threading
import time
from types import SimpleNamespace
import uuid

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'app'))
from chat_search import search_conversation
from chat_search_index import VisibleSearchIndex, SearchCancelled, SearchIndexError, SearchIndexCapacity
from search_index_fixture import Fixture, row


def search(index, session, query, **extra):
    return index.search(session, query, projection_generation='synthetic-provenance-v1', **extra)


def fails(error_type, function):
    try:
        function()
    except error_type:
        return
    raise AssertionError('Expected ' + error_type.__name__)


with tempfile.TemporaryDirectory(prefix='cockdex-search033-tests-') as temporary:
    bridge = 'BRIDGE_HEADER_PRIVATE\nvisible bridge needle'
    native = ('Message Type: MESSAGE\nTask name: /root/HIDDEN_TASK\n'
              'Sender: /root/HIDDEN_AUTHOR\nPayload:\nvisible native needle')
    values = [row('😀 old literal [needle] second [needle]', metadata='METADATA_PRIVATE'),
              row('ANALYSIS_PRIVATE', 'analysis'), row('TOOL_PRIVATE', 'tool_output'),
              row(bridge, 'collaborator'), row(native, 'collaborator', message_source='native_agent',
                  agent_recipient='/root/HIDDEN_TASK', agent_author='/root/HIDDEN_AUTHOR')]
    values += [row('ordinary filler ' + str(i)) for i in range(200)]
    fixture, index = Fixture(temporary, values), VisibleSearchIndex()
    def project(entries):
        return [{**entry, 'author_provenance': 'verified_bridge_projection_v1',
                 'display_text': 'visible bridge needle'} if entry['text'] == bridge else entry for entry in entries]
    actual = search(index, fixture, 'needle', project=project, limit=1)
    expected = search_conversation(fixture, 'needle', limit=1, project=project)
    assert {key: value for key, value in actual.items() if key != 'cache'} == expected
    calls = fixture.calls
    assert search(index, fixture, '[needle]', project=project)['total'] == 2
    assert search(index, fixture, 'needle', project=project, offset=2, limit=1)['has_more']
    for hidden in ('BRIDGE_HEADER_PRIVATE', 'HIDDEN_AUTHOR', 'HIDDEN_TASK', 'ANALYSIS_PRIVATE', 'TOOL_PRIVATE', 'METADATA_PRIVATE'):
        assert search(index, fixture, hidden, project=project)['total'] == 0
        assert hidden not in repr(index.snapshots), 'raw private carrier was retained'
    assert fixture.calls == calls, 'repeat queries and pages must not reparse source'
    assert index.metrics['builds'] == 1 and index.bytes <= index.max_bytes
    boundary = fixture.entries_seen
    fixture.append(row('appended needle'))
    assert search(index, fixture, 'needle', project=project, through=boundary)['total'] == 4
    assert fixture.calls == calls, 'old through snapshot survives verified append without replay'
    latest = search(index, fixture, 'needle', project=project)
    assert latest['total'] == 5 and latest['cache']['status'] == 'extended'
    assert fixture.calls == calls + 1 and index.metrics['extensions'] == 1
    other = Fixture(temporary, [row('other thread only')])
    assert search(index, other, 'needle')['total'] == 0
    assert search(index, fixture, 'other thread', project=project)['total'] == 0
    before = fixture.calls
    index.search(fixture, 'needle', project=project, projection_generation='synthetic-provenance-v2')
    assert fixture.calls > before, 'provenance generation must force a new visible projection'
    fails(SearchIndexError, lambda: index.search(fixture, 'needle', project=project,
        projection_generation='synthetic-provenance-v2', projection_current=lambda: False))

    for change in ('rewrite', 'truncate', 'replace', 'rewrite_and_append'):
        changed, cache = Fixture(temporary, [row('ORIGINAL')] * 150), VisibleSearchIndex()
        search(cache, changed, 'ORIGINAL')
        if change == 'truncate':
            changed.path.write_bytes(b'')
        elif change == 'replace':
            replacement = Path(temporary) / 'replacement.jsonl'
            replacement.write_bytes(changed.path.read_bytes())
            os.replace(replacement, changed.path)
        else:
            original = changed.path.read_bytes()
            # Rewrite in the middle, outside any head/tail shortcut.
            position = changed.offsets[75]
            rewritten = original[:position] + original[position:].replace(b'ORIGINAL', b'REPLACED', 1)
            changed.path.write_bytes(rewritten)
            if change == 'rewrite_and_append':
                changed.append(row('new append'))
        fails(SearchIndexError, lambda: search(cache, changed, 'ORIGINAL'))

    generation, cache = Fixture(temporary, [row('old text')]), VisibleSearchIndex()
    search(cache, generation, 'old')
    generation.path.write_text(json.dumps(row('new text')) + '\n', encoding='utf-8')
    generation.history_version = 'v2'
    generation.refresh()
    assert search(cache, generation, 'new')['total'] == 1
    assert search(cache, generation, 'old')['total'] == 0

    large, capped = Fixture(temporary, [row('huge ' + 'x' * 6000)]), VisibleSearchIndex(max_bytes=8192, snapshot_bytes=4096)
    fails(SearchIndexCapacity, lambda: search(capped, large, 'huge'))
    calls = large.calls
    fails(SearchIndexCapacity, lambda: search(capped, large, 'huge'))
    assert large.calls == calls, 'negative capacity result avoids repeated failed indexing'
    fallback = search(capped, large, 'huge', oversized='uncached')
    assert fallback['total'] == 1 and fallback['cache']['status'] == 'oversized_uncached' and fallback['cache']['complete']
    assert capped.bytes <= capped.max_bytes and not any(snapshot.rows for snapshot in capped.snapshots.values())
    source_capped = VisibleSearchIndex(max_source_bytes=1)
    fails(SearchIndexCapacity, lambda: search(source_capped, large, 'huge'))
    assert source_capped.metrics['source_pages'] == 0
    # An oversized active rollout may append after the admitted boundary while
    # the explicit uncached fallback is scanning.  Search the admitted prefix
    # successfully; a rewrite/truncate must still fail the prefix digest check.
    active_large = Fixture(temporary, [row('active needle ' + str(i)) for i in range(160)])
    active_large.pause, active_large.resume = threading.Event(), threading.Event()
    active_index = VisibleSearchIndex(max_source_bytes=1)
    active_result = []
    def active_search():
        try:
            active_result.append(search(active_index, active_large, 'needle', oversized='uncached'))
        except Exception as error:
            active_result.append(error)
    active_thread = threading.Thread(target=active_search)
    active_thread.start()
    assert active_large.pause.wait(2)
    active_large.append(row('post-boundary needle'))
    active_large.resume.set()
    active_thread.join(3)
    assert active_result and not isinstance(active_result[0], Exception), active_result
    assert active_result[0]['total'] == 160 and active_result[0]['cache']['complete']
    rewritten_large = Fixture(temporary, [row('rewrite needle ' + str(i)) for i in range(160)])
    rewritten_index = VisibleSearchIndex(max_source_bytes=1)
    search(rewritten_index, rewritten_large, 'needle', oversized='uncached')
    original = rewritten_large.path.read_bytes()
    position = rewritten_large.offsets[80]
    rewritten_large.path.write_bytes(original[:position] + original[position:].replace(b'rewrite needle', b'changed text', 1))
    rewritten_large.append(row('post-rewrite needle'))
    rewritten_large.refresh()
    fails(SearchIndexError, lambda: search(rewritten_index, rewritten_large, 'needle', oversized='uncached'))
    truncated_text = Fixture(temporary, [row('full text beyond preview')])
    fails(SearchIndexError, lambda: search(VisibleSearchIndex(), truncated_text, 'full', text_limit=4))
    fails(SearchIndexError, lambda: search(VisibleSearchIndex(), fixture, 'needle', project=lambda entries: []))

    lru = VisibleSearchIndex(max_bytes=16384, snapshot_bytes=8192, max_snapshots=2)
    for _ in range(4):
        search(lru, Fixture(temporary, [row('small visible text')]), 'small')
        assert len(lru.snapshots) <= 2 and lru.bytes <= lru.max_bytes
    assert lru.metrics['evictions'] >= 2

    # One build, many concurrent queries: cancelled queued requests do no matching.
    concurrent, coalesced = Fixture(temporary, [row('needle ' + str(i)) for i in range(130)]), VisibleSearchIndex()
    concurrent.pause, concurrent.resume = threading.Event(), threading.Event()
    cancelled_builder, cancelled_waiter = threading.Event(), threading.Event()
    with ThreadPoolExecutor(max_workers=5) as pool:
        builder = pool.submit(search, coalesced, concurrent, 'old query', cancelled=cancelled_builder.is_set)
        assert concurrent.pause.wait(2)
        abandoned = pool.submit(search, coalesced, concurrent, 'abandoned query', cancelled=cancelled_waiter.is_set)
        current = pool.submit(search, coalesced, concurrent, 'needle')
        cancelled_waiter.set()
        fails(SearchCancelled, lambda: abandoned.result(timeout=2))
        cancelled_builder.set()
        concurrent.resume.set()
        fails(SearchCancelled, lambda: builder.result(timeout=2))
        assert current.result(timeout=2)['total'] == 130
    assert coalesced.metrics['builds'] == 1 and concurrent.calls == 3
    assert coalesced.metrics['cancelled_waiters'] == 1
    assert not coalesced.busy and coalesced.waiters == 0

    unread = Fixture(temporary, [row('already admitted')])
    with unread.path.open('a', encoding='utf-8') as stream:
        stream.write(json.dumps(row('not admitted yet')) + '\n')
    admitted = search(VisibleSearchIndex(), unread, 'admitted')
    assert admitted['total'] == 1 and admitted['cache']['complete'], 'search admitted history while source is still appending'

    for mutation in ('append', 'rewrite'):
        racing, race_cache = Fixture(temporary, [row('ORIGINAL needle')] * 130), VisibleSearchIndex()
        racing.pause, racing.resume = threading.Event(), threading.Event()
        with ThreadPoolExecutor(max_workers=1) as pool:
            build = pool.submit(search, race_cache, racing, 'needle')
            assert racing.pause.wait(2)
            if mutation == 'append':
                racing.append(row('new needle'))
            else:
                racing.path.write_bytes(racing.path.read_bytes().replace(b'ORIGINAL', b'REPLACED'))
                racing.refresh()
            racing.resume.set()
            if mutation == 'append':
                assert build.result(timeout=2)['total'] == 130
                assert search(race_cache, racing, 'needle')['total'] == 131
            else:
                fails(SearchIndexError, lambda: build.result(timeout=2))
                assert not race_cache.snapshots

    changed_projection = Fixture(temporary, [row('visible')])
    generation_current = [True]
    def mutate_projection(entries):
        generation_current[0] = False
        return entries
    race_cache = VisibleSearchIndex()
    fails(SearchIndexError, lambda: search(race_cache, changed_projection, 'visible',
        project=mutate_projection, projection_current=lambda: generation_current[0]))
    assert not race_cache.snapshots and not race_cache.busy

print('PASS isolated033: complete visible parity, no hidden retained data, repeat/paging cache, exact identity/provenance, append snapshots, rewrite/truncate/replace rejection, caps/LRU/explicit fallback, coalesced scan and cancelled waiters')
