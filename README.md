# ⚡ ONCORD (`v0.3.0`) — Ứng Dụng Giao Tiếp Thời Gian Thực Siêu Nhẹ

**Oncord (`v0.3.0`)** mang lại trải nghiệm giao tiếp tự nhiên như **Discord** (mở ứng dụng → đăng nhập → kết bạn → bấm 1 nút để gọi thoại, gọi video, chia sẻ màn hình hoặc vào phòng thoại Server trên toàn cầu **mà không cần Radmin VPN, không cần mở port modem và không cần gõ IP hay mã gọi**), đồng thời giữ mức tiêu thụ tài nguyên hệ thống ở mức cực tiểu:

- **Đám mây 24/7 Miễn phí (`Cloudflare Workers + D1 SQLite + Durable Object WebSocket`):** Tài khoản, danh bạ bạn bè, tin nhắn trực tiếp (DM), máy chủ cộng đồng, kênh, vai trò phân quyền 64-bit và lịch sử chat luôn trực tuyến 24/7 tại `https://oncord-signaling.oncord.workers.dev` ngay cả khi máy bạn đã tắt.
- **Truyền Thoại, Video & Chia sẻ Màn hình Xuyên NAT bằng `Iroh` P2P (`crates/oncord-p2p`):** Tự động đục lỗ NAT (QUIC Hole-Punching + APAC Relay dự phòng miễn phí) ngầm dưới nền ngay khi bạn bấm vào Phòng Thoại hoặc bấm **📞 Gọi Thoại / 🖥️ Chia sẻ MH** trong cuộc trò chuyện bạn bè — không còn hiện tượng màn hình đen do kẹt WebRTC ICE.
- **Hai Chế độ Hiệu năng Độc quyền:**
  - **Chế độ A — Chỉ Thoại (`< 100 MB` RAM):** Hủy hoàn toàn cây tiến trình `WebView2` (`0` tiến trình trình duyệt), giữ nguyên cuộc gọi P2P `Opus 1.6.1 + RNNoise` + hiệu ứng âm thanh tổng hợp `0 MB` RAM + phím tắt toàn cục (`Ctrl+Shift+M` tắt/bật mic, `Ctrl+Shift+H` mở lại UI).
  - **Chế độ B — Giao Diện Đầy Đủ (`< 200 MB` RAM):** Giao diện **SolidJS** (~30 KB gzipped), danh sách chat ảo hóa, kho đệm tin nhắn SQLite cục bộ giới hạn `1 MB` RAM và Custom Theme chuẩn **WCAG 2.1 AA**.

---

## 1. Vị trí Ứng dụng & Bộ cài đặt Trên Máy

- **Ứng dụng đã cài đặt sẵn (có lối tắt trên Desktop & Start Menu):** `%LOCALAPPDATA%\Programs\Oncord\oncord-desktop.exe`
- **Bộ cài đặt gửi cho bạn bè (1 lần duy nhất, về sau cập nhật online tự động):** `dist-installer\Oncord_0.3.0_x64-setup.exe` (tự động kiểm tra và tải WebView2 Runtime nếu máy người nhận chưa có).

---

## 2. Cách Sử dụng (Trải nghiệm Chuẩn Discord)

1. Mở **Oncord** → **Đăng ký** tài khoản (ví dụ `hieu`) và đăng nhập.
2. **Kết bạn & Gọi 1-1:** Vào mục **DM** (góc trên bên trái) → nhập `username` của bạn bè → bấm **Kết bạn**. Khi bạn bè bấm **Chấp nhận**, bấm thẳng **📞 Gọi ngay** hoặc **🖥️ Chia sẻ MH** (bạn bè sẽ nghe chuông báo và bấm **Tham gia cuộc gọi**).
3. **Tạo Máy chủ & Thêm bạn bè 1 cú nhấp:** Bấm dấu **`+`** bên thanh trái để tạo máy chủ → bấm nút **`⚙`** cạnh tên máy chủ → bấm **`+ Thêm vào máy chủ`** cạnh tên bạn bè trong danh sách (máy chủ tự hiện ngay trên màn hình của bạn bè mà không cần gửi mã). Bấm vào bất kỳ kênh **`🔊 Sảnh Thoại`** nào là cả nhóm nói chuyện và chia sẻ màn hình ngay.

---

## 3. Phát hành Bản Cập nhật Online Tự động Cho Mọi Người Dùng

Khi có bản mới (ví dụ `0.3.1`), tải file `Oncord_0.3.1_x64-setup.exe` lên **GitHub Releases** rồi chạy lệnh sau từ thư mục dự án `oncord` (khóa phát hành đã được đồng bộ sẵn với Cloud D1 nên không cần chạy bất kỳ server cục bộ nào):

```powershell
cd "C:\Users\MC Mobile\OneDrive\Tài liệu\TEST\oncord"

powershell -ExecutionPolicy Bypass -File scripts\publish_update.ps1 `
    -Version "0.3.1" `
    -InstallerPath ".\dist-installer\Oncord_0.3.1_x64-setup.exe" `
    -DownloadUrl "https://github.com/TEN_USER/TEN_REPO/releases/download/v0.3.1/Oncord_0.3.1_x64-setup.exe" `
    -Notes "Mô tả tính năng mới"
```
Toàn bộ người dùng đang mở Oncord trên khắp thế giới sẽ nhận thanh thông báo **"Cập nhật ngay"** tức thời qua WebSocket, tự động kiểm tra mã băm `SHA-256` và nâng cấp tại chỗ.
