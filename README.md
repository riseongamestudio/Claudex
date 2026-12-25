# Claudex

Theo dõi và điều khiển các phiên **Codex** và **Claude** đang chạy trên máy tính của bạn, từ Windows, macOS hoặc điện thoại Android.

Viết bằng Rust và [Slint](https://slint.dev), giao diện native, không dùng WebView. Trước đây tên là Cockdex.

## Làm được gì

- **Mọi phiên ở một chỗ:** Codex Desktop, Codex CLI, Claude Desktop và Claude Code CLI. Tìm, lọc, sắp xếp, tạo, đổi tên, lưu trữ và xoá.
- **Đọc và nhắn tin:** gửi chữ, ảnh, tệp; trả lời câu hỏi, duyệt quyền, dừng lượt, nén ngữ cảnh, đổi model và chế độ quyền.
- **Hạn mức tài khoản:** hạn mức 5 giờ và tuần, mức tiêu hao, thống kê theo ngày và model.
- **Stats:** cửa sổ nhỏ nổi trên màn hình, và widget trên Android.
- **Bong bóng chat và thông báo:** báo khi có câu hỏi hoặc phiên làm xong; trả lời nhanh ngay từ thông báo.

Các phiên vẫn chạy trong Codex và Claude của bạn. Claudex không giữ thông tin đăng nhập và không tự gửi lại tin khi chưa rõ kết quả.

## Tải về

Vào [Releases](https://github.com/riseongamestudio/Claudex/releases) và lấy tệp hợp với máy:

- **Windows 10/11 (x64):** `Claudex-windows-x64.zip`. Giải nén rồi mở `Claudex.exe`.
- **macOS (Apple Silicon):** `Claudex-macos-arm64.zip`. App chưa được Apple công chứng, nên lần đầu mở phải cho phép trong Cài đặt hệ thống → Quyền riêng tư & bảo mật.
- **Android 8 trở lên:** `Claudex-android.apk`.

App tự hỏi bản mới mỗi 6 giờ; xem ở Cài đặt → Cập nhật. Các bản trước 0.3.0 còn mang tên Cockdex và chưa hỗ trợ Claude.

## Ghép điện thoại

1. Trên máy tính, mở mục ghép nối, bật kết nối rồi chọn **Hiện mã ghép đôi**.
2. Trên điện thoại, bấm **Quét QR** rồi **Kết nối**.

Điện thoại đã ghép xem được lịch sử và ra lệnh cho các phiên, nên chỉ ghép thiết bị bạn tin. Mất máy thì thu hồi mã trên máy tính.

Kết nối trong mạng nội bộ được mã hoá bằng khoá ghép riêng. Ở ngoài thì dùng [PeerLink](https://github.com/riseongamestudio/PeerLink), không cần VPN.

## Mã nguồn và tài liệu

- [`rust-preview/`](rust-preview/README.md): ứng dụng hiện tại; giao diện ở `native-ui/`.
- [Phiên Claude hoạt động thế nào](docs/PHIEN-CLAUDE.md)
- [Cầu nối với Codex Desktop](rust-preview/relay-host/README.md)
- [Ứng dụng Python cũ](docs/python-app.md) trong `app/` và `android/`, giữ để tham khảo.

Một số mã định danh vẫn mang tên cũ, như `com.riseon.cockdex`, để bản mới cài đè được và không mất ghép nối.

## Giấy phép

Mã nguồn gốc của Claudex phát hành theo [MIT](LICENSE). Giấy phép này không gồm tài sản đồ hoạ, nhãn hiệu, dịch vụ bên ngoài và mã của bên thứ ba; xem [thông báo bên thứ ba](licenses/README.md) và [nguồn hình ảnh](app/pets/ChoDiLen/ATTRIBUTION.md).

Đây là dự án độc lập của RiseOn, không phải sản phẩm chính thức của OpenAI hay Anthropic. Đừng đưa dữ liệu chat, khoá ghép nối, thông tin tài khoản hay khoá ký vào issue hoặc pull request.
