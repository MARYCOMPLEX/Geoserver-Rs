# リリースノート（変更履歴）

本ページでは、GeoServer-RS の各リリースにおける主要な機能追加、アーキテクチャ刷新、およびセキュリティ修正を記録します（[Keep a Changelog](https://keepachangelog.com/ja/1.1.0/) 形式に準拠）。

---

## `v0.1.0` — 2026-12-06（初回オープンソース完全プレビュー版）

### コア空間エンジン (`gs-server` & 16 Crates)
- **純 Rust 空間カーネル**：`gs-kernel`、`gs-geo`、`gs-crs`、`gs-cql2`、`gs-catalog`、`gs-security`、`gs-store-api`、`gs-stores`、`gs-style`、`gs-render`、`gs-tilecache`、`gs-ows`、`gs-ogcapi`、`gs-admin-api`、`gs-migrator` のフルスタック実装を完了。デフォルト構成でゼロ JVM・外部動的ライブラリ不要を実現しました。
- **網羅的な OGC プロトコルスタック**：WMS 1.1.1 / 1.3.0、WFS 1.1 / 2.0（WFS-T トランザクション書き込み対応）、WMTS 1.0 / XYZ / TMS / TileJSON、WCS 2.0.1、および次世代 OGC API（Features / Tiles / Maps / Styles / Coverages / Processes）をサポートしました。
- **内蔵タイルキャッシュと高並列保護**：`gs-tilecache`（L1 `moka` + L2 ローカルディスク / MBTiles / S3、3×3 メタタイル Singleflight、WFS-T 書き込み後の自動キャッシュ無効化）および `ArcSwap<CatalogSnapshot>` によるロックフリーカタログ参照を実装しました。
- **セキュリティと空間アクセス制御（Spatial ACL）**：Argon2id パスワードハッシュ、JWT / API Key / Basic / OIDC 認証チェーン、ストリーミング空間アクセス制御（行レベル CQL2 フィルタ + 属性列許可リスト + ポリゴンジオフェンスクリッピング）、および監査ログを実装しました。
- **Java 版移行検証**：Java 版 GeoServer の `data/release` 標準データセットを用いた実機テストにより、ワークスペース、ベクタ / ラスタデータストア、レイヤーグループ、SLD スタイルおよび OGC 描画の互換性を検証しました。

### デュアル形態デスクトップワークステーションと Studio 2.0 UI (`gs-desktop` & `ui/`)
- **Tauri v2 ネイティブデスクトップシェル**：独立サブプロセス `gs-server --child` の監視制御、`stdin` 経由のセキュアトークンハンドシェイク、ローカルファイルのゼロコピー直接登録、システムトレイ常駐、ウィンドウフォーカス復帰、および LAN 安全共有を実装しました。
- **モダン Studio 2.0 インターフェース**：全 22 コア機能ビューを全面設計し、**オブシディアンダーク**と **WCAG AA ライト**のデュアルテーマ、3 ステップ導入ホーム、固定幅 236px の分類サイドバー、グローバルコマンドパレット（`Ctrl+K`）、およびフッター診断コンソールを内蔵しました。
- **100% オフライン可変フォント**：`Inter Variable`（`opsz` 光学サイズ対応）、`Noto Sans SC Variable`、および `JetBrains Mono Variable`（いずれも SIL OFL 1.1）をローカル同梱し、CI による外部リンクゼロ監査に合格しました。
- **エラーハンドリングと耐障害性強化**：非 JSON の HTML ゲートウェイエラー本文をフィルタリングし、エラー種別ごとの Toast 重複排除を導入することで、バックエンド切断・再起動時の通知連発を防止しました。

### ドキュメントとオープンソース基盤
- **VitePress** ベースの公式静的ドキュメントサイト（`docs/`）および **GitHub Pages** 自動デプロイワークフロー（`.github/workflows/docs.yml`）を追加し、25 枚の全機能実機高解像度スクリーンショットと多言語ドキュメントを整備しました。
