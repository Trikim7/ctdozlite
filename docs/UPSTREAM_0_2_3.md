# Kiểm tra bản 0.2.3

Áp dụng chọn lọc từ upstream 74a18d3, không hợp nhất toàn bộ nhánh.

## Khung chat

- Ảnh, video, sticker giữ nguyên chiều cao trước/sau khi có texture, kể cả khi texture bị gỡ; kiểm tra bằng egui headless.
- Cache giữ ảnh vùng đang xem qua lượt vẽ kế tiếp và vẫn tuân thủ ngân sách cứng; kiểm tra bằng 50 lượt chèn texture cạnh tranh.
- Cửa sổ Linux thật, dữ liệu giả 2.000 tin có ảnh/sticker, mạng bị chặn, tài khoản thử riêng:
  - Cuộn lên đọc tin cũ: offset trước và sau có tin mới cùng là 27408.83984375; cửa sổ tăng từ 150 lên 151 tin, không làm trượt phần đầu.
  - Mở thêm lịch sử: cửa sổ tăng lên 301 tin, sai lệch mốc hiển thị bằng 0 pixel.
  - Không yêu cầu vẽ lại thừa ở các khung hình đã ổn định.
  - Đang bám cuối hội thoại: khi chèn tin mới, offset được căn đúng đáy mới 28305.5, không vẽ lại thừa.

Các con số này là dữ liệu thử tổng hợp, không phải đo mọi hội thoại thật. Không suy ra đảm bảo tuyệt đối cho mọi loại nội dung hoặc môi trường hiển thị.

## Android V1

- Ba kiểm thử offline cho container: payload lớn được giải nén đúng, đường dẫn vượt thư mục bị từ chối, XZ thiếu/hỏng footer bị từ chối.
- V1 dùng public key phiên và thao tác xác nhận thông thường trên Android. Không tái sử dụng hoặc xuất khóa phiên Zalo.
- Bản sao tải xuống và SQLite giải nén nằm trong TempDir riêng và được xóa khi tác vụ kết thúc. Tin đã nhập vào kho đích được giữ lại khi dừng.
- Trường hợp không ánh xạ được hội thoại/người gửi được báo riêng. Chưa xác nhận nhập đầy đủ từ Android thật trong đợt kiểm thử này.

## Camera

Chỉ gửi access unit lấy từ camera. Không dựng luồng hình giả khi camera tắt hoặc chưa có dữ liệu camera; bỏ IDR đã giữ khi tắt. Không thực hiện cuộc gọi thật trong đợt kiểm thử này.
