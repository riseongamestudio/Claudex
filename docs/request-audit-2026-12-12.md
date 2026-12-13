# Đối chiếu yêu cầu Cockdex từ nhật ký gốc — 12/12/2026

**Trạng thái hiện tại:** xem [đối chiếu0.1.25](completion-audit-025.md).
Tài liệu này giữ nhật ký/bằng chứng theo phiên bản gốc; các mục “đang QA”,
helper019 hoặc chờ restart dưới đây không phải chỉ dẫn vận hành hiện tại.

**Kết luận: chưa hoàn thành toàn bộ.** Báo cáo này thay cho việc suy từ các bản tóm tắt compact.

**Cập nhật sau restart mới nhất:** Relay0.1.19 đã hoạt động trong chính chat gốc.
Đã gửi chữ, ảnh, tệp và trả lời câu hỏi async gốc từ app Android thật trên máy ảo;
không còn dùng chat Fish Sort trung chuyển. Edge đọc/bấm đạt cùng phiên.
`work/native-019-runtime.json` chứa bằng chứng rollout gốc, không phải fixture.
Mục G01/G02/G06 đã có bằng chứng native đầu-cuối; G05 chứng minh async và nút Bỏ qua
đóng cục bộ mà không gửi đáp án/tin nhắn, chưa chứng minh đủ mọi dạng duyệt quyền.
G12 có thông báo hoàn thành root thật sau3288ms; G15 có trích dẫn về đúng chat gốc.
G08 được cập nhật theo yêu cầu mới:
gom cả đợt thought/execute/write vào một nhóm, thought không có fold riêng.
G13 đã cài sửa recent-user reconciliation và cập nhật chat ngoài bộ lọc;
Android thật đã xác nhận echo1/outbox0, Windows paste cũng đồng bộ đúng. Các câu “helper0.1.18/chờ restart” bên dưới
là ảnh chụp trước restart, đã hết hiệu lực; không hỏi restart lại.

Đã quét tuần tự toàn bộ hai rollout gốc của Tool Codex và Fish Sort (không chỉ đoạn còn trong context). Khôi phục 613 nội dung duy nhất sau loại bản sao; Tool Codex có 67 tin đến dạng delegation. Trong chuỗi lỗi điện thoại được gắn nhãn Fish Sort/Tool Codex từ 22:36 ngày 11/12 tới 00:19 ngày 12/12 có 29 tin, ánh xạ đầy đủ bên dưới. Các báo cáo kỹ thuật Planka/Publisher được đọc nhưng không đánh đồng với lỗi do bạn gõ trên điện thoại.

Tin đến được lưu trong `response_item.function_call_output.output` của `send_message_to_thread`, và bản sao `event_msg.item_completed`. Chỉ đọc user messages sẽ bỏ sót. Ledger bridge chỉ ghi hai tin Claude thử; nó không phải bản sao tất cả tin Cockdex. Không suy sender từ chat trung chuyển.

Bản UI/backend0.1.20 đã cài; máy ảo0.1.20/code21. Các bằng chứng native0.1.19 dưới đây vẫn ghi đúng phiên bản đã đo; helper0.1.19 không đổi, đang phục vụ chính chat này. API native send/images bật; can_respond=false khi không có câu hỏi chờ là bình thường. Không cần restart Codex thêm. `work/020-ui-installed.json` xác nhận backend mới và Relay giữ nguyên.

## Các yêu cầu và mức hoàn thành

Yêu cầu mới trong lượt hiện tại được theo dõi ở G23/G24, ngoài29 tin đã khôi phục.
Chi tiết bản hiện tại: [validation020](validation-020.md).

