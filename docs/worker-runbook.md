# Worker gateway runbook

## Current compatibility gate (0.1.25)

Optional worker-host ingress is OFF on the currently installed Desktop owner.
The historical active/idle results below do not certify the current provider's
replay compatibility. Do not start or retry native dispatch from these examples
unless the actual owner advertises every required capability and the supported
route has passed a new compatibility review. Preserve existing WAL, registrations
and uncertain receipts without replay or retargeting. Capture-only commands
are a separate operation and do not enable ingress or wake a Desktop chat.

For complete saved-JSONL capture recovery, see
[worker-capture-025.md](worker-capture-025.md). The side-by-side capture025 CLI
can recover existing completed workers without replacing the023 gateway,
rerunning their jobs, or restarting Desktop; verify its exact manifest/hash.

Current installed Windows0.1.23 worker executable SHA-256 is
`1bec00fe6e007fc5b8b16403f261e56ec39fd54c6320f97a3fd0b7fc22f80949`.
Two actual frozen hidden-process runs passed authenticated status, graceful
shutdown, verified process exit and descriptor cleanup with the same WAL.
See `work/gateway-frozen-lifecycle-023.json`. Release0.1.23 also includes the
supervisor lifecycle commands described below;0.1.22 remains Ctrl+C-only.

The separate active/idle event pilot was validated on 2026-12-12 against the existing Desktop Main
`01a2687c-d9ac-7ce0-bfd0-59f0cdeb7548`. The installed Windows0.1.22 package contains
`CockdexWorker.exe`; its measured SHA-256 is
`42ed33eddc477ee0d263192be2ea8a97f8f2f9d84da67e7c0ce53703e324cbdb`.
This is the installed artifact checkpoint, not a promise that a later build has
the same bytes. Check its accompanying `worker-package-manifest.json` before use.

The CLI needs no separate Python installation. Gateway startup is explicit;
it does not install a service/task, start with Windows, launch a worker, restart
Desktop, or grant a worker a Desktop caller identity. A reviewed Desktop-owned
Relay must already advertise `alive:true`, `worker_events:true`, integer
`worker_events_protocol:1`, and `worker_tool_output:true`.

## Start and register

Use a private per-user directory. Run one foreground gateway; keep the exact
same state directory on later starts. The directory contains SQLite WAL, the
exclusive owner lock, a public loopback descriptor and a private supervisor
descriptor. Credentials must not be posted to a chat or committed to a repo.

```powershell
$workerCLI = Join-Path $env:LOCALAPPDATA 'Programs\Cockdex\CockdexWorker.exe'
$gatewayState = Join-Path $env:USERPROFILE '.cockdex\worker-events'
$evidenceHome = Join-Path $env:USERPROFILE '.codex'
& $workerCLI --state-dir $gatewayState --codex-home $evidenceHome serve
```

In a second supervisor terminal, launch the authorized actual task with
`codex exec --json --output-last-message <result.txt> <prompt>`, save its exact
stdout JSONL and save `$LASTEXITCODE` before another command changes it. Then:

```powershell
& $workerCLI --codex-home $evidenceHome capture --exec-jsonl C:\Work\AppWorker\exec.jsonl `
  --thread-started-file C:\Work\AppWorker\started.json --evidence-file C:\Work\AppWorker\evidence.json
$workerEvidence = Get-Content -LiteralPath C:\Work\AppWorker\evidence.json -Raw | ConvertFrom-Json
& $workerCLI --state-dir $gatewayState --codex-home $evidenceHome register `
  --thread-started-file $workerEvidence.thread_started_file --worker-rollout-file $workerEvidence.worker_rollout_file `
  --main-thread-id 01a2687c-d9ac-7ce0-bfd0-59f0cdeb7548 --name AppWorker `
  --credentials C:\Work\AppWorker\credentials.json
```

Stop on a nonzero exit code. `capture` requires exactly one real `thread.started`
and matching local rollout UUID inside the configured sessions/archive roots.
The role must be exactly `source=exec`; accepted observed launch labels are
`codex_exec` and inherited `Codex Desktop`. The actual launch label/version is
preserved as metadata, not converted into a Desktop or human identity. Native
Desktop main/subagent sources cannot register as exec workers. Registration is
supervisor-only, binds one worker to one loaded original Main, and does not
resume/create Main. The worker receives only its scoped credential file.

## Prepare, send and recover

Choose `completed`, `blocked`, or `failed` from the actual task result and exit
status. Send a concise result, not the complete stdout/tool log.

```powershell
& $workerCLI prepare --kind completed --text-file C:\Work\AppWorker\result.txt `
  --event-file C:\Work\AppWorker\completed.event.json
& $workerCLI send --credentials C:\Work\AppWorker\credentials.json `
  --event-file C:\Work\AppWorker\completed.event.json
& $workerCLI receipt --credentials C:\Work\AppWorker\credentials.json `
  --event-file C:\Work\AppWorker\completed.event.json
