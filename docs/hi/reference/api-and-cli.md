# CLI कमांड एवं `/api/v1` इंटरफ़ेस त्वरित संदर्भ

`gs-server` एकल बाइनरी में एक संपूर्ण कमांड-लाइन टूल अंतर्निहित है, जो सेवा संचालन, ऑपरेटिंग सिस्टम सेवा पंजीकरण, कॉन्फ़िगरेशन स्नैपशॉट, लीगेसी माइग्रेशन, डेटाबेस रखरखाव, व्यवस्थापक खाता रीसेट, टाइल सीडिंग और ऑफ़लाइन EPSG समन्वय संदर्भ प्रणाली क्वेरी को समाहित करता है।

---

## 1. CLI उप-कमांड त्वरित संदर्भ

| कमांड | विवरण | सामान्य उदाहरण |
| :--- | :--- | :--- |
| `serve` | HTTP/HTTPS भू-स्थानिक सर्वर और अंतर्निहित Web Studio प्रारंभ करता है | `gs-server serve --data-dir ./data --bind 0.0.0.0:8080` |
| `service` | Windows Service या Linux systemd सेवा इंस्टॉल / प्रारंभ-बंद / अनइंस्टॉल करता है | `gs-server service install --name geoserver-rs --data-dir /var/lib/geoserver` |
| `config` | `geoserver.toml` का सत्यापन करता है या YAML/JSON कैटलॉग स्नैपशॉट आयात/निर्यात करता है | `gs-server config validate --config /etc/geoserver/geoserver.toml` |
| `migrate-geoserver` | लीगेसी Java GeoServer `data_dir` से स्वचालित माइग्रेशन करता है | `gs-server migrate-geoserver --from /old/data_dir --data-dir ./new_data --dry-run` |
| `db` | डेटाबेस माइग्रेशन, अखंडता जाँच, ऑनलाइन हॉट बैकअप और SQLite से PostgreSQL माइग्रेशन | `gs-server db check --data-dir ./data` / `gs-server db backup --output backup.db` |
| `user` | स्थानीय व्यवस्थापक खाता रीसेट या निर्मित करता है (Argon2id हैशिंग) | `gs-server user reset-admin --data-dir ./data --username admin` |
| `cache` | कमांड-लाइन से टाइल पिरामिड सीडिंग (Seed) या समाशोधन (Truncate) प्रारंभ करता है | `gs-server cache seed --data-dir ./data --layer topp:states` |
| `crs` | अंतर्निहित ऑफ़लाइन EPSG समन्वय प्रणाली परिभाषा (WKT / PROJ / JSON) क्वेरी करता है | `gs-server crs info EPSG:4490` |
| `version` | संस्करण संख्या, बिल्ड मेटाडेटा, सक्षम Cargo फ़ीचर्स और मॉड्यूल सूची प्रदर्शित करता है | `gs-server version` |

### `serve` के प्रमुख पैरामीटर एवं पर्यावरण चर

| CLI पैरामीटर | पर्यावरण चर | डिफ़ॉल्ट मान / विवरण |
| :--- | :--- | :--- |
| `--config <PATH>` | `GEOSERVER_RS_CONFIG` | `geoserver.toml` कॉन्फ़िगरेशन फ़ाइल का पथ निर्दिष्ट करता है (वैश्विक पैरामीटर) |
| `--data-dir <PATH>` | `GEOSERVER_RS_DATA_DIR` | स्थानिक कैटलॉग तथा SQLite/लॉग/कैश रूट निर्देशिका निर्दिष्ट करता है |
| `--bind <ADDR>` | `GEOSERVER_RS_BIND` | लिसनिंग पता (जैसे `127.0.0.1:8080`, `0.0.0.0:8080`) |
| `--port <PORT>` | `GEOSERVER_RS_PORT` | लिसनिंग पोर्ट को ओवरराइड करता है |
| `--tls-cert` / `--tls-key` | `GEOSERVER_RS_TLS_CERT` / `KEY` | अंतर्निहित `rustls` HTTPS प्रमाणपत्र और निजी कुंजी पथ (हॉट-रीलोड समर्थित) |
| `--safe-mode` | -- | समस्या निवारण हेतु वैकल्पिक विस्तारों को अक्षम कर रीड-ओनली सेफ़ मोड में प्रारंभ |
| `--log-level` / `--log-format` | `GEOSERVER_RS_LOG_LEVEL` / `FORMAT` | लॉग फ़िल्टर स्तर और `text` / `json` आउटपुट प्रारूप नियंत्रित करता है |

