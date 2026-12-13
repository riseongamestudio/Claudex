# Additional Cockdex requests, 2026-12-13

These requests extend the existing completion audit; a release does not imply
that every row below is complete.

| Requirement | Current work and acceptance needed |
|---|---|
| Agent messages fold and their author names open the correct agent, like chat messages | Candidate renderer + exact native ancestry UUID enrichment; verify both readonly and owned-controller routes, long/lazy text, no guessed path→UUID links. |
| Sent chat/agent messages appear in the sender's conversation too | Candidate authoritative native MCP/collaboration call-and-result projection; exact text/order/owner, accepted/submitted/failed/uncertain state, cache migration and full historical expansion. No JavaScript-string execution inference. |
| Received messages from other chats appear on the right with user messages | Candidate shared input/prompt alignment; preserve collaborator identity instead of changing the source to human. Include owned-controller renderer. |
| Timer-triggered input also appears on the right | Candidate authoritative automation request/input alignment. Assistant responses retain their actual role and timing-source label. |
| Center attached images horizontally inside their message bubble | Candidate shared/controller image-row alignment; verify image+text, multiple images, portrait/landscape and loaded/zoom states. |
| Expanding an image-view command displays its image inside | Candidate authenticated, exact native call/output-bound embedded-image endpoint + lazy thumbnail/zoom/error state. Images come from original native tool-output bytes, including after source file removal/overwrite; no arbitrary current-file endpoint or JavaScript-source inference. |
| All command types have consistent icons, not only writing | Candidate shared SVG icon mapping, collapsed and expanded command/group rows; validate all action kinds and unknown fallback. |
| Model, effort, context button, real slash commands and goal operations | Active native integration described in [chat controls](chat-controls-implementation-031.md); unactivated source candidate, no runtime acceptance yet. |

Adjacent proactive source work preserves active forms during background session
revalidation. The exact unpair/late-status and401 generation races are now
regression tested; frontend messaging integration is building on that frozen
candidate. Current installed release remains030; these later candidates have
not been claimed installed.
