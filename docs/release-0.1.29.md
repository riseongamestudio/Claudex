# Cockdex 0.1.29 — mobile navigation and shared options

Windows backend and shared interface update. Android remains0.1.25/code26;
the phone receives the shared interface from its paired PC.

- Closing Settings or another unchanged overlay preserves the page already
  underneath it, instead of rendering the full page and conversation again.
  Actual route/filter changes still restore their saved page, scroll and drafts.
- On a phone, All Sessions opens a selected conversation as a full page; Back
  returns to its list. A saved desktop split view no longer stacks an empty,
  oversized welcome panel below the phone's session list. Desktop split view
  remains available and its saved preference is retained.
- Shared phone toolbars show a readable view selector and one “Tùy chọn” action.
  Sorting, density and filters stay together in that sheet, with the same
  controls and values on sessions, agents and accounts. Desktop retains its
  inline controls.

Navigation and geometry checks are separate from latency diagnosis. Test-only
passive observations on the actual production page did not identify the earlier
3–4s delay; this release does not claim to fix that unresolved cause. No Relay,
worker WAL, chat-history or pairing migration is included. Codex need not restart.
