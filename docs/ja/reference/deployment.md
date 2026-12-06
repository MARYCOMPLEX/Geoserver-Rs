# 本番環境とオフライン閉域網配備

GeoServer-RS は、**官公庁・企業の完全オフライン（エアギャップ）閉域網、従来の Linux / Windows 物理サーバーおよび仮想マシン、クラウドネイティブな Kubernetes クラスター**の 3 つの運用形態にネイティブ対応しています。

---

## 1. スタンドアロン Linux (`systemd`) オフライン配備

1. ビルド済みの単一バイナリ `gs-server` とサンプル設定ファイル `geoserver.example.toml` をオフライン対象ホストへ転送します（JDK / GDAL / PROJ / OpenSSL などの事前インストールは不要です）。

```bash
sudo install -m 0755 gs-server /usr/local/bin/gs-server
sudo mkdir -p /etc/geoserver /var/lib/geoserver /var/log/geoserver
sudo cp geoserver.example.toml /etc/geoserver/geoserver.toml
```

2. データストア接続パスワードの暗号化に使用する 32 バイトの AES-256-GCM マスターキーを生成します（厳重にバックアップし、ソースリポジトリへは絶対にコミットしないでください）。

```bash
openssl rand -base64 32 | sudo tee /etc/geoserver/master.key >/dev/null
sudo chmod 0600 /etc/geoserver/master.key
```

3. 設定ファイルを検証し、systemd サービスとして登録・起動します。

```bash
gs-server config validate --config /etc/geoserver/geoserver.toml
sudo gs-server service install \
  --name geoserver-rs \
  --data-dir /var/lib/geoserver
sudo systemctl enable --now geoserver-rs
```

---

## 2. Docker & Kubernetes クラスター配備

リポジトリの `deploy/` ディレクトリには、本番運用向けのコンテナおよびオーケストレーション資材一式が同梱されています。

- **Docker / Compose**：`deploy/docker/` に配置されたマルチステージビルド定義により極小イメージを生成でき、閉域網へイメージをエクスポートしてそのまま稼働できます。
- **Helm Chart**：`deploy/helm/` に配置されており、`/healthz`（Liveness）、`/readyz`（Readiness）、`/metrics`（Prometheus ServiceMonitor）、および水平ポッドオートスケーリング（HPA）を標準構成済みです。
- **リバースプロキシテンプレート**：`deploy/proxy/` には Nginx / Caddy / systemd ハードニング用テンプレートが含まれ、`X-Forwarded-Proto`、`X-Forwarded-Host`、およびバッファリング無効化による SSE ストリーム転送を適切に構成します。

### 複数レプリカ・ステートレスクラスター推奨構成

`gs-server` を 2 レプリカ以上で水平スケール運用する場合は、以下を推奨します。
1. **カタログデータベース**：ローカル SQLite の代わりに `PostgreSQL` を使用します（単体運用の SQLite からは `gs-server db migrate-to-postgres` によりシームレスに移行可能です）。カタログ変更は PostgreSQL の `LISTEN/NOTIFY` を通じてミリ秒単位で全クラスターノードへ伝播し、`ArcSwap<CatalogSnapshot>` が即時更新されます。
2. **L2 タイルキャッシュ**：共有 S3 / MinIO オブジェクトストレージ（`object_store`）または共有高速ボリュームを構成し、ノード間での重複レンダリングを回避します。
3. **共通マスターキー**：データベース内の暗号化済みデータストア認証情報を全レプリカで復号できるよう、クラスター全体で同一の `GS_MASTER_KEY` を共有します。

---

## 3. 完全断網（Air-Gapped）環境でのオフラインソースビルド

外部インターネット接続が一切許可されないセキュリティ領域では、インターネット接続可能な中継端末で事前にオフライン依存バンドルを作成できます。

```bash
# オンライン環境で Rust およびフロントエンドのオフライン依存キャッシュを取得
cargo vendor vendor/
pnpm --dir ui fetch

# リポジトリ全体 + vendor/ + pnpm-store/ を閉域網へ持ち込みオフラインビルドを実行
pnpm --dir ui install --offline
pnpm --dir ui run verify
cargo build --release --offline -p gs-server
```

閉域網向け証明書構成、セキュリティサンドボックス設定、およびオフラインパッケージ検証手順の詳細は、[オフライン・閉域網配備ガイド (EN)](/OFFLINE_DEPLOYMENT) をご参照ください。
