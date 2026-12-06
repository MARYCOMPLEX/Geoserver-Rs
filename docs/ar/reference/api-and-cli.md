# مرجع أوامر CLI وواجهة `/api/v1` البرمجية

يضم الملف الثنائي الواحد **`gs-server`** أداة سطر أوامر متكاملة تغطي تشغيل الخادم، وتسجيل خدمات نظام التشغيل، ولقطات التهيئة، والترحيل من الإصدار الأصلي، وصيانة قاعدة البيانات، وإعادة تعيين حساب المسؤول، والتوليد المسبق للبلاطات، والاستعلام غير المتصل عن أنظمة الإحداثيات `EPSG`.

---

## 1. مرجع سريع للأوامر الفرعية في CLI

| الأمر | الوظيفة | مثال عملي |
| --- | --- | --- |
| `serve` | تشغيل خادم البيانات المكانية عبر HTTP/HTTPS مع واجهة Web Studio المدمجة | `gs-server serve --data-dir ./data --bind 0.0.0.0:8080` |
| `service` | تثبيت أو تشغيل أو إيقاف أو إزالة خدمة `Windows Service` أو `Linux systemd` | `gs-server service install --name geoserver-rs --data-dir /var/lib/geoserver` |
| `config` | التحقق من صحة `geoserver.toml` أو استيراد وتصدير لقطات الفهرس بصيغتي YAML و JSON | `gs-server config validate --config /etc/geoserver/geoserver.toml` |
| `migrate-geoserver` | الترحيل التلقائي من مجلد `data_dir` لخادم Java GeoServer الأصلي | `gs-server migrate-geoserver --from /old/data_dir --data-dir ./new_data --dry-run` |
| `db` | ترحيل مخطط قاعدة البيانات، وفحص السلامة، والنسخ الاحتياطي الساخن، والترحيل من `SQLite` إلى `PostgreSQL` | `gs-server db check --data-dir ./data` / `gs-server db backup --output backup.db` |
| `user` | إعادة تعيين أو إنشاء حساب مسؤول محلي (بتجزئة `Argon2id`) | `gs-server user reset-admin --data-dir ./data --username admin` |
| `cache` | إطلاق التوليد المسبق لهرم البلاطات (`Seed`) أو تطهيره (`Truncate`) عبر سطر الأوامر | `gs-server cache seed --data-dir ./data --layer topp:states` |
| `crs` | الاستعلام غير المتصل عن تعريفات أنظمة الإحداثيات `EPSG` المدمجة (`WKT` / `PROJ` / `JSON`) | `gs-server crs info EPSG:4490` |
| `version` | طباعة رقم الإصدار، وبيانات البناء، وخصائص `Cargo` المفعّلة، وقائمة الوحدات | `gs-server version` |

### أبرز خيارات الأمر `serve` ومتغيرات البيئة

| خيار CLI | متغير البيئة | القيمة الافتراضية / الوصف |
| --- | --- | --- |
| `--config <PATH>` | `GEOSERVER_RS_CONFIG` | تحديد مسار ملف التهيئة `geoserver.toml` (خيار عام) |
| `--data-dir <PATH>` | `GEOSERVER_RS_DATA_DIR` | تحديد المجلد الجذر للفهرس المكاني وقاعدة SQLite والسجلات وذاكرة البلاطات |
| `--bind <ADDR>` | `GEOSERVER_RS_BIND` | عنوان الاستماع الشبكي (مثل `127.0.0.1:8080` أو `0.0.0.0:8080`) |
| `--port <PORT>` | `GEOSERVER_RS_PORT` | تجاوز منفذ الاستماع |
| `--tls-cert` / `--tls-key` | `GEOSERVER_RS_TLS_CERT` / `KEY` | مسارا شهادة ومفتاح HTTPS لمحرك `rustls` المدمج (يدعم إعادة التحميل الفوري) |
| `--safe-mode` | — | التشغيل بالوضع الآمن للقراءة فقط مع تعطيل الامتدادات الاختيارية لأغراض التشخيص |
| `--log-level` / `--log-format` | `GEOSERVER_RS_LOG_LEVEL` / `FORMAT` | التحكم بمستوى تصفية السجلات وصيغة الإخراج (`text` أو `json`) |

