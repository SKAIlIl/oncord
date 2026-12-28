# ĐẶC TẢ GIAO THỨC API & WEBSOCKET (`API_SPECIFICATION.md`)

Mặc định máy chủ cục bộ lắng nghe tại:
- **REST & WebSocket Gateway:** `http://127.0.0.1:9550` (`ws://127.0.0.1:9550/ws?token=<access_jwt>`)
- **Native Encrypted Voice UDP SFU:** `0.0.0.0:9555/udp`

Mọi endpoint cần xác thực đều yêu cầu header `Authorization: Bearer <access_token>`. Định dạng lỗi thống nhất:
```json
{
  "error": {
    "code": "forbidden",
    "message": "Máy chủ từ chối thao tác do tài khoản thiếu quyền trên kênh này."
  }
}
```

---

## 1. Xác thực & Người dùng

| Phương thức & Đường dẫn | Xác thực | Chức năng |
| :--- | :---: | :--- |
| `POST /api/v1/auth/register` | Công khai | Đăng ký tài khoản, trả về cặp `access_token`, `refresh_token` và `recovery_code` một lần. |
| `POST /api/v1/auth/login` | Công khai | Đăng nhập bằng `username` hoặc `email` (có giới hạn tần suất chống brute-force). |
| `POST /api/v1/auth/refresh` | Công khai | Xoay vòng `refresh_token` cũ sang phiên mới và cấp `access_token` mới. |
| `POST /api/v1/auth/logout` | Bearer | Thu hồi phiên đăng nhập hiện tại ngay lập tức trong `auth_sessions`. |
| `POST /api/v1/auth/recover` | Công khai | Đặt lại mật khẩu bằng `recovery_code`, tự động thu hồi mọi phiên cũ và cấp mã khôi phục mới. |
| `GET / PATCH /api/v1/users/me` | Bearer | Xem hoặc cập nhật tên hiển thị, trạng thái ưu tiên, dòng trạng thái và quyền nhận DM từ người lạ. |
| `GET /api/v1/users/search?q=` | Bearer | Tìm kiếm người dùng theo `username` hoặc `display_name` (tối đa 20 kết quả). |

---

## 2. Máy chủ Cộng đồng (Guilds), Kênh, Vai trò & Phân quyền

| Phương thức & Đường dẫn | Quyền yêu cầu phía Server | Chức năng |
| :--- | :--- | :--- |
| `GET / POST /api/v1/guilds` | Đã đăng nhập | Liệt kê máy chủ đang tham gia hoặc tạo máy chủ mới (kèm vai trò `@everyone` và kênh mặc định). |
| `GET /api/v1/guilds/:guild_id` | Là thành viên | Lấy chi tiết máy chủ; chỉ trả về các kênh thành viên thực sự có quyền `VIEW_CHANNEL`. |
| `PATCH /api/v1/guilds/:guild_id` | `MANAGE_GUILD` | Đổi tên, mô tả, ảnh biểu tượng máy chủ. |
| `DELETE /api/v1/guilds/:guild_id` | Chủ sở hữu + Khớp tên xác nhận | Xóa an toàn toàn bộ máy chủ. |
| `POST /api/v1/guilds/:guild_id/transfer-ownership` | Chủ sở hữu | Chuyển quyền sở hữu máy chủ cho thành viên khác. |
| `POST /api/v1/guilds/:guild_id/leave` | Là thành viên (khác Owner) | Rời khỏi máy chủ. |
| `POST /api/v1/guilds/:guild_id/invites` | `CREATE_INVITE` | Tạo mã mời có giới hạn số lượt và thời hạn hết hạn. |
| `POST /api/v1/invites/:code/join` | Đã đăng nhập | Tham gia máy chủ bằng mã mời hợp lệ. |
| `POST /api/v1/guilds/:guild_id/categories` | `MANAGE_CHANNELS` | Tạo danh mục nhóm kênh. |
| `POST /api/v1/guilds/:guild_id/channels` | `MANAGE_CHANNELS` | Tạo kênh `text`, `voice`, `meeting_video` (hỗ trợ kênh riêng tư `is_private` + danh sách vai trò). |
| `PATCH / DELETE /api/v1/channels/:channel_id` | `MANAGE_CHANNELS` | Đổi tên, chủ đề, vị trí, bitrate phòng thoại hoặc xóa kênh. |
| `PUT /api/v1/channels/:channel_id/overwrites` | `MANAGE_ROLES` | Ghi đè quyền `allow_bits` / `deny_bits` cho từng vai trò hoặc thành viên trên kênh. |
| `POST / PATCH /api/v1/guilds/:guild_id/roles` | `MANAGE_ROLES` (chống tự nâng quyền) | Tạo hoặc cập nhật vai trò (server chặn cấp quyền cao hơn quyền người gọi đang sở hữu). |
| `PUT /api/v1/guilds/:guild_id/members/:uid/roles` | `MANAGE_ROLES` | Gán danh sách vai trò cho thành viên. |
| `DELETE /api/v1/guilds/:guild_id/members/:uid` | `KICK_MEMBERS` | Trục xuất thành viên và ngắt ngay phiên thoại của họ. |
| `POST /api/v1/guilds/:guild_id/members/:uid/voice-moderation` | `MUTE_MEMBERS` / `MOVE_MEMBERS` | Khóa mic từ phía máy chủ SFU hoặc chuyển phòng thoại. |

