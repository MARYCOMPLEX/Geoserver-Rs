# Bắt đầu nhanh trong 5 phút

Dù bạn muốn vận hành trực tiếp **trạm làm việc GIS máy tính để bàn** trên máy cá nhân hay triển khai **máy chủ dữ liệu không gian không giao diện** trên Linux/Windows, bạn đều có thể hoàn tất cài đặt và xuất bản dịch vụ bản đồ chuẩn OGC đầu tiên chỉ trong 5 phút.

---

## Phương án 1: Chạy Trạm làm việc máy tính để bàn gốc (`gs-desktop`)

Phù hợp cho kỹ sư bản đồ GIS, chuyên viên phân tích dữ liệu và lập trình viên kiểm thử cục bộ. Chỉ cần nhấp đúp để khởi chạy, ứng dụng tự động quản trị động cơ không gian thuần Rust `gs-server` tích hợp sẵn mà **không cần cấu hình tài khoản, mật khẩu hay cổng mạng**.

### Biên dịch và chạy từ mã nguồn

Yêu cầu môi trường:
- **Rust** `1.85+` (kho mã nguồn đã cấu hình sẵn `.cargo/config.toml`)
- **Node.js** `20+` và **pnpm** `9+`

```bash
# 1. Sao chép kho mã nguồn
git clone https://github.com/MARYCOMPLEX/Geoserver-Rs.git
cd Geoserver-Rs

# 2. Biên dịch tài nguyên giao diện 100% ngoại tuyến và kiểm định không liên kết ngoài
pnpm --dir ui install
pnpm --dir ui run verify

# 3. Biên dịch động cơ máy chủ dữ liệu không gian thuần Rust
cargo build --release -p gs-server

# 4. Biên dịch trạm làm việc máy tính để bàn gốc Tauri v2
cargo build --release -p gs-desktop --features "tauri-app,tauri/custom-protocol"
```

> [!TIP] Đóng gói tệp nhị phân động cơ sidecar nhúng
> Khi biên dịch `gs-desktop`, Tauri sẽ tìm tệp thực thi sidecar tại đường dẫn `apps/gs-desktop/binaries/gs-server-<target-triple>[.exe]`. Trong quá trình biên dịch phát triển, hãy sao chép tệp nhị phân `gs-server` vừa tạo vào đúng đường dẫn này để tự động đóng gói vào ứng dụng máy tính để bàn.

Sau khi mở ứng dụng máy tính để bàn, giao diện chính hiển thị ngay **Bảng điều khiển hướng dẫn trang chủ**, cho phép xuất bản dữ liệu cục bộ chỉ với 3 bước:

1. Chọn **Nhập dữ liệu ngay** và kéo thả trực tiếp các tệp `.shp`, `.gpkg`, `.tif`, `.geojson` hoặc `.fgb` (chế độ máy tính để bàn hỗ trợ **đăng ký cục bộ không sao chép**, xuất bản ảnh viễn thám dung lượng lớn trong vài mili-giây).
2. Mở **Xưởng bản đồ** để kiểm tra bản đồ kết xuất thời gian thực, xếp chồng nhiều lớp bản đồ, so sánh kéo màn rèm và nhấp truy vấn thuộc tính đối tượng.
3. Chỉnh sửa phối màu trong **Xưởng thiết kế kiểu** hoặc xuất tệp chuẩn SLD / MapLibre JSON, sau đó sao chép một chạm các địa chỉ dịch vụ **WMS / WFS / WMTS / OGC API** ngay từ trang chủ để kết nối vào QGIS, OpenLayers hoặc MapLibre.

---

## Phương án 2: Chạy Máy chủ không giao diện một tệp nhị phân (`gs-server`)

Phù hợp cho triển khai trên máy chủ vật lý, máy ảo, bộ chứa Docker, cụm mạng nội bộ và quy trình CI/CD tự động.

```bash
# Khởi chạy động cơ hoàn chỉnh tích hợp Web Studio và các dịch vụ OGC
./gs-server serve \
  --data-dir ./data_dir \
  --bind 0.0.0.0:8080
```

Ở lần khởi động đầu tiên, động cơ tự động khởi tạo thư mục `data_dir` (bao gồm cơ sở dữ liệu danh mục SQLite WAL và khóa chủ AES-256-GCM), đồng thời in mật khẩu quản trị viên khởi tạo ngẫu nhiên dùng một lần ra luồng `stderr`:

```text
=========================================================================
 GeoServer-RS First-Boot Administrator Account Initialized
   Username : admin
   Password : <mật khẩu ngẫu nhiên mạnh dùng một lần>
   Note     : Store this password securely; it is hashed with Argon2id
=========================================================================
```

Sau khi khởi động thành công, các điểm cuối sau sẽ sẵn sàng truy cập:

| Địa chỉ truy cập | Mô tả |
| :--- | :--- |
| `http://127.0.0.1:8080/` | Giao diện Web quản trị và biên tập bản đồ ngoại tuyến **GeoServer-RS Studio** tích hợp sẵn |
| `http://127.0.0.1:8080/api/v1/docs` | Tài liệu giao diện **OpenAPI 3.1 (Scalar)** tương tác ngoại tuyến |
| `http://127.0.0.1:8080/geoserver/wms?SERVICE=WMS&REQUEST=GetCapabilities` | Tài liệu năng lực dịch vụ OGC WMS |
| `http://127.0.0.1:8080/geoserver/ogc/features/v1` | Điểm vào dịch vụ chuẩn hiện đại OGC API Features |
| `http://127.0.0.1:8080/healthz` & `/metrics` | Đầu dò kiểm tra sức khỏe và chỉ số giám sát Prometheus |

---

## Phương án 3: Triển khai nhanh với Docker

Kho mã nguồn cung cấp sẵn Dockerfile đa giai đoạn chuẩn sản xuất cùng mẫu điều phối Compose trong thư mục `deploy/docker/`:

```bash
cd deploy/docker
docker compose up -d
```

Đối với môi trường sản xuất, khuyến nghị sử dụng cơ sở dữ liệu danh mục PostgreSQL để mở rộng ngang đa bản sao không trạng thái, kết hợp triển khai lên cụm Kubernetes bằng Helm Chart (`deploy/helm/`); xem chi tiết tại [Triển khai sản xuất và Mạng nội bộ ngoại tuyến](/vi/reference/deployment).

---

## Trải nghiệm nhanh với bộ dữ liệu mẫu tích hợp

Thư mục `assets/sample_data/` và `assets/sample_styles/` trong kho mã nguồn đính kèm 100% dữ liệu mẫu phòng sạch mã nguồn mở giúp kiểm thử ngay lập tức:

- **Dữ liệu vector**: `provinces.geojson`, `cities.geojson`, `roads.geojson`, `sample_geodata.gpkg`, `sample_cities.shp`, `sample_provinces.shp`
- **Dữ liệu raster**: `sample_dem.tif` (mô hình số độ cao DEM đơn kênh), `sample_rgb.tif` (ảnh viễn thám màu ba kênh)
- **Kiểu hiển thị bản đồ**: Gồm nhiều bộ tệp mẫu theo chuẩn SLD 1.0, SE 1.1 và MapLibre v8 JSON

Chỉ cần kéo bất kỳ tệp nào ở trên vào trang **Nhập và xuất bản dữ liệu**, bạn sẽ nhìn thấy kết quả hiển thị ngay trong Xưởng bản đồ trong vòng 10 giây.