---

## 2. نظرة عامة على مستوى التحكم الإداري `/api/v1/*`

تلتزم جميع نقاط الواجهة الإدارية بالعقد التقني الموحد التالي:
- **المصادقة الإلزامية**: تدعم `Authorization: Bearer <JWT>` أو `X-API-Key: <key>` أو `HTTP Basic` (ويُمنع تماماً تمرير الرموز عبر معاملات الاستعلام في الرابط).
- **مواصفات `OpenAPI 3.1` محكمة الأنواع**: فور تشغيل الخادم، يمكن جلب المواصفة من `/api/v1/openapi.json` أو تصفح التوثيق التفاعلي غير المتصل `Scalar` عبر `/api/v1/docs`.
- **هياكل أخطاء قياسية وأقفال تزامن**: تتبع استجابات الأخطاء معيار `RFC 7807` (`application/problem+json`) متضمنةً `request_id`؛ وتدعم عمليات الكتابة التحكم المتفائل بالتزامن عبر `ETag` و `If-Match` ومفاتيح التكافؤ `Idempotency-Key`.

### مجموعات نقاط الوصول الأساسية

| المجموعة | المسارات النموذجية | الوصف الوظيفي |
| --- | --- | --- |
| **المصادقة والجلسات** | `POST /api/v1/auth/login` · `GET /api/v1/auth/me` · `POST /api/v1/auth/refresh` | تسجيل الدخول وإصدار رموز JWT واستعراض الهوية والأدوار الحالية |
| **النظام والمراقبة** | `GET /api/v1/system/status` · `/metrics` · `PUT /api/v1/system/log-level` · `POST /reload` | الحالة التشغيلية، ملخص المقاييس، تعديل مستوى السجل حياً، وإعادة تحميل الفهرس |
| **الفهرس المكاني** | `/api/v1/workspaces` · `/stores` · `/layers` · `/layer-groups` | عمليات CRUD الكاملة، اختبار الاتصال، سرد الطبقات الأصلية، النشر الدفعي، وحساب المربع المحيط |
| **محرك الأنماط** | `/api/v1/styles` · `POST /validate` · `POST /convert` · `POST /preview` · `POST /{id}/rollback` | التحقق من `SLD`/`MapLibre`، تقارير التحويل المتبادل، المعاينة الحية، واستعادة الإصدارات |
| **استيراد البيانات** | `POST /api/v1/import/local-register` · `POST /api/v1/import/uploads` | التسجيل المحلي دون نسخ لسطح المكتب والرفع المجزأ القابل للاستئناف عبر الويب |
| **البلاطات والمهام** | `/api/v1/tile-cache/{stats,layers,gridsets,tasks}` · `/api/v1/tasks` | إحصاءات الذاكرة المؤقتة، شبكات `GridSet`، إطلاق مهام `Seed`/`Truncate`، وإلغاء المهام |
| **العناقيد واللقطات** | `POST /api/v1/sync/{diff,commit}` · `/api/v1/snapshots` · `/api/v1/migration` | مقارنة ودفع فروقات العناقيد البعيدة، استيراد وتصدير لقطات `YAML`، والترحيل من الإصدار الأصلي |
| **الأمان و Spatial ACL** | `/api/v1/security/{users,roles,api-keys,providers,acl}` · `POST /acl/test` · `/api/v1/audit` | إدارة `RBAC`، تنسيق قواعد السياج المكاني `ACL` ومحاكاتها، وسجل التدقيق الأمني |
| **تدفق الأحداث الفوري** | `GET /api/v1/events/catalog` | بث تغييرات رقم تنقيح الفهرس وتقدم المهام الخلفية لحظياً عبر `SSE` |
