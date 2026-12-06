# Häufig gestellte Fragen (FAQ) und Fehlerbehebung

## Installation und Start

### F1: Müssen Java, GDAL oder PROJ vorab installiert werden, um GeoServer-RS auszuführen?
**Nein.** Der Standard-Build ist eine zu 100 % in reinem Rust statisch gelinkte Einzelbinärdatei mit integriertem `geo`, `i_overlay`, `proj4rs` (einschließlich Offline-EPSG-/CGCS2000-Verzeichnis), `tiny-skia`, `cosmic-text` und SQLite. Lediglich für sehr seltene historische Fernerkundungs- oder proprietäre CAD-Formate kann optional der GDAL-Adapter über `--features gdal-ext` zugeschaltet werden.

### F2: Das beim Erststart von `gs-server` generierte Administratorpasswort wurde nicht notiert – wie lässt es sich zurücksetzen?
Mit folgendem CLI-Befehl erzeugen oder setzen Sie das Passwort für `admin` sicher neu (gespeichert als Argon2id-Hash):

```bash
gs-server user reset-admin --data-dir ./data_dir --username admin
```

### F3: Unter Windows öffnet ein Doppelklick auf `gs-desktop.exe` kein neues Fenster – warum?
GeoServer-RS Desktop schützt die Katalogdatenbank durch eine Einzelinstanz-Sperre. Ist beim Schließen des Fensters die Option für den Hintergrundbetrieb im System-Tray aktiv, bringt ein erneuter Doppelklick auf `gs-desktop.exe` automatisch das bestehende Fenster in den Vordergrund. Alternativ öffnen oder beenden Sie die Anwendung über das Kontextmenü des System-Tray-Symbols.

---

## Kartenrendering und Stile

### F4: Warum ist die Karte bei WMS-1.3.0-Anfragen in `EPSG:4326` verschoben oder leer?
Gemäß der offiziellen OGC-WMS-1.3.0-Spezifikation gilt für `EPSG:4326` strikt die **Breitengrad-zuerst-Achsreihenfolge (`ymin,xmin,ymax,xmax`)**, während WMS 1.1.1 und `CRS:84` **Längengrad zuerst (`xmin,ymin,xmax,ymax`)** verwenden. GeoServer-RS hält sich strikt an den OGC-Standard. Erwartet ein Client Längengrad zuerst, verwenden Sie `CRS=CRS:84` oder `VERSION=1.1.1`.

### F5: Treten in abgeschotteten Linux-Containern fehlende Glyphen („Tofu“-Kästchen) bei CJK- oder Sonderzeichen-Beschriftungen auf?
**Nein.** Die Engine bündelt eine kompakte Fallback-Schriftart und liest zusätzlich installierte Systemschriften sowie verwaltete Schriften aus `<data_dir>/fonts/` ein. Zudem lassen sich im Studio unter **Symbole & Schriften** jederzeit eigene `.ttf`- oder `.otf`-Schriften hochladen und sofort verwenden.

### F6: Sind geringfügige Positionsunterschiede bei Textbeschriftungen zwischen MapLibre-Vorschau und serverseitiger WMS-Ausgabe normal?
**Ja, das ist technisch bedingt.** MapLibre GL JS rendert im Browser mittels schneller WebGL-SDF-Approximation, während die Server-Engine `gs-render` mit `tiny-skia`, `cosmic-text` und `rstar` eine präzise Kollisionsvermeidung ausführt (autoritative Ausgabe). Nutzen Sie im **Karten-Studio** oder **Stil-Studio** die **autoritative Servervorschau bzw. den Wischvergleich**, um das verbindliche Endergebnis zu prüfen.

---

## Sicherheit und Migration

### F7: Wie lassen sich lokale Karten aus der Desktop-Workstation sicher im LAN für Kollegen freigeben?
Sobald in den **Systemeinstellungen** oder über das System-Tray die **LAN-Freigabe** aktiviert wird, wechselt `gs-server` auf die Bind-Adresse `0.0.0.0` und **erzwingt automatisch die Authentifizierung für sämtliche Schnittstellen**, sodass kein anonymer Fremdzugriff möglich ist. Über **Sicherheit & Schlüssel** können Sie anschließend gezielt zeitlich begrenzte API Keys mit minimalen Berechtigungen ausstellen.

### F8: Müssen bestehende QGIS- oder OpenLayers-Anwendungen nach der Migration vom klassischen Java-GeoServer angepasst werden?
Die OGC-Dienstpfade (`/geoserver/wms`, `/geoserver/wfs`, `/geoserver/wcs`, `/geoserver/gwc/service/wmts` sowie arbeitsbereichsspezifische virtuelle Dienste) bleiben kompatibel, sodass Karten-Clients in aller Regel unverändert weiterarbeiten. Lediglich automatisierte Administrationsskripte müssen von der alten XML-Schnittstelle `/geoserver/rest/*` auf die strikt typisierte JSON-API `/api/v1/*` umgestellt werden.
