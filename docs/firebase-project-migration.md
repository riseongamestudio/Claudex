# Firebase project migration, 2026-12-11

Canonical project ID: `cockdex-riseon`. Display name: Claudex. Parent organization:
`riseongamestudio-org` (`846342550227`). Android package remains
`com.riseon.cockdex`; the release signing certificate is unchanged.

## Provisioned

- Firebase and its Android app are configured in `cockdex-riseon`.
- FCM API is enabled. Billing remains disabled.
- The sender service account has the FCM administrator role in this project.
- The human authorized keeping service-account key creation enabled for this
  project. Its project-level exception was applied; the organization policy
  and other projects were not changed. The temporary organization policy
  administrator binding used by the operator was removed after the change.
- The private credential stays outside the repository. OAuth refresh and an
  authenticated validation-only FCM request reached the new endpoint. The
  synthetic invalid token was rejected as expected; that check sent no message.

## Compatibility and installation

Windows 0.1.14 is installed in `%LOCALAPPDATA%/Programs/Cockdex` and the running
backend reports 0.1.14. It loads the new sender credential and the separate old
sender credential. An explicit `SENDER_ID_MISMATCH` permits switching sender;
uncertain/network failures do not. Validated token routes are cached in bounded
RAM. The existing old phone token successfully passed a live validation-only
check against the legacy sender.

Android 0.1.14/versionCode 15 is built with the new SDK configuration. The release
APK uses the same signing certificate as 0.1.13. Android validation is being done
on a dedicated emulator at the human's request. Subsequently, after the human
enabled wireless debugging, OPPO CPH2121 was discovered through ADB mDNS at
`192.168.0.205:41207` and updated in place using the signed release APK.
`adb install -r` succeeded; package readback confirmed versionName 0.1.14 and
versionCode 15 (previously 0.1.13/code 14). After the human unlocked it, the app
needed a new remote pairing. An unrelated startup overlay was intercepting
the pairing form's taps; `showLogin()` now completes that startup screen before
presenting the form. The pairing UI regression checks that removal, and the
installed PC asset was updated and served back to the phone.

The phone's normal pairing UI then created the exact `<user>-OPPO` request,
the local owner approved it, and the app loaded the eight Desktop chats. The
app received real FCM (one observed message logged 1917 ms transit). The root
operator resent only the still-pending Claudex QA question after registration,
confirmed its exact text/options in Android SystemUI, and tapped `Đạt` on that
notification. The original Desktop async question returned `Đạt` with its exact
question-item identity. No answer API substitute was used. Evidence:
`work/oppo-0.1.14-notification-before.png`.

The dedicated Android 16 / Google Play emulator received a real FCM message
from the new project while the app was backgrounded. `CockdexPush` recorded
682 ms transit time. The expanded Android notification showed the original
Desktop async question and three answer actions; evidence is
`work/cockdex_fcm_notification_before.png`. The first action was rejected
because the test initially used a loopback local-login session rather than a
paired remote session. After clearing only the dedicated emulator's test app
data, its normal LAN pairing UI created a request which the authenticated
local owner approved. The app saved the matching server identity/proof and
registered push again. The root operator opened the exact pending request in
the Android app, selected its original option and pressed Send. The original
Desktop `request_user_input_async` returned the exact question-item identity
and answer `Đã nhận từ máy ảo Claudex`. This is a native async answer check,
not a sent chat-message substitute or an HTTP-only receipt.

A subsequent notification initially had provider acceptance without a new
Android receipt after the test app data was cleared. The dedicated emulator
was rebooted, its paired app opened normally, and the same pending request was
sent once more through `PushAlerts` to the emulator's actual new-project token
without exposing it. Android recorded 1804 ms transit and showed the exact
question with `Đạt`, `Lỗi`, and reply actions. The operator tapped `Đạt` in the
system notification; the original Desktop async question returned that exact
answer and question-item identity. Screenshot:
`work/cockdex-fcm-quick-action-before.png`. No direct response API was used to
answer either question. The post-clear delivery interruption is documented;
its underlying cause is not established by the successful reboot/retry.

## Legacy cleanup after OPPO verification

After the real OPPO update and successful original-question response, the human
requested cleanup. `cockdex` is now `DELETE_REQUESTED`; the earlier intermediate
`riseon-cockdex` was already `DELETE_REQUESTED`. The canonical `cockdex-riseon`
remains `ACTIVE`. Cloud deletion follows Google's recoverable shutdown process.

The unused `%LOCALAPPDATA%/Programs/CodexCockpit` installation was moved to the
Recycle Bin after verifying no process used it and no directory junction was
inside it. Both active copies of the legacy sender credential were also moved
to the Recycle Bin, including the MSIX redirected copy. The canonical executable
and new-project credential remain. The migration archives and pre-0.1.14 installation backup were subsequently moved to the Recycle Bin at the human's request.
`.codex-acc2` through `.codex-acc5` and the legacy `CodexPoolMonitor` root were
already absent. Evidence: `work/firebase-migration/legacy-cleanup.json`.

## Data recovery during installation

An older executable had recreated `CodexPoolMonitor` with a different server
identity. The canonical Claudex directory retained the original paired phone
and registered push token. After graceful backend shutdown, both versions of
the recreated legacy directory were archived intact, including the physical
data hidden by the packaged tool's AppData view. No database files were merged.
The canonical server identity and original phone pairing were retained.

Packaged Codex shell operations can redirect newly created LocalAppData files
into its package LocalCache. Explorer was used to copy the legacy compatibility
credential into the physical `%LOCALAPPDATA%/Cockdex` directory; the destination
file was verified in Explorer without opening its contents. This preserves the
old sender on subsequent unpackaged application launches as well.
