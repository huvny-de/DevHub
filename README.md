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
- **Import `~/.ssh/config`**: nút *Import SSH config* trong dự án đọc các `Host` (kể cả `Include`, `Host *`), lấy host / port / user / IdentityFile / ProxyJump thành SSH item. Jump host trỏ tới alias khác được đổi thành `user@host:port` để dùng được trên máy khác. Host đã có thì chỉ được cập nhật, không tạo trùng; không đọc nội dung private key.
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
| `devhub_run` | Chạy PowerShell trong repo với env dự án được inject; hỗ trợ `ssh_identity` và `identity_env` để cấp đường dẫn SSH key một lần |
| `devhub_wrangler` | `npx wrangler …` với tài khoản Cloudflare của dự án |
| `devhub_ssh_exec` | Chạy lệnh trên server qua SSH key |
| `devhub_cloudflare_zones` / `_dns` | Đọc zones và DNS |
| `devhub_get_secret` | Lấy 1 giá trị secret — phải duyệt (trừ dự án `Toàn quyền`) |
| `devhub_kinds` | Các loại tài nguyên và field chuẩn (để agent nhập đúng chỗ) |
| `devhub_save_item` | **Nhập liệu giùm**: tạo / sửa server, domain, tài khoản, API key, `.env`… |
| `devhub_delete_item` | Xóa tài nguyên — phải duyệt (trừ dự án `Toàn quyền`) |
| `devhub_save_project` | Tạo dự án mới (luôn phải duyệt) / sửa tên, repo, mô tả, hướng dẫn |

**Chuyển dự án**: đặt dự án active trong app (nút ★ hoặc `Ctrl+K` → `Shift+Enter`); agent không truyền `project` sẽ tự làm việc với dự án đó. Agent cũng có thể truyền `project` theo tên.

**Quyền theo từng dự án**:

- `Tắt` — agent không thấy dự án.
- `Chỉ đọc` — chỉ đọc context.
- `Hỏi trước` (mặc định) — mỗi lệnh / SSH / secret bật hộp duyệt trong DevHub (có tùy chọn tự cho phép 10 phút – 2 giờ).
- `Tự động` — chạy lệnh & SSH không cần duyệt; secret vẫn phải duyệt.
- `Toàn quyền` — **không hỏi gì cả**: chạy lệnh, SSH, đọc secret, thêm / sửa / ghi đè / xóa item, sửa hướng dẫn cho agent đều tự chạy. App hỏi xác nhận khi bạn bật mức này. Item “Ẩn với AI agent” vẫn bị ẩn, agent vẫn không đổi được quyền của dự án, và tạo dự án mới vẫn cần duyệt (dự án mới luôn bắt đầu ở `Hỏi trước`). Mọi hành động vẫn vào nhật ký; lần đọc secret được ghi `auto (full access)`.

Item có thể bật **“Ẩn với AI agent”**. Mọi hành động của agent được ghi vào nhật ký (mã hóa) ở trang Agent.

### Để AI nhập liệu giùm

Chỉ cần nói với agent, VD: *“lưu VPS mới 203.0.113.5, user root, key C:\Users\me\.ssh\id_ed25519 vào Acme”*, *“import file .env.production của repo này vào DevHub”*, *“tạo dự án Shop, repo C:\code\shop”*. Agent gọi `devhub_save_item` / `devhub_save_project`; hộp duyệt hiện **diff** (giá trị bí mật bị che) trước khi ghi.

- Field như password / token / key / private_key tự được đánh dấu bí mật, kể cả khi agent quên.
- Agent có thể đánh dấu một field là bí mật nhưng **không bao giờ bỏ** đánh dấu được (tránh lộ secret qua context).
- Agent không đổi được quyền agent của dự án, không thấy / sửa được item “Ẩn với AI agent”.
- Dự án `Tự động`: thêm/sửa không cần duyệt; **ghi đè hoặc xóa secret đang có, xóa item, sửa hướng dẫn cho agent** cần duyệt. Dự án `Toàn quyền`: không cần duyệt. **Tạo dự án** luôn cần duyệt.
- Nếu bạn sửa cùng item trong lúc hộp duyệt đang mở, thay đổi của agent bị hủy (agent được báo đọc lại).

CLI cho script hoặc agent không hỗ trợ MCP:

```powershell
node devhub-mcp.mjs cli context
node devhub-mcp.mjs cli ssh "VPS production" "docker ps"
node devhub-mcp.mjs cli wrangler deploy --project "Acme Portal"
node devhub-mcp.mjs cli save-item '{"kind":"domain","title":"example.com","fields":[{"key":"domain","value":"example.com"}]}'
```

Chạy lệnh local với SSH key:

```powershell
node devhub-mcp.mjs cli --project <id> run --ssh-identity "VPS Acme" --identity-env ACME_SSH_IDENTITY -- pnpm infra:apply
```

`--` kết thúc việc đọc tùy chọn CLI; các đối số phía sau được ghép bằng dấu cách thành lệnh nên `--apply` hoặc `--timeout` không bị hiểu là tùy chọn của DevHub. DevHub luôn đặt đường dẫn key trong `DEVHUB_SSH_IDENTITY` và cũng đặt đường dẫn đó vào từng tên trong `identity_env`. Mỗi tên `identity_env` phải kết thúc bằng `_IDENTITY` (không phân biệt hoa thường), tối đa tám tên khác nhau. Với `private_key` trong vault, DevHub tạo file quyền riêng tư (trên Windows chỉ user hiện tại và SYSTEM được truy cập) rồi xóa file khi tiến trình con thoát; `key_path` có sẵn được dùng trực tiếp. Đường dẫn key và các dòng nội dung key được che trong output đã lưu và kết quả trả về. Dự án `Hỏi trước` và `Tự động` cần duyệt mỗi lần chạy có SSH key; dự án `Toàn quyền` chạy tự động, còn `Chỉ đọc` bị từ chối. `cli run` trả đúng exit code của lệnh, dùng `124` khi timeout và `1` khi không xác định được mã thoát.

