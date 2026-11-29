# Lunaris Mini

Điều khiển máy tính từ trình duyệt, trong cùng mạng LAN hoặc VPN. Cài một thứ lên máy cần điều khiển, mở `https://<ip>:6868` ở máy khác. Không server, không tài khoản, không qua Internet.

Control a computer from a browser on the same LAN or VPN. One thing to install, no server, no accounts.

## Dùng

1. Cài: `sudo apt install ./lunaris-mini_<bản>_amd64.deb` (Ubuntu 24.04+, Mint 22+, Debian 13+), hoặc bộ cài Windows. Đăng nhập lại, hoặc mở **Lunaris Mini** trong menu.
2. Bấm **Thêm thiết bị**, **Copy link**, gửi cho chính mình, mở bằng trình duyệt máy kia (bấm qua cảnh báo). So 6 số, bấm **Cho phép**. Hai máy cùng tài khoản Tailscale: có link ngay. Qua LAN: copy địa chỉ, mở ở máy kia, dán vân tay chứng chỉ của nó vào cửa sổ rồi mới có link, và lần đầu vẫn hỏi mật khẩu. (Windows: terminal Administrator, `lunaris-mini --system pair --link`.)
3. Từ đó: mở trang, gõ mật khẩu, điều khiển.

Tường lửa: TCP 6868 và UDP 6869-6888 (`sudo ufw allow lunaris-mini`).

| Lệnh | Việc |
|---|---|
| `lunaris-mini pair [--link]` | thêm thiết bị bằng mã, hoặc bằng link |
| `lunaris-mini devices`, `revoke <id>` | xem, xóa thiết bị |
| `lunaris-mini password [--random]` | đổi mật khẩu, đăng xuất mọi thiết bị |
| `lunaris-mini status` | địa chỉ, trạng thái |
| `lunaris-mini set clipboard on` | chia sẻ clipboard (mặc định tắt) |

## Bảo mật

- Vào được cần **thiết bị đã duyệt tại máy** và **mật khẩu**. Chỉ biết địa chỉ hay chỉ biết mật khẩu đều không vào được.
- Chỉ nhận địa chỉ LAN/VPN, chỉ HTTPS. Đừng mở cổng ra Internet.
- Chứng chỉ tự ký: kẻ chen giữa **đúng lúc thêm thiết bị** có thể đưa trang giả. Bước so vân tay là để chặn việc đó; chỉ bỏ qua (`--trust-network`) khi đi trong VPN.
- Máy đã ghép mà trình duyệt **lại** cảnh báo chứng chỉ: dừng lại, đừng gõ mật khẩu.
- Người đang điều khiển được máy thì làm được mọi thứ như người ngồi tại máy, kể cả thêm thiết bị.
- Windows: cổng web chạy trong dịch vụ quyền SYSTEM (chưa tách tiến trình).

## Build

`scripts/packaging/linux/build-packages.sh <thư mục>` trong container `ubuntu:24.04`. Chi tiết: `.claude/skills/lunaris-build-test`.

## Ghi công

Lunaris Mini is a smaller, independent, modified fork of [Lunaris](https://github.com/collyn/lunaris) 0.8.10 by [collyn](https://github.com/collyn) and contributors; capture and encoding are their [lunaris-media](https://github.com/collyn/lunaris-media). It is not an official Lunaris release and not maintained by the Lunaris authors: please report problems [here](https://github.com/VoidThrum/lunaris-mini/issues), not upstream. Modified since 2026-11-29.

Lunaris thanks [RustDesk](https://rustdesk.com/), [Sunshine](https://github.com/LizardByte/Sunshine) and [Moonlight](https://moonlight-stream.org/); so do we.

License: GPL-3.0-or-later, the same as Lunaris, see [LICENSE](LICENSE). Bundled components: [THIRD-PARTY-NOTICES](scripts/packaging/THIRD-PARTY-NOTICES.md).
