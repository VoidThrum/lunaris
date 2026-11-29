# Lunaris Mini

**Điều khiển máy tính từ trình duyệt, trong cùng mạng LAN hoặc VPN.** Chỉ cài lên máy cần điều khiển. Không server, không tài khoản.

> **Đây là bản fork không chính thức của [Lunaris](https://github.com/collyn/lunaris)**, tác giả gốc **Nguyen Tien Huy ([@collyn](https://github.com/collyn))**. Nền tảng (quay màn hình, mã hóa, truyền hình, chuột phím, dịch vụ Windows/Linux) là công của tác giả gốc. Bản này đã bị sửa nhiều, không do tác giả gốc phát hành hay bảo trì. Muốn bản đầy đủ tính năng, hãy dùng [bản gốc](https://github.com/collyn/lunaris).
>
> *An unofficial, modified fork of [Lunaris](https://github.com/collyn/lunaris) by Nguyen Tien Huy ([@collyn](https://github.com/collyn)). Not released or maintained by the original author.*

## Vì sao có bản mini

Lunaris gốc là một hệ thống đầy đủ: server trung tâm, quản lý nhiều máy và người dùng, client riêng, truyền file, chat, tay cầm, kết nối RDP/VNC/Sunshine/RustDesk, đi qua Internet. Bản mini chỉ giữ một việc:

- **Một bộ cài**, không phải hiểu server, agent hay client.
- **Xem bằng trình duyệt**, máy điều khiển không cài gì.
- **Chỉ LAN/VPN**, không gọi ra Internet, không dịch vụ trung gian.
- **Bảo mật trước**: biết IP hay biết mật khẩu đều chưa vào được.
- **Ít cấu hình, mượt**: giữ đường truyền hình của bản gốc.

| | Lunaris gốc | Lunaris Mini |
|---|---|---|
| Cần cài | server + agent, client tùy chọn | một gói trên máy bị điều khiển |
| Xem bằng | web, client riêng | trình duyệt |
| Phạm vi | LAN, VPN, Internet (TURN) | LAN, VPN |
| Vào bằng | tài khoản trên server, hoặc mật khẩu trực tiếp | thiết bị duyệt tại máy **và** mật khẩu |
| Nhiều máy, nhiều người dùng, nhóm | có | không |
| Truyền file, chat, tay cầm | có | không |
| RDP, VNC, Sunshine, RustDesk | có | không |

## Cách hoạt động

```mermaid
flowchart LR
    subgraph B["Máy B: điều khiển"]
        BR["Trình duyệt<br/>(không cài gì)"]
    end
    subgraph A["Máy A: bị điều khiển, cài Lunaris Mini"]
        WEB["Trang web + đăng nhập<br/>HTTPS 6868"]
        CORE["Quay màn hình, mã hóa GPU,<br/>chuột và phím"]
        WIN["Cửa sổ tại máy:<br/>thêm thiết bị, duyệt, ngắt"]
        WEB --- CORE
        WIN -- "kênh nội bộ" --- WEB
    end
    BR -- "HTTPS / WSS, TCP 6868" --> WEB
    BR <-- "WebRTC: hình, tiếng, chuột, phím<br/>UDP 6869-6888" --> CORE
```

Hình và chuột phím đi thẳng giữa hai máy, không qua server nào.

### Thêm thiết bị (mỗi trình duyệt một lần)

```mermaid
sequenceDiagram
    actor NA as Người ở máy A
    participant A as Lunaris Mini (máy A)
    participant B as Trình duyệt (máy B)
    NA->>A: Thêm thiết bị
    alt Hai máy cùng tài khoản Tailscale (máy A chạy Linux)
        A-->>NA: Link dùng một lần
    else Qua LAN
        NA->>B: Mở địa chỉ máy A
        B-->>NA: Vân tay SHA-256 trong cửa sổ chứng chỉ
        NA->>A: Dán vân tay, đúng mới có link
        A-->>NA: Link dùng một lần
    end
    NA->>B: Gửi link và mở
    B->>B: Tạo khóa, không lấy ra khỏi trình duyệt được
    B->>A: Bí mật trong link + khóa công khai
    A-->>NA: 6 số
    B-->>NA: 6 số
    NA->>A: Giống nhau thì Cho phép
    Note over A,B: Tailscale: vào luôn. LAN: gõ mật khẩu.
```

### Các lần sau

```mermaid
sequenceDiagram
    participant B as Trình duyệt đã ghép
    participant A as Máy A
    B->>A: Mở https://IP:6868
    A-->>B: Số ngẫu nhiên dùng một lần
    B->>A: Chữ ký bằng khóa thiết bị + mật khẩu
    A->>A: Kiểm chữ ký trước, mật khẩu sau (Argon2id)
    A-->>B: Phiên (30 phút không dùng, tối đa 12 giờ)
    B->>A: Xin điều khiển
    A-->>B: Hình và tiếng
    B->>A: Chuột và phím
```

Một thiết bị điều khiển một lúc. Thiết bị thứ hai phải được người ở máy A cho phép. Thu hồi thiết bị hay đổi mật khẩu thì phiên đang chạy bị cắt ngay.

## Dùng

1. **Cài lên máy bị điều khiển.** Linux (Ubuntu 24.04+, Mint 22+, Debian 13+): `sudo apt install ./lunaris-mini_<bản>_amd64.deb`. Windows: bộ cài `.exe` (**chưa được chạy thử**).
2. **Mở Lunaris Mini** trong menu, bấm **Thêm thiết bị** và làm theo hướng dẫn. Windows: terminal Administrator, `lunaris-mini --system pair --link`.
3. **Từ đó:** mở trang ở máy kia, gõ mật khẩu, điều khiển.

Tường lửa: TCP 6868 và UDP 6869-6888 (Linux có ufw: `sudo ufw allow lunaris-mini`).

| Lệnh | Việc |
|---|---|
| `lunaris-mini pair [--link]` | thêm thiết bị bằng mã, hoặc bằng link |
| `lunaris-mini devices`, `revoke <id>` | xem, xóa thiết bị |
| `lunaris-mini password [--random]` | đổi mật khẩu, đăng xuất mọi thiết bị |
| `lunaris-mini status` | địa chỉ, trạng thái |
| `lunaris-mini set clipboard on` | chia sẻ clipboard (mặc định tắt) |

## Bảo mật

- Vào được cần **thiết bị đã duyệt tại máy** và **mật khẩu**. Ngoại lệ: lần đăng nhập ngay sau khi ghép bằng link qua Tailscale không hỏi mật khẩu.
- Chỉ nhận địa chỉ LAN/VPN, chỉ HTTPS. **Đừng mở cổng ra Internet.**
- Chứng chỉ tự ký nên lần đầu trình duyệt cảnh báo. Qua LAN phải so vân tay trước khi có link. Máy đã ghép hoặc đã so vân tay mà trình duyệt **lại** cảnh báo: dừng lại, đừng gõ mật khẩu.
- Người đang điều khiển làm được mọi thứ như người ngồi tại máy, kể cả thêm thiết bị.
- Windows: cổng web chạy trong dịch vụ quyền SYSTEM (chưa tách tiến trình).
- Chưa có khóa ký, nên chưa có tự cập nhật.

Thiết kế và giới hạn: [`docs/superpowers/specs`](docs/superpowers/specs/2026-11-29-lunaris-mini-design.md).

## Build

`scripts/packaging/linux/build-packages.sh <thư mục>` trong container `ubuntu:24.04`. Windows: workflow **Build**, chạy bằng tay. Chi tiết: [`lunaris-build-test`](.claude/skills/lunaris-build-test/SKILL.md).

## Nguồn gốc và ghi công

| | |
|---|---|
| Dự án gốc | [Lunaris](https://github.com/collyn/lunaris) |
| Tác giả gốc | Nguyen Tien Huy ([@collyn](https://github.com/collyn)) |
| Phần quay màn hình và mã hóa | [lunaris-media](https://github.com/collyn/lunaris-media), cùng tác giả, dùng nguyên |
| Tách từ | Lunaris 0.8.10, commit [`6f588f2`](https://github.com/collyn/lunaris/commit/6f588f20d3977396477e33369c940fcff698a624), sửa từ 2026-11-29 |
| Người sửa bản mini | [VoidThrum](https://github.com/VoidThrum), có dùng trợ lý AI |
| Giấy phép | GPL-3.0-or-later, giống bản gốc: [LICENSE](LICENSE) |

Lịch sử commit của tác giả gốc được giữ nguyên trong repo này. Lỗi của bản mini là của bản mini: **đừng báo cho tác giả gốc**.

Cảm ơn Nguyen Tien Huy và các dự án mà Lunaris dựa vào: [RustDesk](https://rustdesk.com/), [Sunshine](https://github.com/LizardByte/Sunshine), [Moonlight](https://moonlight-stream.org/). Thành phần đi kèm và code chuyển thể: [THIRD-PARTY-NOTICES](scripts/packaging/THIRD-PARTY-NOTICES.md).
