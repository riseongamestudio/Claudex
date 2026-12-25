# Navigation and shared options verification

This change addresses specific navigation/layout work found while reviewing the
actual Android interface. It does not establish the cause of the older3–4s
input-to-visible-result observations.

## Changes and safeguards

- Closing an unchanged overlay restores its scroll/focus without rendering the
  underlying page again. Route, selection, settings and filter comparisons fence
  the shortcut. A changed route/presentation, Forward and nested Status/agent
  options retain normal restoration. An exact cached-data host comparison saw
  one `applyPage` and one `renderPage` call before, zero after; these are call
  counts, not a native speed measurement.
- A phone's overview is a list or card collection. Saved desktop split preference
  remains stored, but its phone selector displays the effective list mode and
  does not offer an unavailable split option. Desktop resizing restores split.
  Selecting a phone row opens the conversation page, and Back restores the
  original overview filters and scroll. No empty55vh detail/welcome panel is
  stacked beneath the phone list.
- Collection refresh now preserves the effective layout's actual scroller.
  Review caught the old raw-split predicate still selecting a non-scrolling
  child on a phone. The regression exercises the actual `renderCollection` and
  a deterministic327→17 DOM displacement; it restores327 for mobile saved-split,
  desktop split and rows, while leaving the other element at91.
- Hidden phone details are no longer fetched merely because raw saved preference
  says split. Visible desktop split details still refresh.
- Shared mobile toolbars reserve one row for view and “Tùy chọn”. The same sort,
  direction and density nodes move into the existing sheet; their values and
  listeners survive resizing. A CSS fallback prevents a transient third column
  before the media callback. Desktop retains inline controls. Explicit accessible
  select names preserve caption meaning when desktop captions are visually hidden.

Independent review also caught unchanged-layer restoration briefly selecting the
hidden split option again. The final helper normalizes the phone display value
both during layout and restoration; an options-open/close regression protects it.

## Checks and limits

The22-suite npm run passed, together with focused catalog/refresh checks and the
updater regression. Final shell changes have targeted route/Back/overlay coverage.
Two isolated real WebView2 geometry suites passed. Observed client widths were
1266 and406 CSS pixels; a requested360 window was constrained to406, so this is
not an exact360 native viewport claim. Shared account/overview strips remained
36px on mobile, with no document overflow/wrapping and full-width sort in the
bottom sheet. These fixtures use synthetic data and do not measure phone paint,
native permission variants, task completion, OEM push or changed-network pairing.

Android production remains025/code26. The Windows/shared-interface release does
not change the Relay, worker ingress, history, identity or pairing state. The
separate passive input probe and its clock/observer limitations are documented
in [the Android investigation](android-input-latency-028.md).

## Installed and ordinary Android observation

[Windows029](https://github.com/riseongamestudio/Claudex/releases/tag/v0.1.29)
was published and installed. Independent unauthenticated asset downloads matched
the ZIP and checksum-file digests. The actual updater selects Windows029 and
Android025 independently, including an Android016 client receiving the025 offer.
Eight independent installed helper/identity hashes were preserved. Codex was
not restarted; installed human-send capability remains available.

Ordinary Android025 on the owned API34 emulator5588 loaded the served029 page.
Native screenshots confirm the393-CSS-pixel phone list has no redundant welcome
panel and displays “Danh sách”/“Tùy chọn” without the earlier truncated labels.
One physical row tap opened this actual conversation; one native Back returned
to the original one-row filtered overview. Opening its options showed readable,
full-width sort/density fields, and native Back retained “Danh sách”/filter1.
No messages, answers, settings or schedules were submitted during these checks.
This actual sequence does not measure latency, deep-list scroll restoration or
all OEMs. The deterministic refresh/scroll and filter cases remain source tests.
Evidence: `work/native-navigation029/result.json`, five corresponding PNGs and
`work/release029-public/{installed,public-verified}.json`.
