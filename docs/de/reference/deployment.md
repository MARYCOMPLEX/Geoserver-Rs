# Produktiv- und Offline-Deployment

GeoServer-RS ist von Grund auf für drei zentrale Betriebsmodelle ausgelegt: **abgeschottete Offline- und Behörden-Intranets, klassische Linux-/Windows-Server sowie Cloud-native Kubernetes-Cluster**.

---

## 1. Offline-Einzelserver-Deployment unter Linux (`systemd`)

1. Übertragen Sie die statische Einzelbinärdatei `gs-server` und die Beispielkonfiguration `geoserver.example.toml` auf das Zielsystem (keine Installation von JDK, GDAL, PROJ oder OpenSSL erforderlich):

```bash
sudo install -m 0755 gs-server /usr/local/bin/gs-server
sudo mkdir -p /etc/geoserver /var/lib/geoserver /var/log/geoserver
sudo cp geoserver.example.toml /etc/geoserver/geoserver.toml
```

2. Erzeugen Sie einen 32-Byte-AES-256-GCM-Hauptschlüssel zur Verschlüsselung von Datenquellen-Passwörtern (sicher sichern und keinesfalls in die Versionsverwaltung aufnehmen):

```bash
openssl rand -base64 32 | sudo tee /etc/geoserver/master.key >/dev/null
sudo chmod 0600 /etc/geoserver/master.key
```

3. Validieren Sie die Konfiguration und registrieren Sie den Systemdienst:

```bash
gs-server config validate --config /etc/geoserver/geoserver.toml
sudo gs-server service install \
  --name geoserver-rs \
  --data-dir /var/lib/geoserver
sudo systemctl enable --now geoserver-rs
```

---

## 2. Docker- und Kubernetes-Cluster-Deployment

Im Verzeichnis `deploy/` stellt das Repository produktionsfertige Container- und Orchestrierungsartefakte bereit:

- **Docker / Compose**: Unter `deploy/docker/` befindet sich ein Multi-Stage-Build für sehr kompakte Images, die sich problemlos als Offline-Tarball in abgeschottete Netze überführen lassen.
- **Helm Chart**: Unter `deploy/helm/` vorkonfiguriert mit `/healthz` (Liveness), `/readyz` (Readiness), `/metrics` (Prometheus ServiceMonitor) sowie horizontaler Autoskalierung (HPA).
- **Reverse-Proxy-Vorlagen**: Unter `deploy/proxy/` liegen gehärtete Vorlagen für Nginx, Caddy und `systemd` mit korrekter Weiterleitung von `X-Forwarded-Proto`, `X-Forwarded-Host` und ungepufferten SSE-Verbindungen.

### Empfohlene Architektur für zustandslose Multi-Replica-Cluster

Beim Betrieb von zwei oder mehr `gs-server`-Replikaten:
1. **Katalogdatenbank**: Setzen Sie **PostgreSQL** anstelle von lokalem SQLite ein (eine bestehende SQLite-Instanz lässt sich per `gs-server db migrate-to-postgres` nahtlos migrieren). Katalogänderungen propagieren über PostgreSQL `LISTEN/NOTIFY` im Millisekundenbereich an alle Knoten und aktualisieren deren `ArcSwap<CatalogSnapshot>`.
2. **L2-Kachel-Cache**: Nutzen Sie gemeinsamen S3-/MinIO-Objektspeicher (`object_store`) oder ein geteiltes performantes Speicher-Volume, um doppeltes Kachel-Rendering über Replikate hinweg zu vermeiden.
3. **Gemeinsamer Hauptschlüssel**: Alle Cluster-Knoten verwenden denselben `GS_MASTER_KEY`, um verschlüsselte Datenquellen-Zugangsdaten aus der Datenbank entschlüsseln zu können.

---

## 3. Vollständiger Offline-Build in Air-Gapped-Umgebungen

Falls das Zielnetz keinerlei Internetzugang zulässt, lassen sich sämtliche Abhängigkeiten vorab auf einem vernetzten Transferrechner bündeln:

```bash
# Rust- und Frontend-Abhängigkeiten in vernetzter Umgebung vorab herunterladen
cargo vendor vendor/
pnpm --dir ui fetch

# Gesamtes Repository samt vendor/ und pnpm-store/ in das Zielnetz übertragen und offline bauen
pnpm --dir ui install --offline
pnpm --dir ui run verify
cargo build --release --offline -p gs-server
```

Weiterführende Hinweise zu internen Zertifikaten, System-Sandboxing und Offline-Prüfsummen enthält der [Leitfaden für Offline- und Intranet-Deployments (EN)](/OFFLINE_DEPLOYMENT).
