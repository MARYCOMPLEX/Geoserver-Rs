# Bảng điều khiển trang chủ và Nhập dữ liệu một chạm

GeoServer-RS Studio được thiết kế lại nhằm giảm tối đa độ phức tạp cho người dùng mới làm quen với máy chủ dữ liệu không gian: loại bỏ các trình đơn biểu mẫu nhiều tầng rườm rà của hệ thống GIS cũ và mở ra ngay **Bảng điều khiển hướng dẫn 3 bước: Nhập dữ liệu -> Xem và thiết kế kiểu -> Xuất bản dịch vụ chuẩn**.

---

## 1. Bảng điều khiển trang chủ (Hai chủ đề tối và sáng)

### Ảnh chụp thực tế chủ đề tối

![Bảng điều khiển trang chủ GeoServer-RS Studio chủ đề tối](/images/vi/01-dashboard-dark.webp)

### Ảnh chụp thực tế chủ đề sáng

![Bảng điều khiển trang chủ GeoServer-RS Studio chủ đề sáng](/images/vi/02-dashboard-light.webp)

### Giải thích các phân khu giao diện

1. **Thanh điều hướng phân nhóm rõ ràng bên trái (chiều rộng cố định 236px)**:
   - **Bàn làm việc**: Trang chủ hướng dẫn, Nhập và xuất bản dữ liệu, Xưởng bản đồ, Xưởng thiết kế kiểu
   - **Dữ liệu không gian**: Không gian làm việc, Kho dữ liệu, Quản lý lớp bản đồ, Nhóm lớp bản đồ, Biểu tượng và Phông chữ
   - **Dịch vụ và Vận hành**: Bộ nhớ đệm lát bản đồ, Trung tâm tác vụ nền, Đồng bộ cụm, Di chuyển từ bản gốc, Bản chụp cấu hình, Kiểm thử giao thức
   - **Quản trị hệ thống**: Kiểm soát truy cập không gian, Người dùng và Khóa API, Dịch vụ và Cài đặt, Giám sát và Giới thiệu
2. **Ba thẻ khởi động nhanh phía trên**:
   - **Bước 1 (Nhập dữ liệu bản đồ cục bộ)**: Đi thẳng tới trình hướng dẫn kéo thả/đăng ký không sao chép; hỗ trợ thả trực tiếp tệp lên khu vực thẻ để kích hoạt nhập dữ liệu.
   - **Bước 2 (Xem bản đồ và thiết kế kiểu hiển thị)**: Mở nhanh Xưởng bản đồ tương tác hoặc Xưởng thiết kế kiểu bản đồ.
   - **Bước 3 (Xuất bản và phân phối dịch vụ)**: Truy cập nhanh Bàn kiểm thử giao thức và Đồng bộ cụm.
3. **Thẻ chỉ số KPI vận hành cốt lõi (bố cục 4 cột cân đối)**: Tổng hợp thời gian thực số lượng không gian làm việc và kho dữ liệu, số lớp bản đồ đã xuất bản cùng số hiệu bản sửa đổi danh mục (`rev`), tổng số kiểu hiển thị bản đồ, cũng như tỷ lệ trúng đích và dung lượng của bộ nhớ đệm lát bản đồ tích hợp.
4. **Lớp bản đồ của tôi & Địa chỉ dịch vụ bản đồ chuẩn (hai cột đối xứng 50/50)**:
   - Cột trái hiển thị danh sách lớp bản đồ hoạt động gần đây, nhấp để mở xem trước ngay trong Xưởng bản đồ.
   - Cột phải cung cấp sẵn địa chỉ điểm cuối chuẩn **WMS 1.3.0 / WFS 2.0.0 / WMTS 1.0.0 / OGC API Features** kèm nút sao chép một chạm để dán trực tiếp vào QGIS, OpenLayers, MapLibre hoặc Leaflet.

---

## 2. Nhập dữ liệu một chạm và Đăng ký cục bộ không sao chép (`/import`)

![Ảnh chụp thực tế trình hướng dẫn nhập dữ liệu một chạm](/images/vi/03-import-wizard.webp)

### Các định dạng dữ liệu hỗ trợ (mặc định thuần Rust, không cần GDAL)

| Nhóm dữ liệu | Định dạng hỗ trợ | Mô tả tiêu biểu |
| :--- | :--- | :--- |
| **Tệp vector** | Shapefile (`.shp`/`.zip`), GeoPackage (`.gpkg`), GeoJSON (`.geojson`), FlatGeobuf (`.fgb`), GeoParquet (`.parquet`) | Tự động suy luận lược đồ bảng thuộc tính, loại hình học và hệ quy chiếu không gian (bao gồm nhận diện bảng mã `.prj` / `.cpg`) |
| **Ảnh raster** | GeoTIFF / COG (`.tif`/`.tiff`), thư mục khảm ảnh ImageMosaic | Hỗ trợ ảnh RGB đa kênh, DEM độ cao đơn kênh, kim tự tháp tổng quan (overview) và kênh trong suốt NoData |
| **Gói lát dựng sẵn** | PMTiles (`.pmtiles`), MBTiles (`.mbtiles`) | Truyền thẳng lát vector/raster mà không cần kết xuất lại |
| **Cơ sở dữ liệu không gian** | PostgreSQL / PostGIS | Cấu hình kết nối trực tiếp trong trang Kho dữ liệu, hỗ trợ truy vấn luồng cho bảng lớn và giao dịch ghi WFS-T |

### Cơ chế nhập hai chế độ: Máy tính để bàn vs Trình duyệt Web

- **Trạm làm việc máy tính để bàn (`gs-desktop`) — Đăng ký cục bộ không sao chép**: Khi kéo thả hoặc chọn các tệp GeoTIFF / GeoPackage dung lượng hàng GB trên máy cục bộ, ứng dụng chuyển tiếp trực tiếp đường dẫn gốc qua Tauri để đăng ký kho dữ liệu mà **không cần sao chép tệp hay nhân đôi dung lượng đĩa**, hoàn tất xuất bản trong vài giây.
- **Trình duyệt Web — Tải lên phân mảnh nối tiếp**: Dựa trên điểm cuối `/api/v1/import/uploads` hỗ trợ tải phân mảnh kèm kiểm tra toàn vẹn SHA-256, tự động giải nén gói ZIP Shapefile và hoàn tất trong một bước từ tạo kho dữ liệu, tính khung bao tọa độ đến xuất bản lớp bản đồ.
