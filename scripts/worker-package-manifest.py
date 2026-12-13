"""Hash the public worker CLI and its explicit source/dependency contract only."""
import argparse
import hashlib
import importlib.metadata
import json
from pathlib import Path
import platform
import sys

SOURCES = ('CockdexWorker.spec', 'scripts/cockdex-worker.py', 'app/worker_events.py',
           'app/worker_gateway.py', 'app/worker_relay.py', 'app/desktop_relay.py', 'app/control.py',
           'app/desktop_async.py', 'app/desktop_questions.py', 'app/turn_outcome.py',
           'app/app_paths.py', 'app/engine_compatibility.py', 'app/form_schema.py', 'app/external_urls.py',
           'app/relay-protocol-contract.json', 'app/worker-relay-protocol-contract.json')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('executable', type=Path)
    parser.add_argument('--output', required=True, type=Path)
    args = parser.parse_args()
    root = Path(__file__).resolve().parents[1]
    executable = args.executable.resolve(strict=True)
    if executable.name != 'CockdexWorker.exe' or args.output.resolve() == executable:
        raise ValueError('Expected CockdexWorker.exe and a separate JSON manifest')
    def entry(path, label):
        return {'path': label, 'size': path.stat().st_size,
                'sha256': hashlib.sha256(path.read_bytes()).hexdigest()}
    value = {'schema_version': 1, 'name': 'CockdexWorker', 'worker_events_protocol': 1,
             'activation': 'explicit opt-in serve only', 'autostart': False,
             'desktop_bootstrap': False, 'grants_desktop_caller_identity': False,
             'python': sys.version.split()[0], 'platform': platform.platform(),
             'artifact': entry(executable, executable.name),
             'source_files': [entry(root / name, name) for name in SOURCES],
             'runtime_dependencies': {name: importlib.metadata.version(name) for name in
                 ('attrs', 'jsonschema', 'jsonschema-specifications', 'referencing', 'rpds-py')},
             'capture_contract': {
                 'reads_entire_original_jsonl': True,
                 'max_event_bytes': 8 * 1024 * 1024,
                 'whole_file_limit': None, 'line_count_limit': None,
                 'incremental_sha256': True, 'source_stat_stability_checks': True,
                 'exactly_one_top_level_thread_started': True,
                 'opaque_native_compatibility':
                     'Only exactly two nonempty string item.id members under unique root type '
                     'item.started/item.completed and unique item.type web_search; neither ID selected. '
                     'All other duplicate members rejected.',
                 'gateway_json_limit_unchanged': 96 * 1024,
                 'provenance_gates_unchanged': True,
                 'runbook': 'docs/worker-capture-025.md'},
             'runtime_evidence': {
                 'active_main_delivery': 'Measured with Windows0.1.22; see worker-runbook.md. Not a per-build certification.',
                 'idle_wake': 'Measured after Main final with Windows0.1.22; see worker-runbook.md. Not a per-build certification.',
                 'gateway_lifecycle': 'Windows0.1.23 frozen status/shutdown tested separately from native event delivery; verify exact artifact hash.',
                 'streaming_capture': 'Candidate025 captured two exact original completed worker logs; verify accompanying artifact-specific evidence. Not a per-build certification.'}}
    args.output.write_text(json.dumps(value, indent=2) + '\n', encoding='utf-8')
    print(json.dumps({'manifest': str(args.output), 'artifact_sha256': value['artifact']['sha256']}))


if __name__ == '__main__':
    main()
