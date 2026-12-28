# HỆ THỐNG KIỂM THỬ & BÁO CÁO CHẤT LƯỢNG (`TESTING.md`) — ONCORD `v0.3.0`

## 1. Cách Chạy Toàn bộ Bộ Kiểm thử Tự động

```powershell
$env:PATH = "$env:USERPROFILE\.cargo\bin;C:\msys64\ucrt64\bin;$env:PATH"
$env:CARGO_TARGET_DIR = "$env:LOCALAPPDATA\Oncord-Build\target"

# 1. Chạy toàn bộ Unit Tests, Iroh P2P QUIC Tests & Full-Stack API/WebSocket/SFU Integration Tests (Rust)
cargo test --workspace

# 2. Chạy Frontend Unit & Memory-Cap / WCAG Theme Tests (Vitest)
cd apps\desktop
& "C:\Program Files\nodejs\npm.cmd" run test
cd ..\..

# 3. Chạy Bộ Đo Hiệu năng Cây Tiến trình Thực tế trên Bản Cài Đặt v0.3.0 (PowerShell + Win32 Perf Counters)
powershell -ExecutionPolicy Bypass -File benchmarks\run_benchmarks.ps1 `
    -DesktopExe "$env:LOCALAPPDATA\Programs\Oncord\oncord-desktop.exe" `
    -ServerExe "none"
```

---

## 2. Báo cáo Kết quả Kiểm thử Chi tiết (Theo Chuẩn 8 Trường Mục 17)

