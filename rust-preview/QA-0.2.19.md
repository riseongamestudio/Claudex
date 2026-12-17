## 0.2.19 — 2026-12-17

- 64 Rust tests passed. Windows WebView2 and macOS ARM64 WebKit smoke passed against isolated fixtures. Checked sidebar collapse, switching sides, keyboard resize, reset, sticky settings close, and preserving the main draft and dimensions through independent monitor open and self-close. Physical mouse dragging was not independently measured.
- Windows monitor extended style after initialization was 0x08200198 (tool window, no app-window bit). The main window stayed separate. A clipped non-activating compositor sample against two backgrounds gave matching background pixels at 0%, a 48-level difference at 50% for a 96-level background change, and identical pixels at 100%. The OS taskbar itself was not captured.
- Physical Android test device passed pairing with the Rust fixture, accounts/requests/sessions/statistics, latest history, search beyond the initial page and returning from a result beyond 500 messages. Production Android install upgraded from version code 44 to 45 in place. Video playback across codecs and real WAN conditions remain unverified.
- macOS ARM64 bundle verified locally with ad hoc signing. No notarization claim.
