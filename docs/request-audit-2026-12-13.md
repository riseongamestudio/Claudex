# Additional Claudex requests, 2026-12-13

These requests extend the existing completion audit; a release does not imply
that every row below is complete.

## Current release and restart policy

Windows and Android 0.1.39 are published.
The new relay passed the isolated native engine probe. Live activation and native readback passed on both Desktop builds.
Android acceptance uses the emulator as requested. See [current work](CURRENT-WORK.md).

Finish implementation, packaging, recovery testing and independent review
before contacting other sessions. If every other session is idle, do not wake
anyone for a checkpoint. Confirm the same terminal turns twice and check the
inventory again before closing. Starting Claudex, resuming a goal, an unexpected machine
restart or an earlier usage limit never authorizes waking another session.
Resume only the sessions explicitly paused by this coordinator for that
specific restart, once per verified original thread. Otherwise wait for a
direct user request to wake the specified sessions.
For active work, send exactly one checkpoint request per session in a single batch. Each session completes its active operation safely,
saves its checkpoint and stays paused until explicitly resumed. Checkpoints
have no expiry. Waiting for another session never releases an earlier one.
Do not send reminders, create recurring polling turns or request the same
checkpoint again. A withdrawal or conflicting new work prevents closing.

Use scripts/restart_checkpoints.py to reserve the batch once and record only
verified receipts from the exact target sessions. Check the sealed records
again before permitting the registered restart. A limit on an individual
process operation must never invalidate a saved peer checkpoint. On recovery,
verify the new Desktop process and relay, then resume each held session once.
Historical acknowledgments belong to their original run only.

## New requests from the phone after031 installation

| Requirement | Active implementation and acceptance |
|---|---|
| Real agent names, no `/root/...` implementation paths | Exact native ancestry UUID to real nickname; parent/root author resolves to actual owning-chat title. Remove path subtitles from Agent layouts; preserve exact routing internally. |
| Parent routing box wastes composer space | One compact parent link, with stop action in Status instead of a persistent explanatory box. No claim that parent admission proves child delivery. |
| Collaborator preview only two lines; toggle costs no extra row | Shared two-line folded body and header chevron, retaining accessible expansion and full text. |
| Request history cannot scroll and needs horizontal dragging | Bounded Status dialog with independent vertical content scrolling; phone request rows reflow with full expandable details and reachable paging. |
| Accounts lack reset countdowns and sort choices | Independent5h/week reset clocks, absolute reset details, remaining/reset ascending/descending sorts and honest unknown/unlimited states. |
| Account cards/list look alike; table poor on phones | Distinct tile/list/table presentations, responsive phone rows without horizontal table panning. |
| Each account needs its own request history | Authenticated exact account-key endpoint, independent history panel with the same sanitized request fields and paging as chat history. No email inference. |
| Every dialog closes from its backdrop | Uniform outside-only pointer dismissal, inside/drag protection, Escape and focus restoration; retain unsaved goal drafts. Audit context/goal, account history, Status, settings and image viewer. |
| `/compact` and `/goal` were examples, not the entire command list | Searchable command registry based on actual installed Codex protocol and client commands, with genuine RPC/panel routes, descriptions, arguments and busy rules; no fake text fallback. Public installed protocol inventory includes model/settings, plan, permission profiles, rename/archive/fork/resume, review, agents, hooks/skills/plugins/apps/MCP and usage. |
| Chat and agent message headers must look symmetric | Same header component: `Chat · name` and `Agent · name`, with identical font/gaps/link/toggle positioning; preserve real provenance/direction. |

| Requirement | Current work and acceptance needed |
|---|---|
| Agent messages fold and their author names open the correct agent, like chat messages | Candidate renderer + exact native ancestry UUID enrichment; verify both readonly and owned-controller routes, long/lazy text, no guessed path→UUID links. |
| Sent chat/agent messages appear in the sender's conversation too | Candidate authoritative native MCP/collaboration call-and-result projection; exact text/order/owner, accepted/submitted/failed/uncertain state, cache migration and full historical expansion. No JavaScript-string execution inference. |
| Received messages from other chats appear on the right with user messages | Candidate shared input/prompt alignment; preserve collaborator identity instead of changing the source to human. Include owned-controller renderer. |
| Timer-triggered input also appears on the right | Candidate authoritative automation request/input alignment. Assistant responses retain their actual role and timing-source label. |
| Center attached images horizontally inside their message bubble | Candidate shared/controller image-row alignment; verify image+text, multiple images, portrait/landscape and loaded/zoom states. |
| Expanding an image-view command displays its image inside | Candidate authenticated, exact native call/output-bound embedded-image endpoint + lazy thumbnail/zoom/error state. Images come from original native tool-output bytes, including after source file removal/overwrite; no arbitrary current-file endpoint or JavaScript-source inference. |
| All command types have consistent icons, not only writing | Candidate shared SVG icon mapping, collapsed and expanded command/group rows; validate all action kinds and unknown fallback. |
| Model, effort, context button, real slash commands and goal operations | Active native integration described in [chat controls](chat-controls-implementation-031.md); live reads verified on 036, with isolated write tests. |

Adjacent proactive source work preserves active forms during background session
revalidation. The exact unpair/late-status and401 generation races are regression
tested. This work is included in installed033. The 036 relay subsequently passed live model, goal and command reads.
Write tests used an isolated engine to preserve active sessions.

## Subsequent032 requests and concrete acceptance

| Requirement | Candidate behavior and remaining verification |
|---|---|
| One primary Send/Stop/Continue button, including empty disabled state | Real interrupted-turn eligibility and native empty-input continuation; active draft sends, active empty stops, idle empty disables. Quote-only drafts never trigger Continue. No fabricated continuation text or automatic write retry. |
| Incoming collaboration aligns right without human bubble formatting | Direction controls alignment only; dedicated Chat/Agent identity and unfilled body remain distinct. |
| No duplicate send-tool row for an already projected outgoing message | Suppress only exact successful direct tool ID in the same owner; mixed exec, failed, pending and unmatched operations remain visible. |
| Expanded messages are not nested scrollports; real scrollports need indicators | Free-flow expanded content; bounded dialogs/results/request panels retain visible overflow indicators. |
| Expanded file changes show red/green diff instead of escaped wrapper source | Recorded static native/wrapped patches become per-file additions/deletions/context. Mixed commands decode separately. Source is retained in a secondary closed fold. Missing deleted content is explicit. Strings/comments/dynamic source never execute. |
| Search within chat | Indexed whole visible-history search, stable append boundary, occurrence navigation/highlight and old-context jump. Exact thread/history and cancellation fences; no private analysis or transport-header search. Current implementation rescans history per query/page; client abort does not cancel the server scan. |

032 verification is split into source regression, model-free isolated engine
roundtrips, actual offline Android fixture and installed/public release checks.
Native Plan mode verification found and corrected a real readback mismatch:
mode selection uses native built-in instructions and accepts native expansion
of the null request. The rebuilt frozen helper passed actual isolated Plan and
Default roundtrips, model/effort/rights readback, catalog/rename and no-inference
checks. The later 036 activation check used read-only calls on the live Desktop owner.
