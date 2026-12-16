# Cockdex Rust Preview · Windows, macOS và Android

Bản chạy riêng dùng Dioxus Desktop, WebView2 trên Windows, WKWebView trên macOS, Tokio và SQLite. Không thay đổi cài đặt Cockdex hay Codex. Cần relay Cockdex đang chạy để điều khiển chat. Khi mất relay, lịch sử trên máy vẫn đọc được.

## Dùng thử

Mở cockdex-preview.exe để đọc phiên thật. Bản này gửi tin thật khi bấm gửi. Chạy với --demo để chỉ xem dữ liệu mẫu. Ô bên trái lọc tên, ô bên phải tìm tin nhắn trong phiên đang chọn. Bỏ trống ô tìm kiếm để quay lại soạn tin.

- Tìm không dấu, không phân biệt hoa thường, hiện tiến độ và kết quả từng phần. Chọn “Xem trong hội thoại” để đọc phần dẫn đến tin đã chọn. Trang mới nhất cập nhật mỗi 6 giây.
- Tin nhắn, ảnh và tệp có thể gửi khi chat nghỉ hoặc đang chạy. Nút gửi chuyển thành dừng khi đang chạy và ô nhập trống. Chọn Goal để xem, tạm dừng hoặc tiếp tục goal hiện có. Có gợi ý /goal và /compact. Chọn model và effort theo danh sách do relay cung cấp.
- Nút ảnh nhúng ảnh, nút tệp gửi đường dẫn cục bộ đến tệp gốc. Ctrl+V hỗ trợ tệp Explorer và bitmap Windows. Gỡ từng tệp hoặc bấm ảnh để phóng to. Không giới hạn số lượng theo bộ đếm. Relay giới hạn 2 MiB cho từng ảnh và 8 MiB cho cả yêu cầu. Ảnh lớn được thu nhỏ, ảnh chọn từ đĩa vượt tổng dung lượng có thể chuyển sang đường dẫn gốc. Đừng di chuyển tệp trước khi Codex đọc.
- Chat hiển thị Markdown, bảng và diff. Các thao tác liên tiếp có thể thu gọn. Kết quả công cụ được tìm khi mở theo mã gọi trong 64 MiB sau thao tác. Ảnh từ lịch sử chỉ lấy dữ liệu nhúng hợp lệ. Không tải ảnh từ địa chỉ bên ngoài.
- Bản nháp nằm trong RAM theo từng phiên. Biên nhận trong %USERPROFILE%\.cockdex\rust-preview\operations.sqlite chỉ lưu mã thao tác, đích, loại, thời điểm và trạng thái. Sau khi mất phản hồi, kiểm tra trong Codex rồi mới xác nhận đã kiểm tra. Không tự phát lại.

## Ghép nối và dữ liệu

Mở mục ghép nối trên máy tính, chọn giao diện mạng riêng và bật kết nối. Trên Android, nhập địa chỉ và mã ghép nối. Chỉ chia sẻ mã với thiết bị tin cậy. Điện thoại được ghép có quyền xem lịch sử và gửi thao tác tới Codex. Khi mất thiết bị, thu hồi mã trên máy tính rồi ghép lại. Không ghi mã vào log hoặc ảnh chụp lỗi.

LAN sử dụng Noise với khóa ghép riêng. Chế độ Internet tùy chọn sử dụng [PeerLink](https://github.com/riseongamestudio/PeerLink) qua Iroh và định danh riêng cho Cockdex. Bật chế độ này trên máy tính và dùng địa chỉ `auto` trên điện thoại. Dịch vụ tìm đường và chuyển tiếp công cộng có thể thấy địa chỉ mạng và định danh kết nối. Tốc độ thực tế thay đổi theo đường truyền. Không cần VPN hệ thống.

## Build và kiểm thử

Dùng Rust stable 1.91 trở lên với Cargo. PeerLink được cố định theo commit trong Cargo.toml và Cargo.lock, không cần checkout khác. Chạy các lệnh từ thư mục rust-preview.

### Windows

Cần Visual Studio Build Tools x64, Windows SDK, WebView2 và Python 3.

```powershell
cargo test --locked
cargo test --locked --manifest-path sync/Cargo.toml
cargo test --locked --manifest-path pairing-tests/Cargo.toml
cargo build --release --locked
python -B smoke.py
```

Smoke chạy WebView2 ẩn với dữ liệu tổng hợp, thư mục tạm và relay giả trên loopback. Không gửi lệnh đến chat thật.

### macOS

Cài Xcode Command Line Tools và Rust. Chạy `cargo test --locked`, rồi `sh package-macos.sh`. Gói trong target dùng chữ ký ad hoc để thử trên máy phát triển, chưa notarize. Chỉ có thể điều khiển chat khi có relay tương thích đang chạy.

### Android

Máy build Windows cần JDK, Android SDK 36, Build Tools 36.1.0, NDK, cargo-ndk và debug.keystore mặc định của Android Studio. Đặt ANDROID_HOME, ANDROID_NDK_HOME và JAVA_HOME theo máy. Không dùng khóa phát hành cho script debug.

```powershell
rustup target add aarch64-linux-android x86_64-linux-android
cargo ndk -t x86_64 -t arm64-v8a --platform 26 -o android/libs build --release --locked --manifest-path phone/Cargo.toml
python -B android/build.py
```

APK thử nghiệm ở android/out. Để kiểm thử UI bằng Node, chạy `npm ci` ở thư mục gốc Cockdex, sau đó `node android/app/src/test/mobile_ui_test.cjs` từ rust-preview. Máy ảo QA dùng cổng riêng 5588 và ADB 5088.

## Giới hạn bản thử nghiệm

Bản này chưa thay thế đầy đủ Cockdex hiện hành. Chưa xác nhận toàn bộ vòng đời qua thay đổi mạng di động, các thao tác ghi dùng relay giả trong kiểm thử. Không chạy đồng thời hai bộ tự động retry cho cùng một phiên. Tránh dùng dữ liệu nhạy cảm khi thử nghiệm.

Trang đầu có thể ít hơn 60 tin nếu 16 MiB cuối chứa nhiều dữ liệu khác. Chỉ mục tìm kiếm giữ một phiên trong RAM, đọc nối tiếp khi tệp tăng. Bỏ qua dòng JSONL lớn hơn 16 MiB, dòng lỗi và dòng cuối chưa ghi xong. Mở lại để đọc mới nếu tệp bị thay thế bên ngoài. Các thao tác ghi chỉ thử với relay giả. Bài kiểm thử dùng ảnh và tệp mẫu thay cho hộp chọn và clipboard Windows thật để không chiếm focus hay thay đổi dữ liệu người dùng.

## Giấy phép

[MIT](../LICENSE) cho mã nguồn Cockdex. Thư viện phụ thuộc giữ giấy phép riêng.
