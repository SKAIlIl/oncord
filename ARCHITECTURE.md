# KIẾN TRÚC HỆ THỐNG ONCORD (`ARCHITECTURE.md`) — `v0.3.0`

## 1. Triết lý Kiến trúc Cốt lõi

**Oncord (`v0.3.0`)** giải quyết đồng thời hai bài toán khó nhất của một ứng dụng giao tiếp cộng đồng hiện đại với chi phí vận hành máy chủ **0 đồng/tháng**:
1. **Trải nghiệm tự nhiên chuẩn Discord 24/7 (Không Radmin VPN, Không mở Port, Không nhập IP hay Mã gọi):** Kết hợp **Đám mây Toàn cầu 24/7 (`Cloudflare Workers + D1 SQLite + Durable Object WebSocket`)** với **Mạng Truyền thông Xuyên NAT Tự động (`Iroh` QUIC P2P + APAC Relay dự phòng)**.
2. **Tối ưu tài nguyên cực đại (`< 100 MB` ở Chế độ A, `< 200 MB` ở Chế độ B):** Tách rời hoàn toàn động cơ âm thanh & mạng P2P gốc bằng Rust (`oncord-audio` + `oncord-p2p`) ra khỏi tiến trình trình duyệt giao diện (`WebView2`).

### Hai Chế độ Hoạt động Thực tế (`v0.3.0` đã đo kiểm)
- **Chế độ A — Audio-only / Minimal Mode (`4.44 MB` Private Working Set khi đang thoại):**
  - Cửa sổ giao diện và **toàn bộ cây tiến trình con `msedgewebview2.exe` bị hủy hoàn toàn (`window.destroy()`)** — số tiến trình WebView2 bằng **0**.
  - Tiến trình gốc `oncord-desktop.exe` (Rust) duy trì liên tục kết nối thoại xuyên NAT qua `oncord-p2p` (`Iroh` QUIC Datagrams) + `oncord-audio` (`WASAPI` + `RNNoise 48kHz` + `Opus 1.6.1` + Hiệu ứng âm thanh toán học `0 MB` RAM), điều khiển qua Khay hệ thống (System Tray) và phím tắt toàn cục (`Ctrl+Shift+M` bật/tắt mic, `Ctrl+Shift+H` mở lại giao diện).
- **Chế độ B — Full UI Mode (`72.95 – 75.74 MB` Private Working Set trên toàn cây tiến trình):**
  - Khởi tạo đúng 1 cửa sổ `WebView2` đã tinh chỉnh cờ Chromium (`--renderer-process-limit=1`, `--js-flags=--max-old-space-size=96`, tắt PDF/Translate/MediaRouter).
  - Giao diện **SolidJS** không Virtual DOM (~26 KB gzipped), ảo hóa danh sách chat, cửa sổ trượt tối đa `80` tin nhắn trong bộ nhớ JS, kho lưu trữ tin nhắn cục bộ SQLite WAL (`1 MB` RAM cap) và module chụp màn hình/camera nạp lười (`p2pMediaCapture.ts`, chỉ `3.15 KB` gzipped).

---

## 2. Sơ đồ Phân lớp Module & Luồng Giao tiếp (`v0.3.0`)

```text
+---------------------------------------------------------------------------------------+
|                         ONCORD DESKTOP CLIENT v0.3.0 (Windows 10/11)                  |
|                                                                                       |
|  +-------------------------------------------+    Tauri v2 Typed IPC                  |
|  |   PERSISTENT RUST CORE                    | <===================================>  |
|  |   (apps/desktop/src-tauri)                |                                        |
|  | - System Tray & Global Shortcuts          |  +----------------------------------+  |
|  | - Win32 Process-Tree RAM Profiler         |  | EPHEMERAL WEBVIEW2 (SolidJS UI)  |  |
|  | - ClientLocalVault (SQLite WAL, 1MB cap)  |  | [Chỉ tồn tại khi ở Mode B]       |  |
|  | - SHA-256 & Ed25519 Auto-Updater          |  | - Discord-like Guilds, DMs,      |  |
|  | - NativeVoiceEngine (oncord-audio):       |  |   1-Click Friend Add & Call Ring |  |
|  |   WASAPI <-> RNNoise/VAD <-> Opus 1.6.1   |  | - WCAG 2.1 AA Custom Theme       |  |
|  |   + 0-MB Mathematical UI Sound Synth      |  | - Lazy Screen/Camera WebP        |  |
|  | - OncordP2pMesh (crates/oncord-p2p):      |  |   Capturer (480p..4K, 16-point   |  |
|  |   Iroh QUIC NAT Hole-Punching + Relay     |  |   static-frame deduplicator)     |  |
|  +---------------------+---------------------+  +-----------------+----------------+  |
+------------------------|------------------------------------------|-------------------+
                         |                                          |
   Iroh QUIC TLS 1.3 P2P | (1) Opus 20ms Voice via QUIC Datagrams   | HTTPS REST + WSS (/ws)
   (Auto STUN/UPnP Hole  | (2) Screen/Camera WebP via Bounded       | Always-On 24/7 Cloud
    Punch + APAC Relay)  |     QUIC Unidirectional Streams          |
                         v                                          v
          +------------------------------+       +--------------------------------------+
          |  CÁC MÁY BẠN BÈ TRONG PHÒNG  |       |   ONCORD GLOBAL CLOUD 24/7 ($0/tháng)|
          |  (Kết nối trực tiếp ngang    |       | https://oncord-signaling.oncord.     |
          |   hàng qua Internet, không   |       |            workers.dev               |
          |   cần Radmin VPN hay mở port)|       | - Cloudflare Workers REST API        |
          +------------------------------+       | - Cloudflare D1 Relational SQLite    |
                                                 |   (18 bảng: Users, Friends, DMs,     |
                                                 |    Guilds, Channels, 64-bit RBAC,    |
                                                 |    Messages, P2P Node Directory)     |
                                                 | - Durable Object `RealtimeHub`:      |
                                                 |   Đồng bộ Online, Tin nhắn, Phòng    |
                                                 |   Thoại, Đổ chuông DM & Auto-Update  |
                                                 +--------------------------------------+
```

