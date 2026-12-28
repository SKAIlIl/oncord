# CÔNG NGHỆ SỬ DỤNG & GIẤY PHÉP (`TECH_STACK.md`)

## 1. Bảng Quyết định Công nghệ theo 10 Tiêu chí Kỹ thuật

| Tầng hệ thống | Công nghệ lựa chọn | Phiên bản | Giấy phép | Lý do lựa chọn (RAM, CPU/GPU, Độ trễ, Khởi động, Mở rộng) |
| :--- | :--- | :--- | :--- | :--- |
| **Desktop Core** | **Rust + Tauri v2** (`tray-icon`, `global-shortcut`, `updater`) | Rust `1.101` / Tauri `2.2` | MIT / Apache-2.0 | Cho phép hủy hoàn toàn WebView2 ở Mode A (`< 100 MB` RAM), khởi động lạnh nhanh, truy cập trực tiếp Win32 API & Registry. |
| **Frontend UI** | **SolidJS + TypeScript + Vite + Native CSS Tokens** | Solid `1.9` / Vite `6` | MIT | Biên dịch ra thao tác DOM tinh gọn không qua Virtual DOM; tổng bundle UI ban đầu chỉ **~30 KB gzipped**; đổi theme 0 MB runtime. |
| **Thu/Phát Âm thanh** | **`cpal` (Windows WASAPI)** | `0.15` | Apache-2.0 | Giao tiếp trực tiếp Windows Audio Session API độ trễ thấp, tự động phát hiện ngắt thiết bị để mở lại luồng nóng (hot-swap). |
| **Khử nhiễu & VAD** | **`nnnoiseless` (Pure-Rust RNNoise)** | `0.5` | ISC / BSD-3-Clause | Triển khai mạng nơ-ron hồi quy RNNoise 48 kHz bằng 100% safe Rust (`< 1 MB` RAM, `< 1%` CPU), cung cấp đồng thời khử ồn và xác suất giọng nói VAD. |
| **Codec Thoại** | **`libopus` (Liên kết tĩnh `static`)** | `1.6.1` | BSD-3-Clause | Chuẩn công nghiệp cho thoại thời gian thực (16/32/64 kbps), tích hợp sẵn In-Band FEC, Packet Loss Concealment (PLC) và DTX; liên kết tĩnh nên máy người dùng không cần cài thêm DLL. |
| **Mã hóa Gói Thoại** | **`chacha20poly1305` (AEAD 256-bit)** | `0.10` | Apache-2.0 / MIT | Tốc độ mã hóa cực nhanh ngay cả trên CPU không có tập lệnh AES-NI, chống giả mạo và chống phát lại (anti-replay). |
| **Video & Screen-Share SFU** | **`webrtc-rs` (Server) + Chromium Hardware WebRTC (Client)** | `0.11` | MIT / Apache-2.0 | Tận dụng bộ mã hóa phần cứng GPU (NVENC / QuickSync / AMF) sẵn có của Edge WebView2 trên Windows 10/11 cho 480p–4K mà không làm phình bộ cài thêm 150 MB. |
| **Backend API & WS** | **Rust `Axum` + `Tokio`** | Axum `0.7` / Tokio `1.40` | MIT | Modular Monolith bất đồng bộ, hàng đợi WebSocket giới hạn cứng (`mpsc(256)`), mức tiêu thụ RAM máy chủ cực thấp. |
| **Xác thực & Băm** | **`argon2` (Argon2id) + `hmac`/`sha2` (JWT HS256)** | `0.5` / `0.12` | MIT / Apache-2.0 | Chuẩn OWASP chống tấn công vét cạn bằng GPU; Refresh Token lưu dưới dạng băm SHA-256 có xoay vòng và thu hồi tức thời. |
| **Cơ sở dữ liệu** | **SQLite 3 (`rusqlite` bundled WAL + FTS5)** & Schema **PostgreSQL 16** | SQLite `3.52` | MIT / Public Domain | Chạy cục bộ ngay trên máy không cần Docker; FTS5 hỗ trợ tìm kiếm toàn văn tốc độ cao; giới hạn bộ đệm trang (`cache_size`) chặt chẽ. |
| **Đóng gói & Cập nhật** | **NSIS 3.11 + `tauri-plugin-updater`** | NSIS `3.11` | zlib/libpng | Đóng gói 1 tệp `setup.exe` duy nhất, tự động kiểm tra và tải WebView2 Runtime cho người dùng cuối, hỗ trợ cập nhật tự động xác thực chữ ký. |

---

## 2. Kiểm tra Bản quyền Codec & Thư viện (Mục 21.11)

- **Opus (`BSD-3-Clause`)**, **VP8/VP9/AV1** (sử dụng qua hệ thống WebView2 bản quyền có sẵn trên Windows 10/11): Hoàn toàn hợp lệ cho phân phối ứng dụng thương mại và mã nguồn mở.
- Toàn bộ crate Rust (`MIT`, `Apache-2.0`, `BSD-3-Clause`, `ISC`) không chứa bất kỳ thư viện GPL/AGPL lây nhiễm nào.
- Không sử dụng bất kỳ nhãn hiệu, biểu tượng, âm thanh hay tài sản độc quyền nào của Discord.
