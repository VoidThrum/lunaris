# Chỉ xem, nhật ký, đánh thức máy khác, nhận file

Bốn tính năng, làm lần lượt. Mỗi cái là một bản riêng, có test trước, và gỡ thử chốt chặn để thấy test hỏng.

## Mục tiêu và giới hạn chung

- Chỉ LAN/VPN, một gói, người không rành máy dùng được.
- Quyền nằm ở agent, theo từng thiết bị. Trang chỉ ẩn nút cho gọn, không phải chốt chặn.
- Nới quyền chỉ làm tại máy và khi không ai điều khiển. Siết quyền có hiệu lực ngay.
- Trang trên GitHub phải nói chuyện được với 0.9.5 đến nay. Agent cũ không có trường mới thì tính là không hỗ trợ, trang không hiện nút.
- Agent 0.9.7 trở xuống đọc `web_access.json` mới sẽ bỏ qua trường lạ: **hạ cấp là mất quyền "chỉ xem"**, thiết bị đó điều khiển được. Nên lưu thiết bị chỉ xem trong danh sách riêng (`watchers`), bản cũ không thấy thì từ chối hẳn.

## 1. Chỉ xem

Thiết bị trong danh sách `watchers`. Cột mới trong cửa sổ: "Quyền: điều khiển / chỉ xem". Lúc ghép, người ở máy chọn ngay.

Agent, với thiết bị chỉ xem:
- không tạo bộ bơm chuột phím, kể cả khi trang gửi gói;
- clipboard: không mở kênh, cả hai chiều;
- từ chối terminal, Wake, gửi phím, nhận file, đánh thức máy khác;
- `set_bitrate`, `set_fps` bỏ qua;
- không tự đăng nhập lại bằng passkey (không hiện lựa chọn);
- không giành được phiên của thiết bị điều khiển, và không được hỏi để giành. Thiết bị điều khiển thì giành được phiên của nó, không cần hỏi.

Vẫn có: hình, trò chuyện. Tiếng tắt hẳn (bản đầu không có công tắc theo thiết bị). Thanh cảnh báo và icon vẫn báo, ghi "đang xem".

Vẫn một người một lúc. Nhiều người cùng xem là việc khác.

Chuyển từ điều khiển sang chỉ xem: cắt phiên ngay. Ngược lại: phải ghép lại.

## 2. Nhật ký

Ba tệp cạnh cấu hình, quyền 0600, tối đa 90 ngày, mỗi tệp giữ một bản cũ: việc người ở máy làm (`access_log.jsonl`, 512 KB), việc thiết bị làm (`access_use.jsonl`, 1 MB), người lạ (`access_strangers.jsonl`, 64 KB). Tách ra để không loại nào đẩy loại khác đi; nửa hàng đợi dành cho loại đầu. Điều khiển ngắn liên tiếp của một thiết bị chỉ đếm, từ một phút trở lên luôn ghi. Người lạ gộp thành một dòng mỗi phút.

Ghi: ghép, xóa thiết bị, đăng nhập được, sai mật khẩu (gộp theo phút, không ghi mật khẩu hay tên tự khai), bắt đầu và kết thúc điều khiển hoặc xem (kèm thời gian), terminal mở và đóng, file nhận, đánh thức máy, đổi quyền, đổi mật khẩu. Kèm mã thiết bị, tên, IP.

Không ghi: phím, lệnh trong terminal, chữ trò chuyện, clipboard, nội dung file.

Xem trong cửa sổ (mục "Nhật ký") và `pholink log` (lọc theo thiết bị bằng `--device`). Không có đường nào từ trình duyệt đọc được.

Giới hạn phải nói rõ: ai điều khiển được máy với tài khoản đó thì sửa được tệp. Nhật ký giúp người dùng thấy, không phải bằng chứng.

Ghi hỏng không được cản việc ngắt kết nối. Hàng đợi có trần, tràn thì ghi một dòng "đã bỏ N sự kiện".

## 3. Đánh thức máy khác

Lúc đăng nhập máy B, trang nhận MAC và mạng của B (card thật, IPv4 riêng), lưu cạnh B trong trình duyệt. B tắt thì trang hỏi một máy A đang bật, mà thiết bị này ghép rồi, gửi gói đánh thức.

- A chỉ nhận MAC. Địa chỉ gửi do A quyết: broadcast của các mạng riêng của A. Không có IP công cộng (lỗi đã thấy ở Lunaris).
- Tắt sẵn trên A, bật trong cửa sổ. Chỉ thiết bị có quyền điều khiển A.
- Mỗi thiết bị 1 lần mỗi 5 giây, tối đa 4 MAC, có báo ở A và ghi nhật ký.
- Bản đầu: cả A và B chạy Linux.
- Không cần A và B biết nhau.
- B phải bật Wake-on-LAN trong BIOS và card mạng; Wi-Fi thường không được. Trang nói vậy.

## 4. Nhận file

Một chiều: thiết bị gửi vào máy. Không liệt kê, không đọc, không xóa.

- Tắt sẵn theo thiết bị; khi bật, **mỗi file đều hỏi** tại máy: tên, cỡ, từ ai. Chỉ bấm bằng chuột, như câu hỏi terminal. Không có "luôn cho".
- Thư mục cố định `~/Downloads/PhoLink`, tạo 0700, từ chối nếu là symlink hoặc thuộc user khác. Trong thư mục đó mở bằng `openat` với `O_NOFOLLOW | O_EXCL`, quyền 0600, không bit chạy.
- Tên: chỉ phần cuối, bỏ ký tự điều khiển và đổi chiều, không bắt đầu bằng dấu chấm, tối đa 120 ký tự; trùng thì thêm số. Trên Windows bỏ tên thiết bị (`CON`, `NUL`), dấu `:` và dấu chấm hay khoảng trắng cuối, và gắn Mark of the Web.
- Tối đa 50 MB một file, một file một lúc, còn ít nhất 500 MB đĩa trống, 20 file một giờ.
- Ghi vào tên tạm, đủ cỡ và đúng SHA-256 mới đổi tên. Mất quyền, ngắt, hết phiên thì xóa phần dở.
- Không mở, không chạy, không xem trước. Cửa sổ có nút mở thư mục.
- Bản đầu chỉ có trên Linux. Không có trên dịch vụ hệ thống và dịch vụ Windows (chạy SYSTEM), tới khi tách được quyền.

## Thứ tự

Nhật ký trước (ba cái kia đều ghi vào đó), rồi chỉ xem, rồi đánh thức, cuối cùng là file.

## Đã cân nhắc và bỏ

- Cờ "chỉ xem" ngay trong bản ghi thiết bị: đơn giản hơn, nhưng hạ cấp agent là thành điều khiển được.
- File hai chiều: đọc file từ xa là rò rỉ dữ liệu, rủi ro khác hẳn.
- Các máy PhoLink tin nhau để đánh thức: thêm một quan hệ tin cậy chỉ để gửi 102 byte.
- Nhật ký gửi đi nơi khác: không có máy chủ, và là dữ liệu riêng tư.
