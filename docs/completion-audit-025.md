# Cockdex 0.1.25 completion audit

This supersedes the current-status wording in the older024/020/019 audits,
while preserving the original version and scope of each recorded measurement.
The overall user goal is still active. Published025 is not an assertion that
every environment, native approval type or provider is supported.

New messaging, command-image/icon and native chat-control requirements from
2026-12-13 are tracked in [the additional request audit](request-audit-2026-12-13.md).
They extend this scope and are not closed by the earlier release evidence.

## Published and installed

[v0.1.25](https://github.com/riseongamestudio/Cockdex/releases/tag/v0.1.25)
contains Windows025 and signed Android025/code26, source tag
`b8021b10d907aa5eb40df05b83fd519572d18e01`. All three assets were downloaded
without credentials and their SHA256 digests matched. Legacy016/023 Android
update requests offer025; an actual023 app update-button tap displayed the
025 offer. The signed023-to025 upgrade on owned API34 retained pairing.

The public backend is installed on this PC. Native phone messaging and original
async answers work after the coordinated lifecycle025 Relay reopen. The final
backend-only update preserved eight protected worker/Relay/identity hashes and
did not restart Codex. Optional worker-host ingress remains OFF.

Subsequent [Windows026](https://github.com/riseongamestudio/Cockdex/releases/tag/v0.1.26)
is also published, installed and independently downloaded/hash-verified. Android
stays025; the actual update API selects both platforms independently.026 contains
the two subsequent presentation fixes described below without replacing the
live Relay or independent worker binaries.

Evidence: `work/release025-public/public-verified.json`,
`work/release025-final/installed.json`,
`work/lifecycle-helper-025/live-owner-verified.json`, and
`work/api34-ui-025/final-ui-gates-result.json`.

## Requirement reconciliation

| Requests | Result and exact remaining boundary |
|---|---|
| G01–G04, G32: image/file attachments, paste, gallery, first-cell camera, image preview, no arbitrary count cap | Native Android and Windows original transport proofs,23-file Explorer paste, gallery/camera/viewer and image-menu stages remain valid at their recorded019/023 versions. Total-byte/body limits reject rather than silently shorten batches. Do not reopen these as unimplemented features. Large libraries and every OEM/IME retain measurement limits. |
| G05: complete original answers/Accept, choices/defaults, full/fold question, acknowledgment | New025 API34 returned all nine original answers after one physical Submit; long content and selected-answer anchoring were observed. Only available original async requests were exercised. Command/file/network/custom consent categories cannot be manufactured under the current `never` policy/toolset; schema fixtures do not close that runtime matrix. |
| G06, G10/G11, G13: direct phone user identity, one-tap Send above IME, Enter newline, stable delivery/outbox |025 one physical Send while IME was visible produced one original root user item. Older Enter/newline, long-composer, reconciliation and selected-chat-outside-filter proofs remain recorded. No fallback through Fish Sort is used when native send is unavailable. |
| G07/G16: Claude identity and valid cross-chat collaboration |024 actual native UI showed verified historical Claude author separately from transport chat, preserving original text hashes. Automatic future-send publication still needs a real eligible Claude desktop session. Codex's native sender chip has no supported replacement API. Generic text alone never authenticates an author; standing user authorization and mandatory tool approvals stay intact. |
| G08/G09: one thought/execute/write group; one-line collapsed command | Implemented, historical native/viewport proof and regression coverage retained. Native agent reports remain separate incoming collaboration, rather than user messages or model thought. |
| G12/G23: question/completion notification preferences, PC default OFF/phone ON; failures must not report success | Preference persistence and actual Android/Windows toggles passed historically. Original successful completion-to-phone was measured at3288ms.025 projects genuine usage-limit errors and distinct failed/cancelled/blocked status; UI readback exists. Exact invalid-completion withdrawal and no-success-on-error have focused fixtures, not a newly measured Android failure-notification lifecycle. |
| G14/G24: same paired PC after restart/new address |025 signed upgrade and actual network-loss/Retry retained pairing. Stable identity, aliases and HMAC discovery proofs remain valid. Disabling then restoring the same emulator network does not establish changed-PC-address, physical hotspot or OEM topology recovery. |
| G15: excerpt reply | Original native Android quote-reply reached this root. Existing selection/quote display and reconciliation proof retained. |
| G17: authorized tool cleanup, no default Explorer workaround | Exact requested obsolete Firebase/backup cleanup was completed by narrower PowerShell operations in024. Tool-review rejection is distinct from NTFS and must not be bypassed. New temporary025 install rollback copies were verified and removed after successful installation. |
| G18/G21/G29: history auto-load, orphan results, accurate running/finished state | Older real history and byte-exact orphan-result proof retained.023 fixed a genuine oversized terminal result retaining a false running label;025 now distinguishes terminal failures. Native request/cache migrations do not reset original chat history. |
| G19/G20: visible pairing request/action buttons; startup/tray preference and responsiveness | Actual pairing toast actions/visible pending UI and startup settings exist. Normal saved tray-only launches suppress renderer creation; explicit tray Open/deeplink remains visible. Native icon removal before cleanup was measured in an isolated harness; that run had already closed its renderer, so it does not establish open-window exit feedback. See the post025 source work below. |
| G22: retain requirements after compact/restart | Original613-record audit, later G26–G34 entries and this refreshed matrix remain tracked. Operational continuity is private, outside release inputs. No stale READY or restart instruction is reused. |
| G25: exact Back destination/filter/scroll and coherent navigation | Historical Android/Windows navigation and025 actual API34 Back-to-list/filters passed. Native Retry recovers authenticated base origin; same-origin fragment preservation and late callback ordering have focused JVM tests only. |
| G26: correct update discovery and distribution | Public025 asset/hash/legacy API plus actual023 button offer passed. Root installed the real public PC backend. Physical OPPO025 installation is not asserted from emulator or API evidence. |
| G27/G33/G34: one Status panel; agents, view/sort/operations, timers, requests | Shared view/sort/filter and parent-routed Send/Stop were implemented and actually exercised. Status header consolidation is installed. A later actual025 API34 navigation to ABook Status→Timers displayed two real existing schedules without creating/changing timers; the earlier empty-panel capture is no longer the only UI evidence. Dates remain calculated schedule metadata, not proof of execution. Automation request/answer content projection has separate original-record proof. |
| G28/G30 and ordinary long messages: named/folded incoming text; no hidden lost user content | Actual incoming history expansion and safe exact transport labels passed. Long ordinary user/assistant/quote content has lazy-full-message fixture coverage; it is not closed solely by an incoming-collaborator screenshot. Native agent header presentation is improved in the post025 candidate below. |
| G31: genuine registered CLI callback, active delivery, idle wake, durable UUID/receipts | Earlier actual active/idle and same-WAL lifecycle pilots remain historical facts. Current provider replay is incompatible and optional ingress is OFF. Experimental semantic context APIs alone do not establish compatible active/idle admission. Preserve WAL/registrations/uncertain receipts; no replay, retarget, invented namespace or human disguise. Current compatibility gates are explicit at the top of both worker runbooks. |

Earlier quota colors/factor7, account filters, renaming/cloud migration, icon,
notification action buttons and broad design/performance work remain in
[the older full audit](completion-audit-024.md). Their historical scope is not
expanded by this document. Original Main recovered and its replacement fork
was deleted by the supported operation; current working paths and20 original
attachments were preserved. Recovery did not establish a causal history/account
repair, so no such repair is claimed.

## Confirmed issues and post025 source work

- **Gray presentation:** API36.1/provider159 can lose pixels even in a separate
  minimal static WebView. API34/provider113 success does not close this defect.
  Diagnostic layer comparisons do not justify shipping software rendering.
- **Worker provider compatibility:** current optional ingress stays disabled;
  the capture-only CLI remains usable independently of native dispatch.
- **Visible-window exit:** source review found the existing renderer can remain
  visible while backend shutdown waits, despite immediate tray-icon removal.
  The narrow026 source fix passed focused cancel/error/IPC tests and independent
  review. An isolated real WebView2 run hid a loading document before simulated
  two-second cleanup and restored the same process/draft without reloading.
  The published026 binary contains this fix;025 is retained unchanged.
- **Native agent report presentation:** a post025 renderer change removes only
  an exact engine envelope matching current native author/recipient metadata.
  It keeps raw records and actual payload unchanged. Independent review caught
  and resolved stale provenance surviving full-message cache withdrawal. This
  change is in public026 and now also has actual API34 direct-chat observation:
  genuine MESSAGE/FINAL bodies appear beneath the native agent label without
  the redundant envelope. A physical expand and transcript swipe exposed the
  exact FINAL body ending; raw native source identity/digests were bound in the
  receipt. A collapse tap did not produce a confirmed collapsed screenshot, so
  runtime collapse is not claimed from that sequence. Local evidence:
  `work/native-agent026-readback/result.json`.

### Later native collapse verification (2026-12-13)

A separate physical-input trial on the same owned API34 device confirmed the
exact403-character native FINAL report can expand and collapse. After one tap
on its visible **Thu gọn**, a later scroll re-exposed the same report as a
three-line preview with **Xem thêm**. Independent readonly image review agreed.
This supersedes the earlier unconfirmed functional-collapse gate, while keeping
the original trial and its result intact. Evidence and image digests:
`work/native-collapse026/result.json`.

The400ms frame still looks expanded and the3s frame has the target outside the
viewport. Neither establishes subsecond responsiveness. Persistence is confirmed
only through waiting/scrolling within the same live view, not reload/relaunch.
No production change, message send, question answer or device restart was needed.

### Proactive shared-interface review (published027)

Source/DOM review found two additional reproducible interaction defects beyond
the original reported cases: clicking the inner padding of Settings/Status
dismissed the dialog, and a remembered portrait-height maximum could mislabel
a focused landscape viewport as an open keyboard. The027 release distinguishes
backdrop coordinates from dialog padding and resets keyboard baselines for new
layout widths/orientations. Regression cases include split resize-event ordering,
retained focus, actual same-layout IME shrink/close and dialog focus restoration.
These are source-level behavior checks; they do not measure every OEM's resize
ordering or compositor timing. [Windows027](https://github.com/riseongamestudio/Cockdex/releases/tag/v0.1.27)
is published, installed and independently downloaded/hash-verified. Its actual
served shell matches the reviewed source. The installed native-send capability
and eight independent helper/identity hashes were preserved without restarting
Codex. Android stays025; old016 still receives the025 offer. Evidence:
`work/release027-public/{installed,public-verified,validation-summary}.json`.

An actual027 shared-page load in Android025 on owned API34 retained Settings
after a tap within its inner padding. The one exterior tap still showed Settings
about1.3seconds later; it was absent only after subsequent navigation, so that
trial does not establish immediate exterior-close timing. Status was not tested
natively in this bounded trial. Both dialog variants still have focused DOM
regressions and independent source review. Evidence: `work/native-dialog027/`.

### Shared transcript performance (028)

A further proactive audit reproduced repeated unchanged attributes and live DOM
collection indexing during transcript reconciliation. The028 delta avoids those
writes/indexing and skips unused transcript geometry only for a bottom-following
update without prepend or an anchored question. Reading/prepending history and
question anchoring keep the exact linear fallback; hidden units prevent assuming
a globally monotonic geometry sequence. Loaded history is not reduced.

Focused tests preserve all5,000 loaded units with zero unchanged DOM mutations,
zero unit rectangle reads on the bottom-follow fast path, keyed node ordering,
focus/selection and the12 existing pending-question scenarios. Independent review
also compared605 old/new reconciliation combinations without order differences.
These are host/JSDOM measurements, not Android input-to-paint latency evidence.
Native video/trace was not run because the proposed diagnostic's guest-process
ownership and clock correlation were not yet adequate; both peer slots were
released before any recording/trace started.

[Windows028](https://github.com/riseongamestudio/Cockdex/releases/tag/v0.1.28)
is published and installed; the served index matches the reviewed source.
All21 UI suites, focused pending-question/full-message cases, frozen backend
and isolated native WebView2 checks passed. Unauthenticated public downloads
matched both asset digests and the updater selects Windows028/Android025
independently. Eight independent Relay/helper/identity files were unchanged;
Codex was not restarted. The verified temporary install rollback was removed.
Evidence: `work/release028-public/{installed,public-verified,validation-summary}.json`.

### Native Settings follow-up: functional result and delayed visibility

Two later trials each used exactly one physical tap and then only sequential
native screenshots: opening Settings from the drawer and closing it by tapping
outside. Both intended results appeared without any later navigation input.
Independent review verified all40 screenshot digests and the transition frames.
This closes the earlier ambiguous Settings exterior-close functional observation
for this bounded case; it does not establish immediate responsiveness.

Relative to host tap-command start, conservative observed capture brackets are
3091–3654ms for opening and3046–3746ms for closing. The44/70ms ADB command returns
are not guest dispatch timestamps. Sequential captures add load and do not
separate event handling, JavaScript, rendering, composition or capture delay.
The shared shell matches027/028; the original loaded index version was not
observed, so these samples are not a028 performance acceptance comparison.
Evidence: `work/native-input028-summary.json` and both original case directories.

An independent native/static-Web test subsequently observed both intended color
changes by about0.53s in one trial, with separate guest callback/rAF clocks and
28 hash-verified captures. This narrows the latency investigation without proving
the production-page cause. The unique test package was removed and production
APK hash preserved. Full methodology, excluded attempt and clock limitations:
[Android input investigation](android-input-latency-028.md).

Physical/OEM push, changed network topology, physical tray compositor timing,
available original approval variants, timer execution state and automatic
future Claude publication remain explicit verification boundaries. They are not
all confirmed product failures or reasons to restart working chats.

The actual production page was subsequently observed through a separate,
same-certificate test-only instrumentation package, without replacing025 or
patching app handlers/styles. Completed200ms and6000ms observation trials saw
Settings state change by click bubble within85.3/75.8ms; native screenshots first
showed the changed dialog at787–1028/915–1220ms. These use separate clocks and
are not a JS-to-pixel calculation. Both trials confirmed owned-hook cleanup,
unique test removal and unchanged production/older-test APK hashes. A prior
offscreen-target attempt was excluded, and HOME after instrumentation finish
was not classified as a product crash. Different live DOM/load and probe effects
prevent a causal or general latency claim. The original3–4s observation remains
unresolved; no speculative renderer fix or new Android release is claimed.
Methodology, exact limits and artifacts are in the input investigation above.

### Navigation and shared options (029)

[Windows029](https://github.com/riseongamestudio/Cockdex/releases/tag/v0.1.29)
is public and installed with Android remaining025. Unchanged overlay close no
longer renders its underlying page; mobile saved-split uses a full-page chat and
Back to its original overview, retaining the desktop preference. Shared phone
view/options controls are readable; sort/density/filter controls remain in one
sheet. Effective scrollport and hidden-detail-fetch corrections have dedicated
regressions. Independent review caught and resolved a refresh scrollport mismatch
and a hidden selected-option restoration case before publication.

All22 npm suites, focused navigation/catalog/updater checks, two real WebView2
geometry suites, frozen backend and isolated GUI checks passed. Ordinary API34
native screenshots confirm actual conversation→Back→overview and options close,
with no redundant welcome panel or truncated toolbar labels. This is separate
from unresolved latency, gray-provider and worker compatibility boundaries.
Public downloads/hash verification, installed native-send capability and eight
protected helper/identity hashes passed without restarting Codex. Details:
[navigation and options verification](navigation-options-029.md).

### Agent polling, metadata and empty states (030)

[Windows030](https://github.com/riseongamestudio/Cockdex/releases/tag/v0.1.30)
is public and installed. An independently reproduced source defect polled the
Agent endpoint every five seconds while Status was closed. Requests now run
only while its Agent tab is visible; close, another tab, hidden document and
selection changes abort and generation-fence the request and timer. Lifecycle
fixtures cover zero closed requests, visible refresh/reopen, expired ticks and
stale replies unable to contaminate the current view/cache. This is a concrete
request-count/behavior improvement, not a measured battery or latency claim.

Review found that removing the hidden fetch exposed an indexed child whose
missing parent metadata masked newly loaded detail. The corrected parent
projection accepts valid same-ID metadata/detail/catalog candidates and rejects
self/foreign/stale selection parents. Existing parent navigation is retained
without inventing a controller field that its schema does not provide.
Filtered-empty sidebar text now distinguishes loading, genuinely empty data
and no filter matches, preserving its stable DOM node.

All22 npm suites, focused lifecycle/parent regressions, updater, frozen backend
and isolated GUI passed. Public unauthenticated downloads matched SHA256 and
the installed updater keeps Android025 independent from Windows030. Eight
helper/identity hashes and native human-send capability were preserved; Codex
was not restarted. This release does not close gray rendering, genuine worker
provider compatibility or physical/OEM/network verification boundaries.

The separate Window/composed-tile diagnostic completed one healthy sample
without its conditional visual-state intervention; it did not reproduce the
earlier3–4s delay or identify a fix. Its numeric-only evidence, clock intervals,
pending/thread retirement limits and source are in the input investigation.
