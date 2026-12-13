# Cockdex 0.1.38

The Windows tray now watches the backend process it started. If that process
exits abnormally, the tray retries after one second. Repeated startup failures
increase the interval up to one minute. A normal exit stays closed. The tray
does not touch a separate server or restart a process because a request is slow.

This recovery requires the tray itself to remain running. The normal Windows
startup preference still controls launch at sign-in. There is no separate
Codex launcher to run. The Android APK and Desktop relay are unchanged.
