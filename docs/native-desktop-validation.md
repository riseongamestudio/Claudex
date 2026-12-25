# Native Desktop control validation

Latest verification, 2026-12-11: installed Windows 0.1.14 and a genuinely paired
Android 0.1.14 emulator returned exact original Desktop async answers both
from the in-app form and from an Android notification choice. The original
`request_user_input_async` events returned both test answers to the root chat.
See `firebase-project-migration.md` for evidence and the post-app-clear FCM
delivery limitation. Older not-working and restart-pending sections below
describe the historical state, not this newly verified async-answer path.

Verified on 2026-12-10 on the installed Desktop engine 0.174.0-alpha.17.

## Current continuation: approval UI and native async answer staging

Claudex is installed and running from `%LOCALAPPDATA%/Programs/Cockdex`.
The user opened this installation after the old tray exited. The complete data
directory moved to `%LOCALAPPDATA%/Cockdex`; pairing state and FCM configuration
were retained. The local authenticated status reports provider availability and
accepted sends after the move. Provider acceptance is not proof of phone receipt.
The managed shell retains empty grant placeholders at old credential paths;
these are not a second application state store and must not be mistaken for one.

Verified in real external Edge on the current assets at a 420px viewport:

- A new request starts expanded; toggle collapses to one title line and reopens.
- The four read/write fixture paths and the original permission scope choices
  remain present, with no null network option.
- Measured `bodyClipped=false`, `horizontalOverflow=false`, inner content overflow
  `visible`, and the card belongs to the transcript's one outer scroll region.
- The artificial fixture made no native authorization or model call and was
  closed after inspection; its server was stopped.

Unit/integration regressions cover exact elicitation persistence metadata,
proposed-only command/network policy grants, full native permission grants,
stable folding/busy state, quoted-question display, and archive-move races.

The newly installed Relay also implements native async answers using the exact
question identity and original envelope through the owner's `turn/steer` or
`turn/start`. It validates native history, resumes an unloaded original thread,
pages the question's turn, rejects stale/double answers, and isolates its RPC
responses from Desktop's native request IDs. Skip has Desktop's client-local
dismissal semantics and sends no blank or delegated message. Real-engine
auxiliary stdio passthrough still passes. These are fixture/protocol checks.

**Not yet live-validated:** Desktop owner engine PID 56252 / Relay PID 70184
still runs the earlier loaded helper. The user explicitly said it is not yet
convenient to reopen Codex. Do not repeat the restart request or count native
async answers/persistent browser grants as completed until the original Desktop
question actually resolves after a phone response on the newly loaded helper.
The already-verified native permission grant plus Edge success remains valid.

## Current continuation: quota windows and browser recovery

The local pool exporter incorrectly assumed primary_window always meant 5h.
A read-only usage GET confirmed a single primary window of 604800 seconds and
no secondary window. The producer now classifies 18000s and 604800s by duration,
exports unknown durations as unknown, and keeps normalized metadata on refresh.
The portable classifier is `app/quota_windows.py`; the local exporter function
is checked for parity without importing credential/service code.

The live API now shows that account as 85% weekly with no 5h window, contributing
595 equivalent 5h percentage points. The observed pool total was 1484%. Normal
5h accounts preserve the weekly-constrained green/amber split. Explicitly absent
5h windows convert as weekly*7; unknown metadata never fabricates capacity.

Publisher's log proves one profile switch caused by reusing numeric browser ID2
after a kernel reset; it then referred to a different extension. Recovery binds
the stable RiseOn extension instance and rediscovers its current runtime ID.
The supported preferred-extension setting is also configured; it is a preference,
not a strict global override of an explicitly supplied numeric browser ID.

Tool Codex personally tested RiseOn read/screenshot/navigation. Publisher resumed
its IARC form. Blanka's later Datadog DOMSnapshot capture timed out, but screenshot
and Accessibility.getFullAXTree succeeded on the same tab through supported CDP.
That failure is not evidence that all Edge transport is disconnected. Large
observed MCP overhead beyond Node execution remains unattributed; no permanent
browser-stability claim is supported by these spot checks.

## Working

