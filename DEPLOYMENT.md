# HƯỚNG DẪN ĐÓNG GÓI, CÀI ĐẶT & TRIỂN KHAI (`DEPLOYMENT.md`)

## 1. Triển khai & Cài đặt Ứng dụng Desktop (Windows 10 / Windows 11 64-bit)

### 1.1. Cài đặt dành cho Người dùng cuối
1. Chạy tệp bộ cài đặt **`dist-installer\Oncord_0.1.0_x64-setup.exe`**.
2. **Tự động kiểm tra & cài đặt thành phần phụ thuộc:** Bộ cài NSIS tự động kiểm tra Registry Windows để xác minh `Microsoft Edge WebView2 Runtime`. Nếu máy người dùng chưa có, bộ cài tự động tải và cài đặt nền bản Evergreen chính thức từ Microsoft mà người dùng không phải thao tác thủ công.
3. Ứng dụng được cài vào `%LOCALAPPDATA%\Programs\Oncord\` (không đòi quyền Admin UAC), bao gồm:
   - `oncord-desktop.exe`: Ứng dụng Desktop Oncord (đã liên kết tĩnh `libopus 1.6.1`, `RNNoise` và `SQLite 3`).
   - `oncord-server.exe`: Máy chủ cục bộ & SFU đi kèm (tự động khởi chạy nền nếu người dùng kết nối vào `http://127.0.0.1:9550`).
   - Lối tắt trên **Start Menu**, **Desktop** và trình gỡ cài đặt chuẩn trong **Windows Installed Apps (`Uninstall.exe`)**.

### 1.2. Quy trình Xây dựng lại Bản Release từ Mã nguồn
```powershell
$env:PATH = "$env:USERPROFILE\.cargo\bin;C:\msys64\ucrt64\bin;$env:PATH"
$env:CARGO_TARGET_DIR = "$env:LOCALAPPDATA\Oncord-Build\target"

# 1. Build giao diện SolidJS Production
cd apps\desktop
& "C:\Program Files\nodejs\npm.cmd" install
& "C:\Program Files\nodejs\npm.cmd" run build
cd ..\..

# 2. Build nhị phân Rust Release (LTO + Strip Symbols)
cargo build --release -p oncord-server -p oncord-desktop

# 3. Đóng gói bộ cài đặt Windows Setup (.exe) kèm mã băm SHA-256
powershell -ExecutionPolicy Bypass -File scripts\build_windows_installer.ps1 -Version "0.1.0"
```

### 1.3. Quy trình Phát hành Bản Cập nhật Tự động (Auto-Update cho toàn bộ người dùng)
Khi bạn nâng phiên bản (ví dụ lên `0.2.0`), build bộ cài mới rồi chạy lệnh:
```powershell
powershell -ExecutionPolicy Bypass -File scripts\publish_update.ps1 `
    -Version "0.2.0" `
    -InstallerPath ".\dist-installer\Oncord_0.2.0_x64-setup.exe" `
    -DownloadUrl "https://ten-mien-cua-ban/releases/Oncord_0.2.0_x64-setup.exe" `
    -Notes "Tối ưu chia sẻ màn hình & giảm thêm mức sử dụng RAM"
```
- Máy chủ lưu ngay vào bảng `app_releases`, cập nhật endpoint `/api/v1/updates/latest.json` (chuẩn `tauri-plugin-updater`) **và phát sự kiện `system_update_available` trực tiếp qua WebSocket** để mọi người dùng đang mở Oncord nhận được thanh thông báo **"Cập nhật ngay"** tức thời.

### 1.4. Ký số Ứng dụng (Code Signing cho Phân phối Công khai)
- **Ký gói Auto-Updater (Ed25519):** Khóa công khai đã cấu hình trong `apps/desktop/src-tauri/tauri.conf.json`, khóa bí mật lưu an toàn ngoài repo tại `%LOCALAPPDATA%\Oncord\keys\`.
- **Ký Authenticode Windows (tránh cảnh báo SmartScreen khi phát hành rộng rãi trên Internet):** Sử dụng chứng thư OV/EV Code Signing hoặc Azure Trusted Signing với `signtool.exe sign /fd SHA256 /tr http://timestamp.digicert.com /td SHA256 Oncord_0.1.0_x64-setup.exe`.

---

## 2. Triển khai Máy chủ Cộng đồng Trên Cloud / VPS (Production)

### 2.1. Yêu cầu Hạ tầng & Cổng mạng
- **1 VPS Linux (Ubuntu 22.04/24.04 hoặc Debian 12)** từ `1 vCPU / 1 GB RAM` trở lên có địa chỉ IPv4 Public và tên miền (ví dụ `chat.tenmien.vn`).
- Mở tường lửa:
  - `80/tcp`, `443/tcp`: HTTPS REST API & WSS WebSocket qua Caddy (tự động cấp chứng chỉ Let's Encrypt TLS).
  - `9555/udp`: Luồng thoại mã hóa độ trễ thấp `VoiceUdpSfu`.
  - `3478/udp`, `3478/tcp`, `5349/tcp` (và dải port UDP relay `49152-65535/udp`): Máy chủ `coturn` STUN/TURN giúp gọi Video/Chia sẻ màn hình xuyên tường lửa doanh nghiệp và mạng di động 4G/5G Symmetric NAT.

### 2.2. Các bước Khởi chạy bằng Docker Compose
1. Di chuyển vào thư mục `deploy/` và tạo tệp `.env` (tuyệt đối không commit `.env` lên git):
   ```env
   ONCORD_DOMAIN=chat.tenmien.vn
   ONCORD_PUBLIC_HOST=chat.tenmien.vn
   POSTGRES_PASSWORD=<chuoi_ngau_nhien_32_ky_tu>
   ONCORD_JWT_SECRET=<chuoi_ngau_nhien_48_ky_tu>
   ONCORD_ADMIN_RELEASE_TOKEN=<chuoi_ngau_nhien_48_ky_tu>
   ONCORD_TURN_SECRET=<chuoi_ngau_nhien_32_ky_tu>
   ```
2. Khởi chạy toàn bộ cụm dịch vụ (`oncord-server` + `PostgreSQL 16` + `coturn` + `Caddy TLS`):
   ```bash
   docker compose up -d --build
   ```
3. Kiểm tra trạng thái hoạt động: `curl https://chat.tenmien.vn/healthz`.

### 2.3. Sao lưu, Cập nhật & Khôi phục Thảm họa (Rollback)
- **Sao lưu tự động:**
  - Chế độ Local/Standalone SQLite: Chạy định kỳ `scripts/backup_database.ps1` (Task Scheduler mỗi ngày) để tạo bản chụp nguyên tử `VACUUM INTO` kèm mã kiểm chứng `SHA-256`.
  - Chế độ Cloud PostgreSQL: `docker compose exec postgres pg_dump -U oncord -Fc oncord > backup_$(date +%F).dump`.
- **Khôi phục khi nâng cấp lỗi (Rollback):**
  1. Dừng bản mới: `docker compose down` (hoặc dừng tiến trình `oncord-server`).
  2. Khôi phục tệp cơ sở dữ liệu từ bản sao lưu đã xác minh `PRAGMA integrity_check` / `pg_restore`.
  3. Chạy lại image / binary phiên bản ổn định liền trước và kiểm tra `/healthz`.
