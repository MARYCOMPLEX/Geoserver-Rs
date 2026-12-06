# उत्पादन परिवेश एवं ऑफ़लाइन इंट्रानेट परिनियोजन

GeoServer-RS मूल रूप से तीन प्रमुख परिनियोजन परिदृश्यों के लिए अभिकल्पित है: **सरकारी/उद्यम एयर-गैप्ड या ऑफ़लाइन इंट्रानेट, पारंपरिक Linux/Windows भौतिक सर्वर, तथा क्लाउड-नेटिव Kubernetes क्लस्टर**।

---

## 1. एकल-नोड Linux (`systemd`) ऑफ़लाइन परिनियोजन

1. संकलित एकल बाइनरी `gs-server` और उदाहरण कॉन्फ़िगरेशन `geoserver.example.toml` को लक्ष्य ऑफ़लाइन होस्ट पर कॉपी करें (JDK / GDAL / PROJ / OpenSSL इंस्टॉल करने की कोई आवश्यकता नहीं):

```bash
sudo install -m 0755 gs-server /usr/local/bin/gs-server
sudo mkdir -p /etc/geoserver /var/lib/geoserver /var/log/geoserver
sudo cp geoserver.example.toml /etc/geoserver/geoserver.toml
```

2. डेटा स्रोत पासवर्ड एन्क्रिप्ट करने के लिए 32-बाइट AES-256-GCM मास्टर कुंजी उत्पन्न करें (इसका सुरक्षित बैकअप रखें; इसे कभी भी कोड रिपॉजिटरी में कमिट न करें):

```bash
openssl rand -base64 32 | sudo tee /etc/geoserver/master.key >/dev/null
sudo chmod 0600 /etc/geoserver/master.key
```

3. कॉन्फ़िगरेशन का सत्यापन करें और सिस्टम सेवा इंस्टॉल करें:

```bash
gs-server config validate --config /etc/geoserver/geoserver.toml
sudo gs-server service install \
  --name geoserver-rs \
  --data-dir /var/lib/geoserver
sudo systemctl enable --now geoserver-rs
```

---

## 2. Docker एवं Kubernetes क्लस्टर परिनियोजन

रिपॉजिटरी की `deploy/` निर्देशिका में संपूर्ण कंटेनर और ऑर्केस्ट्रेशन संसाधन पहले से शामिल हैं:

- **Docker / Compose**: `deploy/docker/` में स्थित, जो मल्टी-स्टेज बिल्ड के माध्यम से अत्यंत सूक्ष्म इमेज तैयार करता है और ऑफ़लाइन इंट्रानेट में इमेज लोड कर तुरंत चलाने के लिए उपयुक्त है।
- **Helm Chart**: `deploy/helm/` में स्थित, जिसमें `/healthz` (Liveness), `/readyz` (Readiness), `/metrics` (Prometheus ServiceMonitor) तथा बहु-प्रतिलिपि क्षैतिज स्केलिंग (HPA) मूल रूप से कॉन्फ़िगर हैं।
- **रिवर्स प्रॉक्सी टेम्पलेट**: `deploy/proxy/` में Nginx / Caddy / systemd सुदृढ़ीकरण टेम्पलेट शामिल हैं, जो `X-Forwarded-Proto`, `X-Forwarded-Host` और SSE स्ट्रीम (बफ़रिंग अक्षम कर) को सही प्रकार से फ़ॉरवर्ड करते हैं।

### बहु-प्रतिलिपि स्टेटलेस क्लस्टर के लिए अनुशंसित आर्किटेक्चर

जब 2 या अधिक `gs-server` प्रतिलिपियाँ परिनियोजित की जाती हैं:
1. **कैटलॉग डेटाबेस**: स्थानीय SQLite के स्थान पर `PostgreSQL` का उपयोग करें (`gs-server db migrate-to-postgres` द्वारा एकल-नोड SQLite को एक क्लिक में सुचारु रूप से PostgreSQL में माइग्रेट किया जा सकता है)। कैटलॉग परिवर्तन PostgreSQL `LISTEN/NOTIFY` के माध्यम से मिलीसेकंड में संपूर्ण क्लस्टर को `ArcSwap<CatalogSnapshot>` रिफ़्रेश करने की सूचना देते हैं।
2. **L2 टाइल कैश**: दोहरी मानचित्र रेंडरिंग से बचने के लिए साझा S3 / MinIO ऑब्जेक्ट स्टोरेज (`object_store`) या साझा उच्च-प्रदर्शन स्टोरेज वॉल्यूम कॉन्फ़िगर करें।
3. **एकीकृत मास्टर कुंजी**: डेटाबेस में संग्रहीत डेटा स्रोत क्रेडेंशियल्स को डिक्रिप्ट करने के लिए क्लस्टर की सभी प्रतिलिपियाँ एक ही `GS_MASTER_KEY` साझा करती हैं।

---

## 3. पूर्णतः नेटवर्क-विच्छिन्न (Air-Gapped) स्रोत कोड ऑफ़लाइन बिल्ड

यदि लक्ष्य सुरक्षा क्षेत्र में किसी भी प्रकार के बाहरी इंटरनेट अभिगम की अनुमति नहीं है, तो इंटरनेट-युक्त मध्यवर्ती मशीन पर पहले से ऑफ़लाइन पैकेज तैयार किए जा सकते हैं:

```bash
# इंटरनेट-युक्त परिवेश में Rust और फ्रंटएंड की ऑफ़लाइन निर्भरता कैश पैकेज करें
cargo vendor vendor/
pnpm --dir ui fetch

# संपूर्ण रिपॉजिटरी + vendor/ + pnpm-store/ को इंट्रानेट में कॉपी कर ऑफ़लाइन बिल्ड चलाएँ
pnpm --dir ui install --offline
pnpm --dir ui run verify
cargo build --release --offline -p gs-server
```

इंट्रानेट प्रमाणपत्र कॉन्फ़िगरेशन, सुरक्षा सैंडबॉक्सिंग और ऑफ़लाइन पैकेज सत्यापन के विस्तृत नियमों के लिए [ऑफ़लाइन एवं इंट्रानेट परिनियोजन विनिर्देश (EN)](/OFFLINE_DEPLOYMENT) देखें।