| ID | Yêu cầu | Trạng thái | Bằng chứng và giới hạn |
| --- | --- | --- | --- |
| G01 | Gửi ảnh từ Cockdex | **Native gốc đạt trên máy ảo** | Chọn PNG bằng bộ chọn Android thật, model chat này nhận một native image part; không qua carrier. `work/native-019-runtime.json`, dòng37458. |
| G02 | Đính kèm tệp bất kỳ | **Native gốc đạt trên máy ảo** | Chọn txt bằng Android picker, upload tới PC, model nhận file context và đọc đúng bytes. Giới hạn20MiB/tệp,8tệp/lượt. `work/native-019-runtime.json`. |
| G03 | Paste ảnh | **Windows thật tới native gốc đạt** | Paint copy bitmap, Cockdex Ctrl+V hiện preview; root nhận1native image part, outbox được gỡ. `work/windows-paste-019-runtime.json`. |
| G04 | Paste video/tệp trên PC | **Windows thật tới native gốc đạt** | Explorer Ctrl+C txt/mp4, Cockdex Ctrl+V; root nhận2tệp, bytes/SHA256 khớp. Video là tệp đính kèm; không khẳng định model giải mã video. `work/windows-paste-019-runtime.json`. |
| G05 | Nối đủ mọi dạng câu hỏi/quyền | **Async gốc và Bỏ qua đạt; quyền chưa đủ bằng chứng** | Đáp án Android về đúng original request_user_input_async call_e110384e02a94dd59bfa5d565c2bcd4b. Nút Bỏ qua trên câu hỏi gốc trả client_dismissed, xóa form và không gửi đáp án/tin nhắn; đây là đóng cục bộ, không phải duyệt quyền. Probe quyền đọc không tạo actionable request ở Full access/never; không tính PASS quyền. `docs/validation-019-native.md; work/native-skip-019-runtime.json`. |
| G06 | Tin người dùng điện thoại bị gắn người gửi Fish Sort | **Native gốc đạt** | Text/ảnh/tệp thật từ composer Android vào role=user của chính chat này, không delegation wrapper. `work/native-019-runtime.json`, dòng37395/37458. |
| G07 | Danh tính thật của Claude; thà không nhãn còn hơn sai | **Chưa sửa được trong Codex Desktop** | Đã đọc schema/renderer host hiện cài: không có tham số sửa/ẩn sender chip, callerSource chỉ codex/chatgpt. Bridge hiện gửi payload-only; provenance thật đọc qua list_received, không suy từ chip hay header cũ. Không giả identity hoặc biến Claude thành người dùng. `docs/sender-collaboration-review-2026-12-12.md`. |
| G08 | Suy nghĩ hiện trực tiếp; giữ nhóm thought/execute/write | **Đã sửa/cài theo yêu cầu mới** | Khôi phục một fold cho cả đợt; thought có nội dung hiện inline bên trong nhóm, không nested fold riêng. Python+JS và regression đạt. `work/019-ui-installed.json`. |
| G09 | Lệnh dài không được nhiều dòng khi fold đóng | **UI thực tế đạt ở viewport411px** | Dòng lệnh227ký tự khi fold đóng cao16.5px, nowrap/hidden/ellipsis; nhóm khôi phục ở trạng thái đóng. Không suy mọi kích thước từ một phép đo. `work/collapsed-019-runtime.json`. |
| G10 | Ô nhập dài chui dưới bàn phím | **Đã sửa/cài; máy ảo đạt** | Tái hiện và đo composer bottom 363 trong viewport 375 khi IME mở. OPPO chưa được cài 0.1.19. Bằng chứng: `app/chat-shell.css; work/018-keyboard.png`. |
| G11 | Enter trên điện thoại phải xuống dòng | **Đã sửa/cài; máy ảo đạt** | Phím Enter Android đổi 30 dòng thành 31 mà không gửi. Desktop vẫn Enter gửi, Shift+Enter xuống dòng. Bằng chứng: `app/control.js; docs/validation-018.md`. |
| G12 | Thiếu thông báo khi task hoàn thành | **Lifecycle root thật đạt trên máy ảo** | Observer chỉ đọc thấy turn01a2682b-c167-71e0-9eee-dfda9118536d hoàn thành và đúng thông báo Android sau3288ms, Android HOME/PC tray-only; không inject FCM hoặc completion. Regression giữ16completionevents qua lượt mới đạt. Không khẳng định mọi lifecycle/Doze/mạng đều tức thì. `work/original-completion-019-runtime.json`. |
| G13 | Tin Cockdex dồn cuối hoặc giữ bong bóng tạm | **Native Android và Windows đạt** | Sửa receipt tail và selected-chat ngoài bộ lọc không refresh. Máy ảo sourceCLI không có root trong rail: gửi root, echo1/outbox0, không reload. Windows2lượt paste cũng được đồng bộ đúng vị trí. `work/native-ui-019-runtime.json; work/windows-paste-019-runtime.json`. |
| G14 | Giữ ghép nối qua đổi mạng/restart | **Đạt restart app/alias; còn thiếu trường hợp thật** | Kho auth ổn định và cookie 365 ngày; ghép nối cũ trên máy ảo xác thực và giữ qua restart Cockdex. Sửa DNS Tailscale ưu tiên hơn raw IP trả 404. Chưa tái hiện topology OPPO phát 4G hoặc mọi cookie cũ bị AppData shadowing. Bằng chứng: `app/control.py; app/network.py; app/discovery.py; work/paired-restart-019.json; work/emulator-pairing-018.json`. |
| G15 | Bôi đen một đoạn rồi reply | **Native gốc đạt trên máy ảo** | Chọn trích đoạn trong Android, gửi câu QA quote reply0.1.19; chính chat root nhận envelope Quoted message và yêu cầu gốc. UI sau gửi giữ trích dẫn, không lộ raw header, không còn outgoing. Bằng chứng là user message gốc trong rollout; không có report JSON riêng cho lượt này. `work/native-quote-019-ui.js` ghi workflow, không thay bằng chứng nhận gốc. |
| G16 | Mọi chat phải xem xét yêu cầu chat khác, không đòi nhắn lại | **Default của plugin đã đóng gói; chưa bảo đảm toàn nền tảng** | MCP initialize và skill có chỉ dẫn xem xét mọi tin phối hợp, tiếp tục phạm vi người dùng đã giao; installer đóng gói cả hai. Canonical/cache Codex/cache Claude khớp hash, không cần AGENTS bổ sung để mang chỉ dẫn xem xét. Ủy quyền của người dùng và duyệt bắt buộc vẫn riêng biệt; không bảo đảm mọi host/chat cũ đều làm theo. `docs/sender-collaboration-review-2026-12-12.md`. |
| G17 | Dọn file/folder bằng tool, không Explorer mặc định | **Đã chẩn đoán; chưa loại bỏ mọi chặn** | Đã phân biệt bộ duyệt từ chối trước chạy với NTFS; xóa literal file rồi thư mục rỗng thành công. Đã cập nhật hướng dẫn. Không thay đổi/vượt bộ duyệt bắt buộc và không khẳng định mọi lệnh recursive đều chạy được. Bằng chứng: `C:/Users/NGDtuanh/.codex/AGENTS.md; docs/validation-018.md`. |
| G18 | Mở chat phải tự tải nội dung thay vì bắt bấm tải phần cũ | **Regression và cuộn history thực tế đạt** | Tool-only/empty tail tự nạp trang trước, có guard không tiến triển/lỗi. Trên chat root thật, cuộn gần đầu làm message6→16, group6→15 mà không bấm nút history. Phép đo này chứng minh cuộn tải thêm; chưa tái hiện đúng mọi lần mở chat rỗng trên OPPO. `work/history-scroll-019-runtime.json; tests/verify_monitor_detail_ui.cjs`. |
| G19 | Thông báo ghép nối có nút lựa chọn | **Đã sửa/cài; Windows thật đạt** | History toast có Approve/Reject; URI từ thông báo giải quyết đúng request, sửa dấu / Windows tự thêm. Bằng chứng: `app/notifications.py; app/notification_control.py; app/launcher.pyw; work/pair-toast-019-runtime.json`. |
| G20 | Khởi động cùng Windows mặc định bật; chọn mở cửa sổ hay tray | **Đã sửa/cài; cấu hình thật đạt** | Registry enabled, command_matches=true, show_window=false; có tùy chọn mở cửa sổ và giữ lựa chọn tắt đã lưu. Không tuyên bố đã restart cả Windows. Bằng chứng: `app/desktop.py; app/control.js; work/request-audit-live-status.json`. |
| G21 | Đã nhận kết quả mở ra không tìm thấy phiên | **Dòng gốc trên Android đạt** | Mở nhóm và dòng Đã nhận kết quả thật, sequence14999 không có call_id: UI hiển thị953ký tự, khớp backend và SHA256 của JSONL gốc dòng40433. Không còn loading/notfound. Chưa suy mọi archive/file xoay vòng. `work/orphan-result-020-runtime.json`, `work/orphan-result-020-source.json`. |
| G22 | Không bỏ quên việc sau restart/compact, không dừng khi còn việc | **Đã khôi phục checklist; toàn bộ công việc vẫn chưa xong** | Nhật ký gốc được quét theo cấu trúc, gồm FunctionCallOutput và ItemCompleted, không chỉ role=user. Từng tin điện thoại được ánh xạ bên dưới; không coi bản build/fixture là hoàn thành. Bằng chứng: `work/audit-cockdex-requests.py; docs/request-audit-2026-12-12.md`. |
| G23 | Cài đặt riêng thông báo câu hỏi/duyệt và hoàn thành; PC mặc định tắt, điện thoại mặc định bật | **Đã cài; UI Windows và Android thật đạt** | Hai công tắc lưu độc lập, per paired session ở phone và file riêng ở PC; lọc FCM khi gửi và cả polling dự phòng, thu hồi vẫn đến. HTTP CSRF/persistence/error rollback và UI tests đạt. `work/notification-preferences-windows-runtime.json`, `work/020-android-notification-prefs-runtime.json`; Android tắt thông báo vẫn trả lời đúng original request, cả hai mục đã khôi phục bật. |
| G24 | PC đổi mạng/địa chỉ vẫn phải tự kết nối lại cùng máy đã ghép, không chọn profile mới | **Đã sửa/cài; runtime HMAC/auth đạt, còn giới hạn topology** | Discovery đưa exact paired-ID candidate qua HMAC/auth, queue khi worker busy, kiểm tra sức khỏe foreground và giữ origin đang sống. Cookie không gửi cho máy chỉ trùng tên. Java và instrumentation actual Connections đạt4982ms, không ghép lại; cùng host khác cổng và callback discovery kiểm thử, chưa chứng minh gói mDNS hoặc mạng hotspot thật. Không hiện thêm optionIP cho PC đã ghép. |

