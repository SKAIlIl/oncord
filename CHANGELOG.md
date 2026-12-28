# NHẬT KÝ THAY ĐỔI (`CHANGELOG.md`)

## [0.3.1] - 2026-12-28

### Bản Vá Quan Trọng: Triệt Tiêu 100% Lỗi Văng Ứng Dụng Khi Gọi P2P 2+ Người & Sửa Tạo Mã Mời Công Khai
- **Triệt tiêu lỗi văng ứng dụng (`crash/abort`) khi 2 người kết nối cuộc gọi P2P (`crates/oncord-p2p`, `crates/oncord-audio`, `src-tauri/main.rs`)**:
  - Lưu trực tiếp `tokio::runtime::Handle` bên trong `OncordP2pMesh` và chuyển toàn bộ lệnh Tauri IPC P2P sang `async fn` kèm khóa chống quay số trùng lặp (`DialSlotGuard`), khắc phục hoàn toàn lỗi `tokio::spawn` bị gọi trên luồng giao diện Win32 ngay khoảnh khắc người thứ 2 vào phòng khiến `panic = "abort"` tắt ứng dụng.
  - Tách vòng lặp xử lý âm thanh 20 ms (`RNNoise + Opus 1.6.1 + Jitter Mixer`) của chế độ P2P sang luồng thời gian thực độc lập `oncord-dsp-p2p` và hỗ trợ thêm định dạng phần cứng `I16` / `U16` cho tai nghe USB/Bluetooth.
  - Chuyển cấu hình Release sang `panic = "unwind"` kèm bộ ghi nhật ký sự cố `%LOCALAPPDATA%\Oncord\client\crash.log`.
- **Sửa tính năng Tạo Mã Mời Công Khai (`deploy/cloudflare-worker` & `App.tsx`)**:
  - Nâng cấp cấu trúc bảng `invites` trên Cloud D1 (bảo toàn 100% tài khoản, bạn bè và máy chủ hiện có), bổ sung tự động sao chép mã mời vào khay nhớ tạm và nút **`📋 Sao chép`** trực quan.

---

## [0.3.0] - 2026-12-28

### Nâng cấp Trải nghiệm Chuẩn Discord 24/7 — Bỏ Hoàn toàn Radmin VPN, Bỏ Nhập IP & Sửa Triệt để Chia sẻ Màn hình Đen
- **Đám mây Toàn cầu 24/7 Miễn phí (`deploy/cloudflare-worker`)**:
  - Nâng cấp `https://oncord-signaling.oncord.workers.dev` (Cloudflare Workers + **D1 SQLite** + **Durable Object `RealtimeHub`**) thành máy chủ đám mây hoạt động 24/7.
  - Mở ứng dụng lên là **đăng ký / đăng nhập ngay**, không có ô bắt nhập địa chỉ IP; kể cả khi chủ phòng tắt máy tính thì thành viên khác vẫn đăng nhập, kết bạn, nhắn tin và xem lịch sử máy chủ bình thường.
  - Đồng bộ khóa phát hành bản cập nhật (`release_token`) lên Cloud D1 giúp `scripts\publish_update.ps1` đẩy bản cập nhật online trực tiếp tới toàn bộ người dùng trên Internet.
- **Mạng P2P Xuyên NAT Tự động (`crates/oncord-p2p` dùng `Iroh` QUIC)**:
  - Thay thế hoàn toàn Radmin VPN / mở port modem bằng **Iroh** (đục lỗ NAT tự động qua STUN/UPnP/UDP hole-punching kèm mạng lưới Relay dự phòng miễn phí khu vực APAC).
  - Tự động kết nối ngang hàng ngầm dưới nền khi vào bất kỳ **Phòng Thoại** nào hoặc bấm **Gọi Thoại / Chia sẻ Màn hình trực tiếp trong DM** — hoàn toàn **không cần dùng bất kỳ mã gọi nào**.
- **Sửa Triệt để Lỗi Màn hình Đen Khi Chia sẻ Màn hình (`p2pMediaCapture.ts` + `oncord-p2p`)**:
  - Chuyển luồng truyền khung hình Camera & Chia sẻ màn hình (480p – 4K) sang luồng đơn hướng QUIC có kiểm soát nghẽn (`max_inflight = 2`) trên chính kết nối Iroh đã thông NAT, loại bỏ 100% hiện tượng kẹt ICE/TURN gây khung `<video>` đen.
  - Bổ sung bộ phát hiện màn hình tĩnh 16 điểm (ngừng gửi dữ liệu dư thừa khi màn hình code/văn bản đứng yên, giảm băng thông về `0 kbps`).
- **Trải nghiệm Xã hội & Hiệu ứng Âm thanh (`0 MB` RAM)**:
  - Bổ sung nút **Mời thẳng Bạn bè vào Máy chủ (1 cú nhấp)** không cần gửi mã mời.
  - Bổ sung chuông báo cuộc gọi đến trong DM (**Tham gia cuộc gọi / Bỏ qua**) và bộ tổng hợp hiệu ứng âm thanh toán học 48 kHz (vào/ra phòng, bật/tắt mic cả ở Chế độ A, tin nhắn mới) không tốn tài nguyên RAM.

---

## [0.2.0] - 2026-12-28
- Thử nghiệm trạm trung chuyển mã mời ngắn qua Cloudflare Worker và tinh chỉnh thẻ `<video>`.

---

## [0.1.0] - 2026-12-27
- Phát hành nền tảng kiến trúc hai chế độ hiệu năng (Mode A `< 100 MB` hủy WebView2 / Mode B `< 200 MB` SolidJS), động cơ thoại WASAPI + RNNoise + Opus 1.6.1 tĩnh và bộ cài Windows NSIS.
