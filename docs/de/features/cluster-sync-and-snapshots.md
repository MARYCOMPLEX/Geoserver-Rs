# Cluster-Synchronisierung, Migration und Konfigurations-Snapshots

Für den gesamten Betriebslebenszyklus von Geodatenplattformen – von der **Übernahme aus Altsystemen über das lokale Desktop-Styling bis hin zum produktiven Cluster-Rollout und GitOps-Rollback** – liefert GeoServer-RS drei eng verzahnte Betriebswerkzeuge direkt mit.

---

## 1. Cluster- und Remote-Instanz-Synchronisierung (`/sync`)

![Live-Screenshot der Cluster- und Remote-Synchronisierung](/images/de/15-sync.webp)

- **Deklarativer Diff-Vergleich**: Nach Auswahl einer entfernten Zielinstanz von `gs-server` berechnet das System automatisch die strukturierten Unterschiede zwischen lokalem und entferntem Katalog für Arbeitsbereiche, Datenquellen, Layer, Layergruppen, Stile und räumliche ACL-Regeln (Neu, Geändert, Gelöscht, Konflikt).
- **Optimistische Sperrung und atomarer Push**: Katalogrevisionsnummern und `ETag`-Prüfungen erkennen konkurrierende Änderungen auf der Zielinstanz und verhindern unbeabsichtigtes Überschreiben produktiver Konfigurationen. Nach Prüfung der Änderungsliste erfolgt der inkrementelle `Apply`-Vorgang atomar inklusive lückenloser Synchronisierungshistorie.

---

## 2. Migrationsassistent für den klassischen Java-GeoServer (`/migration`)

![Live-Screenshot des Migrationsassistenten für den klassischen Java-GeoServer](/images/de/16-migration.webp)

- **Vollautomatische Auswertung von `data_dir`**: Clean-Room-Analyse bestehender Altverzeichnisse inklusive Arbeitsbereichen, Namensräumen, Vektor- und Rasterdatenquellen, Layern, Layergruppen, SLD-Stilen, Sicherheitsregeln und GWC-Konfigurationen.
- **Sicherheitsorientierte Vorabprüfung**:
  - Im optionalen **Dry-Run-Modus** visualisiert der Assistent vorab sämtliche zu importierenden Entitäten, Pfadumleitungsregeln (`OLD_PREFIX=NEW_PREFIX`) sowie alle angenäherten oder nicht unterstützten Elemente im Diagnosebericht.
  - Nach Freigabe startet der produktive Import per Klick, ohne manuelle Migrationsskripte schreiben zu müssen.

---

## 3. Konfigurations-Snapshots und GitOps-Rollback (`/snapshots`)

![Live-Screenshot der Konfigurations-Snapshots und GitOps-Wiederherstellung](/images/de/17-snapshots.webp)

- **Menschenlesbare deklarative Snapshots**: Ein Klick exportiert den vollständigen Geodatenkatalog (Arbeitsbereiche, Datenquellenkonfigurationen, Layer, Layergruppen, Stile und Diensteinstellungen) als deterministisch sortierte **YAML- oder JSON-Snapshot-Datei**, die sich direkt für Code-Reviews und Nachverfolgbarkeit in Git verwalten lässt.
- **Sichere Maskierung und flexible Importstrategien**: Exportierte Snapshots enthalten standardmäßig keine Klartext-Geheimnisse. Bei Wiederherstellung oder Umgebungsübertragung stehen die Konfliktstrategien `Skip` (Bestehendes überspringen), `Overwrite` (Überschreiben) und `Fail` (Abbruch bei Konflikt) zur Verfügung, sodass vollständige Dienstkataloge im Katastrophenfall oder in neuen Rechenzentren innerhalb von Sekunden rekonstruiert werden können.
