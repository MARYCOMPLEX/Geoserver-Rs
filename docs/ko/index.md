---
layout: home

hero:
  name: "GeoServer-RS"
  text: "순수 Rust 오픈소스 공간 데이터 서버 · 듀얼 모드 GIS 워크스테이션"
  tagline: "무(無) JVM · 외부 동적 라이브러리 불필요 · 100% 오프라인 구동 · OGC WMS / WFS / WMTS / WCS 및 최신 OGC API 완벽 지원 · 다크/라이트 듀얼 테마 Studio 내장"
  image:
    src: /logo.svg
    alt: GeoServer-RS 로고
  actions:
    - theme: brand
      text: 5분 빠른 시작 →
      link: /ko/guide/quick-start
    - theme: alt
      text: 전체 기능 실기 갤러리 (25장 스크린샷)
      link: /ko/features/overview
    - theme: alt
      text: 시스템 아키텍처 및 프로토콜 매트릭스
      link: /ko/reference/architecture

features:
  - icon: { src: '/icons/engine.svg', width: 22, height: 22 }
    title: 순수 Rust 고성능 공간 커널
    details: Tokio + Axum, tiny-skia, cosmic-text, geo, i_overlay 및 proj4rs 기반으로 풀스택 재구축했습니다. 밀리초 단위의 콜드 스타트와 JVM 메모리 팽창 및 GC 멈춤 없는 실행 환경을 제공하며, 단일 프로세스만으로 고동시성 지도 렌더링과 피처 스트리밍 배포를 처리합니다.
  - icon: { src: '/icons/topology.svg', width: 22, height: 22 }
    title: 데스크톱 워크스테이션 + 클러스터 서버 듀얼 모드
    details: 하나의 엔진으로 Tauri v2 네이티브 데스크톱 워크스테이션(로컬 제로카피 발행, 드래그 앤 드롭 가져오기, 내장 Sidecar 엔진)과 헤드리스 단일 바이너리 서버 및 Kubernetes 수평 확장 클러스터를 모두 구동하며, 로컬 스타일링 후 원격 운영 클러스터로 원클릭 증분 동기화를 지원합니다.
  - icon: { src: '/icons/offline.svg', width: 22, height: 22 }
    title: 100% 오프라인 폐쇄망 즉시 대응
    details: 프런트엔드 Studio, MapLibre GL, Monaco 에디터, 오프라인 오픈소스 가변 폰트, EPSG 좌표계 라이브러리(CGCS2000 포함), 기본 심볼 라이브러리 및 참조 배경지도를 모두 단일 바이너리에 내장했습니다. CI 외부 링크 제로 감사를 통과하여 공공·기업 보안망 및 폐쇄망 환경에 즉시 적합합니다.
  - icon: { src: '/icons/protocols.svg', width: 22, height: 22 }
    title: OGC 클래식 및 최신 프로토콜 스택 완비
    details: WMS 1.1.1/1.3.0, WFS 1.1/2.0(WFS-T 트랜잭션 편집 포함), WMTS 1.0/XYZ/TMS/TileJSON, WCS 2.0.1은 물론 OGC API Features / Tiles / Maps / Styles / Coverages / Processes까지 폭넓게 지원합니다.
  - icon: { src: '/icons/style.svg', width: 22, height: 22 }
    title: SLD / MapLibre 양방향 스타일 스튜디오
    details: 통합 StyleIR을 중심으로 SLD 1.0 / SE 1.1과 MapLibre v8 JSON 간 양방향 변환과 항목별 진단 리포트를 제공합니다. 단계별 색상 분류 마법사, 실시간 서버 측 공식 미리보기, 스와이프 비교 및 스타일 버전 원클릭 롤백 기능을 내장했습니다.
  - icon: { src: '/icons/security.svg', width: 22, height: 22 }
    title: 커널 수준 공간 접근 제어(Spatial ACL) 및 제로 트러스트 보안
    details: RBAC, JWT / API Key / OIDC 인증과 스트리밍 공간 권한 매트릭스를 네이티브로 내장했습니다. 역할별 행 단위 CQL2 필터링, 속성 필드 화이트리스트 및 폴리곤 공간 펜스 클리핑을 모든 OGC 프로토콜에 일관되게 적용하며 전 구간 감사 추적을 지원합니다.
---

<div class="gs-hero-showcase">
  <img src="/images/ko/01-dashboard-dark.webp" alt="GeoServer-RS Studio 다크 모드 홈 대시보드 실기 스크린샷" />
</div>

<div class="gs-hero-showcase">
  <div class="gs-metric-strip">
    <div class="gs-metric-item">
      <div class="gs-metric-value">16+ Crates</div>
      <div class="gs-metric-label">순수 Rust 모듈형 공간 엔진</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">0 JVM / 0 CDN</div>
      <div class="gs-metric-label">단일 파일 배포 · 100% 오프라인 내부망</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">22개 기능 모듈</div>
      <div class="gs-metric-label">다크/라이트 듀얼 테마 최신 Studio UI</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">Apache-2.0 / MIT</div>
      <div class="gs-metric-label">상용 친화적 클린룸 듀얼 라이선스 오픈소스</div>
    </div>
  </div>
</div>

<div class="gs-hero-showcase">
  <div class="gs-shot-grid">
    <div class="gs-shot-card">
      <img src="/images/ko/04-map-studio-dark.webp" alt="인터랙티브 맵 스튜디오 실기 스크린샷" />
      <div class="gs-shot-caption">인터랙티브 맵 스튜디오: 다중 레이어 중첩, 축척 HUD, 실시간 피처 조회 및 스와이프 비교</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/ko/06-style-studio-dark.webp" alt="스타일 스튜디오 실기 스크린샷" />
      <div class="gs-shot-caption">스타일 스튜디오: Monaco 에디터, SLD 및 MapLibre 양방향 변환과 실시간 미리보기</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/ko/02-dashboard-light.webp" alt="라이트 데이라이트 모드 실기 스크린샷" />
      <div class="gs-shot-caption">WCAG AA 라이트 테마: 다크/라이트 테마 즉시 전환, Apple 스타일 오프라인 오픈소스 가변 폰트</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/ko/19-acl-studio.webp" alt="공간 접근 제어 ACL 권한 매트릭스 실기 스크린샷" />
      <div class="gs-shot-caption">공간 접근 제어(Spatial ACL): 행 단위 CQL2 필터링, 필드 화이트리스트 및 규칙 시뮬레이터</div>
    </div>
  </div>
</div>
