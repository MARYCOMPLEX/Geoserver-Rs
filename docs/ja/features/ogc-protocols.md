# OGC 標準プロトコルとオンラインデバッグコンソール

GeoServer-RS は、従来の **OGC Web Services (OWS)** と次世代の REST / JSON ベース **OGC API** プロトコル群の両方を同時に実装しています。さらにビジュアルな **OGC プロトコルデバッグコンソール（OGC Demo Builder）** を内蔵しており、Postman を起動したり URL を手組みしたりすることなく、各エンドポイントの描画結果とレスポンスデータをその場で検証できます。

---

## オンラインプロトコルデバッグコンソール (`/demo`)

![OGC プロトコルオンラインデバッグコンソール実機スクリーンショット](/images/ja/18-ogc-demo.webp)

### デバッグコンソールの主な機能

- **全プロトコルのリクエストテンプレート一括生成**：WMS `GetCapabilities` / `GetMap` / `GetFeatureInfo` / `GetLegendGraphic`、WFS `GetFeature`（GeoJSON / GML / CSV / FlatGeobuf / SHAPE-ZIP）、WMTS `GetTile`、WCS `GetCoverage`、および OGC API `Features` / `Tiles` / `Maps` / `Styles` / `Coverages` / `Processes` の主要リクエストビルダーを標準搭載しています。
- **レイヤー選択との動的パラメータ連動**：公開済みレイヤーを選択するだけで、実際のバウンディングボックス（`BBOX`）、座標参照系（`CRS`）、適用可能スタイルが自動補完されます。**WMS 1.3.0 における `EPSG:4326` の緯度優先軸順** などの仕様上の細部も自動的に正しく処理します。
- **デュアルモードのリアルタイムレスポンス表示**：
  - 画像レスポンス（PNG / JPEG / WebP / SVG）は画面内に直接プレビュー表示され、ミリ秒単位のレンダリング時間とデータサイズを計測します。
  - テキスト・構造化レスポンス（XML / GeoJSON / JSON）は内蔵 Monaco エディタでシンタックスハイライト表示され、`curl` コマンドや完全なリクエスト URL をワンクリックでコピーできます。

---

## 対応 OGC プロトコル一覧

| プロトコル体系 | バージョン / 仕様 | 代表的なエンドポイント | 主な機能 |
| :--- | :--- | :--- | :--- |
| **WMS** | `1.1.1` / `1.3.0` | `/geoserver/[ws/]wms` | `GetCapabilities` / `GetMap` / `GetFeatureInfo` / `GetLegendGraphic` / `DescribeLayer`。`CQL_FILTER`、`TIME`、`ELEVATION`、`ENV`、および多様な出力形式（PNG / PNG8 / JPEG / WebP / SVG / PDF）に対応 |
| **WFS & WFS-T** | `1.1.0` / `2.0.0` | `/geoserver/[ws/]wfs` | エンドツーエンドのストリーミング地物クエリ（全量メモリバッファリングなし）、ページング、Stored Queries、WFS-T アトミックトランザクション編集（PostGIS / GeoPackage）およびキャッシュ自動無効化 |
| **WMTS / XYZ / TMS** | WMTS `1.0.0` / TMS `1.0.0` / TileJSON `3.0` | `/geoserver/gwc/service/wmts`、`/geoserver/tiles/{layer}/{z}/{x}/{y}.{ext}` | KVP および RESTful、3×3 メタタイル、MVT ベクタタイル、ETag / `304 Not Modified` |
| **WCS** | `2.0.1` | `/geoserver/[ws/]wcs` | `GetCapabilities` / `DescribeCoverage` / `GetCoverage`。空間・時間サブセット抽出、再投影、リサンプリング、バンド抽出（`RANGESUBSET`）に対応 |
| **OGC API** | Features / Tiles / Maps / Styles / Coverages / Processes | `/geoserver/ogc/{api}/v1` | ネイティブ JSON / GeoJSON / OpenAPI 3.1 およびオフライン HTML ブラウザビューを提供し、CQL2 フィルタリングに対応 |

> パラメータ単位の詳細な対応一覧と仮想サービスルーティング仕様については、[OGC プロトコル対応マトリクス (EN)](/PROTOCOL_MATRIX) をご参照ください。
