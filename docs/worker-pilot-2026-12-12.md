# Worker pilot — 2026-12-12

**Checkpoint mới: active pilot PASS, idle wake PASS, packaged gateway restart PASS.**
Runbook vận hành cuối: [worker-runbook.md](worker-runbook.md). Idle case có final
14:49:01.455Z, preflight idle14:49:25.366Z, task mới14:49:25.819Z, output đúng
event14:49:25.838Z; Main xác nhận processing14:51:29.807Z. Không nudge/timer hay
user input xen vào. Processing acknowledgment tới sau cửa sổ60giây ban đầu,
không được báo là phản hồi trong60giây. Gateway đóng/mở với cùng WAL bằng
installed CLI, kiểm chứng14:59:27.949Z: cả hai receipt accepted giữ nguyên,
mỗi event vẫn chỉ một native output; không restart Desktop.

Evidence: `work/worker-active-live-pilot.json`, `work/worker-idle-live-pilot.json`,
`work/worker-gateway-packaged-restart-runtime.json`. Không fault-inject uncertainty
trên Main. Lệnh/NOT_READY dưới đây là kế hoạch và checkpoint lịch sử, không phải
hướng dẫn chạy lại pilot hay cấp quyền restart mới. Các phần
activation/NOT_READY bên dưới là kế hoạch và snapshot lịch sử, không còn là mô
tả owner hiện tại và không được dùng để restart thêm. Root xác nhận lần reload
phối hợp đã mở main PID `77068`, Relay `28552`, engine `85768`, epoch có tiền tố
`43a961fa`; owner cũ đã dừng và ABook gate được giữ. Những PID này là checkpoint
tại thời điểm báo, không phải danh sách cho phép dừng tiến trình trong tương lai.
Agent audit không tự gửi/register event, khởi chạy gateway/worker, hay restart.

Đọc tệp local hiện tại xác nhận:

- Live plan `.cockdex/desktop-relay/review.json`: SHA-256
  `e1e8be6a609ec470eea10321123b105b56529748446ca01e99008dd57fda0c2e`.
- Helper tại
  `C:\Users\NGDtuanh\AppData\Local\Programs\Cockdex\desktop-relay\worker-count-lifetime-20261212\CodexDesktopRelay.exe`:
  SHA-256 `9fdcdad13261e86350375737ca9bf537617cd7aaf4ec8d29495f11ca73537fe1`;
  `workerEventsEnabled` trong plan là boolean `true`.
- Source Relay `app/desktop_relay.py`: SHA-256
  `c5713362f191d15fbba53df3619e77de1d2ca42a57a8392f8e6654f95dc74526`.
- CLI/gateway hiện tại có bản sửa launch metadata của genuine exec0.177.1;
  `source=exec`, `originator=Codex Desktop` được giữ đúng, không giả thành
  `codex_exec`. Chỉ source executor và hai launch label đã quan sát được chấp
  nhận; Desktop main/subagent vẫn bị từ chối làm worker. Gói source-client cũ
  không được sửa; CLI/gateway/control/desktop_relay trong đó là snapshot trước
  các thay đổi này. Dùng checkout hiện tại và ghi hash mới vào evidence pilot.
  Reload supervisor gateway với cùng WAL để nạp validator mới; không restart
  Desktop hoặc bỏ qua register/capture bằng thao tác thủ công.

Để pilot hiện tại, dùng checkout hiện tại + `.build-env/Scripts/python.exe`,
không copy candidate plan/ZIP cũ lên live. Root phải lấy readiness mới của đúng
Main `01a2687c-d9ac-7ce0-bfd0-59f0cdeb7548`, rồi đo riêng active và idle. Owner
capability PASS chỉ là điều kiện trước; chưa có receipt hay quan sát Main cho
event thật ở checkpoint trước. Sau đó root đã đo active case thành công:

- Event `3560c3c4-b444-4800-a3fa-8cff41bcd73f`, genuine worker
  `01a26a83-6d2a-7b63-824d-54f38ad70053`, đúng Main ở trên.
