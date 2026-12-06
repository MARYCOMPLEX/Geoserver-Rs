---
layout: home

hero:
  name: "GeoServer-RS"
  text: "純 Rust 製オープンソース空間データサーバー・デュアル形態 GIS ワークステーション"
  tagline: "ゼロ JVM ・ 外部動的ライブラリ不要 ・ 100% オフライン対応 ・ OGC WMS / WFS / WMTS / WCS および次世代 OGC API 準拠 ・ ダーク/ライト両対応のモダン Studio 内蔵"
  image:
    src: /logo.svg
    alt: GeoServer-RS Logo
  actions:
    - theme: brand
      text: 5 分でクイックスタート
      link: /ja/guide/quick-start
    - theme: alt
      text: 全機能実機ギャラリー (25 枚のスクリーンショット)
      link: /ja/features/overview
    - theme: alt
      text: システムアーキテクチャとプロトコル対応表
      link: /ja/reference/architecture

features:
  - icon: { src: '/icons/engine.svg', width: 22, height: 22 }
    title: 純 Rust 製ハイパフォーマンス空間エンジン
    details: Tokio + Axum、tiny-skia、cosmic-text、geo、i_overlay、proj4rs によりフルスタックで再構築しました。ミリ秒単位のコールドスタートを実現し、JVM のメモリ肥大化や GC 停止を排除。単一プロセスで高並列な地図描画と地物ストリーミング配信を支えます。
  - icon: { src: '/icons/topology.svg', width: 22, height: 22 }
    title: デスクトップワークステーション + クラスターサーバーのデュアル形態
    details: 単一の空間エンジンで、Tauri v2 ネイティブデスクトップワークステーション（ローカルゼロコピー登録、ドラッグ＆ドロップインポート、Sidecar エンジン内蔵）とヘッドレス単一バイナリサーバー / Kubernetes 水平スケールクラスターを駆動。ローカルで作図した後、リモート本番クラスターへワンクリックで差分同期できます。
  - icon: { src: '/icons/offline.svg', width: 22, height: 22 }
    title: 100% オフライン閉域網レディ
    details: フロントエンド Studio、MapLibre GL、Monaco エディタ、オフライン・オープンソース可変フォント、EPSG 座標参照系レジストリ（CGCS2000 含む）、標準シンボル群および参照ベースマップを単一バイナリに完全同梱。CI による外部リンクゼロ監査をパスし、官公庁・企業の閉域網やエアギャップ環境でそのまま稼働します。
  - icon: { src: '/icons/protocols.svg', width: 22, height: 22 }
    title: 網羅的な OGC クラシック & モダンプロトコルスタック
    details: WMS 1.1.1 / 1.3.0、WFS 1.1 / 2.0（WFS-T トランザクション編集対応）、WMTS 1.0 / XYZ / TMS / TileJSON、WCS 2.0.1 に加え、OGC API Features / Tiles / Maps / Styles / Coverages / Processes を包括的にサポートします。
  - icon: { src: '/icons/style.svg', width: 22, height: 22 }
    title: SLD / MapLibre 双方向スタイルスタジオ
    details: 統一中間表現 StyleIR を中核とし、SLD 1.0 / SE 1.1 と MapLibre v8 JSON の双方向変換および項目別診断レポート生成に対応。段階区分スタイルウィザード、権威サーバー側リアルタイムプレビュー、スワイプ比較、スタイルバージョンのワンクリックロールバックを内蔵しています。
  - icon: { src: '/icons/security.svg', width: 22, height: 22 }
    title: カーネルレベルの空間アクセス制御 (Spatial ACL) とゼロトラストセキュリティ
    details: RBAC、JWT / API Key / OIDC 認証、ストリーミング空間アクセス制御マトリクスをネイティブ実装。ロール単位の行レベル CQL2 フィルタ、属性フィールド許可リスト、ポリゴン空間ジオフェンスクリッピングを全 OGC プロトコルに統一適用し、全操作の監査ログを追跡可能です。
---

<div class="gs-hero-showcase">
  <img src="/images/ja/01-dashboard-dark.webp" alt="GeoServer-RS Studio ダークモード ホームワークベンチ実機スクリーンショット" />
</div>

<div class="gs-hero-showcase">
  <div class="gs-metric-strip">
    <div class="gs-metric-item">
      <div class="gs-metric-value">16+ Crates</div>
      <div class="gs-metric-label">純 Rust 製モジュラー空間エンジン</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">0 JVM / 0 CDN</div>
      <div class="gs-metric-label">単一バイナリ配備・100% オフライン閉域網対応</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">22 モジュール</div>
      <div class="gs-metric-label">ダーク / ライト両対応モダン Studio UI</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">Apache-2.0 / MIT</div>
      <div class="gs-metric-label">商用利用しやすいクリーンルーム・デュアルライセンス</div>
    </div>
  </div>
</div>

<div class="gs-hero-showcase">
  <div class="gs-shot-grid">
    <div class="gs-shot-card">
      <img src="/images/ja/04-map-studio-dark.webp" alt="インタラクティブ・マップスタジオ実機スクリーンショット" />
      <div class="gs-shot-caption">マップスタジオ：複数レイヤー重畳、縮尺 HUD、リアルタイム地物取得、スワイプ比較</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/ja/06-style-studio-dark.webp" alt="スタイルスタジオ実機スクリーンショット" />
      <div class="gs-shot-caption">スタイルスタジオ：Monaco エディタ、SLD / MapLibre 双方向変換、リアルタイムプレビュー</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/ja/02-dashboard-light.webp" alt="ライトテーマ実機スクリーンショット" />
      <div class="gs-shot-caption">WCAG AA ライトテーマ：ダーク / ライトのシームレス切替とオフライン可変フォント</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/ja/19-acl-studio.webp" alt="空間アクセス制御 ACL マトリクス実機スクリーンショット" />
      <div class="gs-shot-caption">空間アクセス制御 ACL：行レベル CQL2 フィルタ、フィールド許可リスト、ルールシミュレータ</div>
    </div>
  </div>
</div>
