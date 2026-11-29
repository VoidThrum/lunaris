# Lunaris Mini: một bộ cài, điều khiển từ trình duyệt trong LAN/VPN

Trạng thái: **đã duyệt 2026-11-29**. Cổng 6868; tên, thư mục, dịch vụ, socket riêng (`lunaris-mini`), cài song song bản gốc không đụng nhau. Không merge upstream, chỉ nhặt bản vá.

## Mục đích

Người dùng cài một thứ lên máy cần điều khiển, rồi mở trình duyệt ở máy khác trong cùng LAN/VPN là điều khiển được. Không phải biết agent, server hay client. Chỉ làm remote, nhanh và mượt.

**Không được xảy ra:** ai mở `ip:6868` cũng xem hay điều khiển được máy; phải cấu hình mới chạy; chậm hơn bản gốc trên cùng máy.

**Không làm:** đi qua Internet, nhiều người dùng và phân quyền, quản lý nhiều máy, kết nối Sunshine/RustDesk/RDP/VNC.

## Các cách đã xem

| Cách | Được | Mất |
|---|---|---|
| **A. App tự phục vụ web trong LAN/VPN** (người dùng chọn) | Không server, một bộ cài | Không qua Internet; chứng chỉ tự ký |
| B. Điểm hẹn trên VPS | Qua Internet, có ID | Phải nuôi server; server là mục tiêu tấn công |
| C. A rồi B | Cả hai | Nhiều việc hơn |

Cách dựng A: **đưa web vào agent**, không nhét cả `server` hiện có vào. Server mang theo tài khoản, nhóm, database, TURN, token cài đặt, là thứ bản mini không cần.

## Hình dáng

```
Máy bị điều khiển (cài Lunaris Mini)                 Máy điều khiển (trình duyệt)
┌────────────────────────────────────┐
│ dịch vụ lunaris-mini               │   HTTPS/WSS :6868
│  web + đăng nhập + signaling       │ <───────────────────  trang web
│  quay hình, encoder, input         │ <═══════════════════> WebRTC (hình, tiếng, phím, chuột)
└───────┬────────────────────────────┘
        │ kênh nội bộ (không qua mạng)
┌───────┴──────────┐
│ cửa sổ / khay    │  địa chỉ, mã ghép, duyệt thiết bị, ngắt kết nối
└──────────────────┘
```

Cửa sổ dựng từ `approval-helper` đang có, cài chung trong một bộ cài. Máy không màn hình dùng lệnh `lunaris-mini pair|devices|password`.

## Bảo mật

Nguyên tắc: **biết địa chỉ không đủ, biết mật khẩu cũng không đủ.** Muốn vào phải có thiết bị đã được duyệt **tại máy** và mật khẩu.

### Ghép thiết bị (một lần cho mỗi trình duyệt)

1. Người ngồi tại máy bấm "Thêm thiết bị". Máy hiện mã 8 ký tự, sống 2 phút, dùng một lần. Ngoài lúc đó **không nhận ghép**.
2. Trình duyệt nhập mã và mật khẩu, tự tạo cặp khóa ECDSA P-256 không trích xuất được (WebCrypto, IndexedDB), gửi khóa công khai.
3. Máy hiện tên trình duyệt, IP và 6 số rút từ khóa; trình duyệt hiện cùng 6 số. Người tại máy so và bấm Cho phép. Máy không màn hình: duyệt bằng lệnh tại máy.
4. Một địa chỉ sai 5 lần thì bị khóa 1 phút; sai tổng cộng 100 lần thì hủy mã. (Hủy sau 5 lần bất kể ai: người lạ trong LAN sẽ phá được mọi lần ghép.)

**Bằng link** (2026-11-29): thay mã và mật khẩu bằng 128 bit nằm sau `#` của link, dùng một lần, 10 phút, riêng cho từng địa chỉ. Qua LAN phải so vân tay chứng chỉ **trước** rồi mới có link, và vẫn hỏi mật khẩu lần đầu. Hai máy cùng tài khoản Tailscale (hỏi chính tailscaled, không đoán từ IP) thì không cần cả hai. Chi tiết: `plans/2026-11-29-mini-7-link.md`.

### Đăng nhập

Máy gửi nonce; trình duyệt ký nonce, origin và vân tay chứng chỉ do trang biết, kèm mật khẩu. Đúng cả hai mới cấp phiên. Trả lời khi sai luôn giống nhau, không lộ thiết bị hay mật khẩu sai.

