# THIẾT KẾ BẢO MẬT & KIỂM SOÁT LẠM DỤNG (`SECURITY.md`)

## 1. Xác thực, Quản lý Phiên & Khôi phục Tài khoản

1. **Băm mật khẩu chuẩn OWASP (`Argon2id`):**
   - Toàn bộ mật khẩu và mã khôi phục tài khoản một lần (`ONC-XXXXX-...`) được băm bằng thuật toán `Argon2id` (`v=19`, bộ nhớ `19 MiB`, `t=2`, `p=1`) với muối ngẫu nhiên (`OsRng`) riêng biệt cho từng bản ghi.
2. **Cơ chế Cặp Token Xoay vòng (Access JWT + Opaque Refresh Token):**
   - `access_token`: Ký bằng `HMAC-SHA256` (`256-bit` secret) có thời hạn ngắn (`3600 giây`), đính kèm `sid` (`auth_session_id`). Mọi yêu cầu REST và nâng cấp WebSocket đều kiểm tra trạng thái phiên trong bảng `auth_sessions` để đảm bảo phiên bị đăng xuất/thu hồi sẽ mất hiệu lực tức thì.
   - `refresh_token`: Chuỗi ngẫu nhiên mật mã `256-bit`, **chỉ lưu bản băm `SHA-256` trong cơ sở dữ liệu**. Mỗi lần gọi `/api/v1/auth/refresh`, phiên cũ bị đánh dấu `revoked_at` và cấp cặp token mới (Refresh Token Rotation).
3. **Khôi phục Tài khoản An toàn:**
   - Khi đăng ký, người dùng nhận một mã khôi phục dự phòng có entropy cao (`80-bit` hex). Khi sử dụng `/api/v1/auth/recover`, toàn bộ phiên đăng nhập cũ trên mọi thiết bị bị thu hồi ngay lập tức và hệ thống cấp mã khôi phục mới.

---

## 2. Phân quyền Máy chủ (Server-Side 64-bit RBAC)

- **Tuyệt đối không dựa vào việc ẩn nút trên giao diện:** Mọi thao tác đọc danh sách kênh, đọc lịch sử, tìm kiếm tin nhắn FTS5, gửi/sửa/xóa tin nhắn, tải tệp đính kèm, tạo vai trò, vào phòng thoại, bật video/chia sẻ màn hình đều đi qua bộ kiểm tra quyền phía máy chủ (`crates/oncord-server/src/rbac.rs`).
- **Chống leo thang đặc quyền (Anti-Privilege Escalation):** Thành viên có quyền `MANAGE_ROLES` nhưng không phải `ADMINISTRATOR` bị máy chủ chặn cứng nếu cố tình tạo hoặc chỉnh sửa một vai trò chứa bit quyền mà bản thân họ không sở hữu.

---

## 3. Bảo mật Truyền thông Thời gian thực (Voice, Video & STUN/TURN)

- **Kênh Thoại Native (`VoiceUdpSfu`):** Mỗi khi tham gia phòng thoại, máy chủ sinh khóa phiên ngẫu nhiên `256-bit` riêng cho từng thành viên và gửi qua kết nối WebSocket đã xác thực. Mọi gói âm thanh Opus đều được mã hóa và xác thực toàn vẹn bằng **`ChaCha20-Poly1305` (AEAD)** kèm cửa sổ chống phát lại gói tin cũ (`highest_seq` anti-replay).
- **Kênh Video & Chia sẻ màn hình (`VideoWebrtcSfu`):** Mã hóa chuẩn tầng truyền tải **`DTLS-SRTP`** của WebRTC.
- **Bảo vệ Hạ tầng Relay (`coturn`):**
  - Máy khách không bao giờ nhận khóa bí mật tĩnh của máy chủ TURN; Backend chỉ cấp thông tin đăng nhập tạm thời (`HMAC-SHA1` có thời hạn TTL) qua `/api/v1/rtc/config`.
  - Cấu hình `deploy/turnserver.conf` chặn toàn bộ dải IP nội bộ (`127.0.0.0/8`, `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`, `169.254.0.0/16`) để phòng chống tấn công **TURN SSRF**.
- **Minh bạch về Mã hóa Đầu cuối (E2EE):** Oncord bảo mật toàn diện đường truyền (`HTTPS/WSS` + `DTLS-SRTP` + `ChaCha20-Poly1305`), nhưng **không tuyên bố có mã hóa đầu cuối (E2EE)** do máy chủ SFU định tuyến gói media và máy chủ lưu trữ văn bản tin nhắn để hỗ trợ tìm kiếm toàn văn FTS5 cùng đồng bộ lịch sử.

---

## 4. Chống Lạm dụng, An toàn Tệp đính kèm & Quản lý Bí mật

- **Giới hạn tần suất (Rate Limiting):** Bộ giới hạn cửa sổ trượt có thu gom rác tự động (`RateLimiter` tại `security.rs`) áp dụng riêng cho đăng ký, đăng nhập, khôi phục mật khẩu, gửi tin nhắn và tải tệp.
- **An toàn Tệp đính kèm & Chống XSS:**
  - Làm sạch tên tệp (`sanitize_filename` loại bỏ `../`, `\`, ký tự điều khiển).
  - Giới hạn kích thước mặc định nhỏ gọn (`4 MB` qua `DefaultBodyLimit` và kiểm tra luồng đọc).
  - Ép header `Content-Disposition: attachment` và `Content-Type: application/octet-stream` đối với mọi định dạng không phải ảnh raster tĩnh (chặn hoàn toàn thực thi mã độc HTML/SVG/JS).
  - Cấu hình **Content Security Policy (CSP)** chặt chẽ trên cả `index.html` và `tauri.conf.json`.
- **Quản lý Bí mật & Ghi Log:**
  - **Không có bất kỳ mật khẩu hay khóa bí mật nào bị hardcode trong mã nguồn.** Khóa ký JWT, khóa phát hành bản cập nhật (`%LOCALAPPDATA%\Oncord\server\`) và khóa riêng ký Ed25519 Auto-Updater (`%LOCALAPPDATA%\Oncord\keys\`) đều được sinh ngẫu nhiên ngoài repository hoặc đọc từ biến môi trường.
  - Hệ thống `tracing` chỉ ghi `user_id`, mã thao tác và thông số kỹ thuật; không ghi nội dung tin nhắn riêng tư, âm thanh, video hay chuỗi token.