---

## 2. प्रबंधन कंट्रोल प्लेन `/api/v1/*` अवलोकन

सभी प्रबंधन तल इंटरफ़ेस निम्नलिखित एकीकृत अनुबंध का पालन करते हैं:
- **अनिवार्य प्रमाणीकरण**: `Authorization: Bearer <JWT>`, `X-API-Key: <key>` या HTTP Basic का समर्थन (URL Query के माध्यम से टोकन भेजना सख़्त वर्जित है)।
- **दृढ़-प्रकार OpenAPI 3.1**: सेवा प्रारंभ होने के बाद विनिर्देश प्राप्त करने के लिए सीधे `/api/v1/openapi.json` या अंतर्निहित ऑफ़लाइन Scalar इंटरैक्टिव प्रलेखन के लिए `/api/v1/docs` पर जाएँ।
- **मानक त्रुटि निकाय एवं समवर्ती नियंत्रण**: त्रुटि प्रतिक्रियाएँ RFC 7807 `application/problem+json` का पालन करती हैं और `request_id` समाहित करती हैं; लेखन इंटरफ़ेस `ETag` / `If-Match` ऑप्टिमिस्टिक कंकरेंसी कंट्रोल तथा `Idempotency-Key` का समर्थन करते हैं।

### प्रमुख इंटरफ़ेस समूह

| समूह | प्रमुख पथ | कार्यात्मक विवरण |
| :--- | :--- | :--- |
| **प्रमाणीकरण सत्र** | `POST /api/v1/auth/login` · `GET /api/v1/auth/me` · `POST /api/v1/auth/refresh` | लॉगिन कर JWT जारी करना, वर्तमान उपयोगकर्ता पहचान व भूमिकाएँ देखना |
| **सिस्टम एवं निगरानी** | `GET /api/v1/system/status` · `/metrics` · `PUT /api/v1/system/log-level` · `POST /reload` | स्वास्थ्य स्थिति, मेट्रिक्स सारांश, गतिशील लॉग स्तर और कैटलॉग रीलोड |
| **स्थानिक कैटलॉग** | `/api/v1/workspaces` · `/stores` · `/layers` · `/layer-groups` | पूर्ण CRUD, कनेक्शन परीक्षण, नेटिव परत सूचीकरण, बैच प्रकाशन, बाउंडिंग बॉक्स गणना |
| **स्टाइल इंजन** | `/api/v1/styles` · `POST /validate` · `POST /convert` · `POST /preview` · `POST /{id}/rollback` | SLD/MapLibre सत्यापन, द्विदिश रूपांतरण रिपोर्ट, त्वरित पूर्वावलोकन एवं संस्करण रोलबैक |
| **डेटा आयात** | `POST /api/v1/import/local-register` · `POST /api/v1/import/uploads` | डेस्कटॉप ज़ीरो-कॉपी पंजीकरण और वेब खंडित रिज़्यूमेबल अपलोड |
| **टाइल कैश एवं कार्य** | `/api/v1/tile-cache/{stats,layers,gridsets,tasks}` · `/api/v1/tasks` | कैश सांख्यिकी, ग्रिडसेट, Seed/Truncate सबमिशन एवं कार्य रद्दीकरण |
| **क्लस्टर एवं स्नैपशॉट** | `POST /api/v1/sync/{diff,commit}` · `/api/v1/snapshots` · `/api/v1/migration` | रिमोट क्लस्टर अंतर तुलना व पुश, YAML स्नैपशॉट आयात/निर्यात, लीगेसी माइग्रेशन |
| **सुरक्षा एवं ACL** | `/api/v1/security/{users,roles,api-keys,providers,acl}` · `POST /acl/test` · `/api/v1/audit` | RBAC प्रबंधन, स्थानिक अभिगम नियंत्रण (ACL) नियम संपादन व सिमुलेशन परीक्षण, ऑडिट लॉग |
| **रीयल-टाइम इवेंट स्ट्रीम** | `GET /api/v1/events/catalog` | कैटलॉग संशोधन परिवर्तन और बैकग्राउंड कार्य प्रगति का SSE स्ट्रीम प्रसारण |
