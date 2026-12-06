# Toàn cảnh tính năng thực tế

Chương này minh họa trọn vẹn toàn bộ 22 mô-đun chức năng cốt lõi của GeoServer-RS Studio (bao gồm cả chủ đề tối và chủ đề sáng) thông qua **25 ảnh chụp màn hình độ phân giải cao kết nối trực tiếp với động cơ không gian thuần Rust `gs-server` đang chạy thực tế**. Toàn bộ không gian làm việc, kho dữ liệu, 24 lớp bản đồ vector/raster, 4 nhóm lớp bản đồ tổng hợp, 27 bộ kiểu hiển thị SLD và 13 quy tắc kiểm soát truy cập không gian ACL xuất hiện trong ảnh đều được phục vụ bởi phiên bản `gs-server` thực tế, **không dữ liệu giả lập, không yêu cầu CDN bên ngoài**.

---

## Bản đồ điều hướng mô-đun

| Nhóm chức năng | Các trang cốt lõi | Điểm nổi bật chính | Tài liệu chi tiết |
| :--- | :--- | :--- | :--- |
| **Bàn làm việc** | Trang chủ hướng dẫn, Nhập dữ liệu | Quy trình 3 bước cho người mới, kéo thả đăng ký cục bộ không sao chép, sao chép một chạm địa chỉ OGC, hai chủ đề sáng tối | [Xem chi tiết](/vi/features/dashboard-and-import) |
| **Bản đồ và Thiết kế kiểu** | Xưởng bản đồ, Xưởng thiết kế kiểu | Xếp chồng đa lớp thời gian thực, so sánh kéo màn rèm, truy vấn đối tượng cấp điểm ảnh, chuyển đổi hai chiều SLD và MapLibre, hướng dẫn phân cấp màu | [Xưởng bản đồ](/vi/features/map-studio) · [Xưởng thiết kế kiểu](/vi/features/style-studio) |
| **Danh mục không gian** | Không gian làm việc, Kho dữ liệu, Lớp bản đồ, Nhóm lớp bản đồ, Biểu tượng và Phông chữ | Quản lý thống nhất nguồn vector/raster/lát bản đồ, tự động nhận diện CRS, tính khung bao, nhóm lớp bản đồ tổng hợp và kho ký hiệu/phông chữ ngoại tuyến | [Xem chi tiết](/vi/features/catalog-management) |
| **Lát bản đồ và Vận hành** | Bộ nhớ đệm lát bản đồ, Trung tâm tác vụ nền | Bộ nhớ đệm hai tầng L1/L2, siêu lát 3×3 Metatile, quản lý GridSet, tạo trước/xóa lát bản đồ (Seed/Truncate) và nhật ký tiến độ thời gian thực | [Xem chi tiết](/vi/features/tile-cache-and-tasks) |
| **Đồng bộ và Di chuyển** | Đồng bộ cụm, Di chuyển từ bản gốc, Bản chụp cấu hình | Đồng bộ gia tăng Diff/Apply từ máy trạm lên cụm từ xa, di chuyển một chạm từ `data_dir` Java, bản chụp YAML theo chuẩn GitOps | [Xem chi tiết](/vi/features/cluster-sync-and-snapshots) |
| **Kiểm thử giao thức** | Bàn kiểm thử giao thức OGC | Tạo yêu cầu tương tác cho WMS / WFS / WCS / WMTS / OGC API, xem trước bản đồ kết xuất và phản hồi GeoJSON/XML ngay tại chỗ | [Xem chi tiết](/vi/features/ogc-protocols) |
| **Quản trị bảo mật** | Kiểm soát truy cập không gian ACL, Trung tâm bảo mật | Người dùng/vai trò/API Key theo RBAC, cắt xén hàng rào đa giác và bộ lọc CQL2 cấp dòng, trình mô phỏng quy tắc, nhật ký kiểm toán | [Xem chi tiết](/vi/features/security-and-acl) |
| **Giám sát và Cấu hình** | Công tắc dịch vụ, Cài đặt hệ thống, Giám sát chẩn đoán, Giới thiệu, Đăng nhập | Bật tắt và giới hạn lưu lượng từng giao thức, chỉ số Prometheus, đổi mức nhật ký trực tuyến, đăng nhập xác thực hai chế độ | [Xem chi tiết](/vi/features/observability-and-settings) |

---

## Thiết kế hai chủ đề sáng và tối

GeoServer-RS Studio tích hợp hoàn chỉnh hai hệ thống mã màu thiết kế là **Tối Obsidian (`#080C12`)** và **Sáng ban ngày độ tương phản cao chuẩn WCAG AA (`#F3F5F8`)**, đi kèm bộ phông chữ biến thiên mã nguồn mở ngoại tuyến (`Inter Variable` + `Noto Sans SC Variable` + `JetBrains Mono Variable`), cho phép chuyển đổi tức thì không nhấp nháy ngay trên thanh điều hướng phía trên:

<div class="gs-shot-grid">
  <div class="gs-shot-card">
    <img src="/images/vi/01-dashboard-dark.webp" alt="Bảng điều khiển trang chủ ở chủ đề tối" />
    <div class="gs-shot-caption">Chủ đề tối Obsidian (dịu mắt khi biên tập bản đồ trong thời gian dài)</div>
  </div>
  <div class="gs-shot-card">
    <img src="/images/vi/02-dashboard-light.webp" alt="Bảng điều khiển trang chủ ở chủ đề sáng" />
    <div class="gs-shot-caption">Chủ đề sáng chuẩn WCAG AA (độ tương phản và khả năng đọc cao trong môi trường văn phòng sáng)</div>
  </div>
</div>

---

## Tiện ích tương tác nhanh toàn cục

- **Bảng lệnh toàn cục (`Ctrl + K` / `Cmd + K`)**: Nhấn tổ hợp phím tại bất kỳ trang nào để tìm kiếm mờ toàn bộ lớp bản đồ, kiểu hiển thị, không gian làm việc và trang chức năng, đi thẳng tới khung nhìn mong muốn.
- **Bộ chuyển đổi phiên bản máy chủ trên thanh tiêu đề**: Ở chế độ máy tính để bàn, có thể chuyển đổi một chạm bất cứ lúc nào giữa **động cơ tích hợp cục bộ** và nhiều phiên bản **`gs-server` kiểm thử hoặc sản xuất từ xa**.
- **Thanh trạng thái thời gian thực ở chân trang**: Luôn hiển thị trạng thái kết nối động cơ, số hiệu bản sửa đổi danh mục (`rev`), hệ quy chiếu/tọa độ kinh vĩ độ/mức thu phóng hiện tại của bản đồ cùng nút mở nhanh **Bảng điều khiển chẩn đoán thời gian thực**.
