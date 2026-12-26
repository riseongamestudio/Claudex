# Stats Monitor physical-pixel blur

Production entry points (calling HWND's UI thread):

```rust
pub fn configure_backdrop(hwnd: isize, percent: f32) -> Result<(), String>;
pub fn clear_backdrop();
```

The 0..100 slider maps to `round(percent * 0.4)` physical pixels, exactly once.
There is no DPI multiplier on the blur. Only rounded panel corners use 12 DIP.
Zero physical pixels removes the auxiliary native host; alpha/tint remain in
Slint, independent from blur.

## Drawn by the compositor

On Windows 11 `windows_glass.rs` hands the whole job to DWM: its live picture of
every window but the two of the monitor and those over them (`dwmapi` #163 and #164, undocumented),
under a DirectComposition Gaussian. It runs at the pace of the screen, and no
pixel or frame passes through this process. The picture holds the windows, and
their places, as of the last call, so `windows_glass_watch.rs` sleeps on window
events and asks again when one over the monitor comes, goes or moves. Asking
takes DWM 3 to 10 ms, so a window being dragged is laid on the picture as one of
its own as it is taken hold of, and only its offset changes until it is let go.
For the first 200 ms it stays in the picture as well: on a busy computer its own
layer can take that long to show, and the window would vanish meanwhile.
If any
part of this is missing, the sampler described below takes over.

## Root cause and production replacement

The old graph fed `CreateHostBackdropBrush` into another Gaussian effect. The
host backdrop already had system blur, so setting its second Gaussian to 1px
could not remove the wide blurred patches. The old composition graph in
windows_composition.rs/windows_host.rs remains an **isolated historical probe**;
it is no longer called by production windows_integration.rs.

Production now uses `BitBlt` for exactly the Stats Monitor client rectangle.
Both owned top-level HWNDs must successfully set and read back
`WDA_EXCLUDEFROMCAPTURE` before sampling. This omits the foreground and its own
blur host from the raw source, preventing recursive feedback. No full screen or
full desktop bitmap is allocated. Pixels are never saved, logged or transmitted;
transient DIB/vector buffers are reused and wiped on teardown. This affinity
also means screen capture intentionally omits these two HWNDs while blur is on.
It is restored to the foreground window's original affinity on clear/teardown.

The opaque BGRA filter is a three-box Gaussian approximation with running sums,
O(pixel count), independent of radius. The three box supports sum to the chosen
physical radius: radius=1 affects only one neighbouring source pixel per axis,
never an OS-controlled 30px neighbourhood. No downsample/upscale step exists.
The final premultiplied bitmap is clipped to 12-DIP corners, then supplied to
an input-transparent `UpdateLayeredWindow` host immediately behind Slint.
Host source alpha stays opaque except antialiased corners; foreground alpha is
never adjusted. Pictures are taken only as fast as Windows gives them while something moves behind,
and each turns into the next in step with the screen; unchanged source
skips blur, reusable buffers avoid per-frame allocations, and allocation is
bounded to 2,000,000 pixels. Hidden/minimized windows do not sample. Radius
changes force an immediate re-filter without depending on source changes.

## Verification

```powershell
cargo fmt --manifest-path spikes/stats-blur/Cargo.toml -- --check
cargo test --manifest-path spikes/stats-blur/Cargo.toml --lib -- --test-threads=1
cargo clippy --manifest-path spikes/stats-blur/Cargo.toml --all-targets -- -D warnings
```

Unit tests verify the exact 1px edge profile (only the adjacent columns become
85/170), finite support at radii 0/1/2/8/20/40, alpha independence, slider rounding,
and hidden-HWND exclusion/lifecycle/affinity restoration. Hidden lifecycle tests
never sample the desktop or change activation. Actual visible pixel/source
exclusion, resizing/dragging and CPU measurements remain the parent integration
QA gate; API success alone is not a visual PASS.

Microsoft references:

- https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowdisplayaffinity
- https://learn.microsoft.com/en-us/windows/win32/api/wingdi/nf-wingdi-bitblt
- https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-updatelayeredwindow
