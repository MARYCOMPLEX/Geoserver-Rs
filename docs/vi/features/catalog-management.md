# Quản lý danh mục không gian (Không gian làm việc / Kho dữ liệu / Lớp bản đồ / Nhóm lớp / Thư viện tài nguyên)

GeoServer-RS kế thừa mô hình danh mục không gian 4 tầng rõ ràng và chuẩn mực của ngành GIS: **Workspace -> Store -> Layer -> LayerGroup**. Toàn bộ siêu dữ liệu được lưu bền vững thống nhất trong **SQLite WAL** (máy đơn / trạm làm việc máy tính để bàn) hoặc **PostgreSQL** (cụm độ sẵn sàng cao), trong khi nhánh đọc sử dụng `ArcSwap<CatalogSnapshot>` cho phép **đọc bản chụp đồng thời hoàn toàn không khóa ở mức nano-giây**.

---

## 1. Quản lý Không gian làm việc (`/workspaces`)

![Ảnh chụp thực tế quản lý Không gian làm việc](/images/vi/08-workspaces.webp)

- **Gắn kết không gian tên thống nhất**: Mỗi không gian làm việc gắn chặt với một `namespace_uri` duy nhất và tự động ánh xạ các điểm cuối dịch vụ ảo độc lập theo không gian làm việc (ví dụ `/geoserver/{workspace}/wms`, `/geoserver/{workspace}/wfs`).
- **Không gian làm việc mặc định và chế độ cô lập (`isolated`)**: Không gian làm việc mặc định cho phép lược bỏ tiền tố không gian làm việc trong yêu cầu OGC; khi bật chế độ cô lập, tài nguyên chỉ hiển thị thông qua điểm cuối dịch vụ ảo riêng của không gian làm việc đó, phù hợp cho tách biệt nghiệp vụ đa khách thuê (multi-tenant).

---

## 2. Quản lý Kho dữ liệu (`/stores`)

![Ảnh chụp thực tế quản lý Kho dữ liệu](/images/vi/09-stores.webp)

- **Trừu tượng lưu trữ đa phương thức thống nhất**: Quản lý tập trung trong cùng một danh sách các nguồn dữ liệu vector, raster, khảm ảnh, gói lát dựng sẵn và dịch vụ OGC nối tầng từ xa (PostGIS, GeoPackage, Shapefile, GeoJSON, FlatGeobuf, GeoParquet, GeoTIFF/COG, ImageMosaic, PMTiles, MBTiles, Cascading WMS/WMTS/WFS).
- **Kiểm tra kết nối và quét tại chỗ**: Hỗ trợ kiểm tra thông suốt kết nối chỉ bằng một lần nhấn, tự động liệt kê danh sách bảng/lớp gốc bên trong kho dữ liệu và xuất bản hàng loạt một chạm (`batch-publish`).
- **Bảo vệ thông tin xác thực bằng mã hóa**: Toàn bộ mật khẩu kết nối cơ sở dữ liệu và khóa dịch vụ bên ngoài đều được mã hóa bằng **AES-256-GCM** khi lưu trữ; phản hồi API luôn che mờ nghiêm ngặt và không bao giờ trả văn bản rõ về giao diện người dùng.

---

## 3. Quản lý Lớp bản đồ (`/layers`)

![Ảnh chụp thực tế quản lý Lớp bản đồ](/images/vi/10-layers.webp)

- **Tìm kiếm toàn danh mục và lọc đa chiều**: Hỗ trợ lọc nhanh theo không gian làm việc, kho dữ liệu, loại lớp bản đồ (vector / raster / lát bản đồ) và trạng thái kích hoạt; bảng danh sách trình bày trực quan tên định danh đầy đủ (`ws:layer`), hệ quy chiếu (`CRS`), kiểu hiển thị mặc định và trạng thái khung bao tọa độ.
- **Cấu hình xuất bản chi tiết**: Nhấp vào chi tiết lớp bản đồ để thiết lập chiến lược chiếu lại CRS, tính lại khung bao gốc/kinh vĩ độ một chạm (`compute-bounds`), chiều thời gian/độ cao (`TIME`/`ELEVATION`), lược chọn trường thuộc tính và quy tắc biểu thức chính quy kiểm định tham số SQL View.
- **Liên kết xem trước một chạm**: Mỗi dòng lớp bản đồ đều có lối tắt mở trực tiếp trong **Xưởng bản đồ** và **Xưởng thiết kế kiểu**.

---

## 4. Quản lý Nhóm lớp bản đồ (`/layer-groups`)

![Ảnh chụp thực tế quản lý Nhóm lớp bản đồ](/images/vi/11-layer-groups.webp)

- **Biên tập bản đồ nền tổng hợp**: Cho phép sắp xếp nhiều lớp bản đồ vector, raster hoặc nhóm lớp con theo thứ tự kết xuất xác định để xuất bản ra ngoài như một lớp logic thống nhất.
- **Hỗ trợ trọn vẹn 5 chế độ OGC LayerGroup**: `SINGLE` (một lớp hợp nhất duy nhất), `OPAQUE` (khối chứa khép kín), `NAMED` (cây phân cấp có thể mở rộng), `CONTAINER` (thư mục nhóm thuần túy) và `EO` (chế độ quan trắc Trái Đất), đi kèm xem trước bản đồ tổng hợp thời gian thực và sinh bảng chú giải kết hợp.

---

## 5. Thư viện Biểu tượng và Phông chữ ngoại tuyến (`/resources`)

![Ảnh chụp thực tế Thư viện Biểu tượng và Phông chữ ngoại tuyến](/images/vi/12-resources.webp)

- **Lưu trữ tập trung tài nguyên biên tập bản đồ ngoại tuyến**: Quản lý tập trung các biểu tượng điểm SVG/PNG, tệp phông chữ tùy chỉnh `.ttf`/`.otf` và các mẫu MiniJinja dùng cho `GetFeatureInfo`.
- **Bảo đảm hiển thị chữ ngoại tuyến không lỗi ô vuông**: Động cơ tự động hợp nhất các phông chữ tải lên với bộ phông dự phòng mã nguồn mở tích hợp sẵn trong trình dàn chữ `cosmic-text`, đồng thời cung cấp dịch vụ ngoại tuyến cục bộ `/fonts/{fontstack}/{range}.pbf` và `/sprites/{style}`.
