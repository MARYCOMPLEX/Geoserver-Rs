# Foire aux questions (FAQ) et dépannage

## Installation et démarrage

### Q1 : Faut-il installer Java, GDAL ou PROJ avant d'exécuter GeoServer-RS ?
**Non.** La compilation par défaut produit un binaire unique statique 100 % pur Rust embarquant `geo`, `i_overlay`, `proj4rs` (avec registre EPSG/CGCS2000 hors ligne), `tiny-skia`, `cosmic-text` et SQLite. L'activation optionnelle de l'adaptateur GDAL via `--features gdal-ext` n'est nécessaire que si vous devez lire des formats propriétaires rares de télédétection ou de CAO.

### Q2 : Que faire si j'ai oublié de noter le mot de passe administrateur aléatoire au premier démarrage de `gs-server` ?
Exécutez la commande CLI suivante pour régénérer en toute sécurité ou réinitialiser par variable d'environnement le mot de passe du compte `admin` (stocké sous forme de hachage Argon2id) :

```bash
gs-server user reset-admin --data-dir ./data_dir --username admin
```

### Q3 : Sous Windows, pourquoi un double-clic sur `gs-desktop.exe` n'ouvre-t-il pas une nouvelle fenêtre ?
GeoServer-RS Desktop applique un verrou d'instance unique afin de protéger l'intégrité du catalogue. Si vous avez précédemment fermé la fenêtre alors que l'option « maintenir en arrière-plan dans la barre d'état » était activée, un double-clic sur `gs-desktop.exe` réveille et met au premier plan la fenêtre existante ; vous pouvez aussi faire un clic droit sur l'icône de la barre d'état pour choisir **« Ouvrir le poste de travail »** ou **« Quitter »**.

---

## Rendu cartographique et styles

### Q4 : Pourquoi une requête WMS 1.3.0 en `EPSG:4326` produit-elle une carte décalée ou vide ?
Conformément à la spécification officielle OGC WMS 1.3.0, le paramètre `BBOX` en `EPSG:4326` suit strictement l'ordre **latitude en premier (`ymin,xmin,ymax,xmax`)**, tandis que WMS 1.1.1 et `CRS:84` utilisent l'ordre **longitude en premier (`xmin,ymin,xmax,ymax`)**. GeoServer-RS applique rigoureusement la norme OGC ; si votre client attend la longitude en premier, utilisez `CRS=CRS:84` ou `VERSION=1.1.1`.

### Q5 : Le rendu d'étiquettes multilingues ou CJK dans un conteneur Linux hors ligne risque-t-il d'afficher des carrés vides (*tofu*) ?
**Non.** Le moteur embarque par défaut une police de secours compacte et indexe automatiquement les polices système de l'hôte ainsi que celles placées dans `<data_dir>/fonts/`. Vous pouvez également téléverser vos propres polices `.ttf`/`.otf` depuis la page **« Icônes et polices »** de Studio avec prise en compte immédiate.

### Q6 : Est-il normal de constater un léger écart de placement des étiquettes entre l'aperçu MapLibre et le rendu WMS serveur ?
**Oui, ce comportement est normal.** Dans le navigateur, MapLibre GL JS effectue un rendu WebGL rapide par SDF, alors que le serveur `gs-render` réalise un placement faisant autorité avec `tiny-skia`, `cosmic-text` et l'évitement de collisions spatiales `rstar`. Utilisez l'**aperçu serveur faisant autorité** ou le **mode rideau** dans l'atelier cartographique ou l'atelier de styles pour valider le rendu final de production.

---

## Sécurité et migration

### Q7 : Comment partager une carte en toute sécurité sur le réseau local depuis le poste de travail ?
Lorsque vous activez le **« Partage réseau local (LAN) »** depuis les **Paramètres système** ou la barre d'état, `gs-server` bascule son écoute sur `0.0.0.0` et **impose automatiquement l'authentification sur l'ensemble des points d'entrée**, empêchant tout accès anonyme non autorisé. Vous pouvez alors créer dans **« Utilisateurs et clés API »** des clés API dédiées pour vos collègues, assorties d'une portée minimale et d'une date d'expiration.

### Q8 : Après migration depuis GeoServer Java, faut-il modifier nos clients QGIS ou OpenLayers existants ?
Les chemins des services OGC (`/geoserver/wms`, `/geoserver/wfs`, `/geoserver/wcs`, `/geoserver/gwc/service/wmts` et services virtuels par espace de travail) restent compatibles, permettant une bascule quasi transparente des clients cartographiques. Seuls les scripts d'administration automatisés doivent migrer de l'ancienne API XML `/geoserver/rest/*` vers l'API JSON fortement typée `/api/v1/*`.
