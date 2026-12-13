# Cockdex 0.1.27

Windows backend and shared phone/desktop interface update. Android remains
0.1.25/code26; an APK reinstall is not required for these shared-interface fixes.

- Settings and chat Status stay open when clicking their inner padding. Clicking
  the backdrop still closes them and restores focus to the opening control.
- Rotating a phone or resizing its viewport no longer carries a taller portrait
  keyboard baseline into landscape. Actual keyboard shrink in the same layout
  continues to compact the footer.

Focused regression and independent review cover dialog padding/backdrop,
Close/Escape/focus restoration, split rotation events, retired frame callbacks
and ordinary IME open/close. Layout reconciliation is bounded to two animation
frames; later OEM resize signals or an IME opening during that transition remain
unmeasured. This is not a claim about every keyboard/device combination.

No Relay, registered worker, original chat history or pairing migration is part
of this update. Optional worker ingress remains disabled due to current provider
compatibility. The API36.1/provider159 emulator rendering investigation remains
open; this release does not claim to fix it.
