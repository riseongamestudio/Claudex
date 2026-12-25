# Desktop relay stage

`app/desktop_relay.py` is a tested, inactive transport prototype. It does not
attach to the current Desktop, change its configuration, patch its installation,
or claim that current Desktop approvals can already be answered from Claudex.

The relay starts one original engine with the original argument vector and
inherited environment. It adds no initialize call or capabilities, clones no
threads, and never starts a model turn. Desktop stdin/stdout remain the native
protocol transport; mirrored request metadata stays in bounded RAM. Oversized
protocol lines still pass through unchanged. No conversation transcript is saved.

## Backend integration

`RelayAdapter` reads only Claudex's own active metadata, by default
`%LOCALAPPDATA%/CodexCockpit/desktop-relay/active.json`. The registry contains an
ephemeral loopback URL, random bearer key, relay epoch and process identifiers.
It is created exclusively and removed on orderly shutdown. It is not an OpenAI
credential. Do not return its contents to the browser. A stale registry is not
automatically overwritten: inspect its process before removing it. A registry or
sidecar startup failure falls back to transparent native forwarding through the
same original child. It does not prevent Desktop from starting that engine.

- `capabilities(thread_id)` returns `can_respond: false` without an active relay
  and exact mirrored request for that thread. It does not advertise chat send or
  interrupt; keep the native Desktop send adapter for ordinary messages.
- `pending(thread_id=None)` returns `{epoch, alive, pending}`. Each request has
  `request_id` (preserve its native integer/string type), `thread_id`, `turn_id`,
  `epoch`, `request_instance`, `method`, `params`, `item`, and `state`.
- `respond(body)` requires those exact five identifiers plus a typed `response`.
  The gateway must still require the paired user's explicit response action and
  its existing session/CSRF checks. Forward neither automated answers nor default
  selections. A successful write means submitted, not that the core has resolved
  it. The native `serverRequest/resolved` event removes the pending entry.
- `RelayError.status` gives the HTTP-compatible failure status.

The sidecar binds only `127.0.0.1` on an ephemeral port. It checks exact Host,
Origin/fetch-site, bearer authentication, POST CSRF proof and bounded request
bodies. It has no CORS permission. It is a backend gateway, not a phone endpoint.

Supported typed responses are command/file approvals, permission subsets,
question answers keyed by their exact question IDs and ordinary MCP form
elicitation. File approval requires actual matching file-change details.
Unsupported identity/URL/attestation flows stay in Desktop. The first valid
native or external response wins under one lock; duplicate submissions and
uncertain writes are never retried. Resolved IDs may be reused by a new native
request without suppressing its response.

Memory limits: 256 pending entries with an approximately 1 MiB request budget,
1 MiB cached file details, and 4096 externally answered lifecycle IDs. Hitting a
limit stops additional mirroring/remote answers while native forwarding continues.

## Packaging and activation review

The normal Claudex binary uses `console=False`, so it cannot serve as an inherited
stdio wrapper. `CodexDesktopRelay.spec` stages an optional `console=True` helper;
it is included under `desktop-relay/` in the portable archive and never installs
or activates itself as Desktop's CLI. A command prefix can have the shape:

```json
["C:\\path\\CodexDesktopRelay.exe", "--plan", "C:\\path\\review.json", "--"]
```

The installed Desktop implementation accepts a `codex_cli_command` argument
array containing the full invocation, including all app-server arguments. This is an implemented
custom-runtime hook, not a documented hot-attachment extension API. Version
probes are passed unchanged to the selected original engine. The preferable
`CODEX_CLI_PATH` executable hook preserves Desktop's dynamically generated original
arguments instead. The helper reads its default plan at
`%LOCALAPPDATA%/CodexCockpit/desktop-relay/review.json`, so that hook needs no custom
argument prefix. It adds only the public `features.windows_sandbox_service=true`
flag for the original bundled `codex.exe` app-server when no explicit original
decision for that feature was supplied. No environment
variable, Desktop configuration or startup setting is changed by this project.

`scripts/stage-desktop-relay.py` writes an exclusively-created **disabled** plan
with the original engine's SHA-256, absolute paths, proposed command prefix,
`enabled:false`, `reviewed:false`, and false runtime review entries. The helper
refuses to mirror approvals from that plan. When launched by Desktop, an
unreviewed/disabled plan instead selects native forwarding. Its `gates` record a non-regression review of
engine identity, sandbox service, CUA, MCP parent binding and Desktop metadata;
these are project review criteria, not an OpenAI API requirement. An initialize
smoke does not establish those capabilities. Required capabilities must be
verified or explicitly assessed as irrelevant before marking the review passed.
Windows immediate-parent MCP binding checks are inapplicable: the matching core's
`ParentMcpBindings::from_launcher` performs that check only under `cfg(unix)`.
Do not require a Windows parent-PID compatibility experiment for that Unix route.

For package updates, the frozen helper queries OS-assigned package identity on
its bounded ancestor chain (`GetPackageFullName` and `GetPackagePathByFullName`).
It selects `app/resources/codex.exe` only from the real OpenAI Codex package.
This resolves the current original core without copying private metadata.
For an already-enabled and reviewed integration with `autoUpdateBundledEngine`,
an updated engine is verified automatically: schema compatibility for the Relay's
native requests, responses and notifications, a fresh metadata-only initialize,
an empty loaded-thread list, and Windows sandbox readiness. There are no model
calls, auth copies or new permission grants. A successful check atomically updates
the cached engine path/hash while retaining every existing review gate and setting.
Ordinary compatible Codex updates require no manual path/hash edits. Optional
new schema fields are accepted; incompatible protocol changes are reported.
Disabled/unreviewed integrations remain disabled. Auxiliary explicit-stdio
browser servers bypass these probes and never register as conversation owner.