- Main xác nhận rõ đã quan sát và xử lý; gửi lại cùng UUID/nội dung trả cùng
  accepted receipt, native typed history chỉ có một output đúng event.
- Bằng chứng: `work/worker-active-live-pilot.json`. Không replay event uncertain.
- Idle wake sau đó được đo độc lập và PASS theo evidence ghi ở đầu tài liệu;
  active PASS riêng lẻ không thay thế phép đo đó.

Installed Windows0.1.22 đã kèm `CockdexWorker.exe` và
`worker-package-manifest.json`; lệnh này dùng cùng parser mà không cần Python
ngoài. Chỉ `serve` rõ ràng mới mở gateway; không autostart hay bootstrap Desktop.
Phần lệnh checkout dưới đây vẫn dành cho coordinator, còn cú pháp bản cài đặt
ở [worker-gateway-cli.md](worker-gateway-cli.md).

## Lệnh điều phối đã duyệt trước pilot (tham khảo lịch sử)

Các lệnh sau chỉ là chuẩn bị. Supervisor giữ credential riêng tư, không đưa
descriptor owner/supervisor hay nội dung `credentials.json` vào chat.

```powershell
$workerPython = 'C:\Users\NGDtuanh\Documents\Codex\Cockdex\.build-env\Scripts\python.exe'
$workerCLI = 'C:\Users\NGDtuanh\Documents\Codex\Cockdex\scripts\cockdex-worker.py'
$pilotState = 'C:\Users\NGDtuanh\.cockdex\worker-pilot-20261212\gateway-live-pilot'
$evidenceHome = 'C:\Users\NGDtuanh\.codex'
$pilotMain = '01a2687c-d9ac-7ce0-bfd0-59f0cdeb7548'

# One foreground supervisor only. No automatic Desktop bootstrap/restart.
& $workerPython $workerCLI --state-dir $pilotState --codex-home $evidenceHome serve
```

Trong terminal supervisor thứ hai, sau khi Main cho phép case đang đo, dùng
chuỗi lệnh hiện tại dưới đây. Đặt `$pilotCase='ActivePilot'` trước, `IdlePilot`
sau với worker genuine/registration/event riêng. Không dùng UUID Main làm UUID worker.
Lấy `thread.started` từ stdout của `codex exec --json` thật, `capture` khớp header
rollout `source=exec` và launch label đã quan sát `codex_exec` hoặc `Codex Desktop`.
`register` chỉ bind vào Main hiện
hữu đã loaded; không resume hay tạo chat để làm preflight đạt.

```powershell
# Reuse the current checkout/private-directory variables above in this terminal.
$pilotCase = 'ActivePilot'
$workerRun = Join-Path $pilotState $pilotCase
New-Item -ItemType Directory -Path $workerRun -Force | Out-Null
$workerPrompt = Get-Content -LiteralPath (Join-Path $workerRun 'prompt.txt') -Raw
$workerStdout = & codex exec --json --output-last-message (Join-Path $workerRun 'result.txt') $workerPrompt
$workerExit = $LASTEXITCODE
[IO.File]::WriteAllLines((Join-Path $workerRun 'exec.jsonl'), [string[]]$workerStdout, [Text.UTF8Encoding]::new($false))
& $workerPython $workerCLI --state-dir $pilotState --codex-home $evidenceHome capture `
  --exec-jsonl (Join-Path $workerRun 'exec.jsonl') `
  --thread-started-file (Join-Path $workerRun 'started.json') `
  --evidence-file (Join-Path $workerRun 'evidence.json')
if ($LASTEXITCODE -ne 0) { throw 'Capture failed; do not register/send' }
$workerEvidence = Get-Content -LiteralPath (Join-Path $workerRun 'evidence.json') -Raw | ConvertFrom-Json
& $workerPython $workerCLI --state-dir $pilotState --codex-home $evidenceHome register `
  --thread-started-file $workerEvidence.thread_started_file `
  --worker-rollout-file $workerEvidence.worker_rollout_file `
  --main-thread-id $pilotMain --name $pilotCase `
  --credentials (Join-Path $workerRun 'credentials.json')
