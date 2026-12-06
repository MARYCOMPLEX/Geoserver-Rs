# Bộ nhớ đệm lát bản đồ và Trung tâm tác vụ nền

GeoServer-RS tích hợp sẵn động cơ **bộ nhớ đệm lát bản đồ** hiệu năng cao thuần Rust **`gs-tilecache`**, mang lại khả năng tăng tốc phân phối lát bản đồ thông lượng lớn và điều phối tác vụ bất đồng bộ mà không cần triển khai thêm cụm GeoWebCache hay Redis độc lập.

---

## 1. Quản lý Bộ nhớ đệm lát bản đồ (`/tile-cache`)

![Ảnh chụp thực tế quản lý Bộ nhớ đệm lát bản đồ](/images/vi/13-tile-cache.webp)

### Tính năng cốt lõi

- **Kiến trúc bộ nhớ đệm hai tầng L1 + L2**:
  - **Tầng L1 trên RAM cho dữ liệu nóng**: Xây dựng trên bộ nhớ đệm đồng thời cao LRU/TinyLFU `moka`, phản hồi ở mức micro-giây đối với các lát bản đồ truy cập tần suất cao.
  - **Tầng L2 lưu trữ bền vững**: Hỗ trợ thư mục đĩa cục bộ, tệp MBTiles hoặc kho lưu trữ đối tượng `object_store` tương thích S3/MinIO.
- **Gộp siêu lát 3×3 Metatile kèm cơ chế chống dội tải Singleflight**:
  - Khi lần đầu truy cập chưa có trong bộ nhớ đệm, hệ thống kết xuất gộp siêu lát 3×3 rồi chia tách, vừa loại bỏ triệt để hiện tượng nhãn bản đồ bị cắt cụt qua ranh giới lát, vừa ngăn các yêu cầu đồng thời cao kích hoạt kết xuất trùng lặp làm quá tải CPU.
- **Tích hợp sẵn các bộ lưới không gian (GridSets) phổ biến**:
  - Hỗ trợ mặc định `WebMercatorQuad` (`EPSG:3857`), `WorldCRS84Quad` (`EPSG:4326`) và bộ lưới tiêu chuẩn `CGCS2000` (`EPSG:4490`), đồng thời cho phép định nghĩa thêm bộ lưới không gian tùy chỉnh.
- **Cấu hình theo từng lớp bản đồ và Tạo trước / Xóa bộ nhớ đệm một chạm**:
  - Cho phép cấu hình riêng cho từng lớp bản đồ các định dạng lưu đệm (PNG / JPEG / WebP / lát vector MVT), khoảng mức thu phóng và bộ lọc tham số; hỗ trợ khởi chạy một chạm tác vụ **Seed (tạo trước lát bản đồ)** hoặc **Truncate (xóa bộ nhớ đệm theo vùng hoặc toàn bộ)**.
  - Khi có giao dịch thêm, sửa, xóa đối tượng qua **WFS-T**, động cơ tự động làm mất hiệu lực chính xác vùng lát bản đồ tương ứng với khung bao hình học bị tác động.

---

## 2. Trung tâm tác vụ nền (`/tasks`)

![Ảnh chụp thực tế Trung tâm tác vụ nền](/images/vi/14-tasks.webp)

- **Giám sát tập trung tác vụ bất đồng bộ**: Hiển thị thống nhất toàn bộ tác vụ tạo trước lát bản đồ (Seed), xóa bộ nhớ đệm lát (Truncate), nhập dữ liệu hàng loạt, di chuyển từ bản gốc và khôi phục bản chụp cấu hình.
- **Theo dõi tiến độ và nhật ký thời gian thực**: Đẩy trực tiếp qua SSE (Server-Sent Events) tỷ lệ phần trăm tiến độ, số lượng lát đã hoàn thành, thời gian thực thi và nhật ký có cấu trúc; cho phép hủy an toàn chỉ bằng một lần nhấn đối với các tác vụ chạy dài (hủy hợp tác qua `CancellationToken`, không gây rò rỉ tài nguyên hệ thống).
