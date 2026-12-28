# Claudex worker host

Headless Codex workers use a shared, already-running **Codex app-server daemon**.
This tool never starts/restarts that daemon. A worker requiring a Windows memory
limit instead owns a private stdio app-server; see the guard section below.
No WebView, third-party Python
packages, app source checkout or Codex database changes are required. Package
`worker_host.py`, `transport.py`, `owner_handoff.py`, `worker_guard.py`,
`private_server.py`, `worker_rpc.py` and lifecycle modules together; Python 3.10+ and a native Codex CLI
with `app-server proxy` are required. Transport is adapted from Claudex's
`app/external_cli.py`, including its RFC6455 proxy implementation.

## Windows commands

The owner starts the daemon separately using the selected Codex installation and
CODEX_HOME: `codex app-server daemon start`. Do not switch CODEX_HOME between
host/daemon clients. Use a private state directory belonging to the current user;
it contains an IPC authentication key and event/tool logs, and must not be shared.

```powershell
$hostScript = 'C:/path/to/worker-host/worker_host.py'
$state = "$env:LOCALAPPDATA/Claudex/workers/sample"
$codex = "$env:LOCALAPPDATA/Programs/OpenAI/Codex/bin/codex.exe"
python $hostScript launch --state $state --codex $codex --cwd D:/project --name 'Kiểm giao tiếp' --model gpt-6.1-sol --effort high
python $hostScript status --state $state
$operation = [guid]::NewGuid().ToString()
python $hostScript send --state $state --operation-id $operation --text-file D:/task.md
python $hostScript status --state $state
python $hostScript stop --state $state
```

`launch` uses a direct argv subprocess, no shell. Windows uses detached process,
new process group and job breakaway flags; if the caller's job forbids breakaway,
launch fails rather than pretending lifetime independence. macOS/Linux uses a
new session. A returned PID is **creation only**; verify IPC `status` or
`startup-error.json` for readiness. `run` is the foreground equivalent for a
service manager. State locks prevent two hosts using the same state on Windows
and Unix. IPC is authenticated AF_PIPE on Windows and a private AF_UNIX socket
on macOS/Linux. Unix state directory mode is 0700, key/socket mode 0600.

Node may import `launchWorker` from `launch.mjs` and supply python, script and
the run option argv array. It uses `spawn(..., {detached:true, windowsHide:true,
stdio:'ignore', shell:false})`, then unref. Register the child's error handler and
check status. On Windows, a surrounding non-breakaway job still constrains a
Node-launched process; use the Python launch command or an independent service
when that host actually applies such a job. No command string is constructed.

The host retains its proxy subscription after a completed turn, so another send
can wake the same thread while idle. It does not exit after a final answer. Stop
closes only its proxy, never the shared daemon or tool processes. Stop while
active is not a cancellation command: work can continue in the daemon. Reach an
idle boundary before stopping if ownership will be transferred.

## Existing worker / ownership handoff

Existing external threads use the framework's two-phase runner handoff, not a
bare `--claim-unowned`. Nothing is added to individual worker prompts. Integrate
the release call **once in the old runner**, at a natural terminal-turn boundary,
while its standalone app-server child is still alive. The CLI verifies OS ancestry:
the app-server must belong to this runner; a model tool below any app-server cannot
release it. It records the exact PID/creation token of both server and runner.
The old runner then closes its server normally, saves its report and exits without
retrying/resuming that UUID. An outside supervisor adopts after both have exited.

Use `scripts/worker-handoff.mjs` from the installed bridge root (the source checkout
works too). Preserve the same `CODEX_HOME` and bridge state-directory settings in
both processes. Persist one operation UUID before release and reuse it for adopt.
Example runner integration, after a terminal completion notification and before
its `finally: server.close()`; `thread_id`, `server_pid`, model and effort come
from the runner's existing state, never from text a model supplied:

```python
import json, subprocess, uuid
from pathlib import Path
handoff = Path.home() / 'plugins/bridge-claude-codex/scripts/worker-handoff.mjs'
operation_file = runner_state / 'handoff-operation.txt'
if not operation_file.exists():
    operation_file.write_text(str(uuid.uuid4()), encoding='utf-8')
operation = operation_file.read_text('utf-8').strip()
answer = subprocess.run(['node', str(handoff), 'release', '--thread-id', thread_id,
    '--operation-id', operation, '--owner-pid', str(server_pid), '--cwd', str(workdir),
    '--name', worker_name, '--model', current_model, '--effort', current_effort],
    capture_output=True, text=True, timeout=55, creationflags=0x08000000)
if answer.returncode or json.loads(answer.stdout).get('status') != 'release-recorded':
    raise RuntimeError('Runner handoff was refused; preserve its diagnostic and old owner')
# Mark this UUID transferred so no retry loop or keeper starts the old runner.
# Now close the private app-server, save the normal result, and exit this runner.
```

