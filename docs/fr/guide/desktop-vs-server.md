# Architecture bimodale : poste de travail vs serveur

L'une des caractéristiques d'ingénierie majeures de GeoServer-RS repose sur le principe suivant : **« un seul moteur géospatial en pur Rust, deux modes d'exécution complémentaires »**. Que vous prépariez vos cartes localement sur un ordinateur portable ou que vous exploitiez un cluster haute disponibilité en centre de données, le code de calcul géométrique, de compilation de styles, de rendu cartographique, de contrôle d'accès spatial et d'analyse des protocoles OGC est **réutilisé à 100 %**, éliminant définitivement les écarts de rendu entre le poste de conception et l'environnement de production.

---

## Comparaison des deux modes d'exécution

```text
┌────────────────────────────────────────────────────────────────────────────┐
│                     GeoServer-RS Studio (React 19 UI)                      │
│     Interface unifiée clair/sombre · 100 % hors ligne · Polices ouvertes   │
└───────────────────┬────────────────────────────────────┬───────────────────┘
                    │ Tauri IPC + 127.0.0.1 Éphémère     │ HTTP/HTTPS même origine
                    ▼                                    ▼
┌────────────────────────────────────┐   ┌────────────────────────────────────┐
│ Mode A : Poste de travail natif    │   │ Mode B : Serveur autonome / Cluster│
│ gs-desktop (Coquille Tauri v2)     │   │ gs-server (Binaire unique)         │
├────────────────────────────────────┤   ├────────────────────────────────────┤
│ • Supervise gs-server --child      │   │ • Linux / Windows / Kubernetes     │
│ • Jeton CSPRNG transmis via stdin  │   │ • Catalogue SQLite WAL / PostgreSQL│
│ • Enregistrement local zéro copie  │   │ • Synchro à chaud LISTEN/NOTIFY    │
│ • Barre d'état & partage LAN sûr   │   │ • Services systemd / Windows natifs│
│ • Export projet QGIS (.qgs) 1 clic │   │ • HTTPS rustls & Prometheus natifs │
└───────────────────┬────────────────┘   └───────────────────▲────────────────┘
                    │                                        │
                    └─── Protocole de synchro (/api/v1/sync/*) ──┘
                         Diff · Détection de conflits · Push incrémental
```

---

## Cas d'usage et critères de choix

| Critère | Poste de travail natif (`gs-desktop`) | Serveur autonome / Cluster (`gs-server`) |
| :--- | :--- | :--- |
| **Profils utilisateurs** | Cartographes SIG, analystes spatiaux / télédétection, développeurs d'intégration | Ingénieurs exploitation, architectes SIG, plateformes cartographiques d'entreprise |
| **Mode de lancement** | Double-clic sur l'exécutable, gestion automatique du sous-processus `gs-server` | CLI, `systemd`, service Windows, Docker ou Helm |
| **Importation de données** | Sélecteur de fichiers natif de l'OS et **enregistrement local zéro copie** | Téléversement Web par fragments avec reprise, répertoires montés, connexion directe PostGIS |
| **Politique de sécurité par défaut** | Écoute sur `127.0.0.1` (port éphémère) + jeton temporaire sur `stdin` ; authentification obligatoire si partage LAN activé | Authentification obligatoire par défaut (JWT / clé API / Basic / OIDC), rechargement à chaud des certificats TLS |
| **Résilience et mode sans échec** | Redémarrage à temporisation exponentielle, coupe-circuit et bascule en « mode sans échec lecture seule » | Isolation `systemd` et sondes Kubernetes Liveness/Readiness |
| **Gestion multi-instances** | Sélecteur d'instance en barre supérieure permettant de basculer instantanément entre le **moteur local** et plusieurs **clusters distants** | Instance unique ou réplicas sans état derrière un répartiteur de charge |

---

## Flux de travail recommandé en équipe : conception locale puis publication en cluster

1. **Itération rapide locale sans copie** : sur votre poste, utilisez `gs-desktop` pour référencer directement de volumineux fichiers Shapefile, GeoPackage ou GeoTIFF locaux. Affinez vos styles SLD / MapLibre en temps réel dans l'**Atelier de styles** et vérifiez le rendu serveur faisant autorité grâce à la comparaison par rideau.
2. **Ajout de la connexion au cluster distant** : ajoutez l'adresse et les identifiants de votre instance `gs-server` de préproduction ou de production via le sélecteur d'instance supérieur ou la page **Synchronisation de cluster** (en mode bureautique, les secrets sont chiffrés dans le trousseau natif du système d'exploitation).
3. **Prévisualisation des écarts et publication incrémentale** : lancez un `Diff` dans la page **Synchronisation de cluster** afin d'inspecter précisément les espaces de travail, couches et styles à créer, modifier ou supprimer. Après vérification de l'absence de conflit, exécutez un `Apply` atomique en un clic vers la production.
4. **Archivage par instantané et retour arrière rapide** : exportez un instantané déclaratif YAML/JSON depuis la page **Instantanés de configuration** et versionnez-le dans Git afin de disposer d'un audit GitOps complet et d'un retour arrière en quelques secondes.
