# UI and resource verification for 0.1.23

All Android observations below used only the dedicated `emulator-5558`, with
actual installed Claudex and Java WebView evaluation/native Android input. No
DevTools attachment, paint workaround, synthetic push or chat message was used.

## Measured catalog improvement

The selected chat previously caused an invisible catalog to refresh about once
per second while the backend reported sessions loading. The catalog retained
thousands of DOM nodes and transferred substantially more data than the active
chat's control poll. The refresh now requests no hidden overview feeds, updates
the catalog every nine seconds while a chat is visible, and continues selected
detail updates every three seconds. Pending/control updates keep their existing
one-second cadence. Manual Refresh, source/window/selection changes and returning
to the overview fetch immediately. Hidden card history is not loaded.

One measured foreground interval of approximately eight seconds:

| Measurement | Before | After deployed static assets |
|---|---:|---:|
| Catalog requests | 8 | 1 |
| Catalog transferred bytes | 1,591,715 | 199,009 |
| Selected detail requests | 3 | 3 |
| Control/pending requests | 8 | 9 |
| Native reload to ready, upper bound | 2,472 ms | 1,495 ms |

Catalog request count and bytes decreased by 87.5% in this sample. The control
count difference is phase alignment; its cadence was not changed. A further run
with debug Android 0.1.23 completed all physical IME/picker stages and measured
reload readiness at 1,424 ms. The selected chat outside the source filter remains
covered by focused regression tests.

The first native Activity launch measured 1,736 ms, while bringing the existing
Activity forward reported 0 ms/8 ms wait. Those numbers are Activity readiness,
not first meaningful application content. Main-process memory at the initial
snapshot was about 122 MiB PSS/266 MiB RSS; separate Chromium renderer memory is
not included in that figure.

CPU remains high in these instrumented emulator samples: 10,888 ms CPU over
8,574 ms before, and 9,535 ms over 8,008 ms after. These include application
rendering and instrumentation work. They do not justify an 87.5% CPU or battery
claim. The original background sample observed no new API entries over eight
seconds. The later background sample includes 500 ms after resume, so its new
requests cannot be attributed to hidden polling. Existing visibility/native
pause guards were preserved.

Evidence: `work/uiux-perf-comparison.json`,
`work/uiux-perf-before-rootchat.json`,
`work/uiux-perf-after-static-rootchat.json`,
`work/uiux-perf-native023-runtime.json`, and
`work/uiux-perf-native-baseline.json`.

## Native gallery visual gate

The gallery uses the shared neutral palette, a padded 17sp title, compact
44dp action targets, a rounded Add action and owned 24-unit path icons. Camera,
ellipsis, close and selection marks no longer depend on enlarged Android bitmap
icons or font glyphs. Capture/routing/paging behavior was unchanged by this
visual pass. Independent source review passed; root subsequently replaced
literal Typeface style constants with `Typeface.NORMAL` for Android lint.

An initial frame caught the WebView during its viewport resize and showed part
of the composer clipped. A separate physical image-button tap followed by two
seconds idle verified the settled layout. The native accessibility bounds place
composer actions at y=640–761 and gallery header actions at y=933–1049: they do
not overlap. The title is padded, controls remain visible and the camera path is
sharp. Native Back closes the gallery. Pairing stayed unchanged.

Settled evidence: `work/uiux-native-gallery-settled-023.png` and
`work/uiux-native-gallery-settled-023.json`. The actual fixture includes IME open,
image-button open, gallery layout, native reload, foreground idle and background
resume screenshots. No external photo access was granted for this visual check.

## Gray-frame boundary

A cold/early warm launch produced an unpainted gray WebView frame in this
headless emulator without any DevTools attachment. The cold+one-second frame
still displayed native loading progress at 70%, so startup feedback was present.
Later Java evaluations and settled native screenshots showed normal app content.
The exact cause of that early gray frame is unresolved; this work does not call
it fixed or attribute it to network, CDP, hardware or a specific renderer defect.
No GPU, layer, forced-redraw or paint workaround was shipped.

This is a bounded emulator sample, not a real-phone battery benchmark or a
comprehensive chat-switch latency study. Physical hotspot transitions and
direct PC multicast discovery across the emulator NAT remain separate limits in
`work/nsd-022-checkpoint.json`; the local Wi-Fi UDP→NSD→authenticated recovery
probe passed, but does not establish direct PC-to-emulator multicast delivery.

## Separate uninstrumented observations after publication

Two later runs read only the app's own `/proc` CPU counters, without WebView
evaluation, instrumentation or DevTools. One8-second foreground sample reported
53.44% of one core, with1.37% background. A second8.78-second foreground sample
did not reproduce that level:6.95% process CPU, including NetworkService3.76%,
Chrome_IOThread1.25%, RenderThread0.68% and main thread0.57%. Its background
sample was0.11%. Per-thread snapshots are sequential, so sums have sampling skew.
The main-process memory observation was about118MiB PSS/249MiB RSS; separate
Chromium processes are not included. These variable samples do not establish a
stable rendering hotspot or sustained CPU/battery result. No GPU/layer or new
polling workaround was added. Cumulative emulator gfxinfo statistics were not
misreported as frame timing for these short intervals. The emulator was left
on HOME and pairing was preserved. Evidence:
`work/android-uninstrumented-resource-023.json` and
`work/android-per-thread-resource-023.json`.

## Checks and cleanup

Focused catalog polling, chat shell/navigation, selected detail, external control,
control races and Android capture-contract checks passed. Debug app and test Java
compiled; debug 0.1.23/code24 was installed only on the emulator. The instrumentation
test package was removed, gallery closed, canonical pairing preserved, and no
instrumentation, device driver or Gradle job remained at handoff. Root owns final
signed-release installation and release smoke checks.