The supervisor later runs exactly one adoption with those saved IDs:

```powershell
$handoff = Join-Path $HOME 'plugins/bridge-claude-codex/scripts/worker-handoff.mjs'
node $handoff adopt --thread-id $threadId --operation-id $savedOperationId
```

Adopt refuses while the exact server **or runner** remains alive, on unverifiable
OS identities, on another CODEX_HOME, and without that runner's release ticket.
Windows and Linux process proof are implemented; unsupported platforms refuse.
Only then may a daemon notLoaded read and the native writer lock permit resume.
It never creates a replacement thread or sends any task. The resume response must
confirm the same model/effort recorded by the runner; a mismatch stops without
silently changing them. This path preserves an existing Lead's model, including
models other than the new-worker default. The managed registration is a handoff
record, never a fabricated delivery receipt. Subsequent messages and system events
use ordinary `send_to_codex` / `worker-event.mjs` with verified framework sources.

Duplicate adopt of a completed operation only returns the saved result. A single
per-UUID claim prevents competing operations. An interrupted launch is inspect-only:
keep its original IDs/state; do not retry under another ID, delete its claim, stop
the daemon or force a writer lock. Consent tickets remain in
`<bridge-state>/worker-handoffs/<thread-id>/<operation-id>.json`; managed host state
is under `<bridge-state>/worker-starts/`. No user keys or message bodies are stored
in these tickets. Nothing is migrated automatically, including pending project
inbox letters; reconcile those separately before activating the new keeper path.

Saved host state reuses the same thread ID and requires `--claim-unowned` after a
restart. An explicit UUID different from saved state is refused. A direct external
UUID now also requires `--handoff-file` from the framework path above. A daemon
thread/read reporting active/idle/systemError is refused. Initial new-thread
creation needs no claim. **notLoaded alone is never ownership consent.**

The daemon may reply `thread not loaded: <exact UUID>` instead of returning a
notLoaded status; only that structured -32600 reply qualifies for the same
explicit handoff path. A newly created thread disconnected before its first turn
may have no durable rollout, so resume can fail with no-rollout. The host reports
that error and does not create a replacement without the caller's decision.

## Worker environment and memory guards

Both launchers and both connection transports remove environment-variable names
containing `KEY`, `TOKEN`, `PASSW`, `CREDENTIAL` or `SECRET`, case-insensitively,
before spawning a child. Direct Python `run` also clears those entries locally.
The parent process environment and shared daemon are never modified.
Native `thread/start.config` / `thread/resume.config` apply
`shell_environment_policy` to the worker's own shell tools, with a final
include-only list, explicit exclusions and no login shell. A private server's
thread configuration contains only safe variable names, not copied values.
This removes inherited environment credentials; it does not claim to hide files,
OS credential stores, explicit credentials in MCP configuration or secrets
deliberately supplied in task text from same-user programs.

Use `--process-memory-bytes 25769803776` (24 GiB) on Windows when tool descendants
need the old runner's per-process memory protection. This route launches only
the framework-owned `codex app-server` with stdio, assigns it to a private Windows
Job Object **before initialize**, and then permits thread creation/resume. The
same per-process committed-memory limit is inherited by ordinary descendant
processes. It is not a combined tree budget, an RSS limit, or a limit on remote
SSH programs or external services. No cap is attached to the proxy/shared daemon.
The private connection must attest successful Job assignment before Host sends
initialize. Unsupported platforms or assignment failures refuse this route.
Without the flag, the shared-daemon route reports memory as not enforced.
A private host's saved state refuses a restart without its memory-limit flag;
it never silently falls back to a shared daemon. Adoption metadata remains intact.

```powershell
python -B $hostScript launch --state $state --codex $codex --cwd D:/project --name 'Worker có giới hạn' --model gpt-6.1-sol --effort high --process-memory-bytes 25769803776
```

For framework routing to a private owner, invoke
`python -B worker_host.py rpc --state <state>` and pass one UTF-8 JSON object on
stdin: `{"method":"thread/read","params":{"threadId":"<owned-uuid>","includeTurns":true}}`.
It returns `{result}` or `{error:{code,message,data}}`; no input text is printed
or logged. The authenticated IPC accepts only that owner's `thread/read`,
`turn/start`, and `thread/queue/add`. Sends require a stable client message UUID;
model/effort must match the owner and configuration/approval overrides are refused.
The caller remains responsible for its operation ledger and must never blindly
repeat an uncertain mutation. A native Compact/Review NotSubmitted refusal is
preserved for the framework's exact queue fallback; this adapter never retries.
Limits are 900000 bytes for stdin/request/response, within the 1 MiB IPC bound.
Read responses include only thread id/status, turn id/status, user text messages,
and final assistant answers. Tool data, reasoning and commentary are discarded
before IPC. The router must still verify the native message ID against its
recorded source; the adapter does not invent sender provenance.