## Từng tin đã đọc lại

Yêu cầu bổ sung G25: từ Tất cả phiên mở một chat rồi Back phải trở về đúng màn
hình danh sách, giữ vị trí cuộn/bộ lọc; rà toàn bộ navigation cho menu, cài đặt,
ảnh, ghép nối và deep link. Đã tái hiện trên Android thật của máy ảo: chọn thẻ
rồi hardware Back đưa ra HOME, không về danh sách. Đã cài lịch sử route và đồng bộ Back Android. ActualhardwareBack giữ đúng
overview120, sourceCLI/wall/medium; sourceDesktop/rows/search cũng giữ nguyên.
Ảnh/info/cài đặt/menu/bộ lọc đóng một lớp; warm và repeatednotification mộtBack
về đúng danh sách. `work/020-navigation-runtime.json`,
`work/navigation-windows-020-runtime.json`; chi tiết
[Navigation020](navigation-validation-020.md). Không tuyên bố OPPO runtime.

Thời gian dưới đây là Asia/Saigon. Số dòng là dòng trong rollout Tool Codex gốc; “chat vận chuyển” không phải kết luận về tác giả.

### Tin 432 · 11/12 22:36:59 · dòng 33944

> chat từ cockdex tôi muốn gửi được ảnh

Đối chiếu: G01.