No app-local persistent setting for a local `codex_cli_command` was established
by this inspection. A concrete future activation candidate is a stable installed
helper path selected through `CODEX_CLI_PATH`, with its own stable default review
plan. Process-scoped launch configuration is narrower than a global user
environment setting. Neither has been applied. Do not persist a build/work
directory or a pinned WindowsApps version as the override executable path.

Any activation would apply only at a future Desktop startup. There is no safe
retrofit into the private stdio connection of the currently running engine.
Do not restart the current Desktop from its own active chat.

## Measured runtime differences

The installed Windows package is `OpenAI.Codex_26.1201.5006.0`; its app bundle
version is `26.1201.41126`, bundled core `0.174.0-alpha.17`. Read-only inspection
of `.vite/build/app-server-host.js` inside `app.asar` found these UTF-16 JavaScript
string offsets (the bundle is minified, so line numbers are not useful):

| Offset | Observed behavior |
| --- | --- |
| 441112 | Registered bundled mode `m` requires local Windows, a source other than `override`, and exact original core path. |
| 441828 | A custom CLI has `CODEX_WINDOWS_REGISTERED_CORE` removed. |
| 442033 | The custom CLI branch also removes `CODEX_WINDOWS_SANDBOX_PACKAGE_FAMILY`. |
| 444120 | Desktop automatically appends `features.windows_sandbox_service=true` only in the registered bundled branch. |
| 441774 | Desktop emits an MCP parent binding and its own PID. The corresponding core parent-socket check is Unix-only, so this is not a Windows blocker. |
| 439529 | The local shared-daemon selection is restricted to non-Windows. No Windows WebSocket override was found. |

This is a concrete runtime difference, not proof that every sandbox, CUA or MCP
operation fails. The matching [registered runtime source](https://github.com/openai/codex/blob/rust-v0.174.0-alpha.17/codex-rs/windows-sandbox-rs/src/app_package.rs)
uses the environment flag to choose registered mode, then independently checks
OS package identity, image paths and service receipts. Copying private metadata
would not establish those checks. Do not manufacture it to simulate parity.

The existing app-tools pipe was also inspected read-only beyond its tool catalog.
`app-server-host-845-0153e701ac73ba8a.js` around offsets 139000-146000 defines a
closed method union: task-thread reading, project discovery/assignment, workspace
preparation, a signed browser-access check, and `tools/list`, `tools/call`,
`tools/cancel`. Unknown methods fail schema validation with `-32602`; the
dispatcher has no generic app-server request/response tunnel or pending approval
response route. The signed browser check is not a command/file approval carrier.
No undocumented request was sent to the pipe during this inspection. This finding
applies to the inspected build, not every possible future Desktop IPC interface.

Two isolated metadata-only engine runs were performed through the actual relay:
the custom-runtime selection reports `windows_sandbox_service:false`; adding the
ordinary `-c features.windows_sandbox_service=true` config flag reports `true`.
Both `initialize` and `windowsSandbox/readiness` succeed, the latter reporting
`notConfigured` in the intentionally empty temporary home. That demonstrates
the public feature flag can be selected; it does not verify registered service
execution or preserve package identity. No sandbox setup, command or model was run.

An additional explicitly authorized metadata probe used the configured host's
original `CODEX_HOME` internally, with the same nonregistered service feature
selection. It reported `windows_sandbox_service:true` and readiness `ready`.
Only feature booleans/readiness were retained; no credentials or complete config
were extracted or printed. `host-service-readiness.json` records this result.
Thus the private registered-mode difference is not by itself an activation
blocker: the documented nonregistered service mode is available on this host.
CUA/browser context and app-tools metadata are forwarded unchanged by the relay;
no claim of an executed CUA action is made. The optional passthrough variable in
the installed CUA manifest is not evidence that it is a mandatory startup check.

## Verification

### Public MCP launch context correction

The inspected Desktop's bundled-MCP launch options are omitted for a custom CLI
even when the wrapper launches the original core. A reviewed plan may set
`preserveBundledMcpLaunchContext:true` to restore the same public
`--plugin-mcp-launch-cwd` and `--mcp-launch-cwd` options. Restoration is limited to
an engine resolved from the launching Desktop's OS package; existing per-tool
overrides are retained. It uses that package's `cua_node/bin/node_repl.exe` and
the inherited CODEX_HOME (or the normal user default), without private identity
or pipe metadata. The resulting vector matched the live Desktop's launch vector
on this machine. This corrects a verified startup difference; the installed
candidate still requires live Edge plus remote approval validation after restart.

```text
python tests/verify_desktop_relay.py
python tests/verify_desktop_relay_engine.py --engine <original bundled codex.exe> --report <report.json>
```

The first test uses its own fake protocol engine process, registry and HTTP
listener. It checks exact forwarding, native/remote races, reused request IDs,
typed answers, wrong epoch/thread/turn, denied Host/Origin and cleanup. The second
uses a fresh temporary `CODEX_HOME`, initializes the real bundled engine, requests
only loaded-thread metadata, and closes all test processes. Without an explicit
engine path it skips so portable source checks need no installed Codex.

`--runtime-metadata` also queries feature state and read-only sandbox readiness.
`--sandbox-service-flag` selects the documented feature override in that isolated
test only. Evidence generated locally is in `work/desktop-relay-qa/`:
`engine-smoke.json`, `custom-runtime.json`, `custom-runtime-service-flag.json`.
All report zero model calls, zero commands and no native Desktop attachment.
