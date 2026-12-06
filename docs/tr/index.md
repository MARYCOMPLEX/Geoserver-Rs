---
layout: home

hero:
  name: "GeoServer-RS"
  text: "Saf Rust Mekansal Veri Sunucusu ve Çift Kipli CBS İş İstasyonu"
  tagline: "Sıfır JVM · Harici dinamik kütüphane gerektirmez · %100 çevrimdışı kullanıma hazır · OGC WMS / WFS / WMTS / WCS ve modern OGC API uyumlu · Açık ve koyu çift temalı modern Studio arayüzü"
  image:
    src: /logo.svg
    alt: GeoServer-RS Logo
  actions:
    - theme: brand
      text: 5 Dakikada Hızlı Başlangıç
      link: /tr/guide/quick-start
    - theme: alt
      text: Tüm Özellikler Rehberi (25 Ekran Görüntüsü)
      link: /tr/features/overview
    - theme: alt
      text: Sistem Mimarisi ve Protokol Matrisi
      link: /tr/reference/architecture

features:
  - icon: { src: '/icons/engine.svg', width: 22, height: 22 }
    title: Saf Rust Yüksek Performanslı Mekansal Çekirdek
    details: Tokio, Axum, tiny-skia, cosmic-text, geo, i_overlay ve proj4rs üzerine sıfırdan inşa edilmiştir. JVM bellek yükü veya çöp toplama (GC) duraklamaları olmadan milisaniyeler içinde soğuk başlar; tek bir süreçte yüksek eşzamanlı harita oluşturma ve akış tabanlı detay dağıtımı sunar.
  - icon: { src: '/icons/topology.svg', width: 22, height: 22 }
    title: Masaüstü İş İstasyonu ve Küme Sunucusu Çift Kipi
    details: Tek bir çekirdek motor, hem Tauri v2 yerel masaüstü iş istasyonuna (sıfır kopyalamalı yerel kayıt, sürükle-bırak içe aktarma, yerleşik yan süreç sunucusu) hem de başsız tek ikili sunucuya veya yatay ölçeklenen Kubernetes kümelerine güç verir; yerelde hazırlanan haritalar tek tıkla uzak üretim kümesine artımlı olarak senkronize edilir.
  - icon: { src: '/icons/offline.svg', width: 22, height: 22 }
    title: "%100 Çevrimdışı ve İç Ağ Ortamlarına Hazır"
    details: Studio arayüzü, MapLibre GL JS, Monaco Düzenleyici, açık kaynaklı değişken yazı tipleri, yerleşik EPSG koordinat referans sistemi kayıt defteri (CGCS2000 dahil), temel sembol kütüphanesi ve referans altlık haritası tek ikili dosyaya gömülür ve CI aşamasında sıfır dış bağlantı denetiminden geçer.
  - icon: { src: '/icons/protocols.svg', width: 22, height: 22 }
    title: Eksiksiz Klasik OGC ve Modern OGC API Protokol Yığını
    details: WMS 1.1.1/1.3.0, WFS 1.1/2.0 (WFS-T işlemsel düzenleme dahil), WMTS 1.0/XYZ/TMS/TileJSON ve WCS 2.0.1 standartlarının yanı sıra yeni nesil OGC API Features, Tiles, Maps, Styles, Coverages ve Processes belirtimlerini kapsar.
  - icon: { src: '/icons/style.svg', width: 22, height: 22 }
    title: Çift Yönlü SLD ve MapLibre Stil Stüdyosu
    details: Birleşik StyleIR çekirdeği üzerinde SLD 1.0 / SE 1.1 ile MapLibre v8 JSON arasında çift yönlü dönüştürme ve kural bazlı tanılama raporları sunar; görsel sınıflandırma sihirbazı, gerçek zamanlı yetkili sunucu önizlemesi, kaydırmalı karşılaştırma ve tek tıkla sürüm geri alma özelliklerini içerir.
  - icon: { src: '/icons/security.svg', width: 22, height: 22 }
    title: Çekirdek Düzeyinde Mekansal Erişim Kontrolü ve Sıfır Güven
    details: Yerleşik RBAC, JWT / API Key / OIDC kimlik doğrulaması ve akış tabanlı mekansal erişim kontrolü matrisi sunar; rol bazlı satır düzeyinde CQL2 filtreleri, öznitelik sütunu izin listeleri ve çokgen mekansal çit kırpmayı tüm OGC protokollerinde uçtan uca denetim günlüğüyle uygular.
---

<div class="gs-hero-showcase">
  <img src="/images/tr/01-dashboard-dark.webp" alt="GeoServer-RS Studio Obsidyen Koyu tema ana kontrol paneli ekran görüntüsü" />
</div>

<div class="gs-hero-showcase">
  <div class="gs-metric-strip">
    <div class="gs-metric-item">
      <div class="gs-metric-value">16+ Crate</div>
      <div class="gs-metric-label">Saf Rust modüler mekansal motor</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">0 JVM / 0 CDN</div>
      <div class="gs-metric-label">Tek ikili dosya · %100 çevrimdışı kurulum</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">22 İşlev Modülü</div>
      <div class="gs-metric-label">Açık ve koyu temalı modern Studio arayüzü</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">Apache-2.0 / MIT</div>
      <div class="gs-metric-label">Ticari kullanıma uygun temiz oda çift lisansı</div>
    </div>
  </div>
</div>

<div class="gs-hero-showcase">
  <div class="gs-shot-grid">
    <div class="gs-shot-card">
      <img src="/images/tr/04-map-studio-dark.webp" alt="Etkileşimli Harita Stüdyosu gerçek çalışma ekran görüntüsü" />
      <div class="gs-shot-caption">Harita Stüdyosu: çoklu katman sıralama, ölçek HUD göstergesi, detay sorgulama ve kaydırmalı karşılaştırma</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/tr/06-style-studio-dark.webp" alt="Stil Stüdyosu gerçek çalışma ekran görüntüsü" />
      <div class="gs-shot-caption">Stil Stüdyosu: çevrimdışı Monaco Düzenleyici, çift yönlü SLD / MapLibre dönüştürme ve canlı önizleme</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/tr/02-dashboard-light.webp" alt="WCAG AA açık tema ana kontrol paneli ekran görüntüsü" />
      <div class="gs-shot-caption">WCAG AA Açık tema: açık/koyu temalar arasında kesintisiz geçiş ve gömülü açık kaynaklı değişken yazı tipleri</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/tr/19-acl-studio.webp" alt="Mekansal Erişim Kontrolü (ACL) yetki matrisi ekran görüntüsü" />
      <div class="gs-shot-caption">Mekansal Erişim Kontrolü (ACL): satır düzeyinde CQL2 filtresi, sütun izin listesi ve kural simülatörü</div>
    </div>
  </div>
</div>
