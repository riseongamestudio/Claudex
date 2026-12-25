# Native desktop pet integration

`pet.py` is an optional dedicated Windows process. Importing it creates no window
or worker. The frozen executable's explicit `--pet` branch must call `child_main()`
before any backend/WebView initialization. The backend owns `PetManager`, which
starts one child only after the user enables it. No automatic asset download or
placeholder character is used.

## Desktop controls and API

The pet owns one compact, rounded dark Win32 panel with custom GDI icons and rows
on the same message thread. Its collapsed pill is 132×36 logical pixels: pencil,
bell/count and chevron only. The pencil opens a dark borderless native edit;
Enter sends and Shift+Enter inserts a newline. IME composition confirmation does
not send. The bell shows an activity tray sorted Needs input, Blocked, Ready,
Running. Clicking a row opens that exact chat. Chevron collapses the drawer.
Hover/pressed surfaces are custom painted; unchanged activity does not repaint.
No classic Windows buttons, second WebView2 or HTML renderer is created.

GET `/api/control/pet` requires a paired/authenticated cookie and returns:
`{enabled, character, logical_size, reduced_motion, running, available, error,
characters:[{id,name}]}`. POST uses the same route plus CSRF and accepts a patch of
`enabled` (boolean), `character` (installed ID), `logical_size` (128..192 integer),
`reduced_motion` (`system`, `on`, `off`), and `show:true` to reveal a hidden pet.
Default is disabled. User settings stay under app-local `pet-settings.json`.

The child holds a dedicated random RAM-only key from its parent environment,
removed from its environment on startup. It reads bounded loopback-only
`/api/control/pet/activity` once a second while visible. The response includes
only state, pet configuration and at most 64 activity IDs/titles/statuses; no chat
bodies, tool inputs, account records or model prompts. On explicit native user
gestures it POSTs `/api/control/pet/action` with `quick_chat` or `open_thread` and a
stable operation UUID. Backend authorization and action handlers remain the
authority. Commands run off the message thread, have no automatic retries, and
duplicate clicks are blocked. Quick Chat creates an ordinary chat outside a
project through the existing controller; it does not spawn an autonomous agent.

`/api/control/pet/runtime-stop` is local/authenticated/CSRF protected and closes
the child without changing enabled preference. Desktop launcher invokes it when
closing, and backend shutdown also terminates its child. A blocking owner-process
handle wait closes an orphan after a backend crash without polling while hidden.
Voice/Appshots and global shortcuts are not integrated.

## Asset pack

Place `manifest.json` at the pack root:

```json
{
  "version": 1,
  "logical_size": 160,
  "characters": [
    {
      "id": "actual-character-id",
      "name": "Actual name from the supplied archive",
      "states": {
        "idle": "actual-character/idle.webp",
        "running": "actual-character/running.webp",
        "thinking": "actual-character/thinking.gif",
        "needs_attention": "actual-character/attention.webp",
        "done": "actual-character/done.png"
      }
    }
  ]
}
```

The example describes the schema, not a supplied character or asset. Use the
user's actual Telegram sticker characters and preserve their credits/licenses.
Only `idle` is required; other states fall back to it. Paths must remain inside
the pack; symlinks escaping it, absolute paths and unsupported formats fail.
Character IDs are unique lowercase ASCII identifiers. Display names are Unicode.
`logical_size` is 128–192 pixels. Per-monitor DPI chooses 128–384 physical pixels.

## Existing Codex custom pets

