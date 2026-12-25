# Original native Claudex validation after restart

Device: dedicated emulator5558, real Cockdex0.1.19 app. Root thread:
`01a25481-72e8-7611-b936-d44aebb42d0e`.

These are0.1.19 observations. UI/backend0.1.20 and emulator0.1.20/code21 were
subsequently installed; the active Relay remains0.1.19. The install report
`work/020-ui-installed.json` does not by itself re-run every earlier native check.

Verified the actual current engine ancestry, Relay0.1.19 active registry owner,
and backend desktop-native send/image capabilities before testing.

## Passed with actual root receipt

1. Original request_user_input_async question
   `call_e110384e02a94dd59bfa5d565c2bcd4b`: selected “Đã nhận từ máy ảo” and
   submitted through the real Android form. The exact original question reply
   reached this chat. Immediate sending and waiting states were visible;
   pending form then disappeared. This was not an ordinary delegated chat message.
2. Plain QA text through the real Android composer: root received native role=user,
   without Fish Sort/delegation wrapper. Immediate disabled send and spinner shown.
3. Android native ACTION_OPEN_DOCUMENT: picked Cockdex-fixture.txt and PNG through
   both real chooser workflows, then submitted through the composer. Root received
   one native image part and file context referring to uploaded PC bytes. Reading
   the txt returned “Claudex arbitrary file upload fixture”.
4. Edge RiseOn, exact instance f09b2d61-35b5-4c87-97bc-7ebc6b765ebc: new own test tab
   opened, read, clicked link, verified navigation; own tab closed. Other tabs intact.
5. Actual Windows clipboard end-to-end: copied txt and a disposable mp4 fixture
   in an owned Explorer window, Ctrl+V in the actual Claudex window, observed both
   previews, sent by Enter. Root received both uploaded file contexts. Bytes/SHA256
   matched. This proves file/video transport; the mp4 fixture is not playable media.
6. Actual Windows bitmap paste: opened the owned PNG in Paint, selected/copied,
   Ctrl+V in Claudex. Image preview appeared, then original root received one native
   image part. Both real sends reconciled to transcript rows; draft and preview cleared.
   Paint/Explorer QA windows were closed. Local disposable files removed with literal
   PowerShell paths; retained credential-free report `work/windows-paste-019-runtime.json`.
7. Actual filtered-chat synchronization: emulator source was CLI, root absent from
   rail. Selected root, sent a fresh QA input. The actual native echo appeared once,
   provisional rows fell to0 without reselect/reload, selected header stayed Claudex.
   `work/native-ui-019-runtime.json` records this exact state.
8. Selected-text reply from the actual Android app reached this root as the native
   user message `[Claudex QA quote reply 0.1.19]`, with the quoted prior QA message
   in a `Quoted message` envelope. The observed transcript kept the quote, hid the
   raw header and reconciled outgoing rows to0. The original user message is the
   receipt; no separate JSON runtime report was saved for this send. The UI workflow
   is in `work/native-quote-019-ui.js`, not a substitute for that receipt.
9. Skip on an original async QA form removed the form. Its single actual POST
   returned200/client_dismissed with `answers:{}`; it did not send an answer or
   ordinary chat input. This is the intended local-dismiss path, not a native
   permission approval. `work/native-skip-019-runtime.json`.
10. Read-only completion observation PASSED for root turn
    `01a2682b-c167-71e0-9eee-dfda9118536d`: its exact matching Android notification
    was visible3288ms after completion, Android on HOME and PC tray-only. No direct
    FCM injection or synthetic completion. `work/original-completion-019-runtime.json`.
    This closes this original-root background lifecycle check, not every lifecycle.
11. Actual collapsed row at411px viewport:227-character command measured16.5px
    high with nowrap/hidden/ellipsis; restored work group was collapsed.
    `work/collapsed-019-runtime.json`. Actual history scrolling near the top loaded
    messages6→16 and groups6→15 without a history-button click.
    `work/history-scroll-019-runtime.json`; this is not an independent reproduction
    of every empty-tail first-open case.

Sanitized original rollout evidence: `work/native-019-runtime.json`, original
records37330,37395,37458. Transport fixtures are not used as proof of these results.

## Bugs found and current fixes

- User steering restored a single work group across thought/tool/write records.
  Python and JS now preserve that group, with inline thought text within it.
  No separately nested thought fold. Overview and detail regressions passed.
- Real accepted sends remained provisional when tool output pushed the native user
  echo beyond the recent60 page. Session now keeps recent80 user entries separately,
  copies them on snapshot, persists them with backwards-compatible cache recovery,
  and returns them for reconciliation independently of the visible tool tail.
  Regression covers more than300 tool records, snapshot isolation, and bounded80.
- Selected chats outside the source filter previously had a constant missing-revision
  key and never refreshed after first load. They now poll periodically and retain
  header/context metadata without inserting excluded rows into the rail. Real Android
  and selected-detail/shell regressions passed.
- Real emulator load initially failed with ERR_CONTENT_LENGTH_MISMATCH. Added gzip
  for static assets/transcript reads (never auth endpoints), exact wire lengths,
  framed persistent GET connections with15s idle timeout; POST closes to avoid unread
  rejected bodies. Real12s observation then saw every request finish, no network
  failures, initial state rendered at1911ms. HTML38999 compressed vs139k raw.
  `work/android-load-019.json`; real local HTTP framing/negotiation/concurrency tests
  and full Origin/CSRF/controller checks passed. This does not promise all networks.
- Completion polling could miss a task_complete erased by an immediate next turn.
  Session now keeps bounded16 completed events with the final text at that event;
  snapshot/cache retain them, and notifications dedup by exact thread/turn. A real
  parsed event-sequence regression passes. Original completion observation is
  listed above; the separate direct FCM transport test is not its lifecycle proof.

## Still unproven

- All native permission/command/elicitation variants: narrow read permission probe
  produced no actionable UI request in this Full access/never session. No claim of
  an approval PASS, and no mandatory approval was automatically accepted.
- OPPO latest build and original4G topology are not reproduced here; the user
  authorized the dedicated emulator for ongoing verification.
- Claude host sender chip is a separate unresolved host API limitation.
  The installed schema/renderer and packaged bridge assessment were reviewed in
  `sender-collaboration-review-2026-12-12.md`; no supported sender/hide parameter
  exists in this host. This is not solved by the native human-input path.
- An original orphan tool result could not be found in the inspected root rollout.
  The call-ID/sequence recovery has JSONL regression proof, not an invented original
  runtime PASS. Archive/rotation behavior is still bounded by available history.

Do not mark the overall goal complete. No further Codex restart requested.
