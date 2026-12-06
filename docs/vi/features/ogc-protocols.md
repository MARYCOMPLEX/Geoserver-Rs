# Giao thức chuẩn OGC và Bàn kiểm thử trực tuyến

GeoServer-RS triển khai đồng thời bộ giao thức cổ điển **OGC Web Services (OWS)** và họ giao thức **OGC API** thế hệ mới dựa trên REST/JSON, đi kèm **Bàn kiểm thử giao thức OGC (OGC Demo Builder)** trực quan cho phép kiểm tra tức thì kết quả kết xuất bản đồ và dữ liệu trả về của mọi điểm cuối mà không cần mở Postman hay ghép tay URL.

---

## Bàn kiểm thử giao thức trực tuyến (`/demo`)

![Ảnh chụp thực tế Bàn kiểm thử giao thức OGC trực tuyến](/images/vi/18-ogc-demo.webp)

### Tính năng cốt lõi của bàn kiểm thử

- **Sinh mẫu yêu cầu một chạm cho toàn bộ giao thức**: Tích hợp sẵn trình dựng yêu cầu cho WMS `GetCapabilities` / `GetMap` / `GetFeatureInfo` / `GetLegendGraphic`, WFS `GetFeature` (GeoJSON / GML / CSV / FlatGeobuf / SHAPE-ZIP), WMTS `GetTile`, WCS `GetCoverage` cùng các chuẩn OGC API `Features` / `Tiles` / `Maps` / `Styles` / `Coverages` / `Processes`.
- **Liên kết động theo lớp bản đồ và tham số**: Khi chọn bất kỳ lớp bản đồ đã xuất bản nào, công cụ tự động điền sẵn khung bao tọa độ thực tế (`BBOX`), hệ quy chiếu (`CRS`) và danh sách kiểu hiển thị khả dụng, đồng thời tự động xử lý đúng các quy chuẩn chi tiết như **thứ tự trục vĩ độ trước cho `EPSG:4326` trong WMS 1.3.0**.
- **Hiển thị phản hồi hai chế độ theo thời gian thực**:
  - Phản hồi dạng ảnh (PNG / JPEG / WebP / SVG) được hiển thị trực tiếp ngay trên giao diện kèm thống kê thời gian kết xuất (ms) và dung lượng tệp;
  - Phản hồi dạng văn bản/có cấu trúc (XML / GeoJSON / JSON) được tô sáng cú pháp qua trình soạn thảo Monaco tích hợp sẵn, hỗ trợ sao chép một chạm lệnh `curl` hoặc URL yêu cầu đầy đủ.

---

## Tổng quan độ phủ giao thức OGC

| Hệ giao thức | Phiên bản / Đặc tả | Điểm cuối tiêu biểu | Năng lực trọng yếu |
| :--- | :--- | :--- | :--- |
| **WMS** | `1.1.1` / `1.3.0` | `/geoserver/[ws/]wms` | `GetCapabilities` / `GetMap` / `GetFeatureInfo` / `GetLegendGraphic` / `DescribeLayer`; hỗ trợ `CQL_FILTER`, `TIME`, `ELEVATION`, `ENV`, đa định dạng xuất (PNG/PNG8/JPEG/WebP/SVG/PDF) |
| **WFS & WFS-T** | `1.1.0` / `2.0.0` | `/geoserver/[ws/]wfs` | Truy vấn luồng đối tượng đầu-cuối (không đệm toàn bộ trong bộ nhớ), phân trang, Stored Queries, giao dịch chỉnh sửa nguyên tử WFS-T (PostGIS / GeoPackage) và tự động làm mất hiệu lực bộ nhớ đệm |
| **WMTS / XYZ / TMS** | WMTS `1.0.0` / TMS `1.0.0` / TileJSON `3.0` | `/geoserver/gwc/service/wmts`, `/geoserver/tiles/{layer}/{z}/{x}/{y}.{ext}` | KVP & RESTful, siêu lát 3×3 Metatile, lát vector MVT, ETag / `304 Not Modified` |
| **WCS** | `2.0.1` | `/geoserver/[ws/]wcs` | `GetCapabilities` / `DescribeCoverage` / `GetCoverage`; hỗ trợ cắt không gian/thời gian, chiếu lại hệ tọa độ, lấy mẫu lại và trích tập con kênh phổ (`RANGESUBSET`) |
| **OGC API** | Features / Tiles / Maps / Styles / Coverages / Processes | `/geoserver/ogc/{api}/v1` | Hỗ trợ gốc JSON / GeoJSON / OpenAPI 3.1 kèm giao diện duyệt HTML ngoại tuyến, hỗ trợ lọc CQL2 |

> Để xem danh mục hỗ trợ chi tiết từng tham số và quy tắc định tuyến dịch vụ ảo, tham khảo [Ma trận hỗ trợ giao thức OGC (EN)](/PROTOCOL_MATRIX).