### Tin 433 · 11/12 22:38:13 · dòng 33963

> còn đợi gì mà không làm?

Đối chiếu: G22.

### Tin 434 · 11/12 22:39:18 · dòng 33975

> tôi đang gửi thẳng cho bạn từ cockdex trên điện thoại

Đối chiếu: G06.

### Tin 435 · 11/12 22:44:17 · dòng 34028

> ngoài ra thì bên fish sort đang có một câu hỏi nhưng từ trên điện thoại nó không cho tôi lựa chọn mà chỉ ghi dòng chữ "trả lời trong cockdex desktop"

Đối chiếu: G05.

### Tin 436 · 11/12 22:46:50 · dòng 34042

> các suy nghĩ của codex có nội dung, nhưng nó nằm trong một cái foldout "Đã suy nghĩ <x>s" trong khi trong app thật là nội dung của suy nghĩ được hiện thẳng cơ mà?

Đối chiếu: G08.

### Tin 438 · 11/12 22:51:03 · dòng 34080

> đây là một tin nhắn tôi gửi trực tiếp cho bạn từ cockdex nhưng app codex lại đang hiển thị nó là chat từ phiên fissh sort gửi

Đối chiếu: G06.

### Tin 439 · 11/12 23:20:11 · dòng 34440

> không chỉ gửi ảnh mà tôi còn muốn attach file bất kỳ

