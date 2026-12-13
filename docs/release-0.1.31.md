# Cockdex 0.1.31 — chat controls and consistent conversation rendering

Candidate; publication and live Desktop acceptance are not yet complete.

- Select the chat's actual model and reasoning effort from Codex's catalog.
  Settings changes use the native settings-only API and apply to subsequent
  turns; they do not interrupt current work or change permissions.
- Open context details, distinguishing the latest input/window from lifetime
  usage. Missing native measurements are explicitly unavailable.
- View, edit, pause, resume, complete and clear the chat's actual native goal.
- `/goal` opens that goal; `/goal <objective>` updates it. `/compact` requests
  native compaction, with acknowledgment separate from observed completion.
  Unsupported slash commands remain in the composer and are not sent as text.
- Incoming chat/agent messages share folding and verified sender navigation;
  received requests and timer inputs align with user messages on the right.
  Sent collaboration messages appear in the sender's history from authoritative
  native call/result records, with honest acceptance/uncertainty states.
- Images are centered; expanded image-view commands display the original
  embedded tool-output image rather than the current file at an arbitrary path.
  Command rows use a consistent SVG icon set.
- Preserve forms during background session checks, remove definitely vanished
  rollout entries safely, and compare exact NTFS file identities in bridge
  provenance checks.

The native controls helper is separately reviewed and activated on a coordinated
Desktop reload. Optional protocol incompatibility disables those controls while
leaving the existing core connection available. Android retains its current
native version025; the connected PC serves the updated shared UI.
