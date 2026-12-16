# Cockdex

**[Tải bản thử nghiệm 0.2.2](https://github.com/riseongamestudio/Cockdex/releases/tag/v0.2.2)** · [Mã nguồn Rust và hướng dẫn](rust-preview/README.md) · [Kết quả kiểm thử](rust-preview/QA-20261216.md)

Bản thử nghiệm có gói Windows x64, macOS Apple Silicon và Android. APK phát hành cài đè Cockdex trên Android và cần ghép nối lại. Nếu muốn tiếp tục dùng bản ổn định, hãy chọn bản phát hành không có nhãn Pre-release.

Ứng dụng Windows theo dõi hội thoại Codex, quota và tác vụ, kèm ứng dụng Android để dùng từ điện thoại. Giao diện tối, đọc chat, gửi tin, trả lời câu hỏi và duyệt yêu cầu của các chat do Cockdex quản lý.

## Tải về và dùng

Tải bộ cài trong [Releases](https://github.com/riseongamestudio/Cockdex/releases). Windows và Android có thể phát hành riêng; chọn bản mới nhất có tệp cho nền tảng đang dùng:

- **Windows:** `Cockdex-windows-x64.zip`. Giải nén cả thư mục, chạy `Cockdex.exe` và giữ `_internal` bên cạnh. Các bản cũ dùng tên `CodexCockpit`.
- **Android:** `Cockdex-android.apk` có ID `com.riseon.cockdex`. Khi chuyển từ bản mang ID cũ, ghép lại với PC một lần.

Windows 10/11 x64, .NET Framework 4.8 và [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/) là yêu cầu hệ thống; ứng dụng kiểm tra WebView2 khi mở. Android 8.0 trở lên dùng System WebView.

Để tạo và điều khiển chat, PC cần [Codex](https://github.com/openai/codex) đã đăng nhập. Dữ liệu Codex có sẵn trên PC được đọc tại chỗ. Bản tải về không chứa tài khoản, token, lịch sử hoặc cấu hình pool của người phát triển.

## Điện thoại: LAN và Tailscale

1. Mở Cockdex trên PC và điện thoại trong cùng Wi-Fi. Chọn tên PC, bấm kết nối.
2. Điện thoại gửi yêu cầu ghép nối. Cockdex tự mở yêu cầu nếu cửa sổ PC đang hiển thị. Nút **Duyệt ghép nối** hiển thị số yêu cầu chờ. Chọn **Cho phép điện thoại này** một lần trên PC.
3. Ứng dụng lưu danh tính PC và chứng minh kết nối, tự thử địa chỉ LAN/Tailscale đã xác thực khi đổi mạng.

Dùng từ xa: cài và đăng nhập Tailscale trên PC và điện thoại, rồi chạy `Enable-Phone.cmd` trên PC. Khi kết nối từ xa lần đầu có thể nhập URL được helper hiển thị. Tailscale không chuyển tiếp mDNS nên việc tìm PC tự động hoạt động trong LAN. Sau khi ghép qua LAN, app nhớ địa chỉ Tailscale được PC cung cấp. Không cần ghép lại khi chuyển đường kết nối; phiên xác thực thiết bị có thời hạn 365 ngày và có thể hủy ghép trong app.

Backend mặc định nghe loopback và các interface mạng riêng, với xác thực thiết bị cho dữ liệu từ xa. Helper tạo Tailscale Serve riêng tư. PC và Cockdex cần tiếp tục chạy. Android nhận thông báo nền qua Firebase Cloud Messaging khi máy chủ đã có [cấu hình gửi FCM](android/README.md#build). Điện thoại kết nối qua LAN hoặc Tailscale khi bạn mở yêu cầu.

## Desktop và pet

Đóng cửa sổ sẽ ẩn xuống system tray, giữ tác vụ chạy. Menu tray có **Mở Cockdex**, **Hiện pet**, **Thoát**. **Khởi động cùng Windows** mặc định bật khi chưa có lựa chọn đã lưu; app khởi động dưới tray. Cài đặt cho phép tắt hoặc chọn mở cửa sổ khi đăng nhập.

Pet nổi trên desktop: kéo để di chuyển, chọn nhân vật/kích thước, ẩn/hiện và giảm chuyển động. Thanh icon có chat nhanh và khay hoạt động; chọn một chat để mở đúng hội thoại. Trạng thái ưu tiên cần trả lời, lỗi, hoàn tất chưa đọc, đang chạy. Chuông chỉ đếm thông báo chưa đọc; các phiên đang chạy vẫn nằm trong khay hoạt động. Bong bóng báo sự kiện mới có thể bấm để mở đúng phiên. Lựa chọn nhân vật dùng lưới ảnh; menu bấm phải dùng giao diện tối gọn. Chat nhanh dùng một thư mục riêng ngoài dự án.

Bộ **Người Tuất Vươn Lên** gồm 36 sticker được cung cấp từ [ChoDiLen](https://t.me/addstickers/ChoDiLen). Ảnh gốc tĩnh được tạo chuyển động bằng vị trí, tỉ lệ và góc xoay, gồm lấy đà, nhảy, tiếp đất và xoay giả 3D với lật ảnh ở 75 độ, không đổi nhân vật theo từng trạng thái. Xem nguồn và hash trong `app/pets/ChoDiLen/`. Phần hình ảnh không thuộc giấy phép mã nguồn của ứng dụng.

Pet dùng cửa sổ Win32 riêng, không thêm WebView. Cache frame giới hạn 8 MiB, tối đa 24 fps; ẩn thì ngừng timer. Ứng dụng hỗ trợ cả atlas pet Codex `pet.json`.

Mục **Tất cả phiên** hiển thị lưới thẻ hội thoại; tải thêm thẻ sớm khi cuộn, cùng bộ lọc và chọn mật độ. Bấm một thẻ để mở hội thoại bình thường.

## Hội thoại và tài khoản

Ứng dụng mở ở **Tất cả phiên**. Thẻ giữ preview hai tin gần nhất; chat đã xem có cache, tải phần mới nhất trước và nạp lịch sử cũ khi cuộn. Agent con giữ đúng ID và tên, log không có hội thoại được tách riêng; phiên probe chỉ bị loại khỏi danh sách làm việc khi đã xác minh nguồn tạo.

**Chat mới** mở ngay ô nhập. Tên lấy từ tin đầu tiên; thư mục là tùy chọn, có hộp chọn thư mục Windows. Trên máy tính, Enter gửi và Shift+Enter xuống dòng; trên điện thoại, Enter xuống dòng và nút Gửi gửi tin. Bộ gõ đang ghép chữ không gửi nhầm. Trạng thái gửi, chờ phản hồi và thực hiện công cụ hiển thị ngay trong hội thoại.

Tài khoản có Bảng, Danh sách, Thẻ, mật độ và sắp xếp riêng. Bộ lọc tài khoản/workspace/gói kết hợp được; trang tài khoản còn lọc đăng nhập và hạn mức. Bộ lọc hội thoại và tài khoản được lưu độc lập.

Pet nghỉ nhẹ khi rảnh, phản ứng một lượt khi có sự kiện. Bong bóng thoại nằm trên đầu, có đuôi trỏ và đi theo pet khi kéo; thanh công cụ vẫn hiện độc lập phía dưới; tự đổi vị trí khi sát mép màn hình. Menu chỉ có Ẩn pet; chọn Hiện pet từ tray để mở lại.

## Cập nhật và phạm vi điều khiển

Cài đặt kiểm tra đúng phiên bản của từng nền tảng và ưu tiên bản phát hành trên GitHub Releases. APK đã ký đi kèm PC đã ghép là nguồn dự phòng khi GitHub chưa cung cấp bản Android phù hợp. Nguồn tải và phiên bản được hiển thị trước khi mở trình duyệt. Cập nhật thủ công: thoát Cockdex rồi thay bộ Windows; Android tải và mở APK mới bằng cùng khóa ký, giữ dữ liệu. Hệ điều hành vẫn yêu cầu xác nhận cài đặt.

Relay tự theo engine của Codex Desktop khi Codex cập nhật. Bản engine mới được kiểm tra giao thức và sandbox tự động, không gọi model; phiên bản tương thích được ghi nhận và tiếp tục dùng cấu hình đã duyệt. Không cần sửa đường dẫn hay hash sau mỗi lần cập nhật Codex. Nếu kiểm tra thực sự thất bại, Cockdex báo lý do và không thay tin người dùng bằng tin từ chat trung chuyển.

Mở một chat để Cockdex tự kiểm tra và kết nối nền; ô nhập hiện ngay khi chat hỗ trợ gửi. Không có bước bấm kết nối thủ công:

- **Codex Desktop:** Relay chuyển tin người dùng trực tiếp và trả lời đúng yêu cầu gốc khi kết nối hoạt động. Nếu Relay đã cài nhưng mất kết nối, Cockdex báo lý do; không chuyển tin người dùng qua một chat trung gian mang danh tính khác. Xem trạng thái kiểm chứng thực tế trong `docs/validation-018.md` và `docs/active-work-2026-12-12.md`.
- **CLI đang chạy dùng chung daemon:** mở chat là Cockdex kết nối nền vào đúng phiên để nhận câu hỏi và yêu cầu duyệt. Không tự bật daemon hoặc bắt đầu lượt làm việc mới.
- **CLI đã dừng:** nếu phiên không còn được ứng dụng khác giữ, Cockdex mở lại đúng ngữ cảnh để bạn tiếp tục. Mở chat không tự gửi tin hoặc chạy model.
- **CLI độc lập:** gửi tin nhắn thường vào hàng đợi; biên nhận chỉ xác nhận đã xếp hàng, không xác nhận phiên đã xử lý. Chưa có trả lời/Accept native trên đường hàng đợi.
- **Chat tạo trong Cockdex:** gửi, trả lời câu hỏi và duyệt yêu cầu theo kết nối controller sở hữu.

Mỗi thao tác có UUID và biên nhận lưu đĩa; mất kết nối khi gửi không gây tự gửi lại. Yêu cầu duyệt phải còn chờ và thuộc đúng chat/kết nối. Xem [giới hạn Desktop](docs/external-desktop-integration.md).

Khi chưa cấu hình relay, chat Desktop hỗ trợ gửi tin; câu hỏi và yêu cầu duyệt xử lý tại Codex Desktop. Khi có relay, Cockdex nhận đúng yêu cầu gốc và chỉ gửi đáp án hoặc quyết định bạn đã chọn.

Relay nhận yêu cầu trực tiếp từ Desktop đang ở giai đoạn thử nghiệm và mặc định tắt. Windows ZIP kèm helper trong `desktop-relay/` và [hướng dẫn kiểm tra, kích hoạt](docs/desktop-relay-stage.md). Bản phát hành không tự sửa cấu hình hay khởi động lại Codex Desktop. Khi relay đã được cấu hình và Desktop mở lại, Cockdex hiển thị câu hỏi/yêu cầu thật để bạn trả lời; mở từng chat không cần thao tác kết nối.

## Build và kiểm tra

Tin nhận qua bridge có tác giả đã xác minh (Claude/Codex) hiển thị riêng với chat
chuyển tin. Khi không có biên nhận phù hợp, app giữ nhãn “Qua chat …”. Bản Windows
kèm plugin gửi metadata này trong `integrations/bridge-claude-codex`; xem
[bản sửa 0.1.24](docs/release-0.1.24.md) để biết cách cài và giới hạn của nhãn native.

Windows: Python 3.11 x64, chạy `./scripts/build-windows.ps1`. Script kiểm dependency đã pin trong `.build-env` và chỉ cài lại khi thiếu/khác phiên bản, đóng gói Python, kiểm tra backend rỗng, WebView2 native và mDNS, rồi xuất ZIP cùng SHA-256.

Windows ZIP kèm CLI độc lập `CockdexWorker.exe` để worker báo kết quả về một Main
đã được supervisor đăng ký. Không cần `.build-env` trên máy sử dụng:
`CockdexWorker.exe --help`; gateway chỉ mở khi chạy rõ `CockdexWorker.exe serve`.
CLI không tự khởi động cùng Windows hay mở/restart Codex. Các lệnh
`capture/register/prepare/send/receipt/reconcile` và quyền supervisor nằm trong
[hướng dẫn worker](docs/worker-gateway-cli.md); hash artifact/source được ghi trong
`worker-package-manifest.json`. Active delivery, idle wake và gateway restart giữ
cùng WAL đã được đo riêng; xem [runbook worker](docs/worker-runbook.md) để biết
phạm vi phiên bản, mốc thời gian và cách giữ biên nhận.

Source: `.build-env/Scripts/python.exe app/main.py`; backend: thêm `--backend --port 8765`. Tests Python nằm trong `tests/`; UI: `npm ci`, `npm test`. Android: xem [android/README.md](android/README.md), khóa ký giữ ngoài repository.

Third-party notices nằm trong thư mục `_internal/licenses` của bản Windows. WebView2 và Codex là sản phẩm riêng. Đây là dự án độc lập của RiseOn, không phải ứng dụng chính thức của OpenAI.


## Giấy phép

Mã nguồn gốc của Cockdex, bao gồm bản Rust, được phát hành theo [MIT](LICENSE). Giấy phép này không bao gồm tài sản đồ họa, nhãn hiệu, dịch vụ bên ngoài hay mã do bên thứ ba cung cấp. Xem [thông báo bên thứ ba](licenses/README.md) và [nguồn hình ảnh](app/pets/ChoDiLen/ATTRIBUTION.md). Không đưa dữ liệu chat, khóa ghép nối, thông tin tài khoản hay khóa ký vào issue hoặc pull request.
