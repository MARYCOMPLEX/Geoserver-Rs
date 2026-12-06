# Stil-Studio

Das **Stil-Studio (Style Studio)** löst das fehleranfällige manuelle Editieren langer XML-Dateien ab und vereint einen **visuellen Klassifikationsassistenten, den professionellen Monaco-Code-Editor, die bidirektionale Konvertierung zwischen SLD und MapLibre inklusive Diagnosebericht, autoritative Echtzeit-Servervorschau sowie Versions-Rollback** in einem durchgängigen Arbeitsbereich.

---

## Live-Ansichten (Dunkel- und Hellmodus)

### Live-Screenshot im Dunkelmodus

![Stil-Studio im Dunkelmodus](/images/de/06-style-studio-dark.webp)

### Live-Screenshot im Hellmodus

![Stil-Studio im Hellmodus](/images/de/07-style-studio-light.webp)

---

## Zentrale Funktionsmerkmale

1. **Einheitlicher `StyleIR`-Kern mit nativer Unterstützung beider Formate**:
   - Native Verarbeitung von **OGC SLD 1.0 / Symbology Encoding 1.1 (XML)** sowie der **MapLibre Style Specification v8 (JSON)**.
   - Beim Bearbeiten und Speichern bleiben **Originalquelltext und Kommentare vollständig erhalten**, während das Backend den Stil verzögerungsfrei in die strikt typisierte Zwischendarstellung `StyleIR` für das hochperformante Rendering durch `gs-render` kompiliert.
2. **Bidirektionale Konvertierung zwischen SLD und MapLibre mit Diagnosebericht**:
   - Über die Werkzeugleiste konvertieren Sie Stile per Klick in beide Richtungen zwischen SLD-XML und MapLibre-JSON.
   - Die Umrechnung zwischen Maßstabsgrenzen und Zoomstufen (`ScaleDenominator` und `Zoom`) erfolgt strikt nach der OGC-Standardpixeldefinition von 0,28 mm. Der strukturierte **Conversion Report** weist für jede einzelne Regel transparent aus, ob sie als `Exact` (verlustfrei), `Approximated` (angenähert) oder `Unsupported` (ausschließlich serverseitig unterstützt) eingestuft wurde. Einzelheiten zur Abdeckung enthält die [Stilkompatibilitätsmatrix (EN)](/STYLE_COMPATIBILITY).
3. **Visuelle Formulare und Assistent für abgestufte Klassifikation**:
   - Füllfarben, Linienbreiten, Strichmuster, Punktsymbolgrößen, Beschriftungsschriftarten, Text-Halos sowie Raster-Farbverläufe (ColorMap für DEM-Daten) lassen sich komfortabel ohne XML-Syntaxkenntnisse konfigurieren.
   - Für numerische Vektorattribute (z. B. Einwohnerzahl, Fläche oder Höhe) berechnet der Assistent automatisch äquidistante oder quantilbasierte Farbklassen und erzeugt die zugehörigen Stilregeln.
4. **Eingebetteter Offline-Monaco-Code-Editor**:
   - Vollständig lokal paketierter Monaco-Editor (inklusive lokaler XML-, JSON- und CQL2-Worker) mit `JetBrains Mono Variable`, Speichern via `Ctrl+S`, Syntaxhervorhebung und **zeilengenauen Fehlerunterstreichungen** direkt aus dem `gs-style`-Validator.
5. **Autoritative Echtzeit-Servervorschau und Versions-Rollback**:
   - Im rechten Vorschaufenster wird der bearbeitete Stil gegen einen beliebigen produktiven Layer über `/api/v1/styles/preview` und `GetLegendGraphic` unmittelbar serverseitig gerendert – inklusive passender Legende.
   - Jede Speicherung erzeugt einen unveränderlichen Versions-Snapshot, sodass Änderungen jederzeit verglichen und per Klick auf frühere Stände zurückgesetzt werden können.
