---
layout: home

hero:
  name: "GeoServer-RS"
  text: "خادم البيانات الجغرافية المكانية بلغة Rust الخالصة ومحطة عمل GIS ثنائية النمط"
  tagline: "دون JVM، ودون مكتبات ديناميكية خارجية، وجاهزية كاملة بنسبة 100% للعمل دون اتصال. دعم شامل لبروتوكولات OGC WMS و WFS و WMTS و WCS وواجهات OGC API الحديثة، مع استوديو متكامل بمظهرين داكن وفاتح."
  image:
    src: /logo.svg
    alt: شعار GeoServer-RS
  actions:
    - theme: brand
      text: البدء السريع خلال 5 دقائق
      link: /ar/guide/quick-start
    - theme: alt
      text: جولة الميزات الكاملة (25 لقطة شاشة)
      link: /ar/features/overview
    - theme: alt
      text: البنية المعمارية ومصفوفة البروتوكولات
      link: /ar/reference/architecture

features:
  - icon: { src: '/icons/engine.svg', width: 22, height: 22 }
    title: نواة مكانية عالية الأداء بلغة Rust الخالصة
    details: أُعيد بناؤها بالكامل استناداً إلى Tokio و Axum و tiny-skia و cosmic-text و geo و i_overlay و proj4rs. إقلاع فوري بأجزاء من الثانية دون تضخم ذاكرة JVM أو توقفات جامع القمامة، مما يتيح تصيير الخرائط وتدفق المعالم المكانية بتزامن عالٍ ضمن عملية واحدة.
  - icon: { src: '/icons/topology.svg', width: 22, height: 22 }
    title: محطة عمل سطح مكتب وخادم عناقيد في محرك واحد
    details: يشغّل محرك واحد كلاً من محطة عمل سطح المكتب الأصلية المبنية على Tauri v2 (تسجيل محلي دون نسخ، استيراد بالسحب والإفلات، وإدارة محرك جانبي مدمج) والخادم المستقل بملف ثنائي واحد أو عناقيد Kubernetes القابلة للتوسع الأفقي، مع مزامنة تزايدية بضغطة واحدة من التصميم المحلي إلى بيئة الإنتاج.
  - icon: { src: '/icons/offline.svg', width: 22, height: 22 }
    title: جاهزية تامة للشبكات المعزولة والعمل دون اتصال
    details: تضم الحزمة الثنائية الواحدة واجهة Studio، ومكتبة MapLibre GL JS، ومحرر Monaco، وخطوطاً متغيرة مفتوحة المصدر، وسجل أنظمة الإحداثيات EPSG (بما فيها CGCS2000)، ومكتبة الرموز الأساسية، وخريطة الأساس المرجعية، مع تدقيق آلي في CI يضمن انعدام الروابط الخارجية.
  - icon: { src: '/icons/protocols.svg', width: 22, height: 22 }
    title: حزمة بروتوكولات OGC الكلاسيكية والحديثة
    details: تغطية شاملة لبروتوكولات WMS 1.1.1/1.3.0 و WFS 1.1/2.0 (شاملة تحرير المعاملات WFS-T) و WMTS 1.0/XYZ/TMS/TileJSON و WCS 2.0.1، إلى جانب واجهات OGC API لكل من Features و Tiles و Maps و Styles و Coverages و Processes.
  - icon: { src: '/icons/style.svg', width: 22, height: 22 }
    title: استوديو الأنماط ثنائي الاتجاه بين SLD و MapLibre
    details: يرتكز على تمثيل وسطي موحد StyleIR يتيح التحويل ثنائي الاتجاه بين SLD 1.0 / SE 1.1 و MapLibre v8 JSON مع تقارير تشخيصية مفصلة لكل قاعدة، ومعالج تصنيف لوني مرئي، ومعاينة مرجعية فورية من الخادم، ومقارنة بالسحب، واستعادة الإصدارات السابقة.
  - icon: { src: '/icons/security.svg', width: 22, height: 22 }
    title: التحكم في الوصول المكاني على مستوى النواة وأمن انعدام الثقة
    details: يتضمن تحكماً أصيلاً بالوصول المبني على الأدوار RBAC ومصادقة JWT و API Key و OIDC ومصفوفة أذونات مكانية متدفقة تدعم تصفية الصفوف عبر CQL2 والقائمة البيضاء لحقول السمات والاقتطاع بالسياج المكاني المضلع عبر جميع نقاط OGC مع سجل تدقيق شامل.
---

<div class="gs-hero-showcase">
  <img src="/images/ar/01-dashboard-dark.webp" alt="لقطة شاشة حية للوحة التحكم الرئيسية في GeoServer-RS Studio بالمظهر الداكن" />
</div>

<div class="gs-hero-showcase">
  <div class="gs-metric-strip">
    <div class="gs-metric-item">
      <div class="gs-metric-value">16+ Crates</div>
      <div class="gs-metric-label">محرك مكاني معياري بلغة Rust الخالصة</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">0 JVM / 0 CDN</div>
      <div class="gs-metric-label">نشر بملف واحد وجاهزية 100% دون اتصال</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">22 وحدة وظيفية</div>
      <div class="gs-metric-label">واجهة Studio حديثة بمظهرين داكن وفاتح</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">Apache-2.0 / MIT</div>
      <div class="gs-metric-label">ترخيص مزدوج مفتوح المصدر وملائم للأعمال</div>
    </div>
  </div>
</div>

<div class="gs-hero-showcase">
  <div class="gs-shot-grid">
    <div class="gs-shot-card">
      <img src="/images/ar/04-map-studio-dark.webp" alt="لقطة شاشة حية لاستوديو الخرائط التفاعلي" />
      <div class="gs-shot-caption">استوديو الخرائط التفاعلي: تراكب متعدد الطبقات، شريط مقياس الرسم، فحص المعالم، والمقارنة بالسحب</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/ar/06-style-studio-dark.webp" alt="لقطة شاشة حية لاستوديو الأنماط وتصميم الخرائط" />
      <div class="gs-shot-caption">استوديو الأنماط: محرر Monaco غير المتصل، والتحويل ثنائي الاتجاه بين SLD و MapLibre، والمعاينة الفورية</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/ar/02-dashboard-light.webp" alt="لقطة شاشة حية للوحة التحكم بالمظهر الفاتح النهاري" />
      <div class="gs-shot-caption">مظهر WCAG AA الفاتح: تبديل فوري دون وميض بين الداكن والفاتح بخطوط متغيرة مفتوحة المصدر</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/ar/19-acl-studio.webp" alt="لقطة شاشة حية لمصفوفة التحكم في الوصول المكاني ومحاكاة القواعد" />
      <div class="gs-shot-caption">التحكم في الوصول المكاني (Spatial ACL): تصفية CQL2 للصفوف، والقائمة البيضاء للحقول، ومحاكاة القواعد</div>
    </div>
  </div>
</div>
