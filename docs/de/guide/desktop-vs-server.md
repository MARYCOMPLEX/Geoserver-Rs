# Desktop-Workstation vs. Server-Architektur

Ein prägendes Architekturmerkmal von GeoServer-RS ist das Prinzip **„Eine Geodaten-Engine in reinem Rust, zwei komplementäre Betriebsformen“**. Ob lokale Kartenerstellung auf dem Notebook oder hochverfügbarer Clusterbetrieb im Rechenzentrum: Der gesamte Unterbau für Geometrieverarbeitung, Stilkompilierung, Kartenrendering, räumliche Zugriffskontrolle (Spatial ACL) und OGC-Protokollverarbeitung wird **zu 100 % identisch genutzt**. Damit entfällt die klassische Diskrepanz zwischen lokalem Entwurf und produktiver Kartenausgabe.

---

## Architekturvergleich der beiden Betriebsformen

```text
┌────────────────────────────────────────────────────────────────────────────┐
│                     GeoServer-RS Studio (React 19 UI)                      │
│     Identische Hell-/Dunkel-Oberfläche · 100 % offline · Variable Fonts    │
└───────────────────┬────────────────────────────────────┬───────────────────┘
                    │ Tauri IPC + 127.0.0.1 Ephemeral    │ Same-Origin HTTP/HTTPS
                    v                                    v
┌────────────────────────────────────┐   ┌────────────────────────────────────┐
│  Form A: Native Desktop-Workstation│   │  Form B: Headless-Server / Cluster │
│  gs-desktop (Tauri v2 Shell)       │   │  gs-server (Single Binary)         │
├────────────────────────────────────┤   ├────────────────────────────────────┤
│ • Überwacht gs-server --child      │   │ • Läuft auf Linux / Windows / K8s  │
│ • CSPRNG-Sitzungstoken über stdin  │   │ • SQLite WAL oder PostgreSQL       │
│ • Zero-Copy-Direktregistrierung    │   │ • LISTEN/NOTIFY-Cluster-Sync       │
│ • System-Tray & sichere LAN-Freig. │   │ • systemd / Windows-Dienst         │
│ • Ein-Klick-Export als QGIS (.qgs) │   │ • Integriertes rustls & Prometheus │
└───────────────────┬────────────────┘   └───────────────────^────────────────┘
                    │                                        │
                    └─ Cluster-Sync (/api/v1/sync/*) ────────┘
                      Diff-Vergleich · Konflikterkennung · Push
```

---

## Einsatzszenarien und Auswahlhilfe

| Kriterium | Native Desktop-Workstation (`gs-desktop`) | Server / Cluster (`gs-server`) |
| :--- | :--- | :--- |
| **Typische Zielgruppe** | GIS-Kartographen, Fernerkundungs- und Geodatenanalysten, Anwendungsentwickler | Systemadministratoren, GIS-Plattformarchitekten, Enterprise-Geodatenplattformen |
| **Startmechanismus** | Doppelklick auf die ausführbare Datei; automatische Verwaltung des `gs-server`-Subprozesses | CLI, `systemd`, Windows Service, Docker oder Helm |
| **Datenimport** | Nativer Betriebssystem-Dateidialog und **lokale Zero-Copy-Pfadregistrierung** | Chunked-Resumable-Upload im Browser, gemountete Serververzeichnisse, direkte PostGIS-Anbindung |
| **Sicherheitsvorgaben** | Bindung an `127.0.0.1` mit dynamischem Port und `stdin`-Sitzungstoken; erzwungene Authentifizierung bei LAN-Freigabe | Standardmäßig strikte Authentifizierung (JWT / API Key / Basic / OIDC) sowie TLS-Zertifikats-Hot-Reload |
| **Ausfallschutz & Sicherheitsmodus** | Exponentielles Backoff beim Neustart, Circuit-Breaker und umschaltbarer schreibgeschützter Sicherheitsmodus zur Diagnose | `systemd`-Sandboxing sowie native Kubernetes-Liveness- und Readiness-Probes |
| **Multi-Instanz-Verwaltung** | Der Instanzwechsler in der Kopfzeile schaltet sekundenschnell zwischen **lokaler Engine** und beliebigen **Remote-Test- oder Produktionsclustern** um | Einzelinstanz oder zustandsloser Multi-Replica-Cluster hinter einem Load Balancer |

---

## Empfohlener Team-Workflow: Lokal entwerfen, atomar in den Cluster ausrollen

1. **Schnelle lokale Iteration ohne Kopieraufwand**: Binden Sie große lokale Shapefile-, GeoPackage- oder GeoTIFF-Bestände in `gs-desktop` per Zero-Copy-Registrierung direkt ein, gestalten Sie SLD- oder MapLibre-Stile im **Stil-Studio** und verifizieren Sie die autoritative Serverausgabe über den Wischvergleich.
2. **Verbindung zum Remote-Cluster einrichten**: Fügen Sie über das Instanzmenü in der Kopfzeile oder unter **Cluster-Synchronisierung** die Zieladresse und Zugangsdaten Ihrer Test- oder Produktionsinstanz von `gs-server` hinzu (die Desktop-Workstation speichert Zugangsdaten verschlüsselt im nativen Betriebssystem-Keyring).
3. **Änderungsprüfung und inkrementeller Push**: Führen Sie unter **Cluster-Synchronisierung** einen `Diff`-Vergleich durch, prüfen Sie alle geplanten Neuanlagen, Änderungen und Löschungen für Arbeitsbereiche, Layer und Stile auf Konfliktfreiheit und übertragen Sie das Ergebnis per `Apply` atomar auf den Produktionscluster.
4. **Snapshot-Archivierung und schnelles Rollback**: Exportieren Sie deklarative YAML/JSON-Konfigurations-Snapshots unter **Konfigurations-Snapshots** in Ihr Git-Repository, um ein revisionssicheres GitOps-Audit und sekundenschnelle Rollbacks sicherzustellen.