if ($LASTEXITCODE -ne 0) { throw 'Registration failed; do not send' }

# Set this only after reviewing workerExit AND the actual result.
$workerOutcome = 'completed'
& $workerPython $workerCLI --state-dir $pilotState --codex-home $evidenceHome prepare `
  --kind $workerOutcome --text-file (Join-Path $workerRun 'result.txt') `
  --event-file (Join-Path $workerRun 'event.json')
if ($LASTEXITCODE -ne 0) { throw 'Preparation failed; do not send' }
# STOP here for the exact active/idle preflight below and root's case gate.
# Once allowed, send this immutable file only once:
& $workerPython $workerCLI --state-dir $pilotState --codex-home $evidenceHome send `
  --credentials (Join-Path $workerRun 'credentials.json') --event-file (Join-Path $workerRun 'event.json')
& $workerPython $workerCLI --state-dir $pilotState --codex-home $evidenceHome receipt `
  --credentials (Join-Path $workerRun 'credentials.json') --event-file (Join-Path $workerRun 'event.json')
```

`prompt.txt` là tác vụ pilot nhỏ của root, chỉ trả kết quả/marker case duy nhất,
không tool hay thay file. Nó phải có trước lệnh executor và không phải credential
hoặc nguyên log. `$workerOutcome` chấp nhận `completed`, `blocked`, `failed`; không
tự suy chỉ từ exit code và không gắn `completed` khi result báo thất bại.

Preflight chỉ đọc đúng API adapter ngay trước `send`:

```powershell
& $workerPython -c "import sys,json;sys.path.insert(0,r'C:\Users\NGDtuanh\Documents\Codex\Cockdex\app');from worker_gateway import WorkerRelayTransport;r=WorkerRelayTransport();print(json.dumps(r.target('01a2687c-d9ac-7ce0-bfd0-59f0cdeb7548')))"
```

Active case cần `ready:true/status:active`, lưu timestamp trước gửi và đối
chiếu đầy đủ event UUID/worker/Main/hash/envelope trong history. `accepted` chỉ
là handoff. Main xác nhận marker là observed, hành vi tiếp theo là processed;
không gộp ba mốc. Nếu Main final giữa preflight và dispatch, ghi race, không
gửi lại để sửa phép đo.

Idle case chỉ sau active: chờ Main tự final rồi preflight `idle`; không nudge,
timer thử, bridge message, resume hoặc fallback human message trong cửa sổ
60 giây. `IDLE_WAKE_PASS` cần event thật dẫn tới turn/hành vi Main mới; chỉ
accepted/item hiện lên chưa chứng minh wake. Theo dõi bằng đọc history và dữ
liệu của root, không gửi tin hỏi Main trong cửa sổ đo.

Receipt/WAL: stable event UUID + nội dung bất biến; duplicate đúng nội dung
không dispatch lại, đổi nội dung/registration cùng UUID là conflict. `submitted`
sau gateway crash thành `uncertain`, không requeue; gateway restart khác với
restart Desktop và phải giữ nguyên SQLite/WAL/state directory. Mất HTTP reply
thì `receipt` đúng file trước; chỉ supervisor dùng `reconcile` để đọc exact
history. Không tạo event UUID mới hay gửi kind `completed/blocked/failed` giả
để ép đủ coverage; các kind phải phản ánh kết quả worker thật. Các nhánh lỗi,
duplicate và restart đã có suite cô lập, không chủ động gây native uncertainty
trên Main để thử cơ chế phục hồi.

---

## Snapshot/kế hoạch trước activation (lịch sử)

**Trạng thái lịch sử: MAIN_NOT_READY; chưa kích hoạt tại lúc viết phần này.** Main `01a2687c-d9ac-7ce0-bfd0-59f0cdeb7548` đã thu hồi `MAIN_READY` trước đó và tiếp tục pack build. Nội dung lịch sử bên dưới không cấp quyền activation/restart hiện tại.

## Đích, bằng chứng và giới hạn hiện tại

- Chỉ dùng Main Desktop hiện hữu có ID ở trên; không tạo Main thay thế, resume, gửi tin người dùng giả hay mượn context của chat khác.
- Helper candidate đã đặt tại `C:\Users\NGDtuanh\AppData\Local\Programs\Cockdex\desktop-relay\worker-candidate-20261212\CodexDesktopRelay.exe`; SHA-256 **`89f6000dbb18b5529afd045a499455831775df666b1d062250888980e58ca46f`**. Lần đọc hiện tại khớp.
- Candidate plan: `work/worker-candidate/review-candidate.json`, SHA-256 `b001f415f1bcb20afa0ae1701c9da032ed1fae99990b6bcca9d957e66213f0ef`. Đây là đề xuất, không phải live plan.
- **Không copy candidate plan nguyên xi:** `proposedCodeXCliPath` còn trỏ vào `AppData\Local\CodexCockpit\desktop-relay\CodexDesktopRelay.exe`. Bản đề xuất cuối phải sửa đúng helper candidate ở trên; `proposedCommand[0]` cũng phải bằng đúng đường dẫn đó. `proposedCommand` chỉ là metadata; biến `CODEX_CLI_PATH` mới chọn helper khi Desktop khởi động.
- Live plan chính xác: `C:\Users\NGDtuanh\.cockdex\desktop-relay\review.json`; hash đọc hiện tại `93d8e1100ce4479994afaa59dbd56457675e25a8501add016ca78f27a7fe05a1`. Registry owner là `.cockdex\desktop-relay\active.json`; không in token, không thay hoặc khôi phục registry của tiến trình cũ.
- Snapshot chỉ đọc: `work/worker-pilot-2026-12-12-preflight.json`. Snapshot này **không phải backup trước activation**; phải đo và sao lưu lại ngay trước thay đổi.
- Môi trường đang khác nhau: User `CODEX_CLI_PATH` trỏ helper **0.1.20**, Process của phiên kiểm tra còn **0.1.19**, Machine không đặt. Tiến trình helper quan sát được gồm 0.1.18/0.1.19. Không suy phiên đang chạy từ User setting hay từ tên thư mục bản mới.
- Hash helper rollback hiện tại: User020 `cf07186f75d6489b584756165ca7cd15edc5f429e441b510513088396b1526e9`; Process019 `9d6626578bc68af7fc44758709906142db36070f7fde2e499cc9da0cdb87e5fa`.
- Source client candidate ZIP có SHA-256 `c671fc386b19073d99e963f9030340e55889b1d9636644ef04d7a99a9525ae6d`; manifest `c824e1cb9e7f8b5a9654335f52a1f495775f4b2910efab721d9eb1b8947baced`. Isolated engine/schema checks đã qua, **chưa chứng minh giao thật vào Main hay tự đánh thức Main sau final**.

CLI được đọc từ [worker-gateway-cli.md](worker-gateway-cli.md), [candidate README](../work/worker-candidate/source-client/README.md) và parser `scripts/cockdex-worker.py`; không có cờ activation/wake riêng. Native route là public [`turn/start`](https://learn.chatgpt.com/docs/app-server#start-a-turn), `input:[]` + `toolOutput` `cockdex.worker_event`. Không thêm model, quyền, sandbox hay system prompt override. Schema đúng phiên bản và khởi động owner thật vẫn là cổng bắt buộc.

## 1. Chốt đủ checkpoint trước mọi activation/restart

Root lập bảng theo **đúng ID** của các chat Desktop đang hoạt động, ABook Desktop/Lead đang điều phối CLI, Main và Cockdex. Mỗi chủ chat ghi checkpoint bền vững: việc đang làm, file/worktree, lệnh nền đang chạy, approval đang chờ, việc cần tiếp tục; xác nhận không còn tác vụ dễ mất/không thể ngắt. Không gửi lại tin đã nhận, không dùng CLI làm chat đích.

Chỉ chuyển sang bước 2 khi đồng thời có:

1. `MAIN_READY` đúng Main và đúng phạm vi thử live callback sau restart, không chỉ đóng gói. Hiện Main đã thu hồi readiness; chỉ thông điệp mới trong cửa sổ tương lai mới có giá trị.
2. ABook và **tất cả** chủ chat đang chạy đã ghi checkpoint và xác nhận an toàn; không bỏ qua chat chỉ vì root không thấy nó trong sidebar.
3. Root hoàn tất Android QA, tự ghi checkpoint và bảo đảm không còn lệnh/biểu mẫu/approval cần giữ trong các chat bị restart.
4. Người dùng/đầu mối điều phối biết thời điểm restart; không thực hiện một lần restart ngầm giữa công việc khác.

Bất kỳ mục nào chưa đạt: giữ `NOT_READY`, không đổi live plan/env, không restart, không chạy gateway/worker. Root không restart Codex cho tới khi toàn bộ checkpoint an toàn.

## 2. Backup chính xác trước activation

Thực hiện trong cửa sổ bảo trì đã chốt, ngay trước khi viết live plan/env. Dùng thư mục riêng tư mới dưới `C:\Users\NGDtuanh\.cockdex\worker-pilot-20261212\backup\<UTC timestamp>`; không ghi credential vào repo.

Backup phải gồm:

- Bản sao **byte exact** `.cockdex\desktop-relay\review.json` và SHA-256 của cả bản gốc lẫn bản sao, phải bằng nhau.
- JSON `environment-before.json`: với User/Machine ghi **present/value/registry kind** của `CODEX_CLI_PATH`; với Process ghi **present/value**. Phân biệt không tồn tại với chuỗi rỗng. Đọc User từ `HKCU\Environment`; Machine từ `HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Environment`. Dùng `winreg.QueryValueEx`, không chỉ chụp chuỗi đã expand.
- SHA-256 của `environment-before.json`; danh sách helper cũ được các giá trị này trỏ tới, đường dẫn tuyệt đối và hash từng binary. Giữ nguyên binary cũ tại chỗ, không ghi đè bằng candidate.
- Bản candidate plan đã hiệu chỉnh riêng trong thư mục backup: helper candidate ở `proposedCodeXCliPath` và `proposedCommand[0]`; `--plan` trỏ canonical live plan; `registry` trỏ canonical `.cockdex\desktop-relay\active.json`; `helperSha256=89f6000d...`; `workerEventsEnabled` là boolean `true`. Giữ nguyên các review gates/engine/sandbox/MCP settings đã duyệt. Không biến các validation lịch sử thành bằng chứng live mới.
- Hash bản candidate đã hiệu chỉnh, helper candidate và engine OS-assigned thực tế. Nếu khác bản đã duyệt hoặc engine compatibility check không đạt: dừng, không tự hạ cổng kiểm tra.
- Manifest backup ghi timestamp, Main ID, checkpoint references, các đường dẫn/hash trên, User/Process/Machine trước thay đổi. Đọc lại bản sao và xác minh hash; ghi `backup_verified=true` chỉ khi thực sự đúng.

**Không dùng** `scripts/disable-desktop-relay.ps1` để rollback pilot này: script cũ còn đường dẫn legacy và không khôi phục đúng snapshot canonical vừa ghi.

## 3. Activation đúng owner sau đủ cổng

1. Giữ nguyên helper candidate đã cài; không chép đè helper018/019/020 và không chạy candidate như owner/service thứ hai.
2. Sau backup đã kiểm: thay live plan **atomically** bằng đúng bản candidate hiệu chỉnh đã được duyệt; đo lại hash.
3. Ghi User `CODEX_CLI_PATH` bằng đường dẫn helper candidate. Không đổi Machine. Không đổi môi trường của các tiến trình đang chạy. Lưu lại manifest sau thay đổi, gồm giá trị registry thật và hash live plan.
4. Phát thông báo đổi environment theo đường Windows đang được hỗ trợ; lúc mở lại dùng launcher mới đã nhận đúng User setting. Cửa sổ PowerShell/ứng dụng cũ vẫn có thể giữ Process019. Nếu launcher cần override Process để bảo đảm lần launch đó dùng candidate, chỉ đặt trong launcher **riêng**, ghi lại cả giá trị cũ và mới; không thay session root/ABook đang hoạt động.
5. Thoát/mở lại Codex một lần theo thời điểm đã chốt. Không điều khiển đóng các chat hoặc dừng các CLI/job riêng lẻ để ép đạt checkpoint.
6. Sau mở lại, xác minh bằng tiến trình/registry owner thật: executable candidate đúng hash, epoch mới, plan canonical đúng, `alive:true`, `worker_events:true`, `worker_events_protocol:1`, `worker_tool_output:true`. Dùng `RelayAdapter` với registry đã duyệt; không dò pipe hoặc sao token.
7. Đọc đúng Main ID qua target preflight: phải là loaded original Desktop main, không phải subagent. Nếu chưa loaded, dừng pilot; không tạo/resume Main hoặc gửi tin giả để làm nó loaded.
8. Kiểm tra không hồi quy Edge đúng profile và đường Cockdex trả lời/Accept đã có. Đó là kiểm tra riêng; không suy từ schema/metadata PASS. Nếu lỗi, ngừng pilot và đi rollback sau checkpoint, không đổi policy hay browser verifier.

Không có cờ CLI để hot-attach candidate vào private stdio owner cũ. Thay env/plan chỉ áp dụng cho lần Desktop launch kế tiếp.

## 4. Lệnh gateway/worker được hỗ trợ, chỉ chạy sau activation được xác minh

Ví dụ sau dùng source client đã đóng băng, không sửa gói đã duyệt. Đây là lệnh **tương lai**, chưa chạy trong lượt lập kế hoạch này. Đường dẫn credential/result đều riêng tư.

```powershell
$workerRoot = 'C:\Users\NGDtuanh\Documents\Codex\Cockdex\work\worker-candidate\source-client'
$workerPython = 'C:\Users\NGDtuanh\Documents\Codex\Cockdex\work\worker-candidate\client-validation-venv\Scripts\python.exe'
$workerCLI = Join-Path $workerRoot 'scripts\cockdex-worker.py'
$pilotState = 'C:\Users\NGDtuanh\.cockdex\worker-pilot-20261212'
$evidenceHome = 'C:\Users\NGDtuanh\.codex'
$pilotMain = '01a2687c-d9ac-7ce0-bfd0-59f0cdeb7548'