---

## 3. Nhắn tin, Tìm kiếm FTS5, Bạn bè & Hệ thống

- `GET /api/v1/channels/:channel_id/messages?before=<ulid>&limit=40`: Phân trang con trỏ tin nhắn.
- `POST /api/v1/channels/:channel_id/messages`: Gửi tin nhắn mới (hỗ trợ `reply_to_id`, tự trích xuất `@username` mentions, giới hạn tần suất 20 tin / 10 giây).
- `PATCH / DELETE /api/v1/channels/:channel_id/messages/:message_id`: Chỉnh sửa (chỉ tác giả) hoặc xóa tin nhắn (tác giả hoặc người có `MANAGE_MESSAGES`; tự thu hồi tệp đính kèm trên đĩa).
- `POST /api/v1/channels/:channel_id/attachments` & `GET /api/v1/attachments/:id/:name`: Đính kèm tệp nhỏ có giới hạn dung lượng (mặc định 4 MB) và trả tệp với `Content-Disposition` an toàn chống thực thi mã độc XSS.
- `GET /api/v1/messages/search?q=<tu_khoa>&guild_id=<id>`: Tìm kiếm toàn văn FTS5 có lọc nghiêm ngặt theo quyền `VIEW_CHANNEL`.
- `GET / POST /api/v1/relationships`, `POST .../accept`, `POST .../block`, `DELETE .../:target_id`: Quản lý bạn bè & chặn người dùng.
- `GET / POST /api/v1/dms`: Tạo và liệt kê cuộc trò chuyện 1-1 hoặc nhóm (kiểm tra trạng thái chặn & quyền riêng tư).
- `GET /healthz`, `GET /api/v1/diagnostics`, `GET /api/v1/rtc/config`: Kiểm tra sức khỏe, thống kê máy chủ và lấy thông tin STUN/TURN tạm thời (HMAC).
- `GET /api/v1/updates/latest.json` & `POST /api/v1/updates/publish`: Cung cấp manifest chuẩn Tauri Updater và đẩy thông báo cập nhật tức thời qua WebSocket.

---

## 4. Khung Sự kiện WebSocket Thời gian thực (`/ws`)

Mọi khung JSON đều tuân theo cấu trúc `{"op": "<ten_su_kien>", "d": { ... }}`:
- **Client → Server (`ClientWsEvent`)**: `ping`, `update_presence`, `typing_start`, `ack_channel_read`, `voice_join`, `voice_leave`, `voice_update_state`, `rtc_offer`, `rtc_answer`, `rtc_ice_candidate`, `set_video_subscription`, `report_connection_stats`.
- **Server → Client (`ServerWsEvent`)**: `ready`, `pong`, `presence_updated`, `typing_started`, `message_created`, `message_updated`, `message_deleted`, `read_state_updated`, `guild_updated`, `guild_deleted`, `channel_created`, `channel_updated`, `channel_deleted`, `role_upserted`, `member_upserted`, `member_removed`, `relationship_updated`, `dm_channel_created`, `voice_session_ready`, `voice_room_snapshot`, `voice_state_changed`, `voice_participant_left`, `force_voice_moderation`, `rtc_answer`, `rtc_renegotiate_offer`, `rtc_ice_candidate`, `system_update_available`, `error`.
