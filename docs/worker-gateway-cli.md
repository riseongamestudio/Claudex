# CLI worker-event gateway

## Current compatibility gate (0.1.25)

The currently installed Desktop Relay has optional worker-host ingress OFF.
Do not run the dispatch examples below against that owner or interpret the
historical active/idle pilot as current provider compatibility. Inspect the
actual advertised capabilities first; a public worker executable does not
enable the owner. Existing WAL, registrations and uncertain receipts must stay
unchanged; do not replay, retarget or create replacement UUIDs to recover them.
Capture-only recovery remains separate and does not require native dispatch.

The commands and successful pilot below document the earlier compatible
configuration. Re-enabling dispatch requires a supported provider-compatible
route and fresh active/idle acceptance evidence, independently of capture.

For streaming capture of completed workers' original JSONL, including the
8 MiB event boundary and native web-search compatibility, use the
[capture025 recovery runbook](worker-capture-025.md).

For installed invocation, lifecycle and measured results, start with
[worker-runbook.md](worker-runbook.md). Active delivery, idle wake and the
packaged gateway's same-WAL restart have separate live evidence on2026-12-12;
the detailed commands and receipt contract below remain unchanged.

This is an opt-in Cockdex source gateway, not an automatically deployed callback
service. It does not start or restart Codex Desktop, create a Desktop chat, or
grant a standalone CLI worker a `codex_app` identity. The coordinator reports the
reviewed worker-enabled owner is now loaded; this alone does not prove actual
Main delivery or idle wake. See the current checkpoint and separate pilot gates
in [worker-pilot-2026-12-12.md](worker-pilot-2026-12-12.md). Release packaging must
not imply that the gateway is running or that the live pilot passed.

The prerequisite is a reviewed Desktop-owned Relay advertising all of:

```json
{"alive":true,"worker_events":true,"worker_events_protocol":1,"worker_tool_output":true,"epoch":"<owner>"}
```

The native transport is the public App Server `turn/start`, with `input:[]` and
a `toolOutput` named `cockdex.worker_event`. There are no model, approval,
sandbox, prompt, human-message, or recipient-context overrides. Generated
bundled2770 schemas include this protocol field. Actual delivery and idle wake
must be measured against the real owner before this capability is released.

## Supervisor setup

Windows packaging now builds the standalone console `CockdexWorker.exe` beside
`Cockdex.exe`, with `worker-package-manifest.json`. It contains the same CLI
parser/runtime and needs no external Python installation. It does not autostart
the gateway, install a service/task, activate Desktop, or grant a Desktop caller
identity. The measured installed Windows0.1.22 CLI hash is recorded in the
runbook; an installed artifact does not by itself establish a published release.

From an installed/extracted Windows directory, the executable replaces the
checkout Python+script prefix in every command below:

```powershell
.\CockdexWorker.exe --help
.\CockdexWorker.exe serve
# Separate supervisor terminal: supply the real captured worker evidence.
.\CockdexWorker.exe register --thread-started-file C:\Work\AppWorker\started.json `
  --worker-rollout-file C:\Users\NGDtuanh\.codex\sessions\<actual-rollout>.jsonl `
  --main-thread-id <existing-loaded-Main-UUID> --name AppWorker `
  --credentials C:\Work\AppWorker\credentials.json
.\CockdexWorker.exe prepare --kind completed --text-file C:\Work\AppWorker\result.txt `
  --event-file C:\Work\AppWorker\completed.event.json
.\CockdexWorker.exe send --credentials C:\Work\AppWorker\credentials.json `
  --event-file C:\Work\AppWorker\completed.event.json
.\CockdexWorker.exe receipt --credentials C:\Work\AppWorker\credentials.json `
  --event-file C:\Work\AppWorker\completed.event.json
```

The `serve` command stays in its own foreground supervisor terminal; the other
commands use a second terminal. `register` is a supervisor operation, and requires
actual `capture` output as described below. Do not copy placeholder UUIDs/paths.
For checkout development, commands use the Python3.11 build environment:

Start the gateway explicitly in a supervisor terminal:

```powershell
.build-env\Scripts\python.exe scripts\cockdex-worker.py serve
```

It uses the existing reviewed Cockdex Relay registry through `RelayAdapter`.
It never discovers arbitrary pipes or copies another chat's caller context.
Its private SQLite WAL, public loopback descriptor, and supervisor credential
are under `~/.cockdex/worker-events/`. The listener binds only `127.0.0.1` at an
ephemeral port. It has a single lifecycle lock, so a second gateway cannot
recover a still-running dispatcher's events as though it had crashed.

