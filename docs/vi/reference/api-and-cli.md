# Tra cứu nhanh lệnh CLI và Giao diện `/api/v1`

Tệp nhị phân đơn nhất `gs-server` tích hợp đầy đủ bộ công cụ dòng lệnh bao phủ vận hành dịch vụ, đăng ký dịch vụ hệ điều hành, bản chụp cấu hình, di chuyển từ bản gốc, bảo trì cơ sở dữ liệu, đặt lại tài khoản quản trị viên, tạo trước bộ nhớ đệm lát bản đồ và tra cứu hệ quy chiếu EPSG ngoại tuyến.

---

## 1. Tra cứu lệnh con CLI

| Lệnh | Mô tả | Ví dụ thường dùng |
| :--- | :--- | :--- |
| `serve` | Khởi chạy máy chủ dữ liệu không gian HTTP/HTTPS cùng Web Studio tích hợp | `gs-server serve --data-dir ./data --bind 0.0.0.0:8080` |
| `service` | Cài đặt / khởi động / dừng / gỡ bỏ dịch vụ Windows Service hoặc Linux systemd | `gs-server service install --name geoserver-rs --data-dir /var/lib/geoserver` |
| `config` | Kiểm định `geoserver.toml` hoặc nhập/xuất bản chụp danh mục YAML/JSON | `gs-server config validate --config /etc/geoserver/geoserver.toml` |
| `migrate-geoserver` | Tự động di chuyển dữ liệu từ thư mục `data_dir` của Java GeoServer nguyên bản | `gs-server migrate-geoserver --from /old/data_dir --data-dir ./new_data --dry-run` |
| `db` | Nâng cấp lược đồ CSDL, tự kiểm tra toàn vẹn, sao lưu nóng trực tuyến và chuyển đổi SQLite -> PostgreSQL | `gs-server db check --data-dir ./data` / `gs-server db backup --output backup.db` |
| `user` | Đặt lại hoặc tạo mới tài khoản quản trị viên cục bộ (băm Argon2id) | `gs-server user reset-admin --data-dir ./data --username admin` |
| `cache` | Khởi chạy tác vụ tạo trước lát bản đồ (Seed) hoặc xóa bộ nhớ đệm lát (Truncate) từ dòng lệnh | `gs-server cache seed --data-dir ./data --layer topp:states` |
| `crs` | Tra cứu định nghĩa hệ quy chiếu EPSG ngoại tuyến tích hợp (WKT / PROJ / JSON) | `gs-server crs info EPSG:4490` |
| `version` | In phiên bản, siêu dữ liệu bản dựng, cờ tính năng Cargo và danh mục mô-đun | `gs-server version` |

### Tham số và biến môi trường thường dùng của `serve`

| Tham số CLI | Biến môi trường | Giá trị mặc định / Mô tả |
| :--- | :--- | :--- |
| `--config <PATH>` | `GEOSERVER_RS_CONFIG` | Đường dẫn tệp cấu hình `geoserver.toml` (tham số toàn cục) |
| `--data-dir <PATH>` | `GEOSERVER_RS_DATA_DIR` | Thư mục gốc lưu danh mục không gian, SQLite, nhật ký và bộ nhớ đệm |
| `--bind <ADDR>` | `GEOSERVER_RS_BIND` | Địa chỉ lắng nghe (ví dụ `127.0.0.1:8080`, `0.0.0.0:8080`) |
| `--port <PORT>` | `GEOSERVER_RS_PORT` | Ghi đè cổng lắng nghe |
| `--tls-cert` / `--tls-key` | `GEOSERVER_RS_TLS_CERT` / `KEY` | Đường dẫn chứng chỉ và khóa riêng HTTPS `rustls` tích hợp (hỗ trợ tải nóng) |
| `--safe-mode` | — | Khởi chạy ở chế độ an toàn chỉ đọc, vô hiệu hóa phần mở rộng tùy chọn để xử lý sự cố |
| `--log-level` / `--log-format` | `GEOSERVER_RS_LOG_LEVEL` / `FORMAT` | Thiết lập mức lọc nhật ký và định dạng đầu ra `text` hoặc `json` |

