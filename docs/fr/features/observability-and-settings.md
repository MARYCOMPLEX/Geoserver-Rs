# Configuration des services, observabilité et authentification

Au-delà de l'orchestration des données géospatiales et de la cartographie, GeoServer-RS Studio intègre une console d'exploitation complète de niveau production couvrant la gouvernance par protocole, l'observabilité temps réel, l'autodiagnostic hors ligne et l'authentification multi-instances.

---

## 1. Activation et paramétrage global des services OGC (`/services`)

![Capture d'écran de la configuration des services OGC](/images/fr/21-services.webp)

- **Gouvernance granulaire par protocole** : activez ou désactivez indépendamment **WMS, WFS, WMTS, WCS et OGC API** (un service désactivé renvoie immédiatement `404 / ServiceDisabled`, réduisant la surface d'exposition).
- **Quotas et métadonnées de service** : configurez pour chaque protocole le titre public, le résumé, la dimension maximale en pixels d'une image rendue, le plafond d'entités par page WFS, l'anticrénelage par défaut et la politique de mise en cache, avec surcharge possible par espace de travail.

---

## 2. Paramètres système globaux (`/settings`)

![Capture d'écran des paramètres système globaux](/images/fr/22-settings.webp)

- **Configuration du site et de l'exploitation** : centralisez l'URL publique derrière proxy inverse (`proxy_base_url`), l'encodage des caractères, la précision numérique, les coordonnées de contact et les quotas de qualité de service (QoS) concurrentiels par défaut.
- **Fonctions dédiées au poste de travail** : en mode `gs-desktop`, gérez plusieurs profils de répertoires locaux `data_dir`, activez le maintien en arrière-plan dans la barre d'état lors de la fermeture de la fenêtre et activez en un clic le **partage sécurisé sur réseau local (LAN)** protégé par authentification.

---

## 3. Observabilité et diagnostics en temps réel (`/observability`)

![Capture d'écran de l'observabilité et des diagnostics](/images/fr/23-observability.webp)

- **Tableau de bord des métriques clés** : collecte et affiche en temps réel le débit de requêtes (QPS), les latences P50/P95/P99, le nombre de requêtes concurrentes actives, le niveau du budget mémoire, le numéro de révision du catalogue (`rev`) et la santé du pool de connexions de base de données.
- **Point d'entrée Prometheus intégré** : `/metrics` expose nativement les métriques au format texte Prometheus pour intégration directe dans Grafana ; `/healthz` et `/readyz` répondent nativement aux sondes Kubernetes.
- **Réglage à chaud du niveau de journalisation sans redémarrage** : modifiez directement depuis l'interface l'expression de filtrage `tracing` (par exemple passage temporaire de `info` à `gs_render=debug,info`) afin de diagnostiquer un rendu ou une requête SQL complexe en production sans interrompre le service.

---

## 4. À propos et inventaire des modules (`/about`)

![Capture d'écran de la page À propos de GeoServer-RS](/images/fr/24-about.webp)

- Affiche la version du moteur, les indicateurs de compilation activés, le registre d'état des modules fondamentaux en pur Rust (sain / dégradé / désactivé), la mention de double licence open source (`Apache-2.0 OR MIT`) et la déclaration d'implémentation indépendante en salle blanche.

---

## 5. Connexion et authentification bimodale (`/login`)

![Capture d'écran de la page de connexion et d'authentification](/images/fr/25-login.webp)

- Pour les serveurs autonomes et les clusters distants, prend en charge la connexion par **identifiant et mot de passe (Argon2id + JWT)** ainsi que par **clé API** ; sur le poste de travail accédant au moteur local intégré, l'application Tauri assure automatiquement la négociation sécurisée sans mot de passe à l'aide d'un jeton de session transmis par `stdin`.
