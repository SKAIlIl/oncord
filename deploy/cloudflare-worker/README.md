# Oncord Free Serverless Signaling (Cloudflare Workers + D1 — 0đ/tháng)

Dịch vụ này giúp **bỏ hoàn toàn việc gõ tay địa chỉ IP / Radmin VPN** bằng cách cấp phát:
- **Danh bạ Node ID theo `username`** (`POST /api/v1/nodes/register`, `GET /api/v1/nodes/by-username/:username`).
- **Mã mời phòng ngắn gọn (`ONCORD-XXXX`)** (`POST /api/v1/invites`, `GET /api/v1/invites/:code`).

Cloudflare Workers gói miễn phí hỗ trợ **100.000 request/ngày**, không yêu cầu thẻ tín dụng.

## 3 Bước Triển khai Miễn phí

```bash
cd deploy/cloudflare-worker

# 1. Đăng nhập tài khoản Cloudflare miễn phí
npx wrangler login

# 2. Tạo cơ sở dữ liệu D1 miễn phí (copy database_id in ra rồi dán vào wrangler.toml)
npx wrangler d1 create oncord-signaling-db
npx wrangler d1 execute oncord-signaling-db --file=./schema.sql --remote

# 3. Triển khai lên mạng toàn cầu của Cloudflare
npx wrangler deploy
```

Sau khi triển khai, bạn sẽ nhận URL dạng `https://oncord-signaling.<ten-ban>.workers.dev` để dùng làm trạm danh bạ chung cho mọi người dùng Oncord.
