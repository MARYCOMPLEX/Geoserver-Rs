# Journal des modifications

Cette page recense les évolutions fonctionnelles majeures, mises à niveau d'architecture et correctifs de sécurité de chaque version officielle de GeoServer-RS (conformément au format [Keep a Changelog](https://keepachangelog.com/fr/1.1.0/)).

---

## `v0.1.0` — 2026-12-06 (Première version complète d'aperçu open source)

### Noyau géospatial serveur (`gs-server` et 16 crates)
- **Noyau géospatial en pur Rust** : implémentation complète de `gs-kernel`, `gs-geo`, `gs-crs`, `gs-cql2`, `gs-catalog`, `gs-security`, `gs-store-api`, `gs-stores`, `gs-style`, `gs-render`, `gs-tilecache`, `gs-ows`, `gs-ogcapi`, `gs-admin-api` et `gs-migrator`, sans JVM ni bibliothèque dynamique externe par défaut.
- **Pile protocolaire OGC complète** : prise en charge de WMS 1.1.1/1.3.0, WFS 1.1/2.0 (avec écriture transactionnelle WFS-T), WMTS 1.0/XYZ/TMS/TileJSON, WCS 2.0.1 et OGC API modernes (Features, Tiles, Maps, Styles, Coverages et Processes).
- **Cache de tuiles intégré et haute concurrence** : mise en œuvre de `gs-tilecache` (mémoire L1 `moka` + persistance L2 disque/MBTiles/S3, métatuiles 3×3 avec *Singleflight*, invalidation automatique après WFS-T) et lectures de catalogue sans verrou via `ArcSwap<CatalogSnapshot>`.
- **Sécurité et contrôle d'accès spatial ACL** : mots de passe Argon2id, chaîne d'authentification JWT / clé API / Basic / OIDC, contrôle d'accès spatial en flux (filtrage CQL2 par ligne, liste blanche de colonnes, découpage polygonal) et journalisation d'audit intégrale.
- **Validation de migration** : essais complets sur le jeu de données de référence `data/release` de GeoServer Java, confirmant la compatibilité des espaces de travail, entrepôts vectoriels et raster, groupes de couches, styles SLD et rendus OGC.

### Poste de travail bimodal et interface Studio 2.0 (`gs-desktop` et `ui/`)
- **Coquille bureautique native Tauri v2** : supervision du sous-processus dédié `gs-server --child`, négociation sécurisée par jeton sur `stdin`, enregistrement local zéro copie, résidence en barre d'état, rappel de fenêtre active et partage sécurisé sur réseau local.
- **Interface moderne Studio 2.0** : 22 vues fonctionnelles conçues sur mesure avec thèmes **Obsidienne Sombre** et **Jour WCAG AA**, accueil guidé en 3 étapes, barre latérale structurée de 236 px, palette de commandes globale (`Ctrl+K`) et console de diagnostic en pied de page.
- **Polices variables open source 100 % hors ligne** : intégration locale de `Inter Variable` (avec axe de taille optique `opsz`), `Noto Sans SC Variable` et `JetBrains Mono Variable` (toutes sous licence SIL OFL 1.1), certifiée zéro lien externe par audit CI.
- **Gestion résiliente des erreurs** : filtrage des pages HTML brutes de passerelle non-JSON et déduplication des notifications Toast par type d'erreur afin d'éviter la saturation visuelle lors d'un redémarrage ou d'une indisponibilité du serveur.

### Documentation et ingénierie open source
- Mise en place du site de documentation statique officiel basé sur **VitePress** (`docs/`) et du flux de déploiement automatique **GitHub Pages** (`.github/workflows/docs.yml`), accompagné de 25 captures d'écran haute définition et d'une documentation multilingue.