- Mật khẩu: máy tự sinh, mạnh; tự đặt thì tối thiểu 12 ký tự. Lưu bằng Argon2id, không lưu chữ thường (hiện tại `direct_password` lưu chữ thường).
- Phiên: cookie `__Host-`, Secure, HttpOnly, SameSite=Strict; hết sau 30 phút không dùng, tối đa 12 giờ; mất khi đổi mật khẩu hay thu hồi thiết bị, và cắt luôn kết nối đang chạy.

### Cổng 6868 trước khi đăng nhập

- Chỉ có: trang tĩnh, ghép, đăng nhập. **Không** có tên máy, danh sách màn hình, signaling, WebSocket hay WebRTC.
- Chỉ TLS. Bỏ hẳn `ws://` và mật khẩu trong URL (hiện **đang bật mặc định**).
- Chỉ nhận từ địa chỉ LAN/VPN (RFC1918, link-local, IPv6 ULA, 100.64.0.0/10 của Tailscale, và subnet IPv6 trực tiếp). Địa chỉ công cộng bị đóng ngay, kể cả khi router lỡ mở cổng. Không tin `X-Forwarded-For`.
- Kiểm `Host` (IP của máy, `localhost`, tên máy, tên `.ts.net` đã biết) chống DNS rebinding; kiểm `Origin` với POST và WebSocket.
- Giữ giới hạn của `direct.rs`: khóa theo địa chỉ, giới hạn toàn cục, số kết nối chưa đăng nhập, hạn giờ bắt tay. Thêm giới hạn theo thiết bị. Không để kẻ ngoài khóa được thiết bị đã ghép.
- CSP chặt, không tài nguyên ngoài, chống nhúng iframe.
- Bỏ STUN của Google: không gọi ra ngoài.

### Trong phiên

- Signaling chỉ qua WebSocket có phiên; ICE, SDP gắn với phiên. DTLS fingerprint đi trong kênh đã đăng nhập.
- Một người điều khiển. Người thứ hai phải được người tại máy cho phép, hoặc cùng thiết bị thay phiên cũ.
- Máy luôn hiện đang bị điều khiển, bởi thiết bị nào, và nút Ngắt.
- Clipboard: bật được, mặc định **tắt**. Truyền file: **bỏ** ở bản đầu (agent Windows chạy SYSTEM).
- Nhật ký: ghép, đăng nhập đúng/sai, bắt đầu/kết thúc; không ghi mật khẩu, phím, clipboard.

### Cài đặt

- Windows: luật tường lửa chỉ profile Private/Domain, chỉ cổng 6868 TCP và một dải UDP cố định cho WebRTC. Hiện luật mở **mọi** cổng của chương trình trên mọi profile.
- Cổng nghe web tách khỏi tiến trình SYSTEM trên Windows nếu đo thấy không ảnh hưởng độ trễ; nếu chưa tách được thì ghi rõ là rủi ro còn lại.
- Khóa và cấu hình chỉ chủ/Administrators đọc được. Chưa ghép thiết bị nào thì web chỉ nói "Mở Lunaris Mini trên máy này để thêm thiết bị".

### Giới hạn phải nói thật

Chứng chỉ tự ký: lần đầu trình duyệt cảnh báo và người dùng bấm qua. Kẻ đứng giữa **đúng lúc đó** có thể đưa trang giả; JavaScript không đọc được chứng chỉ TLS nên không tự phát hiện hết. Giảm rủi ro:

1. Tailscale có HTTPS: dùng chứng chỉ thật, hết vấn đề. Nên dùng cách này.
2. Cửa sổ hiện vân tay chứng chỉ để so với trình duyệt trước lần ghép đầu.
3. Mã ghép ngắn hạn và phải bấm duyệt tại máy; đổi chứng chỉ thì phải ghép lại.

Mỗi lần đăng nhập cũng vậy, không chỉ lần ghép: chữ ký mang vân tay **lưu lúc ghép**, không đo được kết nối TLS đang dùng. Ai bấm qua cảnh báo chứng chỉ **mới xuất hiện** ở máy đã ghép là có thể đưa mật khẩu và một phiên cho kẻ đứng giữa. Trình duyệt đã tin chứng chỉ mà lại cảnh báo: dừng lại.

Chương trình chạy bằng chính tài khoản của chủ máy (Linux) làm được mọi việc của chủ, kể cả ghép thiết bị. Người dùng khác trên cùng máy có thể chiếm cổng 6868 trước (trang giả sẽ bị cảnh báo chứng chỉ). Thu hồi mà không ghi được file thì lệnh báo lỗi: thiết bị bị cắt ngay nhưng có thể trở lại sau khi khởi động lại.

