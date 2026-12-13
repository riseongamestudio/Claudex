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

## Passive hooks on the actual production page

The test-only `PageInputProbeInstrumentation` targets the installed,
nondebuggable production025 APK. A separate invocation-local test package was
signed with the existing release certificate; the production APK, its signing
configuration and the older test package were not replaced. The runner uses
the existing notification route to this diagnostic's own chat, then installs
passive capture/bubble listeners, a bounded long-task observer and rAF markers.
It records numeric clocks, fixed target labels, state flags and geometry only.
It does not record conversation text, URLs, authentication or paired identity.
No app event handler or DOM style is patched.

Ownership is fenced by the original document/origin, the exact Root route
(`s || control`) and a per-invocation stamp. Event/task arrays are capped at64,
the report at64KiB, evaluations at3s, observation at30s and the invocation at60s.
Cleanup removes only the owned listeners, observer, rAF callbacks and namespace.
Target coordinates are unavailable while offscreen or while an ancestor's
animation is active; the external driver performs all three physical taps.

The first attempt stopped before Settings input because its button was still
offscreen during the drawer animation. Scoped cleanup then force-stopped the
owned target to remove uncertain hooks. Its `Process crashed` instrumentation
message is cleanup-induced evidence, not an independently observed product
crash. This attempt is incomplete and excluded: `work/page-input028/`.

Two subsequent trials completed with different fixed observation cadences:

| Measurement | 200ms observation | 6000ms observation |
|---|---|---|
|Initial DOM node count|1287|1246|
|Sidebar click capture to bubble|16.3ms|9.4ms|
|Settings click capture to bubble|85.3ms|75.8ms|
|Backdrop click capture to bubble|9.7ms|7.9ms|
|Pointer timestamp to capture, sidebar/Settings/backdrop|10.0/18.6/13.7ms|8.7/89.2/14.1ms|
|Observed long tasks|79/51/98ms|100/89ms|
|Settings first changing capture|787–1028ms|915–1220ms|
|Settings settled capture|1110–1429ms|1302–1665ms|
|First captured absence after backdrop tap|793–1219ms|469–841ms|

Click intervals use the page's own performance clock and include synchronous
listeners plus probe overhead; they are not isolated handler CPU measurements.
Settings is already open at click bubble and closed at backdrop click bubble.
Capture windows use only host time relative to the corresponding tap-command
start. The two domains must not be subtracted to invent a JS-to-pixel duration.
rAF callbacks likewise do not establish pixel commit.

Both receipts report completion, confirmed hook cleanup, the unique test package
absent, and byte-identical production/older-test APKs before and after. The
ordinary Activity was reopened after each run. In the200ms case, later close
captures show Android HOME after `Instrumentation.finish(0)` ended its target;
these frames are not evidence of a product crash or extended close latency.
Final separate readback after the6000ms run shows the ordinary All Sessions UI
and no unique test package.

The live data/node count differed between trials, and peer load, page evaluation
and sequential screenshots remain confounds. Lower-frequency observation did
not expose a3–4s JavaScript blockage in this pair of observations. It neither
proves the earlier delay's cause nor establishes that production responsiveness
has been fixed. No production change or Android release resulted from this
diagnostic. Evidence: `work/page-input028-{settled,slowpoll}/result.json`,
`work/page-input028-poll-comparison.json` and `work/page-input028-final.png`.
Independent review verified both sets of27 PNG digests and timing arithmetic.
It caught and corrected the derived comparison's backdrop label: a final false
open flag is a successful true-to-false state change, not an unchanged state.
The slow driver's inherited `observer_effect` text still says200ms in its raw
receipt; the invocation and runner report establish6000ms. This discrepancy is
annotated in the derived comparison without rewriting the original evidence.
The event timestamp-to-capture delta is not a measured native dispatcher queue.

The remaining useful boundary is layout/frame production, composition and
capture under a source-equivalent page/load. Repeating the same tap trials or
shipping a speculative redraw/layer workaround would not identify that cause.
This remains separate from API36.1/provider159 gray-WebView investigation and
current worker-provider compatibility.

## Bounded Window/composed-pixel follow-up (029)

A later test-only opt-in adds a fixed32×32 physical-pixel tile in verified blank
Settings padding. The baseline is captured before input; the tile is accepted
only after the real dialog is opaque and its entrance animation has finished.
CSS/viewport-to-native Window/screen offsets are validated before and after the
observation, along with the existing exact route/document/owner fences. No app
style, handler, layer or renderer setting is changed.

The finite schedule permits at most eight Window PixelCopy requests, one
UiAutomation composed screenshot and one conditional visual-state request. It
first samples the Window, then brackets one composed screenshot with two Window
copies. Only unchanged baseline pixels on both paths permit the explicitly
labelled visual-state intervention. All bitmaps stay in RAM and are recycled;
only numeric aggregates for the blank tile leave the sampler. No full-screen
bitmap, text, OCR or PNG is saved. RGB tolerance3 and flat-tile range6 were
declared before runtime, with non-overlapping baseline/expected classes.

One trial on the existing owned API34 device completed:

- Baseline tile was uniformly32/33/36; the opaque modal target was39/41/45.
  All five post-open Window samples and the one composed sample matched the
  latter class. Six Window requests include the original baseline.
- The first post-open PixelCopy request/callback took12ms. The later composed
  screenshot call took271ms and its before/after Window samples also matched.
  These durations measure API intervals, not when pixels first appeared.
- Settings capture-to-bubble was94.2ms. The JS/native evaluation handshake
  bounded the performance-clock mapping by184ms; the first changed Window
  sample's request/return fell1030.2–1226.2ms after click capture under that
  conservative mapping. It was already changed there; earlier frames were not
  sampled. This is not a lower bound on latency or a physical-input timestamp.
- The sampler exited through `windowAndScreenOpen`, without issuing the
  visual-state intervention. Post-route/geometry validation and hook cleanup
  passed. Pending PixelCopy/screenshot/VSC counts were zero. Callback-thread
  quit was requested, but the immediate retirement snapshot still reported it
  alive; no joined-thread claim is made. The screenshot worker was no longer
  alive. The unique test package was removed, both production/older-test APK
  hashes were preserved, and the ordinary Activity reopened.

Android's [PixelCopy API](https://developer.android.com/reference/android/view/PixelCopy)
observes a Window's queued surface buffer. The
[visual-state callback](https://developer.android.com/reference/android/webkit/WebView#postVisualStateCallback(long,%20android.webkit.WebView.VisualStateCallback))
indicates readiness for a subsequent draw. Neither is proof of physical display
presentation. This single blank tile cannot establish complete dialog rendering,
screen readability, a general latency bound or the older3–4s failure's cause.
Observation starts after a settled DOM read and still perturbs scheduling; the
native evaluation upper endpoint also includes the instrumentation thread's
wake-up time. There was no screenshot-train load in this trial, but it was not
a matched load comparison or a reproduced bad-frame case. Repeating healthy
Window samples is not the next useful gate.

Evidence: `work/window-probe029/{result,summary}.json`, the untouched original
instrument log and `work/window-probe029-artifact.json`. No production release
contains the diagnostic runner/helper.
