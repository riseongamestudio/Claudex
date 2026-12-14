# Windows 0.1.43

Cockpit account-switch notices have a dedicated muted system row and an amber
"Đổi tài khoản" label. The original reason is preserved. These notices no longer
look like Codex answers or supply a successful task's completion summary.

Classification uses the native `msg_cockpit_switch_…` item ID, not matching words
in a user's or assistant's ordinary message. The same rendering is used for
live controller messages and read-only history. Existing transcript indexes are
rebuilt for the changed classification; original Codex history is never edited.

Android continues to use the existing 0.1.40 APK and receives this shared UI
from the Windows host. No Codex Desktop, provider or relay restart is required.
