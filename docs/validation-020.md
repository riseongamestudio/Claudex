# Claudex 0.1.20 current validation

Work remains open. No further Codex restart was requested or performed.

## Installed and staged

- PC UI/backend0.1.20 installed. The final build includes notification settings
  and canonical `Cockdex.NativeWindow` mutex/pipe. Old names remain only for
  migration/fallback readers. Empty-profile frozen smoke passed.
- Android0.1.20/code21 with latest automatic discovery fixes installed on the
  dedicated emulator5558. Debug and signed release builds both passed.
- Actual owner still runs reviewed Relay0.1.19. Helper0.1.20 is staged separately
  for a normal future launch. Its real engine2770 metadata/sandbox, auxiliary
  stdio, automatic-upgrade and capability probes pass. The active019 helper and
  active registry were preserved. See `work/020-relay-probes.json` and
  `work/020-relay-staged.json`.
- Original async call `call_4225c7cf05df4c959ff13c9a7cfd11dd` was answered by the
  actual Android020 UI, with busy/waiting feedback. The exact original reply
  reached root; form disappeared3514ms after submit. This is not a normal chat
  substitution. `work/native-020-async-runtime.json`.

## Notification settings

- Settings has independent switches for questions/approval requests and task
  completion. Windows defaults both false; paired phones default both true,
  including existing sessions without an explicit preference.
- Phone preferences live in the paired authentication session, independent of
  IP/alias. They persist in the canonical auth store. Windows settings persist
  separately; changing either device cannot change the other.
- FCM filters at delivery, including after waiting in the queue. Resolution
  messages still reach disabled devices to retire existing notifications.
  The old alert-polling endpoint respects question opt-out too. Questions and
  badges remain in the app; these switches only affect system notifications.
- Windows preference gates run before queuing and again at delivery. Phone
  delivery stays independent of the Windows preference.
- Failed writes return an error and retain prior values; the UI restores saved
  checkbox state. Both endpoints require authenticated same-origin requests and
  CSRF for writes; phone writes require a paired session.
- Actual served UI/backend in an owned visible WebView2 test window passed
  default/independent-toggle/API-readback/reopen persistence, then restored
  false/false. No mock fetch and no synthetic OS events.
  `work/notification-preferences-windows-runtime.json`.
- Source/HTTP tests: `verify_desktop_notification_preferences.py`,
  `verify_notification_preferences.py`, auth persistence, push delivery,
  request notices, notification actions and chat-shell UI all pass.
- Actual Android settings UI passed independent toggles, reopening, reload and
  restoration to true/true. With questions disabled and completions enabled,
  the original pending QA produced no matching active notification in11samples
  over23.687s on HOME. Its form remained in-app and the actual UI answered original
  `call_b8dc991aef284da39a6ac5faca5b0be9`; exact reply reached root. This is a bounded
  absence observation, not a universal provider guarantee. Both preferences were
  restored true/true. `work/020-android-notification-prefs-runtime.json`.

## Pairing and routes

- Actual Android020, LAN cookie missing while another authenticated alias remains:
  resume, cold start, and notification deep link all recovered authentication
  without a new pair request. Exact PC/proof identity unchanged; notification
  kept the root chat. `work/pairing-route-020-runtime.json`.
- Actual served UI/backend, owned visible WebView2 window: one owned pair request
  automatically opened its approval dialog; badge1 persisted after Back, clicking
  badge reopened the dialog, UI Reject resolved only that request and cleared the
  badge. Window closed, no pairing granted. This tests served app behavior in a
  real renderer, not the existing native Claudex window.
  `work/pairing-visible-020-runtime.json`.
- The new user requirement adds automatic discovery of an unknown new address
  belonging to the same paired PC. Android now queues candidates
  while recovery is busy, feeds setup discovery into the same-PC proof flow,
  and checks foreground connection health. Java checks pass. Owned Android
  instrumentation exercised actual Connections/CookieManager with real PC
  HMAC/auth: closed old origin, previously unremembered live candidate delivered
  while recovery was busy, automatic switch4982ms. Healthy current origin remained
  stable; canonical pairing/URL unchanged; no new pair requests. Test APK removed.
  This fixture used the same LAN host with a different port and an injected
  discovery callback; it does not claim a physical network switch or actual mDNS
  packet receipt. `work/new-network-020-runtime.json`.
  Hostname/name alone grants no identity.
- The setup list no longer adds a separate address option for the already-paired
  server ID. It still feeds the address into proof/recovery, keeps the saved PC
  row and automatic-reconnect status. Structural guard and Java checks passed;
  final debug and signed release APKs rebuilt. No new authentication shortcut.

## Full-message expansion

- Found that Xem thêm only unclamped the4000-character preview. Added an explicit
  lazy indexed read of the original visible message; initial preview/history and
  receipts remain bounded. User and assistant messages both support full read.
- Authenticated endpoint requires exact history version and source identity;
  rejects analysis/tool records, rewritten sources and oversized source lines.
  The same visible-message cleanup/redaction applies to the expanded response.
- UI shows loading/error/retry, caches only8 messages keyed by thread/version/
  sequence, and ignores detached stale responses. No eager full-content request.
