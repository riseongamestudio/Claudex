# Claudex 0.1.30 — stop hidden Agent refreshes

Windows backend/shared interface update; Android remains0.1.25/code26.

- Fetch and refresh the Agent list only while its Status tab is visible.
  Closing Status, selecting another tab, hiding the app or changing chats aborts
  pending work and stops its five-second polling. Reopening refreshes it.
- Ignore late replies from a cancelled view or an earlier selection. Keep parent
  navigation from verified same-chat detail/catalog metadata; an indexed entry
  missing parent data no longer masks freshly loaded child detail.
- Distinguish a genuinely empty chat list, loading and no matches for the
  selected filters. An empty filtered view no longer claims no chats exist.

Focused lifecycle/race tests exercise request counts, cancellation, stale-cache
isolation, parent navigation and stable empty-state nodes. These are source
resource/behavior checks, not a measured phone battery or latency improvement.
No Relay, worker WAL, chat-history or pairing migration; Codex need not restart.
