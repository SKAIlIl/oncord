# LỘ TRÌNH PHÁT TRIỂN SẢN PHẨM (`ROADMAP.md`)

## 1. Trạng thái Đã Hoàn thành Thực tế trong Phiên bản `v0.1.0`

- [x] **Kiến trúc Hai Chế độ Hiệu năng (Mode A & Mode B):**
  - Chế độ A hủy hoàn toàn tiến trình `WebView2`, duy trì cuộc gọi thoại, khay hệ thống và phím tắt toàn cục trong tiến trình gốc `oncord-desktop.exe`.
  - Chế độ B sử dụng SolidJS không Virtual DOM, danh sách tin nhắn ảo hóa, cửa sổ trượt giới hạn 80 tin nhắn trong RAM và lazy-load module Video/Chia sẻ màn hình.
- [x] **Hệ thống Thoại Native & Khử nhiễu:** Thu/phát âm thanh WASAPI (`cpal`), tự động mở lại thiết bị khi rút nóng, khử ồn mạng nơ-ron `RNNoise` 48 kHz + VAD, triệt vọng tham chiếu, AGC, kiểm tra mic trước khi vào phòng, nén `Opus 1.6.1` liên kết tĩnh (16/32/64 kbps + In-Band FEC + PLC + DTX) và truyền tải UDP mã hóa `ChaCha20-Poly1305`.
- [x] **Video Call & Chia sẻ Màn hình qua SFU:** Máy chủ định tuyến chọn lọc `webrtc-rs` (`VideoWebrtcSfu`), tùy chọn 480p / 720p / 1080p / 1440p / 4K ở 15 / 30 / 60 FPS, chế độ ưu tiên sắc nét văn bản/code (`contentHint: detail`, `maintain-resolution`), tắt nhận video từng người để giải phóng băng thông/GPU và chia sẻ kèm âm thanh hệ thống.
- [x] **Hệ sinh thái Cộng đồng & Phân quyền 64-bit:** Máy chủ, danh mục, kênh văn bản/thoại/họp video, kênh riêng tư, vai trò & ghi đè quyền trên kênh thực thi 100% tại Backend, mã mời, chuyển quyền sở hữu và xóa máy chủ có xác nhận an toàn.
- [x] **Nhắn tin Cục bộ Siêu nhẹ & Bạn bè:** Kho lưu trữ tin nhắn văn bản SQLite cục bộ (`PRAGMA cache_size = -1024`), phân trang con trỏ ULID, tìm kiếm toàn văn FTS5, trả lời, `@mention`, đính kèm tệp nhỏ an toàn, danh bạ bạn bè, chặn người dùng, DM 1-1 & nhóm, đồng bộ trạng thái Online/Idle/DND thời gian thực.
- [x] **Hệ thống Custom Theme & Auto-Update:** Design Tokens bằng CSS gốc, kiểm tra tương phản chuẩn WCAG 2.1 AA, nhập/xuất JSON theme, đóng gói bộ cài NSIS tự tải WebView2 và cập nhật tự động kết hợp thông báo đẩy tức thời qua WebSocket.

---

## 2. Các Giai đoạn Mở rộng Tiếp theo

### Phiên bản `v0.2.0` — Hoàn thiện Âm thanh Hệ thống Chuyên sâu & Đa nền tảng
- [ ] Tích hợp bắt âm thanh riêng từng cửa sổ ứng dụng bằng Win32 C++/Rust API gốc `AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS` trên Windows 11 (Build >= 20348) không qua hộp thoại trình duyệt.
- [ ] Cửa sổ Mini HUD nổi siêu nhẹ bằng Win32 Layered Window thuần (hiển thị tên người đang nói trên góc màn hình khi ở Mode A mà vẫn không cần mở WebView2).
- [ ] Đóng gói bản cài đặt AppImage / `.deb` cho Linux (PipeWire) và `.dmg` cho macOS (`ScreenCaptureKit`).

### Phiên bản `v0.3.0` — Nâng cao Trải nghiệm Cộng đồng & Quy mô Cụm SFU
- [ ] Hỗ trợ biểu cảm (Emoji Reactions), ghim tin nhắn quan trọng và luồng thảo luận con (Threads).
- [ ] Hỗ trợ Simulcast 3 lớp (High / Medium / Low) tự động chuyển lớp tại `VideoWebrtcSfu` theo băng thông từng người nhận trong phòng họp > 15 người.
- [ ] Hỗ trợ liên kết nhiều nút SFU phân tán theo khu vực địa lý (Multi-Region Cascaded SFU) qua Redis/NATS bus.

### Phiên bản `v0.4.0` — Mã hóa Đầu cuối Tùy chọn (Verified E2EE)
- [ ] Thiết kế và kiểm toán đầy đủ giao thức **MLS (Messaging Layer Security - RFC 9420)** + mã hóa khung media **SFrame / DAVE** cho các cuộc gọi cá nhân và phòng họp bảo mật cao với cơ chế xác minh khóa thiết bị minh bạch.
