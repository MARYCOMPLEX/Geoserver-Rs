---
layout: home

hero:
  name: "GeoServer-RS"
  text: "Máy chủ dữ liệu không gian thuần Rust và Trạm làm việc GIS hai chế độ"
  tagline: "Không JVM · Không thư viện động bên ngoài · 100% sẵn sàng ngoại tuyến · Tương thích OGC WMS / WFS / WMTS / WCS và OGC API hiện đại · Tích hợp giao diện Studio hai chủ đề sáng tối"
  image:
    src: /logo.svg
    alt: Biểu trưng GeoServer-RS
  actions:
    - theme: brand
      text: Bắt đầu nhanh trong 5 phút
      link: /vi/guide/quick-start
    - theme: alt
      text: Toàn cảnh tính năng thực tế (25 ảnh chụp)
      link: /vi/features/overview
    - theme: alt
      text: Kiến trúc hệ thống và Ma trận giao thức
      link: /vi/reference/architecture

features:
  - icon: { src: '/icons/engine.svg', width: 22, height: 22 }
    title: Lõi không gian thuần Rust hiệu năng cao
    details: Được xây dựng hoàn toàn từ đầu trên nền tảng Tokio + Axum, tiny-skia, cosmic-text, geo, i_overlay và proj4rs. Khởi động lạnh ở mức mili-giây, không phình bộ nhớ JVM hay độ trễ dừng GC, xử lý đồng thời việc kết xuất bản đồ và phân phối luồng đối tượng không gian tải cao trong một tiến trình duy nhất.
  - icon: { src: '/icons/topology.svg', width: 22, height: 22 }
    title: Hai chế độ Trạm làm việc máy tính để bàn và Cụm máy chủ
    details: Một lõi động cơ duy nhất vận hành đồng thời trạm làm việc gốc trên Tauri v2 (đăng ký cục bộ không sao chép, kéo thả nhập dữ liệu, quản trị tiến trình phụ sidecar) và máy chủ không giao diện một tệp nhị phân hoặc cụm Kubernetes mở rộng ngang, hỗ trợ đồng bộ gia tăng từ máy trạm lên cụm sản xuất từ xa.
  - icon: { src: '/icons/offline.svg', width: 22, height: 22 }
    title: 100% sẵn sàng cho mạng nội bộ ngoại tuyến
    details: Giao diện Studio, MapLibre GL JS, trình soạn thảo Monaco, phông chữ biến thiên mã nguồn mở ngoại tuyến, kho hệ quy chiếu EPSG (bao gồm CGCS2000), thư viện ký hiệu cơ bản và bản đồ nền tham chiếu đều được nhúng trọn trong một tệp nhị phân duy nhất, vượt qua kiểm toán CI không liên kết ngoài, sẵn sàng triển khai cho môi trường tách biệt mạng.
  - icon: { src: '/icons/protocols.svg', width: 22, height: 22 }
    title: Hệ sinh thái giao thức OGC cổ điển và hiện đại đầy đủ
    details: Hỗ trợ toàn diện WMS 1.1.1/1.3.0, WFS 1.1/2.0 (bao gồm giao dịch chỉnh sửa WFS-T), WMTS 1.0/XYZ/TMS/TileJSON, WCS 2.0.1 cùng các chuẩn OGC API Features / Tiles / Maps / Styles / Coverages / Processes.
  - icon: { src: '/icons/style.svg', width: 22, height: 22 }
    title: Xưởng thiết kế kiểu hai chiều SLD và MapLibre
    details: Lấy mô hình trung gian thống nhất StyleIR làm cốt lõi, hỗ trợ chuyển đổi hai chiều giữa SLD 1.0 / SE 1.1 và MapLibre v8 JSON kèm báo cáo chẩn đoán chi tiết từng quy tắc; tích hợp trình hướng dẫn phân cấp màu trực quan, xem trước kết xuất chuẩn từ máy chủ, so sánh kéo màn rèm và khôi phục phiên bản kiểu hiển thị.
  - icon: { src: '/icons/security.svg', width: 22, height: 22 }
    title: Kiểm soát truy cập không gian cấp nhân và Bảo mật Zero-Trust
    details: Tích hợp sẵn RBAC, xác thực JWT / API Key / OIDC và ma trận kiểm soát truy cập không gian theo luồng; cho phép cấu hình theo vai trò bộ lọc CQL2 cấp dòng, danh sách trắng trường thuộc tính và cắt xén theo hàng rào đa giác không gian, áp dụng đồng nhất trên mọi giao thức OGC cùng nhật ký kiểm toán toàn trình.
---

<div class="gs-hero-showcase">
  <img src="/images/vi/01-dashboard-dark.webp" alt="Ảnh chụp thực tế Bảng điều khiển trang chủ GeoServer-RS Studio ở chủ đề tối" />
</div>

<div class="gs-hero-showcase">
  <div class="gs-metric-strip">
    <div class="gs-metric-item">
      <div class="gs-metric-value">16+ Crates</div>
      <div class="gs-metric-label">Động cơ không gian thuần Rust dạng mô-đun</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">0 JVM / 0 CDN</div>
      <div class="gs-metric-label">Triển khai một tệp duy nhất · 100% mạng nội bộ ngoại tuyến</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">22 Mô-đun</div>
      <div class="gs-metric-label">Giao diện Studio hiện đại hai chủ đề sáng tối</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">Apache-2.0 / MIT</div>
      <div class="gs-metric-label">Mã nguồn mở phòng sạch giấy phép kép thân thiện thương mại</div>
    </div>
  </div>
</div>

<div class="gs-hero-showcase">
  <div class="gs-shot-grid">
    <div class="gs-shot-card">
      <img src="/images/vi/04-map-studio-dark.webp" alt="Ảnh chụp thực tế Xưởng bản đồ tương tác" />
      <div class="gs-shot-caption">Xưởng bản đồ tương tác: xếp chồng đa lớp bản đồ, thanh thông số tỷ lệ HUD, truy vấn đối tượng trực tiếp và so sánh kéo màn rèm</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/vi/06-style-studio-dark.webp" alt="Ảnh chụp thực tế Xưởng thiết kế kiểu bản đồ" />
      <div class="gs-shot-caption">Xưởng thiết kế kiểu bản đồ: trình soạn thảo Monaco, chuyển đổi hai chiều SLD và MapLibre cùng xem trước thời gian thực</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/vi/02-dashboard-light.webp" alt="Ảnh chụp thực tế chế độ sáng ban ngày" />
      <div class="gs-shot-caption">Chủ đề sáng chuẩn WCAG AA: chuyển đổi tức thì giữa hai chủ đề sáng tối với bộ phông chữ biến thiên mã nguồn mở ngoại tuyến</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/vi/19-acl-studio.webp" alt="Ảnh chụp thực tế Ma trận kiểm soát truy cập không gian ACL" />
      <div class="gs-shot-caption">Kiểm soát truy cập không gian ACL: bộ lọc CQL2 cấp dòng, danh sách trắng trường thuộc tính và trình mô phỏng quy tắc</div>
    </div>
  </div>
</div>
