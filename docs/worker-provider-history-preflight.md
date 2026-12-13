# Worker provider-history preflight candidate

This is a preventative source candidate, not a complete worker-delivery feature or an installed fix. It does not change Cockpit, native histories, identities, namespaces, message roles, model settings, or `worker_events.py` state transitions.

Before claiming a queued event, the gateway reads its immutable registered Main from its private event WAL and asks the Desktop owner for fresh metadata about that exact native thread. It never selects the provider from a global default or worker-submitted input.

The source owner reads `modelProvider` from the target's native `thread/read`. Its optional in-process reader must bind route evidence to the exact target, current owner epoch and provider. The HTTP caller cannot supply this reader. Only validated fields leave the owner. The packaged owner has no authenticated route reader available, so production worker ingress stays disabled.

## Required owner metadata contract

The target response must retain its existing fields and add:

```json
{
  "epoch": "<current native owner epoch>",
  "ready": true,
  "main_thread_id": "<exact existing native Main>",
  "model_provider_id": "<actual thread/read modelProvider>",
  "provider_history": {
    "protocol": 1,
    "provider_id": "<same actual per-thread provider>",
    "route_kind": "cockpit_codex_local_access",
    "evidence": "authenticated_provider_connection"
  }
}
```

The owner must resolve the actual thread's effective provider route and authenticate its read-only provider connection/capability response. A provider ID string alone, a guessed port, the globally selected provider, or a version number alone does not establish this classification. Stock Cockpit's read-only `/v1/cockpit/connection` identifies the product and ordinary capabilities; it currently does not negotiate standalone worker-result/account-rebuild compatibility.

A positively identified non-Cockpit provider uses `route_kind:"other"` with `evidence:"native_thread_effective_provider"`. Unknown routes remain unknown. This contract is owner-to-gateway metadata; HTTP worker events cannot supply it.

A future legitimately compatible Cockpit provider must explicitly advertise the following reviewed capability, relayed with `evidence:"authenticated_provider_capability"`:

```json
{"capabilities":{"protocol":1,"account_rebuild":true,
                 "standalone_host_results":["cockdex.worker_event"]}}
```

No currently deployed stock capability is asserted to provide this declaration. A local patch or a renamed output is not an implicit compatibility grant.

## Receipts and durability

Known Cockpit routes without the explicit capability remain `queued` with `reason:"provider_history_incompatible"`, `no_dispatch:true`. No native event is sent and no `submitted`, `error` or `uncertain` transition occurs.

Missing, stale, cross-thread, cross-provider or otherwise unverified owner metadata produces the separate `provider_history_preflight_unavailable` queued reason. This broader technical gate is deliberately visible and requires root review before activation; it does not label unknown providers as Cockpit or as incompatible. This is also the outcome when no trusted reader is configured.

Reasons are additional metadata in `worker_provider_holds_v1` inside the existing private event WAL. Immutable payloads, hashes, registrations and all existing event states remain unchanged. Authenticated GET receipts include the reason across gateway restarts. Retry the same event UUID and unchanged payload after a legitimate compatible provider upgrade or restored metadata; the gateway rechecks before claiming. Accepted/uncertain/error events are not replayed by this guard.

The owner repeats the check immediately before `turn/start`. Loss of proof after a gateway claim results in a definite rejection when the response arrives. This is a terminal error, not a queued retry. A lost response remains uncertain. The two checks reduce the race window but cannot lock a native route across dispatch.

## Verification

`python tests/verify_worker_provider_compat.py` exercises synthetic per-thread provider evidence and actual isolated HTTP/WAL behavior: Cockpit unknown/incompatible queues without a native frame or owner claim; different providers are distinguished; malformed/misbound evidence cannot release events; reason/UUID/hash survive reopen; a compatible upgrade releases that exact event once; accepted events stay deduplicated. `verify_worker_events.py` and `verify_worker_executor_launch_metadata.py` also pass.

The gateway, relay, lifecycle and native-context fixtures use synthetic route evidence. The authenticated HTTP integration test submits one immutable event first without evidence, then with an incompatible route, then twice with a compatible route. It verifies zero native sends while held and exactly one persisted output overall. These tests do not certify the installed provider.
