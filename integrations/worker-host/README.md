# Claudex worker host

Headless Codex workers use a shared, already-running **Codex app-server daemon**.
This tool never starts/restarts that daemon. No WebView, third-party Python
packages, app source checkout or Codex database changes are required. Package
`worker_host.py` and `transport.py` together; Python 3.10+ and a native Codex CLI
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

Close the old worker's app-server cleanly and establish its owner has relinquished
the thread. Then supply `--thread-id UUID --claim-unowned` to run/launch.
Saved state automatically reuses the same thread ID and also requires
`--claim-unowned` after a restart. An explicit UUID different from saved state is
refused. A daemon `thread/read` reporting active/idle/systemError is refused;
only notLoaded proceeds to resume. The Codex writer lock is the final authority.

**notLoaded alone is not proof of no writer in another server/Desktop.** The
caller must perform owner handoff before setting claim-unowned; this tool never
steals a writer, kills another server, or retries rejected resume through another
route. Initial new-thread creation needs no claim.

The daemon may reply `thread not loaded: <exact UUID>` instead of returning a
notLoaded status; only that structured -32600 reply qualifies for the same
explicit handoff path. A newly created thread disconnected before its first turn
may have no durable rollout, so resume can fail with no-rollout. The host reports
that error and does not create a replacement without the caller's decision.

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

```powershell
python -B -m unittest -v test_worker_host.py
```

Tests inject fake RPC and a fake proxy subprocess and use temporary directories.
They never contact Codex or launch a live daemon/thread. Runtime proof of idle lifetime, detached launch,
real daemon writer handoff and active input requires a separately authorized
disposable thread. No such live tests have been run by this implementation task.
