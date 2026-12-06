# OGC मानक प्रोटोकॉल एवं ऑनलाइन डीबग कंसोल

GeoServer-RS क्लासिक **OGC Web Services (OWS)** और REST/JSON आधारित नवीन पीढ़ी के **OGC API** प्रोटोकॉल परिवार दोनों को एक साथ कार्यान्वित करता है। इसके साथ ही एक दृश्य **OGC प्रोटोकॉल डीबग कंसोल (OGC Demo Builder)** अंतर्निहित है, जिससे Postman खोले या हाथ से URL जोड़े बिना ही प्रत्येक इंटरफ़ेस के मानचित्र आउटपुट और डेटा प्रतिक्रिया को मौके पर सत्यापित किया जा सकता है।

---

## ऑनलाइन प्रोटोकॉल डीबग कंसोल (`/demo`)

![OGC प्रोटोकॉल ऑनलाइन डीबग कंसोल वास्तविक स्क्रीनशॉट](/images/hi/18-ogc-demo.webp)

### डीबग कंसोल की प्रमुख क्षमताएँ

- **सभी प्रोटोकॉल के लिए एक-क्लिक अनुरोध टेम्पलेट निर्माण**: WMS `GetCapabilities` / `GetMap` / `GetFeatureInfo` / `GetLegendGraphic`, WFS `GetFeature` (GeoJSON / GML / CSV / FlatGeobuf / SHAPE-ZIP), WMTS `GetTile`, WCS `GetCoverage` तथा OGC API `Features` / `Tiles` / `Maps` / `Styles` / `Coverages` / `Processes` के लिए सामान्य अनुरोध निर्माता अंतर्निहित हैं।
- **गतिशील परत एवं पैरामीटर समन्वय**: किसी भी प्रकाशित परत को चुनते ही उसका वास्तविक निर्देशांक क्षेत्र (`BBOX`), समन्वय संदर्भ प्रणाली (`CRS`) और उपलब्ध स्टाइल स्वचालित रूप से भर जाते हैं, तथा **WMS 1.3.0 `EPSG:4326` अक्षांश-प्रथम अक्ष क्रम (Axis Order)** जैसे विनिर्देश विवरण स्वतः प्रबंधित होते हैं।
- **रीयल-टाइम द्वि-मोड प्रतिक्रिया रेंडरिंग**:
  - छवि प्रतिक्रियाएँ (PNG / JPEG / WebP / SVG) सीधे इनलाइन दृश्य रूप में प्रदर्शित होती हैं और मिलीसेकंड-स्तरीय रेंडरिंग समय व आकार के आँकड़े दर्शाए जाते हैं;
  - टेक्स्ट/संरचित प्रतिक्रियाएँ (XML / GeoJSON / JSON) अंतर्निहित Monaco एडिटर में सिंटैक्स हाइलाइटिंग के साथ दिखाई जाती हैं, साथ ही `curl` कमांड या संपूर्ण अनुरोध URL की एक-क्लिक कॉपी सुविधा उपलब्ध है।

---

## संपूर्ण OGC प्रोटोकॉल कवरेज अवलोकन

| प्रोटोकॉल परिवार | संस्करण / विनिर्देश | प्रमुख एंडपॉइंट | मुख्य क्षमताएँ |
| :--- | :--- | :--- | :--- |
| **WMS** | `1.1.1` / `1.3.0` | `/geoserver/[ws/]wms` | `GetCapabilities` / `GetMap` / `GetFeatureInfo` / `GetLegendGraphic` / `DescribeLayer`; `CQL_FILTER`, `TIME`, `ELEVATION`, `ENV` तथा बहु-आउटपुट प्रारूप (PNG/PNG8/JPEG/WebP/SVG/PDF) का समर्थन |
| **WFS एवं WFS-T** | `1.1.0` / `2.0.0` | `/geoserver/[ws/]wfs` | एंड-टू-एंड स्ट्रीमिंग फ़ीचर क्वेरी (बिना संपूर्ण मेमोरी बफ़रिंग के), पेजिनेशन, Stored Queries, WFS-T एटॉमिक ट्रांज़ैक्शनल संपादन (PostGIS / GeoPackage) और स्वचालित कैश अमान्यता |
| **WMTS / XYZ / TMS** | WMTS `1.0.0` / TMS `1.0.0` / TileJSON `3.0` | `/geoserver/gwc/service/wmts`, `/geoserver/tiles/{layer}/{z}/{x}/{y}.{ext}` | KVP एवं RESTful, 3x3 मेटाटाइल, MVT वेक्टर टाइल्स, ETag / `304 Not Modified` |
| **WCS** | `2.0.1` | `/geoserver/[ws/]wcs` | `GetCapabilities` / `DescribeCoverage` / `GetCoverage`; स्थानिक/कालिक क्लिपिंग, रीप्रोजेक्शन, रीसैंपलिंग और बैंड उपसमुच्चय (`RANGESUBSET`) का समर्थन |
| **OGC API** | Features / Tiles / Maps / Styles / Coverages / Processes | `/geoserver/ogc/{api}/v1` | नेटिव JSON / GeoJSON / OpenAPI 3.1 तथा ऑफ़लाइन HTML ब्राउज़िंग दृश्य, CQL2 फ़िल्टरिंग के समर्थन सहित |

> पैरामीटर-दर-पैरामीटर संपूर्ण समर्थन सूची और वर्चुअल सेवा रूटिंग नियमों के लिए [OGC प्रोटोकॉल समर्थन मैट्रिक्स (EN)](/PROTOCOL_MATRIX) देखें।
