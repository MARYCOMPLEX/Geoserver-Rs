# Déploiement en production et environnements hors ligne

GeoServer-RS est nativement conçu pour trois topologies de déploiement majeures : **les réseaux isolés/hors ligne d'entreprises et d'administrations, les serveurs physiques ou virtuels Linux/Windows et les clusters Kubernetes cloud natifs**.

---

## 1. Déploiement autonome hors ligne sous Linux (`systemd`)

1. Copiez le binaire unique compilé `gs-server` et le modèle de configuration `geoserver.example.toml` sur l'hôte hors ligne cible (aucune installation de JDK, GDAL, PROJ ou OpenSSL requise) :

```bash
sudo install -m 0755 gs-server /usr/local/bin/gs-server
sudo mkdir -p /etc/geoserver /var/lib/geoserver /var/log/geoserver
sudo cp geoserver.example.toml /etc/geoserver/geoserver.toml
```

2. Générez une clé maîtresse AES-256-GCM de 32 octets destinée au chiffrement des mots de passe d'entrepôts de données (sauvegardez-la en lieu sûr et ne la versionnez jamais dans un dépôt Git) :

```bash
openssl rand -base64 32 | sudo tee /etc/geoserver/master.key >/dev/null
sudo chmod 0600 /etc/geoserver/master.key
```

3. Validez la configuration puis installez le service système :

```bash
gs-server config validate --config /etc/geoserver/geoserver.toml
sudo gs-server service install \
  --name geoserver-rs \
  --data-dir /var/lib/geoserver
sudo systemctl enable --now geoserver-rs
```

---

## 2. Déploiement Docker et cluster Kubernetes

Le répertoire `deploy/` du dépôt fournit les ressources complètes de conteneurisation et d'orchestration :

- **Docker / Compose** : situé dans `deploy/docker/`, reposant sur une compilation multi-étapes produisant une image minimale importable directement en réseau isolé.
- **Helm Chart** : situé dans `deploy/helm/`, préconfiguré avec les sondes `/healthz` (*Liveness*), `/readyz` (*Readiness*), `/metrics` (*Prometheus ServiceMonitor*) et la mise à l'échelle horizontale automatique (HPA).
- **Modèles de proxy inverse** : situés dans `deploy/proxy/`, incluant des configurations durcies pour Nginx, Caddy et `systemd`, transmettant correctement `X-Forwarded-Proto`, `X-Forwarded-Host` ainsi que les flux SSE (mise en tampon désactivée).

### Architecture recommandée pour un cluster sans état multi-réplicas

À partir de 2 réplicas `gs-server` ou plus :
1. **Base de données du catalogue** : utilisez `PostgreSQL` à la place de SQLite local (la commande `gs-server db migrate-to-postgres` assure une migration directe depuis SQLite vers PostgreSQL). Les mises à jour de catalogue déclenchent `LISTEN/NOTIFY` sous PostgreSQL afin d'actualiser `ArcSwap<CatalogSnapshot>` sur l'ensemble du cluster en quelques millisecondes.
2. **Cache de tuiles L2** : configurez un stockage objet partagé compatible S3 / MinIO (`object_store`) ou un volume partagé haute performance afin d'éviter les rendus redondants.
3. **Clé maîtresse partagée** : tous les réplicas du cluster doivent partager la même valeur `GS_MASTER_KEY` pour déchiffrer les identifiants d'entrepôts stockés en base.

---

## 3. Compilation depuis les sources en environnement totalement déconnecté (*Air-Gapped*)

Si la zone de sécurité cible interdit tout accès Internet, préparez au préalable les dépendances hors ligne sur une machine relais connectée :

```bash
# Sur une machine connectée, empaqueter les caches de dépendances Rust et front-end
cargo vendor vendor/
pnpm --dir ui fetch

# Transférer le dépôt complet + vendor/ + pnpm-store/ dans le réseau isolé puis compiler hors ligne
pnpm --dir ui install --offline
pnpm --dir ui run verify
cargo build --release --offline -p gs-server
```

Pour les règles détaillées sur les certificats internes, le cloisonnement de sécurité et la vérification des paquets hors ligne, consultez la [spécification de déploiement hors ligne et en réseau isolé (EN)](/OFFLINE_DEPLOYMENT).