Offline validation additionally includes `test_worker_guard.py`,
`test_worker_rpc.py`, `test_private_server.py` and `node --test test_launch.mjs`.
The Windows Job test starts only synthetic Python processes, proving that a
256 MiB cap blocks 512 MiB allocations in both the server fixture and its child.
No real Codex/model job is run by these tests. Native tool process ancestry,
including any brokered sandbox execution, still needs its own disposable runtime
check before claiming every real tool path is protected.

## Sending / approvals / failure handling

Every send requires a UUID operation ID, persisted **before** its first mutation.
Reusing that ID with the same text returns the saved receipt without another
RPC, including after host restart. A different body under that ID is refused.
Receipts are `accepted` (turn_id or queue_id) or `unknown` (inspect before further
action). A timeout/disconnect/malformed receipt is never automatically resent or
rerouted. The host does not claim that accepted means the model has processed it.

Live Windows pilot confirmed idle input and active input process in one loaded
thread, and duplicate operation calls return the same receipt without an extra
user item. Codex persists those native turn/start inputs as role=user with
provenance.type=user. The pilot rollout did NOT persist clientUserMessageId;
it has a generated message ID, timestamp, and passthrough turn_id/create_time.
Therefore this transport alone is not sender attribution: use the framework's
verified provenance path to provide correct peer rendering. Never infer a peer
from the role, generated message ID, or name alone.

Active and idle sends use native `turn/start` with clientUserMessageId. Only a
structured -32603 NotSubmitted Review/Compact refusal permits the native
thread/queue/add fallback, whose ID/body receipt is checked. Ordinary failures
remain unknown. Model and effort are explicit on every new send.

Approval/question request IDs/methods are exposed in status; they are **never
automatically approved or denied**. Another authorized native client must handle
them. The host does not fabricate human or worker sender identity. This is the
execution/transport layer: the Claudex messaging framework must attach verified
source metadata and render Sent-to/Received-from, and must decide owner routing.

IPC uses bounded UTF-8 JSON send_bytes/recv_bytes (1 MiB), never pickle. Event
logs retain only method and lifecycle state, never prompt/tool/request bodies.
State: status.json, operations.json, events.jsonl, ipc.key, host.lock, plus clear
startup-error.json/ipc-error.txt on failure. Do not log or copy ipc.key publicly.
Use the same operation ID to inspect uncertain outcomes; do not issue a fresh ID
as a retry. No historic inbox replay or project-specific ledger is needed here.

## Offline validation

### Keeper health, without waking a worker

```powershell
python -B worker_health.py --thread-id <exact-thread-uuid>
# Or an explicitly known worker state directory:
python -B worker_health.py --state <state-directory>
```

Python callers can import `health_by_thread(thread_id, state_root=None)` or
`read_health(state_directory)`. The root defaults to
`CLAUDE_CODEX_BRIDGE_STATE_DIR` or `~/.local/share/claude-codex-bridge`;
`--state-root` overrides it. This reads bounded state/rollout metadata and OS
process identity, never IPC, a thread RPC, recovery or a new turn.

`classification` distinguishes `working`, `completed`, `host_dead`, `silent`,
`waiting`, `idle`, `disconnected`, and `unknown`. Check `host.alive` and
`silent_over_45m` separately: a completed result survives a dead host, and a
recent rollout tool call can prove work despite an auxiliary connection's stale
`disconnected` status. Silence means strictly more than 2700 seconds without an
engine work event, including tool start/output/end. Health/status reads and token
counters never refresh it. Missing activity or a future timestamp remains
unknown instead of using file modification time. No result authorizes an
automatic resend or recovery.

New hosts persist their OS creation token and metadata-only activity. Legacy
hosts use exact process argv plus two matching OS creation probes and a bounded
256 KiB rollout tail; the returned `identity` and `work_evidence` state that
fallback explicitly. Access failures, PID reuse, duplicate registrations or
unverifiable evidence never become an `alive=true` guess.

```powershell
python -B -m unittest -v test_worker_host.py
python -B -m unittest -v test_owner_handoff.py
python -B -m unittest -v test_worker_health.py
```

Tests inject fake RPC and a fake proxy subprocess and use temporary directories.
They never contact Codex or launch a live daemon/thread. Runtime proof of idle lifetime, detached launch,
real daemon writer handoff and active input requires a separately authorized
disposable thread. No such live tests have been run by this implementation task.
