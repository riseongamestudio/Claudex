# Android input and visible-response investigation

This diagnostic does not change the production APK or establish that every
reported delay has been fixed. All runtime work used the already owned API34
emulator5588 with WebView113.0.5672.136; no emulator, ADB server, provider or
peer job was restarted.

## Production-page observations

Two isolated actions each had one physical tap followed only by sequential
screenshots. Settings opened and subsequently closed through its backdrop.
The old/new capture brackets relative to host tap-command start were:

| Action | Last old frame capture | First changed frame capture |
|---|---|---|
|Open Settings|3091–3326ms|3447–3654ms|
|Close through backdrop|3046–3339ms|3460–3746ms|

Independent review verified all40 image digests. These later cases close the
earlier ambiguous functional exterior-close observation. They show delayed
visible results, not whether input, JavaScript, rendering, composition or
capture caused the delay. ADB returned in44/70ms, which is not a guest dispatch
timestamp. The loaded shared shell matches027/028, but the old in-memory index
version was not observed. Evidence: `work/native-input028-summary.json`.

Source review found synchronous Settings open/close operations, a140ms entrance
animation and no shared3-second action gate. A3-second polling interval exists,
but its mere presence does not prove it delayed these actions.

## Independent native and static-Web controls

The test-only `InputLatencyActivity` places a native blue-to-green button above
a static WebView magenta-to-yellow button. It records native MotionEvent and
callback clocks, JavaScript click/rAF clocks and actual target geometry. Reports
use bounded immutable snapshots written on a serial IO executor. Callback
timestamps and animation frames explicitly are not pixel-commit measurements.

Bundled HTML blocks network, file/content access and navigation. The fixed
numeric bridge accepts only click/rAF codes0→1→2 and finite bounded timestamps;
it is removed on teardown. No production page, authentication or user input is
loaded into the fixture.

The first attempt stopped before input because a fullscreen education overlay
covered the native button. It was excluded. Removing fullscreen/immersive flags
was independently verified as the sole source delta. A task-local Gradle init
script gives this test APK a unique application ID so an existing instrumentation
package is not replaced. No shared/global build setting was changed.

One normal-window trial completed in35.55s:

| Measurement | Observed result |
|---|---|
|Native MotionEvent→touch callback|31ms, guest uptime clock|
|Native touch callback→click|23ms, same guest clock|
|Native green pixels|Already visible in first125–490ms capture|
|Web click→first rAF|43.6ms, JS performance clock|
|Web click→second rAF|62.0ms, same JS clock|
|Web pixels|Magenta in46–253ms capture; yellow in356–523ms capture|

Both minimalist visible results were observed by about0.53s in this single
trial. This rules out a universal3–4-second delay across every native/static-Web
action in that observation. It does not identify the production-page cause,
prove general latency/FPS, or constitute a controlled same-load A/B. Peer
build/image work was concurrent, and screenshots add measurement load.
Host and guest wall clocks differed by about4.5s; they must not be subtracted.

Independent review verified the28 frame digests, target visibility, color changes
and clock arithmetic. The unique test package was force-stopped and uninstalled;
its PID was absent, production APK hashes matched before/after and the ordinary
Cockdex Activity reopened. Original instrumentation and peer devices were kept.
Evidence: `work/input-latency028-normal/{result,summary,clock-pixel-summary}.json`.

## Current-page follow-up and remaining boundary

A fresh ordinary Cockdex reopen fetched the currently served interface and
started on an overview without an opened conversation. Sidebar, Settings and
outside-close results appeared earlier than the old loaded-page cases. These
were different page/data/load conditions, not an acceptance benchmark for028.
Neither the earlier transcript optimization nor a renderer cause is established
by that comparison. Evidence: `work/native-fresh028/`.

The next useful measurement must correlate production-page event/JS work with
actual changed frames, or reproduce the delay in a source-equivalent isolated
page. Repeating uninstrumented taps cannot by itself identify the cause. This
work is separate from API36.1/provider159 gray-WebView investigation and current
worker-provider compatibility.