An authorized supervisor starts `codex exec --json` and captures its actual
`{"type":"thread.started","thread_id":"..."}` event into a small JSON file.
Use the matching actual rollout file under the configured Codex `sessions/`
or `archived_sessions/` directory. The installed CLI inspected during design
was0.160.0. A later genuine bundled0.177.1 exec, launched from Desktop, kept
`source:"exec"` but inherited `originator:"Codex Desktop"`. The validator checks
the exact session UUID and exact executor source, accepting only the two observed
launch labels `codex_exec` and `Codex Desktop`. A Desktop launch label does not
turn an exec worker into a Desktop chat or grant any caller identity. Other
origins/sources fail closed. Capture evidence and new private registration plans
preserve `executor_launch_metadata` with the actual label and available CLI
version; the source rollout is never rewritten to normalize it.
The JSON event must come from the supervisor's real launched process. Do not
write a fake event, use Main's UUID, or accept a worker-submitted arbitrary
identity. The CLI includes a supervisor `capture` command that extracts this
event from the actual saved JSONL, matches its exact local rollout header,
and writes the evidence files without handcrafting JSON. For a simple
after-completion report, from a private `C:\Work\AppWorker` directory:

```powershell
$workerPrompt = Get-Content -LiteralPath C:\Work\AppWorker\prompt.txt -Raw
$workerStdout = & codex exec --json --output-last-message C:\Work\AppWorker\result.txt $workerPrompt
$workerExit = $LASTEXITCODE
[IO.File]::WriteAllLines('C:\Work\AppWorker\exec.jsonl', [string[]]$workerStdout, [Text.UTF8Encoding]::new($false))
.build-env\Scripts\python.exe scripts\cockdex-worker.py capture `
  --exec-jsonl C:\Work\AppWorker\exec.jsonl `
  --thread-started-file C:\Work\AppWorker\started.json `
  --evidence-file C:\Work\AppWorker\evidence.json
$workerEvidence = Get-Content -LiteralPath C:\Work\AppWorker\evidence.json -Raw | ConvertFrom-Json
```

Keep `$workerExit` before any later command changes `$LASTEXITCODE`; choose
`completed`, `blocked`, or `failed` from the actual worker outcome. Do not send
the entire stdout log as a report: it may contain tool data. `capture` accepts
exactly one `thread.started`, checks the real executor rollout, and refuses
conflicting/ambiguous evidence. The pipeline pattern and parser are tested with
synthetic executor output. A genuine active-Main pilot subsequently passed with
exact observed worker identity, a native tool-output item and Main's explicit
observed/processed acknowledgment; see live evidence below. A separate later
idle-wake measurement also passed. The command example is not a claim that
every host/version or every failure-injection case passed a live pilot.

Enroll that worker into one exact existing, loaded, non-agent Desktop chat:

```powershell
.build-env\Scripts\python.exe scripts\cockdex-worker.py register `
  --thread-started-file C:\Work\worker-started.json `
  --worker-rollout-file C:\Users\NGDtuanh\.codex\sessions\<actual-rollout>.jsonl `
  --main-thread-id 01a2687c-d9ac-7ce0-bfd0-59f0cdeb7548 `
  --name AppWorker `
  --credentials C:\Work\AppWorker.credentials.json
```

For the capture example, pass `$workerEvidence.thread_started_file` and
`$workerEvidence.worker_rollout_file` to the corresponding registration options.
Then run `prepare` using the actual final result file and `send` below. This
small supervisor sequence is not a scheduler; it neither resumes Main nor
changes a worker's execution authority.

This is a privileged supervisor operation. It checks local executor evidence
and a read-only native target preflight before registration. The target is
approved here, not selected in event payloads. `--codex-home` and `--state-dir`
are explicit supervisor options before the command if a separate profile is
needed. The server's evidence root and supervisor's root must agree.

The command durably writes a private registration plan, including a stable
registration UUID and opaque secret, before its HTTP operation. Re-running
the same command with the same credential file returns the same registration.
Changing source, target, name, registration UUID, or credential is a conflict.
The SQLite database stores only a credential hash. Do not print, commit, or
send the credential/supervisor files as event content.