| Tên kịch bản | Điều kiện thử nghiệm | Kết quả mong đợi | Kết quả thực tế | Pass/Fail | Lỗi đã biết | Mức độ nghiêm trọng | Hướng khắc phục |
| :--- | :--- | :--- | :--- | :---: | :--- | :---: | :--- |
| **1. Kiểm thử Logic Phân quyền 64-bit RBAC & Ghi đè Kênh** (`oncord-protocol::permissions`) | Rust `1.101`, kiểm thử tổ hợp Owner, `ADMINISTRATOR`, `@everyone` deny, Role allow/deny, Member overwrite | Owner/Admin vượt qua deny kênh; thành viên thường bị chặn xem kênh mật; ghi đè thành viên ưu tiên cao nhất | Tất cả quy tắc thứ tự ưu tiên bitmask khớp 100% trong `0.00s` | **PASS** | Không có | Không | Duy trì kiểm thử hồi quy khi thêm bit quyền mới |
| **2. Kiểm thử Hệ thống Theme & Độ tương phản WCAG 2.1 AA** (`oncord-protocol::theme` & `Vitest`) | Kiểm thử cả trên Rust Core lẫn TypeScript UI với preset sáng/tối và theme cố tình thiếu tương phản | Chấp nhận preset đạt `>= 4.5:1`, từ chối nhập JSON theme có chữ tối trên nền tối | Từ chối chính xác theme lỗi với thông báo tỷ lệ WCAG AA; xuất/nhập JSON hợp lệ thành công | **PASS** | Không có | Không | Không cần |
| **3. Kiểm thử Pipeline Âm thanh Native End-to-End: RNNoise + Opus 1.6.1 + AEAD + Mất gói FEC** (`oncord-audio::transport`) | Tín hiệu mẫu 440 Hz @ 48 kHz qua RNNoise, nén Opus 32 kbps, mã hóa ChaCha20-Poly1305, giả lập rớt gói `seq = 3` | Gói âm thanh nén `< 200 bytes`, xác thực AEAD thành công, gói `seq = 3` được khôi phục bằng Opus In-Band FEC từ gói `seq = 4` | Giải mã đủ `5/5` khung 20 ms liên tục, ghi nhận `packets_lost = 1` và khôi phục FEC mượt | **PASS** | Không có | Không | Không cần |
| **4. Kiểm thử Mạng Xuyên NAT P2P `Iroh` QUIC: Thoại Opus Datagram & Khung hình Chia sẻ Màn hình** (`oncord-p2p::tests`) | Khởi tạo 2 nút `OncordP2pMesh` độc lập (`Iroh v0.28`), đồng bộ `NodeAddr` như từ Cloud, gửi đồng thời gói thoại Opus và khung hình WebP `1280x720` | Tự động thiết lập kết nối QUIC TLS 1.3; nhận nguyên vẹn gói thoại Opus qua QUIC Datagram và khung hình `data:image/webp;base64,...` qua QUIC Unidirectional Stream | Cả gói thoại Opus lẫn khung hình chia sẻ màn hình 720p được trao đổi chính xác 100% trong `1.49s` (triệt tiêu lỗi màn hình đen WebRTC ICE) | **PASS** | Không có | Không | Không cần |
| **5. Kiểm thử Đầu-Cuối (E2E) Đám mây Toàn cầu 24/7 (`Cloudflare Workers + D1 + Durable Object`)** | Gọi trực tiếp `https://oncord-signaling.oncord.workers.dev` với 2 tài khoản mới độc lập (`alice` & `bob`) | Đăng ký, cập nhật `p2p_node_addr`, kết bạn theo `username`, nhắn tin DM 1-1, tạo Server, bấm 1 nút thêm bạn bè vào Server không cần mã mời, gửi/đọc tin nhắn kênh | Toàn bộ 100% bước thực thi trực tiếp trên Internet thành công, không cần Radmin VPN hay máy chủ cục bộ | **PASS** | Không có | Không | Không cần |
| **6. Kiểm thử Định tuyến Chọn lọc Voice SFU & Chế độ Điếc (Deafen)** (`oncord-sfu::voice_relay`) | 3 client UDP thực tế (Alice nói, Bob nghe, Charlie bật `self_deaf = true`) cho chế độ tự host `oncord-server` | Bob nhận được khung Opus mã hóa lại bằng khóa riêng; Charlie nhận `0` gói tin để tiết kiệm băng thông | Bob giải mã khớp 100% payload của Alice; Charlie nhận `0` gói đúng thiết kế | **PASS** | Không có | Không | Không cần |
| **7. Kiểm thử Tích hợp Máy chủ Tự host: Khôi phục Mật khẩu, Thu hồi Phiên, Chống Vượt quyền RBAC (403) & Auto-Update Push** (`api_and_realtime.rs`) | Khởi chạy máy chủ HTTP + WebSocket + SQLite thật; 2 client độc lập Alice & Bob kết nối đồng thời | Khôi phục mật khẩu thu hồi ngay JWT cũ (`401`); Bob bị chặn xem/gửi/tạo kênh trái phép (`403`); phát hành bản mới đẩy ngay `SystemUpdateAvailable` qua WS | Toàn bộ 10 bước kiểm thử tích hợp vượt qua 100% | **PASS** | Không có | Không | Không cần |
| **8. Kiểm thử Kho Tin nhắn Cục bộ SQLite Client & Giới hạn Cửa sổ Trượt RAM** (`vault::tests` & `Vitest`) | Lưu/đọc tin nhắn cục bộ với `PRAGMA cache_size = -1024`; nạp 150 tin vào store giao diện | SQLite lưu & trả đúng thứ tự thời gian; mảng RAM trên giao diện bị cắt cứng ở `80` tin nhắn mới nhất | Kho cục bộ đạt `PRAGMA integrity_check = ok` trong `0.02s`; store JS giữ đúng `80` phần tử (`Vitest` 3/3 PASS) | **PASS** | Không có | Không | Không cần |
| **9. Kiểm thử Hiệu năng & Đóng mở Giao diện `v0.3.0` Chế độ A (`< 100 MB`) / Chế độ B (`< 200 MB`)** (`benchmarks/run_benchmarks.ps1`) | Chạy bản cài đặt Release `v0.3.0` trên Windows 10 Build 19045 (`Core i5-9400F`), đo toàn bộ cây tiến trình kèm `Iroh` P2P | Mode A đang thoại `< 100 MB`; Mode B mở giao diện chính + đang thoại `< 200 MB` Private RAM; không rò rỉ RAM | Mode A đang thoại: **`4.44 MB` Private WS** (`23.71 MB` Total WS, 0 WebView2, drift `0.00 MB`); Mode B: **`75.74 MB`** (tĩnh) / **`72.95 MB`** (đang thoại); khởi động lạnh **`655 ms`** | **PASS** | Không có | Không | Không cần |
| **10. Kiểm thử Thực tế Đa Thiết bị Vật lý cho Video Call & Chia sẻ Màn hình 720p–4K + Mạng yếu** | Yêu cầu >= 2 máy tính vật lý độc lập khác mạng ISP có camera và màn hình | Đánh giá tốc độ khung hình thực tế qua Internet và khả năng chuyển tiếp APAC Relay khi mạng CGNAT hai đầu | Đã xác minh ở mức giao thức 2 nút `Iroh` độc lập; chưa đo benchmark FPS/GPU trên >= 2 máy tính vật lý khác nhau | **CHƯA ĐO ĐA MÁY** | Trên Windows 10 Build `19045` (`< 20348`), HĐH chỉ hỗ trợ System-wide Audio Loopback | Thấp / Giới hạn HĐH | Mời bạn bè cài `Oncord_0.3.0_x64-setup.exe` trên máy thứ hai để trải nghiệm thực tế ngay trên Cloud 24/7 |