Đối chiếu: G02.

### Tin 440 · 11/12 23:21:06 · dòng 34456

> phần foldout thực thi lệnh thì lệnh dài bị hiện ra nhiều dòng trong khi tôi vẫn chưa expand cái dòng đó

Đối chiếu: G09.

### Tin 441 · 11/12 23:21:06 · dòng 34458

> giờ chat nào cũng bị: gửi từ chat khác không xem xét mà luôn mặc định yêu cầu phải có chat trực tiếp

Đối chiếu: G16.

### Tin 442 · 11/12 23:22:39 · dòng 34480

> cockdex điện thoại chat tin nhắn dài là cái ô nhập nó bị thụt xuống dưới bàn phím ảo

Đối chiếu: G10.

### Tin 443 · 11/12 23:22:39 · dòng 34482

> thiếu thông báo khi phiên chat hoàn thành task

Đối chiếu: G12.

### Tin 444 · 11/12 23:23:54 · dòng 34499

> các tin nhắn được gửi từ cockdex thì cockdex luôn hiện thị stack hết ở cuối chat

Đối chiếu: G13.

### Tin 445 · 11/12 23:24:20 · dòng 34508

> sửa danh tính cho tin nhắn từ claude cho chuẩn

Đối chiếu: G07.

### Tin 446 · 11/12 23:25:01 · dòng 34520

> sửa danh tính cho tin nhắn từ claude cho chuẩn. nếu cứ hiện sai thành được gửi từ fissh sort thì thà đừng hiện

Đối chiếu: G07.

### Tin 447 · 11/12 23:26:49 · dòng 34562

> các phiên chat trong codex bình thường giao tiếp với nhau. các đoạn chat cũng không hề xem xét yêu cầu mà cứ bảo là phải nhắn trực tiếp mới làm

Đối chiếu: G16.

### Tin 448 · 11/12 23:27:50 · dòng 34590

> cùng một điện thoại, máy tính nhưng cứ kết nối mạng khác là điện thoại lại phải xin kết nối lại một lần

Đối chiếu: G14.

### Tin 450 · 11/12 23:29:08 · dòng 34628

> cockdex chưa có tính năng bôi đen một đoạn tin nhắn rồi reply đoạn tin nhắn đó như app codex có

Đối chiếu: G15.

### Tin 451 · 11/12 23:30:26 · dòng 34649

> chỉ tiếp nhận yêu cầu của chat đã xác minh là thế nào? phải luôn tiếp nhận chứ?

Đối chiếu: G16.

### Tin 452 · 11/12 23:33:10 · dòng 34695

> tại sao tôi phải cấp quyền thì bạn mới tiếp nhận yêu cầu từ chat khác? tất cả mọi chat đều ohair mặc định tiếp nhận yêu cầu của chat khác. xem xét chứ không mặc định cúa thất của chat khác là yêu cầu nhans trucej tiếp và gạt đi luôn

Đối chiếu: G16.

### Tin 453 · 11/12 23:37:47 · dòng 34772

> tôi đang không nói riêng chat gửi từ phiên claude khác hoặc chat gửi từ phiên codex khác. tôi cũng không nói riêng bạn

Đối chiếu: G16.

### Tin 454 · 11/12 23:47:14 · dòng 34960

> chat trên điện thoại, nhấn phím xuống dòng ở bàn phím ảo thế là nó gửi luôn trong khi tôi muốn xuống dòng?

