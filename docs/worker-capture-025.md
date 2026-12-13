# Worker capture recovery — candidate025

This standalone worker artifact fixes capture of complete saved `codex exec
--json` output. It is explicitly invoked; it does not replace the installed
Windows0.1.23 worker, restart Desktop, start a gateway, or change an existing
gateway's WAL. Verify this directory's `worker-package-manifest.json` artifact
hash before using its `CockdexWorker.exe`.

The untouched installed023 worker failed the actual UI worker log at its
96 KiB per-event boundary (`executor_stdout_limit`). That log has90 lines,
1654956 bytes total, and a1134331-byte event. The actual IAP log failed earlier
with `duplicate_json_key`: native web-search events contain two `item.id`
members. Its96 lines total1880614 bytes; its largest event is1096404 bytes.
Neither failure was a1 MiB whole-file limit. The old frozen capture also had
a64 MiB file ceiling and100000-line ceiling.

Candidate025 streams and hashes every original byte through EOF. There is no
whole-file or line-count ceiling; memory is bounded by an8 MiB JSONL event
(including its line terminator). It checks file identity, size and timestamps
before opening, after opening, after scanning and before output publication.
Capture rejects files that change while inspected. UTF-8 and JSON are validated
throughout, including after the real `thread.started` event. Exactly one
top-level `thread.started` must be present; quoted or nested examples do not
establish an executor identity. The saved rollout must still pass the existing
`source=exec`, accepted originator, exact worker ID and Codex-home gates.

JSON objects retain their ordered member pairs during validation. The only
duplicate-key compatibility exception is exactly two nonempty string members
at root `item.id`, with unique root `type=item.started|item.completed` and
unique root `item.type=web_search`. The entire such event is opaque: neither
tool ID is selected or used as an executor identity. Other duplicate members,
including discriminator and worker identity duplicates, are rejected. The
gateway's separate96 KiB JSON request contract remains unchanged.

## Capture a completed worker without rerunning it

Use the original stdout JSONL and two distinct new supervisor-owned output
files. Use the exact Codex evidence home that contains the original rollout.
The side-by-side recovery package places the executable beside this document.
In a full Windows or worker-tools archive, run from the extracted package root;
the executable is there and the documentation is under `docs`.

```powershell
$workerCLI = Join-Path $PWD 'CockdexWorker.exe'
& $workerCLI --codex-home 'C:\Users\NGDtuanh\.codex' capture `
  --exec-jsonl 'C:\Work\ExistingJob\exec.jsonl' `
  --thread-started-file 'C:\Work\Recovery\started.json' `
  --evidence-file 'C:\Work\Recovery\evidence.json'
```

Ensure `C:\Work\Recovery` already exists. Successful output retains the existing
worker ID and exact observed launch metadata, and adds `executor_stdout` with
the original file's path, byte count and incremental SHA-256. Retrying against
the same complete source and output paths is idempotent. Older matching capture
evidence can gain that hash binding; conflicting bindings are rejected.

Capture does not register a worker or send a result. Continue the existing
supervisor-approved registration/event procedure only after reviewing capture
success. Reuse existing immutable registration/event files when present; never
create replacement UUIDs to resolve uncertain delivery. No job rerun, Desktop
reload or gateway shutdown is needed for capture recovery.

Errors include `executor_stdout_event_too_large`, `executor_stdout_changed`,
`invalid_executor_jsonl`, `duplicate_json_key`, `ambiguous_executor_started_event`
and existing provenance/conflict errors. Parsing/provenance/path conflicts are
checked before publishing capture files. Errors never include the tool body or
credentials. Capture evidence is supervisor provenance, not a new grant of
authority.

## Evidence scope

The source candidate passed22 focused offline tests and existing executor
metadata/gateway suites. It captured both exact original completed worker logs
without editing them, registering workers, sending events, or touching Main's
gateway. Frozen candidate results and hashes accompany this package. Earlier
active-delivery/idle-wake results apply to their measured builds; they are not
new per-build certification of this capture fix.
