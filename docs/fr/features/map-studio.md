# Atelier cartographique interactif

L'**Atelier cartographique (*Map Studio*)** constitue un canevas interactif tout-en-un dédié à la vérification quotidienne des cartes, au contrôle de superposition multi-couches et à l'interrogation des attributs. Il combine la bibliothèque **MapLibre GL JS** embarquée hors ligne avec les tuiles **WMS / MVT** générées en temps réel par le moteur serveur `gs-render` en pur Rust, tirant parti de l'accélération matérielle GPU tout en basculant automatiquement sur le rendu serveur faisant autorité en l'absence de GPU.

---

## Captures d'écran réelles (thèmes sombre et clair)

### Capture d'écran en thème sombre

![Atelier cartographique interactif en thème sombre](/images/fr/04-map-studio-dark.webp)

### Capture d'écran en thème clair

![Atelier cartographique interactif en thème clair](/images/fr/05-map-studio-light.webp)

---

## Fonctionnalités principales

1. **Superposition multi-couches et contrôle d'affichage en temps réel** :
   - L'arborescence latérale gauche permet d'activer ou masquer toute couche vectorielle, raster ou groupe de couches publié, de modifier l'ordre d'empilement, d'ajuster le curseur d'opacité, de changer le style associé et de recadrer automatiquement la vue sur l'emprise de la couche (*Zoom to Layer*).
2. **Comparaison par rideau (*Swipe*) entre aperçu client et rendu serveur faisant autorité** :
   - Activez en un clic le mode écran partagé par rideau pour comparer côte à côte deux versions de styles d'une même couche ou confronter les tuiles vectorielles WebGL au rendu raster WMS faisant autorité produit par `tiny-skia`, garantissant une fidélité au pixel près avant la mise en production.
3. **Interrogation d'entités au pixel près (`GetFeatureInfo`)** :
   - Cliquez sur n'importe quel objet du canevas pour déclencher une requête OGC WMS `GetFeatureInfo` (le serveur adapte automatiquement le rayon de tolérance selon la taille des symboles actifs et gère aussi bien les entités vectorielles que l'échantillonnage des valeurs de bandes raster) et consulter la table attributaire structurée dans le panneau latéral droit.
4. **Filtrage dynamique CQL2 en temps réel** :
   - Filtrez instantanément les entités affichées sans altérer les données source ni créer de nouvelle couche, en saisissant une expression standard `CQL2` (telle que `PERSONS > 5000000` ou un prédicat spatial `S_INTERSECTS(...)`).
5. **Bandeau HUD géospatial flottant et partage rapide** :
   - Affiche en direct le système de référence de coordonnées courant (ex. `EPSG:3857`, `EPSG:4326`), les coordonnées curseur, le dénominateur d'échelle OGC normalisé et le niveau de zoom.
   - Permet de copier en un clic les URL WMS, WMTS, XYZ ou TileJSON correspondant à la vue courante, ou d'exporter un fichier de projet natif **QGIS (`.qgs`)** ouvrable directement dans QGIS.