Đối chiếu: G11.

### Tin 455 · 11/12 23:48:44 · dòng 34993

> gửi ảnh không chỉ bấm nút đính kèm ảnh đâu nhé. tôi paste ảnh vào ô chat thì vẫn phải được

Đối chiếu: G03.

### Tin 456 · 11/12 23:50:15 · dòng 35020

> trên máy tính hình như còn paste được cả video

Đối chiếu: G04.

### Tin 457 · 11/12 23:54:34 · dòng 35087

> tất cả các phiên chat codex hoàn toàn thất bạn ở nhiệm vụ xoá file, folder (ví dụ nhiệm vụ xoá rác mà nó đã tự tạo ra trong quá trình làm việc). nó thậm chí còn dùng computer use để điều khiển máy tính mở explorer để bấm thủ công chuyển file vào thùng rác, mặc dù chúng đã được quyền full access, khắc phục đi

Đối chiếu: G17.

### Tin 458 · 11/12 23:57:51 · dòng 35146

> một số phiên chat mở lên nó không tự load tin nhắn mà hiện ra một nút "tải phần cũ hơn" bắt tôi phải bấm

Đối chiếu: G18.

### Tin 461 · 12/12 00:13:47 · dòng 35177

> vừa restart
>
> cùng một điện thoại, máy tính. sao vừa restart xong thì máy tính lại phải accept connect lại một lần nữa là thế nào?
>
> mà trong thông báo yêu cầu kết nối thì có luôn nút lựa chọn đi, tôi đỡ phải mở app
>
> app cho thêm cài đặt khởi động cùng window, mặc định bật

Đối chiếu: G14, G19, G20.

### Tin 462 · 12/12 00:15:23 · dòng 35211

> cài đặt khi khởi động là có mở cửa sổ hay không (chỉ xuất hiện ở tray thôi)

Đối chiếu: G20.

### Tin 463 · 12/12 00:16:14 · dòng 35226

> restart xong bạn còn nhớ những việc bạn đang làm trước đó không?

Đối chiếu: G22.

### Tin 464 · 12/12 00:19:13 · dòng 35263

> trong danh sách lệnh thi thoảng có một dòng "đã nhận kết quả". tôi expand ra thì bên trong là dòng "đang tải lệnh và kết quả..." sau đó thì dòng này chắc chắn sẽ biến thành "không tìm thấy phiên trong khoảng đã chọn"

Đối chiếu: G21.

## Thứ tự việc còn lại

Cập nhật G05 sau lượt form/navigation: UI/backend020 mới đã build, smoke và cài;
Android debug020 cập nhật giữ dữ liệu trên máy ảo. Biểu mẫu typed kiểm bốn format,
custom form lồng nhau/mảng/nullable có bộ nhập và kiểm schema gốc offline.
Generic URL có đường mở trình duyệt ngoài và consent riêng, không giả đã xác
thực. Helper020 mới đã qua probe engine2770 và tự kiểm tài nguyên đóng gói,
nhưng chỉ staged riêng; helper019 đang phục vụ chat được giữ nguyên. Form tương
thích019 vẫn trả lời được; URL mới trên019 chỉ đọc. Fixture WebView411/900 đạt
không tràn ngang, không che nút, payload khớp; đây chưa phải bằng chứng mọi
loại duyệt native gốc. `work/form-runtime-020.json`,
`work/020-relay-features.json`, `docs/validation-020.md`.

1. Kiểm chứng những biến thể duyệt quyền còn lại; async gốc, text/image/file và Edge cùng phiên đã đạt. Không dùng fixture để thay bằng chứng native.
2. Danh tính thật của Claude: tìm phương án API hỗ trợ; nếu không có phải giữ là chưa giải quyết, không tuyên bố native human input đã sửa được sender Claude.
3. Kiểm chứng lifecycle thông báo hoàn thành cho các loại phiên thật, không chỉ transport FCM. Paste bitmap và tệp/video trong cửa sổ app Windows thật đã đạt.
4. Xác nhận lỗi UI đã sửa trên đúng dữ liệu chat cũ và OPPO khi có thiết bị; topology đổi mạng4G/hotspot còn chưa tái hiện.
5. Rà mặc định phối hợp liên-chat ở phạm vi plugin/máy khác và điều kiện cleanup bị policy chặn; không hứa thay được giới hạn host bằng sửa AGENTS cục bộ.

