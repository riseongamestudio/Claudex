# Android startup/resume investigation, 025

## Current026 diagnostic addendum: Window PixelCopy

The older measurements below retain their original app/provider versions. A new
test-only opt-in in the independent `MinimalWebActivity` adds one PixelCopy
request20seconds after Activity creation. It does not modify production
MainActivity, its APK, HTML/CSS, graphics settings or the WebView layer.
The Android [PixelCopy Window API](https://developer.android.com/reference/android/view/PixelCopy)
copies from the Window surface. A successful copy is not an assertion that the
HTML is correct; the actual returned pixels were inspected.

On the same owned5558/API36.1/provider159.0.8154.58, three independent static
cycles produced one retained-content cycle and two cycles that showed HTML at
2seconds but lost its text/magenta block by5seconds. Both failed cycles stayed
white/cyan at15/19seconds, before the PixelCopy request. Actual request times
were20.123/20.032/20.025seconds after the first Activity event, not inferred from
host filename cutoffs. No script, layer/visibility/layout change or redraw was
used to induce or repair the failure.

| Cycle | Native content at19s | PixelCopy result | Copy latency | Native content at25s |
|---|---|---|---|---|
|1|HTML/text/magenta visible|SUCCESS; same visible content|50ms|Still visible|
|2|HTML/text/magenta absent|SUCCESS; same white/cyan pixels|61ms|Still absent|
|3|HTML/text/magenta absent|SUCCESS; same white/cyan pixels|52ms|Still absent|

Recorded WebView/decor/window geometry is1080×1920 at(0,0). After excluding
system-bar overlay bands, the1,900,800-pixel native19s crop and corresponding
Window copy have **zero different pixels in every cycle**. Native19s captures
ended2814/1325/1184ms before the copy request. The copy itself did not restore
either failed cycle.

This excludes an explanation confined to the display screenshot path for these
frames and places the missing content at or before the copied Window buffer.
It does not by itself distinguish Chromium, HWUI, GPU translation or a missing
child SurfaceControl. Post-copy captures are observations after that diagnostic
operation, not an untouched baseline. This is diagnostic progress, not a
production fix or a reason to ship a software-rendering workaround.

The exact test package was removed; its process is absent. The production
pairing/preferences digest and provider before/after matched. The existing AVD
was not restarted, and no other device or ADB service was changed.5558 was left
on HOME. Evidence: `outputs/android-minimal-pixelcopy-026/result.json`,
`comparison.json`, original PNGs and the reviewed test artifact receipt
`work/minimal-pixel-copy-025-artifact.json`. Independent source review checked
window-coordinate alignment, opt-in timing, status/save separation and late
callback/bitmap retirement. Only `assembleDebugAndroidTest` was built; no new
production release is implied by this test-source change.

## Bounded WebView trace follow-up

A second test-only opt-in uses Android's public
[TracingController](https://developer.android.com/reference/android/webkit/TracingController)
and [TracingConfig](https://developer.android.com/reference/android/webkit/TracingConfig)
with only ANDROID_WEBVIEW and RENDERING categories. It refuses an existing
trace and incompatible PixelCopy/software-layer opt-ins, stops its own trace
after15seconds, and considers output ready only after the provider closes the
stream. Stored bytes are capped at64MiB; errors/truncation cannot count as valid
complete output. No production tracing setting is changed.

Two startup-trace cycles retained HTML/magenta in all2/5/15/20s native images.
Both closed JSON traces are valid and untruncated (822549/878987bytes,
3982/4248events); recorded durations are15005ms. Neither is a failed visual
trace. A follow-up starts tracing6000ms after static load, with no tracing API
call beforehand, and records an explicit intended deadline plus actual start.
Both2/5s captures really precede the first tracing call, and both late cycles
also retain HTML through23s. These observations cannot establish a timing fix,
an observer-effect cause, or the cause of the earlier intermittent failure.

Quiescent static content may stop producing frames normally. Counts of draw/
frame events or the absence of a fault-named event are not proof of a healthy
or failed renderer. A future trace comparison needs an actually failed frame
and matched clock coverage; these four healthy cycles are not that comparison.
Do not repeat the same bounded captures merely to accumulate green runs.

All test packages and their processes were removed after collection. The same
5558 AVD, original provider and production preference digest were preserved;
no ADB/emulator restart, other device or live chat action occurred. Raw traces,
actual PNGs and qualified summaries are under
`outputs/android-minimal-webview-trace-026/` and
`outputs/android-minimal-webview-late-trace-026/`. No production renderer
workaround or new APK release follows from this diagnostic source change.

## Earlier025 investigation

This is a diagnostic continuation on Android023/code24, not an Android025 release.
Only root-owned `emulator-5558` was used. No production source, authentication,
network/system settings, graphics layers, chat messages or question answers were
changed. The physical Redmi listed by ADB was never targeted.

## Actual reproduction

ADB-only native captures, without instrumentation, DevTools or JavaScript
evaluation, reproduced the gray/unpainted region. In the third complete cold
launch, the Android Activity wait was1886ms; the3.000–3.266s screenshot showed
native loading70%, and6.000–6.250s showed actual catalog content. HOME followed
by the same Activity produced gray WebView captures at0.875–1.094s,
1.500–1.703s,3.016–3.219s and6.000–6.219s. These intervals are capture bounds,
not precise first-paint timestamps. Filename target delays are not actual
timestamps: earlier ADB capture calls took up to~2.5s; use each JSON's recorded
start/end bounds.

Native hierarchy collected before any diagnostic JS contained only the native
FrameLayout hierarchy and a full-size WebView `[0,63][1080,1857]`; no loading
overlay or accessible page descendants were present. A later native screenshot
remained gray. Android system bars and earlier native loading feedback painted.
This narrows the observed region; it does not identify a GPU/renderer cause.

Evidence: `work/android-startup-025-full-frames.json`,
`android-startup-025-warm3-*.png`,
`android-startup-025-resume-hierarchy.xml`,
`android-startup-025-resume-after-hierarchy.png`.

## Observer separation

The test-only `StartupResumeFixture` and two narrow existing-runner dispatches
were approved by root. Neither changes production behavior. The first fixture
used UiAutomation screenshots and HOME, and3warm cycles did not reproduce the
gray image. Actual catalog content was already visible before each readonly JS
evaluation. Those7/11/17ms evaluations cannot establish that JS healed a failure.

A second host-driven fixture made no UiAutomation calls. The host used the same
ADB HOME/start/screencap path as the failure. Within42.62s it captured gray at
cold15s and all3warm cycles. Native state before JS showed the same process,
Activity identity and navigation generation1; resumed/window-focus were true,
the WebView was shown/attached/hardware-accelerated at layer0 with correct full
bounds, load progress100%, content height684 and URL matching the saved origin.
No native loading overlay was present.

One readonly DOM evaluation after the first failed warm6s capture completed in
28ms. It reported ready=`complete`, visibility=`visible`, no boot panel, app shell
present,5856DOM nodes,357925body-text characters, viewport411×683, and recorded
first-paint/first-contentful-paint2672ms. Native screenshots500ms and2s after
that evaluation remained gray. JS evaluation alone did not restore this frame.
No DOM mutation, reload, layer switch, invalidation or synthetic fetch was used.

Evidence: `work/android-startup-025-fixture.json`,
`android-startup-025-fixture-*.png`,
`android-startup-025-host-fixture.json`,
`android-startup-025-host-*.png`.

Root approved one same-frame comparison after the failed frame was captured.
ADB before(15.328–15.547s after host launch), UiAutomation acquisition75ms,
ADB immediately after(15.969–16.172s), and ADB500ms later all contain exactly
the same gray WebView pixels. The full `[0,63][1080,1857]` WebView region has
two colors and0differing pixels across all four images. No JS, navigation,
invalidation or layer change occurred between these captures. This rules out
a capture-path discrepancy for this failed frame; simply initializing/capturing
UiAutomation did not heal it. The earlier successful UiAutomation run reflects
intermittency/timing, not evidence of a reliable fix.

Evidence: `work/android-startup-025-comparison.json`,
`android-startup-025-comparison-pixels.json`,
`android-startup-025-comparison-uia.png`,
`android-startup-025-host-comparison-adb-*.png`.

## Uninstrumented resources

The actual catalog was visible for the corrected process-CPU samples. Android
`getconf CLK_TCK` returned100. Process CPU was12.73%,6.01%,4.98% of one core over
8.640/8.657/8.640s; background was0.70% over8.625s. The first interval included
transient RenderThread5.67%; subsequent RenderThread values were0.69%/0.69%,
main thread0.81%/0.58%/0.46%, and NetworkService1.85%/2.19%/2.43%. Thread reads
are sequential and took~0.6–0.7s, so their deltas need not sum to the process
delta. Separate Chromium processes and whole-emulator/host load are excluded.
This does not reproduce sustained53% CPU or establish a stable hotspot/battery
result. Main-process snapshot PSS123079KiB/RSS269216KiB excludes renderer memory.

The first probe's CPU collection had an incorrectly quoted remote `sh -c`
command and read main-thread stat as process stat. Its CPU array is explicitly
marked invalid; use only `android-startup-025-cpu-corrected.json`. Its image and
pairing-hash observations remain valid.

Evidence: `work/android-startup-025-cpu-corrected.json`,
`android-startup-025-uninstrumented.json`.

## Scope and next gate

Pairing identity hashes matched before/after each uninstrumented run. No
production APK was installed; only a test APK was installed on5558. Instrumented
runs intentionally restart the app process, so they do not attach to or prove
the exact earlier failing process. Native gfxinfo observed50frames, all janky,
but these were cumulative since that process startup and must not be quoted as
the short CPU interval's frame rate. Startup logs included emulator EGL config
fallback and skipped-frame warnings; these alone do not establish causality.

The gray presentation defect is confirmed and remains open. A completed DOM,
recorded paint entry and native geometry do not establish visible presentation.
These observations do not yet isolate a specific incorrect application lifecycle
call or a safe production fix. In particular, the readonly JS evaluation did
not restore the frame, and a speculative layer/forced-redraw change is not
justified. Root owns the next causal isolation and any production delta.

All three test-only builds compiled successfully. Only the test APK was installed
on5558; the production APK and `MainActivity.java` remained unchanged. At handoff,
the20exact test cache files and `com.riseon.cockdex.test` were removed, absence
was verified, pairing identity hash still matched, and5558 was left on HOME.
`work/android-startup-025-cleanup.json` records the exact removed names and proof.

## Isolated draw-request follow-up

Root approved a further test-only causal probe, with no production edit. Android's
[WebView visual-state callback documentation](https://developer.android.com/reference/android/webkit/WebView#postVisualStateCallback(long,%20android.webkit.WebView.VisualStateCallback))
describes readiness for the next draw; the callback itself is not a screen
presentation receipt. The old mixed invalidate/layout experiment could not
identify which action mattered, so the new fixture exposes individually logged
`web.invalidate()` and visual-state-callback→`web.postInvalidateOnAnimation()`
actions, without a layout request, layer change or reload.

Three independent cold processes were observed: PID6993 and7554 painted normally,
and PID7233 reproduced the gray baseline. The failed baseline stayed at2colors
after the2s control wait. `web.invalidate()` alone produced another window-tree
draw(count14→15), but native captures0.750–0.938s and2.266–2.500s after the host
acknowledgment remained gray. The subsequent visual-state callback completed in
19ms and requested `postInvalidateOnAnimation()`; window-tree draw count became16,
but0.750–0.938s and2.250–2.453s captures still contained only the same2colors.
Native PID/activity/navigation generation/origin/geometry remained unchanged.
No diagnostic JS was evaluated in these runs.

The draw observer counts the window's view-tree traversal, not `WebView.onDraw`
or successful GPU presentation. The two normally painted processes received no
intervention. Only one independent failed baseline was obtained within the
approved3cycle bound, so repeated-healing evidence is absent. These observations
reject the simple missing-window-draw hypothesis for that failed frame and do
not justify shipping either action as a fix.

Evidence: `work/android-startup-025-draw1.json`, `android-startup-025-draw2.json`,
`android-startup-025-draw3.json`, and their exact named native PNGs. The updated
test APK compiled successfully and was then removed again; its one remaining
test cache JSON was removed, pairing hash matched, and5558 returned to HOME.
`work/android-startup-025-draw-cleanup.json` records that final cleanup.

Root then approved one additional bounded process for the old mixed experiment's
remaining layout operations. PID8012 reproduced an independent failed cold
baseline at11.625–11.860s; a2s control wait remained gray. `web.requestLayout()`
alone did not restore it at0.734–0.922s or2.250–2.484s after acknowledgment.
`root.requestLayout()` alone subsequently also failed at0.609–0.797s and
2.265–2.437s. All captures retained2WebView-region colors. No JS, invalidate,
layer change or reload was used. `work/android-startup-025-draw4.json` and its
native PNGs record these states. Cleanup was repeated and verified in
`work/android-startup-025-layout-cleanup.json`.

All individual draw/layout hypotheses tested so far failed on an actual gray
baseline. The earlier mixed experiment's success is not a reproducible isolated
fix; it may have depended on timing or a combination not established here. No
production workaround was added.

## Documented visibility-handoff follow-up

Three more independent gray baselines tested the documented attached-INVISIBLE
WebView→visual-state callback→VISIBLE protocol. No reload, graphics layer change,
explicit invalidation, layout request or reattachment was used. Each failed
baseline remained gray after its2s control wait. Baseline5's callback completed
in140ms, baseline6's in95ms, and baseline7's in151ms. Baselines5 and7 remained
gray at both~0.5s and~2s captures after acknowledgment. Baseline6 remained gray
at~0.5s; its later readonly record command had no acknowledgment, so no2s frame
is claimed. The host safely finished that fixture and did not replay its
visibility action. Command-file publication was made atomic for baseline7.

The readonly pre-handoff style probes showed ready=`complete`, document visible,
no boot overlay,5859nodes, visible full-size html/body/app-shell, opacity1, and a
center hit on a visible `.card-project` rectangle with nontransparent text color.
Computed body background was`rgb(32,33,36)` and`--bg:#202124`. This is explained by
`app/chat-shell.css` overriding the base `index.html` theme; a mismatch with the
base default `#151619` was not evidence of incorrect presentation. Native
`FLAG_SECURE` was false and `getContentSensitivity()` returned0 on API36.

The style probe itself did not restore the gray image. Native PID/activity,
navigation generation1 and origin equality remained stable; the WebView returned
to visible and retained its dimensions. The tests do not distinguish a CSS
ancestor/snapshot/compositing condition from WebView presentation. Full ancestor
style chains and view-transition pseudo-elements were not captured because the
root requested them after the final compiled fixture was already running; a
further rebuild/baseline was deliberately not added beyond the approved bound.

Evidence: `work/android-startup-025-draw5.json`, `android-startup-025-draw6.json`,
`android-startup-025-draw7.json` and their named screenshots. The incomplete host
observation in6 is explicitly marked. Test APK and the final cache JSON were
removed, pairing hash matched, and5558 was left on HOME; see
`work/android-startup-025-visibility-cleanup.json`. No production fix is proposed
from this failed handoff experiment.

## Ancestors, native/static controls and attachment isolation

Two more independent processes were observed(PIDs9916/10288). The first was a
confirmed gray baseline after2s control wait; the second painted normally and
received no intervention. The full readonly center-element ancestor chain,
html/body/shell styles, before/after pseudo-element styles and view-transition
styles were captured before the first intervention. The chain had opacity1,
visible text fill, no filter/transform/clip-path, and full-size visible ancestors.
The card article used content-visibility:auto and containment layout/style;
the activeViewTransition API was present but returned no active transition.
This rules out the specifically observed hidden/transparent ancestor states,
not every possible CSS/compositing defect.

In the same failed Activity, a150px native yellow TextView and400px static
WebView were added as overlays without resizing/reloading the original. Native
text painted black on yellow(224colors in that band). The new WebView was shown,
attached, hardware-accelerated, layer0,1080×400 at `[0,1457][1080,1857]`, and load
progress100%. After~2s its entire432000pixel region was still exactly cyan with
no HTML text or magenta block, although its exact fixture HTML requests black
30px text, an h1 and a100px magenta div on cyan. The original catalog meanwhile
painted in the unobscured middle region(1205colors). Removing/destroying both
controls returned the original region to a1color gray frame after2s.

The original WebView was then removed and re-added at its same parent/index with
the same layout params, without navigation/reload/layer changes. Its~0.5s capture
showed the root background; by2.141–2.422s after acknowledgment the catalog painted
(1275colors). Readonly DOM before/after retained documentEpoch1797098793491,
5864nodes,356877body-text characters, the same path/hash length, navigation
generation1, paired origin, Activity identity and PID. This is one positive
observation after a native attachment intervention, not a consistently reproduced
causal fix. The temporary controls themselves changed original presentation, and
the later no-intervention recovery below adds a timing confound.

Evidence: `work/android-startup-025-draw8.json`, `android-startup-025-draw9.json`,
their screenshots, and `android-startup-025-controls-pixels.json`. The test APK
and cache were removed afterward with pairing retained;
`android-startup-025-controls-cleanup.json` records that boundary.

## Content-visibility-only intervention and spontaneous recovery

Root approved two further independent processes, with no native presentation
actions mixed in. PID10659 remained gray through baseline,2s control and readonly
ancestor capture. The fixture changed only inline content-visibility on348article
elements to visible!important(120had computed auto beforehand). It stayed gray
at~0.5s,~2s and4.954–5.204s. All348original inline values/priorities were restored,
120computed auto returned, the document epoch stayed unchanged, and the next2s
capture remained gray. No native invalidate/layout/visibility/attachment action
was issued in this run.

PID11024 provides a critical control: its initial11.938–12.188s native capture
was gray, but the14.547–14.875s capture painted the catalog(1578colors) during
the wait alone. It received neither CSS override nor native intervention.
Therefore a later paint after any isolated action cannot by itself establish
that action as the cause. The failed content-visibility intervention does not
justify removing that optimization from production.

Evidence: `work/android-startup-025-draw10.json`, `android-startup-025-draw11.json`
and named native PNGs. All temporary DOM styles were restored. The test APK and
cache were removed again, pairing hash matched,5558 returned to HOME and no
test actor remained; `android-startup-025-content-cleanup.json` is the final
cleanup receipt. Production code remains unchanged.

The narrow next useful measurement is time-to-spontaneous-presentation on
matched no-intervention baselines versus an attachment intervention, preserving
document/Activity identity and using a fixed cutoff. Existing one-off recovery
cannot support shipping a detach/reattach workaround. A static-control capture
held longer than2s would further distinguish delayed static first presentation
from permanent missing HTML text. No such additional run is claimed here.

## Independent default-WebView Activity reproduces presentation loss

Root approved a test-APK-only `MinimalWebActivity`, declared only in
`android/app/src/androidTest/AndroidManifest.xml`. It uses a newly created default
WebView, full-window stable geometry, static inline HTML with black text/cyan
background/magenta block, no backend, no Cockdex CSS, no JS, no renderer settings
or layer changes. It does not use the Cockdex Activity lifecycle/overlay code.
Its exact HTML, wall clock/uptime events and pixel captures are retained.

Two cold minimal processes were compared at host launch+0.5/2/5/15s. PID11390
showed static text/magenta at5s and15s. PID11516 showed complete static text and
magenta in the2.000–2.234s capture, but lost that HTML by5.000–5.219s and remained
incorrect at15.000–15.250s: only a white upper region/cyan lower region remained.
There was no navigation, input, pause, layer mutation or corrective intervention
between those captures. Native event samples kept1080×1920 geometry,
shown/attached/hardware-accelerated, layer0 and progress100%.

For the second minimal process, page-commit-visible occurred1852ms after host
launch, visual-state callback1878ms, frame-commit callback2707ms. Thus even an
observed frame-commit event preceded the later incorrect5/15s pixels. The first
process callbacks were1997/2051/2216ms respectively. The scheduled15s Activity
sample occurs15s after Activity creation, later than the host15s cutoff, so no
such sample is claimed in these harvested reports. Callback timing is not
substituted for visible content.

After root confirmed PC025 backend install healthy, two unchanged Android023
original-app cold runs were sampled at the same cutoffs. PID11646 showed native
loading70% at5s then a blank native capture at15s. PID11793 showed actual catalog
at5s then blank at15s, without intervention. This comparison was delayed until
after backend installation to avoid a known disconnect during the sample.

Evidence: `work/android-startup-025-minimal.json`,
`android-startup-025-minimal{1,2}-*.png`,
`android-startup-025-original-matched.json`,
`android-startup-025-original-matched{1,2}-*.png`.

The rendering failure therefore exists beyond Cockdex's CSS, backend and
original Activity implementation. It does not yet identify whether the WebView
provider, emulator graphics translation or another emulator presentation layer
is responsible. No production redraw workaround is justified by this evidence.

## Provider/renderer evidence and supported diagnostic route

Live5558 readback: Android16/API36; current/preferred WebView provider
`com.google.android.webview159.0.8154.58`, code815405808; emulator37.2.13.0,
build16740729. SurfaceFlinger reports Android Emulator OpenGL ES Translator
(Google SwiftShader), GLES3.0/SwiftShader4.0.0.1. EGL property=`emulation`, Vulkan
property=`ranchu`; `cmd gpu vkjson` reports Goldfish GFXStream
(llvmpipe LLVM21.1.2,256bits), while SurfaceFlinger says
`vulkan_renderengine:false`. These describe different API paths, not proof that
the WebView necessarily uses either path for each failing frame.

Only selected graphics/provider log lines were retained. The failed minimal
run includes EGL_BAD_CONFIG messages for unsupported ES3.2/ES3.1, HWUI's
101010-2 initialization warning and unknown dataspace0. The successful run also
has HWUI initialization/dataspace warnings, so these messages alone do not prove
the failure's cause. No renderer-process-gone callback occurred in the captured
minimal report. `android-startup-025-renderer.json` and
`android-startup-025-vkjson.json` preserve sanitized renderer properties; each
run report contains its selected graphics logs.

The installed emulator's `-help-gpu` supports auto/host/software/lavapipe/
swiftshader/swangle. Android's official
[acceleration documentation](https://developer.android.com/studio/run/emulator-acceleration)
describes these renderer choices, and its
[page-rendering troubleshooting](https://developer.android.com/studio/run/emulator-troubleshooting)
documents a `-feature -Vulkan` compatibility diagnostic. A controlled alternate
renderer or Vulkan-disabled launch of only owned5558, with the same provider,
app data and exact minimal/static test, is now a meaningful next isolation.
No emulator restart, provider replacement, renderer change or system setting
change was performed in this investigation.

The test APK and its independent process/data were removed after harvesting;
pairing hash still matched,5558 was left on HOME and no test actor remained.
`work/android-startup-025-minimal-cleanup.json` records this final boundary.

## Emulator-only Vulkan compatibility A/B and restoration

Root authorized a single emulator graphics A/B. Preflight verified serial5558
was exactly `cockdex_fcm`, emulatorPID71724/qemu64732 with their recorded birth
times/images/arguments, HOME, no test package, and the existing pairing digest.
The original arguments were `-avd cockdex_fcm -port 5558 -no-window -no-audio
-no-boot-anim -gpu software -no-snapshot-load -no-snapshot-save`. Only
`-feature -Vulkan` was appended for the diagnostic launch. No other serial,
ADB server, emulator, device, provider, app production binary or config file
was changed. The exact command lines/executable/config hashes/environment hash
and relevant renderer environment values are in the activation receipt; secret
environment values are not dumped.

The old exact processes exited after `adb -s emulator-5558 emu kill`. The hidden
detached diagnostic launch became emulator38520/qemu30812 and booted in31.359s.
The foreground receipt collector hung after launch because of an inherited
subprocess pipe; its PowerShell launcher had already exited and the emulator was
healthy. Only the exact owned collectorPID13256 was stopped after birth/command
verification; no launch was retried. Actual process/guest readback recovered the
receipt. A later file-backed launcher avoided this collector problem.

Diagnostic readback confirmed unchanged pairing/provider/config, same GLES
SwiftShader, emulator log `Feature 'Vulkan' ... 'disabled'`, and guest Vulkan
device list empty(before:1). The identical minimal test APK and unchanged
original app then ran two cold cycles each, with real2/5/15s captures retained:

| Surface | Original software/Vulkan-enabled launch | Vulkan-disabled diagnostic |
|---|---|---|
| Minimal static run1 | Text/magenta visible5/15s | Visible2/5/15s |
| Minimal static run2 | Visible2s, lost HTML5/15s | Visible2/5/15s |
| Cockdex original run1 | Native loading70%@5s, blank15s | Catalog visible5/15s |
| Cockdex original run2 | Catalog visible5s, blank15s | Blank5/15s;5s includes a system data-warning heads-up overlay |

The diagnostic original run2's812colors at5s came from that system warning,
not partial application content. No warning was dismissed and no network/data
settings were changed. Native image inspection, not a color threshold alone,
determines these labels. The small sample improved some frames but did not
eliminate the failure; it cannot establish a reliable fix or isolate Vulkan as
the root cause.

After cleanup, only diagnostic emulator38520/qemu30812 were gracefully stopped.
The exact original arguments were restored using a hidden detached launch.
Fresh emulatorPID16352(birthUTC2026-12-12T18:24:58.228Z) and qemu26160
(birth18:24:58.278Z,parent16352) booted in27.812s; same pairing/provider/config
hashes were verified, guest Vulkan device count returned to1, test package was
absent and5558 was left on HOME. No test/build/driver actor remains. This live
emulator is intentionally preserved across Desktop reload coordination.

All A/B launch/restoration receipts, selected logs, matched native images and
JSON are under `work/android-startup-025-vulkan-off/`, particularly
`activation.json` and `restoration.json`. The production Android source is
unchanged. No further graphics experiment or restart was performed after this
restoration; any later host/swangle comparison requires a new bounded scope.


## Emulator-only swangle diagnostic

After the user restarted Desktop, the owned original emulator was restored with
the same AVD/data/provider. Root approved a further bounded renderer test with
one argument change: `-gpu software` to `-gpu swangle`, leaving Vulkan at its
original setting. Exact old process identity was checked before graceful shutdown.
The hidden diagnostic launch was emulator18192/qemu7320, booted in26.09s.
Pairing digest, provider and AVD config hash matched before/after. SurfaceFlinger
still reported SwiftShader GLES; guest Vulkan device count stayed1. These
readbacks do not establish that every renderer path was identical.

Three independent default-WebView static cycles and three unchanged Cockdex
cycles were captured natively at2/5/15s. Minimal run1 retained text/magenta through
15s. Minimal runs2/3 showed text/magenta at2s but lost HTML at5/15s, leaving only
cyan or white/cyan. Original runs1/2 showed native loading at2s and blank/gray
content at5/15s; original run3 painted the catalog at5/15s. Visual inspection
confirmed these states; no system warning overlay was mistaken for app content.
This bounded test does not support swangle as a reliable fix. No production
Android source or app binary was changed.

After harvesting, the test package was removed and only diagnostic18192/7320
were gracefully stopped. Exact original software arguments were restored with
new emulator26700/qemu29020, boot22.97s. Pairing/provider/config remained unchanged
and5558 was left on HOME. Evidence, precise capture bounds, sanitized graphics
logs and restoration proof are under `work/android-startup-025-swangle/`.