Máy điều khiển đã nhiễm mã độc, hoặc người có quyền admin trên máy bị điều khiển, nằm ngoài khả năng chống.

## Mượt

- Đường hình và input giữ nguyên của bản gốc (pacing, GPU, kênh không đặt lại thứ tự cho chuột).
- Tự chọn: độ phân giải theo màn hình, fps theo màn hình người xem (tối đa 60, chọn được 120), H.265/AV1 khi **cả hai bên** có phần cứng, còn lại H.264; bitrate tự điều chỉnh.
- Giao diện khi xem: toàn màn hình, màn hình nào, tiếng, khóa chuột, gửi Ctrl+Alt+Del, Chất lượng (Tự động / Nét / Mượt), Ngắt. Không gì khác.
- Sửa trước vì ảnh hưởng trực tiếp: lỗi nghi ngờ 1, 3, 4, 7 trong `lunaris-known-issues`.
- Đo trước và sau trên cùng máy: thời gian tới hình đầu, fps, khung bị rớt, RTT; không được tệ hơn 5%.

## Xóa

| Phần | Ghi chú |
|---|---|
| `agent/src/connector` | Trước đó chuyển `keys.rs` ra ngoài, gỡ móc ở `bridge.rs`, `files.rs`, `direct.rs`, `lib.rs` |
| `agent/src/rustdesk`, `proto/` | Kèm nhánh trong `settings.rs`, `pairing.rs`, `build.rs` |
| `connectors/template`, `bridge_agent.rs` | |
| `server` | Sau khi đã chuyển phần phục vụ web sang agent |
| Kết nối server, link, enroll, token cài đặt | `hub.rs` gọn lại |
| `files.rs`, `chat.rs`, `remote_update.rs` | Update làm lại sau, khi có khóa ký |
| `game_mouse`, gamepad | Bỏ ở bản đầu |
| Web: Admin*, AccountSecurity, SetupPage, ServerInfo, FileManager, ChatPanel, Gamepad, App.tsx cũ | `StreamPlayer.tsx` tách nhỏ, giữ lõi |
| `client-qml`, `client-desktop` | App xem gọn làm sau, từ đầu; code cũ vẫn ở upstream |
| macOS, Docker, rpm, Arch, AppImage, server installer | Bản đầu: Windows và .deb |

Giữ: `bridge.rs`, `media_hub.rs`, `input.rs`, `video/`, `approval`, `share.rs`, `win_service.rs`, `capture_service.rs`, `autostart.rs`, `single.rs`, `updater` (để dùng sau), LICENSE, ghi công, THIRD-PARTY-NOTICES của những gì còn lại.

Hệ quả: hầu hết merge từ upstream sẽ xung đột. Từ đây lấy bản vá bằng cherry-pick.

## Các bước (mỗi bước build được, test qua, một commit)

1. Build agent và chạy test hiện có làm mốc.
2. Xóa connector, RustDesk, bridge-only.
3. Agent tự phục vụ web + đăng nhập theo phần Bảo mật; test tấn công viết trước.
4. Kết nối thật từ trình duyệt ở máy khác, đo so với bản gốc.
5. Giao diện web mới, cửa sổ tại máy, lệnh CLI.
6. Xóa server, client, phần còn lại.
7. Bộ cài Windows và .deb. Rà bảo mật toàn bộ trước khi phát hành.

Bước 2 làm trước bước 6: không xóa server khi đường thay thế chưa chạy.

## Test bảo mật bắt buộc

Không phiên thì mọi đường ngoài danh sách trả 404 và không có WebSocket; đúng mật khẩu nhưng thiết bị lạ bị từ chối; thiết bị đúng nhưng sai mật khẩu bị từ chối; mã ghép hết hạn, dùng lại, sai 5 lần; nonce dùng lại; `Host`/`Origin` giả; IP công cộng; HTTP thường; thu hồi thiết bị cắt phiên đang chạy; dò mật khẩu không khóa được thiết bị đã ghép; kích thước và số kết nối quá giới hạn.

## Để người làm quyết

Thư viện HTTP trong agent (dự kiến `axum`, đã có trong lock), cách chia file, cấu trúc web.

## Người viết tự quyết, sửa được

Cổng 6868; tên lệnh `lunaris-mini`; bỏ file, chat, gamepad, game mouse, client native ở bản đầu; clipboard mặc định tắt; một người điều khiển; chỉ Windows và .deb.
