# Centre de sécurité et contrôle d'accès spatial (Spatial ACL)

Sur les plateformes géospatiales d'entreprises et d'administrations, autoriser ou interdire simplement l'accès global à une couche ne suffit plus : il est fréquent d'exiger qu'**« un agent territorial ne consulte que les entités situées dans le polygone de sa circonscription, tout en masquant les colonnes attributaires sensibles »**. GeoServer-RS intègre nativement au cœur du moteur l'**authentification RBAC** et le **moteur de contrôle d'accès spatial en flux (`gs-security`)**, appliqués de manière uniforme et descendante à l'ensemble des protocoles OGC.

---

## 1. Matrice de contrôle d'accès spatial et simulateur de règles (`/acl`)

![Capture d'écran de la matrice de contrôle d'accès spatial ACL](/images/fr/19-acl-studio.webp)

### Contrôle d'accès spatial fin selon quatre dimensions

1. **Correspondance sujet et ressource** : définissez des règles ordonnées par priorité selon le rôle (*Role*), l'espace de travail (*Workspace*), la couche (*Layer*), le protocole (WMS / WFS / WMTS / WCS / OGC API) et l'action (*Read* / *Write* / *Admin*), avec réordonnancement par glisser-déposer.
2. **Filtrage CQL2 au niveau des lignes** : associez une expression standard CQL2 à chaque règle (par exemple `region_code = '3301' AND status = 'PUBLIC'`), automatiquement injectée par le moteur lors de l'interrogation de la base de données ou du parcours en flux des fichiers.
3. **Liste blanche de champs attributaires (*Column Allowlist*)** : sélectionnez précisément les attributs autorisés ; les colonnes sensibles (identifiants personnels, codes internes) sont systématiquement filtrées dans `DescribeFeatureType`, `GetFeature`, `GetFeatureInfo` et l'encodage des tuiles vectorielles MVT.
4. **Découpage par polygone de clôture spatiale (*Spatial Fence Clipping*)** : délimitez la zone géographique autorisée par un polygone WKT ou GeoJSON ; les entités vectorielles franchissant la frontière sont automatiquement découpées avant diffusion grâce au moteur pur Rust `i_overlay`, et le rendu cartographique ou raster est restreint à l'intérieur du périmètre autorisé.
5. **Simulateur de règles intégré (*ACL Test Simulator*)** : saisissez un rôle utilisateur, une couche cible, une opération protocolaire et un point de test pour évaluer immédiatement la règle déclenchée, la décision finale (`ALLOW` / `DENY`), le filtre CQL2 effectif et la liste des attributs visibles, prévenant toute erreur de configuration.

---

## 2. Centre de sécurité : utilisateurs, rôles, clés API et journaux d'audit (`/security`)

![Capture d'écran du centre de sécurité](/images/fr/20-security.webp)

- **Gestion des utilisateurs et des rôles** : tous les mots de passe des comptes locaux sont hachés avec **Argon2id** (résistant aux attaques par force brute GPU), avec héritage de rôles et attribution fine des privilèges.
- **Chaîne d'authentification multiprotocole** : prise en charge simultanée des jetons **JWT Bearer**, de l'authentification **HTTP Basic**, des **clés API à portée restreinte** (*Scoped API Keys*, dotées d'une date d'expiration et révocables en un clic) et de l'authentification unique externe **OIDC / OAuth2**.
- **Journalisation d'audit de bout en bout** : toute modification du plan de contrôle ou opération sensible consigne l'opérateur, l'adresse IP source, l'identifiant `request_id`, l'objet modifié et l'horodatage, avec recherche filtrée et exportation (`/api/v1/audit/export`).
- **Défense en profondeur activée par défaut** : protection anti-SSRF sur les requêtes sortantes (interdisant aux styles SLD distants ou services en cascade de sonder les plages d'adresses internes réservées), validation `Host`/`Origin` et interdiction de transmettre des jetons dans les paramètres d'URL (authentification exclusivement par en-têtes HTTP). Consultez le [guide de durcissement de la sécurité (EN)](/SECURITY_HARDENING).
