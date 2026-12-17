## 0.2.18 — 2026-12-17

- Windows and macOS ARM64 hidden WebView smoke passed, including editing effort against a fixture relay, context meter, sticky settings header, PiP layout and transparent DOM ancestors at 0%. macOS signature verified. Native Windows taskbar visibility and compositor pixels were not observed in a visible session.
- 63 Rust tests passed. Read-only dashboard measured 997 session previews for 1,000 recent sessions in 888 ms in one local sample. Previews use recent visible messages only and can be empty on tool-only logs or when the latest text lies outside the bounded tail.
- Both starting page sizes reached 13,479 distinct rows for one account in a frozen SQLite snapshot. Android pagination function also returned all 383 synthetic rows including equal timestamps. The history filter operates on loaded rows.
- At 342 x 202 logical pixels the PiP list occupied the entire 342 px width from y=101 to the bottom. Headless Chromium output at the left edge of the list was RGBA 0,0,0,0 at 0% opacity.
