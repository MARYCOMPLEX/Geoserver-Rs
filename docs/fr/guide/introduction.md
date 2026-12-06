# Présentation du projet et avantages clés

**GeoServer-RS** est un serveur de données géospatiales open source de nouvelle génération et un poste de travail SIG bimodal, **implémenté de zéro en salle blanche (*clean-room*) en pur Rust**. Conçu aussi bien pour les clusters cloud natifs modernes que pour les réseaux isolés hors ligne des administrations et entreprises, il implémente intégralement les protocoles OGC classiques et la nouvelle famille de spécifications OGC API, tout en offrant un environnement visuel moderne, accessible et doté de thèmes clair et sombre : **GeoServer-RS Studio**.

> [!NOTE] Déclaration de salle blanche et licence open source
> GeoServer-RS est une implémentation en salle blanche (*clean-room*) développée de manière entièrement indépendante à partir des spécifications publiques de l'OGC. Ce projet n'a **aucune affiliation, dérivation ni réutilisation de code** avec le projet officiel OSGeo Java GeoServer (GPL-2.0). Il est distribué sous double licence commerciale favorable **Apache-2.0 OR MIT** ; consultez les règles de conformité détaillées dans la [politique de développement en salle blanche (EN)](/CLEAN_ROOM_POLICY).

---

## Pourquoi choisir GeoServer-RS ?

Les serveurs SIG historiques basés sur Java souffrent de limitations structurelles bien connues : empreinte mémoire élevée, temps de démarrage à froid importants, complexité de déploiement hors ligne, cohérence multi-nœuds délicate et ergonomie datée sur poste de travail. GeoServer-RS résout ces défis d'ingénierie par une refonte architecturale de fond en comble :

| Critère de comparaison | Serveur SIG Java traditionnel | GeoServer-RS (pur Rust) |
| :--- | :--- | :--- |
| **Exécution et dépendances** | Requiert JDK, Tomcat, JAI et bibliothèques dynamiques externes | **Compilation statique en binaire unique** : par défaut zéro JVM et zéro bibliothèque dynamique GDAL/PROJ externe (option `gdal-ext` activable au besoin) |
| **Démarrage et mémoire** | Démarrage à froid de 10 à 30 s ; 1 à 2 Go de tas mémoire au repos | **Démarrage à froid en quelques millisecondes**, quelques dizaines de Mo au repos, aucune pause GC |
| **Déploiement hors ligne** | Nécessite souvent des extensions tierces et des ressources frontales externes | **100 % embarqué hors ligne** (UI, MapLibre, Monaco, polices open source, registre EPSG, fonds de carte) avec audit CI garantissant zéro URL externe |
| **Modes d'utilisation** | Interface d'administration Web uniquement | **Double mode : poste de travail natif (`gs-desktop`) + serveur autonome (`gs-server`)**, édition locale puis synchronisation en un clic vers le cluster de production |
| **Catalogue et concurrence** | Fichiers XML dispersés sur disque et verrou de configuration global | **SQLite WAL / PostgreSQL** + lectures atomiques sans verrou via `ArcSwap<CatalogSnapshot>`, synchronisation de cluster temps réel par `LISTEN/NOTIFY` |
| **Ingénierie des styles** | Édition manuelle de XML SLD dans des formulaires texte | Noyau unifié `StyleIR`, **assistant de classification graduée, conversion bidirectionnelle SLD et MapLibre, rapport de diagnostic, aperçu serveur faisant autorité et retour arrière par version** |
| **Sécurité spatiale** | Requiert l'installation séparée de l'extension GeoFence | **Contrôle d'accès spatial natif dans le noyau**, filtrage CQL2 par ligne, liste blanche d'attributs et découpage par clôture polygonale appliqués uniformément à WMS/WFS/WMTS/WCS/OGC API |
| **Licence open source** | GPL-2.0 (effet copyleft fort) | **Double licence Apache-2.0 / MIT** (favorable à l'intégration commerciale et aux développements dérivés) |

---

## Panorama de la pile technique

- **Serveur asynchrone et plan de contrôle** : `tokio`, `axum`, `tower`, `rustls` (rechargement à chaud natif des certificats HTTPS), OpenAPI 3.1 et documentation interactive hors ligne Scalar.
- **Moteur géospatial en pur Rust** : `geo`, `i_overlay` (découpage polygonal et opérations booléennes haute performance), `rstar` (indexation spatiale R-Tree et évitement de collisions d'étiquettes), `proj4rs` (reprojection EPSG et CGCS2000 intégrée).
- **Rendu vectoriel et raster** : `tiny-skia` (rendu vectoriel anticrénelé), `cosmic-text` (mise en page typographique multilingue et étiquetage curviligne), lecteurs natifs GeoTIFF/COG, Shapefile, GeoPackage, FlatGeobuf, GeoParquet, PostGIS, PMTiles et MBTiles.
- **Moteur de cache de tuiles intégré (`gs-tilecache`)** : fusion de métatuiles 3×3 avec protection *Singleflight* anti-ruée, cache L1 en mémoire `moka` et stockage L2 sur disque local, MBTiles ou stockage objet S3 (`object_store`), invalidation automatique après écriture WFS-T.
- **Coquille bureautique et interface Studio** : application bureautique native Tauri v2 (supervisant un sous-processus `gs-server` isolé) + React 19 + Tailwind CSS v4 + MapLibre GL JS + Monaco Editor + polices variables open source hors ligne (`Inter Variable`, `Noto Sans SC Variable` et `JetBrains Mono Variable`).

---

## Pour aller plus loin

- Prêt à démarrer et publier votre première couche en 5 minutes ? Consultez le guide [Démarrage rapide en 5 minutes](/fr/guide/quick-start).
- Vous souhaitez découvrir en images les 22 modules fonctionnels du logiciel ? Parcourez la [Galerie fonctionnelle complète](/fr/features/overview).
- Besoin de choisir entre le poste de travail et le serveur ou d'articuler les deux ? Lisez [Architecture bimodale : poste de travail vs serveur](/fr/guide/desktop-vs-server).
- Vous préparez une migration depuis GeoServer Java ? Suivez le guide [Migration depuis GeoServer Java](/fr/guide/migration).
