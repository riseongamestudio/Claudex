# 0.1.25 validation checkpoint

025 is installed on this PC; public release is still024. Android remains023,
code24. The overall completion goal remains active. This checkpoint separates
measured behavior from pending activation and environment diagnosis.

## Native async question fidelity

Original question count, option order/duplicates, opaque IDs, empty labels and
answer whitespace survive the parser and UI. Old artificial8question/12option/
1500title/500option/16000answer caps were removed. The complete serialized UTF-8
Relay request still has an explicit256KiB budget checked before native dispatch.
Old helpers reject newly supported shapes with an accurate reload requirement.
The original identity, current-turn and already-answered checks remain.

34 boundary tests, UI regressions and independent source review passed. An audit
matched66 original historical question items and55 actual replies with exact
titles/IDs/reconstructed replies.11 cache-migration tests verify a one-time
streaming metadata replay to the exact checkpoint without rebuilding timeline
or offset index. Installed root cache caught up to354,995,248 bytes, advertised
the new schema marker and returned its actual session detail in75ms.

Frozen helper927ab314 passed extracted boundary tests and isolated bundled2770
engine/metadata/passthrough checks. It is staged side by side, not active. A new
long/multiple-option native question through Android still needs the new helper
to be activated during a coordinated Desktop reload. No current native command/
file/permission approval matrix is claimed under this turn's `never` policy.

## Completed-worker capture

The unchanged023 worker failed the real UI log at96KiB per event. The real IAP
log failed first on duplicate native web-search `item.id` members. Those files
were1,654,956 and1,880,614 bytes; this was not a1MiB whole-file ceiling.

The reviewed025 capture streams every byte with an8MiB per-event memory bound,
strict UTF-8/JSON, exact one top-level started identity and stable-file checks.
Only the observed narrow web-search duplicate-ID shape is opaque; neither ID
is chosen. Other duplicate fields and the original rollout/provenance gates
remain strict. Output aliases/parents are checked before publication; failure
rolls back newly published output.22 focused tests and independent source and
frozen-artifact review passed.

Side-by-side installed capture executable:
`Programs/Cockdex/worker-tools/0.1.25-capture/CockdexWorker.exe`, SHA256
`e9cff2452ffcfe3ddc9d90edfdaa4a4883fe432b9110b8e19317abc09df5b868`.
The original installed023 gateway executable/WAL were preserved. The actual
frozen025 CLI captured both original logs without changing them or rerunning
their jobs. Main then independently used its unchanged023 registration/send
path and observed/processed typed events:

- UI: `631b78f5-ea1c-41db-82e2-8e5d59a3da09`.
- IAP failure: `e436d3cf-8d9f-43b6-bf81-32dc22246ea2`.

This proves real active-turn recovery with the capture-only artifact. It is not
a new idle-wake or new gateway-server lifecycle certification. The public
[capture runbook](worker-capture-025.md) preserves the immutable receipt/retry
contract. No Desktop or gateway restart was needed for this repair.

## Build and installed application

98 Python suites and33 JavaScript suites passed. Rebuilt backend, discovery and
native WebView2 smokes passed. Authenticated Cockdex-only quit/reopen installed
main SHA256 `ea0927b6cb6ddb6f461fad12f9059c8cdaf8b5cecb7e522f1a2c5d4590d20d73`.
Original Relay/registry/pairing/worker023 files were hash-preserved and the
original root's native send capability remained available. Codex was not closed.
The temporary024 rollback copy was removed after installed health/readback.

## Android rendering investigation

The gray frame was reproduced with complete DOM and matching ADB/UiAutomation
pixels. Invalidate, layout, visual/visibility callbacks and a content-visibility
override did not consistently recover it. A separate minimal Activity/default
WebView loading static HTML also painted correctly and later lost its text and
colored block without any intervention. This reproduces the problem beyond
Cockdex CSS, backend and Activity implementation.

Provider159.0.8154.58/API36 and emulator37.2.13 software/GFXStream render paths
are recorded. No production renderer/layer workaround was added. The next
bounded measurement changes only owned emulator5558's graphics diagnostic,
preserving its provider, app data, pairing and every other device/server.
[Detailed evidence](android-startup-025.md) records the current causal limits.

Tray-menu feedback was separately measured in an isolated native harness:
WM_PAINT12.50ms and icon absent1.56ms, before controlled2s cleanup. This does not
measure a physical Explorer icon click or compositor presentation latency.

Remaining original-request/type and real changed-network/OEM boundaries in
[the full requirements audit](completion-audit-024.md) remain explicit; older
fixtures or earlier-release observations are not relabelled as new native proof.
