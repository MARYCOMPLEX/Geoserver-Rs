# Synchronisation de cluster, migration et instantanés de configuration

GeoServer-RS intègre trois outils d'exploitation couvrant l'intégralité du cycle de vie des catalogues géospatiaux d'entreprise : **migration d'un système historique, conception cartographique locale, publication sur cluster de production et reprise GitOps**.

---

## 1. Synchronisation de cluster et d'instances distantes (`/sync`)

![Capture d'écran de la synchronisation de cluster et d'instances distantes](/images/fr/15-sync.webp)

- **Calcul déclaratif des écarts (*Diff*)** : après sélection d'une instance `gs-server` distante depuis le poste de travail ou un nœud de contrôle, le moteur calcule automatiquement les différences structurées (ajout, modification, suppression, conflit) sur les espaces de travail, entrepôts de données, couches, groupes de couches, styles et règles ACL.
- **Protection par verrouillage optimiste et publication atomique** : s'appuie sur le numéro de révision du catalogue et les en-têtes `ETag` pour détecter toute modification concurrente côté distant et éviter les écrasements accidentels en production ; après validation, un `Apply` incrémental en un clic applique les changements tout en conservant un historique complet de synchronisation à des fins d'audit.

---

## 2. Assistant de migration depuis GeoServer Java (`/migration`)

![Capture d'écran de l'assistant de migration depuis GeoServer Java](/images/fr/16-migration.webp)

- **Analyse automatisée du répertoire `data_dir`** : analyse en salle blanche les espaces de travail, espaces de noms, entrepôts vectoriels et raster, couches, groupes de couches, styles SLD, règles de sécurité et configurations GWC d'une installation GeoServer Java.
- **Pré-vérification sécurisée avant écriture** :
  - Cochez le mode **Pré-vérification (*Dry-Run*)** pour examiner visuellement l'inventaire des entités à importer, les règles de réécriture de chemins (`OLD_PREFIX=NEW_PREFIX`) et le détail diagnostique des éléments approximés ou non pris en charge.
  - Lancez ensuite l'importation effective en un clic sans écrire de scripts ad hoc.

---

## 3. Instantanés de configuration et retour arrière GitOps (`/snapshots`)

![Capture d'écran des instantanés de configuration et retour arrière GitOps](/images/fr/17-snapshots.webp)

- **Instantanés déclaratifs lisibles** : exportez en un clic l'ensemble du catalogue géospatial (espaces de travail, définitions d'entrepôts, couches, groupes de couches, styles et paramètres de services) sous forme de fichier **YAML ou JSON** ordonné de manière déterministe, prêt pour le versionnement Git, la revue de code et la traçabilité des changements.
- **Assainissement des secrets et politiques d'importation souples** : les secrets en clair sont automatiquement omis lors de l'exportation ; à la restauration ou au déploiement sur un nouvel environnement, choisissez la stratégie `Skip` (ignorer l'existant), `Overwrite` (remplacer) ou `Fail` (interrompre en cas de conflit) pour reconstruire un catalogue complet en quelques secondes.
