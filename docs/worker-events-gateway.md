# Independent worker events into an existing Desktop conversation

Architecture and module review on 2026-12-12. No worker, message, model invocation,
configuration change, or Desktop restart was performed during this review.
Later coordinated active, idle-wake and same-WAL packaged-gateway-restart pilots
passed; see [the operational runbook](worker-runbook.md) and its exact evidence
timestamps. The design/isolated checks below do not stand in for those pilots.

## Existing standalone MCP boundary

The CLI inspected for the original design was0.160.0. Its public help supports independent
`codex exec --json --output-last-message <path>` and
`codex exec resume <exact-worker-UUID> <prompt>`. An exec process ends after its
final response; a persisted session can be resumed later. Neither fact proves a
callback into an existing Desktop-owned conversation.

The bundled codex-app-tools26.1209.22210 MCP manifest has `enabled:false`.
Its adapter correctly obtains the caller ID from executor-supplied per-call
metadata, including `x-codex-turn-metadata.thread_id`; it requires the endpoint
supplied by Desktop. There is no reviewed public bootstrap that grants a
standalone worker its own Desktop app-tools connection. Inheriting an endpoint
alone does not prove that grant. Do not use a registered Main ID as caller
context, discover arbitrary pipes, synthesize signed metadata, or switch to a
human-input adapter.

The installed bridge's public `deliver()` rejects Codex calling
`send_to_codex` with `wrong_tool`. Its CLI queue route targets terminal/daemon
sessions, with no measured guarantee that it wakes a conversation currently
owned by Desktop. No callback success was found in the eight newest existing
`source=exec`, `originator=codex_exec` rollouts inspected for messaging calls.

## Supported tool-output delivery candidate