- Edge read, navigation and click were personally tested in Tool Codex after
  restarting Desktop, and again after a phone-response experiment.
- Task Manager, OrganiCat and the Firebase chat each performed real browser
  interactions in their own runtimes. Browser IDs must come from each runtime's
  inventory; a numeric ID copied from another chat is not a valid binding.
- The runtime-text filters were built, smoke-tested and installed in Claudex.
- The FCM provider validated the one registered device. This is provider-side
  registration verification, not proof of notification delivery on Android.
- A real native request_permissions call was approved by the user on OPPO and
  returned a session-scoped network grant to this original Desktop turn. External
  Edge opening, reading and clicking passed afterward in the same owner session.

## Historical failure evidence before native async support

- Existing Desktop async questions cannot be answered through Claudex's current
  app-tools adapter. `ExternalControl.perform` rejects the `desktop-question`
  transport; the supported app-tools catalog has no native answer operation.
- Other native approval categories have not each received live OPPO validation.
- A user reported that the test card disappeared but the original Desktop
  question still needed a direct Desktop response. This is a failed requirement.

## Follow-up: delayed delivery and outbox

The original network-permission call returned a turn-scoped grant, but the user
reported no OPPO card. A subsequent live backend watcher ran for 85 seconds
during another real permission request and observed zero pending requests for
Tool Codex. A later phone notification therefore does not establish that this
native permission request reached the backend or was accepted through it.
The current rollout suffix contains no hook lifecycle events for those tests.

The delivery UI now renders outgoing text immediately, keeps it after the HTTP
receipt while waiting for the actual transcript echo, retains explicit failure
or uncertain state, and matches repeated equal messages one-to-one. Delayed HTTP,
duplicate submits, old equal text, repeated snapshots and new transcript echoes
are covered by `verify_external_control_ui.cjs`. The three static files were
copied into the installed app and the JavaScript hash was verified. A WebView
already open before the update still needs to load the new page.

FCM now cancels queued notifications when the request resolves, skips
expired queued items, uses a 60-second TTL and records bounded queue/provider
timings without credentials. The Android source logs transit time and ignores
expired payloads. Python unit tests and frozen backend smoke passed. The new
backend build is in `build/notification-timing-dist/Cockdex`; these FCM Python
changes were installed on the PC from that build, with executable hashes checked.
The signed Android release was rebuilt and installed successfully on OPPO CPH2121
over the dedicated ADB server on port 5038. It contains the transit logging and
expiration checks. This is installation evidence, not a native approval result.

Earlier OPPO self-inspection was blocked in the managed shell: executing the
installed SDK's adb.exe still fails with path-access denial after a scoped
read grant. ADB existence was separately confirmed. Do not copy or launch it
through another execution channel to bypass that denial. No current Android
log or screenshot was acquired in that managed follow-up. Full access was later
restored. OPPO was connected at 192.168.0.205:33131; its Claudex screen was captured
in `work/oppo-after-update.png` after the signed update. That ADB endpoint later
went offline and refused reconnection. Do not operate the separately discovered
Xiaomi device as a substitute.

A read-only engine hook probe without explicit CODEX_HOME returned an empty
default config (model null), so its empty hook list is irrelevant to Desktop.
With the correct CODEX_HOME it timed out during initialization. Neither result
proves the active Desktop hook is enabled, disabled, trusted or broken.

The earlier follow-up probe was extended to a 150-second initialization deadline and
waited on the same live process. It terminated with exit code 1; sanitized stderr
classification reported access_denied=true. Redirecting log_dir and sqlite_home
to a temporary writable directory did not fix startup. No model turn was created,
and no Desktop runtime was replaced. The probe records only selected config
fields and fixed diagnostic categories; never print complete config or stderr.

The Windows hook test was corrected to use CREATE_NO_WINDOW, like a background
Desktop handler. In the current managed runner it fails before any HTTP request:
PowerShell exits with execution_policy=true, access_denied=false and
input_encoding=false. This is runner evidence, not a diagnosis of the active
Desktop process. Execution policy was not disabled or bypassed.

The original native-response transport remains unavailable after repeated live
attempts. The separate MCP question, native hook fixture and FCM timing work
must not be substituted for live resolution of the original Desktop request.

