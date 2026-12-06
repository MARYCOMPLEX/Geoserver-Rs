# Java 版 GeoServer からの移行

GeoServer-RS は、**空間ドメイン概念**（Workspace / Store / Layer / LayerGroup / Style）および **OGC サービスエンドポイントパス**（`/geoserver/wms`、`/geoserver/wfs`、`/geoserver/wcs`、`/geoserver/gwc/service/wmts`、およびワークスペース仮想サービス）において Java 版 GeoServer と高い互換性を維持しています。そのため、既存の **QGIS、OpenLayers、MapLibre、Leaflet、Cesium、ArcGIS** などの業務クライアントは、原則としてコード修正なしでスムーズに切り替えられます。

さらに、GeoServer-RS にはクリーンルーム実装の自動移行エンジン `gs-migrator` が内蔵されており、CLI による一括移行と Studio 上のグラフィカルな **レガシー移行ウィザード** の双方をサポートしています。

---

## 移行の 4 ステップ

### ステップ 1：読み取り専用プリチェック（Dry-Run）

最初に `--dry-run` オプションを付けて実行し、構造化された移行診断レポートを生成することを強く推奨します。ターゲットのカタログデータは一切変更せず、パス再マッピング、スタイル変換対象、および潜在的な警告を事前に確認できます。

```bash
gs-server migrate-geoserver \
  --from /srv/legacy-geoserver/data_dir \
  --data-dir /var/lib/geoserver/data_dir \
  --remap-path "/old/gis=/srv/gis-data" \
  --dry-run
```

### ステップ 2：パスの再マッピングと認証情報の安全な移行

- **ファイルパスの書き換え**：`--remap-path "旧プレフィックス=新プレフィックス"`（複数回指定可能）を用いることで、従来の `datastore.xml` / `coveragestore.xml` に記録された絶対ファイルパスを自動修正します。
- **データストア暗号化パスワード**：移行元 `data_dir` が JCEKS キーストアを用いて PostGIS 等のデータベース接続パスワードを暗号化している場合、`--master-password-env LEGACY_MASTER_PW` にマスターパスワードを格納した環境変数名を指定します（平文パスワードをシェル履歴に残さない設計）。移行エンジンはこれを復号したうえで、直ちに GeoServer-RS の **AES-256-GCM** マスターキーで再暗号化して格納します。
- **ユーザーパスワードのシームレスなアップグレード**：移行元の旧ハッシュ方式はレガシーハッシュとしてマークされ、ユーザーが GeoServer-RS に初回ログイン成功したタイミングで透過的に **Argon2id** へ自動アップグレードされます。

### ステップ 3：本移行の実行（CLI または Studio ウィザード）

CLI から実行する場合：

```bash
export LEGACY_MASTER_PW="<legacy-master-password>"
gs-server migrate-geoserver \
  --from /srv/legacy-geoserver/data_dir \
  --data-dir /var/lib/geoserver/data_dir \
  --remap-path "/old/gis=/srv/gis-data" \
  --master-password-env LEGACY_MASTER_PW
```

または、デスクトップ版 / Web 版 Studio の **「レガシー移行」** ページで移行元ディレクトリとパス再マッピング規則を指定してワンクリックインポートを実行し、取り込まれたワークスペース、データストア、レイヤー、レイヤーグループ、スタイルの内訳をリアルタイムで確認できます（詳細は [クラスター同期・スナップショット・レガシー移行](/ja/features/cluster-sync-and-snapshots) をご覧ください）。

### ステップ 4：描画検証とトラフィック切替

1. `migration-report.json` に記録された各エントリの `EXACT` / `APPROXIMATED` / `UNSUPPORTED` 診断内容を確認します（CSS / YSLD スタイルや FreeMarker テンプレートの変換詳細など）。
2. **マップスタジオ**で主要な業務レイヤーおよびレイヤーグループを順次プレビューし、座標参照系、バウンディングボックス、日本語・多言語ラベル、および描画スタイルを検証します。
3. 問題がないことを確認した後、リバースプロキシまたは DNS の向き先を GeoServer-RS へ切り替えます。

---

## 意図的なアーキテクチャ上の設計判断（事前評価事項）

コードベースの簡潔さ、強い型安全性、および堅牢なセキュリティを維持するため、GeoServer-RS では以下の 2 点について従来のレガシー仕様との 1:1 互換を追求していません。

1. **管理コントロールプレーン REST API**：従来の XML ベース `/geoserver/rest/*` インターフェースはエミュレートせず、認証必須・`ETag` / `If-Match` による楽観的排他制御・RFC 7807 エラー応答を備えた新しい **OpenAPI 3.1 強型付け JSON `/api/v1/*`** 管理 API を提供します。詳細な対応表は [移行エンジニアリングガイド (EN)](/MIGRATION_GUIDE) をご覧ください。
2. **廃止予定のレガシープロトコル**：すでに利用が縮小している **CSW 2.0.2**、**XML WPS 1.0 / 2.0**、および **WCS 1.0 / 1.1** は実装していません。代替として現代的な標準仕様である **OGC API Processes** および **WCS 2.0.1 / OGC API Coverages** の利用を推奨します。
