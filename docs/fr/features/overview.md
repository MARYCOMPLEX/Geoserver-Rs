# Vue d'ensemble fonctionnelle et galerie d'écran

Ce chapitre présente l'ensemble des 22 modules fonctionnels de GeoServer-RS Studio (en thèmes sombre et clair) à travers **25 captures d'écran haute définition réalisées sur un moteur géospatial `gs-server` en pur Rust en fonctionnement réel**. L'ensemble des espaces de travail, entrepôts de données, 24 couches vectorielles et raster, 4 groupes de couches composites, 27 styles SLD et 13 règles de contrôle d'accès spatial visibles sur ces captures provient d'une instance `gs-server` authentique, **sans données simulées ni requêtes CDN externes**.

---

## Carte de navigation des modules

| Catégorie | Pages principales | Points forts fonctionnels | Guides illustrés |
| :--- | :--- | :--- | :--- |
| **Espace de travail** | Accueil guidé, Importation de données | Assistant en 3 étapes, enregistrement zéro copie par glisser-déposer, copie en un clic des URL OGC, thèmes clair et sombre | [Voir les détails](/fr/features/dashboard-and-import) |
| **Cartographie et styles** | Atelier cartographique, Atelier de styles | Superposition multi-couches temps réel, mode rideau, interrogation au pixel près, conversion bidirectionnelle SLD et MapLibre, assistant gradué | [Atelier cartographique](/fr/features/map-studio) · [Atelier de styles](/fr/features/style-studio) |
| **Catalogue géospatial** | Espaces de travail, Entrepôts, Couches, Groupes de couches, Icônes et polices | Gestion unifiée vectoriel/raster/tuiles, détection automatique de CRS, calcul d'emprise, groupes composites, symboles et polices hors ligne | [Voir les détails](/fr/features/catalog-management) |
| **Tuiles et exploitation** | Cache de tuiles, Tâches d'arrière-plan | Cache multiniveau L1/L2, métatuiles 3×3, gestion des jeux de grilles (*GridSets*), pré-génération (*Seed*) / purge (*Truncate*) avec journaux temps réel | [Voir les détails](/fr/features/tile-cache-and-tasks) |
| **Synchronisation et migration** | Synchronisation de cluster, Migration, Instantanés | Synchro incrémentale Diff/Apply du poste local vers le cluster distant, migration Java `data_dir` en un clic, instantanés YAML GitOps | [Voir les détails](/fr/features/cluster-sync-and-snapshots) |
| **Débogage protocolaire** | Console de débogage OGC | Construction interactive de requêtes WMS / WFS / WCS / WMTS / OGC API avec aperçu immédiat d'images et réponses GeoJSON/XML | [Voir les détails](/fr/features/ogc-protocols) |
| **Sécurité et gouvernance** | Contrôle d'accès spatial ACL, Centre de sécurité | Utilisateurs/rôles/clés API RBAC, clôture polygonale et filtrage CQL2 par ligne, simulateur de règles, journaux d'audit | [Voir les détails](/fr/features/security-and-acl) |
| **Observabilité et réglages** | Services OGC, Paramètres système, Observabilité, À propos, Connexion | Activation et quotas fins par protocole, métriques Prometheus, réglage à chaud du niveau de journalisation, connexion bimodale | [Voir les détails](/fr/features/observability-and-settings) |

---

## Conception double thème clair et sombre

GeoServer-RS Studio intègre deux systèmes complets de jetons visuels — **Obsidienne Sombre (`Obsidian Dark #080C12`)** et **Jour à haut contraste (`WCAG AA Daylight #F3F5F8`)** — accompagnés de polices variables open source hors ligne (`Inter Variable`, `Noto Sans SC Variable` et `JetBrains Mono Variable`), commutables instantanément sans scintillement depuis la barre supérieure :

<div class="gs-shot-grid">
  <div class="gs-shot-card">
    <img src="/images/fr/01-dashboard-dark.webp" alt="Tableau de bord d'accueil en thème sombre" />
    <div class="gs-shot-caption">Thème sombre Obsidienne (confort visuel lors des sessions de cartographie prolongées)</div>
  </div>
  <div class="gs-shot-card">
    <img src="/images/fr/02-dashboard-light.webp" alt="Tableau de bord d'accueil en thème clair" />
    <div class="gs-shot-caption">Thème clair WCAG AA (lisibilité optimale en environnement lumineux)</div>
  </div>
</div>

---

## Raccourcis et capacités globales de l'interface

- **Palette de commandes globale (`Ctrl + K` / `Cmd + K`)** : depuis n'importe quelle page, recherchez par correspondance floue l'ensemble des couches, styles, espaces de travail et vues applicatives pour y accéder immédiatement.
- **Sélecteur d'instance supérieur** : sur le poste de travail, basculez en un clic entre le **moteur local embarqué** et un nombre illimité d'**instances `gs-server` distantes** (préproduction ou production).
- **Barre d'état temps réel en pied de page** : affiche en permanence l'état de connexion du moteur, le numéro de révision du catalogue (`rev`), le CRS courant, les coordonnées curseur, le niveau de zoom et l'accès en un clic à la **console de diagnostic temps réel**.
