# Nhật ký thay đổi phiên bản

Trang này ghi nhận các bước phát triển tính năng trọng yếu, nâng cấp kiến trúc và bản vá bảo mật qua từng phiên bản phát hành chính thức của GeoServer-RS (tuân thủ quy chuẩn [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)).

---

## `v0.1.0` — 2026-12-06 (Phiên bản xem trước mã nguồn mở hoàn chỉnh đầu tiên)

### Động cơ không gian cốt lõi (`gs-server` và 16 Crate)
- **Lõi không gian thuần Rust**: Hoàn thiện toàn bộ ngăn xếp gồm `gs-kernel`, `gs-geo`, `gs-crs`, `gs-cql2`, `gs-catalog`, `gs-security`, `gs-store-api`, `gs-stores`, `gs-style`, `gs-render`, `gs-tilecache`, `gs-ows`, `gs-ogcapi`, `gs-admin-api` và `gs-migrator`, mặc định không JVM và không thư viện động bên ngoài.
- **Hệ sinh thái giao thức OGC đầy đủ**: Hỗ trợ WMS 1.1.1/1.3.0, WFS 1.1/2.0 (gồm giao dịch ghi WFS-T), WMTS 1.0/XYZ/TMS/TileJSON, WCS 2.0.1 cùng các chuẩn hiện đại OGC API (Features / Tiles / Maps / Styles / Coverages / Processes).
- **Bộ nhớ đệm lát bản đồ tích hợp và bảo vệ tải đồng thời cao**: Triển khai `gs-tilecache` (L1 `moka` + L2 đĩa/MBTiles/S3, siêu lát 3×3 Metatile Singleflight, tự động làm mất hiệu lực bộ nhớ đệm sau WFS-T) cùng cơ chế đọc danh mục không khóa `ArcSwap<CatalogSnapshot>`.
- **Bảo mật và Kiểm soát truy cập không gian ACL**: Triển khai mật khẩu Argon2id, chuỗi xác thực JWT / API Key / Basic / OIDC, kiểm soát truy cập không gian theo luồng (bộ lọc CQL2 cấp dòng + danh sách trắng cột + cắt xén đa giác) và nhật ký kiểm toán toàn trình.
- **Kiểm chứng di chuyển từ bản gốc**: Kiểm thử thực tế với bộ dữ liệu chuẩn `data/release` của GeoServer nguyên bản, xác nhận đầy đủ tính tương thích về không gian làm việc, kho dữ liệu vector/raster, nhóm lớp bản đồ, kiểu hiển thị SLD và kết xuất bản đồ OGC.

### Trạm làm việc máy tính để bàn hai chế độ và giao diện Studio 2.0 (`gs-desktop` và `ui/`)
- **Vỏ ứng dụng máy tính để bàn gốc Tauri v2**: Giám sát tiến trình con độc lập `gs-server --child`, hỗ trợ bắt tay mã phiên an toàn qua `stdin`, đăng ký tệp cục bộ không sao chép, chạy nền khay hệ thống, khôi phục tiêu điểm cửa sổ và chia sẻ mạng LAN an toàn.
- **Giao diện Studio 2.0 hiện đại**: Thiết kế mới toàn bộ 22 khung nhìn chức năng cốt lõi với hai chủ đề **Tối Obsidian** và **Sáng chuẩn WCAG AA**, trang chủ hướng dẫn 3 bước cho người mới, thanh bên 236px phân nhóm rõ ràng, bảng lệnh toàn cục (`Ctrl+K`) và bảng chẩn đoán ở chân trang.
- **Phông chữ biến thiên mã nguồn mở 100% ngoại tuyến**: Đóng gói cục bộ `Inter Variable` (hỗ trợ cỡ quang học `opsz`), `Noto Sans SC Variable` và `JetBrains Mono Variable` (đều theo giấy phép SIL OFL 1.1), vượt qua kiểm toán CI không liên kết ngoài.
- **Tăng cường thông báo lỗi và khả năng chịu lỗi**: Lọc bỏ văn bản HTML gốc từ lỗi cổng kết nối không phải JSON và gộp trùng thông báo Toast theo loại lỗi, tránh tràn hộp thoại khi máy chủ phụ trợ ngoại tuyến hoặc khởi động lại.

### Hệ thống tài liệu và quy trình kỹ thuật mã nguồn mở
- Bổ sung trang tài liệu tĩnh chính thức xây dựng trên **VitePress** (`docs/`) cùng quy trình triển khai tự động lên **GitHub Pages** (`.github/workflows/docs.yml`), đính kèm 25 ảnh chụp màn hình thực tế độ phân giải cao và bộ tài liệu đa ngôn ngữ mã nguồn mở.
