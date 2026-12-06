# Migration depuis GeoServer Java

GeoServer-RS conserve une forte cohérence avec GeoServer Java sur le plan des **concepts métier du catalogue** (*Workspace*, *Store*, *Layer*, *LayerGroup*, *Style*) ainsi que des **chemins de points d'entrée OGC** (`/geoserver/wms`, `/geoserver/wfs`, `/geoserver/wcs`, `/geoserver/gwc/service/wmts` et services virtuels par espace de travail). Les applications clientes existantes (**QGIS, OpenLayers, MapLibre, Leaflet, Cesium, ArcGIS**) basculent généralement sans modification de code.

En complément, GeoServer-RS intègre un moteur de migration automatique développé en salle blanche, **`gs-migrator`**, utilisable aussi bien en ligne de commande pour les migrations par lots que via l'**Assistant de migration graphique** dans Studio.

---

## Méthodologie de migration en quatre étapes

### Étape 1 : Pré-vérification en lecture seule (*Dry-Run*)

Il est vivement recommandé de commencer par exécuter l'option `--dry-run` afin de produire un rapport structuré de diagnostic validant les correspondances de chemins, les conversions de styles et les avertissements éventuels, sans aucune écriture dans le catalogue cible :

```bash
gs-server migrate-geoserver \
  --from /srv/legacy-geoserver/data_dir \
  --data-dir /var/lib/geoserver/data_dir \
  --remap-path "/old/gis=/srv/gis-data" \
  --dry-run
```

### Étape 2 : Réécriture des chemins et migration sécurisée des secrets

- **Réécriture des chemins de fichiers** : utilisez `--remap-path "ancien_préfixe=nouveau_préfixe"` (répétable autant de fois que nécessaire) pour adapter automatiquement les chemins absolus présents dans les anciens fichiers `datastore.xml` et `coveragestore.xml`.
- **Mots de passe chiffrés des entrepôts de données** : si l'ancien `data_dir` utilise un magasin de clés JCEKS pour chiffrer les mots de passe de bases de données telles que PostGIS, indiquez via `--master-password-env LEGACY_MASTER_PW` le nom de la variable d'environnement contenant le mot de passe maître (évitant toute trace en clair dans l'historique du shell). Le moteur déchiffre automatiquement ces secrets puis les rechiffre immédiatement en base à l'aide de la clé maîtresse **AES-256-GCM** de GeoServer-RS.
- **Mise à niveau transparente des mots de passe utilisateurs** : les anciens hachages importés sont marqués comme hérités et automatiquement convertis en **Argon2id** dès la première connexion réussie de chaque utilisateur sur GeoServer-RS.

### Étape 3 : Exécution de la migration effective (CLI ou assistant Studio)

En ligne de commande :

```bash
export LEGACY_MASTER_PW="<legacy-master-password>"
gs-server migrate-geoserver \
  --from /srv/legacy-geoserver/data_dir \
  --data-dir /var/lib/geoserver/data_dir \
  --remap-path "/old/gis=/srv/gis-data" \
  --master-password-env LEGACY_MASTER_PW
```

Vous pouvez également ouvrir la page **« Migration »** dans le poste de travail ou Web Studio, sélectionner le répertoire source, configurer les règles de réécriture de chemins et lancer l'importation en un clic avec décompte en temps réel des espaces de travail, entrepôts de données, couches, groupes de couches et styles importés (voir [Synchronisation de cluster, migration et instantanés](/fr/features/cluster-sync-and-snapshots)).

### Étape 4 : Vérification du rendu et bascule du trafic

1. Examinez chaque entrée `EXACT`, `APPROXIMATED` ou `UNSUPPORTED` du fichier `migration-report.json` (par exemple les détails relatifs aux styles CSS/YSLD ou aux modèles FreeMarker).
2. Vérifiez vos couches et groupes de couches critiques dans l'**Atelier cartographique** : système de coordonnées, emprise spatiale, étiquetage et fidélité des styles.
3. Une fois la validation achevée, basculez votre proxy inverse ou votre enregistrement DNS vers GeoServer-RS.

---

## Choix d'architecture délibérés (à anticiper avant bascule)

Afin de préserver un code concis, fortement typé et sécurisé par conception, GeoServer-RS n'imite pas à l'identique deux aspects historiques de GeoServer Java :

1. **API REST du plan de contrôle** : l'ancienne interface XML `/geoserver/rest/*` n'est pas émulée ; elle est remplacée par une nouvelle API d'administration JSON fortement typée **OpenAPI 3.1 `/api/v1/*`**, soumise à une authentification obligatoire, dotée d'un contrôle de concurrence optimiste `ETag` / `If-Match` et de réponses d'erreur normalisées RFC 7807. Le tableau de correspondance complet figure dans le [guide d'ingénierie de migration (EN)](/MIGRATION_GUIDE).
2. **Protocoles hérités obsolètes** : les anciens protocoles **CSW 2.0.2**, **XML WPS 1.0/2.0** et **WCS 1.0/1.1** ne sont pas implémentés ; utilisez leurs équivalents modernes : **OGC API Processes** et **WCS 2.0.1 / OGC API Coverages**.
