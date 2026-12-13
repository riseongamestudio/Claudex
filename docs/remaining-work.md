# Cockdex verification status, 2026-12-12

Current verification is maintained in [the completion audit](completion-audit-025.md).
Windows029 is installed and Android remains025; the older release/restart notes
below are historical. Optional worker ingress is currently OFF for provider
compatibility, and the Android input/gray-render investigations remain open.
Do not infer a pending restart or current worker compatibility from this history.

The complete phone-message audit is now in [request audit](request-audit-2026-12-12.md):
29 original relayed phone messages,22 requirement groups, exact quotes and source
lines, individual status/evidence/limits. This is the pending-requirements index;
do not replace it with an overall done claim from release or test success.

Newest continuation: [validation020](validation-020.md) includes the public GitHub
release and legacy-page update fix; the human confirmed phone installation.
Named source-chat links and three-line incoming folds are installed and runtime
checked in a narrow Windows view. The registered worker gateway is a reviewed,
packaged opt-in candidate; existing Main delivery/wake waits for MAIN_READY.
Current detailed continuation is in [active work](active-work-2026-12-12.md).
The overall goal remains unfinished.

Newest live proof: [original native validation](validation-019-native.md).
After the user's restart, native async answer, Android text/image/file, actual
Windows bitmap/file/video paste and Edge together PASS. Native quoted reply,
local async Skip, collapsed-row measurement, history scrolling and original-root
completion notification also have actual observations. Completion notification
arrived3288ms after the real task event with Android backgrounded; no FCM injection.
UI/backend0.1.20 and emulator0.1.20/code21 are installed; Relay0.1.19 remains active.
Overall goal is still active: native approval variants, host Claude sender label,
pairing/network edge cases and remaining audit limits. Do not ask for another
Codex restart merely because an older checklist still says awaiting helper reload.

Historical: [automatic engine upgrades in0.1.19](validation-019.md). Compatible Codex
updates now run automatic protocol/sandbox checks and retain reviewed settings.
The frozen helper passed a deleted-prior-engine upgrade test. Its earlier pending
reload is superseded by the native0.1.19 validation above.

Historical: [0.1.18 validation](validation-018.md) records the earlier installed
baseline and its then-pending reload. It does not describe the current helper or
require another reload. The0.1.16 sections below are historical evidence, not a
claim that the newest build has been installed or re-tested on OPPO.

This checklist distinguishes observed installed behavior from source/protocol tests.
It supersedes stale pending-restart statements in the historical validation notes.

## Verified on the installed app

- PC 0.1.16; OPPO 0.1.16/code 17. Both installed versions were read back.
- Firebase project `cockdex-riseon` in `riseongamestudio-org`; real OPPO FCM receipt.
- Original Desktop async question answered from the Android app and from a
  notification choice, returning exact original question identities.
- Actual OPPO notification displays the monochrome Cockdex mark instead of a bell.
- Normal OPPO pairing request, local approval and claim; startup overlay tap
  interception fixed and regression tested.
- `cockdex` and `riseon-cockdex` are in recoverable Google project deletion;
  old installation, sender credentials and migration backups are recycled.
- Edge RiseOn opened/read/clicked/read the next page after the human updated
  the extension. That spot check had no timeout or update warning. Other chats
  received the result and the warning against stale numeric browser IDs.

## Completed in 0.1.16

- Request resolution propagates to Android notifications. A real FCM notification
  on the dedicated Android 16 emulator disappeared without an Android tap about
  1406 ms after an owned MCP fixture was answered from the PC. The original fixture
  tool returned the exact answer. The same check against an original Desktop
  async question returned its exact answer to this chat and cleared the Android
  notification in 2984 ms. OPPO was locked; it received the signed update, but
  this new cancellation behavior was runtime-verified on the emulator.
- Bounded persistent tombstones prevent delayed notifications or in-flight action
  callbacks from reviving resolved requests. Identity, expiry and ordering tests
  pass. Cancellation uses normal-priority FCM, so delivery while a device is
  offline or in Doze is not promised to be immediate.
- Token retrieval no longer uses an Activity-scoped completion listener that can
  disappear onStop and leave the registration-in-flight flag stuck. The emulator
  was backgrounded and resumed during registration and subsequently received FCM.

## Limits that still need runtime evidence

- Intermittent Edge CDP deadlines have not been proven permanently resolved.
  A dedicated local busy-page reproduction failed at the default 3-second read
  budget and passed at an explicit 10-second locator budget. Both coordinating
  chats received that measured mitigation; real production-page adoption remains
  to be observed. Evidence: `work/browser-timeout-probe/results.json`.
  Browser security forbids automating `edge://extensions`; the human performed
  the extension update. No profile, verification gate or signed identity was changed.
- Command, file-change and tool/persistent approval variants have protocol
  regression coverage. The latest original native narrow permission probe created
  no actionable request under Full access/never, so it is not an approval PASS.
  Earlier permission evidence does not prove every current native variant.
- Native Claude attribution remains unsupported by the installed host schema.
  The bridge's packaged MCP/skill defaults do carry assessment instructions,
  without requiring an extra per-user AGENTS merely to distribute those directions.
  This does not grant new authority or guarantee all unrelated hosts follow them.
  See `sender-collaboration-review-2026-12-12.md`.
- Orphan-result recovery has JSONL regression coverage; no original orphan candidate
  was available in the inspected root rollout for a real runtime reproduction.
- The original PC-on-phone-hotspot topology is no longer available. Route policy
  and installed tailnet/dead-origin recovery were checked; the original physical
  topology was not reproduced.
- Previous startup/tray responsiveness checks are in
  `startup-network-validation.md`; do not infer fresh runtime timing for the
  current build merely from those earlier measurements.

Evidence: `work/notification-resolution-runtime.json`,
`work/native-notification-resolution-runtime.json`,
`work/emulator-notification-resolution-before.png`, and
`work/emulator-notification-resolution-after.png`.

## Explicitly excluded by the human

- Repeated upstream 503 errors across accounts: stop investigating or changing
  the pool scheduler. No selector change was made.
