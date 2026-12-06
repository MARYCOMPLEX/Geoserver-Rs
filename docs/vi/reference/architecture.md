# Tổng quan Kiến trúc thuần Rust và Phân tầng Crate

GeoServer-RS áp dụng **kiến trúc phân tầng đa Crate trong Cargo Workspace** có tính gắn kết cao và liên kết lỏng, toàn bộ hệ thống gồm 16 thư viện Crate lõi cùng 2 ứng dụng thực thi. Bản biên dịch mặc định **không phụ thuộc bất kỳ JVM hay thư viện động GIS C/C++ nào bên ngoài**, đồng thời hỗ trợ bật các phần mở rộng tùy chọn như `gdal-ext` thông qua Feature Flag khi cần.

---

## Kiến trúc hệ thống tổng thể

```text
┌────────────────────────────────────────────────────────────────────────────┐
│            Tầng truy cập máy khách (OGC Clients & Studio UI)               │
│  QGIS · OpenLayers · MapLibre · Leaflet · Cesium · GeoServer-RS Studio UI  │
└───────────────┬──────────────────────────────────────────┬─────────────────┘
                │ /geoserver/{wms,wfs,wcs,wmts,ogc/*}      │ /api/v1/* (OpenAPI 3.1)
                ▼                                          ▼
┌────────────────────────────────────────────────────────────────────────────┐
│              apps/gs-server (Axum + Tokio + rustls + rust-embed)           │
│         VirtualServiceMiddleware · Auth Chain · QoS · Metrics · SSE        │
├───────────────────────────┬──────────────────────────┬─────────────────────┤
│        crates/gs-ows      │     crates/gs-ogcapi     │  crates/gs-admin-api│
│  WMS · WFS/T · WMTS · WCS │ Features/Tiles/Maps/Proc │ CRUD · Sync · Upload│
├───────────────────────────┴──────────────────────────┴─────────────────────┤
│  crates/gs-security (RBAC / Spatial ACL / SSRF)  ·  crates/gs-tilecache    │
│  crates/gs-render (tiny-skia / cosmic-text / MVT)·  crates/gs-style (IR)   │
│  crates/gs-catalog (ArcSwap<Snapshot> / SQLite WAL / PostgreSQL)           │
├────────────────────────────────────────────────────────────────────────────┤
│  crates/gs-store-api --> crates/gs-stores (PostGIS/GPKG/SHP/COG/PMTiles)   │
│                      └── crates/gs-store-gdal (tùy chọn --features gdal-ext)│
├────────────────────────────────────────────────────────────────────────────┤
│  crates/gs-geo (geo/i_overlay/rstar) · crates/gs-crs (proj4rs/EPSG)        │
│  crates/gs-cql2 (Filter AST/SQL)     · crates/gs-migrator (nhập data_dir)  │
│  crates/gs-kernel (RequestContext / GsError / AES-256-GCM / MemoryBudget)  │
└────────────────────────────────────────────────────────────────────────────┘
```

---

## Bảng phân trách nhiệm các Crate lõi

