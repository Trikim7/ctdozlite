# ctdozlite — security hardening fork

Bản fork của [ctdoteam1110/ctdozlite](https://github.com/ctdoteam1110/ctdozlite), một Zalo client không chính thức viết bằng Rust với GUI và TUI. Giữ nguyên giấy phép MIT / Apache-2.0 và ghi nhận tác giả gốc.

**Phiên bản mã nguồn của fork: 0.2.5.** Các bản EXE/DEB/DMG từ repository gốc không chứa những sửa đổi dưới đây. Không dùng chúng để đánh giá bản fork.

## Bản 0.2.5 — sửa gửi tài liệu bị chờ quá hạn

- Nhận đường dẫn HTTPS trên CDN tài liệu `dlfl.vn` do Zalo trả qua `file_done`; vẫn chặn miền giả mạo, cổng lạ và URL chứa tài khoản/mật khẩu. Danh sách miền được gửi thông tin đăng nhập không thay đổi.
- Đọc phản hồi hoàn tất dạng đơn, mảng và lớp bọc JSON từ socket/polling; ghép theo đúng tài khoản và mã tệp, giới hạn dung lượng xử lý.
- Công cụ `send_file_check --inspect|--send-file TÊN_LIÊN_HỆ ĐƯỜNG_DẪN` dùng chung luồng gửi của app, yêu cầu tên khớp duy nhất, lưu tin khi máy chủ xác nhận và kiểm tra lại tệp bằng SHA-256. Đóng app trước khi chạy; chỉ dùng `--send-file` khi đã được người dùng yêu cầu gửi.

## Bản 0.2.4 — gỡ đồng bộ dự phòng V1

Gỡ đường dự phòng Android V1, nút thử V1, bộ đọc snapshot và phụ thuộc OpenSSL trực tiếp. Đồng bộ điện thoại tiếp tục dùng V2; không tự chuyển giao thức. Giữ các cải tiến ổn định khung chat, cache texture, camera và trạng thái đã xem. Chuyển tiếp control qua HTTP polling cho V2 bên cạnh WebSocket.

## Bản 0.2.3 — ổn định khung chat và đồng bộ Android dự phòng

- Giữ kích thước ảnh/video/sticker và ảnh liên kết ngay từ lúc chờ tải, kể cả khi ảnh tải lỗi. Lưu kích thước media trong lịch sử mã hóa. Khi đọc tin cũ, giữ mốc tin nhắn và vị trí trong vùng nhìn thay vì để cửa sổ 150 tin trượt theo tin mới. Khi đang ở cuối hội thoại, căn lại đáy trong cùng lượt vẽ.
- Cache ưu tiên giữ ảnh đang hiển thị qua các khung hình, vẫn giữ giới hạn cứng 64 MiB/256 texture. Không tăng ngân sách theo cách bảo vệ texture của upstream.
- Đường dự phòng Android V1 từng thử ở bản này đã được gỡ trong 0.2.4 theo yêu cầu người dùng.
- Camera tắt không phát H.264 thay thế và xóa khung IDR đã giữ. Camera bật nhưng chưa có khung thực cũng không tạo hình giả. Các mẫu H.264 chỉ còn dùng trong kiểm thử.

Tham khảo chọn lọc upstream: [giữ kích thước media](https://github.com/ctdoteam1110/ctdozlite/commit/9e548e1), [cuộn và texture](https://github.com/ctdoteam1110/ctdozlite/commit/a4f9b6b), [camera-off](https://github.com/ctdoteam1110/ctdozlite/commit/c810402). Không nhập toàn bộ refactor upstream.

## Bản 0.2.2 — đã xem, gửi tệp và ổn định

- Gửi mốc đã xem qua seenv2 khi hội thoại mở và cửa sổ có focus; nhận mốc đọc của chính tài khoản từ clearUnreads qua polling/socket. Retry có giới hạn, chỉ ghi nhận xác nhận máy chủ khi mã thành công. Không dùng thông báo người khác đã đọc làm mốc đọc của bản thân.
- Dán nhiều ảnh liên tiếp giữ tệp tạm đến khi gửi/hủy; ảnh từ hộp chọn tệp nhận chú thích. Một lượt gửi tại một thời điểm, hiện tiến độ theo tệp, giữ tệp lỗi để thử lại thủ công.
- Gọi thoại không khởi tạo camera hoặc bộ giải mã video. Camera chỉ bật/tắt trong cuộc gọi video và không đổi loại cuộc gọi khi tắt.
- Tải danh sách sticker thực từ Zalo, cache có hạn dùng, sửa kẹt trạng thái tải lỗi và bỏ kết quả tìm kiếm cũ. Sticker vẫn hiển thị ảnh tĩnh.
- Giới hạn 24 tác vụ ảnh chờ, 3 lượt tải/giải mã, thu sticker về 256px; hàng đợi gói video giảm từ 120 còn 8. Các giới hạn này không phải giới hạn tổng RAM ứng dụng.
- Linux glibc giới hạn số arena qua launcher và trả trang nhớ đã giải phóng sau khi luồng lưu lịch sử hoàn tất, giảm phần RAM giữ lại sau các đợt đồng bộ lớn.

Tham khảo API đọc từ [mã nguồn upstream](https://github.com/ctdoteam1110/ctdozlite/blob/main/src/chat.rs) và xử lý clearUnreads trong [unread.rs](https://github.com/ctdoteam1110/ctdozlite/blob/main/src/unread.rs). Cần đối chiếu thiết bị thật để xác nhận đồng bộ Android, gửi album và cuộc gọi đầu cuối.

## Bản 0.2.1 — tệp, album, thông báo và đọc tài liệu

- Linux chọn nhiều tệp cùng lúc; các lần chọn/dán danh sách tệp/kéo thả nối tiếp hàng chờ (tối đa 20 tệp). Ảnh tĩnh gửi cùng nhóm album, hiển thị lưới ảnh nếu có metadata album.
- Sync-v2 cho Android kiểm tra số lô, báo tiến độ từng đợt và hỗ trợ dừng khi chuẩn bị. Vẫn cần người dùng cho phép trên điện thoại; dữ liệu đã nhập được giữ lại.
- Lưu mốc đã đọc theo tài khoản/hội thoại, tránh cộng lại tin trước mốc khi polling. Trạng thái tắt thông báo được lấy định kỳ 30 giây và cập nhật máy chủ khi bấm menu hội thoại.
- Nút **Xem trước** trên thẻ tệp PDF, DOC/DOCX, XLS/XLSX/XLSM, Markdown và TXT (thêm CSV/TSV). Hiển thị văn bản hoặc bảng giới hạn, không phải bộ dựng tài liệu đầy đủ; PDF scan không OCR. Chỉ tải khi mở, tối đa 10 MiB, một tác vụ, tối đa 24.000 ký tự. Python 3 đọc OOXML không chạy macro; cần `poppler-utils` cho PDF và `catdoc` cho DOC/XLS cũ (có thể dùng `antiword` cho DOC).

## Bản 0.2.0 — tối ưu lịch sử và giao diện

Áp dụng chọn lọc ba cải tiến upstream: hiển thị 150 tin mới nhất và mở thêm theo trang, bỏ lượt polling không đổi và cache danh sách hội thoại, hợp nhất tin nhắn bằng chỉ mục ID. Tìm kiếm và lọc tin đánh dấu vẫn trên toàn bộ lịch sử đã nạp. Tách hội thoại theo ID, không tự chuyển lịch sử khi trùng tên hoặc ảnh đại diện. Giữ nguyên dữ liệu mã hóa và giới hạn ảnh/tệp hiện có.

Nguồn tham khảo: [cửa sổ chat](https://github.com/ctdoteam1110/ctdozlite/commit/a6656f4), [PR #136](https://github.com/ctdoteam1110/ctdozlite/pull/136), [chỉ mục hợp nhất](https://github.com/ctdoteam1110/ctdozlite/commit/ba2484e), [định danh hội thoại](https://github.com/ctdoteam1110/ctdozlite/pull/61).

## Bản 0.1.9 — soạn tin, gửi tệp và thông báo

Chọn hoặc kéo thả tệp để xem trước, rồi bấm Gửi. Nếu một tệp thất bại, ứng dụng giữ tệp đó và các tệp chưa gửi để thử lại thủ công. Menu ảnh đại diện có nút bật/tắt thông báo trên máy; bấm chuột phải vào hội thoại để tắt riêng. Menu tin nhắn có mục sao chép nội dung hoặc liên kết.

## Bản 0.1.8 — đăng nhập, đăng xuất và ổn định phiên

Có mục Đăng xuất / Đổi tài khoản trong ảnh đại diện và Cài đặt chung. Giữ lịch sử mã hóa, tách thư mục cho các tài khoản khác nhau; kết nối nền được khởi tạo sạch khi chuyển phiên. Lỗi mạng tạm thời không tự xóa phiên. Chặn làm mới trùng, tự nhả lượt polling khi bị hủy và giới hạn số sự kiện xử lý mỗi khung hình. Xem [chi tiết](docs/ACCOUNT_LIFECYCLE.md).

## Bản 0.1.7 — sửa gửi tệp

Chờ thông báo `file_done` chứa URL trước khi gửi tệp; hỗ trợ nhận qua socket và polling. Dán, kéo thả và chọn tệp dùng chung bộ tải lên tuần tự. Lỗi hiện ngay trong hội thoại; chỉ báo thành công khi có mã tin nhắn máy chủ. Xem [ghi chú kiểm thử](docs/ATTACHMENT_SEND.md).

## Bản 0.1.6 — clipboard, tiếng Việt và biệt danh

- Ctrl+V / Shift+Insert và menu Dán nhận ảnh, danh sách tệp từ trình quản lý tệp và văn bản. Ảnh/tệp có xem trước, hủy hoặc gửi; tối đa 20 tệp/lần. Chỉ gửi khi người dùng bấm Gửi/Enter. Tệp ảnh tạm riêng được xóa khi hủy hoặc khi tác vụ gửi kết thúc.
- Đọc clipboard ở background với timeout và giới hạn kích thước. X11 dùng xclip, Wayland dùng wl-paste; giữ nguyên đường dán ảnh Windows đã có. Tệp upload hiện tối đa 128 MB để chặn tăng RAM từ multipart encoder cũ.
- Vá winit 0.30.13 để nhận preedit Bamboo sau từng lần chốt từ: từ thứ hai trở đi hiện ngay khi đang gõ. Vẫn phân biệt Enter chốt dấu với Enter gửi tin.
- Lấy danh sách biệt danh Zalo theo trang, tự làm mới, tìm theo cả tên gốc/biệt danh và hiển thị biệt danh ở danh sách, tiêu đề và khung thông tin hội thoại. Biệt danh lưu cache mã hóa riêng, không đổi ID hoặc gộp người dùng chỉ vì trùng biệt danh.

## Bản 0.1.5 — cài đặt, avatar và thiết bị gọi

- Khung cài đặt nằm gọn trong cửa sổ, tách vùng menu/nội dung, cuộn độc lập; cửa sổ nhỏ dùng menu chọn mục. Đối chiếu bố cục settings của Zalo Web qua REA; không nhúng client Web vào app.
- Avatar lấy toàn bộ vùng vuông ở giữa ảnh rồi thu nhỏ 128px, không cắt một mảnh nhỏ khiến mặt bị phóng lớn. Ưu tiên avatar nhóm thay vì ảnh nền; cho phép retry avatar lỗi sau thời gian chờ và kiểm tra redirect media.
- Kiểm tra micro, loa, Opus, H.264 và camera theo yêu cầu trong cài đặt. Thêm chọn loa/tai nghe sử dụng cho cuộc gọi; danh sách thiết bị được lưu tạm, không quét liên tục.
- Giữ nguyên giới hạn ảnh và hàng đợi lưu lịch sử của 0.1.4. Không thêm framework, dịch vụ nền hay thư viện nặng. `call_check` chỉ kiểm tra khả năng tại máy, không thực hiện cuộc gọi hoặc ghi âm/quay camera.

## Bản 0.1.4 — giảm tăng RAM khi mở lịch sử lớn

- Chỉ tải ảnh/sticker gần vùng đang xem; bộ đệm texture giữ tối đa 64 MiB / 256 ảnh và loại ảnh ít dùng. Đây là giới hạn bộ đệm ảnh, không phải tổng RAM ứng dụng.
- Tối đa 3 lượt tải/giải mã ảnh; giữ giới hạn cả khi ảnh đã giải mã đang chờ giao diện. Ảnh trong hội thoại thu nhỏ tối đa 640px; mở ảnh lớn vẫn dùng bản 1600px. Không giải mã lại cùng tệp ba lần.
- Lưu lịch sử bằng một luồng duy nhất, gộp thay đổi trong mỗi khung hình và thay snapshot chờ bằng bản mới nhất; không tạo thêm một tác vụ ghi toàn bộ lịch sử cho từng sự kiện.
- Ánh xạ đồng bộ điện thoại chỉ giữ metadata hội thoại. Xác thực cache cũ khi lưu không dựng thêm toàn bộ lịch sử vào RAM. Hàng đợi khung hình cuộc gọi cũng được giới hạn.

## Bản 0.1.3

- Hiển thị giờ Việt Nam (GMT+7), sửa cả giờ trong cache cũ; hội thoại chưa có tin nhắn không hiện giờ giả.
- Lấy tên nhóm theo lô và giữ tên thật bắt đầu bằng “Nhóm”. Kiểm tra đọc trực tiếp đã nhận đủ tên của 215/215 nhóm trên tài khoản thử.
- Hỗ trợ IME trên Linux với bản vá egui-winit; đã thử nhập “tiếng việt” bằng IBus Bamboo trên X11. Enter chốt dấu không gửi tin; Enter tiếp theo mới gửi.
- Tự tải lịch sử còn trên máy chủ cho nhóm và Cloud, có tiến độ, dừng/thử lại và lưu từng trang vào kho mã hóa. Tin cũ không tăng số chưa đọc. Máy chủ có thể từ chối các trang cũ; giao diện báo số hội thoại chưa tải được.
- Đồng bộ trực tiếp từ Android qua sync-v2: dùng kết nối socket hiện có, xác nhận trên điện thoại, giải mã từng lô và lưu vào kho lịch sử mã hóa. Lần thử thật đã nhận/lưu 6.148 tin trước khi gặp tranh chấp SQLite do nhiều cửa sổ app cùng mở. Chưa coi toàn bộ lịch sử đã đồng bộ xong.
- Nút X thoát ứng dụng; chỉ mở một cửa sổ cho mỗi thư mục dữ liệu. Khi bấm mở lần nữa, đưa cửa sổ đang chạy lên trước.
- Ảnh hiển thị trong hội thoại, video có khung phát, tạm dừng/phát tiếp và âm thanh; tệp video tải tạm được xóa khi dừng/đóng. Cần FFmpeg và FFplay trên PATH; giới hạn video 256 MB.
- Ghi lịch sử theo giao dịch SQLite cho mỗi lô để tránh ghi dở dang và giảm tranh chấp.

Đồng bộ Android cần Node.js 24+ để chạy adapter giải mã riêng qua pipe; không dùng Electron. Thành phần JS/WASM công khai của Zalo được tải vào `phone_sync_runtime`, kiểm tra SHA256 trước khi dùng, không phân phối trong repo/bộ cài. Khóa chuyển lịch sử chỉ tồn tại trong bộ nhớ của helper; không ghi khóa vào cache hay log. Đây là ngoại lệ tùy chọn cho mục tiêu client Rust gọn nhẹ. Tài khoản hiện tại đã thử được metadata, xác nhận Android và nhập tin thật; còn cần thử việc hoàn tất toàn bộ và các trường hợp mất kết nối.

## Đã cải tiến

- Mã hóa `session.json` bằng AES-256-GCM với nonce ngẫu nhiên cho mỗi lần ghi. Khóa ngẫu nhiên 256-bit nằm trong kho khóa hệ điều hành, không nằm cạnh tệp phiên.
- Dùng Windows Credential Manager, macOS Keychain hoặc Linux Secret Service. Nếu kho khóa không hoạt động, không lưu phiên dạng văn bản; phiên hiện tại có thể tiếp tục trong RAM. Giao diện báo cần đăng nhập lại lần sau.
- Đặt dữ liệu vào thư mục riêng của người dùng; trên Unix giới hạn thư mục `0700`, tệp phiên `0600`. Ghi phiên và JSON cache bằng thay thế nguyên tử; có khóa tệp để điều phối nhiều tiến trình.
- Tắt log tín hiệu cuộc gọi, log VoIP và nội dung request/response mặc định, kể cả khi chỉ bật `--dev`. Không để lộ tiền tố cookie hoặc khóa trong hàm che bí mật.
- Chỉ gửi các request xác thực và tải tệp qua HTTPS tới `zalo.me`, `zaloapp.com` hoặc tên miền con đúng ranh giới; WebSocket phải dùng WSS. Chặn userinfo, cổng khác 443 và redirect của HTTP client có cookie.
- Mã hóa AES-256-GCM các trường nhạy cảm trong SQLite (tin nhắn, người gửi, tên hội thoại, dữ liệu trích dẫn/liên kết) và toàn bộ cache hội thoại. Khóa lịch sử tách khỏi khóa phiên, lưu trong kho khóa hệ điều hành. Mỗi trường gắn với ID và tên cột để phát hiện việc tráo dữ liệu.
- Tự chuyển lịch sử cũ trong giao dịch SQLite, dọn trang trống sau chuyển đổi và giữ nguyên dữ liệu khi chuyển lỗi. Không ghi đè lịch sử không giải mã được. ID, thời gian, số lượng và cấu trúc SQLite vẫn nhìn thấy; ảnh, sticker và tệp đính kèm chưa mã hóa. Xem [thiết kế mã hóa lịch sử](docs/HISTORY_ENCRYPTION.md).
- Đồng bộ phiên bản gói, ghim GitHub Actions theo commit và tạo chứng thực nguồn build cho các bản phát hành tương lai.

## Build

Cần Rust stable, CMake, trình biên dịch C/C++, pkg-config; trên Linux cần các gói phát triển ALSA/X11/XKB. FFmpeg chỉ cần khi gọi video. Ví dụ Ubuntu:

```bash
sudo apt install build-essential cmake pkg-config libasound2-dev \
  libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-dev \
  libssl-dev libgtk-3-dev zenity xclip wl-clipboard ffmpeg

git clone https://github.com/Trikim7/ctdozlite.git
cd ctdozlite
CMAKE_POLICY_VERSION_MINIMUM=3.5 cargo build --release --locked --bin zalo-rust
./target/release/zalo-rust --gui
```

Trên Windows dùng Visual Studio Build Tools (Desktop development with C++), CMake và `cargo build --release --locked --bin zalo-rust`. Trên macOS dùng Xcode Command Line Tools, CMake và pkg-config.

```bash
cargo test --locked
cargo run --locked --bin zalo-rust -- --version
```

Kiểm thử tích hợp kho khóa thật là opt-in, tạo rồi xóa một entry thử nghiệm; không đăng nhập Zalo:

```bash
cargo test --locked --lib native_vault_roundtrip -- --ignored --exact secure_session::tests::native_vault_roundtrip
```

## Dữ liệu và chuyển từ bản gốc

Ứng dụng in đường dẫn dữ liệu khi khởi động. Mặc định trên Linux là `$XDG_DATA_HOME/ctdozlite` hoặc `~/.local/share/ctdozlite`; trên Windows và macOS dùng đường dẫn dữ liệu riêng do hệ điều hành cung cấp.

Đăng nhập QR lại là cách chuyển phiên được khuyến nghị. App không tự quét hay sao chép dữ liệu trong thư mục cũ. Nếu chủ động sao chép `session.json` cũ vào thư mục dữ liệu mới, loader chỉ chấp nhận phiên sau khi đã thay tệp gốc bằng bản mã hóa thành công. Khi kho khóa bị khóa, tệp cũ được giữ nguyên và không được dùng để khôi phục phiên. Việc thay tệp không bảo đảm xóa sạch bản văn bản khỏi SSD, bản sao lưu hoặc lịch sử đồng bộ.

Các công cụ chẩn đoán chạy từ terminal không đổi thư mục làm việc; phải chỉ định đúng tệp phiên hoặc chạy tại thư mục dữ liệu. Khóa gắn với đường dẫn tuyệt đối của tệp; không thể chuyển tệp mã hóa sang máy hoặc thư mục khác rồi dùng ngay.

## Chẩn đoán nhạy cảm

`--dev` chỉ bật giao diện chẩn đoán với nội dung nhạy cảm bị ẩn. `--dump` / `--dump-raw` bị từ chối trừ khi có lựa chọn riêng:

```bash
CTDOZLITE_SENSITIVE_LOGS=1 ./target/release/zalo-rust --gui --dev
```

Chỉ dùng lựa chọn này với tài khoản thử nghiệm. Nó cho phép các đường log tín hiệu/VoIP; không gửi log, database hay tệp phiên lên GitHub. Dùng `ZALO_VOIP_LOG=off` để tắt riêng log gói VoIP.

## Giới hạn còn lại

Đây là một đợt cải tiến bảo mật, không phải chứng nhận app an toàn. Chưa kiểm chứng tính tương thích với Zalo thật, cuộc gọi, camera/microphone hay tính ổn định của giao thức. Mã hóa phiên không bảo vệ trước mã độc chạy cùng tài khoản hệ điều hành. Bản fork không bổ sung tính năng tự cập nhật chưa có trong nguồn công khai.

Xem [SESSION_SECURITY.md](SESSION_SECURITY.md) và [docs/SECURITY_HARDENING.md](docs/SECURITY_HARDENING.md) để biết thiết kế, kiểm thử và các cảnh báo thư viện còn lại.
