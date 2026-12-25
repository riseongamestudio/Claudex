# Claudex display projection candidate

This vendored local candidate is based on upstream bridge 1.2.2. Its candidate
identity is `1.2.3+cockdex.20261212`; this is not an upstream release claim.
It has not been installed or tested against a live conversation by the source
verification suite.

After an ordinary verified local Claude-to-Codex Desktop send succeeds, the
bridge can publish a display-only author record under
`~/.cockdex/bridge-provenance/v1/`. It observes the recipient rollout before the
send and requires a unique newly appended native incoming item, matching the
exact recipient, original message (native reader normalization only), and actual
carrier thread. The record includes IDs and SHA-256 digests, never message bodies
or credentials. The exact original bridge message digest preserves all whitespace.

This projection never changes the delivered message, native sender identity,
caller context, routing, permissions, authority, delivery receipt or retry rules.
It runs only for the existing local Desktop branch, not terminal, queue or SSH
routes, and never sends a second time. A failed/uncertain native send cannot
publish a projection. No ledger is consulted or exported by this module.

Missing or ambiguous rollout, duplicate JSON keys, conflicting native mirrors,
rotation/truncation, unsupported HTML entities, unsafe paths, cancellation or
observation expiration result in no author claim. Identical mirrors with one ID
count once. Python `html.unescape(...).strip()` parity is required: the small
entity decoder deliberately rejects references it cannot establish exactly.

Observation is limited to the configured Codex sessions/archive trees, 1024
directories, 16384 entries, a 64 KiB header and a 4 MiB appended tail. Its
cooperative budgets are 150 ms before and 300 ms after delivery; all steps check
the deadline and no detached promise survives return. Filesystem syscall latency
is not hard-cancellable, so these are work budgets, not a hard wall-clock promise.
An atomic immutable publication is initiated only while the deadline is live.
Projection errors are swallowed without changing successful transport results.
Within the same 300 ms post-send budget, sequential observations retry a missing
new item, incomplete appended tail or tail changing during read, with at most a
15 ms pause between attempts. Ambiguous matches, conflicting mirrors, rotation
and every other hard binding failure stop immediately. Native delivery is never
retried. A rollout flush arriving after the budget still produces no author claim.

The module and this document are in `COMMON_RUNTIME_FILES`, so native and
portable packaging includes them. This vendored runtime is already an extracted
native package; do not run upstream source-release synchronization expecting the
full upstream Git build/test tree. Claudex's focused source checks are in
`tests/verify_bridge_publisher.mjs` at the Claudex project root.

The account-local record is evidence for honest application display, not
cryptographic attestation against malicious software running as the same user.
Reader schema details live in Claudex `docs/bridge-provenance-contract.md`.
