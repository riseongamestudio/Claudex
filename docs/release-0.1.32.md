# Cockdex 0.1.32 candidate

This candidate improves the conversation, account and native command interfaces.
Installation, native helper activation and public release remain separate checks.

- File edits expand into per-file red/green changes. Wrapped scripts decode their
  recorded static patch/command arguments; original tool data remains available.
  Missing original deleted-file bytes are explicitly reported, never invented.
- Search covers the selected chat's indexed visible history, including older and
  long messages, with occurrence navigation, safe highlighting and a stable search
  snapshot while new messages arrive. Closing or changing search cancels a pending jump.
- Incoming chat/agent messages use consistent names, right alignment without a human
  bubble, two-line previews and header expansion. Exact projected sends replace
  duplicate direct tool rows; mixed or failed calls remain visible.
- Status requests scroll vertically and reflow on phones. Agent names replace
  internal paths. Parent-route controls are compact, with Stop inside Status.
- Accounts have reset countdowns, quota/reset sorting, distinct views and exact
  account request history. Unknown limits/reset times remain explicit.
- The command palette searches real supported commands and explains unavailable
  commands. Native rename, mode, permission profile, review and archive use explicit
  selected-chat actions and durable UUID receipts; there is no ordinary-prompt fallback.
- One primary composer button presents disabled Send, Send, Stop or native Continue
  according to current state. Continue sends an empty supported native turn only
  for an eligible interrupted/retryable turn, never fabricated continuation text.

Native command/model/goal controls require the matching helper to be activated in
a coordinated Desktop reload. Acknowledged writes do not prove completion or
receipt by a human. The native Continue API has no atomic compare-and-swap with
another Desktop action; fresh checks and no automatic resend bound that race.

The Android package remains 0.1.25; these conversation pages are served by the PC.
This does not claim that the separately recorded Android frame/latency issues or
all older outstanding tasks have been resolved.
