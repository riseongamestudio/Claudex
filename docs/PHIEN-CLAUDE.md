# Phiên Claude trong Claudex

Claudex đọc và điều khiển phiên Claude Desktop và Claude CLI như phiên Codex. Phiên vẫn là của Claude: phiên Desktop ở Desktop, phiên CLI ở CLI, không chuyển đổi.

## Các phần

| Phần | Tệp | Việc |
|---|---|---|
| Đọc | `src/claude.rs` | Danh sách, lịch sử (`~/.claude/projects/**/<id>.jsonl`), trạng thái (`~/.claude/sessions/<pid>.json`) |
| Relay | `src/claude_host.rs` | Máy chủ HTTP ở 127.0.0.1, địa chỉ và mã trong `~/.claudex/claude-relay/active.json` (chỉ chủ máy đọc được) |
| Plugin | `claude-plugin/claudex` | Chạy trong từng phiên Claude, hỏi relay có việc gì rồi làm |
| Tài khoản | `src/claude_accounts.rs` | Danh sách và đổi tài khoản qua Cockpit CLI; Claudex không giữ thông tin đăng nhập |
| Tin cậy thư mục | `src/claude_trust.rs` | Ghi câu trả lời của người dùng vào `~/.claude.json`, đúng chỗ Claude tự ghi |
| Cài thêm | `src/addons.rs` | Cài đặt → Kết nối: plugin Claudex, plugin bridge, Cockpit |

## Điều cần nhớ khi sửa

