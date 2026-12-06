# 純 Rust アーキテクチャと Crate 階層概要

GeoServer-RS は、高凝集・疎結合な **Cargo Workspace マルチ Crate 階層アーキテクチャ** を採用しています。全体は 16 個のコアライブラリ Crate と 2 個の実行可能アプリケーションで構成されています。デフォルトビルドでは **JVM や外部 C/C++ 製 GIS 動的ライブラリに一切依存せず**、必要に応じて Feature Flag で `gdal-ext` などの拡張機能を有効化できます。

---

## システム全体アーキテクチャ

```text
+----------------------------------------------------------------------------+
|               クライアント接続層 (OGC Clients & Studio UI)                 |
|  QGIS / OpenLayers / MapLibre / Leaflet / Cesium / GeoServer-RS Studio UI  |
+---------------+------------------------------------------+-----------------+
                | /geoserver/{wms,wfs,wcs,wmts,ogc/*}      | /api/v1/* (OpenAPI 3.1)
                v                                          v
+----------------------------------------------------------------------------+
|              apps/gs-server (Axum + Tokio + rustls + rust-embed)           |
|         VirtualServiceMiddleware / Auth Chain / QoS / Metrics / SSE        |
+---------------------------+--------------------------+---------------------+
|        crates/gs-ows      |     crates/gs-ogcapi     |  crates/gs-admin-api|
|  WMS / WFS/T / WMTS / WCS | Features/Tiles/Maps/Proc | CRUD / Sync / Upload|
+---------------------------+--------------------------+---------------------+
|  crates/gs-security (RBAC / Spatial ACL / SSRF)  /  crates/gs-tilecache    |
|  crates/gs-render (tiny-skia / cosmic-text / MVT)/  crates/gs-style (IR)   |
|  crates/gs-catalog (ArcSwap<Snapshot> / SQLite WAL / PostgreSQL)           |
+----------------------------------------------------------------------------+
|  crates/gs-store-api ---> crates/gs-stores (PostGIS/GPKG/SHP/COG/PMTiles)  |
|                       +-> crates/gs-store-gdal (任意 --features gdal-ext)  |
+----------------------------------------------------------------------------+
|  crates/gs-geo (geo/i_overlay/rstar) / crates/gs-crs (proj4rs/EPSG)        |
|  crates/gs-cql2 (Filter AST/SQL)     / crates/gs-migrator (data_dir 移行)  |
|  crates/gs-kernel (RequestContext / GsError / AES-256-GCM / MemoryBudget)  |
+----------------------------------------------------------------------------+
```

---

## コア Crate 責務一覧

