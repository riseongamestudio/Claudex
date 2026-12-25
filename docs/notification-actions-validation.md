# Contextual notification actions, 2026-12-10

Current 0.1.16 follow-up: both PC and OPPO are updated. The PC now sends exact
request-resolution events over FCM. Android removes the matching notification
and persists bounded tombstones to reject reordered original messages and late
action callbacks. Older Android builds ignore the expired cancellation payload.
The installed backend and dedicated Google Play emulator passed real delivery,
PC-side resolution, automatic removal and original answer verification for both
an owned MCP fixture (1406 ms) and an original Desktop async question (2984 ms).
See `remaining-work.md` for evidence and runtime limits.

Latest Android follow-up, 2026-12-11: 0.1.15/versionCode 16 was signed and
installed in place on OPPO CPH2121. The notification small-icon resource now
uses the Claudex mark as a transparent, monochrome vector instead of a bell.
Firebase's default notification icon also points to that resource. A real FCM
notification in OPPO SystemUI visibly showed the Claudex mark. The operator
tapped its exact QA `Đạt` choice and the original Desktop async question
returned that answer. Evidence: `work/oppo-0.1.15-notification-icon.png`.
Windows remains 0.1.14; this Android-only icon update did not restart Desktop.

Desktop and Android release: 0.1.11. Android version code: 12.

Follow-up on 0.1.12/versionCode 13: both installed PC and OPPO were updated.
Orchestrated OPPO UI tests passed for a notification choice and a RemoteInput
answer, with exact results returned to their original waiting MCP calls. See
`startup-network-validation.md` and `work/notification-runtime-{choice,reply}.json`.
The limitations below describe the earlier 0.1.11 attempt where noted.

OPPO subsequently received Android 0.1.13/versionCode 14 for loading-feedback
and manual-route recovery fixes. The Windows installation remains 0.1.12.

## Implemented

- A shared preview includes the Desktop sidebar chat name, request type and
  bounded question/permission context. Windows and FCM use the same preview.
- Up to three actions are derived from the exact current request. Unsupported
  forms open the request in the app. Android also supports RemoteInput replies.
- Actions use paired authentication, Origin/CSRF checks, original owner/request
  identity and native response validation. A successful HTTP receipt is not
  reported as native completion. Duplicate or uncertain submissions do not
  automatically retry another write.
- Windows protocol actions use backend-issued, request-bound tokens.

## Automated validation

Passed: request previews, action mapping and authenticated endpoints, FCM
delivery/budget, native control, external control, human-input MCP process,
launcher, external UI and Desktop sidebar metadata tests. The final frozen
Windows build passed the empty-profile backend/assets/auth/pet-preview smoke
test. Android URL/HMAC, Unicode preview and action checks passed; release APK
signature was verified with the existing signing key.

## Installed and observed

- Signed Android 0.1.11 was installed with adb install -r on OPPO CPH2121;
  installed versionCode=12/versionName=0.1.11 were read back. Pairing was kept.
- Windows 0.1.11 was installed in the canonical Claudex Programs folder. Only
  Claudex was restarted; Codex Desktop and Edge were left running.
- Live backend confirmed push_diagnostics.available=true. FCM accepted multiple
  real notifications. OPPO SystemUI XML/screenshot showed the actual question
  text and choice/reply buttons while Claudex was in the background.
- This observation revealed a first-message fallback being used as chat title.
  The final Windows build fixes that using the existing Desktop sidebar catalog.
- The attempted coordinate tap did not return an answer. It is not counted as
  success. A subsequent exact-label attempt stopped at ADB disconnection.
  The user then disabled wireless debugging and connected PC to phone hotspot.
  No further ADB control was attempted.

## Historical remaining checks from 0.1.11

- A real OPPO notification choice and inline reply must still return the exact
  answer to the waiting tool. Notification visibility and provider acceptance
  alone do not prove this. The first disposable QA question expired unanswered.
- The already deferred Codex owner Relay restart remains required for native
  async Desktop questions; no restart was performed here. The old unsupported
  desktop-question transport deliberately has no quick-answer actions.
- Before 0.1.16, if owner confirmation arrived after the bounded action status poll, Android
  keeps the waiting state until the request is checked in-app. There is no
  background resolved-push cancellation. That gap is implemented and tested in 0.1.16.
