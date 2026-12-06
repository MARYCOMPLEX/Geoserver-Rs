# Döşeme Önbelleği ve Arka Plan Görev Merkezi

GeoServer-RS, yüksek performanslı saf Rust döşeme önbelleği motoru **`gs-tilecache`** bileşenini yerleşik olarak içerir; ayrı bir GeoWebCache veya Redis kümesi kurmaya gerek kalmadan yüksek aktarım hızlı harita döşemesi hızlandırması ve eşzamansız görev yönetimi sağlar.

---

## 1. Döşeme Önbelleği Yönetimi (`/tile-cache`)

![Döşeme önbelleği yönetimi ekran görüntüsü](/images/tr/13-tile-cache.webp)

### Temel Özellikler

- **L1 + L2 Çift Katmanlı Önbellek Mimarisi**:
  - **L1 Sıcak Bellek Önbelleği**: `moka` tabanlı yüksek eşzamanlı LRU/TinyLFU önbelleği ile sık erişilen döşemelere mikrosaniye düzeyinde yanıt verir.
  - **L2 Kalıcı Depolama**: Yerel disk dizini, MBTiles veya S3/MinIO uyumlu `object_store` nesne depolamasını destekler.
- **3×3 Metatile Birleştirme ve Singleflight Yığılma Koruması**:
  - İlk önbellek ıskalamasında 3×3 süper döşeme (Metatile) tek seferde çizilip alt döşemelere bölünür; böylece hem döşeme sınırlarından taşan etiketlerin kesilmesi önlenir hem de yüksek eşzamanlılık altında aynı bölgenin yinelenerek çizilip CPU'yu tüketmesi engellenir.
- **Yerleşik Yaygın Izgara Kümeleri (GridSets)**:
  - `WebMercatorQuad` (`EPSG:3857`), `WorldCRS84Quad` (`EPSG:4326`) ve `CGCS2000` (`EPSG:4490`) standart ızgara kümeleri yerleşiktir; ayrıca özel ızgara kümeleri tanımlanabilir.
- **Katman Bazlı Yapılandırma ve Tek Tıkla Ön Oluşturma / Temizleme**:
  - Her katman için ayrı ayrı önbellek biçimi (PNG / JPEG / WebP / MVT vektör döşemesi), yakınlaştırma düzeyi aralığı ve parametre filtreleri ayarlanabilir; tek tıkla **Seed (ön oluşturma)** veya **Truncate (alansal/tüm önbelleği temizleme)** başlatılabilir.
  - **WFS-T** üzerinden detay ekleme, güncelleme veya silme işlemi yapıldığında motor, etkilenen geometri sınırları dahilindeki döşemeleri otomatik ve hassas biçimde geçersiz kılar.

---

## 2. Arka Plan Görev Merkezi (`/tasks`)

![Arka plan görev merkezi ekran görüntüsü](/images/tr/14-tasks.webp)

- **Birleşik Eşzamansız Görev İzleme**: Tüm döşeme ön oluşturma (Seed), temizleme (Truncate), toplu veri içe aktarma, klasik sürüm geçişi ve anlık görüntü geri yükleme görevlerini tek ekranda toplar.
- **Canlı İlerleme ve Günlük Takibi**: SSE (Server-Sent Events) üzerinden görev ilerleme yüzdesini, tamamlanan döşeme sayısını, geçen süreyi ve yapılandırılmış yürütme günlüklerini gerçek zamanlı iletir; uzun süren etkin görevler kaynak sızıntısı olmadan `CancellationToken` tabanlı işbirlikçi iptal mekanizmasıyla güvenle durdurulabilir.