---

## 2. Tổng quan mặt phẳng điều khiển quản trị `/api/v1/*`

Toàn bộ giao diện quản trị đều tuân thủ quy ước thống nhất sau:
- **Bắt buộc xác thực**: Hỗ trợ `Authorization: Bearer <JWT>`, `X-API-Key: <key>` hoặc HTTP Basic (nghiêm cấm truyền Token qua tham số truy vấn URL).
- **OpenAPI 3.1 kiểu hóa chặt chẽ**: Khi dịch vụ hoạt động, truy cập `/api/v1/openapi.json` để tải đặc tả hoặc mở `/api/v1/docs` để xem tài liệu tương tác Scalar ngoại tuyến tích hợp.
- **Định dạng lỗi chuẩn và khóa đồng thời**: Phản hồi lỗi tuân thủ chuẩn RFC 7807 `application/problem+json` có kèm `request_id`; các giao diện ghi hỗ trợ kiểm soát đồng thời lạc quan bằng `ETag` / `If-Match` và khóa lũy đẳng `Idempotency-Key`.

### Các nhóm điểm cuối cốt lõi

| Nhóm API | Đường dẫn tiêu biểu | Chức năng chính |
| :--- | :--- | :--- |
| **Xác thực và Phiên** | `POST /api/v1/auth/login` · `GET /api/v1/auth/me` · `POST /api/v1/auth/refresh` | Đăng nhập cấp phát JWT, truy vấn chủ thể hiện tại và vai trò |
| **Hệ thống và Giám sát** | `GET /api/v1/system/status` · `/metrics` · `PUT /api/v1/system/log-level` · `POST /reload` | Tình trạng sức khỏe, tổng hợp chỉ số, đổi mức nhật ký động, tải lại danh mục |
| **Danh mục không gian** | `/api/v1/workspaces` · `/stores` · `/layers` · `/layer-groups` | Toàn bộ thao tác CRUD, kiểm tra kết nối, liệt kê lớp gốc, xuất bản hàng loạt, tính khung bao tọa độ |
| **Động cơ kiểu hiển thị** | `/api/v1/styles` · `POST /validate` · `POST /convert` · `POST /preview` · `POST /{id}/rollback` | Kiểm định SLD/MapLibre, báo cáo chuyển đổi hai chiều, xem trước tức thì và khôi phục phiên bản |
| **Nhập dữ liệu** | `POST /api/v1/import/local-register` · `POST /api/v1/import/uploads` | Đăng ký cục bộ không sao chép trên máy trạm và tải lên phân mảnh nối tiếp trên Web |
| **Bộ nhớ đệm lát và Tác vụ** | `/api/v1/tile-cache/{stats,layers,gridsets,tasks}` · `/api/v1/tasks` | Thống kê bộ nhớ đệm, bộ lưới không gian, gửi tác vụ Seed/Truncate và hủy tác vụ |
| **Đồng bộ cụm và Bản chụp** | `POST /api/v1/sync/{diff,commit}` · `/api/v1/snapshots` · `/api/v1/migration` | So sánh và đẩy gia tăng lên cụm từ xa, nhập/xuất bản chụp YAML, di chuyển từ bản gốc |
| **Bảo mật và ACL** | `/api/v1/security/{users,roles,api-keys,providers,acl}` · `POST /acl/test` · `/api/v1/audit` | Quản trị RBAC, thiết lập và mô phỏng quy tắc kiểm soát truy cập không gian ACL, nhật ký kiểm toán |
| **Luồng sự kiện thời gian thực** | `GET /api/v1/events/catalog` | Đẩy sự kiện qua SSE khi số hiệu bản sửa đổi danh mục thay đổi hoặc cập nhật tiến độ tác vụ nền |