Các mục hiển thị suy nghĩ, fold lệnh, quote, auto-history và orphan output đã cài mã sửa; mức kiểm chứng cụ thể ghi riêng ở bảng, không gom thành “xong hết”.

Nguồn kiểm tra live: `work/request-audit-live-status.json`. Trong lượt audit đã chạy lại 5 bộ regression: overview, detail UI, external-control UI, restart và engine-upgrade; đều đạt. Không commit/push hay tạo automation.

## Later direct requests and continuation

These requests arrived after the original613-record audit. The existing
historical rows remain evidence of their own measured versions.

| ID | Request | Current result and limit |
|---|---|---|
| G26 | Phone image/file buttons do nothing; Check Updates incorrectly says latest | Actual OPPO was016, which lacks native picker. Signed020/code21 is now on GitHub with matching source and checksums. Installed PC API additionally projects Android availability for old loaded pages. Human retried and confirmed new version installed. No direct OPPO post-update version/pairing/push readback. work/release020/published.json and work/update-compat/runtime.json. |
| G27 | View agents in a chat and operate them | Installed Agent panel and old child transcript navigation verified. Native v2 rejects direct child input; explicit parent route identifies the real parent and confirms parent admission only. Installed021 route now supports images/files with exact ancestry assertions and child-scoped upload validation. Actual root parent admitted a usable native icon and byte-verified file; child execution is not claimed. Direct child Stop stays disabled. work/release020-installed-agent-runtime.json. |
| G28 | Show incoming cross-chat messages | Exact native output/mirror parsing, safe full-envelope handling, stable IDs, bounded old-cache projection and lazy full text installed. Actual original Planka and Main messages visible. Transport labels do not prove a human/Claude author. |
| G29 | Fish Sort remains running after completion | Orphan serial turn/cache state fixed, tests and installed idle state verified. Later actual Fish Sort work may legitimately become active again. work/latest-installed-runtime-020.json. |
| G30 | Name the source chat; fold long incoming messages | Installed exact UUID title lookup, rename refresh, source link and default3-line preview. Actual original Main message:76.5px collapsed vs446.25px expanded in narrow Windows WebView; exact Main link and Back verified. Actual Android native tap/DOM and later pristine native screenshots also expand. CDP attachment can blank the emulator framebuffer; no product paint/GPU workaround ships. work/named-incoming-runtime.json. |
| G31 | Official workerCLI reports into existing Main, including wake after final | Opt-in registered gateway candidate committed0e05861, WAL/idempotency/uncertainty and bounded read-only reconciliation reviewed. Frozen helper and fresh-venv client tests pass; actual isolated2770 engine proves idle start/active queue/persistence. Live Main pilot NOT run. Main is NOT READY for restart; Fish Sort is checkpointed. Never borrow contextThreadId or treat worker reports as new authority. docs/worker-gateway-cli.md. |

## Current 0.1.21 continuation

- G32: phone native clipboard/IME image paste and keyboard-height inline photo
  gallery are under actual emulator QA. Browser receiver bounds, busy state and
  picker chat binding pass focused tests; do not claim Android gallery complete
  before its native gesture test passes.
- G33: consistent Agent/Hẹn giờ/Yêu cầu Codex toolbar, one panel, removal of the
  header New control and API-history relocation implemented and installed.
  Actual source WebView411/900, real request paging and Back pass.
- G34: raw automation request AND assistant response XML fixed and installed.
  Original ABook records pass source projection and installed session/history
  API checks; an owned native Windows WebView shows the original answer cleanly.
- Independent platform update selection/SemVer/cache/old-page fixes pass.
  Android021/public release is pending final native QA and signed packaging.
- Main briefly sent READY and then explicitly superseded it with NOT_READY.
  Latest state always wins: no candidate activation or Codex restart. The
  bounded future coordination/rollback/pilot plan is worker-pilot-2026-12-12.md.

Current evidence and remaining limits: validation-021.md.
