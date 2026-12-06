# Centro di Sicurezza e Controllo di Accesso Spaziale (Spatial ACL)

Nelle piattaforme geospaziali aziendali e istituzionali non è sufficiente stabilire se un utente possa o meno accedere a un determinato layer; è spesso indispensabile imporre regole granulari quali **consentire a un operatore territoriale di visualizzare esclusivamente gli elementi contenuti nel poligono della propria giurisdizione, oscurando al contempo gli attributi sensibili**. GeoServer-RS integra nativamente nel kernel il motore di autenticazione **RBAC** e il **motore di controllo di accesso spaziale in streaming (`gs-security`)**, intercettando e applicando le policy uniformemente su tutti i protocolli OGC.

---

## 1. Matrice di Controllo di Accesso Spaziale e Simulatore di Regole (`/acl`)

![Schermata reale della matrice di controllo di accesso spaziale ACL](/images/it/19-acl-studio.webp)

### Controllo di accesso spaziale su quattro dimensioni

1. **Corrispondenza soggetto-risorsa**: definisce regole ordinate per priorità (riordinabili tramite trascinamento) combinando ruolo (`Role`), area di lavoro (`Workspace`), singolo layer (`Layer`), protocollo (WMS, WFS, WMTS, WCS, OGC API) e azione (`Read`, `Write`, `Admin`).
2. **Filtri CQL2 a livello di riga**: associa alla regola un'espressione CQL2 standard (ad esempio `region_code = '3301' AND status = 'PUBLIC'`) che il motore inietta obbligatoriamente durante la query verso il database o la scansione in streaming dei file.
3. **Allowlist degli attributi (Column Allowlist)**: seleziona con precisione i soli campi autorizzati all'esposizione; gli attributi sensibili (quali codici identificativi o note interne) vengono rimossi sistematicamente in `DescribeFeatureType`, `GetFeature`, `GetFeatureInfo` e nella codifica delle tile MVT.
4. **Ritaglio tramite recinzione spaziale poligonale (Spatial Fence Clipping)**: definisce mediante geometria WKT o GeoJSON il poligono territoriale autorizzato; gli elementi vettoriali che attraversano il confine vengono ritagliati prima dell'output dal motore `i_overlay` in Rust puro, mentre il rendering raster e cartografico produce esclusivamente l'area interna alla recinzione.
5. **Simulatore di regole integrato (ACL Test Simulator)**: inserendo ruolo utente, layer di destinazione, operazione di protocollo e punto di prova, calcola istantaneamente la regola corrispondente, l'esito finale (`ALLOW` / `DENY`), il filtro CQL2 risultante e l'insieme degli attributi visibili, prevenendo errori di configurazione.

---

## 2. Centro di Sicurezza: Utenti, Ruoli, API Key e Log di Audit (`/security`)

![Schermata reale del centro di sicurezza](/images/it/20-security.webp)

- **Gestione utenti e ruoli**: le password di tutti gli account locali sono protette tramite hashing **Argon2id**, resistente agli attacchi di forza bruta su GPU; sono supportati l'ereditarietà dei ruoli e l'assegnazione granulare dei privilegi.
- **Catena di autenticazione multi-protocollo**: supporta contemporaneamente **JWT Bearer Token**, **HTTP Basic**, **API Key con ambito limitato** (dotate di scope, scadenza e revoca immediata) e integrazione Single Sign-On esterna tramite **OIDC / OAuth2**.
- **Log di audit completo**: ogni modifica sul piano di controllo e ogni operazione rilevante per la sicurezza registra l'operatore, l'indirizzo IP sorgente, il `request_id`, l'oggetto modificato e il timestamp, con supporto per la ricerca filtrata e l'esportazione (`/api/v1/audit/export`).
- **Difesa in profondità attiva per impostazione predefinita**: include protezione SSRF per le connessioni in uscita (impedendo a SLD remoti o servizi in cascata di interrogare indirizzi riservati di rete interna), protezione Host/Origin e divieto assoluto di passare token nei parametri query dell'URL (applicando rigorosamente l'autenticazione tramite intestazioni HTTP). Per ulteriori approfondimenti, consultare il [Whitepaper sull'Hardening della Sicurezza (EN)](/SECURITY_HARDENING).
