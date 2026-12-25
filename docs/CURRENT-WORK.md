# Claudex maintainer status

## Windows and Android 0.1.39

The sidebar now combines the recent heading even with older sessions present.
On a read-only API 36.1 emulator with Google WebView 159.0.8154.58 and SwiftShader,
three of four original resume captures were blank after three seconds. A visual
state callback alone did not fix it. With the guarded recovery in the debug
build, three cold starts and three resumes showed content at all 15 sample
points. The signed APK upgraded an API 34 emulator from 0.1.34 and preserved
the paired connection and an unsent draft across a subsequent Home and resume.
No physical phone or other WebView provider is covered by these measurements.

## Windows 0.1.38 tray recovery

The tray retains its own backend process handle and observes abnormal exit.
Run tests/verify_backend_recovery.py and scripts/smoke-backend-recovery.py
with a frozen executable for crash recovery and explicit shutdown coverage.
This covers a surviving tray. The cause of the earlier full process loss
during a Desktop update is unconfirmed.

## Windows 0.1.37 composer update

[Composer changes](release-0.1.37.md) are served by the Windows host.
On Android API 34 with the soft keyboard open, individual taps opened the
context panel, model picker and attached image. Removing the image left
the keyboard open. Search and status opened from their respective icons.
The live host served the same six UI assets as the local build. Android acceptance uses the emulator.

## Historical activation of Windows 0.1.36 and Android 0.1.34

[Windows 0.1.36](https://github.com/riseongamestudio/Claudex/releases/tag/v0.1.36)
was installed. The public ZIP and checksum file were downloaded without credentials
and verified against commit 0f964ad. The installed updater selected
[Android 0.1.34](https://github.com/riseongamestudio/Claudex/releases/tag/v0.1.34)
for a 0.1.16 client and offered no update to a 0.1.34 client.

[Chat navigation and commands](release-0.1.36.md) include transcript previews,
the latest-message button and accessible icon controls. The new relay was tested
with an isolated engine on 11 catalog models. Changing and clearing a service
tier on a temporary thread preserved its other settings. The installed Windows
backend passed native send capability inspection. The registered restart succeeded on 2026-12-13. After Codex moved from
26.1209.2770 to 26.1209.5187, the installed relay followed the bundled engine.
The engine path, digest and automatic upgrade evidence were the only changes
to the staged plan. The live Claudex thread returned its actual goal, model
and effort, 12 models and 83 command descriptors. These counts describe the
catalog. Availability depends on the selected model and thread state.

Three active sessions each received one resume message after the
restart and executed commands. The temporary recovery heartbeat was removed.
Evidence is in work/lifecycle-controls036/verified-after-update.json and the
per-thread dispatch records. Previous receipts cannot authorize another restart.

## Historical observations

The original chat's installed033 read-only search returned two exact matches.
A cold query took about9.2seconds, append validation about0.8seconds, and a warm
cache hit about63ms wall time; these observations were made while its roughly
508MB source was active, not under a controlled latency benchmark. Source changes
can return an explicit409 retry; cold parsing is not eliminated.

[0.1.34](release-0.1.34.md) removed the 12-image display cap and repaired
thumbnail queue rejection. [0.1.35](release-0.1.35.md) introduced Markdown
tables and compact selectors. See the 0.1.39 measurements above for WebView recovery.

The following025/026 observations are historical acceptance evidence, not the
current installed version or proof that every requirement is complete.
The published025 baseline has
source tag `b8021b10d907aa5eb40df05b83fd519572d18e01`. All three public assets
were downloaded without credentials and their hashes matched the release
manifest. Legacy Android016/023 update checks offer025. The overall development
goal remains active; a release does not certify every historical requirement.

Windows026 is installed and adds prompt open-window exit feedback and readable
native agent report bodies, without changing Android025 or the live Desktop Relay.
Its two public assets were independently downloaded and hash-verified; installed
legacy phone update requests still correctly select Android025.
See [026 notes](release-0.1.26.md) and the [refreshed025 requirement audit](completion-audit-025.md).

## Verified in this release

- Native Relay ownership follows engine exit, retires only its exact epoch,
  conservatively protects unknown owners, and cannot wait forever on inherited
  stdout. Source and real-OS fixtures, frozen engine smoke and one coordinated
  registered-application reopen passed.
- Actual Android one-tap messaging produced one native user item and reconciled
  its temporary echo. Original async answers, including nine questions in one
  submission, resolved through the genuine native request.
- Android023-to025 upgrade retained pairing without another approval. Native
  Back restored the list/filter/view. Long question content and incoming-message
  expansion were observed in the actual API34 application.
- Retry preserves same-origin fragments and ignores stale preparation callbacks.
  Focused JVM tests cover late callback ordering. A genuine offline error and
  native Retry recovered the same paired server; this runtime test used the base
  origin, so selected-fragment recovery retains JVM-only coverage.
- Fresh source filters include CLI and Desktop; explicitly saved filters remain
  intact. Focused preference/API/rendering regressions passed.
- Read-only conversation reconciliation preserves a visible question's viewport
  anchor and its existing controls. Independent fixture review passed; a native
  screenshot comparison retained the selected radio within approximately1pixel
  across a visible incoming-history update.
- Complete packaged worker/backend/APK/discovery/native WebView2 smoke checks
  passed. Internal working files, credentials and signing material are not
  distribution inputs.

## Remaining verification and development

- The 0.1.39 gray-frame recovery is limited to the affected emulator and
  WebView combination. Other devices retain standard rendering.
- Optional worker ingress remains disabled. The source now checks the registered
  thread's provider at the gateway and again at the owner before dispatch.
  A trusted production route reader and authenticated replay support remain
  unavailable. See [provider checks](worker-provider-history-preflight.md).
- With the installed engine from Desktop 26.1209.5187, run
  `python tests/verify_engine_approvals.py <engine>` for native file rejection,
  empty network grant and command cancellation. A local scripted model feeds
  the ephemeral engine. The test checks the three resolved IDs, native tool
  outputs, file absence and interrupted turn. No command is granted.
- `python tests/verify_real_engine_elicitation.py <engine>` exercises six
  original MCP responses through a local stdio tool and the native engine.
  Form and URL accept, decline and cancel reach the caller. No browser opens.
  Both tests use private homes and the source Relay, not an approval in a
  user's active chat or a physical device tap.
- On API 34, the public APK upgraded 0.1.34 to 0.1.39. During Wi-Fi to emulated
  cellular and back, the open chat continued updating without a new pairing
  prompt and retained its draft. The PC address remained fixed. Physical
  devices are outside the requested Android acceptance scope.

Release notes: [0.1.25](release-0.1.25.md). Public interface and verification
references remain in the corresponding feature/runbook documents.

Local operational continuity is recorded separately in
`work/private/continuation-025/RESUME.md` and the older full notebook
`work/private/continuation-025/CURRENT-WORK.md`; those local-only files are not
distributed. Do not infer live process state from any historical checkpoint.