*(Ngoài đám mây mặc định 24/7 ở trên, dự án vẫn bao gồm đầy đủ `crates/oncord-server` + `crates/oncord-sfu` cho tổ chức/doanh nghiệp muốn tự vận hành máy chủ riêng biệt).*

---

## 3. Tại sao Truyền Hình qua `Iroh` QUIC Khắc phục Triệt để Lỗi Màn hình Đen của WebRTC

Trong các mạng gia đình tại Việt Nam và quốc tế (Symmetric NAT, CGNAT nhà mạng hoặc máy cài nhiều card mạng ảo như Docker/WSL/VPN), `RTCPeerConnection` tiêu chuẩn của trình duyệt thường kích hoạt sự kiện `ontrack` ngay sau khi trao đổi SDP nhưng **gói tin hình ảnh ICE bị chặn hoàn toàn** nếu không thuê máy chủ `coturn` trả phí băng thông lớn — dẫn tới thẻ `<video>` chỉ hiện một khung màu đen.

Oncord `v0.3.0` giải quyết tận gốc vấn đề này bằng cách:
1. Mỗi máy Oncord tự động sinh khóa định danh mật mã `Iroh` bền vững (`p2p_secret.key`) và đồng bộ địa chỉ `NodeAddr` (gồm khóa công khai, ứng viên IP/cổng STUN và máy chủ APAC Relay gần nhất) lên Đám mây 24/7.
2. Ngay khi hai hay nhiều người cùng bấm vào một **Phòng Thoại** hoặc bấm **Gọi trong DM**, Durable Object phát danh sách `RoomPeerDescriptor` để `oncord-p2p` tự động đục lỗ UDP xuyên NAT (hoặc chuyển tiếp mượt qua Relay miễn phí của `n0` nếu tường lửa chặn UDP trực tiếp).
3. Khung hình chia sẻ màn hình/camera được nén WebP phần cứng ngay trên trình duyệt, lọc bỏ khung trùng lặp bằng thuật toán lấy mẫu 16 điểm và truyền qua **luồng đơn hướng QUIC (`open_uni`) có khóa chống nghẽn `max_inflight = 2`** trên chính đường truyền `Iroh` đã thông suốt, đảm bảo hình ảnh hiển thị tức thì 100% không bao giờ bị đen màn hình.

---

## 4. So sánh P2P `Iroh` Mesh và Dedicated SFU trong Oncord

| Tiêu chí | Chế độ Mặc định: Cloud 24/7 + `Iroh` QUIC P2P (`oncord-p2p`) | Chế độ Doanh nghiệp Tự Host (`oncord-server` + `oncord-sfu`) |
| :--- | :--- | :--- |
| **Chi phí vận hành** | **0 đồng/tháng** (Cloudflare Free Tier + Iroh P2P/Relay) | Chi phí thuê VPS có IP Public tĩnh + băng thông |
| **Hoạt động khi chủ phòng tắt máy** | **Luôn sống 24/7** (tài khoản, bạn bè, server, chat nằm trên Cloudflare D1) | Phụ thuộc vào VPS hoặc máy chủ tự vận hành |
| **Độ trễ thoại Opus** | Cực thấp (`15–35 ms` trực tiếp qua QUIC Datagram) | Thấp (`25–60 ms` định tuyến qua `VoiceUdpSfu`) |
| **Quy mô phòng thoại/chia sẻ MH tối ưu** | Tối ưu nhất cho nhóm bạn & cộng đồng vừa (`2 – 8` người đồng thời trong 1 phòng thoại) | Mở rộng lên hàng chục người/phòng nhờ định tuyến chọn lọc `1x` uplink tại SFU |