`AssetPack()` also accepts a folder containing `pet.json`, or that file directly.
It reads `id`, `displayName` and a local `spritesheetPath`. The compatible atlas is
a transparent PNG/WebP, 1536×1872 pixels with 8×9 cells of 192×208. Row counts come
from the official [Codex pet contract](https://github.com/openai/skills/blob/main/skills/.curated/hatch-pet/references/codex-pet-contract.md)
and [atlas assembler](https://github.com/openai/skills/blob/main/skills/.curated/hatch-pet/scripts/compose_atlas.py).
Only the selected row is decoded; aliases share cached frames. Runtime does not
generate art or install anything into the Codex pet directory.

Claudex maps idle→idle, running→running, thinking→review, input→waiting,
done→waving, failure→failed. Those status mappings and a 100 ms default frame hold
are Claudex policy; the source contract does not establish identical Codex timing.
Directional rows animate during an OS drag and revert afterward. The remaining
named atlas rows are available to an explicit `pet_state` supplied by the caller.
OS reduced animation holds the first frame with no animation timer, following the
[documented pet behavior](https://learn.chatgpt.com/docs/pets#reduce-animation).

Runtime accepts animated WebP, animated GIF and static PNG (also APNG if supplied).
Pillow composites GIF disposal before sampling. The frame contains transparent
padding and preserves the aspect ratio. Alpha is premultiplied once on decode,
then bytes are cached in the BGRA layout required by `UpdateLayeredWindow`.

`prepare_asset(source, destination, pixels=160)` is a build-time helper for these
formats. It writes animated lossless WebP or a static PNG and preserves animation
instead of silently extracting a first frame. TGS and WebM need a separate build
conversion first: use a Lottie/TGS renderer or ffmpeg with alpha-preserving output,
then feed the resulting animated WebP/GIF/PNG to this helper. The runtime never
spawns ffmpeg, a browser, a player or an external renderer. Verify transparency
after conversion; ordinary H.264 output would discard alpha.

## Bounds and scheduling

- One layered pet HWND plus one small custom-painted controls popup and one
  native EDIT child; one screen DC, one compatible memory DC and one DIB.
  Each draw copies a cached frame into that DIB and calls `UpdateLayeredWindow`.
  No second WebView2, DOM, input hook, screenshot polling or model process exists.
- Shared decoded-frame LRU: 8 MiB total, at most 120 frames per animation. Large
  sources are sampled in groups while retaining their combined durations. A
  rapid switch can temporarily retain the displayed, pending and incoming
  animation, at most 24 MiB of decoded BGRA; Pillow resize/decode adds temporary
  buffers during loading. Worker results retain at most one state and one image.
- Inputs: at most 32 MiB/file, 4 megapixels/frame, 2,000 source frames and two
  minutes of animation, with 128 million source pixels across all frames.
  Physical frame dimensions are capped at 384×384.
- Frame timer is at most 24 Hz (42 ms minimum), only while visible. Static PNGs
  have no frame timer. A delayed frame is skipped; missed frames do not generate
  redraw bursts. Hidden windows kill both timers and block in `GetMessageW`.
- Published-state checks are at most once per second while visible. Decode and
  the optional supplier run on one blocking worker thread with one queued job;
  no network/status call blocks the UI message loop and polls never accumulate.
  Supply a bounded local callback returning statuses, not conversation bodies.
- Right-click chooses the installed character, toggles topmost, hides or exits.
  OS-native drag uses only window messages. Choice, topmost and drag-end position
  are persisted to userlocal `pet-settings.json`, never to the source folder.
  Size can also be selected from its native menu or through app settings.
- A per-user-session mutex prevents duplicate pet processes. Launching `--pet`
  again shows an existing hidden pet. This does not start or resume a backend.

`activity_state()` maps published `threads`/`sessions` statuses or an explicit
`pet_state` to idle, running, thinking, needs_attention, done or failed. Pending
questions/approvals take priority, followed by failed and unread-ready statuses.
`PetStateMachine` holds a done animation for
four seconds and then returns to idle until the activity changes. No reasoning
content or chat text is inspected.

Pillow is the only extra runtime dependency; include it through the frozen build
spec. All Win32 work uses `ctypes` with explicit 64-bit-safe prototypes. Headless
fixture checks validate format/alpha/cache/state/timer contracts without opening
a GUI. Actual DWM rendering, mouse interaction and CPU while animating still need
an observed native-window validation before claiming the integration complete.