# Foreground supervisor terminal; stop gracefully with Ctrl+C at pilot end.
& $workerPython $workerCLI --state-dir $pilotState --codex-home $evidenceHome serve
```

Không chạy gateway thứ hai với cùng state, không lấy credential owner đưa cho worker. Một terminal supervisor khác dùng cùng `$pilotState`/`$evidenceHome`; kiểm manifest/source hashes trước. Hai case dùng hai genuine CLI worker khác nhau, `ActivePilot` và `IdlePilot`, để không giả danh hay gửi hai lần cùng một kết quả làm việc.

```powershell
# Set to ActivePilot first; IdlePilot is a separate later case.
$pilotCase = 'ActivePilot'
$workerRun = Join-Path $pilotState $pilotCase
New-Item -ItemType Directory -Path $workerRun -Force | Out-Null
$workerPrompt = Get-Content -LiteralPath (Join-Path $workerRun 'prompt.txt') -Raw
$workerStdout = & codex exec --json --output-last-message (Join-Path $workerRun 'result.txt') $workerPrompt
$workerExit = $LASTEXITCODE
[IO.File]::WriteAllLines((Join-Path $workerRun 'exec.jsonl'), [string[]]$workerStdout, [Text.UTF8Encoding]::new($false))
& $workerPython $workerCLI --state-dir $pilotState --codex-home $evidenceHome capture `
  --exec-jsonl (Join-Path $workerRun 'exec.jsonl') `
  --thread-started-file (Join-Path $workerRun 'started.json') `
  --evidence-file (Join-Path $workerRun 'evidence.json')
$workerEvidence = Get-Content -LiteralPath (Join-Path $workerRun 'evidence.json') -Raw | ConvertFrom-Json
& $workerPython $workerCLI --state-dir $pilotState --codex-home $evidenceHome register `
  --thread-started-file $workerEvidence.thread_started_file `
  --worker-rollout-file $workerEvidence.worker_rollout_file `
  --main-thread-id $pilotMain --name $pilotCase `
  --credentials (Join-Path $workerRun 'credentials.json')

# Choose completed/blocked/failed from the actual exit AND actual worker result.
# Do not label a failed run completed just to make the pilot pass.
& $workerPython $workerCLI --state-dir $pilotState --codex-home $evidenceHome prepare --kind completed `
  --text-file (Join-Path $workerRun 'result.txt') `
  --event-file (Join-Path $workerRun 'event.json')

# Only after the selected active/idle case's state preflight below:
& $workerPython $workerCLI --state-dir $pilotState --codex-home $evidenceHome send `
  --credentials (Join-Path $workerRun 'credentials.json') `
  --event-file (Join-Path $workerRun 'event.json')
& $workerPython $workerCLI --state-dir $pilotState --codex-home $evidenceHome receipt `
  --credentials (Join-Path $workerRun 'credentials.json') `
  --event-file (Join-Path $workerRun 'event.json')
```

