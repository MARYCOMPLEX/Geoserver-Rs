# النشر في بيئات الإنتاج والشبكات المعزولة دون اتصال

صُمّم **GeoServer-RS** أصلياً لثلاث بيئات نشر رئيسية: **الشبكات الحكومية والمؤسسية المعزولة بالكامل عن الإنترنت (Air-Gapped)، والخوادم الفيزيائية التقليدية بنظامي Linux و Windows، وعناقيد Kubernetes السحابية**.

---

## 1. النشر المستقل دون اتصال على خادم Linux عبر `systemd`

1. انسخ الملف الثنائي الواحد `gs-server` وملف التهيئة النموذجي `geoserver.example.toml` إلى الخادم المعزول (دون الحاجة إلى تثبيت `JDK` أو `GDAL` أو `PROJ` أو `OpenSSL`):

```bash
sudo install -m 0755 gs-server /usr/local/bin/gs-server
sudo mkdir -p /etc/geoserver /var/lib/geoserver /var/log/geoserver
sudo cp geoserver.example.toml /etc/geoserver/geoserver.toml
```

2. أنشئ مفتاح تشفير رئيسياً بطول 32 بايت لخوارزمية `AES-256-GCM` لتشفير كلمات مرور مصادر البيانات (احفظ نسخة احتياطية آمنة منه ولا تودعه مطلقاً في مستودعات الشيفرة):

```bash
openssl rand -base64 32 | sudo tee /etc/geoserver/master.key >/dev/null
sudo chmod 0600 /etc/geoserver/master.key
```

3. تحقّق من صحة ملف التهيئة وثبّت خدمة النظام:

```bash
gs-server config validate --config /etc/geoserver/geoserver.toml
sudo gs-server service install \
  --name geoserver-rs \
  --data-dir /var/lib/geoserver
sudo systemctl enable --now geoserver-rs
```

---

## 2. النشر عبر Docker وعناقيد Kubernetes

يوفر المجلد `deploy/` داخل المستودع أصول الحاويات والتنسيق الجاهزة للإنتاج:

- **Docker و Compose**: في المسار `deploy/docker/`، بالاعتماد على بناء متعدد المراحل يُنتج صورة حاوية فائقة الصغر وجاهزة للتصدير والاستيراد داخل الشبكات المعزولة.
- **حزمة Helm Chart**: في المسار `deploy/helm/`، مهيّأة أصلياً بمسابير `/healthz` (`Liveness`) و `/readyz` (`Readiness`) ومقاييس `/metrics` (`Prometheus ServiceMonitor`) والتوسع الأفقي التلقائي (`HPA`).
- **قوالب الخادم الوكيل العكسي (Reverse Proxy)**: في المسار `deploy/proxy/`، وتضم قوالب مقوّاة لـ `Nginx` و `Caddy` و `systemd` مع تمرير سليم لترويسات `X-Forwarded-Proto` و `X-Forwarded-Host` وتعطيل التخزين المؤقت لتدفقات `SSE`.

### البنية الموصى بها للعناقيد متعددة النسخ عديمة الحالة

عند تشغيل نسختين أو أكثر من `gs-server` بالتوازي:
1. **قاعدة بيانات الفهرس**: استبدل `SQLite` المحلية بقاعدة **`PostgreSQL`** (يمكن تنفيذ الترحيل السلس من `SQLite` إلى `PostgreSQL` بأمر واحد عبر `gs-server db migrate-to-postgres`). تُبث تحديثات الفهرس عبر آلية `LISTEN/NOTIFY` في PostgreSQL لتحديث لقطات `ArcSwap<CatalogSnapshot>` على جميع عقد العنقود بأجزاء من الثانية.
2. **ذاكرة البلاطات `L2` المشتركة**: هيّئ مخزن كائنات مشتركاً متوافقاً مع `S3` أو `MinIO` (عبر `object_store`) أو وحدة تخزين شبكية مشتركة عالية الأداء لتفادي تكرار التصيير بين العقد.
3. **مفتاح التشفير الرئيسي الموحّد**: يجب أن تتشارك جميع نسخ العنقود القيمة نفسها لمتغير `GS_MASTER_KEY` لضمان فك تشفير بيانات اعتماد مصادر البيانات المخزّنة في قاعدة البيانات.

---

## 3. البناء الكامل من الشيفرة المصدرية في الشبكات المعزولة (`Air-Gapped`)

إذا كانت السياسة الأمنية تمنع أي اتصال خارجي بالإنترنت، يمكن تجهيز حزمة التبعيات غير المتصلة مسبقاً على جهاز وسيط متصل:

```bash
# حزم تبعيات Rust والواجهة الأمامية على بيئة متصلة بالإنترنت
cargo vendor vendor/
pnpm --dir ui fetch

# بعد نقل المستودع الكامل مع vendor/ و pnpm-store/ إلى الشبكة المعزولة، نفّذ البناء دون اتصال
pnpm --dir ui install --offline
pnpm --dir ui run verify
cargo build --release --offline -p gs-server
```

لمزيد من التفاصيل حول إعداد الشهادات الداخلية وعزل الصندوق الرملي والتحقق من سلامة الحزم غير المتصلة، يُرجى مراجعة [مواصفة النشر في الشبكات المعزولة (EN)](/OFFLINE_DEPLOYMENT).
