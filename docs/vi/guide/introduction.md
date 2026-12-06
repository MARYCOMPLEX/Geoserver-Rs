# Giới thiệu dự án và Ưu thế cốt lõi

**GeoServer-RS** là thế hệ **máy chủ dữ liệu không gian** mã nguồn mở và trạm làm việc GIS hai chế độ được **triển khai phòng sạch (clean-room) từ đầu hoàn toàn bằng ngôn ngữ Rust**. Hướng đến cả cụm triển khai đám mây gốc hiện đại lẫn môi trường mạng nội bộ ngoại tuyến của cơ quan, doanh nghiệp, hệ thống hiện thực hóa đầy đủ các giao thức dịch vụ địa không gian OGC cổ điển cùng bộ chuẩn OGC API thế hệ mới, đồng thời đi kèm bàn làm việc trực quan **GeoServer-RS Studio** hiện đại, dễ tiếp cận với hai chủ đề sáng tối.

> [!NOTE] Tuyên bố triển khai phòng sạch và giấy phép mã nguồn mở
> GeoServer-RS là bản triển khai phòng sạch (Clean-Room) được biên soạn độc lập hoàn toàn dựa trên các đặc tả công khai của OGC, **không có bất kỳ quan hệ trực thuộc, phái sinh hay tái sử dụng mã nguồn nào** với dự án Java GeoServer chính thức của OSGeo (GPL-2.0). Dự án được phát hành theo giấy phép mã nguồn mở kép thân thiện với mục đích thương mại **Apache-2.0 OR MIT**; chi tiết chính sách tuân thủ xem tại [Chính sách triển khai phòng sạch (EN)](/CLEAN_ROOM_POLICY).

---

## Vì sao nên chọn GeoServer-RS?

Các máy chủ GIS viết bằng Java truyền thống tồn tại nhiều hạn chế lâu dài về mức tiêu thụ tài nguyên, tốc độ khởi động lạnh, độ phức tạp khi triển khai ngoại tuyến, tính nhất quán giữa nhiều nút cụm và trải nghiệm tương tác trên máy tính để bàn. GeoServer-RS tái cấu trúc triệt để ở tầng kiến trúc lõi để giải quyết các bài toán kỹ thuật này:

| Tiêu chí so sánh | Máy chủ GIS Java truyền thống | GeoServer-RS (Thuần Rust) |
| :--- | :--- | :--- |
| **Môi trường chạy và phụ thuộc** | Phụ thuộc JDK / Tomcat / JAI / thư viện động bên ngoài | **Biên dịch tĩnh thành một tệp nhị phân duy nhất**, mặc định không JVM, không thư viện động GDAL/PROJ bên ngoài (có thể bật tùy chọn `gdal-ext`) |
| **Tốc độ khởi động và bộ nhớ** | Khởi động lạnh 10–30 giây, bộ nhớ heap thường trú 1–2 GB khi không tải | **Khởi động lạnh ở mức mili-giây**, bộ nhớ khi không tải chỉ vài chục MB, không có độ trễ dừng GC |
| **Triển khai mạng nội bộ ngoại tuyến** | Thường yêu cầu plugin ngoài, phông chữ hoặc tài nguyên giao diện liên kết ngoài | **Đóng gói ngoại tuyến 100%** (giao diện Studio + MapLibre + Monaco + phông chữ mã nguồn mở + hệ quy chiếu EPSG + bản đồ nền), CI tự động kiểm định 0 URL ngoài |
| **Hình thái sản phẩm** | Chỉ có giao diện quản trị Web phía máy chủ | **Hai chế độ: Trạm làm việc máy tính để bàn gốc (`gs-desktop`) + Máy chủ không giao diện (`gs-server`)**, biên tập bản đồ cục bộ rồi đồng bộ một chạm lên cụm sản xuất |
| **Danh mục và khóa đồng thời** | Tệp XML phân tán trên đĩa + khóa cấu hình toàn cục | **SQLite WAL / PostgreSQL** + đọc bản chụp nguyên tử không khóa `ArcSwap<CatalogSnapshot>`, hỗ trợ đồng bộ cụm thời gian thực qua `LISTEN/NOTIFY` |
| **Trải nghiệm thiết kế kiểu bản đồ** | Chỉnh sửa SLD bằng biểu mẫu văn bản thuần truyền thống | Lõi `StyleIR` thống nhất, **trình hướng dẫn phân cấp màu trực quan + chuyển đổi hai chiều SLD và MapLibre + báo cáo chẩn đoán + xem trước chuẩn từ máy chủ + khôi phục phiên bản** |
| **Quản trị bảo mật không gian** | Cần cài đặt bổ sung plugin GeoFence | **Kiểm soát truy cập không gian (Spatial ACL) tích hợp cấp nhân**, hỗ trợ CQL2 cấp dòng, danh sách trắng trường thuộc tính và cắt xén theo hàng rào đa giác, áp dụng xuyên suốt WMS/WFS/WMTS/WCS/OGC API |
| **Giấy phép mã nguồn mở** | GPL-2.0 (tính lây lan cao) | **Giấy phép kép Apache-2.0 / MIT** (thân thiện cho tích hợp thương mại và phát triển mở rộng) |

