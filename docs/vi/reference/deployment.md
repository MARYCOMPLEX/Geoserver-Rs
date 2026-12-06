# Triển khai sản xuất và Mạng nội bộ ngoại tuyến

GeoServer-RS được thiết kế gốc cho ba mô hình triển khai trọng yếu: **mạng nội bộ ngoại tuyến/tách biệt mạng (air-gapped) của cơ quan và doanh nghiệp, máy chủ vật lý Linux/Windows truyền thống và cụm Kubernetes đám mây gốc**.

---

## 1. Triển khai ngoại tuyến trên máy chủ Linux đơn lẻ (`systemd`)

1. Sao chép tệp nhị phân đơn nhất `gs-server` đã biên dịch cùng tệp cấu hình mẫu `geoserver.example.toml` sang máy chủ ngoại tuyến đích (không cần cài đặt JDK, GDAL, PROJ hay OpenSSL):

```bash
sudo install -m 0755 gs-server /usr/local/bin/gs-server
sudo mkdir -p /etc/geoserver /var/lib/geoserver /var/log/geoserver
sudo cp geoserver.example.toml /etc/geoserver/geoserver.toml
```

2. Tạo khóa chủ AES-256-GCM dài 32 byte để mã hóa mật khẩu kho dữ liệu (lưu dự phòng cẩn thận, tuyệt đối không đưa vào kho mã nguồn):

```bash
openssl rand -base64 32 | sudo tee /etc/geoserver/master.key >/dev/null
sudo chmod 0600 /etc/geoserver/master.key
```

3. Kiểm định cấu hình và cài đặt dịch vụ hệ thống:

```bash
gs-server config validate --config /etc/geoserver/geoserver.toml
sudo gs-server service install \
  --name geoserver-rs \
  --data-dir /var/lib/geoserver
sudo systemctl enable --now geoserver-rs
```

---

## 2. Triển khai cụm Docker và Kubernetes

Thư mục `deploy/` trong kho mã nguồn cung cấp trọn bộ tài nguyên đóng gói bộ chứa và điều phối cụm:

- **Docker / Compose**: Nằm tại `deploy/docker/`, xây dựng ảnh bộ chứa siêu gọn qua biên dịch đa giai đoạn, sẵn sàng xuất/nhập ảnh để chạy trong mạng nội bộ ngoại tuyến.
- **Helm Chart**: Nằm tại `deploy/helm/`, cấu hình sẵn đầu dò `/healthz` (Liveness), `/readyz` (Readiness), `/metrics` (Prometheus ServiceMonitor) và tự động mở rộng ngang đa bản sao (HPA).
- **Mẫu proxy ngược**: Nằm tại `deploy/proxy/`, bao gồm các cấu hình tăng cường bảo mật cho Nginx / Caddy / systemd, chuyển tiếp đúng tiêu đề `X-Forwarded-Proto`, `X-Forwarded-Host` và luồng SSE (tắt bộ đệm trung gian).

### Kiến trúc khuyến nghị cho cụm đa bản sao không trạng thái

Khi triển khai từ 2 bản sao `gs-server` trở lên:
1. **Cơ sở dữ liệu danh mục**: Sử dụng `PostgreSQL` thay cho SQLite cục bộ (có thể chuyển đổi mượt mà từ SQLite đơn máy sang PostgreSQL bằng lệnh `gs-server db migrate-to-postgres`). Mọi thay đổi danh mục được lan truyền qua `LISTEN/NOTIFY` của PostgreSQL giúp toàn cụm làm mới `ArcSwap<CatalogSnapshot>` trong vài mili-giây.
2. **Bộ nhớ đệm lát bản đồ tầng L2**: Cấu hình kho đối tượng dùng chung S3 / MinIO (`object_store`) hoặc ổ lưu trữ dùng chung hiệu năng cao để tránh kết xuất lặp lại giữa các nút.
3. **Khóa chủ thống nhất**: Tất cả các bản sao trong cụm dùng chung một khóa `GS_MASTER_KEY` để giải mã thông tin xác thực kho dữ liệu lưu trong cơ sở dữ liệu.

---

## 3. Biên dịch ngoại tuyến hoàn toàn từ mã nguồn (Air-Gapped)

Trong trường hợp vùng bảo mật đích không cho phép bất kỳ kết nối Internet nào, hãy chuẩn bị trước gói phụ thuộc ngoại tuyến trên máy trung chuyển có mạng:

```bash
# Đóng gói bộ đệm phụ thuộc Rust và giao diện trong môi trường có mạng
cargo vendor vendor/
pnpm --dir ui fetch

# Chuyển toàn bộ kho mã nguồn + vendor/ + pnpm-store/ vào mạng nội bộ để biên dịch ngoại tuyến
pnpm --dir ui install --offline
pnpm --dir ui run verify
cargo build --release --offline -p gs-server
```

Để biết thêm chi tiết về chứng chỉ nội bộ, hộp cát bảo mật và kiểm định gói ngoại tuyến, tham khảo [Quy chuẩn triển khai ngoại tuyến và mạng nội bộ (EN)](/OFFLINE_DEPLOYMENT).
