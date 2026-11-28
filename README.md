# DevHub

App desktop local để quản lý **toàn bộ hạ tầng của nhiều dự án**: SSH/VPS, Cloudflare, domain, hosting, database, tài khoản, API key, biến môi trường, lệnh deploy… và cho **AI agent** (Claude Code, Codex, Gemini, Cursor…) làm việc trên đúng dự án, đúng tài khoản mà không lộ secret.

Tauri 2 + Rust + React. Dữ liệu chỉ nằm trên máy, mã hóa toàn bộ.

## Chạy

Double-click **`start.cmd`** (hoặc shortcut **DevHub** trên Desktop / Start Menu sau lần chạy đầu). Script sẽ:

1. Build bản release nếu chưa có hoặc source đã thay đổi.
2. Cài vào `%LOCALAPPDATA%\Programs\DevHub\DevHub.exe` (nếu DevHub đang mở bản cũ thì đóng để cập nhật).
3. Tạo shortcut Desktop + Start Menu.
4. Mở app (đang mở rồi thì chỉ đưa cửa sổ lên trước).

```powershell
.\start.cmd               # mở app
.\start.cmd -Rebuild      # ép build lại
.\start.cmd -Dev          # chế độ dev (hot reload)
.\start.cmd -Autostart    # tự chạy cùng Windows   (-NoAutostart để bỏ)
pnpm tauri build          # build installer NSIS
```

## Tổ chức dữ liệu (đa lớp)

```
Nhóm / Workspace (Cá nhân, Khách hàng A…)
└── Dự án (Acme, Portal…)  ── repo local, quyền agent, hướng dẫn cho agent
    └── Layer (Frontend, Backend, Hosting, Domain, DevOps, Database, Accounts…)
        └── Tài nguyên: SSH · Cloudflare · Domain · Tài khoản · Server · Database
                        API key · Biến môi trường · Lệnh/Script · Git repo · Link · Ghi chú
```

- Một tài nguyên có thể **chia sẻ** sang nhiều dự án (VD 1 tài khoản Cloudflare dùng cho 3 dự án).
- Field bất kỳ có thể đánh dấu **bí mật** (khóa vàng): chỉ hiện khi bấm, copy tự xóa khỏi clipboard, không vào lịch sử clipboard Windows, không bao giờ gửi cho agent trừ khi bạn duyệt.

## Thao tác nhanh

| Phím | Việc |
| --- | --- |
| `Ctrl+Shift+Space` (toàn cục) | Mở DevHub + ô tìm nhanh từ bất kỳ đâu |
| `Ctrl+K` | Tìm dự án / server / domain / tài khoản. `Enter` = hành động chính (SSH, mở + copy mật khẩu, chạy lệnh) |
| `Shift+Enter` trên dự án | Đặt dự án **active** cho agent |
| `Ctrl+T` trong ô tìm | Mở terminal của dự án |
| `Ctrl+J` | Bảng output lệnh |
| `Ctrl+L` | Khóa vault |

- **Terminal dự án**: PowerShell mở trong thư mục repo, đã nạp sẵn env của dự án (`CLOUDFLARE_API_TOKEN`, `CLOUDFLARE_ACCOUNT_ID`, biến từ item “Biến môi trường”…). Chạy `npx wrangler deploy` là đúng tài khoản, không lo cache account của wrangler.
- **SSH 1 click**: mở terminal `ssh` với key/port/jump host. Nếu dùng mật khẩu, mật khẩu được copy sẵn để dán.
- **Chạy lệnh trên server**: output hiện trực tiếp trong app.
- **Cloudflare**: xem zones, sửa / thêm / xóa DNS record, purge cache, xem Workers & Pages.
- **Theo dõi hạn**: domain (RDAP), SSL certificate, HTTP uptime, và các ngày hết hạn nhập tay. Tự kiểm tra mỗi 12 giờ khi mở khóa.
- **TOTP 2FA**: lưu secret 2FA, bấm để lấy + copy mã.