`prompt.txt` phải được chuẩn bị riêng cho từng case: tác vụ pilot nhỏ, chỉ trả về marker case duy nhất, không tool hoặc thay file; không cấp thêm quyền/model. Giữ `$workerExit` trước lệnh sau. `capture` phải lấy đúng `thread.started` từ stdout thật và khớp rollout thật `source=exec/originator=codex_exec`; không viết sẵn UUID/evidence giả. Không gửi toàn bộ stdout chứa tool data vào Main. `register` thất bại thì không gửi.

## 5. Hai phép đo độc lập

### A. Main đang hoạt động

- Chờ Main tự làm công việc người dùng đã giao; không thêm tác vụ giả, sleep hoặc chặn nó để ép giữ active.
- Supervisor đọc target preflight đúng Main/epoch ngay trước lần `send`; ghi timestamp và native status `active`. Nếu đã idle, giữ nguyên prepared event chưa gửi và chờ lần active phù hợp; không đổi UUID.
- Gửi đúng một prepared event. Ghi receipt/WAL, event UUID, worker/Main UUID, payload hash, epoch, native turn ID; đối chiếu native tool-output item đúng toàn bộ immutable envelope. Main sau đó xác nhận đã nhận đúng marker/event và có thể tiếp tục việc được giao.
- **Phân loại bằng chứng:** `accepted` chỉ là native handoff. CLI receipt giữ native turn/item ID nhưng **không giữ** `target_status_before_dispatch` dù Relay nội bộ có trả trường đó. Vì vậy báo chính xác “preflight active + accepted + Main đã quan sát”, không suy rằng CLI receipt chứng minh status đúng tại microsecond dispatch. Nếu Main final giữa preflight và gửi, phân loại lại là race/không đủ bằng chứng active; không gửi lại để sửa thống kê.
- Ghi riêng: handoff, Main observed, Main processed/completed. Không trộn ba mốc thành một PASS.

