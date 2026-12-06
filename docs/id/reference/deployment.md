# Penerapan Produksi dan Intranet Luring

GeoServer-RS dirancang secara khusus untuk tiga skenario penerapan utama: **intranet pemerintahan/korporasi terisolasi (air-gapped), server fisik Linux/Windows tradisional, serta klaster Kubernetes cloud-native**.

---

## 1. Penerapan Luring Server Tunggal Linux (`systemd`)

1. Salin biner tunggal `gs-server` hasil kompilasi beserta contoh konfigurasi `geoserver.example.toml` ke host luring tujuan (tanpa perlu memasang JDK, GDAL, PROJ, maupun OpenSSL):

```bash
sudo install -m 0755 gs-server /usr/local/bin/gs-server
sudo mkdir -p /etc/geoserver /var/lib/geoserver /var/log/geoserver
sudo cp geoserver.example.toml /etc/geoserver/geoserver.toml
```

2. Buat kunci utama AES-256-GCM 32 bita untuk mengenkripsi kata sandi sumber data (cadangkan dengan aman dan jangan pernah dimasukkan ke repositori kode):

```bash
openssl rand -base64 32 | sudo tee /etc/geoserver/master.key >/dev/null
sudo chmod 0600 /etc/geoserver/master.key
```

3. Validasi berkas konfigurasi lalu pasang dan aktifkan layanan sistem:

```bash
gs-server config validate --config /etc/geoserver/geoserver.toml
sudo gs-server service install \
  --name geoserver-rs \
  --data-dir /var/lib/geoserver
sudo systemctl enable --now geoserver-rs
```

---

## 2. Penerapan Klaster Docker dan Kubernetes

Direktori `deploy/` pada repositori menyediakan paket kontainer dan orkestrasi siap pakai:

- **Docker / Compose**: Terletak di `deploy/docker/`, menggunakan kompilasi multi-tahap untuk menghasilkan citra kontainer sangat ringkas yang dapat langsung diimpor ke jaringan intranet luring.
- **Helm Chart**: Terletak di `deploy/helm/`, telah mengonfigurasi probe `/healthz` (Liveness), `/readyz` (Readiness), `/metrics` (Prometheus ServiceMonitor), serta penskalaan horizontal otomatis (HPA).
- **Templat Reverse Proxy**: Terletak di `deploy/proxy/`, mencakup templat penguatan Nginx, Caddy, dan `systemd` yang meneruskan header `X-Forwarded-Proto`, `X-Forwarded-Host`, serta aliran SSE secara tepat (dengan buffering dinonaktifkan).

### Arsitektur yang Direkomendasikan untuk Klaster Multi-Replika Tanpa Status

Saat menjalankan 2 replika `gs-server` atau lebih:
1. **Basis Data Katalog**: Gunakan `PostgreSQL` sebagai pengganti SQLite lokal (manfaatkan `gs-server db migrate-to-postgres` untuk memigrasikan katalog SQLite tunggal ke PostgreSQL secara mulus). Perubahan katalog disiarkan lewat PostgreSQL `LISTEN/NOTIFY` agar seluruh node klaster memperbarui `ArcSwap<CatalogSnapshot>` dalam hitungan milidetik.
2. **Cache Ubin L2**: Konfigurasikan penyimpanan objek bersama S3 / MinIO (`object_store`) atau volume penyimpanan berkecepatan tinggi bersama untuk mencegah rendering ubin duplikat antar-node.
3. **Kunci Utama Seragam**: Seluruh replika klaster wajib berbagi `GS_MASTER_KEY` yang sama guna mendekripsi kredensial sumber data dalam basis data.

---

## 3. Kompilasi Luring Penuh dari Kode Sumber (Air-Gapped)

Apabila domain keamanan target melarang akses internet sepenuhnya, siapkan dependensi luring terlebih dahulu pada mesin perantara yang terhubung internet:

```bash
# Kemas cache dependensi Rust dan frontend di lingkungan terhubung internet
cargo vendor vendor/
pnpm --dir ui fetch

# Salin seluruh repositori beserta vendor/ dan pnpm-store/ ke intranet, lalu kompilasi secara luring
pnpm --dir ui install --offline
pnpm --dir ui run verify
cargo build --release --offline -p gs-server
```

Untuk rincian lebih lanjut terkait sertifikat internal, isolasi kotak pasir keamanan, dan verifikasi paket luring, lihat [Spesifikasi Penerapan Luring dan Intranet (EN)](/OFFLINE_DEPLOYMENT).
