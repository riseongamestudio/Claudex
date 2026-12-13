"""Actual BridgeProvenance over synthetic public proof files, not live claims."""
import hashlib
import json
import os
from pathlib import Path
import sys
import tempfile
import uuid

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'app'))
from bridge_provenance import BridgeProvenance, LEGACY_CONTEXT, VERSION, verified_display_text
from bridge_proof_generation import bridge_proof_generation
from chat_search_index import VisibleSearchIndex, SearchIndexError
from search_index_fixture import Fixture, row


def fails(function):
    try:
        function()
    except SearchIndexError:
        return
    raise AssertionError('Expected a bounded fail-closed generation error')


with tempfile.TemporaryDirectory(prefix='cockdex-proof033-tests-') as temporary:
    root = Path(temporary) / 'proofs'
    missing = bridge_proof_generation(root)
    assert missing == bridge_proof_generation(root)
    target, transport, sender = [str(uuid.uuid4()) for _ in range(3)]
    native, message, body = 'synthetic-native', 'synthetic-bridge', 'VISIBLE_SYNTHETIC_BODY'
    text = ('[From Claude Desktop session ' + json.dumps(sender) + '; bridge message '
            + json.dumps(message) + ']\n' + LEGACY_CONTEXT + '\n\n' + body)
    entry = row(text, 'collaborator', recipient_thread_id=target, message_id=native,
                source_thread_id=transport, native_text_sha256=hashlib.sha256(text.encode()).hexdigest())
    fixture = Fixture(temporary, [entry])
    index = VisibleSearchIndex()
    def query(term):
        token = bridge_proof_generation(root)
        # Fresh per-generation reader: no old positive/negative one-second TTL.
        reader = BridgeProvenance(root)
        def project(entries):
            result = []
            for original in entries:
                clean = {key: value for key, value in original.items() if key not in {
                    'author_app', 'author_id', 'author_title', 'author_provenance',
                    'bridge_message_id', 'bridge_message_sha256', 'display_text'}}
                claim = reader.lookup(clean)
                display = verified_display_text(clean, claim) if claim else None
                result.append({**clean, **(claim or {}), **({'display_text': display} if display is not None else {})})
            return result
        return index.search(fixture, term, project=project, projection_generation=token,
                            projection_current=lambda: bridge_proof_generation(root) == token)
    assert query('AI collaborator context')['total'] == 1, 'unverified literal remains visible'
    directory = root / target / hashlib.sha256(native.encode()).hexdigest()
    directory.mkdir(parents=True)
    proof = directory / (hashlib.sha256(message.encode()).hexdigest() + '.json')
    claim = {'schema_version': 1, 'issuer': 'bridge-claude-codex', 'issuer_version': VERSION,
        'evidence': 'verified-delivery-and-native-item', 'bridge_message_id': message,
        'recipient_thread_id': target, 'native_message_id': native, 'transport_thread_id': transport,
        'native_text_sha256': entry['native_text_sha256'], 'message_sha256': hashlib.sha256(body.encode()).hexdigest(),
        'sender_app': 'claude', 'sender_id': sender, 'created_at': 1}
    proof.write_text(json.dumps(claim), encoding='utf-8')
    first = bridge_proof_generation(root)
    assert first != missing and first == bridge_proof_generation(root)
    assert query('AI collaborator context')['total'] == 0 and query(body)['total'] == 1

    # In-place equal-size modification leaves directory mtime unchanged.
    old_directory_stamp, old_file_stamp = directory.stat().st_mtime_ns, proof.stat()
    changed = {**claim, 'message_sha256': '0' * 64}
    proof.write_text(json.dumps(changed), encoding='utf-8')
    os.utime(proof, ns=(old_file_stamp.st_atime_ns, old_file_stamp.st_mtime_ns))
    assert directory.stat().st_mtime_ns == old_directory_stamp
    assert bridge_proof_generation(root) != first
    assert query('AI collaborator context')['total'] == 1, 'invalidated claim cannot retain hidden-prefix projection'
    proof.write_text(json.dumps(claim), encoding='utf-8')
    assert query('AI collaborator context')['total'] == 0

    duplicate = directory / ('a' * 64 + '.json')
    duplicate.write_text('{}', encoding='utf-8')
    assert query('AI collaborator context')['total'] == 1, 'ambiguous/unrecognized claim set is unverified'
    duplicate.unlink()
    assert query('AI collaborator context')['total'] == 0
    proof.unlink()
    assert query('AI collaborator context')['total'] == 1, 'removed proof invalidates cached positive projection'

    proof.write_text(json.dumps(claim), encoding='utf-8')
    fails(lambda: bridge_proof_generation(root, max_bytes=1))
    unexpected = directory / 'unexpected.txt'
    unexpected.write_text('synthetic only', encoding='utf-8')
    fails(lambda: bridge_proof_generation(root))
    unexpected.unlink()
    other_target = root / str(uuid.uuid4())
    other_target.mkdir()
    fails(lambda: bridge_proof_generation(root, max_targets=1))
    other_target.rmdir()
    print('PASS isolated033 proof generation: full known-layout bounds, content hashes incl same-size in-place changes, real verified projection add/edit/ambiguous/remove invalidation and fresh reader without TTL reuse; no live proofs read')
