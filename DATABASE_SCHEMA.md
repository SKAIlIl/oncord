# THIẾT KẾ CƠ SỞ DỮ LIỆU & CHIẾN LƯỢC LƯU TRỮ (`DATABASE_SCHEMA.md`)

## 1. Kiến trúc Hai Tầng Cơ sở dữ liệu Đã Cài đặt Cục bộ

Theo định hướng tối ưu dung lượng đĩa và RAM (*chỉ lưu bền vững tin nhắn văn bản và siêu dữ liệu cộng đồng có dung lượng nhỏ, không ghi lưu luồng video/âm thanh*), hệ thống cài đặt sẵn 2 cơ sở dữ liệu SQLite ở chế độ **WAL (Write-Ahead Logging)** tại `%LOCALAPPDATA%\Oncord\`:

1. **Cơ sở dữ liệu Máy chủ (`%LOCALAPPDATA%\Oncord\server\oncord.db`)**:
   - Migration gốc: `crates/oncord-server/migrations/0001_init_sqlite.sql` (kèm bản tương đương cho Cloud Production tại `crates/oncord-server/migrations/0001_init_postgres.sql`).
   - Cấu hình bộ nhớ: `PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON; PRAGMA cache_size = -2048;` (~2 MB bộ đệm trang cho mỗi kết nối).
2. **Kho Tin nhắn Văn bản Cục bộ Client (`%LOCALAPPDATA%\Oncord\client\local_messages.db`)**:
   - Migration gốc: `apps/desktop/src-tauri/migrations/0001_client_local_vault.sql`.
   - Cấu hình bộ nhớ siêu chặt: `PRAGMA cache_size = -1024; PRAGMA temp_store = FILE;` (**giới hạn tối đa ~1 MB RAM**).
   - Tự động cắt tỉa vòng tròn (FIFO cap `2.500` tin nhắn văn bản gần nhất) giúp dung lượng file trên ổ đĩa máy người dùng luôn nhỏ gọn dưới vài MB, trong khi giao diện hiển thị tức thì (`< 1 ms`) trước khi đồng bộ trang mới từ máy chủ.

---

## 2. Danh mục Bảng Quan hệ Chính

- **`users`**: Định danh `id` (`ULID` 26 ký tự sắp xếp theo thời gian), `username` (duy nhất, không phân biệt hoa thường), `email`, `display_name`, `password_hash` (`Argon2id`), `recovery_code_hash` (`Argon2id`), `status_pref`, `custom_status`, `allow_dms_from_strangers`.
  - *Nguyên tắc đồng bộ Presence:* Trường `status_pref` chỉ lưu tùy chọn ưu tiên (`online | idle | dnd`). Trạng thái trực tuyến thực tế được quyết định hoàn toàn từ bộ nhớ phiên WebSocket đang sống (`AppState.presence`), không bao giờ báo "Online ảo" từ DB.
- **`auth_sessions`**: Quản lý phiên đăng nhập theo thiết bị (`refresh_token_hash` SHA-256, `expires_at`, `revoked_at`). Hỗ trợ xoay vòng Refresh Token và thu hồi toàn bộ phiên khi khôi phục mật khẩu.
- **`relationships`**: Quản lý danh bạ xã hội với khóa chính kép `(user_id, target_id)` và trạng thái `pending_incoming | pending_outgoing | friend | blocked`.
- **`guilds`, `categories`, `channels`, `dm_participants`**:
  - `channels.kind` hỗ trợ `text`, `voice`, `meeting_video`, `dm`, `group_dm`.
  - `channels.is_private`, `bitrate_kbps`, `user_limit`.
- **`roles`, `guild_members`, `member_roles`, `channel_overwrites`**:
  - Lưu trữ mặt nạ quyền 64-bit (`permissions_bits`, `allow_bits`, `deny_bits`) thực thi tại `crates/oncord-server/src/rbac.rs`.
- **`messages`, `message_mentions`, `attachments`, `messages_fts`**:
  - Khóa chính `messages.id` là `ULID` kết hợp chỉ mục `(channel_id, id DESC)` giúp phân trang con trỏ (`WHERE channel_id = ?1 AND id < ?2 ORDER BY id DESC LIMIT ?3`) đạt độ phức tạp `O(log N)` mà không bao giờ quét toàn bảng.
  - Bảng ảo `messages_fts` (`FTS5`) tự động đồng bộ qua 3 trigger `AFTER INSERT / UPDATE / DELETE`, phục vụ tìm kiếm tin nhắn tức thời có kiểm tra quyền `VIEW_CHANNEL`.
- **`read_states`**: Lưu `last_read_message_id` và `mention_count` cho từng `(user_id, channel_id)`.
- **`audit_logs`**: Ghi nhật ký các thao tác nhạy cảm (tạo máy chủ, chuyển quyền sở hữu, quản trị) mà không lưu bất kỳ mật khẩu hay token nào.
- **`app_releases`**: Lưu trữ danh mục phiên bản phát hành (`version`, `platform`, `download_url`, `signature`, `sha256`, `mandatory`) phục vụ hệ thống **Auto-Update** của Oncord.

---

## 3. Quy trình Migration & Sao lưu (Hot Backup)

- **Khởi tạo / Cập nhật Schema cục bộ:** Tự động thực thi khi `oncord-server` khởi động hoặc chạy trực tiếp qua `powershell -ExecutionPolicy Bypass -File scripts/setup_local_database.ps1`.
- **Sao lưu nóng không gián đoạn dịch vụ:** Chạy `powershell -ExecutionPolicy Bypass -File scripts/backup_database.ps1` (sử dụng `VACUUM INTO` nguyên tử của SQLite kèm kiểm tra `PRAGMA integrity_check` và mã băm `SHA-256`).
