# Tableau de bord guidé et importation en un clic

GeoServer-RS Studio a été entièrement repensé pour réduire la courbe d'apprentissage des nouveaux utilisateurs : fini les formulaires imbriqués opaques des interfaces SIG héritées. Dès l'ouverture, l'application présente un **tableau de bord guidé en trois étapes : importer des données, explorer et styliser, puis publier des services standards**.

---

## 1. Tableau de bord d'accueil (thèmes sombre et clair)

### Capture d'écran en thème sombre

![Tableau de bord d'accueil GeoServer-RS Studio en thème sombre](/images/fr/01-dashboard-dark.webp)

### Capture d'écran en thème clair

![Tableau de bord d'accueil GeoServer-RS Studio en thème clair](/images/fr/02-dashboard-light.webp)

### Organisation des zones de l'interface

1. **Navigation latérale structurée (largeur fixe de 236 px)** :
   - **Espace de travail** : Accueil guidé, Importer et publier, Atelier cartographique, Atelier de styles
   - **Données géospatiales** : Espaces de travail, Entrepôts de données, Gestion des couches, Groupes de couches, Icônes et polices
   - **Services et exploitation** : Cache de tuiles, Tâches d'arrière-plan, Synchronisation de cluster, Migration, Instantanés de configuration, Console OGC
   - **Gouvernance système** : Contrôle d'accès spatial, Utilisateurs et clés API, Services et paramètres, Observabilité et À propos
2. **Cartes de démarrage rapide en 3 étapes** :
   - **Étape 1 (Importer des données cartographiques locales)** : accès direct à l'assistant glisser-déposer / zéro copie ; déposer un fichier directement sur la carte déclenche l'importation.
   - **Étape 2 (Explorer la carte et affiner les styles)** : ouverture immédiate de l'atelier cartographique interactif ou de l'atelier de styles.
   - **Étape 3 (Publier et diffuser)** : raccourci vers la console de débogage OGC et la synchronisation de cluster.
3. **Indicateurs clés d'exploitation (4 cartes symétriques)** : synthèse temps réel du nombre d'espaces de travail et d'entrepôts de données, des couches publiées et de la révision du catalogue (`rev`), du volume de la bibliothèque de styles ainsi que du taux de succès et de la capacité occupée du cache de tuiles intégré.
4. **Mes couches géospatiales & Points d'entrée de services standards (deux colonnes 50/50)** :
   - À gauche, la liste des couches actives récentes, ouvrables en un clic dans l'atelier cartographique.
   - À droite, les points d'entrée normalisés **WMS 1.3.0 / WFS 2.0.0 / WMTS 1.0.0 / OGC API Features** munis de boutons de copie directe pour QGIS, OpenLayers, MapLibre ou Leaflet.

---

## 2. Importation en un clic et enregistrement local zéro copie (`/import`)

![Assistant d'importation de données en un clic](/images/fr/03-import-wizard.webp)

### Formats de données pris en charge (pur Rust par défaut, sans GDAL)

| Catégorie | Formats supportés | Précisions techniques |
| :--- | :--- | :--- |
| **Fichiers vectoriels** | Shapefile (`.shp`/`.zip`), GeoPackage (`.gpkg`), GeoJSON (`.geojson`), FlatGeobuf (`.fgb`), GeoParquet (`.parquet`) | Déduction automatique du schéma attributaire, du type géométrique et du système de référence spatiale (incluant la détection d'encodage `.prj` / `.cpg`) |
| **Imagerie raster** | GeoTIFF / COG (`.tif`/`.tiff`), mosaïques d'images (*ImageMosaic*) | Supporte le RVB multibande, les MNT monobandes, les pyramides d'aperçus et les valeurs de transparence *NoData* |
| **Archives pré-tuilées** | PMTiles (`.pmtiles`), MBTiles (`.mbtiles`) | Diffusion directe sans nouveau rendu des tuiles vectorielles et raster |
| **Bases de données spatiales** | PostgreSQL / PostGIS | Connexion directe configurée depuis les entrepôts de données, avec requêtes en flux sur tables volumineuses et écriture transactionnelle WFS-T |

### Double mécanisme d'importation : poste de travail vs navigateur Web

- **Poste de travail (`gs-desktop`) — Enregistrement local zéro copie** : lors du glisser-déposer ou de la sélection de fichiers GeoTIFF ou GeoPackage locaux de plusieurs gigaoctets, Tauri transmet directement le chemin natif pour enregistrer la source sur place, **sans duplication ni doublement de l'espace disque**, pour une publication quasi instantanée.
- **Navigateur Web — Téléversement par fragments avec reprise** : s'appuie sur `/api/v1/import/uploads` avec envoi fragmenté et vérification SHA-256, décompression automatique des archives ZIP Shapefile, création de l'entrepôt, calcul de l'emprise et publication de la couche en une seule opération.