### B. Main đã final và tự wake

- Chỉ sau A, chờ Main **tự kết thúc** và native status `idle`; ghi final/idle timestamps bằng đọc metadata. Không interrupt/force-idle, không mở lại/resume chat để tạo điều kiện giả.
- Dùng genuine `IdlePilot` worker khác với evidence/registration/event riêng. Ngay trước gửi, target vẫn phải loaded + idle; nếu không đúng, chưa gửi.
- Gửi một lần rồi quan sát tối đa 60 giây trong pilot đã chốt: native `turn/started`/item/history đúng tool output, turn mới và phản hồi Main có marker. Trong cửa sổ đo không có tin người dùng, bridge nudge, timer nhân tạo hoặc human-message fallback gửi vào Main.
- `IDLE_WAKE_PASS` chỉ khi Main thật sự bắt đầu/tiếp tục xử lý vì event mà không được đánh thức bằng đường khác. Nếu chỉ accepted/hiện item nhưng Main không chạy, kết quả là **handoff PASS, idle wake NOT_PROVEN/FAIL trong cửa sổ 60s**; không đổi tên kết quả, không gửi ping để làm nó chạy.
- Nếu owner từ chối idle/busy hoặc không loaded: ghi definite native error; không giả đáp án thành tin nhắn thường. Timeout/receipt không rõ: xử lý uncertainty bên dưới.

