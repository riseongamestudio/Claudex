# Worker chạy nền trong Claudex

Claudex có công cụ `start_worker` để tạo một worker Codex không mở cửa sổ và giao việc qua cùng đường nhắn tin giữa các phiên. Sau khi tạo, dùng `send_to_codex` để gửi tiếp, kể cả khi worker đang làm việc hoặc đang nghỉ. Khung tự xác định phiên gửi; không cần viết tên người gửi vào nội dung, tạo hộp thư dự án hay sửa `AGENTS.md`/`CLAUDE.md`.

Tài liệu này mô tả API trong mã nguồn hiện tại. Nó không phải biên bản chứng nhận chạy thật trên mọi hệ điều hành. Phần [Giới hạn hiện tại](#giới-hạn-hiện-tại) phân biệt rõ những nhu cầu chưa có API tương ứng.

## Chuẩn bị

- Cài hoặc cập nhật phần tích hợp Claude/Codex do Claudex cung cấp trong Cài đặt. Phiên sử dụng phải thấy các công cụ `start_worker`, `send_to_codex` và `list_received`.
- Máy chạy worker cần Node.js 20 trở lên, Python 3.10 trở lên và một Codex CLI bản native có `app-server daemon`/`app-server proxy`. Phiên Codex phải đăng nhập và có cấu hình quyền phù hợp.
- Python phải có trong `PATH` của phần tích hợp. Có thể cấu hình `CLAUDEX_WORKER_PYTHON` là đường dẫn tới Python nếu môi trường không tìm thấy đúng bản. Công cụ kiểm phiên bản trước khi khởi chạy; nó không tự tải Python.
- Các bên dùng cùng tài khoản hệ điều hành, cùng `CODEX_HOME` và cùng thư mục trạng thái của phần tích hợp. Đây là worker cục bộ, không phải dịch vụ điều phối nhiều máy.
- Thư mục làm việc phải tồn tại. Không cần bản checkout mã nguồn Claudex để chạy gói đã cài; gói phải kèm `worker_host.py` và `transport.py`.

Nếu daemon chưa chạy và kết nối xác nhận đúng trường hợp đó, khung có thể gọi `codex app-server daemon start`. Nó không dừng hoặc khởi động lại daemon đang có. Cấu hình `CLAUDE_CODEX_BRIDGE_DAEMON=off` được tôn trọng. Cài đặt ghim vào một máy SSH khác không dùng được `start_worker` cục bộ.

## Giao việc bằng lời thường

Trong phiên Claude hoặc Codex đã nạp phần tích hợp, có thể yêu cầu:

> Tạo một worker kiểm lỗi cuộn trong thư mục dự án này, effort high. Chỉ đọc mã và báo kết quả.

Phiên gọi `start_worker` với tên ngắn, thư mục tuyệt đối, model và effort cụ thể. Sau đó có thể yêu cầu:

> Nhắn cho worker vừa tạo: tập trung vào việc giữ vị trí khi tải tin cũ.

Phiên gửi tiếp bằng `send_to_codex` tới `thread_id` đã nhận. Không tạo lại worker cho từng tin. Nếu chỉ biết tên, dùng `list_codex_threads` để lấy địa chỉ; nếu trùng tên, cần phân biệt đúng phiên trước khi gửi.

Việc phiên tự chọn đúng công cụ còn phụ thuộc phần tích hợp và skill đã được nạp trong phiên đó. Có công cụ trong mã nguồn chưa đủ chứng minh một phiên mới đã được cài đúng.

## API tạo worker

`start_worker` nhận các trường sau:

| Trường | Yêu cầu |
| --- | --- |
| `operation_id` | UUID mới được tạo trước lần gọi đầu; giữ nguyên để tra lại đúng thao tác. |
| `name` | Tên công việc 2–6 từ, tối đa 100 ký tự; không có đường dẫn hay xuống dòng. |
| `cwd` | Đường dẫn tuyệt đối tới thư mục đang tồn tại. |
| `model` | Chọn đúng mã model của tài khoản. Host kiểm tra cả model và effort qua model/list trước khi tạo phiên. |
| `effort` | Bắt buộc: `low`, `medium`, `high`, `xhigh`, `max` hoặc `ultra`. |
| `message` | Nhiệm vụ; Unicode hợp lệ, không rỗng, không NUL, tối đa 65.536 byte UTF-8. |
| `include_message` | Tùy chọn. `false` chỉ ẩn phần lặp lại nội dung trong kết quả trả về. |

Ví dụ cấu trúc, các giá trị trong dấu `<…>` phải được thay trước khi gọi:

```json
{
  "operation_id": "<UUID mới>",
  "name": "Kiểm lỗi cuộn",
  "cwd": "<thư mục dự án tuyệt đối>",
  "model": "gpt-6.1-sol",
  "effort": "high",
  "message": "Chỉ đọc mã xử lý cuộn, tìm nguyên nhân làm mất vị trí và báo kết quả.",
  "include_message": false
}
```

### Đổi model khi worker đang nghỉ

Với host riêng từ bridge 1.2.15, người vận hành có thể chạy lệnh sau từ thư mục plugin đã cài. Dùng state_dir và thread_id của chính worker đó.

Trong chat, dùng công cụ `configure_worker` với đúng ba trường `thread_id`, `model` và `effort` theo yêu cầu của người dùng. Nếu worker đang bận, chờ hết lượt. Công cụ không tự gửi tin hay ngắt lượt.

Lệnh quản trị tương đương

    python -B worker-host/worker_host.py configure --state "<state_dir>" --thread-id "<thread_id>" --model "<model>" --effort "<effort>"

Lệnh xác minh UUID và kiểm tra cả host lẫn engine đang nghỉ. Worker giữ cấu hình này cho các lượt tiếp theo và khi tự hồi. Lệnh từ chối nếu còn lượt chạy, yêu cầu quyền, lệnh tạm dừng hoặc lịch thử lại. Nó không gửi tin hay mở lượt. Nếu thấy owner_upgrade_required, host cũ vẫn giữ nguyên và cần được nâng cấp vào lúc nghỉ. Cấu hình đăng ký gốc được giữ để kiểm tra danh tính. Trường turn_settings trong status cho biết lựa chọn đang có hiệu lực.

### Khởi tạo phiên

Khung thực hiện theo thứ tự:

1. Xác định phiên gọi từ ngữ cảnh runtime; không nhận trường người gửi do nội dung tự khai.
2. Lưu đăng ký thao tác trước khi tạo tiến trình.
3. Kiểm Python, kết nối daemon và khởi chạy host nền tách khỏi tiến trình gọi.
4. Host mở `codex app-server proxy`, tạo phiên bằng `thread/start`, đặt tên bằng `thread/name/set` rồi giữ kết nối.
5. Khung kiểm IPC để đối chiếu PID, tên, model, effort và trạng thái sẵn sàng.
6. Giao nhiệm vụ đầu tiên qua đường peer chuẩn, cùng mã thao tác, với model/effort đã chọn.

Kết quả có `worker` chứa `thread_id`, `name`, `cwd`, `model`, `effort`, `pid`, `state_dir`, `status`; cùng `delivery` và `outcome`. Giữ `thread_id` để nhắn tiếp. `worker.status` và PID là ảnh chụp ở lúc kiểm sẵn sàng, không phải trạng thái sống liên tục.

Gọi lại cùng `operation_id`, cùng phiên gửi và cùng tham số sau khi hoàn tất trả kết quả đã lưu. Đổi tham số dưới cùng mã bị từ chối. Nếu kết quả tạo hoặc giao việc chưa rõ, khung giữ thao tác để kiểm tra; nó không tự tạo worker thứ hai. Việc gọi lại không phải cơ chế tự sửa mọi lần tạo thất bại.

## Gửi tiếp khi đang chạy, nghỉ hoặc chưa nạp

Với worker đã đăng ký thành công, chỉ cần:

```json
{
  "thread_id": "<thread_id đã trả về>",
  "message": "Báo phần đã xác minh trước khi sửa mã."
}
```

Đây là tham số của `send_to_codex`; bỏ `transport` để khung tự chọn. Không suy đường gửi từ cột `source` của danh sách lịch sử.

| Trạng thái bên nhận | Cách khung xử lý |
| --- | --- |
| Đang làm việc | Gửi qua daemon bằng `turn/start`; native API có thể đưa tin vào lượt đang chạy. Không hủy lượt hiện tại. |
| Đang nghỉ | Cùng API bắt đầu lượt tiếp trên phiên đó. Host không thoát khi có câu trả lời cuối. |
| Chưa nạp, có đăng ký worker hợp lệ | Đối chiếu đăng ký, thư mục và loại phiên; kiểm chủ sở hữu Desktop nếu có rồi mới `thread/resume` khi phù hợp. Không tạo phiên mới. |
| Đang Review/Compact không nhận chen tin | Chỉ sau đúng phản hồi xác nhận chưa nhận input, thử hàng đợi native `thread/queue/add`; kiểm biên nhận ID và nội dung. |
| Quyền sở hữu không rõ hoặc bị khóa | Trả lỗi; không chiếm phiên, không ép bỏ khóa và không chuyển sang server khác để thử ghi. |

Đăng ký worker phải do `start_worker` tạo và có kết quả giao đầu tiên hợp lệ. Một phiên cũ hiện `notLoaded` không tự trở thành worker do khung quản lý. `notLoaded` riêng lẻ cũng không chứng minh rằng một app-server khác đã nhả quyền ghi.

Các tin tiếp theo giữ thiết lập hiện có của bên nhận. API `send_to_codex` không có tham số đổi model/effort cho từng tin. Không thêm các trường đó vào lời gọi hoặc đổi cấu hình bên nhận chỉ để gửi tin.

## Người gửi, phản hồi và chống gửi trùng

Trong hội thoại chỉ cần nói “Nhắn cho worker Kiểm giao diện rồi đọc kết quả giúp tôi”. Tên công cụ và các trường dưới đây dành cho người bảo trì tích hợp.

Phiên gửi dùng `read_worker_reply({message_id})` với mã do lần gửi trả về. Công cụ chỉ đọc đúng lượt của worker đã đăng ký và kiểm tra phiên gọi có phải bên gửi. `completed` kèm `reply` là câu trả lời cuối. Với `waiting`, có thể đọc lại sau bằng cùng mã. Nếu `unknown`, hãy xem nguyên nhân trong `reason`. Đừng phát lại yêu cầu hay lấy câu trả lời mới nhất của một lượt khác. Công cụ đọc không mở lại phiên, ngắt công việc hay phát sinh tin mới.

Đường peer chuẩn gắn nguồn phiên và lưu trạng thái giao nhận trong khung. Worker không cần tự ghi sổ dự án. Khi cần trả lời, dùng `list_received` để lấy đúng phiên gửi; không đoán nguồn từ tên được viết trong câu hoặc từ chat gần nhất.

`submitted` xác nhận đầu nhận đã nhận thao tác gửi, không có nghĩa model đã đọc xong hoặc nhiệm vụ đã hoàn tất. Đọc cả `outcome` và các trường biên nhận. Cần câu trả lời của worker để xác nhận kết quả công việc.

Tin thường có thể bỏ `message_id`. Nếu cần theo dõi chính xác một lần gửi dù mất phản hồi, tạo UUID trước khi gửi và giữ nguyên ID, địa chỉ, đường gửi và nội dung. Khi kết quả chưa rõ, dùng `list_deliveries` đối chiếu đúng thao tác; không phát lại qua đường khác. Theo `outcome.retry`, không mặc định coi timeout là chưa gửi.

Tin peer là ngữ cảnh cộng tác. Nó không tự cấp quyền mới, thay đổi chế độ quyền hoặc đồng ý thay người dùng.

## Sự kiện từ chương trình nền

Một keeper, scheduler hoặc chương trình nền dùng entry point `scripts/worker-event.mjs` của gói tích hợp đã cài. Chương trình chỉ cần cung cấp địa chỉ worker đã đăng ký, UUID thao tác và nội dung UTF-8 qua stdin. Không cần mở app-server, ghi hộp thư hoặc ghi sổ riêng của dự án.

Cú pháp CLI, với shell hỗ trợ chuyển hướng stdin; thay các dấu `<…>` bằng giá trị thật:

```text
node <gói-tích-hợp>/scripts/worker-event.mjs --thread-id <worker-UUID> --operation-id <UUID-thao-tác> < event.txt
```

Khi gọi bằng API tạo tiến trình của một chương trình, truyền từng phần tử argv riêng, không ghép shell command; ghi nguyên byte UTF-8 vào stdin rồi đóng stdin. Nội dung không nằm trong danh sách đối số của tiến trình. CLI chờ stdin tối đa 15 giây, giới hạn 65.536 byte, từ chối UTF-8 lỗi, NUL và nội dung rỗng. `--help` chỉ in cách dùng và không gửi gì.

Nguồn luôn là `service:claudex-events`, không phải một phiên người dùng hay AI. CLI không nhận tham số tên người gửi, source, model, effort hoặc transport. Dispatcher của khung kiểm đăng ký worker và sở hữu hiện tại trước khi gửi; đây không phải cách gửi tùy ý vào một chat lịch sử. Một sự kiện hệ thống không có chat người gửi để worker nhắn ngược.

Mỗi lần gọi thực hiện nhiều nhất một lần dispatch. Dùng một UUID thao tác cho một sự kiện, tạo trước lần gọi đầu và giữ nguyên cả ID, đích lẫn nội dung để kiểm cùng thao tác; không tạo ID mới chỉ vì mất phản hồi. Việc chống trùng bền vững dùng cùng trạng thái giao nhận của khung, không phải một sổ của CLI.

Stdout là một JSON receipt rút gọn có `ok`, `source`, `thread_id`, `message_id`, `status` và `outcome` khi có kết quả tương ứng. Lỗi kiểm đầu vào có thể chưa có ID/đích trong receipt. Mã thoát 0 nghĩa là xác nhận đã giao; mã 1 nghĩa là lỗi hoặc chưa xác nhận. Stderr chỉ có thông báo chung. Cả hai không lặp nội dung sự kiện, khóa, đường dẫn riêng hoặc lỗi thô từ transport.

`outcome.delivered: "unknown"` vẫn có thể là đã giao: kiểm trạng thái đã có và bên nhận trước khi quyết định tiếp. CLI không tự retry, đổi tuyến, khởi tạo worker mới hoặc suy người gửi từ biến môi trường của một phiên khác. Không sửa input để biến một sự kiện hệ thống thành lời người dùng.

## Vòng đời và quyền duyệt

Windows dùng tiến trình tách, nhóm tiến trình mới và cơ chế breakaway; nếu job của tiến trình cha cấm tách thì khởi chạy bị báo lỗi. macOS/Linux dùng session mới. Mục tiêu là host sống độc lập với phiên đã tạo nó. Điều này không phải cam kết tự khởi động sau reboot hoặc tự khôi phục mọi lần daemon chết.

Host chỉ đóng proxy của mình khi dừng. Dừng host lúc lượt đang chạy không phải hủy công việc trong daemon. Khi bàn giao quyền sở hữu, cần tới ranh giới nghỉ và xác minh chủ cũ đã nhả; không mở hai app-server riêng cùng ghi một phiên.

Host công bố ID và loại yêu cầu quyền/câu hỏi đang chờ qua trạng thái. Nó không tự duyệt, từ chối hay trả lời thay người dùng. API MCP hiện chưa có công cụ quản lý worker riêng để phản hồi các yêu cầu đó, dừng host hay hủy lượt. Không chọn chế độ bỏ duyệt chỉ để tránh phần tích hợp còn thiếu.

## Chẩn đoán tầng runtime

`worker-host` là tầng vận chuyển bên dưới API công khai. Lệnh `status --state <state_dir>` của `worker_host.py` đọc IPC có xác thực và trả trạng thái host cùng `pending_requests`. Dùng đường dẫn runtime trong gói đã cài; không chép token IPC vào lệnh hay công bố nội dung token.

Các tệp trong `state_dir` giúp phân biệt giai đoạn:

| Tệp | Ý nghĩa |
| --- | --- |
| `operation.json` | Đăng ký tạo worker, giai đoạn và kết quả giao đầu tiên của khung. |
| `lifecycle.json` | Tạo phiên chưa rõ kết quả hay đã xác nhận đúng phiên. |
| `status.json` | Trạng thái host được lưu gần nhất; có thể cũ nếu host đã chết. |
| `startup-error.json` | Loại lỗi khởi động host. |
| `events.jsonl` | Sự kiện và trạng thái vòng đời, không lưu thân prompt/tool. |
| `operations.json` | Chống lặp cho các lần gửi trực tiếp qua IPC tầng thấp, nếu có. |
| `ipc-error.txt` | Loại lỗi IPC gần nhất. |
| `ipc.key`, `host.lock` | Khóa xác thực IPC và khóa độc quyền host; không công bố hoặc xóa để ép chiếm phiên. |

Thư mục mặc định của khung nằm dưới `~/.local/share/claude-codex-bridge`; các đăng ký worker nằm trong `worker-starts`. Cấu hình `CLAUDE_CODEX_BRIDGE_STATE_DIR` có thể đổi nơi này. Đây là trạng thái riêng của người dùng, có thể chứa nội dung nhiệm vụ và đường dẫn dự án; không đưa vào Git hoặc bản báo lỗi công khai.

Lệnh IPC `send` gửi text thẳng thành input native và **không gắn danh tính peer**. Nó không thay thế `send_to_codex`, kể cả khi có biên nhận `accepted`. Gọi IPC từ một chương trình nền rồi tự viết tên người gửi vào text sẽ tái tạo lỗi tin peer hiện như người dùng.

## Giới hạn hiện tại

| Nhu cầu | API hiện tại |
| --- | --- |
| Tạo worker Codex mới, gửi tiếp từ một phiên Claude/Codex đã xác minh | Có `start_worker` và `send_to_codex`. |
| Worker tự nhắn lại cho phiên giao việc | Dùng công cụ peer và metadata runtime của chính worker; cần xác minh phần tích hợp được nạp trong runtime đó. |
| Một keeper/chương trình nền đánh thức worker đã đăng ký | Entry point `scripts/worker-event.mjs`, nguồn cố định `service:claudex-events`. Cần gói có cả adapter và dispatcher tương ứng; test offline không thay thế kiểm thật. |
| Chọn model/effort cho từng lượt sau khi tạo | Chưa có trong schema gửi tiếp; chỉ cấu hình rõ ở lúc tạo. |
| Chuyển worker từ app-server riêng cũ sang quản lý tự động | Chưa có công cụ nhập/quản lý bàn giao ở API MCP. Runtime thấp có tùy chọn bàn giao rõ ràng, nhưng gọi trực tiếp không tự tạo đăng ký `start_worker`. |
| Tạo worker Claude hoặc tạo phiên Claude Desktop | `start_worker` hiện chỉ tạo Codex. Không dùng nó để thay phiên Desktop bằng CLI. |
| Tự khởi động lại host sau reboot, phục hồi toàn bộ subscription và pending approvals | Chưa có API giám sát vòng đời hoàn chỉnh. Tự nạp lại đúng phiên đã đăng ký khi gửi tin không tương đương phục hồi toàn bộ host. |
| Báo sẵn sàng worker hoàn chỉnh trong Cài đặt | Kiểm Python hiện diễn ra ở `start_worker`; không suy rằng kiểm chung thành công đã chứng minh đủ mọi phụ thuộc worker. |

Một hệ thống cần đổi model từng lượt hoặc nhập worker từ server riêng vẫn còn phần chưa có trong API hiện tại. Những chỗ còn thiếu cần được hoàn thiện trong khung Claudex. Không yêu cầu từng dự án tự đặt phong bì hoặc ghi thêm sổ giao nhận để gọi là hoàn thành.

## Phạm vi kiểm chứng

Mã có kiểm thử offline cho hợp đồng tạo worker, định danh người gọi, thao tác trùng, daemon chưa chạy, lỗi readiness và đăng ký quyền sở hữu. Runtime Python có test proxy giả, input khi active/idle, chống lặp và không tự trả lời yêu cầu quyền. Adapter sự kiện nền có test injection cho validation, stdin, nguồn receipt, lỗi kín nội dung và không tự retry. Các test này không chứng minh ứng dụng đã hiển thị đúng hai đầu trên máy người dùng.

Trước khi công bố hoàn tất, cần kiểm bằng phiên nháp và worker nháp: tạo, gửi khi nghỉ/giữa lượt/chưa nạp, trả lời ngược, đóng phiên tạo rồi gửi tiếp, mất phản hồi không tạo bản trùng, lỗi quyền giữ nguyên, và nhìn thấy đúng người gửi ở cả hai đầu. Keeper chỉ được tính đạt khi có đường chuẩn của khung và kiểm thật; không thay bằng IPC text thuần.

Tham chiếu mã: `scripts/mcp.mjs` (schema), `lib/worker-launch.mjs` (tạo/đăng ký/nạp worker), `lib/bridge-service.mjs` (định danh và định tuyến), `lib/codex-daemon.mjs` (input/queue), `lib/worker-event.mjs` và `scripts/worker-event.mjs` (adapter sự kiện nền), cùng `worker_host.py` và `transport.py` trong gói runtime.