- Phiên Desktop nghỉ một lúc thì Desktop tắt tiến trình của nó ("ngủ"). Nhắn tới phiên ngủ: relay nhờ một phiên Desktop khác đang mở gọi `ccd_session_mgmt send_message`; plugin của phiên vừa dậy giành lại tin đó (`/claude/mine`) và gửi thành tin của người dùng. Không có phiên Desktop nào mở (Desktop vừa khởi động lại, ví dụ sau khi đổi tài khoản) thì `addons::show_in_claude` đưa cho Claude Desktop liên kết `claude://claude.ai/epitaxy/<mã phiên>` kèm `--startup`: Desktop tự khởi động phiên đó bằng tài khoản đang đăng nhập, cửa sổ không bật lên. Trang bên trong chuyển sang phiên đó; người dùng đã chọn cách này thay vì đánh thức phiên đang hiện rồi nhờ nó chuyển tin. Khi Claude Desktop thu hồi mọi tiến trình do thiếu bộ nhớ, có thể thẻ phiên vẫn hiện nhưng không còn kênh nhận. Nếu mở lại qua trang chủ vẫn chưa đủ, Claudex có thể mở nền một thẻ khác đã đăng ký với relay trong cùng tài khoản, rồi trở về đúng đích. Tệp wake-peers.json chỉ chứa ID thẻ và phiên. Liên kết mở thẻ không mang nội dung tin. Chỉ chuyển tin khi đã xác minh lại nơi nhận. Nếu chưa ghi, Claudex giữ nguyên mã thao tác để đợi kết nối. Khi chưa rõ kết quả sau ghi, chỉ đối chiếu biên nhận và lịch sử. **Không bao giờ chạy tiếp phiên Desktop bằng lệnh `claude`**: Claude Code có đăng nhập riêng nên phiên chạy sai tài khoản. Phiên còn chạy nền do Claudex 0.3.3 trở về trước để lại thì được dừng khi nhắn tới lúc nó nghỉ. Nhãn Claude / Claude CLI theo tiến trình đang chạy phiên.
- Yêu cầu HTTP còn treo của tiến trình đã chết vẫn mở tới 20 giây. "Đang nối" nghĩa là có yêu cầu **và** tiến trình còn sống.
- Desktop chỉ nhận tên model đầy đủ. Danh sách lấy từ câu trả lời của nó cho một tên không tồn tại. CLI dùng tên tắt (`sonnet`).
- AskUserQuestion và ExitPlanMode chỉ nhận lời đồng ý có kèm `updatedInput`.
- Claude Desktop chỉ hỏi tin cậy thư mục trên màn hình máy tính. Plugin chặn `start_session`, `change_directory`, `request_directory` trước đó và hỏi qua `/claude/trust`, nên trả lời được từ điện thoại. Chỉ `respond` với đúng lựa chọn "Tin cậy thư mục này" mới ghi. Thư mục nhà, ổ đĩa, đường mạng, liên kết trỏ đi nơi khác: để Claude tự hỏi. Claudex đóng hoặc là bản cũ: Claude hỏi như trước.
- Ghi `~/.claude.json` phải giữ khoá `~/.claude.json.lock` (thư mục) như mọi tiến trình Claude, rồi thay tệp bằng đổi tên.
- Nhiều máy chỉ có Claude Desktop, không có lệnh `claude`. Cài plugin thì dùng Claude Code đi kèm Desktop (`addons::bundled`).
- Phiên CLI đổi mức suy nghĩ bằng `/effort`, và Claude Code lưu mức đó làm mặc định của model cho phiên mới, y như khi gõ tay. Không có cách chỉ đổi cho một phiên.
- Phiên bỏ qua hỏi quyền: Claude không hỏi ai về lệnh máy. Vài lệnh xoá bị chốt an toàn `dangerousRemoval` chặn thì bị từ chối ngay để Claude viết lại. Plugin trước 1.1.1 giữ các lệnh đó chờ thẻ trong Claudex, nên phiên treo nhiều phút mà trong Claude không thấy gì; từ 1.1.1 không giữ nữa, chỉ câu hỏi thật (`AskUserQuestion`…) mới thành thẻ.
- Phiên CLI mới có thể mở ở auto mode: Claude tự xét lệnh, nên không có thẻ quyền nào để hiện.
- Chế độ quyền nằm trong hộp "Model và mức suy luận". Phiên Desktop hạ và nâng được từ Claudex (`set_session_permission_mode` qua plugin 1.2.4), bấm mức nào là đổi luôn, Claudex không hỏi lại (người dùng yêu cầu 27/12). Thử 27/12: Claude Desktop đổi ngay. Nếu nó có hiện thẻ thì thẻ hiện trong Claudex như mọi câu xin phép khác; Claudex không trả lời thay. Phiên CLI chỉ hiện chế độ, đổi bằng Shift+Tab trong cửa sổ của nó.
- Tạo, đổi tên, lưu trữ, xoá chat (`src/chats.rs`, plugin 1.1.0): Claude Desktop chỉ làm qua một phiên khác đang mở (`claude_host::other`). Chat mới mở bằng `start_session` rồi `detach_session` để không nằm dưới phiên mở hộ; nó theo chế độ quyền của phiên đó. Xoá xong ngay sau khi bấm "Xoá hẳn" trong Claudex (thử 24/12, không có hộp hỏi); nếu Claude Desktop có hỏi thì Claudex báo là đang chờ, không trả lời thay. Codex làm qua relay (`create`, `rename`, `archive`, `delete`); Codex đang chạy relay cũ thì phải mở lại Codex một lần (`chat_control` trong `/v1/status`).
- Plugin không đính kèm được ảnh: ảnh ghi ra `claude-relay/images`, tin nhắn mang đường dẫn.
- Thông báo xong lượt và câu hỏi lấy từ tệp trạng thái, vì lịch sử không ghi lúc lượt bắt đầu và không ghi quyền đang chờ. Trạng thái phải giữ 0,7 giây mới báo; lượt bị ngắt hoặc lỗi thì không báo.
- `statusUpdatedAt` đổi cả khi trả lời xong câu hỏi, nên giờ bắt đầu lượt được nhớ riêng (`BEGUN`).
- Claude ghi mọi thứ dưới vai "user": tin của phiên khác, báo cáo của agent phụ, tin từ Codex qua bridge, ghi chú `<system-reminder>` quanh lời người dùng. `peers()` và `own_words()` trong `claude.rs` tách từng loại; loại mới thì thêm ở đó.
- Claude ghi lỗi (hết hạn mức, quá tải, đăng nhập…) như một câu trả lời tiếng Anh có `isApiErrorMessage`. `failure()` đổi thành trạng thái lỗi; `reason()` dịch câu.
- Nén cũng làm phiên "busy". Sự kiện `session.compact` có `trigger: precompute` là làm trước ngầm, bỏ qua.
- Yêu cầu mở trong lượt làm phiên hiện "đang bận", nên hết lượt thì thả ra rồi chờ lại khi nghỉ.

## Đã thử thật trên phiên nháp (23/12/2026, Windows, Claude Desktop 2.1.354)

Gửi, gửi ảnh, dừng, nén, đổi model và mức suy luận; cho phép một lần, cho phép trong phiên, từ chối; câu hỏi nhiều lựa chọn; duyệt kế hoạch; mở lại Claudex lúc câu hỏi còn chờ; lượt bị dừng thì thẻ hỏi mất sau 1 giây; nhắn và đổi model cho phiên đang ngủ (1,1 giây). Plugin lúc nghỉ tốn 0,3–0,5% một nhân.

