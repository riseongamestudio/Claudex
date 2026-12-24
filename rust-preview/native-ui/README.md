# Claudex native UI application

This package is the native Rust/Slint application path. The production Android
package uses `android.app.NativeActivity` and the Slint cdylib directly. It does
not launch the legacy WebView/MainActivity.

## Current milestone

The final native path is the Slint/Rust path in this directory. The legacy
WebView/CSS surface is deliberately outside this package and is not patched by
the native build.

The shared native layout contains the sidebar, a session list with source filters, activity
state, chat header, model/effort labels, message list, composer, sidebar
animation and an independent Stats Monitor. Windows reads the existing Codex
session catalog read-only, exposes complete selected history, and sends a
message through the existing epoch/operation/receipt dispatcher. A desktop
pairing key is persisted under `%LOCALAPPDATA%\\Claudex` and the PeerLink host
is restored on the next launch. It does not migrate or delete existing data.
The Settings view is native as well. Notification and startup preferences are
persisted on desktop and in Android internal app storage, with enabled defaults.
On Windows and macOS, the native package owns a single tray icon. The left
click and the `Mở Claudex` menu item restore the main window, while closing the
window hides it only after the tray is ready. If tray creation fails, the close
request keeps the window visible so the user cannot lose the only restore path.

## Android test target

Use only the reserved Redmi mirror for Android QA. The personal OPPO is never
a test device. Coordinate ownership before interacting with the mirror and
release it afterwards. Run `python -B tools/qa_mirror.py` to verify the existing
tunnel, serial and model. Add `--install` only during that reservation. It
verifies the package ID and the debug APK hash, installs in place, then hashes
the base APK on the device. Installation alone does not establish runtime
behavior. Check the actual foreground activity and exercise its controls.

### Android recovery after desktop exit

Capture the same Android process before and after a normal desktop exit.
Record clock samples on both sides of the exit and keep the original logs.
To inspect previously recorded trials without touching the running apps, use

```powershell
python -B tools/qa_reconnect_report.py --device-utc-offset-minutes 420 target/review366 target/review367 target/review368 target/review369
```

The offset is for a phone in Vietnam. The report gives clock uncertainty
bounds for the first successful list and metrics reads, plus request durations,
failed probes and recovery paths. It does not measure when a frame is drawn.
The Windows host was build 366 throughout. Redmi builds 365, 367 and 368
received a list after 21.03–21.28 s, 14.16–14.41 s and 10.34–10.59 s
respectively. Metrics arrived after 20.96–21.21 s, 6.65–6.90 s and
9.95–10.20 s. There was one observation per build at different polling phases.
The third trial hit an initial dial timeout. No ISP switch was tested.
On 368 the foreground Statistics view received two metrics updates and
zero history reads during a separate 15-second observation.

On build 369 the same phone process received metrics at 9.70–10.49 s and
the list at 10.66–11.45 s after Windows quit. A later list and metrics
timeout recovered without another app restart. The phone opened the same
chat again. In separate 18 s samples on the session list and the statistics
screen, each had three metrics updates, one list refresh, and zero selected
chat history, context or goal-state reads. The evidence is in
`target/review369/evidence.json`. This sample does not establish continuous
connectivity or a latency guarantee.

## Native mobile notifications

Build the Rust library for both Android ABIs under `target/android-libs` and
run `python -B ../android/package_native_fcm.py`. The Gradle package uses the
existing Android client configuration. The packager verifies the signing
certificate, native entry points, both JNI binaries and the merged manifest.
Use `python -B tools/qa_mirror.py --install --fcm` during a mirror reservation.

The paired desktop reads its own private `fcm-service-account.json` from
the Claudex application data directory. Keep that credential and the local
registration database out of packages, diagnostics and source control.
Only the paired channel accepts registration and resolves the opaque,
short-lived event identifier. FCM receives an owner digest, the event
identifier and an expiration time. Message text stays on PeerLink.

The foreground service stops after an authenticated push round trip.
Scheduled maintenance also drains the feed from the last saved cursor and
refreshes widgets. Android schedules this job subject to power and network
policy. A host restart or a cursor older than the bounded feed establishes
a new baseline, so delivery through a prolonged outage is not guaranteed.

