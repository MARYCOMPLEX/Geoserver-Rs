# Xưởng bản đồ tương tác

**Xưởng bản đồ (Map Studio)** là không gian tương tác hợp nhất phục vụ kiểm chứng biên tập bản đồ hằng ngày, rà soát xếp chồng nhiều lớp bản đồ và truy vấn thuộc tính đối tượng. Tầng bên dưới sử dụng **MapLibre GL JS** đóng gói ngoại tuyến kết hợp với các lớp **WMS / lát vector MVT** kết xuất thời gian thực từ động cơ thuần Rust `gs-render`, đồng thời hỗ trợ tăng tốc phần cứng GPU và tự động chuyển về kết xuất chuẩn phía máy chủ trong môi trường không có GPU.

---

## Ảnh chụp giao diện thực tế (Hai chủ đề tối và sáng)

### Ảnh chụp thực tế chủ đề tối

![Xưởng bản đồ tương tác chủ đề tối](/images/vi/04-map-studio-dark.webp)

### Ảnh chụp thực tế chủ đề sáng

![Xưởng bản đồ tương tác chủ đề sáng](/images/vi/05-map-studio-light.webp)

---

## Tính năng nổi bật

1. **Xếp chồng đa lớp và điều khiển ẩn hiện thời gian thực**:
   - Cây lớp bản đồ bên trái cho phép bật tắt bất kỳ lớp bản đồ vector/raster hoặc nhóm lớp bản đồ nào đã xuất bản, thay đổi linh hoạt thứ tự xếp chồng, thanh trượt độ trong suốt, kiểu hiển thị gán kèm và thu phóng một chạm vừa khung bao của lớp mục tiêu (Zoom to Layer).
2. **So sánh kéo màn rèm giữa xem trước máy khách và kết xuất chuẩn từ máy chủ (Swipe)**:
   - Cho phép kích hoạt chế độ chia màn hình kéo rèm để đối chiếu trực tiếp hai phiên bản kiểu hiển thị khác nhau của cùng một lớp bản đồ, hoặc so sánh lát vector WebGL với ảnh raster WMS chuẩn xuất từ `tiny-skia` phía máy chủ, bảo đảm độ chính xác từng điểm ảnh trước khi đưa vào vận hành.
3. **Truy vấn thuộc tính đối tượng cấp điểm ảnh (`GetFeatureInfo`)**:
   - Nhấp trực tiếp lên bất kỳ đối tượng nào trên bản đồ để tự động gửi yêu cầu OGC WMS `GetFeatureInfo` (máy chủ tự động mở rộng bán kính vùng đệm chọn dựa theo kích thước ký hiệu thực tế, hỗ trợ cả đối tượng vector lẫn lấy mẫu giá trị điểm ảnh kênh raster), hiển thị bảng thuộc tính có cấu trúc ngay tại bảng nổi bên phải.
4. **Lọc động thời gian thực bằng CQL2**:
   - Không cần chỉnh sửa dữ liệu gốc hay tạo lớp mới; người dùng có thể nhập trực tiếp biểu thức lọc chuẩn `CQL2` (như `PERSONS > 5000000` hoặc vị từ không gian `S_INTERSECTS(...)`) ngay trên bàn làm việc để lọc tức thì các đối tượng đang hiển thị.
5. **Thanh thông số GIS dạng kính mờ (HUD) và chia sẻ nhanh**:
   - Hiển thị thời gian thực hệ quy chiếu tọa độ hiện hành (ví dụ `EPSG:3857` / `EPSG:4326`), tọa độ kinh vĩ độ theo con trỏ chuột, mẫu số tỷ lệ chuẩn OGC và mức thu phóng.
   - Hỗ trợ sao chép một chạm liên kết WMS / WMTS / XYZ / TileJSON tương ứng với khung nhìn hiện tại, hoặc xuất tệp dự án gốc **QGIS (`.qgs`)** để mở trực tiếp trong QGIS.