The public [App Server protocol](https://learn.chatgpt.com/docs/app-server)
documents `turn/start` with empty user input and a standalone tool result:

```json
{
  "method": "turn/start",
  "params": {
    "threadId": "<registered-existing-main-UUID>",
    "input": [],
    "toolOutput": {
      "name": "worker_event",
      "namespace": "cockdex",
      "output": "<serialized-worker-event>"
    }
  }
}
```

The output remains a `functionCallOutput` item. An active turn queues the
output; an idle conversation starts a turn. The bundled2770 generated schema
also contains `TurnStartParams.toolOutput` and `TurnToolOutput`, and the
existing `relay-protocol-contract.json` already includes that field in its
upgrade-compatibility contract. This is schema and protocol evidence, not a
successful end-to-end wake measurement.

Use a separate Relay worker-event operation on the connection already owned by
the original Desktop process. Do not call `send_message`, submit nonempty
`input`, set `clientUserMessageId`, impersonate a native inter-chat sender, or
change Main's model, policy or tools. The output is a genuine result of the
Claudex worker-event gateway, with the worker's identity inside its envelope.
No standalone worker needs a Desktop app-tools identity for this route.

## Minimal gateway contract

- Privileged registration binds a real worker session UUID to one exact Main
  UUID and a bounded worker description. The supervisor obtains the worker ID
  from its actual executor's `thread.started` event, rather than trusting an
  arbitrary worker-provided source ID. Worker credentials authorize only that
  registration and never a target selected in an event body.
- Persist the registration and each event in SQLite WAL with FULL synchronous
  durability before dispatch. An event has a stable UUID, immutable payload
  hash, worker UUID, fixed Main UUID, event kind, text, and creation time.
- An exact duplicate returns its existing receipt. Reuse of an event UUID with
  different content or a different registration is rejected. Revocation blocks
  new events and dispatch of queued events.
- State changes are `queued -> submitted -> accepted | error | uncertain`.
  Commit `submitted` before the first native write. A lost acknowledgment,
  process restart during submitted, timeout or ambiguous error becomes
  `uncertain`; never automatically send that event again.
- Recover queued events without a previous attempt. Recover uncertain events
  by inspecting the exact Main's native `functionCallOutput` history for the
  envelope's event UUID and payload hash. Absence from a partial history page
  does not prove nondelivery and does not permit a blind resend.
- An accepted native request proves handoff only. Distinct evidence must show
  Main actually continued after being idle/final. Keep that observation separate
  from gateway receipt and persisted history.

The serialized output envelope should identify its real gateway source, event
UUID, worker UUID, fixed Main UUID, kind, and text. Do not name it
`codex_app.send_message_to_thread`, which the gateway did not execute. Claudex
needs an explicit renderer for this standalone output, without inventing a
matching function call or appending a human bubble.

## Validation before an idle-Main pilot

Use isolated adapters to cover wrong registration/target, revoked worker,
UUID conflict, duplicate calls, concurrent dispatch, process recovery, native
rejection, lost acknowledgments and history reconciliation. Assert exactly
`input:[]` plus `toolOutput`, with no settings overrides or human fallback.

Then coordinate one harmless registered worker and one explicitly selected
existing Main. First prove delivery while Main is active, then separately
allow Main to finish and send a new unique event. Measure queue/dispatch/native
acceptance, persisted tool-output identity, and Main's subsequent continuation.
Do not interrupt Main's other jobs or turn an uncertain attempt into a fresh
UUID merely to try again.

## Durable module API

`app/worker_events.py` implements the store and payload contract independently
of HTTP, worker launch, native endpoint discovery and model execution. One
supervisor holds an OS-backed exclusive lifecycle lock on the database; a
second live supervisor cannot recover or dispatch its outstanding writes.
The database uses WAL and FULL synchronous commits. Only credential hashes
are persisted. There is no credential, event payload or endpoint logging.

```python
with WorkerEvents(private_database_path) as events:
    # Privileged supervisor verifies real executor/target evidence first.
    provisioned = events.register_worker(worker_uuid, main_uuid, name,
        registration_id=stable_registration_uuid, credential=prewritten_secret)
    receipt = events.enqueue(registration_uuid, credential, event_uuid, kind, text)
    claim = events.claim_event(event_uuid, actual_native_capabilities)
    if claim['claimed']:
        # Native transport must write exactly claim['request'] once.
        # Settle accepted only after validating the actual native receipt.
        events.settle(event_uuid, owner_epoch, 'accepted', {'turn_id': native_turn_id})
```

Both optional stable registration fields must be supplied together. Exact
reprovisioning returns the original binding; differing worker, target, name,
credential or revoked binding is rejected. Prewriting the private credential
plan before privileged registration makes a lost registration acknowledgment
recoverable without storing plaintext credentials in SQLite.

Worker-visible methods are `enqueue` and `receipt`; privileged methods are
`register_worker`, `revoke_worker`, `queued`, `claim_event`, `settle` and
`reconcile_accepted`. Never expose privileged methods on the worker endpoint.
`claim_event` returns `{claimed,event,request?}`. A terminal/attempted event
returns `claimed:false` and never a request to dispatch again.

Capabilities must explicitly contain boolean true for `alive`, `worker_events`
and `worker_tool_output`, exact integer `worker_events_protocol:1`, and a
nonempty native `epoch`. Missing/old/incompatible capability leaves an event
queued. The privileged adapter obtains these values from the actual original
owner; worker input cannot supply its own capabilities.

The Relay body contains `epoch,event_id,worker_thread_id,main_thread_id,
payload_hash,envelope`. The envelope contains exactly
`schema_version,event_id,registration_id,worker_thread_id,main_thread_id,kind,
text,created_at`. Canonical JSON uses sorted keys, compact separators, UTF-8
without ASCII escaping, and rejects NaN. `payload_hash` is its SHA256.
Kinds are `completed,blocked,failed,progress,question`; text is nonempty,
NUL-free valid Unicode limited to128KiB UTF-8, and the entire serialized
envelope is limited to128KiB+4096 bytes. The worker cannot supply source/target
fields in `enqueue`; they come from the immutable registration.

Public receipts have `state`, exact event/registration/worker/Main IDs, kind,
timestamps, payload hash, optional owner epoch, selected native IDs and a
bounded error code. They do not imply Main has read or acted on the event.
Only `native_rejected` is a definite native rejection. Delivery failures with
uncertain write status must settle `uncertain` using `delivery_unknown`.
No method transitions an attempted event back to queued.

Startup recovers submitted events to uncertain under the lifecycle lock.
`reconcile_accepted(event_id,native_item)` requires a genuine item fetched by
the privileged adapter from the exact Main history, with type
`functionCallOutput`, namespace `cockdex`, name `worker_event`, and output
matching the complete immutable envelope. It cannot establish non-delivery.

`tests/verify_worker_events.py` checks the store, registration recovery,
authentication, duplicate/conflicting UUIDs, Unicode/size limits, exact native
payload, capabilities, concurrent claims, restart recovery, no retry after
uncertainty, native-history reconciliation and revocation using temporary
databases and no live transport.

The actual CLI gateway is implemented in `app/worker_gateway.py` and
`scripts/cockdex-worker.py`, packaged as `CockdexWorker.exe`; the separate
worker-only Relay adapter is `app/worker_relay.py`. The existing human-message
Relay endpoint cannot satisfy this contract and is not used for worker events.
Public CLI kinds are deliberately `completed`, `blocked`, and `failed`; the
store's additional `progress`/`question` variants are not public CLI commands.

## Actual bundled-engine isolated runtime proof

`work/worker-tooloutput-engine-runtime.py` and its JSON report exercise the
reviewed bundled2770 executable directly with a temporary CODEX_HOME and a
loopback synthetic Responses SSE provider. There are zero real model calls,
no inherited credentials, no Desktop attachment, no active registry changes,
and no user configuration changes.

The run passed: an idle tool-output call started a native turn; another
tool-output call while a regular turn's local HTTP response was held returned
the same active turn ID and was consumed in a subsequent local provider
request. Native `thread/items/list` returned exactly both original JSON
envelopes as `functionCallOutput` items under `cockdex.worker_event`. A fresh
isolated app-server read both outputs after the fixture server was stopped,
proving persistence. All fixture processes and the temporary home were removed.

This isolated run establishes the engine's public protocol behavior only.
Subsequent live active/idle measurements and gateway-only restart preservation
are recorded separately in `work/worker-active-live-pilot.json`,
`work/worker-idle-live-pilot.json` and
`work/worker-gateway-packaged-restart-runtime.json`. Their observed behavior is
scoped to the reviewed bundled0.177.1 engine in Desktop26.1209.2770, not every
future version. No live uncertainty fault was injected into Main.
