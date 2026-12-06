# Xưởng thiết kế kiểu bản đồ

**Xưởng thiết kế kiểu bản đồ (Style Studio)** xóa bỏ hoàn toàn cách thiết kế kiểu truyền thống vốn phải viết tay XML dài dòng và chỉnh sửa mù rồi khởi động lại. Công cụ hợp nhất trong cùng một không gian làm việc: **trình hướng dẫn phân cấp màu trực quan, trình soạn thảo mã nguồn Monaco chuyên nghiệp, chuyển đổi hai chiều SLD và MapLibre kèm báo cáo chẩn đoán, xem trước kết xuất chuẩn thời gian thực từ máy chủ và khôi phục lịch sử phiên bản**.

---

## Ảnh chụp giao diện thực tế (Hai chủ đề tối và sáng)

### Ảnh chụp thực tế chủ đề tối

![Xưởng thiết kế kiểu bản đồ chủ đề tối](/images/vi/06-style-studio-dark.webp)

### Ảnh chụp thực tế chủ đề sáng

![Xưởng thiết kế kiểu bản đồ chủ đề sáng](/images/vi/07-style-studio-light.webp)

---

## Tính năng nổi bật

1. **Lõi `StyleIR` thống nhất hỗ trợ gốc hai định dạng**:
   - Hỗ trợ đồng thời **OGC SLD 1.0 / Symbology Encoding 1.1 (XML)** và **MapLibre Style Specification v8 (JSON)**.
   - Khi biên tập và lưu trữ, hệ thống **giữ nguyên vẹn văn bản mã nguồn và chú thích gốc**, trong khi phần phụ trợ biên dịch tức thì sang `StyleIR` kiểu hóa chặt chẽ để `gs-render` kết xuất tốc độ cao.
2. **Chuyển đổi một chạm giữa SLD và MapLibre kèm báo cáo chẩn đoán**:
   - Nhấn nút chuyển đổi trên thanh công cụ để chuyển đổi hai chiều giữa SLD XML và MapLibre JSON.
   - Tự động áp dụng công thức điểm ảnh chuẩn OGC 0,28 mm cho phép quy đổi chính xác `ScaleDenominator <-> Zoom` và xuất ra **Conversion Report** có cấu trúc, chỉ rõ từng quy tắc thuộc mức `Exact` (chuyển đổi chính xác), `Approximated` (ánh xạ gần đúng) hay `Unsupported` (chỉ hỗ trợ phía máy chủ).
3. **Biểu mẫu trực quan và trình hướng dẫn phân cấp màu**:
   - Không cần ghi nhớ cú pháp thẻ XML để điều chỉnh màu tô, độ rộng đường viền, kiểu nét đứt, kích thước ký hiệu điểm, phông chữ nhãn và viền sáng (Halo), cũng như bảng dải màu (ColorMap) cho ảnh raster DEM.
   - Hỗ trợ tự động tính dải màu phân cấp khoảng đều hoặc phân vị theo trường số của dữ liệu vector (như dân số, diện tích, độ cao) và sinh ngay các quy tắc hiển thị tương ứng.
4. **Trình soạn thảo mã Monaco ngoại tuyến tích hợp**:
   - Tích hợp 100% ngoại tuyến Monaco Editor (bao gồm Worker XML/JSON/CQL2 cục bộ) cùng phông chữ hỗ trợ ký tự ghép `JetBrains Mono Variable`, hỗ trợ phím tắt `Ctrl+S` để lưu, tô sáng cú pháp và **gạch chân báo lỗi ngay tại dòng mã** trả về từ trình kiểm định `gs-style`.
5. **Xem trước trực tiếp từ máy chủ và khôi phục phiên bản**:
   - Khung xem trước bên phải cho phép gắn bất kỳ lớp bản đồ thực tế nào để gọi tức thì `/api/v1/styles/preview` và `GetLegendGraphic` nhằm làm mới bản đồ kết xuất và bảng chú giải.
   - Mỗi lần lưu đều tự động tạo bản chụp phiên bản kiểu hiển thị bất biến, hỗ trợ đối chiếu khác biệt và khôi phục một chạm về phiên bản trước đó bất cứ lúc nào.