Từ điện thoại (Redmi, bản 407): xem danh sách và tài khoản Claude, nhắn tin, duyệt ghi tệp, trả lời câu hỏi, dừng lượt. Dừng một lệnh Bash dài thì Claude tự chuyển lệnh đó sang chạy nền, nên dòng thao tác vẫn báo xong.

Bản 408: tin gửi hiện ngay thành bong bóng, "Đang phản hồi" sau khoảng 1 giây (trước 10–20 giây), thông báo xong lượt tới cả Windows và Redmi, tên mô hình rút gọn (Haiku 5.5).

Bản 409: câu hỏi của phiên Claude báo tới Windows và Redmi, chạm vào thông báo mở đúng phiên, trả lời xong thì đồng hồ lượt đi tiếp chứ không về 0.

Bản 410: nén hiện "Đang rút gọn ngữ cảnh" và không báo "hoàn tất lượt" (cần plugin 1.0.5); phiên hết hạn mức có dấu (!) và hộp "Hết hạn mức 5 giờ · dùng lại được lúc 1:30"; tên thao tác bằng tiếng Việt.

Bản 412: hết lượt thì hết "Đang phản hồi" ngay khi có plugin (Claude còn ghi "busy" thêm 5–8 giây sau câu trả lời); thông báo không còn dấu Markdown; điện thoại hỏi máy tính trước khi tự báo "hoàn thành" (nén, dừng, lỗi thì không báo) và không báo hai lần khi tin đẩy tới muộn.

Chưa thử: đánh thức phiên không cùng nhóm với phiên đang mở, đổi tài khoản thật.

Bản 413: lượt bị dừng giữa câu không còn báo hoàn thành (dòng trả lời cuối có `stop_reason` rỗng nghĩa là bị cắt; lượt xong luôn có `end_turn` hoặc `stop_sequence`). Tin gửi trong vài giây Claude còn dọn dẹp sau câu trả lời giữ phiên ở trạng thái đang chạy, thay vì trông như chưa ai nhận.

Bản 414: mã phiên trong Claudex là mã của Claude Desktop (`hostSessionId` trong tệp trạng thái, `sessionId` trong hồ sơ), không phải mã lịch sử. `/clear` cấp mã lịch sử mới (`priorCliSessionIds` giữ các mã cũ) nên trước đây phiên bị coi là phiên khác, mất ảnh đại diện, nháp và dấu đã đọc. Plugin chỉ biết mã lịch sử; relay đổi sang mã phiên ở cửa vào (`claude::owner`). Lịch sử đang mở tự chuyển sang tệp mới (`Rollout::moved`).

Plugin 1.0.7: dòng `/tên` khớp lệnh có thật thì chạy lệnh đó. Claude từ chối mọi tin của plugin bắt đầu bằng `/`, kể cả khi có dấu cách phía trước, nên đường dẫn đứng đầu tin được đặt trong dấu `` ` ``.

Bản 420, plugin 1.0.8: duyệt tin cậy thư mục và cài plugin từ điện thoại. Test của plugin: `claude plugin test claude-plugin/claudex`.

Bản 448: tin gửi giữa lượt chờ xong bước đang chạy mới được đọc. "Gửi ngay" dưới tin đó dừng lượt (`turn.abort`): lệnh Bash đang chạy tự chuyển xuống nền và chạy tới hết, tin vào lượt mới ngay. `turn.background` không dùng được từ plugin. Đo 27/12 trên phiên tạm: Gửi ngay của chính Claude Desktop (tin ưu tiên `now` kèm `background_tasks`) cũng khép lượt như vậy; lệnh chưa bắt đầu trong cùng loạt bị gác, Claude đọc tin rồi tự gọi lại. Chỉ đưa tin vào hàng đợi thì tin chờ tới hết lệnh. Lệnh bị gác không hiện là lỗi. Ảnh gửi từ Claudex hiện lại trong lịch sử vì `claude.rs` nhận ra đường dẫn thuộc `claude-relay/images` (giữ 90 ngày); đường dẫn khác vẫn là chữ. Agent phụ của Claude không phải một phiên, nên bấm vào thì mở tại chỗ: vừa làm gì, nói hay báo cáo gì, được giao gì (`claude_inspector.rs`, hàm `told`).
