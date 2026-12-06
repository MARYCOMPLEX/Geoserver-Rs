# Cấu hình dịch vụ, Giám sát vận hành và Đăng nhập xác thực

Bên cạnh năng lực biên tập và quản trị dữ liệu không gian, GeoServer-RS Studio cung cấp đầy đủ bảng điều khiển vận hành chuẩn sản xuất, bao phủ quản trị tham số theo từng giao thức, khả năng quan sát trạng thái thời gian thực, tự kiểm tra ngoại tuyến và xác thực đa phiên bản máy chủ.

---

## 1. Bật/tắt toàn cục và cấu hình tham số dịch vụ OGC (`/services`)

![Ảnh chụp thực tế cấu hình dịch vụ OGC](/images/vi/21-services.webp)

- **Quản trị tinh gọn theo từng giao thức**: Cho phép bật hoặc tắt độc lập **WMS / WFS / WMTS / WCS / OGC API** (khi tắt, điểm cuối giao thức tương ứng lập tức trả về `404 / ServiceDisabled`, thu hẹp bề mặt tấn công).
- **Hạn mức và siêu dữ liệu cấp dịch vụ**: Cấu hình tiêu đề công bố, tóm tắt, kích thước điểm ảnh tối đa cho mỗi lần kết xuất bản đồ, số đối tượng tối đa trên mỗi trang WFS, chế độ khử răng cưa mặc định và chính sách bộ nhớ đệm; hỗ trợ ghi đè cấu hình riêng theo từng không gian làm việc.

---

## 2. Cài đặt hệ thống toàn cục (`/settings`)

![Ảnh chụp thực tế cài đặt hệ thống toàn cục](/images/vi/22-settings.webp)

- **Cấu hình trang và vận hành**: Quản lý tập trung URL gốc của proxy công bố ra ngoài (`proxy_base_url`), bộ ký tự, độ chính xác số học, thông tin liên hệ và hạn mức chất lượng dịch vụ QoS đồng thời mặc định.
- **Tính năng riêng của trạm làm việc máy tính để bàn**: Ở chế độ `gs-desktop`, hỗ trợ quản lý nhiều hồ sơ thư mục `data_dir` cục bộ, chuyển đổi tùy chọn "giữ chạy nền ở khay hệ thống khi đóng cửa sổ", cũng như bật một chạm chế độ **chia sẻ mạng LAN an toàn** có bắt buộc xác thực.

---

## 3. Giám sát vận hành và Khả năng quan sát (`/observability`)

![Ảnh chụp thực tế bảng giám sát và chẩn đoán hệ thống](/images/vi/23-observability.webp)

- **Bảng chỉ số cốt lõi thời gian thực**: Tự động thu thập và trực quan hóa lưu lượng QPS, độ trễ phản hồi P50/P95/P99, số kết nối đồng thời đang hoạt động, mức sử dụng ngân sách bộ nhớ, số hiệu phiên bản bản chụp danh mục (`rev`) và tình trạng nhóm kết nối cơ sở dữ liệu.
- **Điểm cuối Prometheus tích hợp sẵn**: `/metrics` công bố trực tiếp chỉ số văn bản chuẩn Prometheus để kết nối ngay vào bảng điều khiển Grafana; `/healthz` và `/readyz` tương thích gốc với các đầu dò của Kubernetes.
- **Điều chỉnh mức nhật ký động không cần khởi động lại**: Cho phép thay đổi tức thì biểu thức lọc `tracing` ngay trên giao diện (ví dụ chuyển tạm thời từ `info` sang `gs_render=debug,info`) để truy vết nhanh các sự cố kết xuất bản đồ hoặc truy vấn SQL phức tạp mà không làm gián đoạn dịch vụ.

---

## 4. Giới thiệu và Danh mục mô-đun (`/about`)

![Ảnh chụp thực tế trang Giới thiệu GeoServer-RS](/images/vi/24-about.webp)

- Hiển thị trực quan phiên bản động cơ hiện tại, các cờ tính năng biên dịch, trạng thái sổ đăng ký các mô-đun lõi thuần Rust đã nạp (khỏe mạnh / suy giảm / vô hiệu hóa), tuyên bố giấy phép kép mã nguồn mở (`Apache-2.0 OR MIT`) và thuyết minh triển khai phòng sạch độc lập.

---

## 5. Đăng nhập xác thực hai chế độ (`/login`)

![Ảnh chụp thực tế trang đăng nhập xác thực](/images/vi/25-login.webp)

- Phục vụ truy cập vào máy chủ không giao diện và cụm triển khai từ xa, hỗ trợ đăng nhập bằng **tài khoản mật khẩu (Argon2id + JWT)** và **API Key**; trong khi khi truy cập động cơ tích hợp cục bộ từ ứng dụng máy tính để bàn, vỏ Tauri tự động hoàn tất bắt tay không cần nhập mật khẩu thông qua mã phiên bảo mật truyền qua `stdin`.