- New API/UI tests and overview/detail regressions pass; final Windows build
  installed and smoke passed. Actual Android root history found the original
 95-line message by two history-scroll rounds. Xem thêm loaded its original text
  with spinner/disabled feedback:3935-character preview ->5771 visible characters,
  all95 lines and final sentence present, line94 visible. Collapse/re-expand used
  the cache without another request. Root visually reviewed the screenshot.
  `work/020-android-long-message-runtime.json; work/020-android-long-message.png`.

## Form and URL continuation, same version

PC UI/backend was rebuilt and installed after adding `form-fields.js`, format
validation and URL controls. Empty-profile frozen smoke passed. Source, installed
and HTTP-served bytes match for all six core UI assets
(`work/020-forms-installed-assets.json`). Android debug and signed release rebuilt;
debug updated in place on dedicated emulator5558. No physical phone was touched.

Owned Windows WebView2 fixtures exercised the actual response form renderer at
exact viewport411 and900: nested objects, repeatable arrays, nullable alternatives,
typed RFC format strings, false/zero/empty defaults. Invalid date was blocked
before the mock POST; valid values matched exact fixture responses. Horizontal
overflow and clipped controls were zero, and the submit controls were reachable
through the single outer scroll. These are synthetic request/response fixtures,
not original native approval proof (`work/form-runtime-020.json`). Root reviewed
the narrow screenshots. The existing four-path permission layout also passed.

After installation, actual served UI/backend navigation was rechecked without
mock fetch/data. Overview selection then Back restored the exact filters and
scroll419.82, and Settings Back removed just one layer
(`work/navigation-windows-020-runtime.json`). Earlier actual Android hardware Back
and notification route evidence is in `navigation-validation-020.md`.

The rebuilt helper SHA256
`85bb36546f6b23813b588a7f47a12f958b6ed67565e783fc4629c28357c731b4`
passed real-engine metadata/sandbox/auxiliary/upgrade probes and authenticated
capability endpoints. The packaged schema self-check passed. It advertises
extended forms and generic URL elicitation. It is staged separately, not the
current019 owner. The old helper, active registry and diagnostics were preserved.
No Codex restart was requested. New URL requests on019 are explicitly read-only;
ordinary custom forms within its existing subset keep their working controls.

Details: `native-form-coverage-020.md`, `url-elicitation-coverage-020.md`.

Android native opener QA also passed on5558: a real tap opened a non-sensitive
owned fixture in Chrome, with exact encoded path/query and non-WebView user agent;
no prefetch occurred. An unsafe-scheme tap stayed in Claudex. Paired identity and
pair requests stayed unchanged. This tests the opener route, not original native
URL consent delivery or real provider authentication
(`work/android-url-020-runtime.json`).

## Remaining limits after this continuation

The optional native `strictAutoReview` response now validates exact boolean/null
or omission, and native omitted scope is preserved. The staged helper advertises
the new capability; unsupported explicit fields fail before gateway operation
registration. Its frozen capability and all focused source suites pass. UI still
omits this field by default because public requests lack the private host mode
and feature-gate inputs; no new security choice is invented.

An actual multicast fixture sent21 DNS-SD response packets on emulator eth0 but
observed zero NSD queries/callbacks; this cellular/NAT topology did not establish
packet-to-discovery automatic switching. No discovery callback was injected in
that attempt. Synthetic services/cookies/APK were removed, canonical pairing and
cookie unchanged. Previous actual proof/auth following an injected discovery
callback remains a separate narrower result (`work/mdns-020-runtime.json`).

Older requirements, deleted-chat reconciliation and current bounded resource
measurements are indexed in `older-request-audit-2026-12-12.md`.

- All native security/approval categories are not independently proven in this
  root's Full-access/never policy. Original async reply proof is narrower.
- Titled multi-select needs the staged020 owner helper. No supported method
  transfers a pending019 engine request to a separate020 engine.
- Native Claude sender chip cannot be corrected/hidden through the installed
  host API. See `sender-collaboration-review-2026-12-12.md`.
- Original OPPO4G-hotspot physical topology has not been reproduced; the human
  authorized emulator validation instead. Do not ask repeatedly for the phone.
- Older native receipt, paste, quote, grouping, history and completion evidence
  is indexed in `validation-019-native.md` and the request audit. Do not relabel
  those older observations as retests of this build.

## Published update and legacy-page compatibility

Release v0.1.20 is public, with source c2f5c08, signed APK, Windows ZIP and checksums.
GitHub asset digests and a public APK download match local artifacts
(work/release020/published.json).

After release, the human still saw “latest”. Old loaded JS trusted the PC's
available flag. The installed PC compatibility fix now projects availability
for each native Android UA, without reloading those old pages or changing
access controls. Both old UA names return016->020 available=true; PC020 remains
false. Frozen smoke and updater tests pass. Source ce7c879 is on main; existing
release assets were not replaced. Evidence: work/update-compat/runtime.json.
The user subsequently confirmed installation succeeded. No direct OPPO version,
pairing or push readback has been performed after that confirmation.

An actual Windows WebView with016 UA showed020 and the public GitHub APK URL.
Actual020 Android emulator correctly reported latest. These are separate
measurements. The installed Agent parent route, old child history, Back and
original incoming Planka message were verified without sending agent input.
