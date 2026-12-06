# Stil Stüdyosu

**Stil Stüdyosu (Style Studio)**; uzun XML dosyalarını elle yazıp körlemesine sunucu yeniden başlatmaya dayanan geleneksel harita stillendirme deneyimini tamamen geride bırakır. **Görsel sınıflandırma ve renklendirme sihirbazını, profesyonel Monaco kod düzenleyicisini, kayıpsız/kayıplı çift yönlü SLD ve MapLibre dönüştürme tanılamasını, canlı yetkili sunucu önizlemesini ve sürüm geçmişinden geri almayı** tek bir çalışma alanında birleştirir.

---

## Canlı Arayüz Görünümleri (Koyu ve Açık Çift Tema)

### Koyu Tema Ekran Görüntüsü

![Stil Stüdyosu koyu tema ekran görüntüsü](/images/tr/06-style-studio-dark.webp)

### Açık Tema Ekran Görüntüsü

![Stil Stüdyosu açık tema ekran görüntüsü](/images/tr/07-style-studio-light.webp)

---

## Öne Çıkan Yetenekler

1. **Birleşik `StyleIR` Çekirdeği ve Çift Biçim Yerel Desteği**:
   - Hem **OGC SLD 1.0 / Symbology Encoding 1.1 (XML)** hem de **MapLibre Style Specification v8 (JSON)** biçimlerini yerel olarak destekler.
   - Düzenleme ve kaydetme sırasında **özgün kaynak metni ve yorum satırlarını eksiksiz korur**; arka uç ise bunu yüksek hızlı harita çizimi için anında güçlü tipli `StyleIR` yapısına derler.
2. **Tek Tıkla Çift Yönlü SLD ve MapLibre Dönüştürme ve Tanılama Raporu**:
   - Araç çubuğundaki dönüştürme düğmesiyle SLD XML ve MapLibre JSON arasında çift yönlü dönüşüm yapılabilir.
   - OGC 0,28 mm standart piksel formülüne uyarak `ScaleDenominator` ile `Zoom` düzeyleri arasındaki dönüşümü kesin biçimde hesaplar ve her kuralın `Exact` (tam dönüşüm), `Approximated` (yaklaşık eşleme) veya `Unsupported` (yalnızca sunucu destekli) durumunu açıkça bildiren yapılandırılmış bir **Conversion Report** üretir.
3. **Görsel Formlar ve Sınıflandırma / Renklendirme Sihirbazı**:
   - XML etiket sözdizimini ezberlemeye gerek kalmadan görsel formlar üzerinden dolgu rengi, kenarlık kalınlığı, kesikli çizgi deseni, nokta sembol boyutu, çok dilli etiket yazı tipi ve hale (Halo) ile raster DEM renk skalası (`ColorMap`) düzenlenebilir.
   - Sayısal vektör alanları (nüfus, alan, yükseklik vb.) için eşit aralıklı veya yüzdelik dilim (quantile) renk skalalarını otomatik hesaplayıp karşılık gelen stil kurallarını oluşturur.
4. **Gömülü Çevrimdışı Monaco Kod Düzenleyici**:
   - %100 çevrimdışı paketlenmiş Monaco Düzenleyici (yerel XML/JSON/CQL2 Worker desteğiyle) ve `JetBrains Mono Variable` ligatürlü yazı tipini içerir; `Ctrl+S` ile kaydetme, sözdizimi renklendirme ve `gs-style` doğrulayıcısından gelen **satır içi dalgalı hata işaretlemeleri** sunar.
5. **Canlı Yetkili Sunucu Önizlemesi ve Sürüm Geri Alma**:
   - Sağdaki önizleme alanı, seçilen herhangi bir gerçek katmana bağlanarak sunucunun `/api/v1/styles/preview` ve `GetLegendGraphic` uç noktaları üzerinden harita görüntüsünü ve lejantı anlık yeniler.
   - Her kaydetme işleminde değişmez bir stil sürüm anlık görüntüsü saklanır; geçmiş sürümler arasındaki farklar incelenip tek tıkla önceki sürüme dönülebilir.

> Kural bazlı eksiksiz SLD/SE ve MapLibre uyumluluk belirtimi için bkz. [Stil Uyumluluk Referansı (EN)](/STYLE_COMPATIBILITY).