## Separate MCP experiment: does not satisfy native control

`HumanInput`, `CockdexInput.exe` and their tests implement a separate MCP question
that returns a paired human's answer as its tool result. A live OPPO response
was returned successfully, but it did not resolve an existing Desktop question.
Do not use that result as evidence that Desktop question answering or Accept
works. The experimental global MCP registration was removed after the user's
correction. The source and installed helper remain inert unless invoked.

## Exact runtime boundary

### Completed live test: OPPO approval and subsequent Edge interaction

On the new Ask for approval turn, this chat invoked the actual built-in
request_permissions tool for network access (not a fixture or chat envelope).
It returned network.enabled=true, scope=session. The human explicitly confirmed
in this chat: "tôi vừa cấp quyền từ điện thoại, bạn có thấy không?". Claudex's
external-control operation store contains completed submitted Relay receipts
for the current owner epoch during that test (native IDs 4 and 7). The original
turn continued. The live Relay has no pending request for this chat afterward,
and its original bundled engine PID 56252 is still running.

After the phone approval, this same chat selected the external Edge extension
from fresh inventory, opened https://www.iana.org/help/example-domains, read it,
clicked IANA-managed Reserved Domains and read the resulting
https://www.iana.org/domains/reserved page. Its temporary tab was closed and
browser activity completed. This establishes the requested coexistence of
external Edge and real remote Accept in the existing Desktop owner session.
The sanitized evidence is `work/desktop-relay-qa/live-oppo-accept-and-edge.json`.

This does not establish native asynchronous question answering; that remains
unsupported by the current Desktop question adapter. Nor does one live network
grant validate every other native approval category. Do not describe the whole
application or those separate features as completed from this result.

### Live restart and browser recovery

After the user reopened Desktop, the real owner ran through Relay (engine PID
56252, Relay worker PID 70184). Its restored public MCP launch arguments were
present, but Edge was initially missing. A browser-access helper was observed
launching the Relay with `app-server --listen stdio://`. The Relay incorrectly
rejected all explicit transports. It now forwards auxiliary explicit-transport
CLI invocations unchanged to the original engine, without registering an approval
sidecar. An isolated frozen-helper check against the real engine passed initialize
and loaded-thread listing without creating a Relay registry.

The helper file was replaced using a renamed backup while the original Desktop
owner continued running. After a fresh cua_repl kernel, Edge profile RiseOn was
discovered. This chat created an external Edge tab at IANA, read its contents,
clicked IANA-managed Reserved Domains, verified the resulting page, then closed
the temporary tab and completed browser activity. Relay remained alive. Blanka
was notified; its subsequently inspected live turn showed successful real Edge
actions and a Calendar callback. This proves browser recovery with the current
Relay owner; it does not prove remote Accept.

An actual request_permissions test then returned an empty permission profile in
0.1 seconds. A concurrent 100-second observer of the live Relay saw no request
for this chat. The user selected Ask for approval during the already running
turn, but this turn still has never policy. A new Ask for approval turn is needed
before any claim that native approval reached Claudex or was resolved on OPPO.

### Additional user-requested UI corrections installed

The backend no longer shortens derived session titles at 120 characters. Older
cached shortened titles are recovered from at most 16 already-indexed entries,
without rebuilding the full history index. List main columns now flex across
the available row width. The installed API reported 98 titles over 120 characters
among 115 sessions after upgrade. The source cache migration regression passed.

For the user-specified reference ratio (100/7 weekly percentage points equals
100 five-hour points), the account meter uses green=min(H,7W), amber=H-green,
and empty=100-H. The gradient stop inside the filled width is 100*green/H, not
green itself. Table/list/cards regressions include 1/100, 1/84, zero week,
fractional percentages and unknown week. Actual Claudex native UI was inspected:
an account with week=0 and 5h=100 shows a fully amber five-hour bar while ordinary
accounts retain green bars. The new backend and UI were smoke-tested, installed,
and reopened without stopping Codex Desktop. An obsolete release-link allowlist
was also corrected to accept Claudex's renamed repository; its existing safety
and update-flow tests now pass. A later user input interrupted further native UI
inspection, so no additional clicks were attempted. Browser activity was closed.

