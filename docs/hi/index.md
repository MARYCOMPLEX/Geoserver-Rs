---
layout: home

hero:
  name: "GeoServer-RS"
  text: "शुद्ध Rust ओपन-सोर्स भू-स्थानिक सर्वर · द्वि-स्वरूप GIS वर्कस्टेशन"
  tagline: "शून्य JVM · शून्य बाहरी डायनामिक लाइब्रेरी · 100% ऑफ़लाइन तैयार · OGC WMS / WFS / WMTS / WCS और आधुनिक OGC API के अनुरूप · अंतर्निहित लाइट एवं डार्क थीम आधुनिक Studio"
  image:
    src: /logo.svg
    alt: GeoServer-RS Logo
  actions:
    - theme: brand
      text: 5 मिनट में त्वरित प्रारंभ
      link: /hi/guide/quick-start
    - theme: alt
      text: संपूर्ण सुविधा गैलरी (25 स्क्रीनशॉट)
      link: /hi/features/overview
    - theme: alt
      text: सिस्टम आर्किटेक्चर और प्रोटोकॉल मैट्रिक्स
      link: /hi/reference/architecture

features:
  - icon:
      src: /icons/engine.svg
      width: 22
      height: 22
    title: शुद्ध Rust उच्च-प्रदर्शन भू-स्थानिक कोर
    details: Tokio + Axum, tiny-skia, cosmic-text, geo, i_overlay और proj4rs पर आधारित पूर्ण-स्टैक पुनर्निर्माण। मिलीसेकंड-स्तरीय कोल्ड स्टार्ट, शून्य JVM मेमोरी ओवरहेड और शून्य GC पॉज़ के साथ एकल प्रक्रिया में उच्च-समवर्ती मानचित्र रेंडरिंग तथा फ़ीचर स्ट्रीमिंग वितरण का समर्थन।
  - icon:
      src: /icons/topology.svg
      width: 22
      height: 22
    title: डेस्कटॉप वर्कस्टेशन + क्लस्टर सर्वर द्वि-स्वरूप
    details: एक ही इंजन Tauri v2 नेटिव डेस्कटॉप वर्कस्टेशन (स्थानीय ज़ीरो-कॉपी प्रकाशन, ड्रैग-एंड-ड्रॉप आयात, अंतर्निहित Sidecar इंजन) और हेडलेस एकल-बाइनरी सर्वर / Kubernetes क्षैतिज स्केलेबल क्लस्टर दोनों को संचालित करता है, जिसमें स्थानीय मानचित्रण के बाद रिमोट प्रोडक्शन क्लस्टर में एक-क्लिक इंक्रीमेंटल सिंक शामिल है।
  - icon:
      src: /icons/offline.svg
      width: 22
      height: 22
    title: 100% ऑफ़लाइन इंट्रानेट के लिए तैयार
    details: फ्रंटएंड Studio, MapLibre GL, Monaco एडिटर, ऑफ़लाइन ओपन-सोर्स वेरिएबल फ़ॉन्ट्स, EPSG समन्वय संदर्भ प्रणाली लाइब्रेरी (CGCS2000 सहित), आधारभूत प्रतीक लाइब्रेरी और संदर्भ बेस मैप्स सभी एक ही बाइनरी में अंतर्निहित हैं। CI द्वारा शून्य-बाहरी-लिंक ऑडिट प्रमाणित, सरकारी, उद्यम तथा एयर-गैप्ड वातावरण के लिए तुरंत उपयोग योग्य।
  - icon:
      src: /icons/protocols.svg
      width: 22
      height: 22
    title: संपूर्ण OGC क्लासिक एवं आधुनिक प्रोटोकॉल स्टैक
    details: WMS 1.1.1/1.3.0, WFS 1.1/2.0 (WFS-T ट्रांज़ैक्शनल संपादन सहित), WMTS 1.0/XYZ/TMS/TileJSON, WCS 2.0.1 तथा OGC API Features / Tiles / Maps / Styles / Coverages / Processes का पूर्ण कवरेज।
  - icon:
      src: /icons/style.svg
      width: 22
      height: 22
    title: SLD और MapLibre द्विदिश स्टाइल स्टूडियो
    details: एकीकृत StyleIR कोर पर आधारित, जो SLD 1.0 / SE 1.1 और MapLibre v8 JSON के बीच द्विदिश रूपांतरण तथा मद-वार डायग्नोस्टिक रिपोर्ट प्रदान करता है। इसमें वर्गीकृत रंग-विधान विज़ार्ड, रीयल-टाइम आधिकारिक सर्वर पूर्वावलोकन, स्वाइप तुलना और स्टाइल संस्करण एक-क्लिक रोलबैक अंतर्निहित हैं।
  - icon:
      src: /icons/security.svg
      width: 22
      height: 22
    title: कर्नेल-स्तरीय स्थानिक बाड़ ACL और ज़ीरो-ट्रस्ट सुरक्षा
    details: नेटिव RBAC, JWT / API Key / OIDC प्रमाणीकरण और स्ट्रीमिंग स्थानिक अनुमति मैट्रिक्स अंतर्निहित हैं। भूमिका-आधारित पंक्ति-स्तरीय CQL2 फ़िल्टरिंग, गुणधर्म फ़ील्ड श्वेतसूची और बहुभुज स्थानिक बाड़ क्लिपिंग सभी OGC प्रोटोकॉल पर समान रूप से लागू होती हैं तथा संपूर्ण ऑडिट ट्रेस प्रदान करती हैं।
