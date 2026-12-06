# Kiến trúc hai chế độ: Trạm làm việc máy tính để bàn vs Máy chủ

Một trong những điểm mạnh kỹ thuật nổi bật của GeoServer-RS là triết lý **"Một động cơ không gian thuần Rust duy nhất, hai hình thái vận hành bổ trợ cho nhau"**. Dù đang biên tập bản đồ cục bộ trên máy tính xách tay cá nhân hay vận hành cụm độ sẵn sàng cao trong trung tâm dữ liệu, toàn bộ mã nguồn xử lý hình học, biên dịch kiểu hiển thị, kết xuất bản đồ, kiểm soát truy cập không gian ACL và phân tích giao thức OGC đều được **tái sử dụng 100%**, loại bỏ triệt để sự sai lệch giữa kết quả thiết kế cục bộ và kết quả xuất bản trên môi trường sản xuất.

---

## So sánh kiến trúc hai chế độ

```text
┌────────────────────────────────────────────────────────────────────────────┐
│                     GeoServer-RS Studio (React 19 UI)                      │
│     Cùng một giao diện hai chủ đề sáng tối · Đóng gói ngoại tuyến 100%     │
└───────────────────┬────────────────────────────────────┬───────────────────┘
                    │ Tauri IPC + 127.0.0.1 Ephemeral    │ Same-Origin HTTP/HTTPS
                    ▼                                    ▼
┌────────────────────────────────────┐   ┌────────────────────────────────────┐
│ Chế độ A: Trạm làm việc để bàn gốc │   │  Chế độ B: Máy chủ không giao diện │
│ gs-desktop (Tauri v2 Shell)        │   │  gs-server (Single Binary / K8s)   │
├────────────────────────────────────┤   ├────────────────────────────────────┤
│ • Giám sát tiến trình gs-server    │   │ • Chạy độc lập Linux/Windows/K8s   │
│   --child độc lập                  │   │ • Danh mục SQLite WAL / PostgreSQL │
│ • Truyền mã phiên CSPRNG qua stdin │   │ • Đồng bộ nóng qua LISTEN/NOTIFY   │
│ • Đăng ký cục bộ không sao chép    │   │ • Tích hợp systemd / Windows Svc   │
│ • Khay hệ thống & chia sẻ mạng LAN │   │ • HTTPS rustls và Prometheus sẵn   │
│ • Xuất dự án QGIS (.qgs) một chạm  │   │                                    │
└───────────────────┬────────────────┘   └───────────────────▲────────────────┘
                    │                                        │
                    └───── Đồng bộ cụm (/api/v1/sync/*) ─────┘
                      So sánh Diff · Kiểm tra xung đột · Áp dụng nguyên tử
```

---

## Bối cảnh áp dụng và khuyến nghị lựa chọn

| Tiêu chí | Trạm làm việc máy tính để bàn gốc (`gs-desktop`) | Máy chủ / Cụm triển khai (`gs-server`) |
| :--- | :--- | :--- |
| **Đối tượng sử dụng điển hình** | Kỹ sư biên tập bản đồ GIS, chuyên gia viễn thám/phân tích không gian, lập trình viên tích hợp hệ thống | Kỹ sư vận hành (DevOps/SRE), kiến trúc sư nền tảng GIS, trung tâm dữ liệu bản đồ doanh nghiệp |
| **Cách thức khởi chạy** | Nhấp đúp tệp thực thi, tự động giám sát tiến trình con `gs-server` | CLI / `systemd` / Windows Service / Docker / Helm |
| **Nhập dữ liệu** | Hỗ trợ hộp thoại chọn tệp gốc của hệ điều hành và **đăng ký đường dẫn cục bộ không sao chép** | Hỗ trợ tải lên phân mảnh nối tiếp trên trình duyệt, gắn thư mục máy chủ, kết nối trực tiếp PostGIS |
| **Chính sách bảo mật mặc định** | Lắng nghe cổng ngẫu nhiên trên `127.0.0.1` + mã phiên tạm qua `stdin`; bắt buộc bật xác thực khi chia sẻ qua mạng LAN | Mặc định bắt buộc xác thực (JWT / API Key / Basic / OIDC), hỗ trợ tải nóng chứng chỉ TLS |
| **Bảo vệ chống lỗi và chế độ an toàn** | Tích hợp khởi động lại theo độ trễ hàm mũ và cơ chế ngắt mạch, hỗ trợ chuyển nhanh sang Chế độ an toàn chỉ đọc để xử lý sự cố | Hỗ trợ cách ly sandbox trên `systemd` cùng đầu dò Liveness/Readiness trên Kubernetes |
| **Quản lý đa phiên bản máy chủ** | Bộ chọn trạm làm việc trên thanh tiêu đề cho phép chuyển tức thì giữa **động cơ cục bộ** và nhiều **cụm kiểm thử/sản xuất từ xa** | Chạy đơn nút hoặc kết hợp bộ cân bằng tải bên ngoài tạo cụm đa bản sao không trạng thái |

---

## Quy trình cộng tác nhóm khuyến nghị: Biên tập cục bộ -> Xuất bản cụm một chạm

1. **Lặp nhanh cục bộ không sao chép**: Trên máy tính cá nhân, dùng `gs-desktop` gắn trực tiếp các tệp Shapefile / GeoPackage / GeoTIFF dung lượng lớn, tinh chỉnh kiểu hiển thị SLD / MapLibre trong **Xưởng thiết kế kiểu** và kiểm chứng chất lượng kết xuất chuẩn từ máy chủ bằng công cụ so sánh kéo màn rèm.
2. **Thêm kết nối cụm từ xa**: Tại trình đơn chọn phiên bản máy chủ trên thanh công cụ hoặc trong trang **Đồng bộ cụm**, thêm địa chỉ và thông tin xác thực của `gs-server` môi trường kiểm thử/sản xuất (trên máy tính để bàn, thông tin đăng nhập được mã hóa lưu trong Keyring gốc của hệ điều hành).
3. **Xem trước sai khác và đẩy gia tăng**: Vào trang **Đồng bộ cụm** chạy lệnh so sánh `Diff` để kiểm tra chính xác các không gian làm việc, lớp bản đồ và kiểu hiển thị sắp được thêm mới, cập nhật hoặc xóa bỏ; sau khi xác nhận không có xung đột, thực thi `Apply` một chạm để phát hành nguyên tử lên cụm sản xuất.
4. **Lưu trữ bản chụp và khôi phục tức thì**: Tại trang **Bản chụp cấu hình**, xuất bản chụp khai báo định dạng YAML/JSON đưa vào kho Git nhằm thực hiện kiểm toán GitOps cho danh mục không gian và khôi phục trong vài giây khi cần thiết.
