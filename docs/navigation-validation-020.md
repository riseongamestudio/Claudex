# Navigation correction in Claudex 0.1.20

User requirement: opening a chat from All sessions and pressing Back must return
to that exact list, preserving scroll/filter/view state. Navigation should also
be coherent across settings, chat info, drawers, image viewer, pairing/new-chat
dialogs and notification deep links.

## Reproduced baseline

Actual dedicated Android emulator5558, installed020, real app/data:
All sessions, sourceCLI, wall view, medium density, scroll120 -> clicked a visible
real card -> chat page. Android KEYCODE_BACK then returned to NexusLauncher HOME,
not All sessions. The page had not recorded the selection in its URL/history.
Read-only UI interactions, no messages, answers or pairing changes.
`work/020-navigation-baseline-overview.json` and
`work/020-navigation-baseline-open-card.json` record the UI state.

## Installed implementation

- Browser history entries own routes and outgoing view/filter/scroll snapshots.
- Overlays close one level before page navigation; deep links have an All sessions
  root. Route restoration must not push another entry or re-open closed overlays.
- Android asks the page's synchronous CockdexNavigation.back() first. An owned
  root exits the app instead of following an obsolete connection origin. Older
  served UI keeps the previous compatibility fallback.
- Android checks navigation generation/origin before acting on asynchronous Back
  callbacks. Legacy fallback only traverses a preceding entry of the same origin;
  replacing a WebView resets its pending Back guard.
- Debug and signed release compiled; debug installed in-place on emulator5558.
  PC UI/backend installed with matching source assets and frozen smoke PASS.

## Verified current behavior

- Windows actual served UI/backend in owned visible WebView2 QA window: real
  overview324 cards, rows/compact, search'a', sourceAll/sortTitle, actual
  `.overview-content` scroll419.82 -> real card -> browser history Back restored
  exact screen/filter/view/scroll. Settings Back closed exactly one layer, retained
  the overview. No mocked fetch, no messages/models/pair requests; QA window and
  temporary profile cleaned. `work/navigation-windows-020-runtime.json`.
- Actual Android hardware Back: CLI wall/medium overview scroll120 -> real card
  -> Back restored overview at120 instead of HOME. Desktop rows/search exact
  root card -> Back retained Desktop/rows/search. Settings, filters and drawer
  each close only their own layer. Accounts/Stats Back return to overview.
  Reports in `work/020-nav-*.json` and `work/020-navigation-*-after-back.json`.
- Focused route tests use browser Back/Forward, both wall and rows, actual scroll
  container, source/search/sort/project filters and card feed scroll. Overlay and
  deep-link tests cover settings/info/drawer/image/options/pair/create, exact pair
  target, settings->automatic pairing visibility and rapid Back serialization.
- Actual Android Info and an existing bitmap image each close with hardware Back
  and retain the chat. Browser Forward reopens the intended chat.
- A warm OPEN_REQUEST intent to root, then another intent to the same root with a
  different request hash, retain one owned chat route. ONE hardware Back returns
  the original CLI/wall/medium overview at scroll120. Stable native screenshots
  show the real WebView, without a stuck native connection loader. Root visually
  reviewed `work/020-nav-requestkey-second-native.png`.
- Aggregate actual device proof: `work/020-navigation-runtime.json`. Cleanup kept
  root selected, no drafts/overlays, phone question/completion preferences true.
- Limits: paired phones do not expose PC-only pairing approval, so that overlay
  has focused browser/controller tests and earlier Windows evidence. Warm intents
  are navigation fixtures, not new FCM-delivery proof. No cold-process navigation
  or OPPO retest was claimed. The current signed APK is built and verified.

## Additional fixes found during the audit

- Returning to a chat already open via a notification hash created an unowned
  extra history entry. Same-chat hashes now coalesce into the existing owned
  route, retain the exact question target and do not require additional Back.
- Pairing appearing over a native settings dialog previously risked being hidden.
  Overlay switching closes the blocking dialog first. Pair Back/Forward retains
  the exact request target; drawer-to-pair replaces the drawer layer cleanly.
- Form defaults now preserve native false/zero/string/single/multi selections.
  This is covered by exact submitted-response UI regression, separately from
  native runtime approval coverage; not every approval category is proven.

No Codex/Edge restart or helper activation is part of this navigation change.
