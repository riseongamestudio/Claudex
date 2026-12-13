# Cockdex 0.1.26 — Windows

Android stays at signed0.1.25/code26. This release updates the PC backend and
the shared conversation renderer served to the paired Android app.

- Hide the open desktop window and loading placeholder before waiting for
  backend shutdown. If exit is cancelled or fails, restore the same window
  without reloading its conversation or losing an unsent draft.
- Keep native window lifecycle commands responsive while a notification's
  destination is waiting for the page to finish loading.
- Show native agent report content directly below its author label. Remove only
  the exact engine presentation envelope whose sender/recipient match current
  native metadata. Raw history is unchanged; quoted or conflicting headers stay
  visible. Cached full messages cannot retain withdrawn sender provenance.
- Refresh the published025 requirement audit and put the current worker-provider
  compatibility gate before the historical dispatch examples.

Focused regression tests and independent source review cover quit/cancel/error,
late or missing visibility acknowledgments, cached provenance and long-message
expansion. An isolated real Windows WebView2 test hid an already visible loading
document before simulated two-second cleanup, restored the same child/draft
after cancellation, and closed it after accepted cleanup. These measurements
do not establish physical Explorer-click or compositor presentation latency.

Optional worker-host ingress remains disabled with the currently incompatible
provider. This update does not reset history, change accounts/models, restart
Codex, alter working chats or claim a fix for API36.1 gray WebView presentation.
