# Câu hỏi thường gặp và Xử lý sự cố (FAQ)

## Cài đặt và Khởi chạy

### Câu 1: Chạy GeoServer-RS có cần cài đặt trước Java, GDAL hoặc PROJ không?
**Không cần.** Bản biên dịch mặc định là tệp nhị phân liên kết tĩnh 100% thuần Rust, nhúng sẵn `geo`, `i_overlay`, `proj4rs` (gồm kho EPSG/CGCS2000 ngoại tuyến), `tiny-skia`, `cosmic-text` và SQLite. Chỉ khi cần đọc một số định dạng ảnh viễn thám hoặc CAD độc quyền cũ ít phổ biến, bạn mới cần bật tùy chọn trình điều hợp GDAL thông qua `--features gdal-ext`.

### Câu 2: Quên lưu mật khẩu quản trị viên ngẫu nhiên ở lần khởi chạy đầu tiên của máy chủ `gs-server` thì xử lý thế nào?
Chạy lệnh CLI sau để tạo lại mật khẩu mới an toàn hoặc đặt lại mật khẩu `admin` thông qua biến môi trường (lưu cơ sở dữ liệu bằng hàm băm Argon2id):

```bash
gs-server user reset-admin --data-dir ./data_dir --username admin
```

### Câu 3: Trên Windows, nhấp đúp `gs-desktop.exe` nhưng không hiện cửa sổ mới?
GeoServer-RS Desktop áp dụng khóa đơn phiên bản (single-instance lock) để bảo vệ toàn vẹn cơ sở dữ liệu danh mục. Nếu trước đó bạn đã đóng cửa sổ khi tùy chọn "chạy nền ở khay hệ thống" đang bật, việc nhấp đúp `gs-desktop.exe` sẽ tự động đánh thức và đưa cửa sổ hiện có lên trước; bạn cũng có thể nhấp chuột phải vào biểu tượng dưới khay hệ thống để chọn **Mở bàn làm việc** hoặc **Thoát**.

---

## Kết xuất bản đồ và Kiểu hiển thị

### Câu 4: Tại sao yêu cầu WMS 1.3.0 với `EPSG:4326` bị lệch vị trí hoặc trả về ảnh trắng?
Theo đặc tả chính thức OGC WMS 1.3.0, tham số `BBOX` của `EPSG:4326` bắt buộc tuân theo thứ tự **vĩ độ trước (`ymin,xmin,ymax,xmax`)**, trong khi WMS 1.1.1 và `CRS:84` sử dụng thứ tự **kinh độ trước (`xmin,ymin,xmax,ymax`)**. GeoServer-RS tuân thủ nghiêm ngặt tiêu chuẩn OGC; nếu ứng dụng máy khách quen truyền kinh độ trước, hãy sử dụng `CRS=CRS:84` hoặc `VERSION=1.1.1`.

### Câu 5: Bộ chứa Linux chạy trong mạng nội bộ có bị lỗi ô vuông khi kết xuất nhãn bản đồ đa ngôn ngữ hay tiếng Việt không?
**Không.** Động cơ mặc định nhúng sẵn bộ phông chữ dự phòng tinh gọn, đồng thời tự động quét phông chữ hệ thống của máy chủ và thư mục phông quản trị `<data_dir>/fonts/`. Bạn cũng có thể tải thêm các phông `.ttf`/`.otf` tùy chỉnh trong trang **Biểu tượng và Phông chữ** của Studio để áp dụng ngay lập tức.

### Câu 6: Có bình thường không khi vị trí nhãn chữ trên khung MapLibre khác nhẹ so với ảnh WMS xuất từ máy chủ?
**Hoàn toàn bình thường.** MapLibre GL JS trên trình duyệt sử dụng kỹ thuật kết xuất nhanh gần đúng bằng WebGL SDF, còn động cơ `gs-render` phía máy chủ sử dụng `tiny-skia` + `cosmic-text` + tránh va chạm nhãn chính xác bằng `rstar` (kết xuất chuẩn). Hãy dùng chức năng **xem trước chuẩn từ máy chủ / so sánh kéo màn rèm** trong **Xưởng bản đồ** hoặc **Xưởng thiết kế kiểu** để nghiệm thu kết quả xuất bản chính thức.

---

## Bảo mật và Di chuyển hệ thống

### Câu 7: Làm thế nào để chia sẻ bản đồ an toàn từ máy tính để bàn cho đồng nghiệp trong mạng LAN?
Khi bật tùy chọn **Chia sẻ mạng LAN** trong **Cài đặt hệ thống** hoặc trên khay hệ thống, `gs-server` sẽ chuyển địa chỉ lắng nghe sang `0.0.0.0` đồng thời **bắt buộc kích hoạt xác thực trên toàn bộ giao diện** nhằm ngăn truy cập ẩn danh trái phép. Bạn có thể vào trang **Người dùng và Khóa API** để cấp cho đồng nghiệp một API Key giới hạn đúng phạm vi quyền tối thiểu và có thời hạn hết hiệu lực.

### Câu 8: Sau khi di chuyển từ Java GeoServer nguyên bản, mã nguồn máy khách QGIS / OpenLayers hiện tại có phải sửa không?
Các đường dẫn điểm cuối dịch vụ OGC (`/geoserver/wms`, `/geoserver/wfs`, `/geoserver/wcs`, `/geoserver/gwc/service/wmts` và dịch vụ ảo theo không gian làm việc) đều giữ nguyên tính tương thích, nên ứng dụng bản đồ gần như không cần sửa đổi khi chuyển sang. Chỉ các kịch bản tự động hóa quản trị cũ gọi giao diện XML `/geoserver/rest/*` mới cần chuyển sang giao diện JSON kiểu hóa chặt chẽ `/api/v1/*`.
