# Claudex native · Windows, macOS và Android

[Windows, macOS và Android 0.2.26](https://github.com/riseongamestudio/Cockdex/releases/tag/v0.2.26)

Bản production hiện dùng renderer Slint native trong `native-ui/` trên Windows,
macOS và Android. `claudex-preview` và các phần Dioxus/WebView bên dưới chỉ là
đường legacy được giữ để đối chiếu, không còn là entrypoint đóng gói. Build
Windows dùng `package-windows.py`, entrypoint này ủy quyền cho
`package-native-windows.py`. APK production dùng `android.app.NativeActivity`.
Lõi Rust, PeerLink, lịch sử và dữ liệu cũ được giữ nguyên, không migrate hay
xóa dữ liệu khi chuyển renderer.

## Cửa sổ và thanh bên

Bấm Stats Monitor trên thanh công cụ để bật hoặc tắt cửa sổ theo dõi độc lập. Nút × của cửa sổ này chỉ đóng monitor. Trong monitor, bấm nút điều chỉnh để đổi độ đục nền (mặc định 20%) và mức hòa trộn hiệu ứng làm mờ của hệ thống (mặc định 100%). Hiệu ứng phụ thuộc vào hỗ trợ của hệ điều hành và cấu hình hiển thị.

Kéo cạnh trong của thanh bên để đổi chiều rộng hoặc nhấp đúp để đặt lại. Trong Cài đặt, bật **Thanh bên ở bên phải** để đổi vị trí. Khi thanh bên đã thu gọn, đưa chuột lên thanh để xem tạm.

### Quy ước chuyển động

Mọi thao tác mở, đóng, thu gọn, chuyển bảng hoặc đổi trạng thái đều có chuyển động cả hai chiều. Dùng chung `.disclosure` cho phần nội dung đẩy bố cục, giữ phần tử tới hết hiệu ứng đóng, khóa tương tác khi ẩn và cho phép đảo chiều ngay. Giữ vị trí dòng bấm. Tôn trọng cài đặt giảm chuyển động của hệ điều hành. Khi sửa một điều khiển, kiểm tra cả các điều khiển tương tự trên desktop và điện thoại.

## Theo dõi hoạt động

Trên Android, chạm vào dải hạn mức phía trên danh sách chat để mở Tài khoản, Phiên và Thống kê. Dùng Claudex 0.2.14 trở lên trên cả máy tính và điện thoại để xem đủ ba trang. Bấm Xem yêu cầu rồi cuộn để đọc tiếp lịch sử. Bộ lọc kết hợp tài khoản, workspace, gói, xác thực và hạn mức. Có thể mở các cuộc trò chuyện Desktop khả dụng từ tên phiên trong danh sách yêu cầu.

Mức tiêu hao là tổng điểm phần trăm hạn mức 5 giờ đã dùng trong 60 phút qua. Dấu ≥ cho biết các mẫu chỉ bao phủ một phần khoảng thời gian. Khi chưa đủ mẫu, chỉ số hiển thị dấu gạch ngang. Thống kê theo ngày và model dùng cùng khoảng thời gian và cùng dữ liệu. Nhật ký bên dưới luôn hiển thị tối đa 200 yêu cầu gần nhất.

## Dùng thử

Mở Claudex.exe từ ZIP đã giải nén hoặc Claudex.app trên macOS. Lần đầu mở gói, bạn có thể dùng thiết lập mặc định gồm khởi động vào khay, thông báo và tự thử lại các lỗi mới. Chọn Để sau để giữ các mục đó tắt. Bản này gửi tin thật khi bấm gửi. Chạy với --demo để chỉ xem dữ liệu mẫu. Ô bên trái lọc tên, ô bên phải tìm tin nhắn trong phiên đang chọn. Bỏ trống ô tìm kiếm để quay lại soạn tin.

- Tìm không dấu, không phân biệt hoa thường, hiện tiến độ và kết quả từng phần. Từ khóa được tô sáng trong đoạn trích, kể cả khi nằm trong nội dung lệnh hoặc giữa các phần định dạng Markdown. Chọn “Xem trong hội thoại” để đọc cả tin trước và sau kết quả. Trang mới nhất cập nhật mỗi 6 giây.
- Tin nhắn, ảnh và tệp có thể gửi khi chat nghỉ hoặc đang chạy. Nút gửi chuyển thành dừng khi đang chạy và ô nhập trống. Chọn Goal để xem, tạm dừng hoặc tiếp tục goal hiện có. Gõ / để xem gợi ý lệnh trong ô soạn tin. Chọn model và effort theo danh sách do relay cung cấp.
- Nút ảnh nhúng ảnh, nút tệp gửi đường dẫn cục bộ đến tệp gốc. Ctrl+V hỗ trợ tệp Explorer và bitmap Windows. Gỡ từng tệp hoặc bấm ảnh để phóng to. Không giới hạn số lượng theo bộ đếm. Relay giới hạn 2 MiB cho từng ảnh và 8 MiB cho cả yêu cầu. Ảnh lớn được thu nhỏ, ảnh chọn từ đĩa vượt tổng dung lượng có thể chuyển sang đường dẫn gốc. Đừng di chuyển tệp trước khi Codex đọc.
- Chat hiển thị Markdown, bảng và diff. Các thao tác liên tiếp có thể thu gọn. Kết quả công cụ được tìm khi mở theo mã gọi trong 64 MiB sau thao tác. Ảnh từ lịch sử chỉ lấy dữ liệu nhúng hợp lệ. Không tải ảnh từ địa chỉ bên ngoài.
- Trên máy tính, bạn vẫn có thể soạn nháp khi relay mất kết nối. Bản nháp nằm trong RAM theo từng phiên. Trên Android, bản nháp văn bản và biên nhận đang chờ được lưu riêng theo mã ghép nối và phiên. Khi đổi địa chỉ cùng mã, dữ liệu này được giữ lại. Quên máy tính sẽ xóa dữ liệu đang lưu của máy đó. Trên điện thoại, còn ảnh và tệp nháp được giữ theo từng phiên khi chuyển chat trong cùng lần chạy. Nếu Android đóng ứng dụng, cần chọn lại tệp chưa gửi. Biên nhận trong %USERPROFILE%\.claudex\rust-preview\operations.sqlite chỉ lưu mã thao tác, đích, loại, thời điểm và trạng thái. Sau khi mất phản hồi, kiểm tra trong Codex rồi mới xác nhận đã kiểm tra. Không tự phát lại.

Từ 0.2.2, nếu phiên bản đã cài được đánh dấu thử nghiệm trên GitHub, ứng dụng nhận cả bản thử nghiệm mới và bản ổn định mới. Bản ổn định chỉ nhận bản ổn định. Với 0.2.0 và 0.2.1, hãy tải thủ công bản thử nghiệm mới từ GitHub Releases. Lệnh `--check-updates` chỉ kiểm tra và in kết quả.

Ứng dụng tìm bản cập nhật sau khi mở 15 giây và mỗi 6 giờ, chỉ tải ZIP khi bạn chọn. Khi GitHub báo hết hạn mức và cung cấp giờ đặt lại, ứng dụng hẹn kiểm tra lại sau mốc đó 5 giây. Trên Android, nếu ứng dụng đang chạy nền thì việc kiểm tra sẽ tiếp tục khi bạn mở lại. Trong Cài đặt, trạng thái kết nối với Codex Desktop tự cập nhật sau mỗi 10 giây. Có thể kiểm tra từ dòng lệnh bằng `Claudex.exe --relay-status`. Khi kết nối hỏng trước lúc gửi, bộ phục hồi kiểm tra lại đúng lượt lỗi trước khi thử tiếp. Sau khi bắt đầu gửi, nếu phản hồi bị cắt hoặc mất, ứng dụng giữ biên nhận chưa rõ kết quả và không tự gửi trùng.

Khi relay chưa có số liệu ngữ cảnh, Claudex đọc bản ghi gần nhất trong 2 MiB cuối của lịch sử. Bấm vòng tròn ngữ cảnh để xem số token và nguồn. Số liệu lưu có thể cũ hơn trạng thái hiện tại. Khi có bản ghi nén mới mà chưa có số liệu tiếp theo, ứng dụng hiển thị dấu gạch ngang.

## Chuyển bộ tự thử lại trên Windows

Nếu bản cũ còn bật thử lại, Rust sẽ chờ để tránh gửi trùng. Khi relay Rust đã kết nối, bật **Thử lại khi chat gặp lỗi** rồi chọn **Chuyển tự thử lại sang Claudex Rust** trong Cài đặt. Thao tác này chỉ tắt tùy chọn thử lại của bản cũ và nhận các lỗi mới từ thời điểm chuyển. Nếu còn yêu cầu đang gửi hoặc đang chờ trong hạn, ứng dụng giữ nguyên lựa chọn cũ.

Mở lại ứng dụng từ lối tắt khi đang ở khay sẽ hiện cửa sổ hiện có. Khởi động nền lần hai không yêu cầu hiện cửa sổ. Cơ chế này áp dụng từ 0.2.9, nên cần thoát phiên bản Rust cũ hơn trước khi sử dụng.

## Ghép nối và dữ liệu

Mở mục ghép nối trên máy tính, chọn giao diện mạng riêng và bật kết nối. Chọn Hiện mã ghép đôi. Trên Android, bấm Quét QR rồi Kết nối, hoặc nhập địa chỉ và mã bằng tay. Khi có cả hai đường kết nối, chọn Tự tìm PC hoặc Mạng riêng trên máy tính để đổi đồng thời mã QR và địa chỉ. Mã tự ẩn sau 2 phút, vẫn có hiệu lực tới khi thu hồi. Chỉ chia sẻ mã với thiết bị tin cậy. Điện thoại được ghép có quyền xem lịch sử và gửi thao tác tới Codex. Khi mất thiết bị, thu hồi mã trên máy tính rồi ghép lại. Không ghi mã vào log hoặc ảnh chụp lỗi.

LAN sử dụng Noise với khóa ghép riêng. Chế độ Internet tùy chọn sử dụng [PeerLink](https://github.com/riseongamestudio/PeerLink) qua Iroh và định danh riêng cho Claudex. Bật chế độ này trên máy tính và dùng địa chỉ `auto` trên điện thoại. Dịch vụ tìm đường và chuyển tiếp công cộng có thể thấy địa chỉ mạng và định danh kết nối. Tốc độ thực tế thay đổi theo đường truyền. Không cần VPN hệ thống.

Trên Android, có thể dán ảnh vào ô soạn bằng bàn phím hỗ trợ gửi nội dung ảnh. PNG, JPEG, WebP và GIF tối đa 32 MiB mỗi ảnh qua bàn phím. Với ảnh lớn hơn hãy chọn từ thư viện. Bấm ảnh để xem, bấm × để gỡ. Ảnh chỉ được gửi khi bấm nút gửi.

Khi chuyển tệp từ Android, nếu mất phản hồi giữa chừng, điện thoại hỏi lại số byte máy tính đã lưu và tiếp tục từ đó. Nếu vẫn mất mạng, giữ nguyên tệp trong ô soạn và bấm gửi khi mạng trở lại. Cách này cần cả hai thiết bị hỗ trợ `upload_status` và ứng dụng vẫn giữ bản nháp. Nếu tin nhắn đã rời điện thoại mà chưa có xác nhận, hãy kiểm tra biên nhận trước. Claudex không tự gửi lại tin nhắn đó.

### Relay macOS

Trong Cài đặt, chọn **Mở Codex kèm relay** khi Codex đã thoát. Claudex kiểm tra chữ ký ứng dụng và chương trình Codex đi kèm trong thư mục Applications, sau đó đề nghị macOS mở ứng dụng ở nền. Đường dẫn relay chỉ áp dụng cho lần mở này. Khởi động Codex trực tiếp từ Finder sẽ dùng cấu hình thông thường. Nút này không thoát Codex, không đặt biến môi trường toàn máy và không lưu thông tin tài khoản.

Chỉ khi Codex Desktop trực tiếp khởi chạy relay cho app-server qua stdio thì relay mới có thể đăng ký kết nối. Claudex đợi phản hồi xác nhận, tối đa khoảng 25 giây. Cơ chế khởi chạy này chưa được kiểm tra với một phiên Desktop tương tác trên Mac khi phát hành ZIP 0.2.1.

## Build và kiểm thử

Dùng Rust stable 1.91 trở lên với Cargo. PeerLink được cố định theo commit trong Cargo.toml và Cargo.lock, không cần checkout khác. Chạy các lệnh từ thư mục rust-preview.

### Windows

Cần Visual Studio Build Tools x64, Windows SDK, Rust stable và Python 3.

```powershell
cargo test --manifest-path native-ui/Cargo.toml --locked
python -B package-windows.py
```

Smoke chạy renderer Slint trên desktop ẩn, dùng thư mục dữ liệu tổng hợp và
không gửi lệnh đến chat thật. Package được kiểm tra bằng một HWND native phản
hồi được trước khi đóng ZIP.

### macOS

Cài Xcode Command Line Tools và Rust. Chạy `cargo test --locked`, rồi `sh package-macos.sh`. Gói trong target dùng chữ ký ad hoc để thử trên máy phát triển, chưa notarize. Chỉ có thể điều khiển chat khi có relay tương thích đang chạy.

Script build đúng kiến trúc native của toolchain macOS, kiểm plist/chữ ký và chạy metrics headless với thư mục dữ liệu rỗng riêng, không mở GUI hay đọc Codex của người build. Cần giữ `../app/monitor.ico` và `../LICENSE` khi sao chép source. Có thể dùng `CARGO_TARGET_DIR=/đường/dẫn/riêng sh package-macos.sh` và `CLAUDEX_BUILD_JOBS=2` để giới hạn công việc. Đầu ra là `Claudex-macos-arm64.zip` hoặc `Claudex-macos-x64.zip`, kèm `.sha256` trong thư mục target đã chọn. Bundle và dữ liệu smoke nằm dưới `bundle.*` để đối chiếu; script không cài vào Applications hoặc thay thiết lập macOS. Chưa có bằng chứng gói universal, Developer ID hay Gatekeeper/notarization; chữ ký ad hoc chỉ phù hợp thử phát triển.

### Android

Máy build Windows cần JDK, Android SDK 36, Build Tools 36.1.0, NDK, cargo-ndk và debug.keystore mặc định của Android Studio. Đặt ANDROID_HOME, ANDROID_NDK_HOME và JAVA_HOME theo máy. Không dùng khóa phát hành cho script debug.

```powershell
rustup target add aarch64-linux-android x86_64-linux-android
cargo ndk -t x86_64 -t arm64-v8a --platform 26 -o android/libs build --release --locked --manifest-path phone/Cargo.toml
python -B android/build.py
```

Để nhận thông báo khi rời ứng dụng, mở Máy tính → Bật thông báo, cho phép thông báo trên Android rồi chọn “Nhận thông báo khi ứng dụng ở nền”. Có thể tắt ngay trên thông báo thường trực. Sau khi buộc dừng hoặc khởi động lại điện thoại, hãy mở app một lần để kết nối lại.

Trên Android, kéo lên để tải từng trang tin cũ. Mỗi trang dùng vị trí đầu trang trước làm mốc, kể cả khi chat có tin mới. Trong kết quả tìm kiếm, chọn “Xem trong hội thoại” để đọc các tin trước và sau, rồi chọn “Kết quả tìm kiếm” để trở lại đúng vị trí.

Xem [hướng dẫn đóng gói Android](android/BUILD.md) để chuẩn bị thư viện QR và ký APK. APK thử nghiệm ở android/out. Để kiểm thử UI bằng Node, chạy `npm ci` ở thư mục gốc Claudex, sau đó `node android/app/src/test/mobile_ui_test.cjs` từ rust-preview. Máy ảo QA dùng cổng riêng 5588 và ADB 5088.

## Bộ báo quota tùy chọn

Trình quan sát độc lập cung cấp state.json và outbox trong thư mục riêng. Đặt đường dẫn tuyệt đối của thư mục đó ở trường `root` và UUID chat ở trường `target` trong `~/.claudex/quota5/config.json`. Giữ cấu hình và biên nhận trong tài khoản hệ điều hành của người dùng.

Chạy `Claudex.exe --quota5-inspect` để kiểm tra đường gửi mà không gửi tin. Tác vụ nền dùng `--quota5-notify` sau mỗi lần quan sát. Trạng thái nằm trong inspect.json và status.json tương ứng. Chỉ bật một bộ gửi cho cùng sổ biên nhận. Cảnh báo sớm dưới 400% chỉ chạy khi mức vẫn NORMAL và đã xác nhận qua hai lần quan sát. Chuyển mức thực có ưu tiên cao hơn. Khi chưa rõ kết quả giao, đối chiếu UUID trong chat đích trước khi can thiệp. Mặc định bộ gửi chỉ thông báo. Để tự tiếp tục một goal cụ thể khi quỹ chuyển từ HOLD hoặc SAVE về NORMAL, đặt thêm `"resume_on_normal":{"thread_id":"UUID của target","created_at":1234567890}` trong config.json. Thay số mẫu bằng giá trị createdAt của goal gốc từ Codex. Cần relay có `quota_goal_after_delivery`. Relay cũ chỉ gửi tin và báo unsupported. Không áp dụng cho cảnh báo 400%, goal đang tạm dừng, đã hoàn thành, đã bị thay hoặc không khớp đích. Với goal bị giới hạn mức sử dụng, relay cần hỗ trợ thêm `quota_goal_usage_limited`. Relay chỉ kích hoạt goal `blocked`, `usageLimited` hoặc `usage_limited` sau khi đã nhận biên nhận gửi tin, đọc lại trạng thái và giữ nguyên mục tiêu, ngân sách, model và effort. Khi không xác định được kết quả, không gửi lại tin.

## Giới hạn bản thử nghiệm

Bản này chưa thay thế đầy đủ Claudex hiện hành. Chưa xác nhận toàn bộ vòng đời qua thay đổi mạng di động, đã kiểm tra đổi model, tiếp tục lượt và kích hoạt lại mục tiêu bằng Codex app-server trong môi trường tách biệt. Không chạy đồng thời hai bộ tự động retry cho cùng một phiên. Tránh dùng dữ liệu nhạy cảm khi thử nghiệm.

Lịch sử đọc lùi theo ranh giới từng tin. Khi tìm kiếm, Claudex chỉ giữ phần chữ và số ảnh, không đưa dữ liệu ảnh vào chỉ mục. Ảnh trong một tin được tải theo từng nhóm trên máy tính và điện thoại. Mỗi phiên có chỉ mục tìm kiếm riêng, đọc nối tiếp khi tệp tăng. Sau khi quét, ứng dụng giữ tối đa bốn chỉ mục gần đây với ngân sách ước tính 64 MiB. Nếu riêng chỉ mục mới nhất đã vượt mức này, ứng dụng giữ lại nó để tránh quét lại khi chuyển trang. Các lần quét đang chạy có thể dùng thêm RAM. Bỏ qua dòng JSONL lỗi, dòng cuối chưa ghi xong và dòng còn lớn hơn 16 MiB sau khi tách dữ liệu ảnh nội tuyến chuẩn. Mỗi nhóm xem ảnh có tối đa 12 ảnh và 8 MiB dữ liệu mã hóa. Ảnh lớn hơn được thu nhỏ khi xem, giới hạn giải mã là 64 MiB dữ liệu base64 cho một ảnh và 256 MiB bộ nhớ giải mã. Mở lại để đọc mới nếu tệp bị thay thế bên ngoài. Bài kiểm thử dùng ảnh và tệp mẫu thay cho hộp chọn và clipboard Windows thật để không chiếm focus hay thay đổi dữ liệu người dùng.

## Giấy phép

[MIT](../LICENSE) cho mã nguồn Claudex. Thư viện phụ thuộc giữ giấy phép riêng.

## Relay Rust đi kèm

Gói Windows chứa `desktop-relay/CodexDesktopRelay.exe`, macOS chứa helper trong `Contents/Helpers`.
Giải nén không thay đổi cấu hình Codex hay tự giành quyền điều khiển từ một relay khác.
Dùng `--relay-status` để kiểm tra kết nối hiện hành. Xem [cơ chế kiểm tra và kích hoạt](https://github.com/riseongamestudio/Cockdex/blob/main/rust-preview/relay-host/README.md).

Trên Windows, mở Codex bằng lối tắt thông thường. Trong Claudex, vào Cài đặt → Dùng relay đi kèm Claudex. Claudex kiểm tra gói đang chạy trước khi đăng ký đường dẫn riêng cho tài khoản Windows. Thay đổi có hiệu lực từ lần mở lại Codex, không tự đóng các phiên. Dòng “Đã kết nối với Codex Desktop · Rust” xác nhận đúng relay. Có thể hoàn tác trong cùng mục. Đường dẫn tùy chỉnh của ứng dụng khác được giữ nguyên. Không xóa thư mục chứa bản cũ nếu muốn khôi phục đường dẫn đó.
