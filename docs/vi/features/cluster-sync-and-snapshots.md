# Đồng bộ cụm, Di chuyển từ bản gốc và Bản chụp cấu hình

Bao phủ trọn vòng đời vận hành dữ liệu không gian doanh nghiệp theo chuỗi **"Di chuyển hệ thống cũ -> Biên tập trên máy trạm cục bộ -> Phát hành lên cụm sản xuất -> Dự phòng và khôi phục theo chuẩn GitOps"**, GeoServer-RS tích hợp sẵn ba bộ công cụ kỹ thuật vận hành chuyên biệt.

---

## 1. Đồng bộ cụm và phiên bản từ xa (`/sync`)

![Ảnh chụp thực tế Đồng bộ cụm và phiên bản từ xa](/images/vi/15-sync.webp)

- **So sánh sai khác khai báo (Diff)**: Sau khi chọn phiên bản `gs-server` đích từ xa trên máy trạm hoặc nút điều phối chính, hệ thống tự động tính toán toàn bộ khác biệt có cấu trúc giữa cục bộ và từ xa đối với không gian làm việc, kho dữ liệu, lớp bản đồ, nhóm lớp bản đồ, kiểu hiển thị và quy tắc ACL (thêm mới / thay đổi / xóa bỏ / xung đột).
- **Bảo vệ xung đột bằng khóa lạc quan và đẩy nguyên tử**: Dựa vào số hiệu bản sửa đổi danh mục và `ETag` để phát hiện thay đổi đồng thời từ xa, ngăn ghi đè nhầm cấu hình sản xuất; sau khi xác nhận danh sách sai khác, nhấn `Apply` để đẩy gia tăng nguyên tử và lưu lại lịch sử đồng bộ đầy đủ phục vụ kiểm toán và truy vết.

---

## 2. Trình hướng dẫn di chuyển từ Java GeoServer nguyên bản (`/migration`)

![Ảnh chụp thực tế Trình hướng dẫn di chuyển từ Java GeoServer nguyên bản](/images/vi/16-migration.webp)

- **Phân tích tự động toàn bộ `data_dir`**: Trình phân tích phòng sạch đọc trọn vẹn không gian làm việc, không gian tên, kho dữ liệu vector/raster, lớp bản đồ, nhóm lớp bản đồ, kiểu hiển thị SLD, quy tắc bảo mật và cấu hình GWC từ thư mục dữ liệu bản gốc.
- **Quy trình kiểm tra trước đề cao an toàn**:
  - Cho phép bật **Chế độ kiểm tra trước (Dry-Run)** để xem trực quan danh sách thực thể sẽ nhập, quy tắc ánh xạ lại đường dẫn (`OLD_PREFIX=NEW_PREFIX`) cùng chi tiết chẩn đoán cho mọi mục chuyển đổi gần đúng hoặc chưa hỗ trợ.
  - Sau khi rà soát chính xác, nhấn một chạm để thực hiện nhập chính thức mà không cần tự viết kịch bản di chuyển.

---

## 3. Bản chụp cấu hình và Khôi phục phiên bản GitOps (`/snapshots`)

![Ảnh chụp thực tế Bản chụp cấu hình và Khôi phục GitOps](/images/vi/17-snapshots.webp)

- **Bản chụp khai báo dễ đọc cho cả người và máy**: Xuất một chạm toàn bộ danh mục không gian hiện tại (không gian làm việc, cấu hình kho dữ liệu, lớp bản đồ, nhóm lớp bản đồ, kiểu hiển thị và cấu hình dịch vụ) thành **tệp bản chụp YAML / JSON** có thứ tự sắp xếp tất định, sẵn sàng đưa vào kho Git để duyệt thay đổi (Code Review) và theo dõi lịch sử.
- **Che mờ khóa bí mật và chính sách nhập linh hoạt**: Tệp bản chụp xuất ra mặc định loại bỏ mật khẩu văn bản rõ; khi khôi phục hoặc nhập sang môi trường mới, hỗ trợ chọn chính sách `Skip` (bỏ qua mục đã tồn tại), `Overwrite` (ghi đè cập nhật) hoặc `Fail` (dừng khi gặp xung đột), giúp tái dựng toàn bộ danh mục dịch vụ trong vài giây khi phục hồi thảm họa hoặc nhân bản trung tâm dữ liệu.
