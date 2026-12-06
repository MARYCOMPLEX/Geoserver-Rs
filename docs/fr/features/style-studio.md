# Atelier de styles cartographiques

L'**Atelier de styles (*Style Studio*)** met fin à l'édition manuelle d'interminables fichiers XML à l'aveugle : il réunit dans un même espace un **assistant visuel de classification graduée, un éditeur de code professionnel Monaco, la conversion bidirectionnelle entre SLD et MapLibre avec diagnostic structuré, l'aperçu temps réel par le moteur serveur faisant autorité et la gestion complète des versions avec retour arrière**.

---

## Captures d'écran réelles (thèmes sombre et clair)

### Capture d'écran en thème sombre

![Atelier de styles cartographiques en thème sombre](/images/fr/06-style-studio-dark.webp)

### Capture d'écran en thème clair

![Atelier de styles cartographiques en thème clair](/images/fr/07-style-studio-light.webp)

---

## Fonctionnalités principales

1. **Noyau unifié `StyleIR` et prise en charge native double format** :
   - Prend en charge nativement **OGC SLD 1.0 / Symbology Encoding 1.1 (XML)** ainsi que **MapLibre Style Specification v8 (JSON)**.
   - Lors de l'édition et de l'enregistrement, **le texte source original et les commentaires sont intégralement préservés**, tandis que le serveur compile instantanément une représentation interne fortement typée `StyleIR` pour un rendu rapide via `gs-render`.
2. **Conversion bidirectionnelle SLD et MapLibre en un clic avec rapport de diagnostic** :
   - Convertissez instantanément un style entre SLD XML et MapLibre JSON depuis la barre d'outils.
   - Applique strictement la convention de pixel OGC de 0,28 mm pour la correspondance entre `ScaleDenominator` et `Zoom` et produit un **rapport de conversion (*Conversion Report*)** détaillant pour chaque règle son statut : `Exact` (conversion fidèle), `Approximated` (correspondance approchée) ou `Unsupported` (pris en charge uniquement côté serveur).
3. **Formulaires visuels et assistant de classification graduée** :
   - Ajustez sans mémoriser la syntaxe XML la couleur de remplissage, l'épaisseur de contour, les tirets, la taille des symboles ponctuels, la police et le halo des étiquettes, ainsi que les palettes colorimétriques (*ColorMap*) des MNT raster.
   - Calcule automatiquement des classes par intervalles égaux ou quantiles sur un attribut numérique (population, surface, altitude) afin de générer les règles de symbologie correspondantes.
4. **Éditeur de code Monaco 100 % hors ligne intégré** :
   - Embarque localement Monaco Editor (avec workers XML/JSON/CQL2 hors ligne) et la police à ligatures `JetBrains Mono Variable`, avec enregistrement par raccourci `Ctrl+S`, coloration syntaxique et **signalement en ligne des erreurs** issues du validateur `gs-style`.
5. **Aperçu serveur temps réel et restauration de versions** :
   - Le volet d'aperçu droit peut être relié à n'importe quelle couche réelle afin de rafraîchir immédiatement le rendu et la légende via `/api/v1/styles/preview` et `GetLegendGraphic`.
   - Chaque enregistrement conserve un instantané immuable du style, permettant de comparer les différences et de revenir à toute version antérieure en un clic.

> Pour la spécification détaillée de compatibilité règle par règle entre SLD/SE et MapLibre, consultez la [référence de compatibilité des styles (EN)](/STYLE_COMPATIBILITY).
