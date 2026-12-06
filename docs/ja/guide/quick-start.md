# 5 分でクイックスタート

個人の PC 上で**デスクトップ GIS ワークステーション**として直接起動する場合でも、Linux / Windows サーバー上に**ヘッドレス空間データエンジン**を配備する場合でも、5 分以内にセットアップを完了し、最初の標準 OGC 地図サービスを公開できます。

---

## 方法 1：ネイティブデスクトップワークステーション (`gs-desktop`) の起動

GIS 地図制作エンジニア、空間データアナリスト、ローカル開発・検証用途に適しています。実行ファイルをダブルクリックするだけで起動し、内蔵の純 Rust 製 `gs-server` 空間エンジンを自動管理するため、**アカウント設定やポート構成は不要**です。

### ソースコードからのビルドと実行

前提要件：
- **Rust** `1.85+`（リポジトリに `.cargo/config.toml` を同梱）
- **Node.js** `20+` および **pnpm** `9+`

```bash
# 1. リポジトリをクローン
git clone https://github.com/MARYCOMPLEX/Geoserver-Rs.git
cd Geoserver-Rs

# 2. 100% オフラインフロントエンド資産をビルドし、外部リンクゼロ検証を実行
pnpm --dir ui install
pnpm --dir ui run verify

# 3. 純 Rust 空間エンジンをビルド
cargo build --release -p gs-server

# 4. Tauri v2 ネイティブデスクトップワークステーションをビルド
cargo build --release -p gs-desktop --features "tauri-app,tauri/custom-protocol"
```

> [!TIP] 内蔵 Sidecar エンジンのバンドル
> `gs-desktop` のビルド時、Tauri は `apps/gs-desktop/binaries/gs-server-<target-triple>[.exe]` の存在を確認します。開発・デバッグ時は、ビルド済みの `gs-server` バイナリをこのパスに配置することでデスクトップシェルに自動的に同梱されます。

デスクトップアプリを起動すると**ホームガイドワークベンチ**が直接開き、次の 3 ステップでローカルデータを公開できます。

1. **「データを今すぐインポート」**をクリックし、`.shp` / `.gpkg` / `.tif` / `.geojson` / `.fgb` ファイルをドラッグ＆ドロップします（デスクトップ版は**ローカルゼロコピー直接登録**に対応しており、大容量ラスタデータもミリ秒単位で公開可能です）。
2. **「マップスタジオ」**でリアルタイム描画された地図を確認し、レイヤー重畳、スワイプ比較、クリックによる地物属性取得を体験します。
3. **「スタイルスタジオ」**で配色を調整したり標準 SLD / MapLibre JSON をエクスポートしたりしたうえで、ホーム画面から **WMS / WFS / WMTS / OGC API** のエンドポイント URL をワンクリックでコピーし、QGIS / OpenLayers / MapLibre に接続します。

---

## 方法 2：ヘッドレスサーバー単一バイナリ (`gs-server`) の起動

サーバー配備、Docker コンテナ、閉域網クラスターおよび CI/CD 自動化に適しています。

```bash
# Web Studio と OGC サービスを内蔵したフルエンジンを起動
./gs-server serve \
  --data-dir ./data_dir \
  --bind 0.0.0.0:8080
```

初回起動時、エンジンは `data_dir` ディレクトリ（SQLite WAL カタログデータベース + AES-256-GCM マスターキー）を自動的に初期化し、ランダム生成された一回限りの初期管理者パスワードを標準エラー出力 (`stderr`) に出力します。

```text
=========================================================================
 GeoServer-RS First-Boot Administrator Account Initialized
   Username : admin
   Password : <一回限りの強力なランダムパスワード>
   Note     : Store this password securely; it is hashed with Argon2id
=========================================================================
```

起動完了後、以下のエンドポイントにアクセスできます。

| エンドポイント URL | 説明 |
| :--- | :--- |
| `http://127.0.0.1:8080/` | オフライン内蔵の **GeoServer-RS Studio** Web 管理・作図ワークベンチ |
| `http://127.0.0.1:8080/api/v1/docs` | オフライン対話型 **OpenAPI 3.1 (Scalar)** API ドキュメント |
| `http://127.0.0.1:8080/geoserver/wms?SERVICE=WMS&REQUEST=GetCapabilities` | OGC WMS GetCapabilities ドキュメント |
| `http://127.0.0.1:8080/geoserver/ogc/features/v1` | 次世代 OGC API Features エントリポイント |
| `http://127.0.0.1:8080/healthz` および `/metrics` | ヘルスプローブと Prometheus 監視メトリクス |

---

## 方法 3：Docker によるワンコマンド配備

リポジトリには、本番環境向けのマルチステージ Dockerfile と Compose オーケストレーションテンプレート（`deploy/docker/`）が同梱されています。

```bash
cd deploy/docker
docker compose up -d
```

本番環境では PostgreSQL をカタログデータベースとして構成し、複数レプリカのステートレス水平スケールを行うことを推奨します。Helm Chart（`deploy/helm/`）を用いた Kubernetes クラスターへの配備手順については、[本番環境とオフライン閉域網配備](/ja/reference/deployment) をご覧ください。

---

## 同梱サンプルデータによるクイック体験

リポジトリ内の `assets/sample_data/` および `assets/sample_styles/` には 100% オープンソースのクリーンルームサンプルデータが同梱されており、すぐに動作を検証できます。

- **ベクタデータ**：`provinces.geojson`、`cities.geojson`、`roads.geojson`、`sample_geodata.gpkg`、`sample_cities.shp`、`sample_provinces.shp`
- **ラスタデータ**：`sample_dem.tif`（単バンド標高 DEM）、`sample_rgb.tif`（3 バンドリモートセンシング画像）
- **スタイルファイル**：SLD 1.0、SE 1.1、MapLibre v8 JSON の各種サンプルスタイル

上記のいずれかのファイルを **データインポート・公開** ページへドラッグ＆ドロップするだけで、10 秒以内にマップスタジオ上で描画結果を確認できます。
