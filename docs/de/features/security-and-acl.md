# Sicherheitszentrum und räumliche Zugriffskontrolle (Spatial ACL)

In behördlichen und industriellen Geodateninfrastrukturen genügt es oft nicht, den Zugriff lediglich pauschal pro Layer zu erlauben oder zu sperren. Häufig gilt beispielsweise die Anforderung: **„Außendienstmitarbeiter einer Gebietskörperschaft dürfen ausschließlich Geoobjekte innerhalb ihres Zuständigkeitspolygons einsehen, wobei vertrauliche Attributspalten verborgen bleiben.“** GeoServer-RS verankert sowohl **RBAC-Authentifizierung** als auch eine **streambasierte räumliche Zugriffskontrolle (`gs-security`)** tief im Systemkern und setzt diese einheitlich in allen OGC-Protokollen durch.

---

## 1. Räumliche Berechtigungsmatrix und Regelsimulator (`/acl`)

![Live-Screenshot der räumlichen ACL-Berechtigungsmatrix](/images/de/19-acl-studio.webp)

### Vierdimensionale feingranulare Raumsteuerung

1. **Subjekt- und Ressourcenzuordnung**: Priorisierte Regeln nach Rolle (`Role`), Arbeitsbereich (`Workspace`), konkretem Layer (`Layer`), Protokoll (WMS, WFS, WMTS, WCS, OGC API) und Aktion (`Read`, `Write`, `Admin`), deren Rangfolge direkt per Drag-and-Drop angepasst werden kann.
2. **Zeilenfilterung mittels CQL2**: Regeln lassen sich um beliebige standardkonforme CQL2-Ausdrücke erweitern (z. B. `region_code = '3301' AND status = 'PUBLIC'`), die bei Datenbankabfragen oder beim Datei-Streaming verbindlich durchgesetzt werden.
3. **Attributfeld-Positivliste (Column Allowlist)**: Präzise Auswahl der freigegebenen Attributspalten. Vertrauliche Felder (z. B. Personenkennzeichen oder interne Aktennummern) werden in `DescribeFeatureType`, `GetFeature`, `GetFeatureInfo` sowie bei der MVT-Kachelkodierung vollständig entfernt.
4. **Polygonale Geofence-Beschneidung (Spatial Fence Clipping)**: Über WKT- oder GeoJSON-Polygone definierte räumliche Zäune schneiden grenzüberschreitende Vektorobjekte mithilfe der Rust-Bibliothek `i_overlay` vor der Auslieferung exakt zu; Raster- und Kartenausgaben rendern ausschließlich den freigegebenen Bereich.
5. **Integrierter Regelsimulator (ACL Test Simulator)**: Durch Eingabe von Rolle, Ziel-Layer, Protokolloperation und Testkoordinate berechnet der Simulator unmittelbar die greifende Regel, das endgültige Ergebnis (`ALLOW` / `DENY`), den wirksamen CQL2-Filter sowie die sichtbare Attributmenge und verhindert Fehlkonfigurationen vorab.

---

## 2. Sicherheitszentrum: Benutzer, Rollen, API Keys und Audit-Logs (`/security`)

![Live-Screenshot des Sicherheitszentrums](/images/de/20-security.webp)

- **Benutzer- und Rollenverwaltung**: Lokale Kennwörter werden durchgehend mit GPU-resistentem **Argon2id** gehasht gespeichert; Rollenvererbung und feingranulare Berechtigungszuweisungen werden nativ unterstützt.
- **Mehrstufige Authentifizierungskette**: Parallele Unterstützung für **JWT Bearer Token**, **HTTP Basic**, **Scoped API Keys** (mit Geltungsbereich, Ablaufdatum und sofortigem Widerruf) sowie externe **OIDC-/OAuth2**-Single-Sign-On-Anbieter.
- **Lückenlose Sicherheits-Audit-Logs**: Sämtliche administrativen Änderungen und sicherheitsrelevanten Vorgänge protokollieren Akteur, Quell-IP, `request_id`, betroffenes Objekt sowie Zeitstempel und lassen sich gezielt filtern und exportieren (`/api/v1/audit/export`).
- **Tiefenverteidigung standardmäßig aktiv**: Integrierter SSRF-Schutz für ausgehende URLs (unterbindet Zugriffe über externe SLD- oder kaskadierte Dienste auf interne Netzbereiche), Host-/Origin-Validierung sowie striktes Verbot von Authentifizierungs-Tokens in URL-Abfrageparametern (ausschließlich Header-basierte Übergabe). Weitere Einzelheiten enthält der [Leitfaden zur Sicherheitshärtung (EN)](/SECURITY_HARDENING).
