# Older Claudex requirements audit

Continuation of the 613-record original-source audit, including requirements
before the 29 forwarded phone messages. This does not convert old tests or
historical screenshots into current runtime proof.

| Original request records | Requirement | Current evidence and remaining limit |
| --- | --- | --- |
| 55/56/58/65 | Avoid whole-PC lag; remote mode in tray | Current installed processes sampled for35.7s during10 requests and background work:0.358% total CPU across32 logical cores,239.5MiB private memory. No Claudex renderer was running. This is a bounded resource observation, not global input-latency or long-term leak proof. `work/current-resource-020.json`. |
| 132/133 | Investigate and delete “mấy giờ rồi em” | Exact original read receipt maps preview to UUID01a259f3-e313-7fb1-8720-910d9e068af2; original native delete receipt says deleted=true; controller cleanup removed only that ID. Current supported read_thread finds no thread and read-only native DB has zero rows. `work/old-time-chat-reconciled.json`. No second deletion performed. Original diagnosis found a separate Claudex engine retained an idle writer; native Desktop's other deletion latencies were not all explained by that case. |
| 79 | Check/notify/update releases | Update checker and badge exist; downloads currently require installing ZIP/APK manually. Do not claim an automatic binary installer. |
| 126/127/130 | Contextual New Chat, optional directory, overview default | UI code and focused new-chat/navigation regressions cover these. Actual current navigation was verified separately, not every first-use path. |
| 162–164/182/185/206–208 | Desktop-only source, exclude auxiliary/probe rows | Server/catalog source rules and client filters exist, with dedicated overview/external-state tests. The current compressed desktop state returned7 sessions; all-source returned402 before client-side exclusion. |
| 135–142 | Consistent filters and compact phone controls | Shared view-options module and layout regressions; actual navigation020 retains settings/filter/scroll. |
| 167/168/176 | Images fit/zoom | Production viewer has buttons, wheel/double-click/pinch/pan; actual Back was verified. Additional native emulator gesture QA is tracked separately. |
| 340 | Archive is ordinary lifecycle, not yellow read error | Vanished rollout paths are dropped on FileNotFoundError; regression archives after discovery. Other read errors are still reported. |
| 134/140/141 | Pet reopen/toolbar/hide | Existing native reopen and toolbar/bubble observations are historical. Do not label their timing as current020 measurements. |
| 181/182/367–369 | Tray only remote; immediate Open/Exit feedback | Source hides tray icon before shutdown, acknowledges Open before starting renderer, closes renderer when window is hidden. Launcher tests verify ordering; older native feedback measurement14ms and OPPO delayed-load fixture remain historical. |
| 10/13/27/333/334/353 | Sum quotas; weekly-backed green and weekly-only factor7 | Backend/UI conversion and explicit unknown/auth exclusions have focused regressions. Live weekly-only85→595 and pool1484 observations are historical. |
| 34/37 | Usage graph in%5h over time | Quota history graph exposes1h/6h/24h and10-minute buckets; reset/missing data and lower bounds are explicit. |
| 197/200/277/347/374/390 | Claudex naming, project and cleanup | Canonical package/data/install/IPC paths, cockdex-riseon and legacy cleanup are indexed in current work/migration docs. Legacy-name migration readers are retained for compatibility. |

## Current response latency scope

Python HTTP reads using browser-like gzip, same installed backend:

- Desktop/no feeds:13.5–27.1ms and about7.9KiB on wire,7 sessions.
- Desktop/brief:13.6–16.4ms and about12.1KiB,7 sessions.
- All/brief:69.0–85.7ms and about405KiB,402 sessions.

Three samples each; this is local HTTP, not phone paint latency or Tailscale.
The separate PowerShell resource sampler took1.25–2.06s for uncompressed2.1MB
Invoke-WebRequest responses, including its client handling. Those numbers do
not describe the browser's actual compressed request route. Both observations
remain in `work/current-http-020.json` and `work/current-resource-020.json`.

README was corrected to match already-implemented default startupON, the
phone Enter-newline behavior and paired-session365-day lifetime.
