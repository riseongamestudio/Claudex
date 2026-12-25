# Claudex 0.1.18 validation, 2026-12-12

Latest Windows build is installed. Android code19 debug is installed on dedicated
`cockdex_fcm` emulator5558; signed release APK is built. OPPO was unavailable and
has not received this version. No commit, push or publication was performed.

## Actual runtime checks

- `work/installed-018.json`: installed version, FCM available, canonical auth
  writes reach `~/.cockdex/control-auth-sessions.json`, no persistence error.
  A disposable paired cookie and exact CSRF survived actual app shutdown/relaunch;
  the second test cookie was revoked through the real LAN endpoint.
- `work/emulator-pairing-018.json`: original emulator cookies authenticate;
  server ID and proof secret are unchanged. Existing pairing needed no approval.
- Startup registry/settings report enabled, tray-only, matching installed EXE.
  Fake-registry tests also preserve an explicit off choice and window mode.
- `work/pair-toast-018-runtime.json`: actual Windows notification history has
  Approve/Reject; invoking its registered Reject protocol resolves the exact
  request. Fixed ShellExecute adding `/` to the URI before launcher validation.
- `work/018-keyboard.png`: with Android IME open, composer bottom363 is inside
  visual viewport375 CSS px. Enter changed30 lines to31 without submitting.
- `work/attachments-018-runtime.json`: actual Android document and image pickers
  delivered file context and native image data through a disposable Relay fixture.
  Zero model calls. Clipboard paste has JS coverage; native Windows CF_HDROP is
  built but has not been tested against an actual Windows clipboard.
- `work/upload-018-runtime.json`: temporary outgoing row showed Sending; after
  transcript echo there was exactly one user message and zero outgoing duplicates.
  Selected passage rendered as a quote without generated Markdown headers.
- `work/lifecycle-018-runtime.json`: pause during a deliberately delayed proof,
  then resume, completes the selected navigation and clears native loading.
  Earlier generation cancellation stranded the previous page behind the loader.
- `work/completion-018-runtime.json`: real FCM completion notification arrived
  on the dedicated emulator in1390ms and was removed after testing. This proves
  FCM/Android delivery, not the entire native Desktop completion lifecycle.
- Original conversation auto-load, visible thoughts between tool groups and
  orphan result expansion have regression coverage with actual temporary JSONL.
- Raw Tailscale IP8765 returns404 on this PC; configured `.ts.net` route returns200.
  Discovery now advertises bound backend interfaces plus configured proxy DNS;
  Android prefers saved tailnet DNS over raw IP. Original OPPO-hotspot topology
  is unavailable; no claim of reproducing it. Emulator was restored to real LAN
  PC and authenticated without another pairing approval.
- Frozen empty-profile smoke and current bundled-engine initialize/list/readiness
  plus auxiliary stdio passed without models or Desktop attachment. Reports:
  `work/018-relay-engine-metadata.json`, `work/018-relay-auxiliary.json`.

## Pending work and limits

1. Existing Codex owner still uses0.1.17 passthrough. New0.1.18 helper is staged;
   owned `CODEX_CLI_PATH` is updated. Canonical reviewed plan and active registry
   are under `~/.cockdex/desktop-relay`. Restart request is pending. The previous
   restart really happened; it hit stale registration. Do not close other chats.
2. After reload, prove native human text/image/file delivery and original native
   question/permission resolution while Edge works in the same session. Neither
   a fixture nor notification disappearance nor delegated messages prove this.
3. Genuine Claude sender chips in Codex Desktop remain host-controlled; its
   inter-chat API exposes no label/icon override. Human native input addresses
   phone carrier attribution once Relay is active. Never spoof caller identity
   or silently turn Claude text into human messages.
4. First pre-upgrade local test cookie was absent after AppData migration; original
   emulator cookies are preserved and authenticate. Do not merge old stores or
   claim every historical device recovered. One interrupted QA run left a hashed
   paired test session with no push; its bearer existed only in the terminated
   process. Do not guess which unknown user sessions to remove.
5. Other chats' broad recursive cleanup failures examined were policy rejections
   before execution. Literal file/empty-directory cleanup works; platform review
   remains mandatory. No Explorer fallback or security bypass was introduced.

## Browser coordination

Root live inventory found Salesforce tab204559471 on correct RiseOn extension.
It belongs to Planka's browser session; Root did not steal it or change profile.
Planka tried the supported `cdp` capability, but Page.handleJavaScriptDialog also
times out in Emulation.setFocusEmulationEnabled. Planka read the alert through
official native UI, but clicking OK was then blocked by URL verification; it
stopped as required. Alert is not confirmed resolved. Preserve Salesforce and
Trailhead forms and unrelated Play Console tabs; do not disable verification.

Disposable upload stores were removed file-first/empty-directory-first with
literal PowerShell paths, without Force/Recurse or Explorer. The fixture server
and its ADB forwarding were stopped. Dedicated emulator state is restored to the
paired real PC; other emulators/devices were not modified.
