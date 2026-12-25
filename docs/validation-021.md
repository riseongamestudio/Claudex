# Claudex 0.1.21 candidate validation

This candidate is not the active Codex Desktop Relay. The active 0.1.19 owner,
its configuration and the separate worker-event candidate stay unchanged until
Main sends its coordinated readiness checkpoint.

## Automation messages and per-chat tools

Both native heartbeat requests and assistant responses project their human text
with compact reminder metadata. The original role, source and receipt digest
are retained. Only the exact complete native envelopes are recognized; quoted,
fenced, malformed and unrelated XML remains literal. The existing cached feeds,
history, previews and lazy full-message path use the same projection.

Four original ABook records (two request/response pairs) passed the actual
Session.consume path, with matching response association and source digests.
The sanitized report is work/automation-original-projection.json. No private
prompt or message content is included in that report.

The chat header has Agent, Hẹn giờ and Yêu cầu Codex controls opening one panel.
The header new-chat control is removed; sidebar/welcome creation stays. API
request history moves off the transcript footer into its panel, including the
existing paging/account/token details. Actual pending questions stay inline.
Native timers are read only and scoped to the exact target_thread_id; prompts
and raw recurrence rules are never returned. Future dates are explicitly
calculated, rather than claiming access to the scheduler's execution ledger.

The actual source assets were rendered in an owned Windows WebView2 with a
read-only proxy to the live backend. At exact CSS widths 411 and 900, document
horizontal overflow was zero, all three controls/tabs fit, real API request
paging advanced and Back restored the original chat. The root's native timer
list was empty. Automation display/folding in this visual fixture was explicitly
synthetic; the original-record parser proof is separate.
Evidence: work/thread-tools-source-runtime.json and matching PNG files.

The frozen Windows backend/UI was then installed without replacing or restarting
the loaded 0.1.19 Desktop Relay. Its normal native-send capability remained
available. Installed ABook session/history APIs returned six original reminder
request/response rows without protocol tags. An owned Windows WebView displayed
the actual original assistant response under Nhắc lịch, with no raw XML and no
horizontal overflow. No test message/approval was sent by this display check.
Evidence: work/automation-installed-projection.json,
work/automation-installed-runtime.json and automation-installed-assistant.png.

## Attachment and question correctness

The browser receiver accepts one focused-composer native paste operation at a
time: UUID, exact selected chat/origin, 15-second lifetime, four images and
20 MiB total. Sequential base64 chunks are bounded to 64 KiB, with exact byte
counts. It never reads the clipboard or a URI itself. Paste/decoding shows a
preparing state and blocks Send until the attachment previews are ready. File
picker callbacks retain their original chat and reject stale selections.

Focused JS tests and independent review pass. Android gesture and native gallery
runtime results are recorded separately when measured; browser tests alone do
not prove the Android IME or clipboard gesture.

Native questions no longer invent an Other choice when isOther is false or
omitted. The independent asynchronous/free-text routes keep their actual free
text capability. Notification actions follow the same native-choice rule.

Agent-parent routes now admit images/files to the verified owning Desktop
parent. Upload IDs remain scoped to the selected child and ancestry is checked
before attachment preparation and again before dispatch. The receipt proves
parent admission, not execution by the child. Unknown delivery is not retried.
Focused backend/UI/transport tests and independent review pass; a live parent
attachment admission has now passed on this root's own existing child route.
The owning parent received the actual application-icon native image and the
text-file context; the file bytes match. The exact receipt names both parent
and child. No new child task was dispatched or claimed. An earlier intentionally
separate synthetic PNG fixture was unprocessable and is not counted as a usable
image proof. Evidence: work/parent-attachments-native021-valid.json.

## Updates

Windows and Android choose their latest uploaded valid assets independently.
Explicitly missing platform builds do not fall back to the other platform.
Legacy cache names are repaired, offline valid links retained and strict SemVer
comparison handles prereleases and build metadata. A generic Android browser
does not invent an installed native version. The APK staging script checks the
actual signed Android version/code against Gradle, independently of Windows.

Do not replace the existing v0.1.20 release assets. This candidate requires its
own versioned artifacts, checksums and source commit before public release.

## Final requested status layout and Android gesture checks

The later direct request supersedes the three-button external toolbar above.
There is now ONE Trạng thái header button, merging the old information icon.
Its single dialog contains Thông tin, Agent, Hẹn giờ and Yêu cầu tabs. Agent
uses the shared View options component with independent validated persisted
layout/density/sort/filter preferences and sibling-first tree ordering. Nested
options close before the Agent dialog on Back/Escape/backdrop, retaining focus
and scroll. Actual source WebView411/900 and regressions pass; screenshots and
measurements: work/status-agent-options-runtime.json.

Actual emulator5558 QA now passes native InputConnection commitContent, native
Ctrl+V clipboard URI and a real floating-menu Paste tap, each yielding an image
preview. The commitContent fixture directly invokes the actual InputConnection
with flags0; it does not claim a separate third-party IME grant-flag test.
One actual image-button tap opens the native inline grid in MainActivity;
selecting and confirming uses the standard file callback and yields a preview.
Native Back closes only the gallery; tapping the composer closes it and returns
to the keyboard. No messages/approvals were sent by this native preview QA.
Pairing was unchanged; test APK/cache/forward were removed.
Evidence: work/android-native-attachments-report.json,
work/android-native-gallery-focus-pass.json,
work/android-native-attachments-safe-checkpoint.json.

Final signed APK021/code22 was rebuilt after the Back fix; certificate remains
7da537215de5e2af1bfbaa0f91708fd3baa464dc832af17fba90368e5ff2d2a5.
SHA256: 0f3c75c572a5d0dd67424d44fc78fcdf8a587511b62ba8382d361488ae0079dc.
Frozen Windows021 smoke passes and final UI/backend is installed preserving
the loaded019 Relay. Public release and live worker gateway pilot remain
separate pending steps.

## Public release verified

v0.1.21 is public at the fixed RiseOn Claudex GitHub repository, tag target
dde0acdd994d99234aff3a967c6f420be7056055. GitHub asset digests match the signed
APK and packaged Windows ZIP. A fresh public APK download matches
0f3c75c572a5d0dd67424d44fc78fcdf8a587511b62ba8382d361488ae0079dc.
Windows ZIP SHA256: 0c60c4ff113a4d38e946c8088b11fc05d3aad4a6b348780be25ee969f5ceaf73.
ZIP integrity and embedded signed Android manifest match. Installed live updater
returns native Android020→021 available=true, legacy016→021 true, and native021
plus Windows021 available=false. Existing v020 asset digests remain unchanged.
Evidence: work/release021/artifacts.json, published-verification.json and
live-updater.json. Physical OPPO installation/readback remains unmeasured.