The trust boundary is the current OS user and privileged supervisor. These
checks are not cryptographic process attestation or isolation from malicious
software already running as that same user. Mode0600 is requested for private
files; Windows uses the user's inherited directory ACL. Place credential
files only in a private per-user directory.

## Worker invocation

The worker receives only its scoped credential file. It cannot register
workers, change the source or recipient, or approve new work. Prepare an event
file once, before any send, using the actual worker result:

```powershell
.build-env\Scripts\python.exe scripts\cockdex-worker.py prepare `
  --kind completed --text-file C:\Work\AppWorker.result.txt `
  --event-file C:\Work\AppWorker.completed.event.json

.build-env\Scripts\python.exe scripts\cockdex-worker.py send `
  --credentials C:\Work\AppWorker.credentials.json `
  --event-file C:\Work\AppWorker.completed.event.json
```

Kinds are `completed`, `blocked`, and `failed`. `prepare` persists a new UUID
and exact event content, flushes it before returning, and refuses to overwrite
an existing file. An optional `--event-id` accepts a caller's existing stable
UUID. `send` sends that exact file, and writes a durable receipt next to it as
`<event-file>.receipt.json`. Arguments and stdout never contain bearer secrets;
stdout receipts do not contain worker result text.

Query the same event, or retry that exact prepared file after a lost response:

```powershell
.build-env\Scripts\python.exe scripts\cockdex-worker.py receipt `
  --credentials C:\Work\AppWorker.credentials.json `
  --event-file C:\Work\AppWorker.completed.event.json
```

Do not generate a replacement UUID after a timeout. Same UUID plus changed
content or registration is rejected. The same unchanged UUID returns its
durable receipt, without resending an already attempted native event.

The privileged supervisor can revoke a registration:

```powershell
.build-env\Scripts\python.exe scripts\cockdex-worker.py revoke `
  --registration-id <exact-registration-UUID>
```

Revocation prevents new events and dispatch of queued events. It cannot recall
an event already written to the native owner.

Supervisor lifecycle commands in0.1.23:

```powershell
.\CockdexWorker.exe --state-dir C:\Work\PrivateGateway status
.\CockdexWorker.exe --state-dir C:\Work\PrivateGateway shutdown --wait-seconds 5
```

Both require the private supervisor descriptor. Status is identity/readiness
metadata only and does no native work. Shutdown binds protocol/PID/per-instance
owner ID, blocks new admissions, preserves queued WAL entries and waits for
in-flight native attempts before clean exit. Workers cannot invoke these APIs.
The output distinguishes `shutdown_accepted:true` from
`process_exit_verified:true`; exit code0 alone is admission, not proof of exit.
The client never signals processes or deletes descriptors. If exit is unverified,
wait/inspect before replacing the owner. Older0.1.22 descriptors explicitly report
lifecycle unsupported; stop that original foreground gateway with Ctrl+C instead.

## Receipts and recovery

The receipt's `state` is one of:

| State | Meaning |
|---|---|
| `queued` | Committed to WAL, no native attempt; waits for reviewed capability/transport. |
| `submitted` | Attempt committed before native write; another in-flight caller may observe this. |
| `accepted` | Native owner acknowledged the bound tool-output request, or exact authoritative history reconciled it. |
| `error` | Explicitly classified definite rejection; no automatic replacement event. |
| `uncertain` | Native attempt may have applied; never blindly replayed. |

The gateway drains only never-attempted queued events. Restart converts
`submitted` to `uncertain`, while preserving accepted and uncertain receipts.
Client-to-gateway response loss returns `gateway_response_uncertain`; retrying
the exact event first resolves the gateway's durable receipt. A native
acknowledgment lost after an actual write remains `uncertain`. An authorized
supervisor may reconcile it only against the exact immutable event envelope
read from that Main's authoritative native history:

```powershell
.build-env\Scripts\python.exe scripts\cockdex-worker.py reconcile `
  --event-file C:\Work\AppWorker.completed.event.json
```

`reconcile` uses the private supervisor descriptor, not a worker credential.
Its HTTP body contains only the event UUID. The gateway resolves the exact
stored worker, Main, hash, and envelope, then reads bounded authoritative
native history from the current verified owner. It first reads metadata with
`includeTurns:false`, then at most four `thread/items/list` pages of100 items
under a six-second read budget; it never requests the entire conversation.
A matching standalone
`cockdex.worker_event` output changes `uncertain` to `accepted`. An absent,
partial, wrong, oversized, or failed read leaves the receipt uncertain. It
never claims an event, sends input, starts a turn, or re-dispatches. Submitted
events still in flight are left unchanged to avoid racing their dispatcher.
No absent partial-history page licenses a resend.

