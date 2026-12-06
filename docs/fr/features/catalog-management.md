# Gestion du catalogue géospatial (espaces de travail, entrepôts, couches, groupes et ressources)

GeoServer-RS adopte le modèle hiérarchique éprouvé à quatre niveaux de l'écosystème SIG — **Espace de travail (*Workspace*), Entrepôt de données (*Store*), Couche (*Layer*) et Groupe de couches (*LayerGroup*)** — en assurant la persistance unifiée des métadonnées dans **SQLite WAL** (mode autonome ou poste de travail) ou **PostgreSQL** (cluster haute disponibilité). En lecture, `ArcSwap<CatalogSnapshot>` garantit un accès concurrent **totalement sans verrou à la nanoseconde**.

---

## 1. Gestion des espaces de travail (`/workspaces`)

![Capture d'écran de la gestion des espaces de travail](/images/fr/08-workspaces.webp)

- **Association stricte d'espace de noms** : chaque espace de travail est lié à une URI unique (`namespace_uri`) et expose automatiquement ses propres points d'entrée de services virtuels (ex. `/geoserver/{workspace}/wms`, `/geoserver/{workspace}/wfs`).
- **Espace de travail par défaut et isolement (`isolated`)** : l'espace de travail par défaut permet d'omettre le préfixe dans les requêtes OGC ; en mode isolé, ses ressources ne sont visibles que via son service virtuel dédié, répondant aux besoins d'isolation multi-locataires.

---

## 2. Gestion des entrepôts de données (`/stores`)

![Capture d'écran de la gestion des entrepôts de données](/images/fr/09-stores.webp)

- **Abstraction multimodale unifiée** : gérez dans une même vue les entrepôts vectoriels, raster, mosaïques d'images, archives de tuiles et services OGC en cascade (PostGIS, GeoPackage, Shapefile, GeoJSON, FlatGeobuf, GeoParquet, GeoTIFF/COG, ImageMosaic, PMTiles, MBTiles, WMS/WMTS/WFS en cascade).
- **Test de connectivité et inventaire sur place** : vérifiez la connexion en un clic, listez automatiquement les tables et couches natives exposées par l'entrepôt et publiez-les par lots (`batch-publish`).
- **Protection cryptographique des secrets** : tous les mots de passe de bases de données et clés de services distants sont chiffrés via **AES-256-GCM** au stockage et strictement masqués dans les réponses d'API, sans jamais être renvoyés en clair au client.

---

## 3. Gestion des couches (`/layers`)

![Capture d'écran de la gestion des couches](/images/fr/10-layers.webp)

- **Recherche globale et filtrage multidimensionnel** : filtrez instantanément par espace de travail, entrepôt de données, nature (vectoriel / raster / tuiles) et état d'activation, avec affichage clair du nom qualifié (`ws:layer`), du système de coordonnées (`CRS`), du style par défaut et de l'état de l'emprise.
- **Paramétrage fin de publication** : la fiche détaillée permet de configurer la stratégie de reprojection CRS, le recalcul en un clic des emprises natives et géographiques (`compute-bounds`), les dimensions temporelles et altimétriques (`TIME` / `ELEVATION`), la projection attributaire et la validation par expression régulière des paramètres de vues SQL (*SQL View*).
- **Accès direct aux ateliers** : chaque ligne offre un raccourci immédiat vers l'**Atelier cartographique** et l'**Atelier de styles**.

---

## 4. Gestion des groupes de couches (`/layer-groups`)

![Capture d'écran de la gestion des groupes de couches](/images/fr/11-layer-groups.webp)

- **Composition de fonds cartographiques** : assemblez plusieurs couches vectorielles, raster ou sous-groupes dans un ordre de rendu défini afin de les diffuser comme une couche logique unique.
- **Prise en charge complète des 5 modes OGC `LayerGroup`** : `SINGLE` (couche fusionnée unique), `OPAQUE` (conteneur opaque), `NAMED` (arborescence déployable), `CONTAINER` (conteneur de catalogue uniquement) et `EO` (observation de la Terre), avec aperçu cartographique composite en temps réel et génération de légende combinée.

---

## 5. Bibliothèque d'icônes et de polices hors ligne (`/resources`)

![Capture d'écran de la bibliothèque d'icônes et de polices hors ligne](/images/fr/12-resources.webp)

- **Hébergement centralisé des ressources cartographiques** : gérez les symboles ponctuels SVG/PNG, les polices personnalisées `.ttf`/`.otf` ainsi que les modèles MiniJinja utilisés pour `GetFeatureInfo`.
- **Garantie hors ligne zéro caractère manquant (*tofu*)** : le moteur enregistre automatiquement les polices hébergées avec les polices open source de secours intégrées au moteur typographique `cosmic-text`, et sert localement les points d'entrée hors ligne `/fonts/{fontstack}/{range}.pbf` et `/sprites/{style}`.