## Verified artifacts

- Windows native renderer build, check and test pass.
- Windows runtime process launched and exited cleanly.
- Android Slint `NativeActivity` library builds for `arm64-v8a` and `x86_64`.
- Android 361 uses `android.app.NativeActivity` and the existing debug signer.
  Its in-place upgrade on the reserved Redmi preserved the UID and first-install
  time. The installed base APK matched the package SHA-256. This run did not
  install or exercise the personal phone.
- Windows native distribution ZIP is produced by `package-native-windows.py`.
- macOS arm64 `.app` packaging, ad-hoc signing, archive verification, and a
  bounded launch smoke pass on the RiseOn Mac are verified.
- Windows Stats Monitor samples its client rectangle into a bounded, transient
  buffer. A finite blur kernel spreads each pixel by at most 0 to 40 physical
  pixels per axis, independent of DPI and foreground tint. A private
  Magnification control filters the foreground, backdrop and sampler HWNDs
  from its own source to prevent feedback. It does not set display affinity or
  exclude those windows from other screenshot tools. An inactive desktop
  defers sampling until that desktop is active again. The hidden-window
  regression reads both HWNDs' capture affinity across blur-radius changes;
  this verifies policy, not the pixels produced by Snipping Tool. The private
  desktop probe checks suspension and controls. Use the monitor_probe example
  separately for composited pixel results.
- macOS uses an AppKit HUD material behind the transparent monitor. Its
  switch enables or removes the material. macOS controls the blur strength.
  Window opacity remains independent. The option is unavailable when the
  system requests reduced transparency or the foreground surface is opaque.

## Device verification and remaining gaps

### Opening a conversation from a notification

Build 373 routes desktop and Android activation through the same Slint
`reveal-notice` function. It dismisses blocking panels even when the selected
session ID stays the same. The sidebar keeps its saved filters. On Android a
later session or page choice supersedes an unresolved notification. An
unresolved target expires after 45 seconds and cannot take over navigation
when a delayed inventory arrives.

The Redmi comparison in `target/notice-baseline372/context` and
`target/review373/context` uses a separate signed test APK. Both runs post
local completions through the production notification builder, then exercise
the PendingIntent Android returned. The second activation targets the same
conversation with the context panel open. In 372 the panel title pixels
remain unchanged. In 373 the panel closes and the original chat is visible.
The test never sends a message. It removes its own notification and APK.
Check `systemRowClicked` separately from `oneShotConsumed` in each receipt.
A successful PendingIntent fallback does not establish a physical tap,
remote push delivery or OS bubble availability.

Windows tests use a private desktop and fixture activation. The macOS
offscreen run captures both layouts during overlay dismissal and checks the
selected ID, callbacks, draft and view preferences. Neither one clicks a live
desktop banner. See `target/review373/evidence.json` for the scoped results.

### Large conversations and Android bubbles

On large conversations the paired client can display a read-only tail while
the host indexes the full history. A preview never supplies media positions,
read acknowledgments or paging cursors. The host skips the preview only for
a ready, validated slot. Busy readers, changed files, new compactions and
large appends take the bounded preview path when a safe suffix exists.
If a trailing attachment, incomplete record or update prevents that, the
client waits for the authoritative page.

For local regression checks set `CLAUDEX_HISTORY_BENCH_THREAD` to a catalog
thread you own with a large history and a photo. Run the ignored tests
`live_history_parity`, `live_preview_benchmark` and `live_photo_parity`
separately with `cargo test --release --locked --bin claudex-native-ui TEST_NAME -- --ignored --nocapture`.
They compare rows and media without printing message bodies. On the 370
Windows host, parsing 3,574,077,242 bytes took 2,675 ms compared with 3,402 ms
for the reference path, with all 41,144 displayed rows equal. A separate
preview took 35 ms locally. These are host timings, not phone latency.

