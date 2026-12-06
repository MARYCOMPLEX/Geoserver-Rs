# Dienstkonfiguration, Laufzeitüberwachung und Anmeldung

Neben Geodatenkatalog und Kartographie stellt GeoServer-RS Studio ein vollständiges produktionsreifes Betriebspanel bereit – von der protokollspezifischen Dienste-Governance über Echtzeit-Observability und Offline-Systemprüfungen bis hin zur Multi-Instanz-Authentifizierung.

---

## 1. Globale OGC-Dienststeuerung und Parameter (`/services`)

![Live-Screenshot der OGC-Dienstkonfiguration](/images/en/21-services.png)

- **Protokollspezifische Aktivierung und Härtung**: **WMS, WFS, WMTS, WCS und OGC API** lassen sich einzeln aktivieren oder deaktivieren (deaktivierte Dienste antworten unmittelbar mit `404 / ServiceDisabled` und reduzieren die Angriffsfläche).
- **Dienstquoten und Metadaten**: Konfiguration von öffentlichem Titel, Kurzbeschreibung, maximaler Kartenbildgröße pro Anfrage, maximaler Feature-Anzahl pro WFS-Seite sowie Standard-Antialiasing- und Caching-Strategien – bei Bedarf überschreibbar je Arbeitsbereich.

---

## 2. Globale Systemeinstellungen (`/settings`)

![Live-Screenshot der globalen Systemeinstellungen](/images/en/22-settings.png)

- **Standort- und Betriebsparameter**: Zentrale Pflege der externen Proxy-Basis-URL (`proxy_base_url`), Zeichenkodierung, numerischen Genauigkeit, Kontaktangaben sowie standardmäßiger Nebenläufigkeits- und QoS-Quoten.
- **Exklusive Funktionen der Desktop-Workstation**: Im Modus `gs-desktop` lassen sich mehrere lokale `data_dir`-Projektprofile verwalten, der Hintergrundbetrieb im System-Tray nach dem Schließen des Fensters aktivieren sowie eine authentifizierungsgeschützte **sichere LAN-Freigabe** per Klick zuschalten.

---

## 3. Überwachung und Observability (`/observability`)

![Live-Screenshot der Überwachungs- und Diagnosekonsole](/images/en/23-observability.png)

- **Echtzeit-Kennzahlen**: Automatische Erfassung und grafische Aufbereitung von Anfragedurchsatz (QPS), P50-/P95-/P99-Latenzen, aktiven gleichzeitigen Anfragen, Speicherbudget-Auslastung, Katalog-Snapshot-Revision (`rev`) und Zustand des Datenbank-Connection-Pools.
- **Nativer Prometheus-Endpunkt**: `/metrics` liefert standardkonforme Prometheus-Metriken für Grafana-Dashboards; `/healthz` und `/readyz` sind unmittelbar für Kubernetes-Probes ausgelegt.
- **Dynamische Log-Level-Änderung ohne Neustart**: Anpassung des `tracing`-Filterausdrucks direkt in der Oberfläche (z. B. temporärer Wechsel von `info` auf `gs_render=debug,info`), um komplexe Rendering- oder SQL-Fragestellungen im laufenden Betrieb ohne Dienstunterbrechung zu analysieren.

---

## 4. Über GeoServer-RS und Modulstatus (`/about`)

![Live-Screenshot der Infoseite Über GeoServer-RS](/images/en/24-about.png)

- Transparente Übersicht über die laufende Engine-Version, aktivierte Build-Feature-Flags, den Gesundheitsstatus sämtlicher geladener Rust-Kernmodule (Gesund / Eingeschränkt / Deaktiviert), die Open-Source-Doppellizenz (`Apache-2.0 OR MIT`) sowie die Clean-Room-Erklärung.

---

## 5. Duale Authentifizierung und Anmeldung (`/login`)

![Live-Screenshot der Anmeldeseite](/images/en/25-login.png)

- Für Headless-Server und Remote-Cluster unterstützt die Anmeldung sowohl **Benutzername/Passwort (Argon2id + JWT)** als auch **API Keys**. Beim Zugriff der Desktop-Workstation auf ihre lokale eingebettete Engine übernimmt die Tauri-Shell den Handshake automatisch und passwortlos über das gesicherte `stdin`-Sitzungstoken.
