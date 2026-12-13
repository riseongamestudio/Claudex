# Native chat controls — implementation in progress

User requirements added2026-12-13: see and change the selected chat's model and
reasoning effort, inspect its context usage, execute slash commands including
`/compact` and `/goal`, and view/manage the same goal as the native Codex app.
These requirements are active, not shipped or accepted by the current030 release.

## Verified protocol and current source

The actual running native engine executable was independently resolved from
the reviewed Desktop owner's engine PID25432, not a CLI recipient. Its installed
version is26.1209.2770.0, SHA256
`c30054e1e11e6362f1f4f30ae50b0100cfc37fc5c5ff47a81ba541532fbbd8ef`.
A fresh `app-server generate-json-schema` completed in the private
`work/thread-controls-protocol031` directory without starting inference or
changing an active chat. This matches the earlier reviewed protocol version.

The official [app-server reference](https://learn.chatgpt.com/docs/app-server)
and that exact schema supply `model/list`, `thread/read`, `thread/resume`,
`thread/compact/start`, `thread/goal/get`, `thread/goal/set` and
`thread/goal/clear`. Model/effort options must come from the native catalog,
not a static UI list. Goal mutations from actual authenticated user actions use
`origin:user`; automatic agent messages are not new user authorization.
Compaction returns an immediate acknowledgment; completion must be observed
separately through native item/turn notifications.

`app/native_thread_controls.py` is an unactivated candidate with focused offline
tests. It binds an exact thread and operation UUID to the current Desktop-owner
epoch, reads native goal/model state, retains separately typed last/lifetime
token usage, validates supported effort values, and preserves other permissions
when changing model/effort. It records an uncertain result before a native write
and does not automatically replay a request after an ambiguous result.
The candidate is now wired into explicit authenticated Relay/app HTTP endpoints
and the composer. It remains unactivated in production030; source and isolated
native tests are not acceptance on the running Desktop connection.

## Actual installed-engine verification

The installed2770 generator exposes `thread/settings/update` when invoked with
`generate-json-schema --experimental`. The initial stable-only schema omitted it.
An isolated, model-free probe showed that loaded-thread `thread/resume` ignores
model/effort overrides. The candidate now sends only `{threadId,model,effort}` to
`thread/settings/update`, then reads effective settings back while comparing
permissions and other preserved fields with the unchanged baseline.

The real2770 engine independently passed model catalog, paused goal set/read,
budget-only edit preserving its objective, goal clear/read, and effort update
with matching native readback and unchanged approval/sandbox. No inference turn
started, no Desktop chat was used, and the child exited0. Evidence:
`work/thread-controls-native031/engine-final-receipt.json`. This includes a
different model as well as effort, and verifies removal of its temporary home.

The frozen helper also passed authenticated HTTP catalog, model/effort+rights
readback and goal roundtrip against its own private temporary engine, with no
inference or production registry/plan change:
`work/thread-controls-native031/frozen-native-materialized.json`.
The fixture first materializes its temporary conversation with a paused goal.
A truly empty, never-saved thread can reject the baseline resume with "no rollout
found"; this original failed probe is retained. The candidate does not bypass its
rights baseline or silently create a turn to avoid that native limitation.

App-side operations reserve a durable SQLite UUID receipt before native dispatch.
Restart, duplicate UUID, wrong-target/epoch/action results and lost responses are
tested; uncertain actions are not automatically resent. Both app and Relay HTTP
boundaries enforce existing authentication, CSRF, Host/Origin and32KiB input caps.
Model changes affect subsequent turns and do not interrupt an active turn.

## Acceptance remaining

Source integration, independent security/UI review, durable operation ledger,
native model-free tests, authenticated HTTP boundaries and slash no-fallback
tests have passed. Compact acknowledgment remains separate from a later native
completion event; its read-only watcher is bounded to60 seconds and stops when
the chat changes or the page is hidden.

Android visual acceptance, final package/installation, and readback on the actual
running Desktop connection are still required. The helper reload must use the
reviewed restart guard and fresh peer checkpoints; no restart is currently armed.

Current030 remains installed. Optional worker ingress stays OFF and context
recovery stays disabled; neither is a shortcut for these human UI controls.
