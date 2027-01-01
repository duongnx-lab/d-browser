# D-Browser

Trình duyệt web gọn nhẹ viết bằng Rust cho Windows 10/11 (64-bit). Nhà phát triển: Thái Dương.

Nhân hiển thị là WebView2 (Chromium), có sẵn trong Windows 11 và được Windows Update vá bảo mật.

## Dùng ngay

Chạy `D-Browser-Setup.exe` để cài (cho riêng tài khoản Windows của bạn, không cần quyền quản trị). Bản cài tự cập nhật khi có phiên bản mới. Gỡ trong Cài đặt Windows, mục Ứng dụng.

Không muốn cài thì mở thẳng `D-Browser.exe`, giữ `WebView2Loader.dll` và thư mục `tools` nằm cạnh. Bản này chỉ báo khi có phiên bản mới, không tự thay.

| Phím | Việc |
|---|---|
| Ctrl+T / Ctrl+W / Ctrl+Shift+T | Mở / đóng / mở lại tab |
| Ctrl+Tab, Ctrl+1..9 | Chuyển tab |
| Ctrl+L, F6 | Tới thanh địa chỉ |
| Ctrl+Shift+N | Cửa sổ ẩn danh |
| Ctrl+J / Ctrl+D | Bảng tải xuống / lưu dấu trang |
| Ctrl + / Ctrl − / Ctrl 0 | Phóng to / thu nhỏ / về mức mặc định |
| Alt+Home | Trang chủ |
| F8 | Chia đôi màn hình, bấm lần nữa để thôi |
| F9 | Bật, tắt chế độ đọc |
| Ctrl+H / Ctrl+Shift+O / Ctrl+Shift+B | Lịch sử / quản lý dấu trang / ẩn hiện thanh dấu trang |
| Ctrl+F, Ctrl+P, F5, F11 | Tìm, in, tải lại, toàn màn hình |

## Bảo vệ