### Full-access findings and Relay launch-context candidate

The hook discovery probe now succeeds with the exact bundled engine and explicit
CODEX_HOME. It reports the Claudex PermissionRequest hook enabled and trusted.
The PowerShell hook protocol fixture also passes in full access. Neither result
establishes hook dispatch for an original Desktop request.

Version-matched source provides a concrete reason the previous permission tests
never entered that hook: `core/src/session/mod.rs::request_permissions_for_environment`
calls guardian review and then emits `EventMsg::RequestPermissions` directly.
It does not use `request_approval_with_user_prompt`, where PermissionRequest hooks
are run. Adding `request_permissions` to the matcher cannot change that path.
Do not diagnose this merely from the older upstream Code Mode hook issue.

Read-only inspection of this Desktop's `getAppServerArgs` found a second concrete
difference: it returns no bundled MCP launch options when CODEX_CLI_PATH selects
a custom CLI. The Relay now restores the same public options for cua_repl,
node_repl and artifact_session, using the actual launching Desktop package and
its bundled `cua_node/bin/node_repl.exe`. Existing per-tool overrides win. It
does not manufacture registered-core metadata, parent bindings or CUA pipe paths.

The restored argument vector was compared with the live Desktop owner's complete
public launch vector and matched exactly. Protocol regression tests and the real
bundled-engine initialize/loaded-thread metadata smoke passed. The new helper was
installed under `%LOCALAPPDATA%/CodexCockpit/desktop-relay`, hashes checked, and
selected for the next Desktop launch. The review plan explicitly records
`liveEdgeAndRemoteAcceptPassed:false`. No currently running Desktop was stopped.

Still required after loading that candidate: observe the original native approval
in Claudex, human acceptance on OPPO, native engine resolution and continuation,
then an actual external Edge read/click in the same session. Static launch parity
and fixture success are not substitutes for that combined validation.

The user subsequently said they cannot reopen Desktop yet. The current owner
remains PID 65988 (native bundled stdio), without an active Relay registry. A
fresh external-Edge test after staging opened example.com, read it, clicked its
Learn more link and verified the resulting IANA page; its temporary tab was
closed and browser activity completed. That validates the existing owner only.
Do not claim it validates the newly staged Relay. The next needed user action
remains a convenient full Desktop reopen and an Ask for approval turn; do not
repeat the request while the user's inability to reopen is unchanged.

A later continuation revalidated the same live owner PID and absence of a Relay
registry. It also found and fixed an independent native permission-form defect:
the grant button previously submitted an empty permission profile when no boxes
were selected, which is an actual denial. It now retains the form with a clear
selection message; explicit denial still submits the empty profile. Null native
permission categories are omitted. UI regressions cover all three cases and the
selected native payload, and the running backend's served control.js hash matches
the installed source. These checks do not establish original native resolution.

The bundled engine's generated JSON schemas were inspected locally. The exact
upstream app-server source shows stdio, Unix-socket and WebSocket transports as
exclusive startup choices; the Desktop process currently selects private stdio.
A separately started app-server is not the owner of the running Desktop turn.
An earlier custom-runtime relay prototype must not be reactivated without
resolving its browser regression and revalidating the real native lifecycle.

Native async answers use the exact question identity and answer envelope, per
the versioned `answered_question.rs` and `async_question_reply.rs` sources.
Sending a delegated chat message, editing a transcript or returning an unrelated
tool result cannot be counted as resolving the original question.

Sources:
- https://github.com/openai/codex/blob/rust-v0.174.0-alpha.17/codex-rs/app-server/src/lib.rs
- https://github.com/openai/codex/blob/rust-v0.174.0-alpha.17/codex-rs/context-fragments/src/answered_question.rs
- https://github.com/openai/codex/blob/rust-v0.174.0-alpha.17/codex-rs/tui/src/async_question_reply.rs

Completion requires the original question or permission request to resolve in
Desktop after the human taps it on OPPO, with the original turn continuing, and
Edge remaining operational in the same Desktop session.
