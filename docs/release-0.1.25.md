# Cockdex 0.1.25

Windows 0.1.25 and Android 0.1.25 (version code26).

- Restore phone messaging and original question answers after Codex closes and opens again. Relay ownership follows the actual engine lifetime, including inherited stdout handles.
- Preserve the selected chat and opaque request fragment on native Retry; ignore stale navigation callbacks and restore the correct Back destination.
- Show CLI and Desktop sessions by default on a fresh installation. Preserve an explicitly saved source filter and count it accurately in the filter badge.
- Preserve the viewport anchor of a visible pending question when preceding conversation history grows, without rebuilding its form or changing selected answers.
- Read complete long messages, incoming collaborator messages and inherited conversation history; keep sender provenance separate from the transport chat.
- Distinguish failed, cancelled and blocked turns from completed work in status and notifications.
- Improve bounded capture of large worker output. Optional worker-host ingress remains disabled with the currently incompatible local provider; this release does not claim that provider's replay compatibility is repaired.

Validation includes a coordinated automatic Codex reopen, one physical Android Send with exactly one original user message, original async answer resolution, and an Android023-to025 upgrade without a new pairing approval. A second real UI test returned all nine original answers in one submission; long text wrapping, incoming-message expansion and Back-to-list state were observed on the owned API34 emulator. Native Retry callback ordering and source-filter defaults have focused regression coverage. The complete Windows bundle passed worker, backend/APK, discovery and native WebView2 smoke checks.

The separate intermittent gray WebView presentation observed on the API36.1 emulator is still under investigation. Diagnostic layer comparisons are not shipped as a production renderer workaround. A live question-form scroll-position change was observed; its exact earlier cause remains unproven. The identified read-only anchor gap is covered by regression tests and a later native screenshot comparison. A real temporary loss of connectivity and native Retry recovered the paired server without another approval. Preserving the selected fragment through that error path has JVM coverage; the runtime retry was exercised from the base origin.

Android retains the existing release signing certificate and package `com.riseon.cockdex`.