- **Chặn quảng cáo, theo dõi**: `adblock-rust` (Brave) với EasyList, EasyPrivacy, uBlock Origin, ABPVN; tự cập nhật khi mở trình duyệt nếu bản đang dùng cũ hơn 6 giờ.
- **Cảnh báo lừa đảo**: khoảng 135.000 trang lừa đảo, giả mạo, phát tán mã độc, lấy từ hostsVN (trang nhắm vào người Việt) và HaGeZi Threat Intelligence Feeds; tự cập nhật mỗi 6 giờ trong lúc trình duyệt mở, mất mạng thì 10 phút sau thử lại. Đối chiếu ngay trên máy, địa chỉ bạn mở không gửi đi đâu. Danh sách không thể đủ mọi trang lừa đảo mới.
- **Link giả mạo**: nhận ra tên miền nhái ngân hàng, cơ quan nhà nước, sàn mua sắm, mạng xã hội (chèn thêm chữ, viết sai một chữ, dùng chữ cái trông giống, mánh ký tự @), chỉ bằng cách đọc địa chỉ trên máy. Có thể nhầm; bấm vẫn mở thì trang đó không bị hỏi lại.
- **Quét virus file tải về** bằng Microsoft Defender; máy dùng phần mềm diệt virus khác thì quét qua AMSI và Attachment Services của Windows. File có mã độc không mở được từ D-Browser. D-Browser không tự mang theo bộ diệt virus.
- **Tra cứu online**: gửi mã băm SHA-256 của file tới Team Cymru Malware Hash Registry (qua DNS trên HTTPS), và tới VirusTotal nếu bạn nhập khoá API của mình. Không gửi file hay tên file. Tắt được, không chạy ở cửa sổ ẩn danh. Hai dịch vụ này chỉ miễn phí cho mục đích phi thương mại.
- **Ẩn bảng hỏi cookie** bằng EasyList Cookie và uBlock Origin. Vài trang chỉ đóng được bảng hỏi bằng cách bấm nút đồng ý, khi đó bộ lọc bấm giúp. Tắt được riêng; tắt lá chắn ở trang nào thì bảng hỏi của trang đó hiện lại.
- **Gỡ mã theo dõi trong link** (utm_source, fbclid, gclid...) khi đi từ trang này sang trang khác và khi chép cả địa chỉ. Chuột phải vào link có thêm mục Chép link sạch.
- **Ưu tiên HTTPS**: tự nâng cấp http → https, hỏi trước khi vào trang không mã hoá.
- **Ẩn danh**: chế độ InPrivate của WebView2; cookie và bộ đệm mất khi đóng cửa sổ.
- **Tách biệt**: chương trình không nhận bất kỳ thông điệp nào từ trang web; giao diện chạy trong WebView riêng, có CSP, không điều hướng đi đâu được.
- **SmartScreen** bật; file tải về đều được đánh dấu "từ Internet" để Windows kiểm tra khi mở.
- **Mật khẩu và biểu mẫu**: WebView2 hỏi trước khi lưu mật khẩu, mã hoá theo tài khoản Windows. Tắt hoặc xoá trong Cài đặt. Cửa sổ ẩn danh không lưu.
- **Quyền** camera, micro, vị trí, đọc nội dung đã sao chép, thông báo: hỏi từng trang, chọn Lần này / Luôn cho phép / Chặn. Xem và đổi lại ở bảng Chặn quảng cáo và quyền. Cửa sổ ẩn danh không lưu lựa chọn.
- **Khoá trình duyệt** bằng mã (lưu dạng băm Argon2) hoặc Windows Hello, tự khoá khi không dùng máy. Khoá này che cửa sổ, không mã hoá dữ liệu trên ổ đĩa. Quên mã thì phải xoá `%LOCALAPPDATA%\D-Browser`.
- **DNS mã hoá** (Cloudflare, Google, Quad9...) hoặc **proxy riêng** HTTP/SOCKS5 trong mục Mạng, đổi xong cần mở lại trình duyệt. Khi dùng proxy thì torrent bị tắt để không lộ IP. Khi dùng DNS mã hoá, torrent vẫn dùng DNS của Windows.
- **WebRTC** được cấu hình không lộ IP nội bộ.
- **Công cụ ngoài** chỉ tải từ nơi phát hành chính thức (GitHub; riêng sherpa-onnx từ PyPI), sai SHA-256 thì huỷ. aria2c.exe còn bị kiểm mã băm mỗi khi bộ tăng tốc khởi động.

## Tải xuống

- File từ 2 MB trở lên, máy chủ cho chia đoạn: aria2 tải tối đa 16 kết nối. Còn lại: WebView2 tải thường.
- Đóng trình duyệt giữa chừng, lần sau mở lại bấm **Tiếp tục**. Link cần đăng nhập hoặc có hạn có thể phải tải lại từ trang gốc.
- Torrent: bấm link magnet, link .torrent, hoặc dán vào bảng Tải xuống; chọn được từng file. Mọi người cùng tải một torrent nhìn thấy địa chỉ IP của nhau.
- Video: yt-dlp + FFmpeg + Deno, cài một lần trong bảng **Tải video**.

## Gửi nhận với điện thoại qua Wi-Fi

Menu, Điện thoại: máy tính hiện mã QR, điện thoại quét bằng camera là mở được trang gửi nhận, không cần cài ứng dụng.

- Hai máy phải cùng mạng (hoặc điện thoại nối vào Wi-Fi do máy tính phát). File đi thẳng giữa hai máy, không lên Internet.
- Điện thoại gửi lên: ảnh, video, file bất kỳ, vào thư mục `Từ điện thoại` trong nơi lưu file tải về. Rớt mạng thì tự gửi tiếp từ chỗ dở.
- Máy tính gửi sang: chọn file, kéo thả vào bảng, hoặc bấm "Gửi sang điện thoại" ở file vừa tải. Gửi được cả chữ và link.
- Lần đầu cần cho phép qua tường lửa Windows (hỏi quyền quản trị). Luật chỉ mở cổng 47800-47809 cho máy trong cùng mạng; muốn gỡ thì xoá luật "D-Browser gui nhan file qua Wi-Fi" trong tường lửa Windows.
- Mỗi lần bật có một mã mới trong đường dẫn; điện thoại chỉ thấy file đã chọn. Tự tắt sau 20 phút không dùng. Dữ liệu trong mạng không được mã hoá, nên chỉ dùng ở mạng tin cậy.

