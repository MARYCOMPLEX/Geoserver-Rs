# Démarrage rapide en 5 minutes

Que vous souhaitiez exécuter un **poste de travail SIG bureautique** sur votre ordinateur personnel ou déployer un **serveur de données géospatiales sans interface graphique** sur Linux ou Windows, vous pouvez installer GeoServer-RS et publier votre premier service cartographique OGC standard en moins de 5 minutes.

---

## Option 1 : Exécuter le poste de travail bureautique natif (`gs-desktop`)

Idéal pour les cartographes SIG, les analystes de données géospatiales et la mise au point locale. Un simple double-clic lance l'application et supervise automatiquement le moteur géospatial embarqué `gs-server` en pur Rust, **sans configuration manuelle de compte, de mot de passe ou de port**.

### Compilation et exécution depuis les sources

Prérequis :
- **Rust** `1.85+` (le dépôt inclut déjà le fichier `.cargo/config.toml`)
- **Node.js** `20+` et **pnpm** `9+`

```bash
# 1. Cloner le dépôt
git clone https://github.com/MARYCOMPLEX/Geoserver-Rs.git
cd Geoserver-Rs

# 2. Compiler les ressources frontales 100 % hors ligne et vérifier l'absence de liens externes
pnpm --dir ui install
pnpm --dir ui run verify

# 3. Compiler le moteur géospatial en pur Rust
cargo build --release -p gs-server

# 4. Compiler le poste de travail natif Tauri v2
cargo build --release -p gs-desktop --features "tauri-app,tauri/custom-protocol"
```

> [!TIP] Empaquetage du moteur sidecar intégré
> Lors de la compilation de `gs-desktop`, Tauri vérifie la présence de `apps/gs-desktop/binaries/gs-server-<target-triple>[.exe]`. En développement, copiez simplement le binaire `gs-server` fraîchement compilé vers ce chemin pour l'embarquer automatiquement dans l'application bureautique.

Une fois le poste de travail lancé, l'écran principal s'ouvre directement sur le **tableau de bord d'accueil guidé** afin de publier vos données locales en 3 étapes :

1. Cliquez sur **« Importer des données »** et glissez-déposez vos fichiers `.shp`, `.gpkg`, `.tif`, `.geojson` ou `.fgb` (le mode bureautique prend en charge l'**enregistrement local zéro copie**, permettant de publier des images volumineuses en quelques millisecondes).
2. Ouvrez l'**Atelier cartographique** pour explorer le rendu temps réel, ajuster l'empilement des couches, comparer en mode rideau et interroger les entités par clic.
3. Ajustez la sémiologie dans l'**Atelier de styles** ou exportez les styles au format standard SLD / MapLibre JSON, puis copiez en un clic les URL **WMS / WFS / WMTS / OGC API** depuis l'accueil pour les connecter à QGIS, OpenLayers ou MapLibre.

---

## Option 2 : Exécuter le serveur autonome binaire unique (`gs-server`)

Adapté aux déploiements sur serveur, aux conteneurs Docker, aux clusters en réseau privé et à l'automatisation CI/CD.

```bash
# Démarrer le moteur complet avec Web Studio et les services OGC intégrés
./gs-server serve \
  --data-dir ./data_dir \
  --bind 0.0.0.0:8080
```

Lors du premier démarrage, le moteur initialise automatiquement le répertoire `data_dir` (base de catalogue SQLite WAL et clé maîtresse AES-256-GCM) et affiche sur la sortie d'erreur standard (`stderr`) un mot de passe administrateur initial aléatoire à usage unique :

```text
=========================================================================
 GeoServer-RS First-Boot Administrator Account Initialized
   Username : admin
   Password : <mot de passe aléatoire robuste à usage unique>
   Note     : Store this password securely; it is hashed with Argon2id
=========================================================================
```

Une fois le serveur démarré, les points d'entrée suivants sont immédiatement disponibles :

| Adresse d'accès | Description |
| :--- | :--- |
| `http://127.0.0.1:8080/` | Interface Web d'administration et de cartographie hors ligne **GeoServer-RS Studio** |
| `http://127.0.0.1:8080/api/v1/docs` | Documentation interactive hors ligne **OpenAPI 3.1 (Scalar)** |
| `http://127.0.0.1:8080/geoserver/wms?SERVICE=WMS&REQUEST=GetCapabilities` | Document de capacités OGC WMS |
| `http://127.0.0.1:8080/geoserver/ogc/features/v1` | Point d'entrée moderne OGC API Features |
| `http://127.0.0.1:8080/healthz` & `/metrics` | Sondes de santé et métriques Prometheus |

---

## Option 3 : Déploiement en une commande avec Docker

Le dépôt fournit un `Dockerfile` multi-étapes prêt pour la production ainsi que des modèles Compose complets (dans `deploy/docker/`) :

```bash
cd deploy/docker
docker compose up -d
```

En production, il est recommandé d'utiliser PostgreSQL comme base de catalogue afin d'assurer une mise à l'échelle horizontale sans état sur plusieurs réplicas, conjointement avec le Helm Chart (`deploy/helm/`) pour Kubernetes. Voir [Déploiement en production et hors ligne](/fr/reference/deployment).

---

## Tester rapidement avec les jeux de données d'exemple intégrés

Les répertoires `assets/sample_data/` et `assets/sample_styles/` fournissent des données d'exemple 100 % open source en salle blanche pour évaluer immédiatement la plateforme :

- **Données vectorielles** : `provinces.geojson`, `cities.geojson`, `roads.geojson`, `sample_geodata.gpkg`, `sample_cities.shp`, `sample_provinces.shp`
- **Données raster** : `sample_dem.tif` (MNT altimétrique monobande), `sample_rgb.tif` (imagerie satellitaire tribande RVB)
- **Styles cartographiques** : plusieurs jeux d'exemples conformes SLD 1.0, SE 1.1 et MapLibre v8 JSON

Glissez-déposez simplement l'un de ces fichiers dans la page **Importer et publier des données** pour visualiser le rendu cartographique dans l'atelier en moins de 10 secondes.