## 6. Uncertainty, dừng pilot và rollback

- Một event UUID có một nội dung bất biến. Giữ nguyên `event.json`/registration/credentials khi mất HTTP response. Đọc `receipt` cho đúng file, không tạo UUID thay thế. Accepted không gửi lại; `submitted`/`uncertain` không replay native.
- Với uncertainty, supervisor có lệnh read-only được tài liệu hóa:

```powershell
& $workerPython $workerCLI --state-dir $pilotState --codex-home $evidenceHome reconcile `
  --event-file (Join-Path $workerRun 'event.json')
```

`reconcile` chỉ đọc metadata + tối đa 4 trang/400 native items trong 6 giây và so exact envelope/hash. Không tìm thấy trong đoạn lịch sử giới hạn không cho phép resend. Nó không start/resume turn.

- Dừng nhận event mới; revoke đúng từng registration nếu gateway còn hoạt động (`revoke --registration-id <UUID thực>` với cùng `--state-dir`). Revoke không thu hồi event đã native-dispatch. Thoát gateway foreground bằng Ctrl+C; giữ WAL/receipts/queued/uncertain records để đối chiếu, không xóa hoặc reset DB cho “sạch”.
- Rollback cần checkpoint an toàn của các chat đã chạy sau activation. **Không tự restart tức thì khi lỗi** nếu sẽ ngắt công việc/approval khác. Trong lúc chờ: không gửi thêm event.
- Xác minh backup manifest/hash. Khôi phục byte exact live `review.json` từ backup, kiểm hash bằng pre-activation. Khôi phục `HKCU\Environment\CODEX_CLI_PATH` với đúng present/value/**registry kind** đã lưu bằng `winreg.SetValueEx` hoặc xóa riêng value nếu trước đó không tồn tại. Machine không đổi. Không thay bằng snapshot Process019 vì User trước activation là020.
- Nếu từng dùng launcher Process override, đóng launcher riêng hoặc trả về đúng present/value trước đó trong **launcher đó**. Không cố sửa environment của các app đang chạy.
- Phát environment-change notification và mở lại Desktop từ launcher mới sau khi an toàn. Kiểm helper/epoch/capabilities tương ứng backup. Worker capability phải mất khi helper cũ/plan cũ không bật; không dựa riêng vào nhãn version. Kiểm lại Edge và remote flow.
- Không khôi phục `active.json` cũ, không kill/helper swap theo PID phỏng đoán, không ghi đè binary cũ, không tắt approval/browser verifier. Candidate/file chứng cứ giữ riêng để review.

## Kết quả cần gửi Main

Bảng cuối ghi riêng: backup verified; actual candidate owner; active preflight; native accepted; Main observed; Main processed; idle wake; Edge/remote non-regression; cleanup/rollback. Chỉ từng mục có bằng chứng mới PASS. Hiện tại tất cả bước live activation/pilot vẫn NOT_READY/NOT_RUN.

Tin ngắn đề xuất cho Main:

> Đã có kế hoạch cụ thể tại docs/worker-pilot-2026-12-12.md. Helper candidate89f6000d đã kiểm hash; trước activation sẽ backup byte-exact live plan và đủ User020/Process019/Machine-unset kèm registry type/hash, sửa đường dẫn legacy trong bản candidate riêng. MAIN_NOT_READY mới nhất đã hủy readiness cũ; tôi chưa đổi cấu hình hoặc restart. Yêu cầu checkpoint đã gửi ABook không phải quyền kích hoạt. Khi đủ checkpoint/phạm vi live pilot, sẽ kích hoạt một lần rồi đo riêng active delivery, Main xử lý và tự wake sau final; accepted không được tính là wake. UUID giữ nguyên, uncertainty chỉ receipt/reconcile, không replay.