---

## Tổng quan ngăn xếp công nghệ cốt lõi

- **Dịch vụ bất đồng bộ và mặt phẳng điều khiển**: `tokio`, `axum`, `tower`, `rustls` (hỗ trợ tải nóng chứng chỉ HTTPS tích hợp), OpenAPI 3.1 và tài liệu Scalar API ngoại tuyến.
- **Động cơ không gian thuần Rust**: `geo`, `i_overlay` (cắt xén đa giác và phép toán Boolean hiệu năng cao), `rstar` (chỉ mục không gian R-Tree và tránh chồng chéo nhãn), `proj4rs` (chuyển đổi phép chiếu EPSG / CGCS2000 nhúng sẵn).
- **Kết xuất vector và raster**: `tiny-skia` (kết xuất vector khử răng cưa), `cosmic-text` (dàn chữ đa ngôn ngữ và gán nhãn dọc tuyến), cùng các trình đọc thuần Rust cho GeoTIFF/COG, Shapefile, GeoPackage, FlatGeobuf, GeoParquet, PostGIS, PMTiles và MBTiles.
- **Động cơ bộ nhớ đệm lát bản đồ tích hợp (`gs-tilecache`)**: Gộp siêu lát 3×3 Metatile kèm cơ chế chống dội tải Singleflight, bộ nhớ đệm hai tầng L1 `moka` trên RAM và L2 trên đĩa cục bộ / MBTiles / kho đối tượng S3 `object_store`, tự động làm mất hiệu lực lát liên quan ngay sau giao dịch ghi WFS-T.
- **Vỏ ứng dụng máy tính để bàn và giao diện Studio**: Vỏ ứng dụng gốc Tauri v2 (giám sát tiến trình con `gs-server` độc lập) kết hợp React 19 + Tailwind CSS v4 + MapLibre GL JS + Monaco Editor cùng bộ phông chữ biến thiên mã nguồn mở ngoại tuyến (`Inter Variable` + `Noto Sans SC Variable` + `JetBrains Mono Variable`).

---

## Đọc tiếp theo

- Muốn khởi chạy và xuất bản lớp bản đồ đầu tiên trong 5 phút? Xem [Bắt đầu nhanh trong 5 phút](/vi/guide/quick-start)
- Muốn xem toàn bộ ảnh chụp thực tế của 22 mô-đun chức năng? Xem [Toàn cảnh tính năng thực tế](/vi/features/overview)
- Muốn tìm hiểu cách lựa chọn và kết hợp giữa chế độ máy tính để bàn và máy chủ? Xem [Trạm làm việc máy tính để bàn vs Máy chủ](/vi/guide/desktop-vs-server)
- Đang lên kế hoạch chuyển đổi hệ thống từ Java GeoServer nguyên bản? Xem [Di chuyển từ Java GeoServer nguyên bản](/vi/guide/migration)
