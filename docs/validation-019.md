# Claudex 0.1.19: compatible Codex updates

This supersedes the pending-update diagnosis in validation-018.md. Codex Desktop
really restarted, then updated itself from package26.1209.2433.0 to26.1209.2770.0.
The old engine disappeared, so the0.1.18 static hash review rejected it and used
native passthrough. A further manual path/hash adjustment per Codex release is
not acceptable product behavior.

## Implemented

- Resolve the running launcher's OpenAI Codex package through Windows package
  identity and a bounded ancestor walk. Never infer the trusted engine from an
  environment string or another chat's process identity.
- For an already enabled/reviewed integration with automatic updates enabled,
  verify a changed bundled engine automatically using its generated native
  protocol schema and a fresh metadata-only initialization/sandbox-readiness
  probe. No model turns, user commands, auth copies or new permission grants.
- Compare only Relay-supported methods and their referenced structures. Ignore
  docs/order and unrelated new methods; accept optional added object fields.
  Reject breaking required fields, types and unsupported structures. Preserve
  every existing gate/setting; disabled or unreviewed installations stay off.
- Atomically cache the new engine identity/hash after successful validation.
  An unchanged verified engine skips these upgrade checks on subsequent starts.
- Auxiliary explicit-stdio browser servers pass through unchanged and never
  activate the conversation Relay or run upgrade checks on their own path.
- On actual incompatibility, keep the ordinary Desktop process available and
  report the remote integration's failure. A local credential-free runtime
  status enables a concrete UI reason. Human phone messages no longer silently
  switch to delegated messages from an unrelated carrier chat.

## Evidence

- `tests/verify_engine_upgrade.py`: additive fields, structural breaks, deleted
  previous engine, cached validation, preserved gates, opt-out, malformed protocol
  and no trusted owner all covered.
- `work/019-engine-auto-upgrade.json`: actual frozen helper with a deliberately
  missing prior engine automatically selected the actual OS-owned2770 package,
  validated it, published its isolated sidecar, initialized/listed with zero
  loaded threads, checked sandbox ready, and removed its registry on shutdown.
  No manual edit of that fixture plan's engine/hash was made.
- `work/019-engine-2770.json`, `work/019-2770-auxiliary.json`: actual frozen helper
  metadata and unchanged auxiliary stdio transport checks passed.
- Protocol, native async, external control, offline-reason UI, engine-restart
  regressions pass. Frozen backend smoke passes. Android debug/release code20
  built and debug installed on dedicated cockdex_fcm emulator5558.

## Final integration check remains pending

The human explicitly deferred restarting Codex and asked to continue independent
checks. Do not ask for another restart until they indicate availability. These
additional actual checks passed on the installed0.1.19:

- `work/paired-restart-019.json`: real paired cookie survives Claudex restart;
  original emulator pairing also authenticates with unchanged server ID/proof.
- `work/native-clipboard-019-runtime.json`: actual Windows CF_HDROP supplies
  exact text and video-file bytes/MIME through NativeFolderPicker. Cross-origin
  access is rejected; previous clipboard formats were preserved and restored
  unless the user copied new data during the test. Disposable fixture removed.
- `work/completion-019-runtime.json`: real FCM completion notification arrived
  in1469ms and was removed after testing.
- `work/pair-toast-019-runtime.json`: actual Windows toast includes both pair
  actions and its registered Reject URI resolves the exact request.
- Old `.codex-acc2` through`.codex-acc5`, legacy Local/CodexPoolMonitor and
  Programs/CodexCockpit folders were checked absent. Generated protocol schemas
  were removed after the normalized reference contract was retained in app assets.

The final installation is complete and enables automatic bundled-engine checks in the
existing reviewed plan. The already-running0.1.18 child cannot be retrofitted
into an owning stdio Relay. One reload is necessary to load this implementation;
it is not a requirement for manual repairs after each later compatible update.
The real native question/permission/image/file plus Edge check is still pending
that reload. Do not present isolated probes as proof of original live approvals.

OPPO was not available, so no new APK installation there is claimed. The earlier
genuine Claude host-label limit and browser focus-wrapper alert bug remain open;
neither was changed by this engine-upgrade fix. See validation-018.md for other
runtime evidence and limits.
