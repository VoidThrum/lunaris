# PhoLink: dễ dùng cho người không rành máy tính

Trạng thái: đã duyệt, làm theo cách A.

## Mục đích

Máy A copy link, máy B mở link, máy A bấm Cho phép. Người dùng không gặp cảnh báo chứng chỉ, không phải so vân tay hay mở terminal, và không phải đi lại giữa hai máy.

## Cách ghép

| Cách | Kết quả |
|---|---|
| A (chọn). Trang ở GitHub Pages, nối thẳng bằng WebTransport với vân tay trong link | Chrome 156 trên Linux: đã thử, nối trong 38 ms, sai vân tay bị từ chối. Firefox 158: từ chối kết nối, dùng đường cũ. Edge, Android, Safari: chưa thử |
| B. Tailscale có HTTPS | bắt cài Tailscale hai máy |
| C. Chỉ hướng dẫn đẹp hơn | vẫn 6 bước |

## Luồng

1. A: **Cho máy khác điều khiển**, **Copy link**: `https://voidthrum.github.io/pholink/#...`. Sau `#`: địa chỉ, vân tay chứng chỉ QUIC, bí mật 128 bit, tên máy. Phần sau `#` không gửi lên GitHub.
2. B mở. Trang tải từ GitHub (HTTPS thật), trình duyệt hỏi một lần "truy cập mạng nội bộ", nối thẳng tới A bằng WebTransport với `serverCertificateHashes`. Sai vân tay thì trình duyệt tự từ chối.
3. Hai bên hiện 6 số, A bấm Cho phép, B vào luôn.
4. Sau đó B mở `voidthrum.github.io/pholink`: danh sách máy của tôi, bấm tên máy, gõ mật khẩu.

## Bảo mật

- Chống kẻ chen giữa: vân tay đến từ link, trình duyệt kiểm trước khi gửi bất cứ gì. Vì vậy đường này không cần so vân tay và lần đầu không cần mật khẩu.
- Bí mật của link này chỉ nhận qua WebTransport, không nhận qua trang HTTPS tự ký (trang đó có thể là giả).
- Tin thêm: GitHub Pages và tài khoản GitHub giữ repo. Ai chiếm được có thể đưa trang giả và lấy phiên của người mở trang. Origin `voidthrum.github.io` dùng chung với mọi Pages khác của tài khoản: đừng đặt trang lạ ở đó.
- Trang: CSP chặt trong `<meta>`, không tài nguyên ngoài, không gửi gì cho GitHub.
- Chứng chỉ QUIC sống tối đa 14 ngày (bắt buộc của trình duyệt): tạo sẵn cho 2 năm, đưa danh sách vân tay cho thiết bị đã ghép, cập nhật mỗi lần đăng nhập.
- Như đường cũ: chỉ LAN/VPN, kiểm origin, giới hạn kết nối, chữ ký trước mật khẩu, một người điều khiển, thu hồi là cắt ngay.

## Máy A

Một cửa sổ: trạng thái, nút lớn **Cho máy khác điều khiển**, danh sách thiết bị, công tắc copy/dán, mật khẩu (tự đặt được). Đường cũ nằm trong "Cách khác". Windows: thao tác quản lý hỏi UAC. Linux: tường lửa ufw đang bật thì có nút mở.

## Trình duyệt

Thanh nhỏ luôn thấy: tên máy, toàn màn hình, ngắt, menu (màn hình, chất lượng, tiếng, bàn phím, Ctrl+Alt+Del, chế độ game). Mất kết nối và bị ngắt: thông báo giữa màn hình với nút Kết nối lại. Điện thoại: bàn phím, chụm để phóng to. Tiếng Anh/Việt theo trình duyệt. Thiết bị bị xóa thì nói thẳng và chỉ cách ghép lại.

## Cổng

UDP 6868 (WebTransport) thêm vào TCP 6868 và UDP 6869-6888.