`accepted` is handoff, not proof that Main finished processing, ran a tool, or
woke after being idle. Worker output remains collaborator context. Existing
human authorization and mandatory approval gates still apply. An active turn
and a completed/idle Main require separate real measurements before those
behaviors can be reported as verified.

## Narrow verification evidence

`tests/verify_worker_gateway.py` uses the actual HTTP server, CLI functions, and
SQLite WAL with a synthetic native transport. It covers verified registration,
stable registration retry, worker/admin credential separation, immutable
source/target binding, concurrent duplicate UUIDs, credential failures,
cross-site rejection, lost native acknowledgment, wrong receipt identity,
old-helper guards, restart recovery, and CLI prepare/send/receipt persistence.
An integration case also uses the actual authenticated Relay HTTP/adapter and
native correlation code with synthetic JSON-RPC replies, including definite
native rejection. It verifies that the two actual adapter contracts agree.
Admin-only reconciliation tests cover wrong binding/output, absent evidence,
read failure, prepared-file CLI recovery, and the actual native item wrapper
returned through Relay HTTP. They assert that recovery adds only read calls.

These isolated suites prove the local gateway boundary and failure handling;
they do not themselves prove Main behavior or Desktop notification rendering.
No user chat, active job, app configuration, or running Relay was changed by
those isolated tests. The separate live measurement below has a narrower scope.

## Actual active-Main pilot

`work/worker-active-live-pilot.json` records genuine worker
`01a26a83-6d2a-7b63-824d-54f38ad70053`, Main
`01a2687c-d9ac-7ce0-bfd0-59f0cdeb7548`, event
`3560c3c4-b444-4800-a3fa-8cff41bcd73f`. Main explicitly acknowledged observation
and processing. Sending the same immutable event UUID again returned the same
accepted receipt; exact typed native history contained one matching output.
No uncertain native replay was performed. This establishes active handoff and
Main processing for this event. It is independent of the later idle-wake case,
and no claim of every host/version or Desktop notification behavior follows.

The separate `work/worker-idle-live-pilot.json` records event
`e53babb1-1870-40ba-b09c-b82ecb4023c4`: actual Main final14:49:01.455Z, idle
preflight14:49:25.366Z, new native task14:49:25.819Z and one matching output
14:49:25.838Z. No bridge nudge, timer or intervening user input was recorded.
Main explicitly acknowledged processing at14:51:29.807Z; that acknowledgment
arrived after the initial60-second observation, not within it. The native wake
and later observed processing together passed the idle case.

`work/worker-gateway-packaged-restart-runtime.json` records the installed CLI's
gateway-only restart with the same WAL at14:59:27.949Z. Both accepted receipts
remained identical and each event still had one native output. Desktop was not
restarted; no live native-uncertainty fault was injected. See the runbook for
graceful restart, revoke and retention instructions.

The standalone frozen packaging smoke uses only local fixture `capture` and
`prepare` commands plus `--help`. It tests `completed`, `blocked`, and `failed`,
durable files and idempotent capture without starting a model, gateway or native
event. It does not replace the live protocol pilot.

## Installed CLI capture measurement

The original packaged source client retains the earlier validator. For the
Desktop-inherited launch-label fix, use the current checkout CLI and gateway
together. Restart only the supervisor gateway gracefully with its unchanged
private SQLite/WAL directory to load source changes; no Desktop restart is
required. A new CLI against an old gateway rejects a registration receipt that
lacks matching observed launch metadata, rather than bypassing validation.

The actual installed `codex-cli0.160.0` was executed with an isolated writable
Codex home and a synthetic Responses provider bound to loopback. It emitted a
real `thread.started`, saved a real rollout with `source=exec` and
`originator=codex_exec`, and wrote its expected deterministic final answer.
`capture` matched that exact UUID/header and repeated idempotently with the
same durable evidence paths. No tool ran, no real model service was contacted,
no Desktop target was registered and no message was delivered to Main.
Evidence: `work/worker-cli-capture-runtime.py` and `.json` (PASS).
That isolated run closes the CLI parser/installed-executor check; the later
named live evidence independently establishes active delivery and idle wake.
The previously staged source ZIP is immutable and remains a historical
candidate; its earlier verification section describes its creation.