## AI agent (MCP)

Khi app mở và vault đã mở khóa, DevHub chạy một bridge HTTP chỉ trên `127.0.0.1` (token ngẫu nhiên, đổi mỗi lần khởi động, chặn request từ trình duyệt). Script `agent/devhub-mcp.mjs` (không cần cài gì, chỉ cần Node) là MCP server nói chuyện với bridge.

Đăng ký 1 lần — lệnh chính xác (kèm đường dẫn) có sẵn trong trang **Agent** của app:

```powershell
claude mcp add devhub --scope user -- node "%APPDATA%\com.devhub.desktop\agent\devhub-mcp.mjs"
```

Tools agent nhận được:

| Tool | Việc |
| --- | --- |
| `devhub_context` | Briefing dự án: hướng dẫn của bạn, server, domain, Cloudflare, env (không có giá trị secret) |
| `devhub_list_projects` / `devhub_status` | Danh sách dự án, dự án active |
| `devhub_run` | Chạy PowerShell trong repo với env dự án được inject |
| `devhub_wrangler` | `npx wrangler …` với tài khoản Cloudflare của dự án |
| `devhub_ssh_exec` | Chạy lệnh trên server qua SSH key |
| `devhub_cloudflare_zones` / `_dns` | Đọc zones và DNS |
| `devhub_get_secret` | Lấy 1 giá trị secret — **luôn phải duyệt** |

**Chuyển dự án**: đặt dự án active trong app (nút ★ hoặc `Ctrl+K` → `Shift+Enter`); agent không truyền `project` sẽ tự làm việc với dự án đó. Agent cũng có thể truyền `project` theo tên.

**Quyền theo từng dự án**:

- `Tắt` — agent không thấy dự án.
- `Chỉ đọc` — chỉ đọc context.
- `Hỏi trước` (mặc định) — mỗi lệnh / SSH / secret bật hộp duyệt trong DevHub (có tùy chọn tự cho phép 10 phút – 2 giờ).
- `Tự động` — chạy lệnh & SSH không cần duyệt; secret vẫn phải duyệt.

Item có thể bật **“Ẩn với AI agent”**. Mọi hành động của agent được ghi vào nhật ký (mã hóa) ở trang Agent.

CLI cho script hoặc agent không hỗ trợ MCP:

```powershell
node devhub-mcp.mjs cli context
node devhub-mcp.mjs cli ssh "VPS production" "docker ps"
node devhub-mcp.mjs cli wrangler deploy --project "Acme Portal"
```

## Bảo mật

- Master password → Argon2id (64 MiB, 3 vòng) → khóa 256-bit. Mỗi bản ghi mã hóa riêng bằng XChaCha20-Poly1305, id bản ghi làm associated data. SQLite không chứa plaintext (trừ cấu hình cổng bridge).
- **Quên master password = mất dữ liệu.** Hãy xuất backup định kỳ (Cài đặt → Sao lưu; file backup vẫn được mã hóa).
- Tự khóa sau N phút không thao tác (mặc định 15). Khi khóa: xóa khóa khỏi RAM, từ chối mọi yêu cầu agent đang chờ, xóa file private key tạm.
- Private key dán vào vault được ghi ra file tạm trong `%APPDATA%\com.devhub.desktop\runtime\keys` khi cần dùng và bị xóa khi khóa / thoát app.
- Token bridge nằm trong `bridge.json` của thư mục dữ liệu — mọi tiến trình chạy dưới user Windows của bạn đọc được, nên lớp bảo vệ thực sự là quyền theo dự án + hộp duyệt.

## Dữ liệu

`%APPDATA%\com.devhub.desktop\` — `vault.db` (mã hóa), `bridge.json`, `agent\devhub-mcp.mjs`.
Biến `DEVHUB_DATA_DIR` cho phép chạy một vault riêng (VD để thử nghiệm).