## Trang khởi động, trang chủ, giao diện

- **Tìm bằng giọng nói** (tiếng Việt): bấm nút mic ở ô tìm kiếm rồi nói, dứt lời thì tự tìm. Nói "mở YouTube" hay "vào Facebook" thì mở thẳng trang trùng tên trong dấu trang. Lần đầu cần tải bộ nhận giọng nói (78 MB, chiếm 101 MB); sau đó việc nhận chữ chạy trên máy trong một tiến trình riêng, không ghi âm ra đĩa và không gửi giọng nói đi đâu. Gỡ trong Cài đặt, mục Tìm kiếm bằng.
- **Trang mẫu**: YouTube, Facebook, Gmail, Google Drive, Zalo, VnExpress, 24h, Google Maps, TikTok, Shopee được thêm một lần vào trang khởi động dưới dạng dấu trang thường, sửa và xoá được. Biểu tượng của các trang này lấy qua dịch vụ biểu tượng của Google.
- **Thời tiết** trên trang khởi động: hiện tại, 24 giờ tới, 7 ngày tiếp theo. Chọn một trong 34 tỉnh thành (tìm được cả tên cũ trước khi sáp nhập) hoặc định vị bằng Windows. Số liệu của [Open-Meteo](https://open-meteo.com/) (CC BY 4.0, miễn phí cho mục đích phi thương mại); chỉ toạ độ làm tròn khoảng 1 km được gửi đi, và chỉ khi bạn đã chọn nơi.
- **Lịch âm Việt Nam** tính ngay trên máy theo múi giờ UTC+7: ngày âm, can chi, tiết khí, giờ hoàng đạo, ngày lễ. Bấm vào để xem cả tháng. Thuật toán của Hồ Ngọc Đức.
- **Màu chủ đề**: 13 màu có sẵn hoặc màu tự chọn, đều có bản sáng và tối. Cửa sổ ẩn danh giữ màu tím riêng.
- **Chế độ dành cho nhà phát triển** (trong bảng Tiện ích hoặc cuối bảng cài đặt, mặc định tắt): F12 và mục Kiểm tra mở được công cụ của trang; bảng Tiện ích có thêm Tải tiện ích đã giải nén, mã tiện ích, Tải lại, Kiểm tra, Mở thư mục.
- Trang khởi động có 5 ảnh nền vẽ riêng cho D-Browser (mặc định đổi theo giao diện sáng/tối), chế độ mỗi ngày một ảnh, và thêm ảnh của bạn. Bấm Tuỳ chỉnh ở góc phải dưới.
- Dấu trang trên trang khởi động: bấm Thêm để thêm, rê chuột bấm bút chì (hoặc chuột phải) để sửa hay xoá, kéo để đổi chỗ.
- Nút trang chủ (Alt+Home). Khi mở ứng dụng chọn được: mở lại các tab lần trước, trang khởi động, hoặc trang chủ của bạn.
- Giao diện sáng, tối hoặc theo hệ thống. Ngôn ngữ hiển thị: Tiếng Việt, English.
- Thu phóng bằng Ctrl + / Ctrl − / Ctrl 0, Ctrl và lăn chuột, hoặc trong menu. Mức phóng được nhớ riêng cho từng trang.
- Tìm kiếm mặc định bằng Google, đổi được trong cài đặt.

## Không gian làm việc, xem nhanh, ghi chú

- **Không gian làm việc**: mỗi công trình một bộ tab riêng, có tên và màu. Bấm nút ở đầu hàng tab để đổi, tạo, sửa. Chuột phải vào tab để chuyển sang không gian khác. Tab của không gian đang ẩn vẫn chạy và tự ngủ theo cài đặt; mở lại trình duyệt thì chỉ nạp khi cần. "Chung" theo cài đặt khởi động, các không gian có tên luôn được nhớ. Mỗi lúc chỉ một cửa sổ dùng được không gian làm việc, cửa sổ ẩn danh thì không. Không gian không tách tài khoản: mọi không gian dùng chung cookie.
- **Xem nhanh link**: giữ Alt và bấm link, hoặc chuột phải chọn Xem nhanh. Trang mở trong khung nổi, có đủ chặn quảng cáo và cảnh báo lừa đảo. Esc để đóng, Ctrl+Enter để giữ thành tab, hoặc Đặt cạnh để chia đôi màn hình.
- **Dịch đoạn bôi đen**: chuột phải, Dịch. Một bảng nhỏ hiện cạnh con trỏ, bên trong là trang Google Dịch chính thức với đoạn chữ đó. Đổi ngôn ngữ đích ngay trên bảng hoặc đặt trong cài đặt; ghim được để không tự đóng. Đoạn chữ (tối đa 5.000 ký tự) được gửi tới Google như khi bạn tự mở Google Dịch.
- **Ghi chú**: bôi đen, chuột phải, Lưu vào ghi chú. Nguồn và ngày giờ được ghi kèm; Mở nguồn thì trang mở lại đúng đoạn đó nếu trang chưa sửa. Tìm, sửa, lọc theo không gian, xuất ra Word. Lưu ở `notes.json` trên máy, không gửi đi đâu, có trong bản sao lưu.

## Tab, dấu trang, dịch, chụp

- Gõ ở thanh địa chỉ hoặc ô tìm kiếm: gợi ý từ lịch sử, dấu trang, tab đang mở và từ khoá của công cụ tìm kiếm (Google, Bing, DuckDuckGo). Gợi ý từ khoá gửi nội dung đang gõ cho công cụ tìm kiếm; tắt được trong Cài đặt, không chạy ở cửa sổ ẩn danh, không gửi địa chỉ hay email.
- Chuột phải ở hai ô này: cắt, chép, dán, dán và mở, xoá hết.
- Chia đôi màn hình: bấm nút hai ô trên thanh công cụ (F8), rồi gõ địa chỉ hoặc chọn tab đang mở cho nửa còn lại. Kéo vạch giữa để chỉnh bề rộng. Chuột phải vào link để mở ở nửa bên cạnh. Cặp tab được nhớ khi mở lại.
- Thanh bên: Zalo, Messenger, Telegram và tối đa 12 trang bạn chọn, mở cạnh trang đang xem. Trang vẫn chạy khi ẩn để báo số tin mới; Trang rộng hơn cột thì tự thu nhỏ cho vừa. Chuột phải vào biểu tượng để sửa, xoá hoặc tắt cho nhẹ RAM.
- Nhóm tab có tên và màu: chuột phải vào tab, chọn Thêm vào nhóm mới. Bấm nhãn nhóm để gập, chuột phải vào nhãn để đổi tên, đổi màu. Nhóm được nhớ khi mở lại.
- Tab nằm ở hàng ngang phía trên, ở cột bên trái, hoặc cột hẹp chỉ có biểu tượng.
- Chế độ đọc (F9 hoặc nút cuốn sách ở thanh địa chỉ): chỉ giữ chữ và ảnh của bài, chỉnh được cỡ chữ, kiểu chữ, bề rộng, màu nền.
- Từ khoá tìm nhanh ở thanh địa chỉ: `yt` YouTube, `tv` Thư viện Pháp luật, `wiki`, `map`, `img`, `gt` Google Dịch, `sp` Shopee, `gh` GitHub. Thêm, sửa, xoá trong cài đặt.
- Sao lưu dấu trang, cài đặt, từ khoá, mức thu phóng và ảnh nền ra một file có mật khẩu (Argon2id và XChaCha20-Poly1305). Không gồm mật khẩu đã lưu, lịch sử, tiện ích, mã khoá, proxy. Quên mật khẩu thì không mở lại được.
- Mở lại các tab lần trước, kể cả khi máy tắt đột ngột; trang chỉ nạp khi bấm vào tab. Tab lâu không xem thì ngủ để giảm RAM.
- Chuột phải vào tab: ghim, tắt tiếng, nhân đôi, đóng các tab khác.
- Dịch trang sang 87 ngôn ngữ bằng Google Dịch. Google nhận địa chỉ trang rồi tự tải để dịch, nên trang cần đăng nhập không dịch được.
- Chụp phần đang xem, cả trang (PNG, tối đa 30.000 điểm ảnh chiều cao) hoặc PDF.
- Nhập dấu trang từ Chrome, Edge, Cốc Cốc, Brave, Vivaldi hoặc file HTML. WebView2 không cho nhập mật khẩu.
- Đặt làm trình duyệt mặc định, mở link magnet và file .torrent: Menu và cài đặt.

## Tiện ích Chrome

Mở trang tiện ích trên Chrome Web Store rồi bấm **Cài tiện ích này** ở thanh địa chỉ. D-Browser kiểm chữ ký của tác giả và liệt kê quyền trước khi cài. Tiện ích tự cập nhật; bản mới xin thêm quyền thì phải được bạn đồng ý.

Giới hạn của WebView2: chỉ chạy tiện ích Manifest V3; không chạy trong cửa sổ ẩn danh; vài tiện ích (ví dụ phần chỉnh riêng từng trang của Dark Reader) không nhận ra trang đang mở.

## Tự cập nhật

Mỗi lần mở, trình duyệt kiểm tra yt-dlp, Deno, danh sách tracker và tiện ích; có bản mới thì tự tải. FFmpeg nặng hơn 200 MB và ra bản mới mỗi ngày nên 30 ngày mới tải lại. aria2 ghim đúng một bản đã kiểm mã băm. Muốn kiểm tra tay: Cài đặt, mục Thành phần và cập nhật.

Bản cài đặt còn tự kiểm tra D-Browser mới ở <https://github.com/duongnx-lab/d-browser/releases>: tải bộ cài ở nền, đối chiếu SHA-256, rồi cài khi bạn đóng trình duyệt.

Dữ liệu nằm ở `%LOCALAPPDATA%\D-Browser`. Khi gỡ cài đặt, trình gỡ sẽ hỏi có xoá thư mục này không.

## Build

Trên Windows: cài [Rust](https://rustup.rs) và Visual Studio Build Tools (Desktop C++), chạy `build.ps1`. Có thêm [NSIS 3](https://nsis.sourceforge.io) thì script tạo luôn bộ cài trong `phat-hanh`.

Phát hành bản mới: tăng số phiên bản trong `Cargo.toml` và `assets/app.rc`, chạy `build.ps1`, rồi tạo release trên GitHub với tag `v1.2.3` đúng số phiên bản, kèm hai file trong `phat-hanh` (`D-Browser-Setup.exe`, `SHA256SUMS.txt`). Máy đã cài sẽ tự nhận.

- `src/core`: phần lõi, kiểm thử bằng `cargo test`
- `src/win`: cửa sổ, tab, WebView2
- `ui/index.html`: toàn bộ giao diện
- `tools-src`: tạo lại biểu tượng và gói scriptlet của uBlock Origin
- `cargo build --features selftest`: bản tự kiểm tra, tự lái qua các tính năng

## Giấy phép

Mã nguồn theo GPL-3.0-or-later vì có nhúng scriptlet của uBlock Origin (GPL-3.0). Các thành phần khác: adblock-rust (MPL-2.0), danh sách EasyList (GPL-3.0 / CC BY-SA 3.0), ABPVN (GPL-3.0), hostsVN (MIT), HaGeZi DNS Blocklists (GPL-3.0), Mozilla Readability (Apache-2.0), qrcodegen (MIT), aria2 (GPL-2.0), yt-dlp (Unlicense), FFmpeg (GPL), Deno (MIT), sherpa-onnx (Apache-2.0), ONNX Runtime (MIT), mô hình tiếng Việt [viet_iter3_pseudo_label](https://huggingface.co/zzasdf/viet_iter3_pseudo_label) (Apache-2.0). aria2, yt-dlp, FFmpeg và Deno chạy như chương trình riêng.
