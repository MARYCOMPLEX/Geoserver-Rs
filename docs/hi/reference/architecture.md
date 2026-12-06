# शुद्ध Rust आर्किटेक्चर एवं Crate स्तरीकरण अवलोकन

GeoServer-RS उच्च संसंजन और न्यूनतम युग्मन वाले **Cargo Workspace बहु-Crate स्तरीकृत आर्किटेक्चर** का उपयोग करता है। संपूर्ण स्टैक 16 मुख्य लाइब्रेरी Crates और 2 निष्पादन योग्य अनुप्रयोगों से निर्मित है। डिफ़ॉल्ट बिल्ड **किसी भी JVM या बाहरी C/C++ GIS डायनामिक लाइब्रेरी पर निर्भर नहीं करता**, और आवश्यकतानुसार Feature Flag के माध्यम से `gdal-ext` जैसे वैकल्पिक विस्तार सक्षम किए जा सकते हैं।

---

## समग्र सिस्टम आर्किटेक्चर

```text
+----------------------------------------------------------------------------+
|                 क्लाइंट अभिगम स्तर (OGC Clients & Studio UI)                 |
|  QGIS · OpenLayers · MapLibre · Leaflet · Cesium · GeoServer-RS Studio UI  |
+---------------+------------------------------------------+-----------------+
                | /geoserver/{wms,wfs,wcs,wmts,ogc/*}      | /api/v1/* (OpenAPI 3.1)
                v                                          v
+----------------------------------------------------------------------------+
|             apps/gs-server (Axum + Tokio + rustls + rust-embed)            |
|        VirtualServiceMiddleware · Auth Chain · QoS · Metrics · SSE         |
+---------------------------+--------------------------+---------------------+
|       crates/gs-ows       |     crates/gs-ogcapi     | crates/gs-admin-api |
|  WMS · WFS/T · WMTS · WCS | Features/Tiles/Maps/Proc | CRUD · Sync · Upload|
+---------------------------+--------------------------+---------------------+
|  crates/gs-security (RBAC / Spatial ACL / SSRF)  ·  crates/gs-tilecache    |
|  crates/gs-render (tiny-skia / cosmic-text / MVT)·  crates/gs-style (IR)   |
|  crates/gs-catalog (ArcSwap<Snapshot> / SQLite WAL / PostgreSQL)           |
+----------------------------------------------------------------------------+
|  crates/gs-store-api --> crates/gs-stores (PostGIS/GPKG/SHP/COG/PMTiles)   |
|                      +-- crates/gs-store-gdal (वैकल्पिक --features gdal-ext)|
+----------------------------------------------------------------------------+
|  crates/gs-geo (geo/i_overlay/rstar) · crates/gs-crs (proj4rs/EPSG)        |
|  crates/gs-cql2 (Filter AST/SQL)     · crates/gs-migrator (data_dir आयात)   |
|  crates/gs-kernel (RequestContext / GsError / AES-256-GCM / MemoryBudget)  |
+----------------------------------------------------------------------------+
```

---

## मुख्य Crate उत्तरदायित्व तालिका