`target/review371/evidence.json` links the 370 desktop receipts with the 371
Redmi package and runtime checks. The main Android activity showed a loading
screen on a post-compaction open. The initial history RPC took 2,978 ms.
The separate bubble activity loaded a real image, zoomed to 2.5×, panned
165 px and returned to the same reading position. Two older-page insertions
preserved the anchor across 35 drawn frames, including the first draw.
These tests use a separate instrumentation APK that is removed afterwards.
They exercise the native activity directly and do not establish delivery
or expansion by the Android notification shade.

The 372 results are linked by `target/review372/evidence.json`. The Windows
tests cover a busy cache slot, large append, truncated file, changed path
and compaction. On Redmi the history preview request took 61 ms and the
first screen sample at 781 ms already contained chat text. This run did
not force a live compaction. During a later read, history timed out at
6,001 ms and reconnected without another pairing. The visible chat pixels
matched across recovery. In the separate Android bubble activity the two
prepends preserved the viewport across 33 frames. Android's system bubble
preference was off on this phone.

The macOS 372 offscreen fixture covers unread time, notification-source
selection, deselection and disabled input. The Android Java tests exercise
exact-session notification dismissal on API 26, 29, 30 and 35 with platform
calls stubbed. Old notifications posted without a session shortcut on
Android 8 through 10 cannot be identified retroactively.

On the Redmi test phone, the native client connected to a Windows host with an
isolated fixture profile. Separate runs exercised file transfer, question
responses, goal pause/resume, background-service controls, and notification
navigation. The Windows 0.2.31 host also returned the two notification types
without duplicate events on a loopback fixture. Local evidence is under
`target/goal-live`, `target/feed-compat`, and `target/feed-final` at the
Rust workspace root. These are not production OPPO session traces.

The Redmi widget and notification checks are recorded under
`target/review325`, `target/review327` and `target/review328`. Version 328
verified a real FCM wake, authenticated fetch, foreground service shutdown,
background feed catch-up and opt-out/re-registration against the Windows
host. The personal device only received an in-place install and package hash
readback. Live Windows notification activation, spatial blur and macOS
notification delivery require separate evidence.

For the 361 desktop and Android checks, see `target/review361`. The final
macOS build and live verification are in `mac-b`. The earlier `mac` build
predates the late-result fix and was not deployed. On Android, compare
`actions-detail.png` with `settled.png` to check a result arriving while
the group remains open. A generic action can show the number of image blocks
returned. This does not identify what was in an image or how it was produced.
The host never evaluates a stored command to generate a label.

Run `python -B tools/qa_stats_monitor.py --quota-refresh-regression` on Windows
with Pillow and a built release binary. The test uses a private desktop and
an isolated account fixture. It changes the five-hour balance from 11 to 88
and back to 11 and checks for the original rendered pixels. This measures
local refresh after a data change, excluding upstream account retrieval.

Older scoped results are under `target/review330/verified.json`.
On the Redmi, the installed build loaded chat history and all four quota
indicators, kept the selected conversation through both orientations and
returned to the session list on Back. The OS bubble preference was off.
Only package installation and identity checks ran on the personal phone.

On Windows, `python -B tools/qa_notice_activation.py` launches a fixture
on a separate non-input desktop. It puts another window above Claudex,
routes a one-shot completion token and checks the selected session and
window stacking. It does not deliver an OS notification or establish
physical keyboard focus. The separate Stats Monitor probe covers initial
attachment, resize, input and repeated close/open. The macOS bridge check
uses an invisible AppKit window and validates insertion order, resize,
detach, restoration and close. Neither probe measures composited pixels.

## UI acceptance criteria

UI quality is a release criterion. Review each component in its surrounding screen.
Check icon foregrounds and backgrounds separately, corner radii, spacing, text
wrapping, alignment, touch bounds, focus, keyboard and disabled states. Exercise
opening and closing, inspect intermediate frames and reverse the motion before
it finishes. Preserve scroll anchors and drafts. Test Android system Back with
the keyboard visible, with a dialog open and from a chat. Verify the four
quota metrics with a known source independently of the usage chart. Keep
device screenshots and distinguish fixture results from a production session.
