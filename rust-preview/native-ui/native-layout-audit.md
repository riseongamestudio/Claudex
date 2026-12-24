# Native layout audit and design-system change

The audited surface is the Rust/Slint application in `native-ui/ui/app.slint`. The screen hierarchy remains sidebar, page header, page body, composer, overlays, and independent Stats Monitor. Android uses the same hierarchy with the sidebar presented as a drawer. This audit makes no pixel-verification claim.

## Changes implemented

- Added `ui/theme.slint` with warm semantic colors, spacing, radii, control dimensions, sidebar/header dimensions and motion durations.
- Replaced shared literal colors throughout `app.slint` with semantic tokens. This includes Button, IconButton, sidebar, header, session states, account surfaces, overlays and Stats Monitor.
- Added background animation to IconButton, PillButton and ActionButton using the shared hover duration.
- Corrected the collapsed sidebar constraint. A 58px rail previously used 14px padding on both sides, leaving 30px for a 34px button. The rail now uses 12px per side and hides the brand mark while collapsed, leaving exactly 34px.
- Added a page-entry transition controlled by `screen-entered` and a one-frame Timer. The page fades and translates 6px over 160ms. No scroll offset or content-height value is animated by this change.
- The native App monitor blur default now agrees with StatsMonitor at 100.

## Highest-priority remaining root causes

1. `app.slint` still combines state, navigation, list rendering, message rendering and overlay composition in one large file. Split into shell.slint, primitives.slint, sessions.slint, transcript.slint, accounts.slint, statistics.slint, monitor.slint and overlays.slint while keeping callbacks/data schemas stable.
2. Desktop/mobile navigation is duplicated around the sidebar tab block. Use one NavigationItem primitive and one destination model. Only arrangement should vary with available width.
3. StatsMonitor places two sliders and input controls permanently above the list and still has a 260px minimum window height. Move alpha/blur preferences into native Settings. Let the main monitor contain metrics and a list. Derive its minimum content height from fixed metrics chrome plus exactly four row heights. The current layout cannot prove four rows visible at the minimum.
4. Monitor input is a UI preference in the current shell. The label alone does not prove OS-level click-through, hidden controls, frame/shadow removal or taskbar exclusion. Verify those via platform adapter and window-level runtime evidence.
5. OS Acrylic has a fixed blur kernel. A displayed pixel-radius slider is misleading until a variable-radius implementation exists. The theme refactor does not change that limitation.
6. `ChatComposerEdit` uses stock TextEdit and question free-form answers use stock LineEdit. These can bypass the native warm input primitive. Put input colors, focus outline, placeholder, selection and IME behavior into a shared input component before changing each screen independently.
7. The question surface defines its own Button and colors. Import the shared theme and button primitive to prevent hover, disabled and selection drift.
8. Dialogs independently implement insets, heights, scrims, corner radii, title rows and scroll content. Create DialogFrame with a fixed header, inset scrolling body and pinned optional footer. Keep scrollbar geometry inside the content region from the first frame.
9. IconButton still accepts arbitrary Unicode glyphs. Replace the public glyph parameter with a semantic icon name rendered by SVG/Path, with consistent viewbox and stroke. Avoid font-dependent expand/close/menu/fullscreen symbols.
10. Several conditional settings blocks still mount immediately. The new page-entry transition is not evidence that all nested disclosure, tab and popup transitions are complete. Use one AnimatedReveal primitive with measured content height and scroll-anchor preservation.

## Concrete token contract

- Warm surfaces use canvas `#191613`, panel `#221e1a`, elevated `#28231f`, input `#392e25`.
- Primary text `#fff6ed`, secondary `#c8b9aa`, muted `#bdafa1`, accent `#f0b36d`, success `#48d597`, danger `#ffaca0`.
- Spacing steps are 4, 8, 12, 16 and 24px. Preserve geometry where this patch only migrates colors.
- Control/card/dialog radii are 10/12/16px. Media thumbnails and chat bubbles may retain their intentional shape variants.
- Hover/layout/page durations are 140/180/160ms. Structural changes animate geometry only in local reveal containers, while page entry animates opacity and translation.
- Desktop shell sidebar remains 292px expanded and 58px collapsed. Header remains 62px on every desktop page. Mobile header keeps its platform layout adaptation.

## Verification

Run `cargo check --manifest-path Cargo.toml --locked` in native-ui. This verifies Slint types, imported tokens, generated binding compatibility and Rust compilation. Pixel review and input/hit-bound review remain separate and unverified by this source-level audit.