---

<div class="gs-hero-showcase">
  <img src="/images/hi/01-dashboard-dark.webp" alt="GeoServer-RS Studio डार्क मोड मुख्य कार्यक्षेत्र डैशबोर्ड वास्तविक स्क्रीनशॉट" />
</div>

<div class="gs-hero-showcase">
  <div class="gs-metric-strip">
    <div class="gs-metric-item">
      <div class="gs-metric-value">16+ Crates</div>
      <div class="gs-metric-label">शुद्ध Rust मॉड्यूलर भू-स्थानिक इंजन</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">0 JVM / 0 CDN</div>
      <div class="gs-metric-label">एकल-फ़ाइल परिनियोजन · 100% ऑफ़लाइन इंट्रानेट</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">22 कार्य मॉड्यूल</div>
      <div class="gs-metric-label">लाइट एवं डार्क थीम आधुनिक Studio UI</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">Apache-2.0 / MIT</div>
      <div class="gs-metric-label">व्यावसायिक रूप से अनुकूल क्लीन-रूम दोहरा ओपन-सोर्स लाइसेंस</div>
    </div>
  </div>
</div>

<div class="gs-hero-showcase">
  <div class="gs-shot-grid">
    <div class="gs-shot-card">
      <img src="/images/hi/04-map-studio-dark.webp" alt="इंटरैक्टिव मैप स्टूडियो वास्तविक स्क्रीनशॉट" />
      <div class="gs-shot-caption">इंटरैक्टिव मैप स्टूडियो: बहु-परत संयोजन, स्केल HUD, रीयल-टाइम फ़ीचर पहचान और स्वाइप तुलना</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/hi/06-style-studio-dark.webp" alt="स्टाइल स्टूडियो वास्तविक स्क्रीनशॉट" />
      <div class="gs-shot-caption">स्टाइल स्टूडियो: Monaco एडिटर, SLD और MapLibre द्विदिश रूपांतरण तथा रीयल-टाइम पूर्वावलोकन</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/hi/02-dashboard-light.webp" alt="लाइट डे-मोड वास्तविक स्क्रीनशॉट" />
      <div class="gs-shot-caption">WCAG AA लाइट थीम: लाइट एवं डार्क मोड के बीच सहज स्विचिंग और ऑफ़लाइन ओपन-सोर्स वेरिएबल फ़ॉन्ट्स</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/hi/19-acl-studio.webp" alt="स्थानिक अभिगम नियंत्रण (ACL) मैट्रिक्स वास्तविक स्क्रीनशॉट" />
      <div class="gs-shot-caption">स्थानिक अभिगम नियंत्रण (Spatial ACL): पंक्ति-स्तरीय CQL2 फ़िल्टरिंग, फ़ील्ड श्वेतसूची और नियम सिम्युलेटर</div>
    </div>
  </div>
</div>
