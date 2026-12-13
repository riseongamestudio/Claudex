# Desktop Relay owner lifetime

Current lifecycle source `01432c34...` is active in frozen helper `9011a94d...`
after the coordinated automatic Desktop reload on13December06:18+07. Actual
owner/features and one native Android Send/answer are verified. Source-only
and older-candidate findings below retain their original narrower scope.

## Why a restart could leave Cockdex connected to an old engine

The old relay could retain its engine after its launching Desktop exited.
`active.json` intentionally refuses replacement while its recorded owner is
alive or cannot be verified dead. A later launch therefore preserved its native
Desktop engine in passthrough, but could not expose Cockdex operations. The
previous singleton runtime status also could not be replaced by a different
live instance. A running helper PID did not establish Cockdex readiness.

## Lifetime contract

The frozen helper reads the Windows process ancestry snapshot. It opens retained
query/synchronize handles and reads process creation times and executable paths.
Only a `ChatGPT.exe` whose path matches its OS-assigned `OpenAI.Codex` package is
eligible. It selects the outermost matching host, beyond PyInstaller bootloader
and packaged utility-process ancestors. An ancestor newer than its child means
the snapshot cannot establish identity; monitoring is disabled. Inaccessible or
unknown metadata also disables monitoring without blocking the original launch.

The retained Desktop handle binds the exact process creation, so a later process
reusing the numeric PID cannot become the owner. Once the handle confirms exit,
the monitor closes stdin on the same engine created by this relay. It waits five
seconds, then terminates only that owned `Popen` process if still running. It never
signals the Desktop, its bootloader, another relay or another engine by PID.
Unknown wait results preserve the running child. Own engine termination is
determined from its retained `Popen` handle, not stdout EOF: descendants can
inherit and retain that pipe after the engine has exited. The stdout pump is a
daemon; transport invalidation and exact-epoch retirement precede a bounded
one-second output drain. Final output arriving in that drain is preserved;
an indefinitely blocked inherited reader is never joined or closed unsafely.
Source fixtures explicitly inject an isolated owner/probe; source
execution does not discover a real Desktop owner.

Shutdown stops HTTP and releases `active.json` only if its current schema, relay
PID, engine PID and epoch still match this instance under the registry claim lock.
A delayed exit cannot unlink a later owner's registration. A valid owner tuple
may be replaced under the existing claim mutex only when the OS proves its
wrapper or native engine dead. Live/unknown owners, malformed tuples and PIDs
outside the valid range remain protected. This feature does not hot-attach a
passthrough engine; a previous collision still requires a new reviewed launch.

## Diagnostics

Each frozen launch writes credential-free `instance-<relay-pid>.json` beside its
registry: version, relay PID, engine PID, epoch, state and timestamp only.
`registration_conflict` identifies refusal of a live/unverified canonical owner.
No URL, token, message payload, command arguments or environment enters that file.
The canonical `runtime-status.json` remains owner-bound. Diagnostics are not
evidence of a live capability; clients must query the owner-bound status endpoint.
No backend routing or live/unverifiable-owner takeover was introduced.

## Closed input is unavailable, not invalid JSON

Actual Desktop input EOF immediately marks this Relay unavailable and wakes its
pending internal calls with an uncertain transport outcome. A surviving old
engine therefore no longer advertises `alive: true`. A closed Python stdio file
can raise `ValueError`; the write path normalizes that into a transport failure.
Before native write, unavailable calls return 503. After a write was attempted,
missing confirmation remains 504/uncertain and never becomes a native rejection.
The message/question/worker operation tombstone remains after user-input dispatch
was attempted; metadata-only preflight failure may release its slot.

HTTP JSON/length parsing failure remains 400. An unexpected transport or value
failure after entering the operation handler returns 504/uncertain, without
inventing `no_dispatch`, `delivery_rejected` or `native_rejected` flags. It is not
presented as malformed JSON and does not authorize an automatic duplicate send.
`tests/verify_relay_closed_transport.py` verifies these boundaries, including
actual fixture stdin EOF while the same isolated Python child remains alive.

## Verification and limits

`tests/verify_relay_owner_lifetime.py` exercises outermost-host selection, frozen
and utility ancestry, creation ordering/PID reuse rejection, metadata failures,
alive/unknown fail-safe behavior, confirmed exit, bounded own-child termination,
owner-bound registry release, sanitized diagnostics, and an isolated real Python
child receiving EOF while original fixture stdin remains blocked.

Existing runtime-status, Desktop Relay and worker gateway/event/relay regression
suites also pass. The final source adds
`tests/verify_relay_engine_exit_lifetime.py`: real inherited-stdout holder,
engine-handle lifetime, final output preservation, exact registry cleanup,
concurrent claims and conservative malformed-owner refusal.

The actual reload is recorded in
`work/private/codex-reload-lifecycle-025-report.json`: one registered-AUMID
activation, two-sample new Desktop identity verification. Live helper/image/hash,
native engine and canonical epoch are recorded in
`work/lifecycle-helper-025/live-owner-verified.json`. Physical Android one-tap
Send and original async answer resolution are recorded in
`outputs/android-root-current-qa/actual-test.json`; temporary echo reconciled,
one native message, unchanged pairing. This does not prove every later Codex
version or every shutdown topology; keep the native real-engine smoke and
lifetime regression gates for future packaged updates. The emulator's separate
gray raster defect remains open despite successful transport/input.