| Crate / App | स्तर | प्रमुख उत्तरदायित्व |
| :--- | :--- | :--- |
| `crates/gs-kernel` | आधारभूत अवसंरचना स्तर | `RequestContext`, `RuntimeMode`, `VirtualServiceScope`, रद्दीकरण टोकन `DropGuard`, एकीकृत `GsError` (HTTP/OGC/RFC 7807), UUID v7, AES-256-GCM कुंजी आवरण, `MemoryBudget`, `BackgroundTaskRegistry` |
| `crates/gs-geo` | स्थानिक आधार स्तर | एकीकृत ज्यामिति मॉडल, WKB/EWKB/WKT/GeoJSON/GML एन्कोडिंग/डिकोडिंग, `i_overlay` बहुभुज क्लिपिंग और बूलियन संक्रियाएँ, ज्यामिति सरलीकरण, बफ़रिंग, R-Tree स्थानिक अनुक्रमणिका |
| `crates/gs-crs` | समन्वय संदर्भ स्तर | अंतर्निहित ऑफ़लाइन EPSG रजिस्ट्री (संपूर्ण CGCS2000 `4490-4554` शृंखला सहित), WKT1/WKT2 पार्सिंग, `proj4rs` निर्देशांक रूपांतरण, OGC अक्ष-क्रम अनुपालन, बाउंडिंग बॉक्स रीप्रोजेक्शन |
| `crates/gs-cql2` | फ़िल्टर अभिव्यक्ति स्तर | एकीकृत Filter AST, जो CQL / ECQL / CQL2-Text / CQL2-JSON / OGC Filter XML पार्सिंग, इन-मेमोरी मूल्यांकन और पैरामीटरीकृत SQL पुश-डाउन संकलन का समर्थन करता है |
| `crates/gs-catalog` | कैटलॉग एवं स्थायित्व स्तर | `Workspace`/`Store`/`Resource`/`Layer`/`LayerGroup`/`Style` डोमेन मॉडल, `ArcSwap<CatalogSnapshot>` लॉक-मुक्त स्नैपशॉट, SQLite WAL / PostgreSQL रिपॉजिटरी, YAML स्नैपशॉट |
| `crates/gs-security` | सुरक्षा एवं स्थानिक बाड़ स्तर | JWT/API Key/Basic/OIDC/Desktop सत्र प्रमाणीकरण शृंखला, RBAC, स्ट्रीमिंग स्थानिक अभिगम नियंत्रण (पंक्ति-स्तरीय CQL2 + स्तंभ श्वेतसूची + बहुभुज क्लिपिंग), SSRF और Host/Origin सुरक्षा |
| `crates/gs-store-api` | भंडारण अमूर्तन स्तर | `VectorStore`, `VectorTransactionalStore`, `CoverageReader`, `TileSource`, `VectorQuery`, `FeatureBatch` आदि प्रमुख Traits |
| `crates/gs-stores` | शुद्ध Rust भंडारण कार्यान्वयन | PostGIS, GeoPackage, Shapefile, GeoJSON, FlatGeobuf, GeoParquet, COG/GeoTIFF, PMTiles, MBTiles, ImageMosaic, Cascading OWS |
| `crates/gs-store-gdal` | वैकल्पिक विस्तार स्तर | `--features gdal-ext` के माध्यम से वैकल्पिक GDAL/OGR ड्राइवर एकीकरण, दुर्लभ ऐतिहासिक सुदूर संवेदन/वेक्टर प्रारूपों के समर्थन हेतु |
| `crates/gs-style` | स्टाइल संकलन स्तर | एकीकृत `StyleIR`, SLD 1.0/SE 1.1 और MapLibre v8 JSON द्विदिश कंपाइलर, संरचित रूपांतरण डायग्नोस्टिक रिपोर्ट, OGC स्केल और Zoom रूपांतरण |
| `crates/gs-render` | रेंडरिंग मानचित्र इंजन | `VectorRenderPipeline` (`tiny-skia` + `cosmic-text` + `rstar` टकराव निवारण), `DirectRasterPipeline`, रेखा-अनुसारी लेबलिंग, MVT/PNG/JPEG/WebP/SVG/PDF एन्कोडर और लेजेंड रेंडरिंग |
| `crates/gs-tilecache` | अंतर्निहित टाइल कैश | GridSet ग्रिड गणना, 3x3 मेटाटाइल Singleflight, `moka` L1 मेमोरी + डिस्क/MBTiles/S3 L2 कैश, WFS-T लेखन के उपरांत अमान्यता और सीडिंग इंजन |
| `crates/gs-ows` | क्लासिक OGC प्रोटोकॉल | एकीकृत OWS डिस्पैचर, वर्चुअल सेवा स्कोप रूटिंग, WMS 1.1.1/1.3.0, WFS 1.1/2.0(+T), WMTS 1.0/XYZ/TMS, WCS 2.0.1 |
| `crates/gs-ogcapi` | आधुनिक OGC API | OGC API Features / Tiles / Maps / Styles / Coverages / Processes + OpenAPI 3.1 + ऑफ़लाइन HTML दृश्य |
| `crates/gs-admin-api` | प्रबंधन कंट्रोल प्लेन | `/api/v1/*` दृढ़-प्रकार REST API, स्थानीय ज़ीरो-कॉपी पंजीकरण, खंडित रिज़्यूमेबल अपलोड, क्लस्टर इंक्रीमेंटल सिंक प्रोटोकॉल, SSE रीयल-टाइम इवेंट स्ट्रीम |
| `crates/gs-migrator` | माइग्रेशन इंजन | लीगेसी Java GeoServer `data_dir` की XML/SLD/JCEKS/सुरक्षा नियमों की क्लीन-रूम पार्सिंग और माइग्रेशन रिपोर्ट निर्माण |
| `apps/gs-server` | सर्वर अनुप्रयोग | एकल-बाइनरी CLI और HTTP/HTTPS सर्वर (ऑफ़लाइन `ui/dist` अंतर्निहित) |
| `apps/gs-desktop` | डेस्कटॉप वर्कस्टेशन | Tauri v2 नेटिव डेस्कटॉप शेल, जो स्वतंत्र चाइल्ड प्रक्रिया मोड में `gs-server` का पर्यवेक्षण करता है तथा सिस्टम ट्रे, ज़ीरो-कॉपी ड्रैग-एंड-ड्रॉप, सिस्टम Keyring और QGIS निर्यात प्रदान करता है |

---

## गहन अध्ययन

मेमोरी बजट नियंत्रण, Singleflight लॉकिंग, डेटाबेस स्कीमा डिज़ाइन और समवर्ती मॉडल जैसे निम्न-स्तरीय विवरणों के लिए संपूर्ण अंग्रेज़ी आर्किटेक्चर श्वेतपत्र देखें: [सिस्टम आर्किटेक्चर श्वेतपत्र (ARCHITECTURE.md)](/ARCHITECTURE)।
