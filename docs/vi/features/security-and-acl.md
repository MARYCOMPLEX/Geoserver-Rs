# Trung tâm bảo mật và Kiểm soát truy cập không gian (Spatial ACL)

Trong các nền tảng dữ liệu không gian của cơ quan và doanh nghiệp, chỉ kiểm soát ở mức "người dùng có được phép xem một lớp bản đồ hay không" thường là chưa đủ; thực tế nghiệp vụ đòi hỏi giới hạn chính xác hơn, chẳng hạn **"cán bộ quản lý địa bàn chỉ được xem các đối tượng nằm trong đa giác ranh giới phụ trách và phải ẩn các cột thuộc tính nhạy cảm"**. GeoServer-RS xây dựng trực tiếp cơ chế **xác thực RBAC** và **động cơ kiểm soát truy cập không gian theo luồng (`gs-security`)** ngay trong tầng nhân, thực thi đồng nhất và đẩy xuống mọi giao thức OGC.

---

## 1. Ma trận kiểm soát truy cập không gian và Trình mô phỏng quy tắc (`/acl`)

![Ảnh chụp thực tế Ma trận kiểm soát truy cập không gian ACL](/images/vi/19-acl-studio.webp)

### Kiểm soát truy cập không gian tinh gọn theo 4 chiều

1. **Khớp chủ thể và tài nguyên**: Định nghĩa các quy tắc có thứ tự ưu tiên theo vai trò (Role), không gian làm việc (Workspace), lớp bản đồ cụ thể (Layer), loại giao thức (WMS / WFS / WMTS / WCS / OGC API) và hành động (Read / Write / Admin), hỗ trợ kéo thả sắp xếp độ ưu tiên.
2. **Bộ lọc CQL2 cấp dòng**: Gắn biểu thức CQL2 tiêu chuẩn cho quy tắc (ví dụ `region_code = '3301' AND status = 'PUBLIC'`); động cơ bắt buộc chèn điều kiện lọc này khi truy vấn cơ sở dữ liệu hoặc quét luồng tệp.
3. **Danh sách trắng trường thuộc tính (Column Allowlist)**: Chỉ định chính xác các cột thuộc tính được phép công bố; các trường nhạy cảm (như số định danh cá nhân, mã nội bộ) bị tước bỏ hoàn toàn ở các công đoạn `DescribeFeatureType`, `GetFeature`, `GetFeatureInfo` và mã hóa lát vector MVT.
4. **Cắt xén theo hàng rào đa giác không gian (Spatial Fence Clipping)**: Khoanh vùng đa giác hàng rào địa lý được phép truy cập bằng WKT / GeoJSON; các đối tượng vector cắt ngang ranh giới được thư viện thuần Rust `i_overlay` tự động cắt gọn trước khi xuất, còn ảnh raster và bản đồ kết xuất chỉ hiển thị phần nằm trong vùng cho phép.
5. **Trình mô phỏng quy tắc tích hợp (ACL Test Simulator)**: Nhập tổ hợp "vai trò người dùng + lớp bản đồ đích + thao tác giao thức + tọa độ điểm kiểm thử" để tính toán tức thì quy tắc khớp lệnh, kết luận cuối cùng (`ALLOW` / `DENY`), biểu thức CQL2 áp dụng và tập trường thuộc tính được nhìn thấy, loại trừ sai sót cấu hình.

---

## 2. Trung tâm bảo mật: Người dùng, Vai trò, API Key và Nhật ký kiểm toán (`/security`)

![Ảnh chụp thực tế Trung tâm bảo mật](/images/vi/20-security.webp)

- **Quản lý người dùng và vai trò**: Toàn bộ mật khẩu tài khoản cục bộ được lưu bằng hàm băm **Argon2id** chống dò tìm vét cạn bằng GPU; hỗ trợ kế thừa vai trò và phân quyền chi tiết.
- **Chuỗi xác thực đa giao thức**: Hỗ trợ đồng thời **JWT Bearer Token**, **HTTP Basic**, **Scoped API Key** (có phạm vi quyền, thời hạn hiệu lực và thu hồi một chạm) cùng tích hợp đăng nhập một lần **OIDC / OAuth2**.
- **Nhật ký kiểm toán bảo mật toàn trình**: Mọi thao tác thay đổi trên mặt phẳng quản trị và tác vụ nhạy cảm về bảo mật đều ghi nhận người thực hiện, địa chỉ IP nguồn, `request_id`, đối tượng thay đổi và dấu thời gian, hỗ trợ tra cứu theo điều kiện và xuất tệp (`/api/v1/audit/export`).
- **Phòng vệ theo chiều sâu bật mặc định**: Tích hợp sẵn cơ chế chặn SSRF cho URL gọi ra ngoài (ngăn SLD từ xa hoặc dịch vụ nối tầng dò quét dải mạng nội bộ), bảo vệ tiêu đề Host/Origin và nghiêm cấm truyền Token trong tham số truy vấn URL (tuân thủ chặt chẽ chuẩn xác thực qua HTTP Header). Xem thêm tại [Tài liệu tăng cường bảo mật (EN)](/SECURITY_HARDENING).