```

`prepare` creates and flushes an immutable event UUID/file; it refuses overwrite.
Keep that file and registration after any timeout. Repeating the exact UUID and
content retrieves the same durable receipt. Changed content or registration
under the same UUID is rejected. The event cannot choose another worker/Main.

| State | Required handling |
|---|---|
| `queued` | Durable, never attempted. Gateway may drain it when capability returns. |
| `submitted` | Attempt recorded before native write; do not generate another event. |
| `accepted` | Verified native handoff. Main processing needs separate evidence. |
| `error` | Definite classified rejection; inspect the error, no automatic replacement. |
| `uncertain` | May already have applied. Never replay native input. |

Restart the gateway by Ctrl+C in its foreground terminal, wait for it to exit,
then run the same `serve` command with the unchanged state directory. No Desktop
restart is needed. A second live gateway is rejected by the lifecycle lock.
Accepted/uncertain receipts persist; interrupted `submitted` becomes `uncertain`.
Supervisor-only `reconcile --event-file <same-file>` reads bounded exact Main
history, never sends or resumes. Missing partial history does not license replay.

## Stop and revoke

Starting with the0.1.23 lifecycle CLI, supervisor-authenticated status and shutdown
are available without process signalling:

```powershell
& $workerCLI --state-dir $gatewayState status
& $workerCLI --state-dir $gatewayState shutdown --wait-seconds 5
```

`status` reports only the gateway's protocol, PID, per-instance owner ID,
listening/draining state, admission flag and in-flight dispatch count. It does
not contact the native owner or expose tokens/results. `shutdown` first verifies
that identity, submits the exact owner binding, stops accepting new events, and
waits for previously claimed dispatches to settle before clean listener exit.
Queued events remain queued in the same WAL, never discarded or forced to send.

`shutdown_accepted:true` means the request was accepted. **Only
`process_exit_verified:true` confirms the observed owner PID has exited.** Exit
code0 alone does not prove exit: a long dispatch may exceed the bounded wait and
return `shutdown_accepted_exit_unverified`. Do not replace the owner, delete its
descriptors or claim shutdown completed in that case. No process is signalled;
unknown/access-denied/reused PIDs remain unverified. The CLI does not delete stale
descriptors. The server removes only its own exact descriptors on clean exit.

The running0.1.22 gateway predates lifecycle owner IDs and cannot be upgraded in
place by a new client command; its own foreground Ctrl+C path remains supported.
Use the same private directory when later starting the reviewed0.1.23 gateway.

Before revocation, save the final `receipt` for each event. Then:

```powershell
& $workerCLI --state-dir $gatewayState revoke --registration-id <actual-registration-UUID>
```

Revoke blocks future events, queued dispatch and worker receipt access for that
credential; it cannot recall an already dispatched output. Stop the foreground
gateway with authenticated shutdown (or foreground Ctrl+C on older versions).
Its own descriptors are removed on clean exit. Keep SQLite,
WAL/receipts and the same directory for recovery; do not delete/reset the store,
restore a stale Relay registry, or stop unrelated helpers/jobs as cleanup.

## Measured results and limits

All times below are UTC on 2026-12-12; add seven hours for Asia/Saigon.

| Measurement | Evidence |
|---|---|
| Active Main | Event `3560c3c4-b444-4800-a3fa-8cff41bcd73f`; native output13:58:50.490. Main explicitly observed/processed it. Same UUID retry left one exact native output. |
| Idle wake | Main final14:49:01.455, task complete14:49:01.662; exact idle preflight14:49:25.366. New task started14:49:25.819 and event `e53babb1-1870-40ba-b09c-b82ecb4023c4` output14:49:25.838. Main acknowledged processing; first subsequent tool14:50:27.412. |
| Gateway-only restart | Installed packaged CLI restarted with the same WAL, audited14:59:27.949. Both receipts remained identical accepted receipts and each event still had one native output. Desktop was not restarted. |

The idle observation used one native send, zero bridge nudges/timers and no
intervening user input. Native wake was measured immediately; processing
acknowledgment arrived14:51:29.807, after the initial60-second observation window.
Do not describe that acknowledgment as arriving within60seconds.

Evidence: `work/worker-active-live-pilot.json`, `work/worker-idle-live-pilot.json`,
and `work/worker-gateway-packaged-restart-runtime.json`. These results apply to
the reviewed bundled0.177.1 engine in Desktop26.1209.2770 and worker protocol1.
They do not prove every future Codex version, notification renderer or host.
`blocked`/`failed`, native-loss uncertainty, crash recovery and conflicting UUIDs
have isolated-suite coverage; no live uncertainty fault was injected into Main.
The installed manifest's earlier `idle_wake:NOT_RUN` field is a packaging-time
snapshot; the later named runtime evidence above records the completed pilot.
