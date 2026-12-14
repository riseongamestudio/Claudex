# Windows 0.1.44

The sidebar loading indicator now occupies its own layout row above the footer,
instead of floating across conversation titles at a fixed bottom offset. Showing
or hiding the indicator resizes the scrollable list without moving the footer.
Long loading labels stay inside the sidebar.

Verified with actual WebView2 geometry at phone, landscape and desktop sizes,
including dynamic visibility changes and long labels, plus chat-shell regression
checks. No Codex Desktop, Cockpit, relay or Android restart is required. Android
continues to use the signed 0.1.40 APK and receives the shared UI from the host.