## Đồng bộ Google Drive (mã hóa)

**Cài đặt → Đồng bộ mã hóa.** Toàn bộ vault (dự án, tài nguyên, secret, các xóa) được đóng gói và mã hóa bằng master password trước khi rời máy, ghi thành 1 file `devhub-sync.dhv`. Cloud chỉ thấy file nhị phân + tham số Argon2 / salt (được xác thực cùng ciphertext, không sửa được).

Hai cách:

- **Google Drive (trực tiếp)** — DevHub tự đăng nhập Google với quyền `drive.appdata` (chỉ một thư mục ẩn riêng của app, không đọc được file nào khác). Cần tạo **OAuth Client ID loại Desktop app** 1 lần trong Google Cloud Console (hướng dẫn từng bước có sẵn trong app). Nhớ bấm **Publish app** ở OAuth consent screen, nếu không Google bắt đăng nhập lại sau 7 ngày.
- **Thư mục đồng bộ** — chọn một thư mục mà Google Drive for desktop / OneDrive / Dropbox đang đồng bộ. Không cần OAuth.

Cách hoạt động:

- Tự đồng bộ vài giây sau mỗi thay đổi, khi mở khóa, và 5 phút/lần. Thanh trạng thái hiện lần đồng bộ cuối / lỗi.
- Hợp nhất theo **từng mục** (bản sửa mới hơn thắng), xóa được truyền sang máy khác; file trùng / bản xung đột của Drive được gộp rồi dọn.
- **Máy mới**: mở DevHub → *Khôi phục từ Google Drive* → kết nối → nhập master password.
- **Đổi master password** trên một máy: máy khác sẽ báo *“Đồng bộ cần mật khẩu”* — nhập mật khẩu mới, dữ liệu được hợp nhất và máy đó chuyển sang mật khẩu mới.
- Refresh token Google lưu mã hóa trong vault (riêng từng máy, không đồng bộ). Client secret của OAuth Desktop app không phải bí mật theo Google nên lưu cùng cấu hình.

## Bảo mật

- Master password → Argon2id (64 MiB, 3 vòng) → khóa 256-bit. Mỗi bản ghi mã hóa riêng bằng XChaCha20-Poly1305, id bản ghi làm associated data. SQLite không chứa plaintext (trừ cấu hình cổng bridge).
- **Master password tối thiểu 12 ký tự và phải qua kiểm tra độ mạnh zxcvbn (điểm ≥ 3/4)** khi tạo vault hoặc đổi mật khẩu — vì ai đọc được file đồng bộ có thể đoán mật khẩu offline. Vault cũ có mật khẩu yếu vẫn mở được, nhưng mục Đồng bộ sẽ cảnh báo cho tới khi đổi.
- File đồng bộ định dạng v2: toàn bộ header (vault id, salt, tham số Argon2, key epoch, phiên bản) là associated data của ciphertext — sửa bất kỳ trường nào thì file không mở được. File v1 cũ vẫn đọc được; lần đồng bộ kế tiếp ghi lại thành v2 (máy chạy DevHub cũ cần cập nhật để đọc).
- **Quên master password = mất dữ liệu.** Hãy xuất backup định kỳ (Cài đặt → Sao lưu; file backup vẫn được mã hóa).
- **Ẩn nội dung khi chụp / quay màn hình** (mặc định bật, tắt ở Cài đặt → Bảo mật, riêng từng máy). Cửa sổ DevHub được Windows loại khỏi mọi ảnh chụp, bản quay và chia sẻ màn hình (`WDA_EXCLUDEFROMCAPTURE`): Print Screen, Snipping Tool, OBS, Teams / Zoom / Meet… chỉ thấy vùng trống, kể cả công cụ DevHub không biết tên. Thêm vào đó, khi phát hiện Snipping Tool / Win+Shift+S, phím Print Screen, OBS, Streamlabs, XSplit, Bandicam, Camtasia Recorder, ScreenToGif, Fraps hoặc Zoom đang chia sẻ màn hình, DevHub che toàn bộ nội dung cho tới khi công cụ đóng (bấm *Hiện nội dung* để xem tiếp). Không chặn được camera điện thoại hay capture card.
- Tự khóa sau N phút không thao tác (mặc định 15). Khi khóa: xóa khóa khỏi RAM, từ chối mọi yêu cầu agent đang chờ, xóa file private key tạm.
- Private key dán vào vault được ghi ra file tạm trong `%APPDATA%\com.devhub.desktop\runtime\keys` khi cần dùng và bị xóa khi khóa / thoát app.
- Token bridge nằm trong `bridge.json` của thư mục dữ liệu — mọi tiến trình chạy dưới user Windows của bạn đọc được, nên lớp bảo vệ thực sự là quyền theo dự án + hộp duyệt.

## Dữ liệu

`%APPDATA%\com.devhub.desktop\` — `vault.db` (mã hóa), `bridge.json`, `agent\devhub-mcp.mjs`. Bản đồng bộ: `devhub-sync.dhv` (Drive app folder hoặc thư mục bạn chọn).
Biến `DEVHUB_DATA_DIR` cho phép chạy một vault riêng (VD để thử nghiệm).

## Giấy phép

[MIT](LICENSE)