| Crate / App | 階層 | 主な責務 |
| :--- | :--- | :--- |
| `crates/gs-kernel` | 基盤インフラ層 | `RequestContext`、`RuntimeMode`、`VirtualServiceScope`、キャンセル用 `DropGuard`、統一エラー型 `GsError`（HTTP / OGC / RFC 7807）、UUID v7、AES-256-GCM 鍵暗号化、`MemoryBudget`、`BackgroundTaskRegistry` |
| `crates/gs-geo` | 空間基礎層 | 統一ジオメトリモデル、WKB / EWKB / WKT / GeoJSON / GML エンコード・デコード、`i_overlay` ポリゴンクリッピングおよびブール演算、ジオメトリ簡略化、バッファ生成、R-Tree 空間インデックス |
| `crates/gs-crs` | 座標参照系層 | オフライン内蔵 EPSG レジストリ（CGCS2000 全系列 `4490–4554` を含む）、WKT1 / WKT2 解析、`proj4rs` 座標変換、OGC 軸順準拠、バウンディングボックス再投影 |
| `crates/gs-cql2` | フィルタ式評価層 | 統一 Filter AST。CQL / ECQL / CQL2-Text / CQL2-JSON / OGC Filter XML の構文解析、インメモリ評価、およびパラメータ化 SQL プッシュダウンコンパイルに対応 |
| `crates/gs-catalog` | カタログ・永続化層 | `Workspace` / `Store` / `Resource` / `Layer` / `LayerGroup` / `Style` ドメインモデル、`ArcSwap<CatalogSnapshot>` ロックフリースナップショット、SQLite WAL / PostgreSQL リポジトリ、YAML スナップショット |
| `crates/gs-security` | セキュリティ・空間 ACL 層 | JWT / API Key / Basic / OIDC / Desktop セッション認証チェーン、RBAC、ストリーミング空間アクセス制御（行レベル CQL2 + 属性列許可リスト + ポリゴンクリッピング）、SSRF および Host / Origin 防御 |
| `crates/gs-store-api` | ストア抽象化層 | `VectorStore`、`VectorTransactionalStore`、`CoverageReader`、`TileSource`、`VectorQuery`、`FeatureBatch` などのコア Trait 定義 |
| `crates/gs-stores` | 純 Rust ストア実装層 | PostGIS、GeoPackage、Shapefile、GeoJSON、FlatGeobuf、GeoParquet、COG / GeoTIFF、PMTiles、MBTiles、ImageMosaic、Cascading OWS |
| `crates/gs-store-gdal` | オプション拡張層 | `--features gdal-ext` により任意で GDAL / OGR ドライバを接続し、特殊なレガシーリモートセンシング・ベクタ形式に対応 |
| `crates/gs-style` | スタイルコンパイル層 | 統一 `StyleIR`、SLD 1.0 / SE 1.1 と MapLibre v8 JSON の双方向コンパイラ、構造化変換診断レポート、OGC 縮尺分母と Zoom レベルの相互換算 |
| `crates/gs-render` | レンダリングエンジン層 | `VectorRenderPipeline`（`tiny-skia` + `cosmic-text` + `rstar` 衝突回避）、`DirectRasterPipeline`、ライン沿いラベル配置、MVT / PNG / JPEG / WebP / SVG / PDF エンコーダ、凡例描画 |
| `crates/gs-tilecache` | 内蔵タイルキャッシュ層 | GridSet グリッド計算、3×3 メタタイル Singleflight、`moka` L1 メモリ + ローカルディスク / MBTiles / S3 L2 キャッシュ、WFS-T 更新後無効化およびシード実行エンジン |
| `crates/gs-ows` | クラシック OGC 層 | 統一 OWS ディスパッチャ、仮想サービススコープルーティング、WMS 1.1.1 / 1.3.0、WFS 1.1 / 2.0 (+T)、WMTS 1.0 / XYZ / TMS、WCS 2.0.1 |
| `crates/gs-ogcapi` | モダン OGC API 層 | OGC API Features / Tiles / Maps / Styles / Coverages / Processes + OpenAPI 3.1 + オフライン HTML ビュー |
| `crates/gs-admin-api` | 管理コントロールプレーン | `/api/v1/*` 強型付け REST API、ローカルゼロコピー直接登録、チャンク再開アップロード、クラスター差分同期プロトコル、SSE リアルタイムイベントストリーム |
| `crates/gs-migrator` | 移行エンジン層 | Java 版 GeoServer `data_dir` の XML / SLD / JCEKS / セキュリティルールをクリーンルーム実装で解析し、移行診断レポートを生成 |
| `apps/gs-server` | サーバーアプリ | 単一バイナリ CLI および HTTP / HTTPS サーバー（オフライン `ui/dist` をバイナリ内蔵） |
| `apps/gs-desktop` | デスクトップワークステーション | Tauri v2 ネイティブデスクトップシェル。独立サブプロセスとして `gs-server` を監視制御し、トレイ常駐、ゼロコピー D&D、OS Keyring、QGIS 出力を提供 |

---

## さらに詳しく読む

メモリバジェット制御、Singleflight 排他制御、データベーススキーマ設計、並列処理モデルなどの詳細な内部仕様については、英語版の完全アーキテクチャ仕様書 [システムアーキテクチャホワイトペーパー (ARCHITECTURE.md)](/ARCHITECTURE) をご参照ください。
