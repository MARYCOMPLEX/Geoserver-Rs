# Cache de tuiles et centre de tâches d'arrière-plan

GeoServer-RS intègre directement un moteur de cache de tuiles haute performance en pur Rust, **`gs-tilecache`**, offrant une accélération de tuilage à haut débit et une gouvernance complète des tâches asynchrones sans déployer d'instance GeoWebCache ni de cluster Redis séparé.

---

## 1. Gestion du cache de tuiles (`/tile-cache`)

![Capture d'écran de la gestion du cache de tuiles](/images/fr/13-tile-cache.webp)

### Caractéristiques principales

- **Architecture de cache à deux niveaux L1 + L2** :
  - **Cache mémoire L1 (données chaudes)** : basé sur `moka` (LRU/TinyLFU hautement concurrent), répondant en quelques microsecondes aux accès de tuiles fréquents.
  - **Stockage persistant L2** : compatible répertoire disque local, MBTiles ou stockage objet S3/MinIO via `object_store`.
- **Métatuiles 3×3 et protection *Singleflight* anti-ruée** :
  - Lors d'un défaut de cache, une métatuile unifiée 3×3 est rendue puis découpée, éliminant la troncature des étiquettes aux bordures de tuiles tout en empêchant la saturation CPU par rendu concurrent redondant d'une même zone.
- **Jeux de grilles (*GridSets*) intégrés** :
  - Inclut nativement `WebMercatorQuad` (`EPSG:3857`), `WorldCRS84Quad` (`EPSG:4326`) et la grille `CGCS2000` (`EPSG:4490`), avec prise en charge de jeux de grilles personnalisés.
- **Configuration par couche, pré-génération (*Seed*) et purge (*Truncate*) en un clic** :
  - Permet de définir par couche les formats mis en cache (PNG, JPEG, WebP, tuiles vectorielles MVT), la plage de niveaux de zoom et les filtres de paramètres, ainsi que de lancer en un clic une **pré-génération (*Seed*)** ou une **purge (*Truncate*)** ciblée ou totale.
  - Après toute transaction **WFS-T** (ajout, mise à jour ou suppression d'entités), le moteur invalide automatiquement les seules tuiles recoupant l'emprise géométrique modifiée.

---

## 2. Centre de tâches d'arrière-plan (`/tasks`)

![Capture d'écran du centre de tâches d'arrière-plan](/images/fr/14-tasks.webp)

- **Supervision asynchrone centralisée** : regroupe dans une vue unique toutes les tâches de pré-génération (*Seed*), de purge (*Truncate*), d'importation par lots, de migration depuis GeoServer Java et de restauration d'instantanés.
- **Suivi en temps réel et journaux d'exécution** : diffuse en continu via SSE (*Server-Sent Events*) le pourcentage d'avancement, le nombre de tuiles traitées, la durée écoulée et les journaux structurés, avec annulation sûre en un clic des tâches longues (annulation coopérative via `CancellationToken`, sans fuite de ressources).
