# CLI コマンドおよび `/api/v1` API リファレンス

単一バイナリの `gs-server` には包括的な CLI ツールが内蔵されており、サーバー起動、OS サービス登録、構成スナップショット管理、Java 版 GeoServer からの移行、データベース保守、管理者アカウントのリセット、タイルキャッシュのシード実行、オフライン EPSG 座標系照会を一貫して行えます。

---

## 1. CLI サブコマンド一覧

| コマンド | 説明 | 使用例 |
| :--- | :--- | :--- |
| `serve` | HTTP / HTTPS 空間データサーバーおよび内蔵 Web Studio を起動 | `gs-server serve --data-dir ./data --bind 0.0.0.0:8080` |
| `service` | Windows Service または Linux systemd サービスの登録・起動停止・削除 | `gs-server service install --name geoserver-rs --data-dir /var/lib/geoserver` |
| `config` | `geoserver.toml` の構文検証、および YAML / JSON カタログスナップショットのインポート / エクスポート | `gs-server config validate --config /etc/geoserver/geoserver.toml` |
| `migrate-geoserver` | Java 版 GeoServer の `data_dir` から自動移行 | `gs-server migrate-geoserver --from /old/data_dir --data-dir ./new_data --dry-run` |
| `db` | データベースマイグレーション、整合性チェック、オンラインバックアップ、SQLite から PostgreSQL への移行 | `gs-server db check --data-dir ./data` / `gs-server db backup --output backup.db` |
| `user` | ローカル管理者アカウントの作成またはパスワードリセット（Argon2id ハッシュ） | `gs-server user reset-admin --data-dir ./data --username admin` |
| `cache` | CLI からタイルピラミッドのシード（Seed）またはトランケート（Truncate）を実行 | `gs-server cache seed --data-dir ./data --layer topp:states` |
| `crs` | 内蔵オフライン EPSG 座標参照系の定義（WKT / PROJ / JSON）を照会 | `gs-server crs info EPSG:4490` |
| `version` | バージョン番号、ビルドメタデータ、有効な Cargo フィーチャおよびモジュール一覧を表示 | `gs-server version` |

### `serve` の主要オプションと環境変数

| CLI オプション | 環境変数 | デフォルト値 / 説明 |
| :--- | :--- | :--- |
| `--config <PATH>` | `GEOSERVER_RS_CONFIG` | `geoserver.toml` 設定ファイルのパス（グローバルオプション） |
| `--data-dir <PATH>` | `GEOSERVER_RS_DATA_DIR` | 空間カタログ・SQLite・ログ・キャッシュを格納するルートディレクトリ |
| `--bind <ADDR>` | `GEOSERVER_RS_BIND` | リッスンアドレス（例：`127.0.0.1:8080`、`0.0.0.0:8080`） |
| `--port <PORT>` | `GEOSERVER_RS_PORT` | リッスンポートの上書き指定 |
| `--tls-cert` / `--tls-key` | `GEOSERVER_RS_TLS_CERT` / `KEY` | 内蔵 `rustls` 用 HTTPS 証明書および秘密鍵のパス（ホットリロード対応） |
| `--safe-mode` | — | 読み取り専用セーフモードで起動し、トラブルシューティング用にオプション拡張を無効化 |
| `--log-level` / `--log-format` | `GEOSERVER_RS_LOG_LEVEL` / `FORMAT` | ログ出力レベルおよび `text` / `json` 形式の制御 |

---

## 2. 管理コントロールプレーン `/api/v1/*` 概要

すべての管理系エンドポイントは以下の共通コントラクトに準拠しています。
- **認証の強制**：`Authorization: Bearer <JWT>`、`X-API-Key: <key>`、または HTTP Basic 認証をサポートします（URL クエリパラメータでのトークン送信は厳格に禁止されています）。
- **強型付け OpenAPI 3.1**：サーバー起動後、`/api/v1/openapi.json` からスキーマを取得できるほか、`/api/v1/docs` でオフライン内蔵の Scalar 対話型ドキュメントを閲覧できます。
- **標準エラー形式と排他制御**：エラーレスポンスは `request_id` を含む RFC 7807 `application/problem+json` 形式に準拠します。更新系エンドポイントは `ETag` / `If-Match` による楽観的排他制御および `Idempotency-Key` による冪等性制御をサポートします。

### 主要エンドポイントグループ

| グループ | 代表的なパス | 機能概要 |
| :--- | :--- | :--- |
| **認証・セッション** | `POST /api/v1/auth/login` ・ `GET /api/v1/auth/me` ・ `POST /api/v1/auth/refresh` | ログインによる JWT 発行、現在のプリンシパルとロールの参照 |
| **システム・監視** | `GET /api/v1/system/status` ・ `/metrics` ・ `PUT /api/v1/system/log-level` ・ `POST /reload` | 稼働ステータス、メトリクス集計、動的ログレベル変更、カタログ再読み込み |
| **空間カタログ** | `/api/v1/workspaces` ・ `/stores` ・ `/layers` ・ `/layer-groups` | CRUD 操作、データストア接続テスト、ネイティブレイヤー列挙、一括公開、バウンディングボックス算出 |
| **スタイルエンジン** | `/api/v1/styles` ・ `POST /validate` ・ `POST /convert` ・ `POST /preview` ・ `POST /{id}/rollback` | SLD / MapLibre バリデーション、双方向変換レポート、即時プレビュー、バージョンロールバック |
| **データインポート** | `POST /api/v1/import/local-register` ・ `POST /api/v1/import/uploads` | デスクトップ用ゼロコピー直接登録、および Web 用チャンク再開アップロード |
| **タイルキャッシュ・タスク** | `/api/v1/tile-cache/{stats,layers,gridsets,tasks}` ・ `/api/v1/tasks` | キャッシュ統計、グリッドセット管理、Seed / Truncate 投入、タスクキャンセル |
| **クラスター・スナップショット** | `POST /api/v1/sync/{diff,commit}` ・ `/api/v1/snapshots` ・ `/api/v1/migration` | リモートクラスターとの差分比較・反映、YAML スナップショット入出力、Java 版移行 |
| **セキュリティ・空間 ACL** | `/api/v1/security/{users,roles,api-keys,providers,acl}` ・ `POST /acl/test` ・ `/api/v1/audit` | RBAC 管理、空間アクセス制御 ACL ルール編集・シミュレータ、監査ログ |
| **リアルタイムイベント** | `GET /api/v1/events/catalog` | カタログリビジョン更新およびバックグラウンドタスク進捗の SSE ストリーム配信 |
