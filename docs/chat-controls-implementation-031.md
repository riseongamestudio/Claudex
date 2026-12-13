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
It is not yet wired into the running Relay, HTTP app or composer; compilation
and these offline tests are not runtime acceptance.

## Remaining required work

1. Independent candidate review, durable authenticated operation ledger and
   notification/cache semantics. Preserve the native goal's usage counters on
   pause/resume/budget-only changes; replacing its objective is a different action.
2. Thin Relay/owned-controller adapters on their existing native connection.
   Never create another app-server as the recipient of an existing Desktop chat.
   Model/effort changes and compact must not interrupt an active turn silently.
3. Composer controls with actual readback, goal view/actions and a context detail
   button. Lifetime tokens are not the current context percentage. Missing
   denominator/current metadata must remain explicitly unknown.
4. Slash-command routing and discoverable menu. `/compact` invokes compaction;
   `/goal` opens the real goal UI. Unsupported commands must not be silently
   sent as ordinary user text and mistaken for native actions.
5. Meaningful source/native tests, independent review and real selected-chat
   readback. A required helper reload must use the reviewed restart guard and
   fresh peer checkpoints; no restart is currently armed or requested.

Current030 remains installed. Optional worker ingress stays OFF and context
recovery stays disabled; neither is a shortcut for these human UI controls.
