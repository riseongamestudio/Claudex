# Claudex 0.1.23 verification

Release0.1.23 is public and installed on PC. The overall goal remains
active. This record separates component fixtures, native runtime and remaining
checks; older dated audits are historical, and CURRENT-WORK.md is authoritative.

## Interface and performance

- Shared surfaces, text, semantic status colours, spacing, radii, SVG icons,
  focus, disabled/busy and reduced-motion behaviour now cover the actual shell,
  conversations, forms, agents, accounts and settings. Phone primary controls
  have 44px targets and conversation/form text is 16px. Expanded questions do
  not repeat their collapsed title. Dialog headings/tabs remain available with
  one bounded content scroll. New mobile account preferences start in list view;
  saved choices remain authoritative. See design-system-023.md.
- Forty real component-DOM screenshots at 360/411/900/1280 passed viewport and
  wrapping checks. Data/HTTP responses in this capture fixture are synthetic;
  these are not native approval or Android keyboard proofs.
- Actual same-emulator visible-chat observation: eight catalogue requests and
  about 1.59 MB in the baseline interval became one request and about 199 KB
  after the scheduler change. Selected transcript polling remained separate
  (three requests), as did pending-control polling (eight/nine requests).
  Reload-ready observations were 2.47s before and 1.50s after. These bounded
  instrumented emulator observations are not sustained battery or universal
  frame-time claims. Instrumented CPU fell only about 13%, with emulator noise.
- The native gallery uses vector camera/close/check/overflow icons, a compact
  consistent palette, aligned controls and 44dp touch targets. The camera remains
  the first grid tile; selection, preview and request ownership are preserved.
  Android source review and actual settled gallery capture passed; composer
  controls and header remained fully visible after the native resize settled.
  See uiux-performance-023.md and work/uiux-native-gallery-settled-023.json.
- Actual debug Android023/code24 then answered the original asynchronous call
  `call_2500c37cba52498a9da706cd5237193c` with physical option and submit taps.
  One POST200/submitted response was followed by the exact original tool reply
  in root, and only then removal of the question. Long text/path/choices wrapped
  without horizontal overflow and retained the outer transcript scroll. Pairing
  survived and the test package was removed. This is debug runtime evidence,
  separate from the signed release assembly/signature/lint check.
  work/native-question023-after-reload-runtime.json.

## Correctness changes

- Windows CF_HDROP clipboard reads the entire file count instead of silently
  taking eight files. A bad/missing/directory or oversized batch fails explicitly
  without adding a shortened prefix. Actual Explorer Ctrl+C and source native
  clipboard read received all 23 owned files with exact bytes. Actual installed
  Ctrl+V, physical Send and the original root user message then passed with all
  23 exact files, one native user item and a cleared composer. Evidence:
  work/windows-23-paste-native-023.json.
- Exact executor source=exec takes priority over an inherited Desktop launch
  label in session summaries, filters and cold-resume metadata.
- Stable incomplete JSONL EOF no longer leaves every view in initial loading or
  repeatedly rereads unchanged bytes. Complete records are display-ready while
  the partial record offset/split UTF-8 remain intact for the writer's next append.
- Agent Stop explicitly requests the verified parent to use its collaboration
  tool; receipt says parent admission only, not child stopped. An uncertain Stop
  retains its no-replay guard while releasing the ordinary composer and draft.
  Parent route/attachments/uncertainty suites passed. Separate actual Windows
  parent admission→supported followup→child ACK and parent admission→supported
  targeted interrupt→observed interrupted state passed on an owned disposable
  wait, preserving the draft. See work/agent-parent-operations-native-023.json.
- Large native tool outputs no longer leave their exact completed command
  pending merely because a base64 image exceeds the 2MiB content bound. A bounded
  header, streaming JSON validator and restricted trailer projection retain the
  terminal call ID and an explicit omitted-content marker. Malformed, ambiguous,
  duplicate and incomplete records remain untrusted. History/full-call projection
  and targeted legacy-cache invalidation use the same semantics. A real FishSort
  call was diagnosed from its actual 2,180,886-byte original terminal record;
  after targeted cache replay, installed readback reached data_ready=true and
  pending_calls=[] while the chat correctly remained running on other work.
  work/023-final-installed-readback.json. See oversized-tool-terminal-023.md.
- Submitted answers keep busy/locked state beyond the18-second informational
  threshold, with neutral waiting text. A timer no longer suggests failed delivery
  or resend. Actual native uncertainty still has a distinct no-replay warning;
  authoritative resolution removes the form. The delayed-ack regression covers
  both states and exactly one POST.

## Checks so far

- 93 Python source suites and 32 JavaScript suites passed in the integrated final
  run. Independent review found and verified the parent-Stop composer fix.
- Windows frozen backend, GUI, discovery and worker smokes passed. Actual022
  authenticated quit returned0 after launcher/backend exit;023 was copied in
  place, preserving the exact active Relay binary, registry and computer identity.
  Native original-root send capability remained available without Codex restart.
  work/windows-023-install.json. Retired022/023 installation backups were then
  inspected and removed; work/retired-install-cleanup-023.json.
- Packaged023 CLI hidden-process status/shutdown passed twice on the same private
  WAL, with distinct exact owner IDs, verified actual process exit and clean
  descriptor removal. No worker/event/model was created by this lifecycle test.
  work/gateway-frozen-lifecycle-023.json.
- Signed Android 0.1.23/code24 assembleRelease and lintRelease passed. Signing
  certificate remains 7da537215de5e2af1bfbaa0f91708fd3baa464dc832af17fba90368e5ff2d2a5.
  APK digest: 06b4d396b26a5ce5b986f5d4f0fdce7783e9a50828869d4aeb5eaeb4654ec540.
  No lint baseline/suppression was added for the two corrected Typeface constants.
- Worker live active, separately idle-after-final, and same-WAL gateway restart
  measurements are recorded in worker-runbook.md. Pilot registrations were
  revoked and its own foreground process stopped; descriptors were removed,
  process absence checked, database/receipts preserved. Desktop/Relay untouched.

## Outstanding boundaries

Do not claim that Codex's native sender chip can be renamed by Claudex, that every
native approval type has actual phone-to-original-decision coverage, or that a
local packet fixture proves a physical hotspot topology. Archived-session
transition and current tray feedback timing still need bounded actual evidence.
Public APK download/hash and updater readback passed: Android016/020/021/022
see023, Android023 and Windows023 report current; prior022 hashes unchanged.
Public source86a8fcc, ZIP19da2666… and APK06b4d396… match local final artifacts.
work/release023/live-updater.json. A read-only observation
of an already archived native session found no target warning and no live card;
this snapshot does not prove the original archive transition or its absence cause.
