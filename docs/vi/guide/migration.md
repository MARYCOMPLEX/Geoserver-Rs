# Di chuyển từ Java GeoServer nguyên bản

GeoServer-RS duy trì mức độ tương thích rất cao với bản gốc ở cả **mô hình khái niệm miền không gian** (Workspace / Store / Layer / LayerGroup / Style) lẫn **đường dẫn điểm cuối dịch vụ OGC** (`/geoserver/wms`, `/geoserver/wfs`, `/geoserver/wcs`, `/geoserver/gwc/service/wmts` cùng các dịch vụ ảo theo không gian làm việc). Nhờ vậy, các ứng dụng máy khách hiện hữu dùng **QGIS, OpenLayers, MapLibre, Leaflet, Cesium, ArcGIS** thường có thể chuyển đổi mượt mà mà không cần sửa mã nguồn.

Đồng thời, GeoServer-RS tích hợp sẵn động cơ di chuyển tự động triển khai phòng sạch `gs-migrator`, hỗ trợ cả thao tác hàng loạt qua dòng lệnh lẫn **Trình hướng dẫn di chuyển từ bản gốc** trực quan trên giao diện.

---

## Quy trình di chuyển 4 bước

### Bước 1: Kiểm tra trước ở chế độ chỉ đọc (Dry-Run)

Khuyến nghị luôn chạy tùy chọn `--dry-run` trước tiên để sinh báo cáo chẩn đoán di chuyển có cấu trúc, qua đó rà soát ánh xạ đường dẫn, hạng mục chuyển đổi kiểu hiển thị và các cảnh báo tiềm ẩn mà không thay đổi bất kỳ dữ liệu nào trong thư mục đích:

```bash
gs-server migrate-geoserver \
  --from /srv/legacy-geoserver/data_dir \
  --data-dir /var/lib/geoserver/data_dir \
  --remap-path "/old/gis=/srv/gis-data" \
  --dry-run
```

### Bước 2: Ánh xạ đường dẫn và chuyển đổi thông tin xác thực an toàn

- **Viết lại đường dẫn tệp**: Dùng tham số `--remap-path "tien-to-cu=tien-to-moi"` (có thể lặp lại nhiều lần) để tự động hiệu chỉnh các đường dẫn tuyệt đối nằm trong `datastore.xml` / `coveragestore.xml` của bản gốc.
- **Mật khẩu mã hóa của kho dữ liệu**: Nếu thư mục `data_dir` cũ sử dụng kho khóa JCEKS để mã hóa mật khẩu kết nối cơ sở dữ liệu như PostGIS, hãy dùng `--master-password-env LEGACY_MASTER_PW` để chỉ định tên biến môi trường chứa mật khẩu chủ (tránh lưu mật khẩu dạng văn bản rõ vào lịch sử dòng lệnh). Động cơ di chuyển sẽ tự động giải mã và mã hóa lại ngay lập tức bằng khóa chủ **AES-256-GCM** của GeoServer-RS trước khi lưu vào cơ sở dữ liệu.
- **Nâng cấp mượt mà mật khẩu người dùng**: Các chuỗi băm cũ được nhập sang sẽ gắn nhãn băm lịch sử và tự động nâng cấp trong suốt sang thuật toán **Argon2id** ngay ở lần đăng nhập thành công đầu tiên của người dùng trên GeoServer-RS.

### Bước 3: Thực hiện di chuyển chính thức (CLI hoặc Trình hướng dẫn trên Studio)

Thực thi bằng dòng lệnh:

```bash
export LEGACY_MASTER_PW="<legacy-master-password>"
gs-server migrate-geoserver \
  --from /srv/legacy-geoserver/data_dir \
  --data-dir /var/lib/geoserver/data_dir \
  --remap-path "/old/gis=/srv/gis-data" \
  --master-password-env LEGACY_MASTER_PW
```

Hoặc mở trang **Di chuyển từ bản gốc** trong ứng dụng máy tính để bàn / Web Studio, chọn đường dẫn thư mục nguồn, thiết lập quy tắc ánh xạ đường dẫn và nhấn nhập dữ liệu một chạm để theo dõi trực tiếp số lượng không gian làm việc, kho dữ liệu, lớp bản đồ, nhóm lớp bản đồ và kiểu hiển thị đã nhập thành công (xem thêm [Đồng bộ cụm, Bản chụp cấu hình và Di chuyển từ bản gốc](/vi/features/cluster-sync-and-snapshots)).

### Bước 4: Nghiệm thu kết xuất bản đồ và chuyển lưu lượng

1. Rà soát từng mục trạng thái `EXACT`, `APPROXIMATED`, `UNSUPPORTED` trong tệp `migration-report.json` (ví dụ chi tiết chuyển đổi kiểu CSS/YSLD hoặc mẫu FreeMarker).
2. Mở **Xưởng bản đồ** kiểm tra lần lượt các lớp bản đồ và nhóm lớp nghiệp vụ trọng yếu về hệ quy chiếu, khung bao tọa độ, nhãn tiếng Việt/Unicode và biểu tượng hiển thị.
3. Sau khi xác nhận hoàn toàn chính xác, tiến hành chuyển lưu lượng từ proxy ngược hoặc DNS sang GeoServer-RS.

---

## Các lựa chọn đánh đổi kiến trúc có chủ đích (cần đánh giá trước)

Nhằm giữ cho hệ thống tinh gọn, kiểu hóa chặt chẽ và bảo mật cao, GeoServer-RS chủ động không duy trì tương thích lịch sử 1:1 ở hai điểm sau:

1. **REST API mặt phẳng quản trị**: Không mô phỏng lại các giao diện XML cũ `/geoserver/rest/*`, thay vào đó cung cấp giao diện quản trị JSON kiểu hóa chặt chẽ chuẩn **OpenAPI 3.1 tại `/api/v1/*`**, bắt buộc xác thực, hỗ trợ khóa đồng thời lạc quan bằng `ETag` / `If-Match` và định dạng lỗi RFC 7807. Bảng đối chiếu giao diện đầy đủ xem tại [Hướng dẫn kỹ thuật di chuyển từ bản gốc (EN)](/MIGRATION_GUIDE).
2. **Các giao thức lỗi thời đã ngừng phát triển**: Không triển khai các chuẩn cũ đang dần bị loại bỏ gồm **CSW 2.0.2**, **XML WPS 1.0/2.0** và **WCS 1.0/1.1**; khuyến nghị sử dụng các tiêu chuẩn hiện đại tương ứng thay thế là **OGC API Processes** và **WCS 2.0.1 / OGC API Coverages**.