| Crate / Ứng dụng | Tầng kiến trúc | Trách nhiệm cốt lõi |
| :--- | :--- | :--- |
| `crates/gs-kernel` | Tầng hạ tầng | `RequestContext`, `RuntimeMode`, `VirtualServiceScope`, thẻ hủy tác vụ `DropGuard`, lỗi thống nhất `GsError` (HTTP/OGC/RFC 7807), UUID v7, đóng gói khóa AES-256-GCM, `MemoryBudget`, `BackgroundTaskRegistry` |
| `crates/gs-geo` | Tầng nền tảng không gian | Mô hình hình học thống nhất, mã hóa/giải mã WKB/EWKB/WKT/GeoJSON/GML, cắt xén đa giác và phép toán Boolean `i_overlay`, đơn giản hóa hình học, vùng đệm (buffer), chỉ mục không gian R-Tree |
| `crates/gs-crs` | Tầng hệ quy chiếu tọa độ | Sổ đăng ký EPSG ngoại tuyến nhúng sẵn (bao gồm toàn bộ dải CGCS2000 `4490–4554`), phân tích WKT1/WKT2, chuyển đổi tọa độ `proj4rs`, tuân thủ thứ tự trục OGC, chiếu lại khung bao tọa độ |
| `crates/gs-cql2` | Tầng biểu thức lọc | Cây cú pháp lọc Filter AST thống nhất, hỗ trợ phân tích CQL / ECQL / CQL2-Text / CQL2-JSON / OGC Filter XML, đánh giá trên bộ nhớ và biên dịch đẩy xuống SQL có tham số hóa |
| `crates/gs-catalog` | Danh mục và Lưu trữ bền vững | Mô hình miền `Workspace`/`Store`/`Resource`/`Layer`/`LayerGroup`/`Style`, bản chụp không khóa `ArcSwap<CatalogSnapshot>`, kho lưu trữ SQLite WAL / PostgreSQL, bản chụp YAML |
| `crates/gs-security` | Bảo mật và Hàng rào không gian | Chuỗi xác thực JWT/API Key/Basic/OIDC/phiên máy tính để bàn, RBAC, kiểm soát truy cập không gian theo luồng (CQL2 cấp dòng + danh sách trắng cột + cắt xén đa giác), bảo vệ SSRF và Host/Origin |
| `crates/gs-store-api` | Tầng trừu tượng lưu trữ | Các Trait cốt lõi gồm `VectorStore`, `VectorTransactionalStore`, `CoverageReader`, `TileSource`, `VectorQuery`, `FeatureBatch` |
| `crates/gs-stores` | Hiện thực kho dữ liệu thuần Rust | PostGIS, GeoPackage, Shapefile, GeoJSON, FlatGeobuf, GeoParquet, COG/GeoTIFF, PMTiles, MBTiles, ImageMosaic, Cascading OWS |
| `crates/gs-store-gdal` | Tầng mở rộng tùy chọn | Tùy chọn kết nối trình điều khiển GDAL/OGR qua `--features gdal-ext` để đọc các định dạng ảnh viễn thám hoặc vector cũ ít phổ biến |
| `crates/gs-style` | Tầng biên dịch kiểu hiển thị | Lõi `StyleIR` thống nhất, trình biên dịch hai chiều SLD 1.0/SE 1.1 và MapLibre v8 JSON, báo cáo chẩn đoán chuyển đổi có cấu trúc, quy đổi mẫu số tỷ lệ OGC <-> Zoom |
| `crates/gs-render` | Động cơ kết xuất bản đồ | `VectorRenderPipeline` (`tiny-skia` + `cosmic-text` + tránh chồng chéo nhãn `rstar`), `DirectRasterPipeline`, gán nhãn dọc tuyến, bộ mã hóa MVT/PNG/JPEG/WebP/SVG/PDF và kết xuất bảng chú giải |
| `crates/gs-tilecache` | Bộ nhớ đệm lát bản đồ tích hợp | Tính toán lưới GridSet, siêu lát 3×3 Metatile Singleflight, bộ nhớ đệm hai tầng L1 `moka` trên RAM + L2 đĩa/MBTiles/S3, làm mất hiệu lực sau ghi WFS-T và động cơ tạo trước lát (Seed) |
| `crates/gs-ows` | Giao thức OGC cổ điển | Bộ điều phối OWS thống nhất, định tuyến phạm vi dịch vụ ảo, WMS 1.1.1/1.3.0, WFS 1.1/2.0(+T), WMTS 1.0/XYZ/TMS, WCS 2.0.1 |
| `crates/gs-ogcapi` | OGC API hiện đại | OGC API Features / Tiles / Maps / Styles / Coverages / Processes + OpenAPI 3.1 + giao diện duyệt HTML ngoại tuyến |
| `crates/gs-admin-api` | Mặt phẳng điều khiển quản trị | REST API kiểu hóa chặt chẽ `/api/v1/*`, đăng ký cục bộ không sao chép, tải lên phân mảnh nối tiếp, giao thức đồng bộ cụm gia tăng, luồng sự kiện thời gian thực SSE |
| `crates/gs-migrator` | Động cơ di chuyển dữ liệu | Bộ phân tích phòng sạch XML/SLD/JCEKS/quy tắc bảo mật từ `data_dir` Java GeoServer nguyên bản kèm sinh báo cáo di chuyển |
| `apps/gs-server` | Ứng dụng máy chủ | Tệp nhị phân đơn nhất chứa CLI và máy chủ HTTP/HTTPS (nhúng sẵn `ui/dist` ngoại tuyến) |
| `apps/gs-desktop` | Trạm làm việc máy tính để bàn | Vỏ ứng dụng gốc Tauri v2 giám sát tiến trình con `gs-server` độc lập, bổ sung khay hệ thống, kéo thả không sao chép, Keyring hệ điều hành và xuất dự án QGIS |

---

## Tài liệu chuyên sâu

Để tìm hiểu chi tiết tầng thấp về kiểm soát ngân sách bộ nhớ, khóa Singleflight, thiết kế lược đồ cơ sở dữ liệu và mô hình xử lý đồng thời, xem tài liệu kiến trúc đầy đủ bằng tiếng Anh tại [Tài liệu kiến trúc hệ thống (ARCHITECTURE.md)](/ARCHITECTURE).
